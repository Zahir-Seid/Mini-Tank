use std::collections::HashSet;
use std::sync::Arc;

use redis::aio::ConnectionManager;
use tokio::sync::{broadcast, mpsc};
use tokio::time::{Duration, interval};
use tracing::{info, warn};
use uuid::Uuid;

use crate::config::Config;
use crate::game::bot::{BotBrain, nearest_target};
use crate::game::map::GameMap;
use crate::game::math::Vec2;
use crate::game::player::{Controller, Input, Player, PlayerStatus};
use crate::game::rng::SplitMix64;
use crate::game::state::{GameMode, GameState};
use crate::ws::messages::{PROTOCOL_VERSION, ServerMessage};

use super::commands::RoomCommand;
use super::handle::RoomHandle;
use super::manager::RoomManager;

#[derive(Debug, Clone)]
pub struct RoomConfig {
    pub room_id: Uuid,
    pub mode: GameMode,
    pub map_id: u8,
    pub max_players: usize,
    pub powerups_enabled: bool,
    /// Set for private rooms so cleanup can delete `invite:{code}`.
    pub invite_code: Option<String>,
}

struct DisconnectTimer {
    player_id: Uuid,
    ticks_remaining: u32,
}

pub struct RoomActor {
    config: RoomConfig,
    app_config: Arc<Config>,
    state: GameState,
    rx: mpsc::Receiver<RoomCommand>,
    room_manager: RoomManager,
    redis: ConnectionManager,
    disconnect_timers: Vec<DisconnectTimer>,
    rematch_votes: HashSet<Uuid>,
    had_humans: bool,
    /// Phase of the previous tick, to emit `round_over` / `match_over` once.
    last_phase: crate::game::phase::GamePhase,
    broadcast_tx: broadcast::Sender<String>,
}

impl RoomActor {
    pub fn new(
        config: RoomConfig,
        app_config: Arc<Config>,
        rx: mpsc::Receiver<RoomCommand>,
        room_manager: RoomManager,
        redis: ConnectionManager,
        broadcast_tx: broadcast::Sender<String>,
    ) -> Self {
        let map = GameMap::by_id(config.map_id)
            .or_else(|| GameMap::by_id(GameMap::default_for(config.mode == GameMode::Ctf)))
            .expect("default map must exist");

        let seed = config.room_id.as_u128() as u64;
        let tuning = crate::game::tuning::Tuning {
            countdown_ticks: (app_config.countdown_secs * app_config.tick_rate_hz) as u32,
            ..Default::default()
        };
        let state =
            GameState::with_powerups(config.mode, map, tuning, seed, config.powerups_enabled);
        let last_phase = state.phase.clone();

        Self {
            config,
            app_config,
            state,
            rx,
            room_manager,
            redis,
            disconnect_timers: Vec::new(),
            rematch_votes: HashSet::new(),
            had_humans: false,
            last_phase,
            broadcast_tx,
        }
    }

    pub async fn run(mut self) {
        let tick_ms = self.app_config.tick_interval_ms();
        let mut tick_interval = interval(Duration::from_millis(tick_ms));

        info!(room_id = %self.config.room_id, "Room actor started");

        loop {
            tokio::select! {
                cmd = self.rx.recv() => {
                    match cmd {
                        Some(RoomCommand::Shutdown) | None => {
                            info!(room_id = %self.config.room_id, "Room shutting down");
                            break;
                        }
                        Some(cmd) => self.handle_command(cmd),
                    }
                }
                _ = tick_interval.tick() => {
                    if self.tick() {
                        info!(room_id = %self.config.room_id, "Room cleanup triggered");
                        break;
                    }
                }
            }
        }

        self.cleanup().await;
    }

    fn handle_command(&mut self, cmd: RoomCommand) {
        match cmd {
            RoomCommand::Join {
                player_id,
                username,
            } => self.handle_join(player_id, username),
            RoomCommand::AddBot {
                player_id,
                username,
            } => self.handle_add_bot(player_id, username),
            RoomCommand::Input {
                player_id,
                button,
                press_seq,
            } => {
                self.state
                    .queue_input(player_id, Input { button, press_seq });
            }
            RoomCommand::Disconnect { player_id } => self.handle_disconnect(player_id),
            RoomCommand::Reconnect { player_id } => self.handle_reconnect(player_id),
            RoomCommand::Rematch { player_id } => self.handle_rematch(player_id),
            RoomCommand::Chat { player_id, content } => self.handle_chat(player_id, content),
            RoomCommand::RequestRoomState { reply } => {
                let dto = self.state.room_state_dto(self.config.room_id);
                let _ = reply.send(dto);
            }
            RoomCommand::Shutdown => {}
        }
    }

