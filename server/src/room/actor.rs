use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use redis::aio::ConnectionManager;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::time::{Duration, MissedTickBehavior, interval};
use tracing::{info, warn};
use uuid::Uuid;

use crate::config::Config;
use crate::error::AppError;
use crate::ws::registry::ConnectionRegistry;
use minitank_core::protocol::messages::{PROTOCOL_VERSION, ServerMessage};
use minitank_core::sim::bot::{BotBrain, BotContext, NavGrid};
use minitank_core::sim::map::GameMap;
use minitank_core::sim::math::Vec2;
use minitank_core::sim::phase::GamePhase;
use minitank_core::sim::player::{Controller, Input, Player, PlayerStatus};
use minitank_core::sim::state::{GameMode, GameState};

use super::commands::RoomCommand;
use super::handle::RoomHandle;
use super::manager::RoomManager;
use super::reservations::{ReservationTick, Reservations};

/// How long a matchmaking seat stays reserved for its player.
const SEAT_CLAIM_TIMEOUT_SECS: u64 = 15;
/// Shut a room down when nobody is subscribed to its snapshots.
const IDLE_SHUTDOWN_SECS: u64 = 30;
/// Keep a finished match alive for rematch votes this long.
const MATCH_OVER_SHUTDOWN_SECS: u64 = 60;

#[derive(Debug, Clone)]
pub struct RoomConfig {
    pub room_id: Uuid,
    pub mode: GameMode,
    pub map_id: u8,
    pub max_players: usize,
    pub powerups_enabled: bool,
    /// Set for private rooms so cleanup can delete `invite:{code}`.
    pub invite_code: Option<String>,
    /// Private-room host, allowed to start before the room is full.
    pub host_id: Option<Uuid>,
    /// Matchmaking seats waiting to be claimed via `join_room`.
    pub reserved: Vec<Uuid>,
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
    connections: ConnectionRegistry,
    disconnect_timers: Vec<DisconnectTimer>,
    reservations: Reservations,
    /// Newest WebSocket connection seen per player. Commands from an older
    /// socket (or a socket that never joined) are ignored.
    latest_conn: HashMap<Uuid, u64>,
    rematch_votes: HashSet<Uuid>,
    had_humans: bool,
    /// A `leave_room` left no humans: shut down after replying.
    leave_shutdown: bool,
    /// Persistent per-bot brains (path cache, reaction, evade timers).
    bot_brains: HashMap<Uuid, BotBrain>,
    /// Cached navigation grid plus the obstacle signature it was built from.
    bot_grid: Option<(u64, NavGrid)>,
    idle_ticks: u32,
    match_over_ticks: u32,
    /// Phase of the previous tick, to emit `match_over` once.
    last_phase: GamePhase,
    broadcast_tx: broadcast::Sender<String>,
}

impl RoomActor {
    pub fn new(
        config: RoomConfig,
        app_config: Arc<Config>,
        rx: mpsc::Receiver<RoomCommand>,
        room_manager: RoomManager,
        redis: ConnectionManager,
        connections: ConnectionRegistry,
        broadcast_tx: broadcast::Sender<String>,
    ) -> Self {
        let map = GameMap::by_id(config.map_id)
            .or_else(|| GameMap::by_id(GameMap::default_for(config.mode == GameMode::Ctf)))
            .expect("default map must exist");

        let seed = config.room_id.as_u128() as u64;
        let tuning = minitank_core::sim::tuning::Tuning {
            countdown_ticks: (app_config.countdown_secs * app_config.tick_rate_hz) as u32,
            ..Default::default()
        };
        tuning.validate().expect("tuning invariants");
        let state =
            GameState::with_powerups(config.mode, map, tuning, seed, config.powerups_enabled);
        let last_phase = state.phase.clone();

        let claim_ticks = (app_config.tick_rate_hz * SEAT_CLAIM_TIMEOUT_SECS) as u32;
        let reservations = Reservations::new(&config.reserved, claim_ticks);

        Self {
            config,
            app_config,
            state,
            rx,
            room_manager,
            redis,
            connections,
            disconnect_timers: Vec::new(),
            reservations,
            latest_conn: HashMap::new(),
            rematch_votes: HashSet::new(),
            had_humans: false,
            leave_shutdown: false,
            bot_brains: HashMap::new(),
            bot_grid: None,
            idle_ticks: 0,
            match_over_ticks: 0,
            last_phase,
            broadcast_tx,
        }
    }

