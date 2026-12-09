use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::math::{Vec2, forward, wrap_deg};
use super::tuning::Tuning;

/// Screen-space point. Kept as an alias so existing imports keep working.
pub use super::math::Vec2 as Position;

/// One-button input from a client (or bot).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Input {
    pub button: bool,
    pub press_seq: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum PlayerStatus {
    Alive,
    /// `respawn_ticks = None` means no respawn (Classic),
    /// `Some(n)` counts down to a CTF respawn.
    Dead {
        respawn_ticks: Option<u32>,
    },
    /// The human connection is gone. The tank stays in play during the
    /// reconnect grace window and can be taken over by a bot afterwards.
    Disconnected,
}

/// Who drives a tank. This is deliberately separate from `PlayerStatus`:
/// a bot can be dead and waiting to respawn in CTF, and a disconnected
/// human's tank can still be alive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum Controller {
    Human,
    Bot,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Player {
    /// Player identity (stable across reconnects).
    pub id: Uuid,
    pub username: String,
    /// Unique slot in the room, `0..max_players` (0..=3 Classic, 0..=5 CTF).
    pub seat: u8,
    /// Tank color. Classic: equals the seat (0..=3). CTF: the team color
    /// (0 = Red, 1 = Blue).
    pub color_slot: u8,
    /// `Some(0|1)` in CTF, `None` in Classic.
    pub team: Option<u8>,
    pub status: PlayerStatus,
    pub controller: Controller,
    pub position: Position,
    /// Degrees, 0 = facing down, positive = clockwise on screen.
    pub rotation_deg: f32,
    pub velocity: Vec2,
    /// +1 or -1: idle spin direction.
    pub spin_dir: i8,
    /// Current button state (held this tick).
    pub held: bool,
    /// Ticks since the last input sample. `held` clears after
    /// `Tuning::input_timeout_ticks` with no input.
    pub input_age: u32,
    /// Highest press sequence already consumed. Monotonic for the whole
    /// connection/match: never reset, so stale messages cannot fire.
    pub last_press_seq: u32,
    pub fire_cooldown: u32,
    pub shield_ticks: u32,
    pub rapid_ticks: u32,
    pub multi_ticks: u32,
    pub kills: u32,
    pub deaths: u32,
    /// Team id of the flag being carried (0 or 1).
    pub carrying_flag: Option<u8>,
}

impl Player {
    /// `seat` is the unique room slot. Color is derived: Classic uses the
    /// seat, CTF uses the team.
    pub fn new(id: Uuid, username: String, seat: u8, team: Option<u8>, position: Position) -> Self {
        let color_slot = team.unwrap_or(seat);
        let spin_dir = if color_slot.is_multiple_of(2) { 1 } else { -1 };
        Self {
            id,
            username,
            seat,
            color_slot,
            team,
            status: PlayerStatus::Alive,
            controller: Controller::Human,
            position,
            rotation_deg: 0.0,
            velocity: Vec2::ZERO,
            spin_dir,
            held: false,
            input_age: 0,
            last_press_seq: 0,
            fire_cooldown: 0,
            shield_ticks: 0,
            rapid_ticks: 0,
            multi_ticks: 0,
            kills: 0,
            deaths: 0,
            carrying_flag: None,
        }
    }

    pub fn is_alive(&self) -> bool {
        !self.is_dead()
    }

    pub fn is_bot(&self) -> bool {
        matches!(self.controller, Controller::Bot)
    }

    pub fn is_human(&self) -> bool {
        matches!(self.controller, Controller::Human)
    }

    pub fn is_dead(&self) -> bool {
        matches!(self.status, PlayerStatus::Dead { .. })
    }

    pub fn is_disconnected(&self) -> bool {
        matches!(self.status, PlayerStatus::Disconnected)
    }

    /// Static wreck: a dead tank in Classic still blocks and absorbs bullets.
    pub fn is_wreck(&self) -> bool {
        self.is_dead()
    }

    pub fn has_shield(&self) -> bool {
        self.shield_ticks > 0
    }

    /// Apply one input sample. Returns `true` on a fire edge
    /// (a `press_seq` we have not consumed yet). A new `press_seq` fires
    /// even when `button` is false: the press edge is the sequence bump.
    pub fn apply_input(&mut self, button: bool, press_seq: u32) -> bool {
        let fire = press_seq > self.last_press_seq;
        if fire {
            self.last_press_seq = press_seq;
        }
        self.held = button;
        self.input_age = 0;
        fire
    }

