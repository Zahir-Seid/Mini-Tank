use serde::{Deserialize, Serialize};

use super::math::Vec2;
use super::rng::SplitMix64;
use super::tuning::Tuning;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum PowerUpKind {
    Shield,
    RapidFire,
    MultiShot,
}

impl PowerUpKind {
    const ALL: [PowerUpKind; 3] = [
        PowerUpKind::Shield,
        PowerUpKind::RapidFire,
        PowerUpKind::MultiShot,
    ];

    pub fn duration_ticks(self, tuning: &Tuning) -> u32 {
        match self {
            PowerUpKind::Shield => tuning.shield_max_ticks,
            PowerUpKind::RapidFire => tuning.rapid_ticks,
            PowerUpKind::MultiShot => tuning.multi_ticks,
        }
    }

    /// Pick a kind using the simulation PRNG. This is the only source of
    /// power-up randomness, so replays stay deterministic.
    pub fn random(rng: &mut SplitMix64) -> Self {
        let index = rng.range_u32(0, (Self::ALL.len() - 1) as u32);
        Self::ALL[index as usize]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PowerUp {
    /// Deterministic entity id.
    pub id: u32,
    pub kind: PowerUpKind,
    pub position: Vec2,
    pub active: bool,
    /// Ticks until this spot respawns after being collected.
    pub respawn_ticks: u32,
}

impl PowerUp {
    pub fn new(id: u32, kind: PowerUpKind, position: Vec2) -> Self {
        Self {
            id,
            kind,
            position,
            active: true,
            respawn_ticks: 0,
        }
    }

    pub fn collect(&mut self, tuning: &Tuning, rng: &mut SplitMix64) {
        self.active = false;
        self.respawn_ticks = rng.range_u32(
            tuning.powerup_respawn_min_ticks,
            tuning.powerup_respawn_max_ticks,
        );
    }

    /// Tick a respawning spot. When it becomes active again, its kind is
    /// rerolled from the seeded PRNG.
    pub fn tick(&mut self, rng: &mut SplitMix64) {
        if !self.active && self.respawn_ticks > 0 {
            self.respawn_ticks -= 1;
            if self.respawn_ticks == 0 {
                self.active = true;
                self.kind = PowerUpKind::random(rng);
            }
        }
    }
}