    fn handle_join(&mut self, player_id: Uuid, username: String) {
        if self.state.get_player_mut(player_id).is_some() {
            self.handle_reconnect(player_id);
            return;
        }
        if self.state.players.len() >= self.config.max_players {
            warn!(player_id = %player_id, "Room full, rejecting join");
            return;
        }

        self.seat_player(player_id, username, Controller::Human);
        self.had_humans = true;
    }

    fn handle_add_bot(&mut self, player_id: Uuid, username: String) {
        if self.state.get_player_mut(player_id).is_some() {
            return;
        }
        if self.state.players.len() >= self.config.max_players {
            return;
        }
        self.seat_player(player_id, username, Controller::Bot);
    }

    fn seat_player(&mut self, player_id: Uuid, username: String, controller: Controller) {
        let team = if self.config.mode == GameMode::Ctf {
            let red = self
                .state
                .players
                .iter()
                .filter(|p| p.team == Some(0))
                .count();
            let blue = self
                .state
                .players
                .iter()
                .filter(|p| p.team == Some(1))
                .count();
            Some(if red <= blue { 0 } else { 1 })
        } else {
            None
        };
        let color_slot = (self.state.players.len() % 4) as u8;

        let mut player = Player::new(player_id, username.clone(), color_slot, team, Vec2::ZERO);
        player.controller = controller;
        self.state.add_player(player);

        self.broadcast(ServerMessage::PlayerJoined {
            player_id,
            username: username.clone(),
        });

        info!(
            room_id = %self.config.room_id,
            player_id = %player_id,
            username = %username,
            color_slot,
            team = ?team,
            player_count = self.state.players.len(),
            "Player seated"
        );

        if self.state.players.len() >= self.config.max_players {
            self.state.start_countdown();
            info!(room_id = %self.config.room_id, "Room full - countdown started");
        }
    }

    fn handle_disconnect(&mut self, player_id: Uuid) {
        let found = if let Some(player) = self.state.get_player_mut(player_id) {
            // A dead player keeps their respawn state; a living tank stays in
            // the arena and becomes bot-controlled if the grace timer expires.
            if player.is_alive() {
                player.status = PlayerStatus::Disconnected;
            }
            player.held = false;
            player.velocity = Vec2::ZERO;
            true
        } else {
            false
        };
        if !found {
            return;
        }

        let reconnect_ticks =
            (self.app_config.reconnect_window_secs * self.app_config.tick_rate_hz) as u32;
        self.disconnect_timers
            .retain(|timer| timer.player_id != player_id);
        self.disconnect_timers.push(DisconnectTimer {
            player_id,
            ticks_remaining: reconnect_ticks,
        });
        self.broadcast(ServerMessage::PlayerLeft { player_id });

        warn!(
            room_id = %self.config.room_id,
            player_id = %player_id,
            "Player disconnected - grace timer started"
        );
    }

    fn handle_reconnect(&mut self, player_id: Uuid) {
        self.disconnect_timers
            .retain(|timer| timer.player_id != player_id);

        if let Some(player) = self.state.get_player_mut(player_id) {
            player.controller = Controller::Human;
            if player.is_disconnected() {
                player.status = PlayerStatus::Alive;
            }
            self.had_humans = true;
            self.broadcast(ServerMessage::PlayerReconnect { player_id });
            info!(
                room_id = %self.config.room_id,
                player_id = %player_id,
                "Player reconnected"
            );
        }
    }

    fn handle_rematch(&mut self, player_id: Uuid) {
        if !matches!(
            self.state.phase,
            crate::game::phase::GamePhase::MatchOver { .. }
        ) {
            return;
        }
        self.rematch_votes.insert(player_id);

        let humans: Vec<Uuid> = self
            .state
            .players
            .iter()
            .filter(|p| p.is_human())
            .map(|p| p.id)
            .collect();
        if humans.is_empty() {
            return;
        }
        if humans.iter().all(|id| self.rematch_votes.contains(id)) {
            self.rematch_votes.clear();
            self.state.reset_match();
            info!(room_id = %self.config.room_id, "Rematch started");
        }
    }

    fn handle_chat(&mut self, player_id: Uuid, content: String) {
        let content: String = content.chars().take(200).collect();
        let username = self
            .state
            .players
            .iter()
            .find(|p| p.id == player_id)
            .map(|p| p.username.clone())
            .unwrap_or_else(|| player_id.to_string());
        self.broadcast(ServerMessage::ChatMessage {
            player_id,
            username,
            content,
        });
    }

    fn tick(&mut self) -> bool {
        let started = std::time::Instant::now();
        self.tick_bots();
        self.state.step();
        self.tick_disconnect_timers();
        self.broadcast_phase_transition();
        self.broadcast_snapshot();

        // Per-room metrics. `debug` keeps the 30 Hz stream quiet by default but
        // stays available under `RUST_LOG=minitank=debug`.
        tracing::debug!(
            room_id = %self.config.room_id,
            tick = self.state.tick,
            players = self.state.players.len(),
            humans = self.state.players.iter().filter(|p| p.is_human()).count(),
            tick_micros = started.elapsed().as_micros(),
            state_hash = self.state.state_hash(),
            "room_tick"
        );

        self.should_cleanup()
    }

