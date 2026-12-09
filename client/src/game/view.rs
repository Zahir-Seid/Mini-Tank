//! `MatchView`: everything the client knows about the current match.

use std::collections::VecDeque;

use minitank_core::protocol::snapshot::{RoomStateDto, ScoresDto, SnapshotDto};
use minitank_core::sim::phase::GamePhase;

use super::events::FxState;

/// Snapshots kept for interpolation.
pub const RING_SIZE: usize = 8;
/// Render this many ticks behind the newest snapshot.
pub const INTERP_DELAY_TICKS: f64 = 2.0;
/// Server simulation rate; the client clock advances at this rate.
pub const TICK_RATE_HZ: f64 = 30.0;

pub struct MatchView {
    pub room: RoomStateDto,
    pub scores: ScoresDto,
    pub phase: GamePhase,
    pub round: u32,
    /// Ordered oldest to newest, capped at [`RING_SIZE`].
    pub snapshots: VecDeque<SnapshotDto>,
    pub latest_tick: u64,
    /// Interpolated clock, in ticks.
    pub render_tick: f64,
    pub fx: FxState,
    pub received: u32,
    pub last_snapshot_bytes: usize,
}

impl MatchView {
    pub fn new(room: RoomStateDto) -> Self {
        let scores = ScoresDto {
            round_wins: vec![0; room.tuning.color_slots as usize],
            captures: vec![0, 2],
            ctf_ticks: 0,
        };
        Self {
            room,
            scores,
            phase: GamePhase::Waiting,
            round: 1,
            snapshots: VecDeque::new(),
            latest_tick: 0,
            render_tick: 0.0,
            fx: FxState::default(),
            received: 0,
            last_snapshot_bytes: 0,
        }
    }

    /// Accept a snapshot if it is newer than everything seen so far. Stale
    /// snapshots are dropped before their events can be applied twice.
    pub fn push(&mut self, snapshot: SnapshotDto, bytes: usize) -> bool {
        if snapshot.tick <= self.latest_tick && self.received > 0 {
            return false;
        }
        self.latest_tick = snapshot.tick;
        self.phase = snapshot.phase.clone();
        self.round = snapshot.round;
        self.scores = snapshot.scores.clone();
        self.last_snapshot_bytes = bytes;
        self.received += 1;

        // Events are applied exactly once, even if this snapshot is dropped
        // from the ring before it is ever rendered.
        let previous_bullets: std::collections::HashSet<u32> = self
            .snapshots
            .back()
            .map(|snap| snap.bullets.iter().map(|bullet| bullet.id).collect())
            .unwrap_or_default();
        self.fx.apply(snapshot.tick, &snapshot.events);
        for bullet in &snapshot.bullets {
            if !previous_bullets.contains(&bullet.id) {
                self.fx.muzzle(snapshot.tick, bullet.position);
            }
        }

        let position = self
            .snapshots
            .iter()
            .position(|queued| queued.tick > snapshot.tick)
            .unwrap_or(self.snapshots.len());
        self.snapshots.insert(position, snapshot);
        while self.snapshots.len() > RING_SIZE {
            self.snapshots.pop_front();
        }

        if self.render_tick <= 0.0 {
            self.render_tick = (self.latest_tick as f64 - INTERP_DELAY_TICKS).max(0.0);
        }
        true
    }

    /// Advance the render clock by `dt` seconds and nudge it toward the
    /// target by at most 10 percent of the gap.
    pub fn advance(&mut self, dt: f64) {
        if self.received == 0 {
            return;
        }
        let target = (self.latest_tick as f64 - INTERP_DELAY_TICKS).max(0.0);
        self.render_tick += dt * TICK_RATE_HZ;
        let gap = target - self.render_tick;
        self.render_tick += gap * 0.1;
        self.render_tick = self.render_tick.max(0.0);
    }

    /// Add a player announced by `player_joined`.
    pub fn add_player(&mut self, id: uuid::Uuid, username: String) {
        if self.room.players.iter().any(|player| player.id == id) {
            return;
        }
        let color_slot = (0..self.room.tuning.color_slots)
            .find(|slot| {
                !self
                    .room
                    .players
                    .iter()
                    .any(|player| player.color_slot == *slot)
            })
            .unwrap_or(self.room.players.len() as u8);
        self.room
            .players
            .push(minitank_core::protocol::snapshot::PlayerInfoDto {
                id,
                username,
                color_slot,
                team: None,
            });
    }