    pub async fn run(mut self) {
        // If this task panics (or exits through `?`), the guard still removes
        // the room and releases its Redis keys from a detached task.
        let mut cleanup_guard = CleanupGuard::new(
            self.config.room_id,
            self.config.reserved.clone(),
            self.config.invite_code.clone(),
            self.room_manager.clone(),
            self.redis.clone(),
            self.connections.clone(),
        );
        let tick_ms = self.app_config.tick_interval_ms();
        let mut tick_interval = interval(Duration::from_millis(tick_ms));
        // If the actor is late, delay instead of bursting catch-up ticks (which
        // would rewind the simulation and flood clients with snapshots).
        tick_interval.set_missed_tick_behavior(MissedTickBehavior::Delay);

        info!(room_id = %self.config.room_id, "Room actor started");

        loop {
            tokio::select! {
                cmd = self.rx.recv() => {
                    match cmd {
                        Some(RoomCommand::Shutdown) | None => {
                            info!(room_id = %self.config.room_id, "Room shutting down");
                            break;
                        }
                        Some(cmd) => {
                            self.handle_command(cmd);
                            if self.leave_shutdown {
                                info!(room_id = %self.config.room_id, "Last human left - shutting down");
                                break;
                            }
                        }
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

        cleanup_guard.disarm();
        self.cleanup().await;
    }

    fn handle_command(&mut self, cmd: RoomCommand) {
        match cmd {
            RoomCommand::Join {
                player_id,
                username,
                via_invite,
                conn_id,
                reply,
            } => self.handle_join(player_id, username, via_invite, conn_id, reply),
            RoomCommand::ClaimSeat {
                player_id,
                username,
                conn_id,
                reply,
            } => self.handle_claim_seat(player_id, username, conn_id, reply),
            RoomCommand::LeaveRoom { player_id, reply } => self.handle_leave_room(player_id, reply),
            RoomCommand::FillBotSeats => self.handle_fill_bot_seats(),
            RoomCommand::StartRoom { player_id, reply } => self.handle_start_room(player_id, reply),
            RoomCommand::Input {
                player_id,
                button,
                press_seq,
            } => {
                self.state
                    .queue_input(player_id, Input { button, press_seq });
            }
            RoomCommand::Disconnect { player_id, conn_id } => {
                self.handle_disconnect(player_id, conn_id)
            }
            RoomCommand::Reconnect { player_id, conn_id } => {
                self.handle_reconnect(player_id, conn_id)
            }
            RoomCommand::Rematch { player_id, reply } => self.handle_rematch(player_id, reply),
            RoomCommand::Chat {
                player_id,
                content,
                reply,
            } => self.handle_chat(player_id, content, reply),
            RoomCommand::RequestRoomState { reply } => {
                let dto = self.state.room_state_dto(self.config.room_id);
                let _ = reply.send(dto);
            }
            RoomCommand::Shutdown => {}
        }
    }

    /// Record `conn_id` as the newest for this player. Returns false when a
    /// newer connection already exists, so the command is stale and must be
    /// ignored. A non-WebSocket seat claim uses id 0 and is upgraded by the
    /// first real connection.
    fn accept_conn(&mut self, player_id: Uuid, conn_id: u64) -> bool {
        match self.latest_conn.get(&player_id) {
            Some(&latest) if conn_id < latest => false,
            _ => {
                self.latest_conn.insert(player_id, conn_id);
                true
            }
        }
    }

    fn handle_join(
        &mut self,
        player_id: Uuid,
        username: String,
        via_invite: bool,
        conn_id: u64,
        reply: oneshot::Sender<Result<(), AppError>>,
    ) {
        if self.state.get_player_mut(player_id).is_some() {
            if !self.accept_conn(player_id, conn_id) {
                // A newer socket owns this seat; this one must not attach.
                let _ = reply.send(Err(AppError::Unauthorized));
                return;
            }
            self.handle_reconnect(player_id, conn_id);
            let _ = reply.send(Ok(()));
            return;
        }

        // Capacity is checked before the claim so a rejected join does not
        // consume the player's reservation.
        if self.state.players.len() >= self.config.max_players {
            let _ = reply.send(Err(AppError::RoomFull));
            return;
        }

        let reserved = self.reservations.claim(player_id);
        // A new player needs a reservation (matchmaking), a validated invite
        // (join_private_room) or to be the private-room host. `join_room` by
        // UUID alone is only for existing seats and reserved players.
        let is_host = self.config.host_id == Some(player_id);
        if !reserved && !via_invite && !is_host {
            let _ = reply.send(Err(AppError::Unauthorized));
            return;
        }

        self.accept_conn(player_id, conn_id);
        self.seat_player(player_id, username, Controller::Human);
        self.had_humans = true;
        let _ = reply.send(Ok(()));
    }

    /// Re-attach path: a reserved player becomes seated, an existing seat only
    /// accepts the newer connection id. Returns true if a reservation was
    /// claimed (the caller does not need a `Reconnect` broadcast then).
    fn handle_claim_seat(
        &mut self,
        player_id: Uuid,
        username: String,
        conn_id: u64,
        reply: oneshot::Sender<Result<bool, AppError>>,
    ) {
        if self.state.get_player_mut(player_id).is_some() {
            if !self.accept_conn(player_id, conn_id) {
                let _ = reply.send(Err(AppError::Unauthorized));
                return;
            }
            let _ = reply.send(Ok(false));
            return;
        }

        if self.state.players.len() >= self.config.max_players {
            let _ = reply.send(Err(AppError::RoomFull));
            return;
        }
        if !self.reservations.claim(player_id) {
            let _ = reply.send(Err(AppError::Unauthorized));
            return;
        }

        self.accept_conn(player_id, conn_id);
        self.seat_player(player_id, username, Controller::Human);
        self.had_humans = true;
        let _ = reply.send(Ok(true));
    }

    /// Hand the leaving player's tank to a bot. The room keeps running only
    /// while another human is still seated.
    fn handle_leave_room(&mut self, player_id: Uuid, reply: oneshot::Sender<Result<(), AppError>>) {
        let Some(index) = self.state.players.iter().position(|p| p.id == player_id) else {
            let _ = reply.send(Ok(()));
            return;
        };

        {
            let player = &mut self.state.players[index];
            player.controller = Controller::Bot;
            player.held = false;
            if player.is_disconnected() {
                player.status = PlayerStatus::Alive;
            }
        }

        self.latest_conn.remove(&player_id);
        self.rematch_votes.remove(&player_id);
        self.disconnect_timers
            .retain(|timer| timer.player_id != player_id);

        if self.config.host_id == Some(player_id) {
            self.config.host_id = self
                .state
                .players
                .iter()
                .find(|player| player.id != player_id && player.is_human())
                .map(|player| player.id);
        }

        let humans_left = self
            .state
            .players
            .iter()
            .any(|player| player.is_human() && player.id != player_id);
        if !humans_left {
            self.leave_shutdown = true;
        }

        let _ = reply.send(Ok(()));
    }

    /// Fill seats that no human reservation holds with bots, then start the
    /// countdown once the room is full. Called after a matchmaking timeout.
    fn handle_fill_bot_seats(&mut self) {
        if !self.state.phase.is_waiting() {
            return;
        }
        let reserved = self.reservations.pending();
        while self.state.players.len() + reserved < self.config.max_players {
            let bot_id = Uuid::new_v4();
            let name = format!("Bot {}", self.state.players.len() + 1);
            self.seat_player(bot_id, name, Controller::Bot);
        }
        if self.state.players.len() >= self.config.max_players {
            self.state.start_countdown();
        }
    }

    /// Host-only early start: fill every empty seat with a bot, then run the
    /// countdown. Auto-start when the room is full is handled by `seat_player`.
    fn handle_start_room(&mut self, player_id: Uuid, reply: oneshot::Sender<Result<(), AppError>>) {
        if self.config.host_id != Some(player_id) {
            let _ = reply.send(Err(AppError::Unauthorized));
            return;
        }
        if !self.state.phase.is_waiting() {
            let _ = reply.send(Err(AppError::InvalidState));
            return;
        }
        while self.state.players.len() < self.config.max_players {
            let bot_id = Uuid::new_v4();
            let name = format!("Bot {}", self.state.players.len() + 1);
            self.seat_player(bot_id, name, Controller::Bot);
        }
        // Minimum two tanks: with one host and max_players >= 2 the loop above
        // already added at least one bot.
        self.state.start_countdown();
        let _ = reply.send(Ok(()));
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
        let seat = (0..self.config.max_players as u8)
            .find(|seat| !self.state.players.iter().any(|p| p.seat == *seat))
            .unwrap_or((self.state.players.len() % self.config.max_players.max(1)) as u8);

        let mut player = Player::new(player_id, username.clone(), seat, team, Vec2::ZERO);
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
            seat,
            team = ?team,
            player_count = self.state.players.len(),
            "Player seated"
        );

        if self.state.players.len() >= self.config.max_players {
            self.state.start_countdown();
            info!(room_id = %self.config.room_id, "Room full - countdown started");
        }
    }

    fn handle_disconnect(&mut self, player_id: Uuid, conn_id: u64) {
        // A disconnect from a socket that has already been replaced must not
        // detach the player's newer connection.
        if !self.accept_conn(player_id, conn_id) {
            return;
        }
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

    fn handle_reconnect(&mut self, player_id: Uuid, conn_id: u64) {
        if !self.accept_conn(player_id, conn_id) {
            return;
        }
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

    fn handle_rematch(&mut self, player_id: Uuid, reply: oneshot::Sender<Result<(), AppError>>) {
        if !matches!(self.state.phase, GamePhase::MatchOver { .. }) {
            let _ = reply.send(Err(AppError::InvalidState));
            return;
        }
        if self.state.get_player(player_id).is_none() {
            let _ = reply.send(Err(AppError::InvalidState));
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
            let _ = reply.send(Ok(()));
            return;
        }
        if humans.iter().all(|id| self.rematch_votes.contains(id)) {
            self.rematch_votes.clear();
            self.state.reset_match();
            self.match_over_ticks = 0;
            info!(room_id = %self.config.room_id, "Rematch started");
        }
        let _ = reply.send(Ok(()));
    }

    fn handle_chat(
        &mut self,
        player_id: Uuid,
        content: String,
        reply: oneshot::Sender<Result<(), AppError>>,
    ) {
        // Only seated players may speak, so a stale or foreign socket cannot
        // inject chat into a room it is not part of.
        let Some(player) = self.state.get_player(player_id) else {
            let _ = reply.send(Err(AppError::InvalidState));
            return;
        };
        let username = player.username.clone();
        let content: String = content.chars().take(200).collect();
        self.broadcast(ServerMessage::ChatMessage {
            player_id,
            username,
            content,
        });
        let _ = reply.send(Ok(()));
    }

    fn tick(&mut self) -> bool {
        let started = std::time::Instant::now();
        self.tick_bots();
        self.state.step();
        self.tick_disconnect_timers();
        if self.tick_reservations() {
            return true;
        }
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

        if self.idle_timed_out() {
            return true;
        }
        self.should_cleanup()
    }

    fn tick_bots(&mut self) {
        if !self.state.players.iter().any(|p| p.is_bot()) {
            return;
        }

        let obstacles = self.state.obstacles.clone();
        let tuning = self.state.tuning.clone();
        let players = self.state.players.clone();
        let bullets = self.state.bullets.clone();
        let flags = self.state.flags.clone();
        let mode = self.state.mode;
        let tick = self.state.tick;

        // The grid is rebuilt only when obstacles change (crates can die).
        let signature = obstacle_signature(&obstacles);
        if self
            .bot_grid
            .as_ref()
            .map(|(known, _)| *known != signature)
            .unwrap_or(true)
        {
            let grid = NavGrid::build(&self.state.map, &obstacles, &tuning);
            self.bot_grid = Some((signature, grid));
        }
        let grid = &self.bot_grid.as_ref().expect("grid just built").1;

        let room_seed = self.config.room_id.as_u128() as u64;
        let mut inputs = Vec::new();
        for bot in players.iter().filter(|player| player.is_bot()) {
            let seed =
                room_seed ^ (bot.id.as_u128() as u64).rotate_left(17) ^ (bot.color_slot as u64);
            let skill = tuning.bot.skill;
            let brain = self
                .bot_brains
                .entry(bot.id)
                .or_insert_with(|| BotBrain::new(bot.id, seed, skill));
            let ctx = BotContext {
                bot,
                players: &players,
                obstacles: &obstacles,
                bullets: &bullets,
                flags: &flags,
                mode,
                tuning: &tuning,
                tick,
            };
            inputs.push((bot.id, brain.compute_input(&ctx, grid)));
        }
        for (player_id, input) in inputs {
            self.state.queue_input(player_id, input);
        }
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

    /// Claim window for matchmaking seats. Unclaimed seats become bots; if no
    /// human claimed anything, the room shuts down.
    fn tick_reservations(&mut self) -> bool {
        match self.reservations.tick() {
            ReservationTick::Expired(players) => {
                if !self.had_humans {
                    warn!(
                        room_id = %self.config.room_id,
                        "No reserved seat was claimed - shutting down"
                    );
                    return true;
                }
                for _ in players {
                    if self.state.players.len() >= self.config.max_players {
                        break;
                    }
                    let bot_id = Uuid::new_v4();
                    let name = format!("Bot {}", self.state.players.len() + 1);
                    self.seat_player(bot_id, name, Controller::Bot);
                }
                false
            }
            ReservationTick::Pending | ReservationTick::Idle => false,
        }
    }

    fn idle_timed_out(&mut self) -> bool {
        if self.broadcast_tx.receiver_count() == 0 {
            self.idle_ticks = self.idle_ticks.saturating_add(1);
        } else {
            self.idle_ticks = 0;
        }

        let tick_rate = self.app_config.tick_rate_hz.max(1) as u32;
        if self.idle_ticks >= tick_rate * IDLE_SHUTDOWN_SECS as u32 {
            warn!(room_id = %self.config.room_id, "Room idle - shutting down");
            return true;
        }

        if matches!(self.state.phase, GamePhase::MatchOver { .. }) {
            self.match_over_ticks = self.match_over_ticks.saturating_add(1);
            if self.match_over_ticks >= tick_rate * MATCH_OVER_SHUTDOWN_SECS as u32 {
                warn!(room_id = %self.config.room_id, "Match over timeout - shutting down");
                return true;
            }
        }
        false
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
        if let GamePhase::MatchOver { winner } = &current {
            self.broadcast(ServerMessage::MatchOver { winner: *winner });
        }
        self.last_phase = current;
    }

    fn broadcast_snapshot(&mut self) {
        // Nobody is listening: drop the events instead of serializing a full
        // snapshot per tick for an empty broadcast channel.
        if self.broadcast_tx.receiver_count() == 0 {
            self.state.events.clear();
            return;
        }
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
        cleanup_room(
            self.config.room_id,
            &self.config.reserved,
            self.config.invite_code.as_deref(),
            &self.room_manager,
            &self.redis,
            &self.connections,
        )
        .await;
    }
}

/// Cheap fingerprint of the obstacle set: rebuild the nav grid when it changes.
fn obstacle_signature(obstacles: &[minitank_core::sim::map::Obstacle]) -> u64 {
    let mut signature = obstacles.len() as u64;
    for obstacle in obstacles {
        signature = signature
            .wrapping_mul(31)
            .wrapping_add(obstacle.id as u64)
            .wrapping_add(obstacle.hits_remaining as u64);
    }
    signature
}

/// Remove a room and everything it owns. Shared by the normal exit path and
/// the panic guard, and by design never waits on a client: registry pushes use
/// `try_send` and the roster comes from Redis.
async fn cleanup_room(
    room_id: Uuid,
    reserved: &[Uuid],
    invite_code: Option<&str>,
    room_manager: &RoomManager,
    redis: &ConnectionManager,
    connections: &ConnectionRegistry,
) {
    room_manager.remove(room_id).await;

    let mut conn = redis.clone();
    let seated: Vec<String> = redis::cmd("SMEMBERS")
        .arg(format!("room:{room_id}:players"))
        .query_async(&mut conn)
        .await
        .unwrap_or_default();

    let mut players: Vec<Uuid> = seated
        .iter()
        .filter_map(|id| Uuid::parse_str(id).ok())
        .collect();
    players.extend_from_slice(reserved);
    players.sort_unstable();
    players.dedup();

    // Close the outbound side of every seat (claimed or merely reserved).
    for player_id in &players {
        connections
            .send(*player_id, &ServerMessage::GameOver { winner_team: None })
            .await;
        connections.remove(*player_id).await;
    }

    let mut queue = crate::matchmaking::queue::MatchmakingQueue::new(redis.clone());
    let room_state = crate::matchmaking::queue::PlayerState::in_room(room_id);
    for player_id in &players {
        let _ = queue.release_player_state(*player_id, &room_state).await;
    }

    let mut conn = redis.clone();
    let mut keys = vec![format!("room:{room_id}:players")];
    if let Some(code) = invite_code {
        keys.push(format!("invite:{code}"));
    }

    if let Err(error) = redis::cmd("DEL")
        .arg(keys)
        .query_async::<i64>(&mut conn)
        .await
    {
        warn!(
            room_id = %room_id,
            error = %error,
            "Room cleanup failed to delete Redis keys"
        );
    }

    info!(room_id = %room_id, "Room removed from registry");
}

/// Releases a room's resources if the actor task unwinds before its normal
/// cleanup path. Disarmed right before the explicit `cleanup()` call.
struct CleanupGuard {
    room_id: Uuid,
    reserved: Vec<Uuid>,
    invite_code: Option<String>,
    room_manager: RoomManager,
    redis: ConnectionManager,
    connections: ConnectionRegistry,
    armed: bool,
}

impl CleanupGuard {
    fn new(
        room_id: Uuid,
        reserved: Vec<Uuid>,
        invite_code: Option<String>,
        room_manager: RoomManager,
        redis: ConnectionManager,
        connections: ConnectionRegistry,
    ) -> Self {
        Self {
            room_id,
            reserved,
            invite_code,
            room_manager,
            redis,
            connections,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for CleanupGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let room_id = self.room_id;
        let reserved = std::mem::take(&mut self.reserved);
        let invite_code = self.invite_code.take();
        let room_manager = self.room_manager.clone();
        let redis = self.redis.clone();
        let connections = self.connections.clone();
        runtime.spawn(async move {
            cleanup_room(
                room_id,
                &reserved,
                invite_code.as_deref(),
                &room_manager,
                &redis,
                &connections,
            )
            .await;
        });
    }
}

pub fn spawn_room(
    config: RoomConfig,
    app_config: Arc<Config>,
    room_manager: RoomManager,
    redis: ConnectionManager,
    connections: ConnectionRegistry,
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
        connections,
        broadcast_tx,
    );
    tokio::spawn(actor.run());

    handle
}