    fn tick_bots(&mut self) {
        if !self.state.players.iter().any(|p| p.is_bot()) {
            return;
        }

        let obstacles = self.state.obstacles.clone();
        let tuning = self.state.tuning.clone();
        let players: Vec<Player> = self.state.players.clone();
        let mut rng = std::mem::replace(&mut self.state.rng, SplitMix64::new(0));

        for bot in players.iter().filter(|p| p.is_bot()) {
            let input = BotBrain::compute_input(
                bot,
                nearest_target(bot, &players),
                &obstacles,
                &tuning,
                &mut rng,
                0.6,
            );
            self.state.queue_input(bot.id, input);
        }

        self.state.rng = rng;
    }

    fn tick_disconnect_timers(&mut self) {
        let mut expired: Vec<Uuid> = Vec::new();

        for timer in self.disconnect_timers.iter_mut() {
            timer.ticks_remaining = timer.ticks_remaining.saturating_sub(1);
            if timer.ticks_remaining == 0 {
                expired.push(timer.player_id);
            }
        }
        self.disconnect_timers.retain(|t| t.ticks_remaining > 0);

        for player_id in expired {
            if let Some(player) = self.state.get_player_mut(player_id) {
                player.controller = Controller::Bot;
                warn!(
                    room_id = %self.config.room_id,
                    player_id = %player_id,
                    "Grace timer expired - player replaced with bot"
                );
            }
        }
    }

    /// Cleanup when every human is gone. Match-over rooms stay alive so the
    /// remaining humans can vote for a rematch.
    fn should_cleanup(&self) -> bool {
        if !self.had_humans {
            return false;
        }
        if self.state.players.is_empty() {
            return true;
        }
        if self.disconnect_timers.is_empty() {
            // Reconnect grace windows are over: close once no human is left.
            !self.state.players.iter().any(|p| p.is_human())
        } else {
            // Keep the room alive for the reconnect window.
            false
        }
    }

    /// Emit `round_over` / `match_over` exactly once when the phase changes.
    fn broadcast_phase_transition(&mut self) {
        let current = self.state.phase.clone();
        if current == self.last_phase {
            return;
        }
        match &current {
            crate::game::phase::GamePhase::RoundOver { winner, .. } => {
                self.broadcast(ServerMessage::RoundOver { winner: *winner });
            }
            crate::game::phase::GamePhase::MatchOver { winner } => {
                self.broadcast(ServerMessage::MatchOver { winner: *winner });
            }
            _ => {}
        }
        self.last_phase = current;
    }

    fn broadcast_snapshot(&mut self) {
        let events = std::mem::take(&mut self.state.events);
        let snapshot = self.state.snapshot_dto(events);
        self.broadcast(ServerMessage::Snapshot {
            v: PROTOCOL_VERSION,
            snapshot,
        });
    }

    fn broadcast(&self, message: ServerMessage) {
        match serde_json::to_string(&message) {
            Ok(json) => {
                let _ = self.broadcast_tx.send(json);
            }
            Err(error) => {
                warn!(
                    room_id = %self.config.room_id,
                    error = %error,
                    "Message serialization failed"
                );
            }
        }
    }

    async fn cleanup(&self) {
        self.room_manager.remove(self.config.room_id).await;

        let mut queue = crate::matchmaking::queue::MatchmakingQueue::new(self.redis.clone());
        for player in &self.state.players {
            let _ = queue.clear_player_room(player.id).await;
        }

        let mut redis = self.redis.clone();
        let mut keys = vec![format!("room:{}:players", self.config.room_id)];
        if let Some(code) = &self.config.invite_code {
            keys.push(format!("invite:{code}"));
        }

        if let Err(error) = redis::cmd("DEL")
            .arg(keys)
            .query_async::<i64>(&mut redis)
            .await
        {
            warn!(
                room_id = %self.config.room_id,
                error = %error,
                "Room cleanup failed to delete Redis keys"
            );
        }

        info!(room_id = %self.config.room_id, "Room removed from registry");
    }
}

pub fn spawn_room(
    config: RoomConfig,
    app_config: Arc<Config>,
    room_manager: RoomManager,
    redis: ConnectionManager,
) -> RoomHandle {
    let (cmd_tx, cmd_rx) = mpsc::channel(256);
    let (broadcast_tx, _broadcast_rx) = broadcast::channel(64);
    let handle = RoomHandle::new(config.room_id, cmd_tx, broadcast_tx.clone());

    let actor = RoomActor::new(
        config,
        app_config,
        cmd_rx,
        room_manager,
        redis,
        broadcast_tx,
    );
    tokio::spawn(actor.run());

    handle
}