    /// Advance movement/spin for one tick. `speed_factor` is 0.9 while
    /// carrying a flag, 1.0 otherwise.
    pub fn step_movement(&mut self, tuning: &Tuning, speed_factor: f32) {
        if self.held {
            let thrust = forward(self.rotation_deg) * (tuning.accel * speed_factor);
            self.velocity += thrust;
            self.velocity *= tuning.damping;
        } else {
            self.rotation_deg =
                wrap_deg(self.rotation_deg + tuning.rot_step_deg * self.spin_dir as f32);
            self.velocity = Vec2::ZERO;
        }
    }

    /// Must be called when the button goes from held to released,
    /// after `step_movement` (which rotates once with the old spin).
    pub fn on_release(&mut self) {
        self.velocity = Vec2::ZERO;
        self.spin_dir = -self.spin_dir;
    }

    pub fn kill(&mut self, respawn_ticks: Option<u32>) {
        self.deaths += 1;
        self.held = false;
        self.velocity = Vec2::ZERO;
        self.carrying_flag = None;
        self.shield_ticks = 0;
        self.rapid_ticks = 0;
        self.multi_ticks = 0;
        self.status = PlayerStatus::Dead { respawn_ticks };
    }

    pub fn respawn(&mut self, position: Position, shield_ticks: u32) {
        self.position = position;
        self.rotation_deg = 0.0;
        self.velocity = Vec2::ZERO;
        self.held = false;
        // Only a reconnect clears `Disconnected`.
        if !self.is_disconnected() {
            self.status = PlayerStatus::Alive;
        }
        self.shield_ticks = shield_ticks;
    }

    pub fn tick_timers(&mut self) {
        self.fire_cooldown = self.fire_cooldown.saturating_sub(1);
        self.shield_ticks = self.shield_ticks.saturating_sub(1);
        self.rapid_ticks = self.rapid_ticks.saturating_sub(1);
        self.multi_ticks = self.multi_ticks.saturating_sub(1);
    }

    pub fn fire_cooldown_for(&self, tuning: &Tuning) -> u32 {
        if self.rapid_ticks > 0 {
            tuning.rapid_fire_cooldown
        } else {
            tuning.fire_cooldown
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_player() -> Player {
        Player::new(
            Uuid::from_u128(1),
            "tester".to_string(),
            0,
            None,
            Vec2::ZERO,
        )
    }

    #[test]
    fn color_comes_from_seat_in_classic_and_team_in_ctf() {
        let classic = Player::new(
            Uuid::from_u128(1),
            "classic".to_string(),
            2,
            None,
            Vec2::ZERO,
        );
        assert_eq!(classic.seat, 2);
        assert_eq!(classic.color_slot, 2);

        let ctf = Player::new(
            Uuid::from_u128(2),
            "ctf".to_string(),
            3,
            Some(1),
            Vec2::ZERO,
        );
        assert_eq!(ctf.seat, 3);
        assert_eq!(ctf.color_slot, 1, "CTF color comes from the team");
    }

    #[test]
    fn respawn_never_clears_disconnected() {
        let mut player = test_player();
        player.status = PlayerStatus::Disconnected;

        player.respawn(Vec2::new(5.0, 5.0), 3);

        assert!(
            player.is_disconnected(),
            "only a reconnect may clear the disconnected state"
        );
        assert_eq!(player.shield_ticks, 3);
    }

    #[test]
    fn disconnected_tank_is_alive_and_controller_is_independent() {
        let mut player = test_player();
        player.status = PlayerStatus::Disconnected;

        assert!(player.is_alive());
        assert!(player.is_disconnected());
        assert!(player.is_human());

        player.controller = Controller::Bot;
        assert!(player.is_bot());

        player.kill(None);
        assert!(player.is_dead());
        assert!(!player.is_alive());
        assert!(
            player.is_bot(),
            "killing a bot must not change its controller"
        );
    }

    #[test]
    fn respawn_restores_life_but_keeps_controller() {
        let mut player = test_player();
        player.controller = Controller::Bot;
        player.kill(Some(10));

        player.respawn(Vec2::new(5.0, 5.0), 3);

        assert!(player.is_alive());
        assert!(player.is_bot());
        assert_eq!(player.shield_ticks, 3);
    }
}
