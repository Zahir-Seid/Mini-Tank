use std::sync::Arc;
use tokio::sync::mpsc;
use tokio::time::{interval, Duration};
use tracing::{info, warn};
use uuid::Uuid;

use crate::config::Config;
use crate::game::bot::{nearest_target, BotBrain};
use crate::game::map::GameMap;
use crate::game::math::Vec2;
use crate::game::player::{Input, Player, PlayerStatus};
use crate::game::rng::SplitMix64;
use crate::game::state::{GameMode, GameState};

use super::commands::{PlayerInput, RoomCommand};
use super::manager::RoomManager;

#[derive(Debug, Clone)]
pub struct RoomConfig {
    pub room_id: Uuid,
    pub mode: GameMode,
    pub map_id: u8,
    pub max_players: usize,
    pub reconnect_window_secs: u64,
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
    disconnect_timers: Vec<DisconnectTimer>,
    broadcast_tx: tokio::sync::broadcast::Sender<String>,
}

impl RoomActor {
    pub fn new(
        config: RoomConfig,
        app_config: Arc<Config>,
        rx: mpsc::Receiver<RoomCommand>,
        room_manager: RoomManager,
        broadcast_tx: tokio::sync::broadcast::Sender<String>,
    ) -> Self {
        let map = GameMap::by_id(config.map_id)
            .or_else(|| GameMap::by_id(1))
            .expect("map 1 must exist");

        let seed = config.room_id.as_u128() as u64;
        let state = GameState::new(config.mode, map, Default::default(), seed);

        Self {
            config,
            app_config,
            state,
            rx,
            room_manager,
            disconnect_timers: Vec::new(),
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
                    self.tick();
                }
            }
        }

        self.room_manager.remove(self.config.room_id).await;
        info!(room_id = %self.config.room_id, "Room removed from registry");
    }

    fn handle_command(&mut self, cmd: RoomCommand) {
        match cmd {
            RoomCommand::PlayerJoin { player_id, username } => {
                self.handle_join(player_id, username);
            }
            RoomCommand::PlayerInput(input) => {
                self.state.queue_input(
                    input.player_id,
                    Input {
                        button: input.button,
                        press_seq: input.press_seq,
                    },
                );
            }
            RoomCommand::PlayerDisconnect { player_id } => {
                self.handle_disconnect(player_id);
            }
            RoomCommand::PlayerReconnect { player_id } => {
                self.handle_reconnect(player_id);
            }
            RoomCommand::StartCountdown => {
                self.state.start_countdown();
                info!(room_id = %self.config.room_id, "Countdown started");
            }
            RoomCommand::Shutdown => {}
        }
    }

    fn handle_join(&mut self, player_id: Uuid, username: String) {
        if self.state.players.len() >= self.config.max_players {
            warn!(player_id = %player_id, "Room full, rejecting join");
            return;
        }

        let used: Vec<u8> = self.state.players.iter().map(|p| p.color_slot).collect();
        let color_slot = (0..4u8).find(|slot| !used.contains(slot)).unwrap_or(0);
        let team = match self.config.mode {
            GameMode::Classic => None,
            GameMode::Ctf => Some(color_slot % 2),
        };

        let player = Player::new(player_id, username.clone(), color_slot, team, Vec2::ZERO);
        self.state.add_player(player);

        info!(
            room_id = %self.config.room_id,
            player_id = %player_id,
            username = %username,
            color_slot,
            player_count = self.state.players.len(),
            "Player joined room"
        );

        if self.state.players.len() >= self.config.max_players {
            self.state.start_countdown();
            info!(room_id = %self.config.room_id, "Room full - countdown started");
        }
    }

    fn handle_disconnect(&mut self, player_id: Uuid) {
        if let Some(player) = self.state.get_player_mut(player_id) {
            player.status = PlayerStatus::Disconnected;
        }

        let reconnect_ticks =
            (self.app_config.reconnect_window_secs * self.app_config.tick_rate_hz) as u32;

        self.disconnect_timers.push(DisconnectTimer {
            player_id,
            ticks_remaining: reconnect_ticks,
        });

        warn!(
            room_id = %self.config.room_id,
            player_id = %player_id,
            "Player disconnected - grace timer started"
        );
    }

    fn handle_reconnect(&mut self, player_id: Uuid) {
        self.disconnect_timers.retain(|t| t.player_id != player_id);

        if let Some(player) = self.state.get_player_mut(player_id) {
            if player.is_disconnected() {
                player.status = PlayerStatus::Alive;
            }
            info!(
                room_id = %self.config.room_id,
                player_id = %player_id,
                "Player reconnected"
            );
        }
    }

    fn tick(&mut self) {
        self.tick_bots();
        self.state.step();
        self.tick_disconnect_timers();
        self.broadcast_snapshot();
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
                if player.is_disconnected() {
                    player.status = PlayerStatus::Bot;
                    warn!(
                        room_id = %self.config.room_id,
                        player_id = %player_id,
                        "Grace timer expired - player replaced with bot"
                    );
                }
            }
        }
    }

    fn broadcast_snapshot(&self) {
        match serde_json::to_string(&self.state) {
            Ok(json) => {
                let _ = self.broadcast_tx.send(json);
            }
            Err(e) => {
                warn!(room_id = %self.config.room_id, error = %e, "Snapshot serialization failed");
            }
        }
    }
}

pub fn spawn_room(
    config: RoomConfig,
    app_config: Arc<Config>,
    room_manager: RoomManager,
) -> (
    mpsc::Sender<RoomCommand>,
    tokio::sync::broadcast::Receiver<String>,
) {
    let (cmd_tx, cmd_rx) = mpsc::channel(256);
    let (broadcast_tx, broadcast_rx) = tokio::sync::broadcast::channel(64);

    let actor = RoomActor::new(config, app_config, cmd_rx, room_manager, broadcast_tx);
    tokio::spawn(actor.run());

    (cmd_tx, broadcast_rx)
}
