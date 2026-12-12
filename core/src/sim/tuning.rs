use serde::{Deserialize, Serialize};

/// Every gameplay constant lives here. The simulation must not contain
/// gameplay magic numbers outside this struct.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Tuning {
    /// Simulation rate. Informational for the client.
    pub tick_rate_hz: u32,
    /// Number of color slots (Classic FFA players).
    pub color_slots: u8,

    // ---- tank ----
    pub tank_radius: f32,
    pub rot_step_deg: f32,
    pub accel: f32,
    pub damping: f32,
    /// Ticks without any input before `held` is cleared.
    pub input_timeout_ticks: u32,

    // ---- shooting ----
    pub fire_cooldown: u32,
    pub rapid_fire_cooldown: u32,
    pub muzzle_offset: f32,
    pub bullet_speed: f32,
    pub bullet_radius: f32,
    pub bullet_lifetime_ticks: u32,
    pub bullet_owner_immunity_ticks: u32,
    pub bullet_substeps: u32,

    // ---- power-ups ----
    pub shield_max_ticks: u32,
    pub rapid_ticks: u32,
    pub multi_ticks: u32,
    pub multishot_spread_deg: f32,
    pub powerup_respawn_min_ticks: u32,
    pub powerup_respawn_max_ticks: u32,
    pub powerup_pickup_radius: f32,

    // ---- CTF ----
    pub ctf_respawn_ticks: u32,
    pub ctf_spawn_shield_ticks: u32,
    pub flag_return_ticks: u32,
    pub ctf_captures_to_win: u32,
    pub ctf_time_limit_ticks: u32,
    pub flag_pickup_radius: f32,
    pub flag_capture_radius: f32,
    /// Movement multiplier while carrying a flag.
    pub flag_speed_factor: f32,

    // ---- match / round ----
    pub rounds_to_win: u32,
    pub countdown_ticks: u32,
    pub round_over_ticks: u32,

    // ---- obstacles ----
    pub crate_hits: u8,
    pub crates_destructible: bool,
    pub collision_iterations: u32,

    // ---- bots ----
    pub bot: BotTuning,
}

/// Constants used by the server-side bot brain.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct BotTuning {
    /// Controller skill, 0..=1. Higher skill means a tighter aim tolerance.
    pub skill: f32,
    /// Aim tolerance at skill 1, in degrees.
    pub aim_tolerance_deg: f32,
    /// Extra tolerance at skill 0.
    pub aim_tolerance_skill_deg: f32,
    /// Chance to fire once aimed with a clear line.
    pub fire_chance: f32,
    /// Only approach targets farther than this.
    pub approach_distance: f32,
    /// Approach requires the aim error below tolerance * this factor.
    pub approach_tolerance_factor: f32,
    /// Chance to hold while approaching.
    pub approach_chance: f32,
    /// Forward look-ahead checked for hazards while approaching.
    pub hazard_lookahead: f32,

    // ---- navigation (Bots v2) ----
    /// Navigation grid cell size, in world pixels.
    pub nav_cell_size: f32,
    /// Recompute the A* path at most this often.
    pub path_recompute_ticks: u32,
    /// A* expansion cap (keeps a tick bounded).
    pub path_max_nodes: u32,
    /// A waypoint counts as reached within this distance.
    pub waypoint_radius: f32,
    /// Never hold when this far ahead crosses a hazard or a blocked cell.
    pub hold_clearance: f32,
    /// Longest firing distance with a clear line.
    pub los_range: f32,
    /// Reaction delay in ticks at skill 0 (shrinks with skill).
    pub reaction_ticks: u32,
    /// Clearance used when predicting incoming bullets.
    pub evade_margin: f32,
    /// Ticks of bullet motion predicted for evasion.
    pub evade_horizon: u32,
    /// Ticks spent released after deciding to evade.
    pub evade_cooldown_ticks: u32,
    /// Press-rate factor added to skill.
    pub press_skill_bonus: f32,
    /// Evade chance at skill 0.
    pub evade_base_chance: f32,
    /// Extra evade chance at skill 1.
    pub evade_skill_chance: f32,
    /// Clearance kept between the tank and a hazard when thrusting.
    pub hazard_margin: f32,
    /// Only face an enemy for combat within this distance; farther away the
    /// navigation target wins.
    pub fight_range: f32,

    // ---- crowd handling ----
    /// Extra clearance kept from other tanks when thrusting.
    pub tank_margin: f32,
    /// Ticks of pushing with almost no progress before unsticking.
    pub stuck_window_ticks: u32,
    /// Moving less than this over the window counts as stuck.
    pub stuck_distance: f32,
    /// Ticks spent released (idle spin) to escape a crowd.
    pub unstick_ticks: u32,
}