    /// Remove a player announced by `player_left`.
    pub fn remove_player(&mut self, id: uuid::Uuid) {
        self.room.players.retain(|player| player.id != id);
    }

    /// A reconnected socket is already in the roster; snapshots carry the
    /// authoritative `disconnected` flag, so nothing else to do here.
    pub fn mark_reconnected(&mut self, _id: uuid::Uuid) {}

    /// The interpolated tank for `id` at the current render tick.
    pub fn tank_at(&self, id: uuid::Uuid) -> Option<super::interp::TankView> {
        super::interp::tanks_at(&self.snapshots, self.render_tick)
            .into_iter()
            .find(|tank| tank.id == id)
    }

    /// How many ticks of interpolation buffer are in use.
    pub fn interpolation_depth(&self) -> f64 {
        (self.latest_tick as f64 - self.render_tick).max(0.0)
    }

    pub fn is_match_over(&self) -> bool {
        matches!(self.phase, GamePhase::MatchOver { .. })
    }

    /// Short phase banner for the HUD.
    pub fn phase_label(&self) -> String {
        match &self.phase {
            GamePhase::Waiting => "Waiting for players".to_string(),
            GamePhase::Countdown { ticks_remaining } => {
                format!("Starting in {}", ticks_remaining.div_ceil(30))
            }
            GamePhase::InProgress => format!("Round {}", self.round),
            GamePhase::RoundOver { .. } => "Round over".to_string(),
            GamePhase::MatchOver { .. } => "Match over".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use minitank_core::protocol::snapshot::ScoresDto;
    use minitank_core::sim::phase::RoundWinner;
    use minitank_core::sim::state::GameEvent;

    fn room() -> RoomStateDto {
        serde_json::from_str(include_str!(
            "../../../core/tests/fixtures/server_room_state.json"
        ))
        .map(
            |message: minitank_core::protocol::messages::ServerMessage| match message {
                minitank_core::protocol::messages::ServerMessage::RoomState { state, .. } => state,
                _ => unreachable!(),
            },
        )
        .expect("room_state fixture")
    }

    fn snapshot(tick: u64, events: Vec<GameEvent>) -> SnapshotDto {
        SnapshotDto {
            tick,
            phase: GamePhase::InProgress,
            round: 1,
            tanks: Vec::new(),
            bullets: Vec::new(),
            powerups: Vec::new(),
            flags: Vec::new(),
            scores: ScoresDto {
                round_wins: vec![0, 0, 0, 0],
                captures: vec![0, 0],
                ctf_ticks: 0,
            },
            events,
        }
    }

    fn hit() -> GameEvent {
        GameEvent::BulletHit {
            position: minitank_core::sim::math::Vec2::new(1.0, 2.0),
        }
    }

    #[test]
    fn stale_snapshots_are_dropped_and_events_apply_once() {
        let mut view = MatchView::new(room());
        assert!(view.push(snapshot(10, vec![hit()]), 100));
        assert!(
            !view.push(snapshot(10, vec![hit()]), 100),
            "same tick is stale"
        );
        assert!(
            !view.push(snapshot(9, vec![hit()]), 100),
            "older tick is stale"
        );
        assert_eq!(view.fx.applied, 1);
        assert_eq!(view.received, 1);
        assert_eq!(view.latest_tick, 10);
    }

    #[test]
    fn ring_is_capped_and_ordered() {
        let mut view = MatchView::new(room());
        for tick in 1..=12 {
            view.push(snapshot(tick, Vec::new()), 10);
        }
        assert_eq!(view.snapshots.len(), RING_SIZE);
        let ticks: Vec<u64> = view.snapshots.iter().map(|s| s.tick).collect();
        assert_eq!(ticks, vec![5, 6, 7, 8, 9, 10, 11, 12]);
    }

    #[test]
    fn advance_nudges_at_most_ten_percent() {
        let mut view = MatchView::new(room());
        view.push(snapshot(100, Vec::new()), 10);
        view.render_tick = 50.0;
        view.advance(0.0);
        // target = 98, gap = 48, nudge = 4.8
        assert!((view.render_tick - 54.8).abs() < 1e-6);
    }

    #[test]
    fn match_over_phase_is_detected() {
        let mut view = MatchView::new(room());
        let mut over = snapshot(5, Vec::new());
        over.phase = GamePhase::MatchOver {
            winner: RoundWinner::Draw,
        };
        view.push(over, 10);
        assert!(view.is_match_over());
        assert_eq!(view.phase_label(), "Match over");
    }
}