impl Default for BotTuning {
    fn default() -> Self {
        Self {
            skill: 0.6,
            aim_tolerance_deg: 6.0,
            aim_tolerance_skill_deg: 18.0,
            fire_chance: 0.25,
            approach_distance: 120.0,
            approach_tolerance_factor: 2.0,
            approach_chance: 0.6,
            hazard_lookahead: 60.0,
            nav_cell_size: 32.0,
            path_recompute_ticks: 8,
            path_max_nodes: 3000,
            waypoint_radius: 24.0,
            hold_clearance: 60.0,
            los_range: 720.0,
            reaction_ticks: 10,
            evade_margin: 28.0,
            evade_horizon: 6,
            evade_cooldown_ticks: 8,
            press_skill_bonus: 0.3,
            evade_base_chance: 0.25,
            evade_skill_chance: 0.75,
            hazard_margin: 0.0,
            fight_range: 320.0,
            tank_margin: 4.0,
            stuck_window_ticks: 45,
            stuck_distance: 6.0,
            unstick_ticks: 24,
        }
    }
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            tick_rate_hz: 30,
            color_slots: 4,

            tank_radius: 22.0,
            rot_step_deg: 7.0,
            accel: 0.88,
            damping: 0.857,
            input_timeout_ticks: 10,

            fire_cooldown: 6,
            rapid_fire_cooldown: 2,
            muzzle_offset: 24.0,
            bullet_speed: 20.0,
            bullet_radius: 3.0,
            bullet_lifetime_ticks: 120,
            bullet_owner_immunity_ticks: 3,
            bullet_substeps: 4,

            shield_max_ticks: 300,
            rapid_ticks: 240,
            multi_ticks: 240,
            multishot_spread_deg: 12.0,
            powerup_respawn_min_ticks: 300,
            powerup_respawn_max_ticks: 600,
            powerup_pickup_radius: 20.0,

            ctf_respawn_ticks: 120,
            ctf_spawn_shield_ticks: 60,
            flag_return_ticks: 300,
            ctf_captures_to_win: 3,
            ctf_time_limit_ticks: 9000,
            flag_pickup_radius: 24.0,
            flag_capture_radius: 32.0,
            flag_speed_factor: 0.9,

            rounds_to_win: 3,
            countdown_ticks: 150,
            round_over_ticks: 90,

            crate_hits: 3,
            crates_destructible: true,
            collision_iterations: 2,

            bot: BotTuning::default(),
        }
    }
}

impl Tuning {
    /// Invariants the simulation relies on. Called when a room actor starts.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.powerup_respawn_min_ticks == 0 || self.powerup_respawn_max_ticks == 0 {
            return Err("powerup respawn min/max ticks must be greater than zero");
        }
        if self.powerup_respawn_min_ticks > self.powerup_respawn_max_ticks {
            return Err("powerup respawn min ticks must not exceed max ticks");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_tuning_is_valid() {
        assert!(Tuning::default().validate().is_ok());
    }

    #[test]
    fn zero_powerup_respawn_is_rejected() {
        let tuning = Tuning {
            powerup_respawn_min_ticks: 0,
            ..Default::default()
        };
        assert!(tuning.validate().is_err());

        let tuning = Tuning {
            powerup_respawn_max_ticks: 0,
            ..Default::default()
        };
        assert!(tuning.validate().is_err());
    }
}
