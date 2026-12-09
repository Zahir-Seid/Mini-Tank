use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::math::Vec2;
use super::player::Position;
use super::tuning::Tuning;

/// A tank shell. Entity ids are deterministic `u32` counters.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Bullet {
    pub id: u32,
    /// Player identity of the shooter.
    pub owner: Uuid,
    /// Color slot of the shooter (for client FX).
    pub owner_slot: u8,
    pub position: Position,
    pub velocity: Vec2,
    pub age: u32,
    pub lifetime: u32,
}

impl Bullet {
    pub fn new(
        id: u32,
        owner: Uuid,
        owner_slot: u8,
        position: Position,
        direction: Vec2,
        tuning: &Tuning,
    ) -> Self {
        Self {
            id,
            owner,
            owner_slot,
            position,
            velocity: direction.normalized() * tuning.bullet_speed,
            age: 0,
            lifetime: tuning.bullet_lifetime_ticks,
        }
    }

    /// Move by one sub-step of the given length.
    pub fn advance(&mut self, step: Vec2) {
        self.position += step;
    }

    /// Advance the lifetime counter by one simulation tick.
    pub fn tick_age(&mut self) {
        self.age += 1;
    }

    pub fn is_expired(&self) -> bool {
        self.age >= self.lifetime
    }

    pub fn is_owner_immune(&self, tuning: &Tuning) -> bool {
        self.age < tuning.bullet_owner_immunity_ticks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_bullet() -> Bullet {
        Bullet::new(
            1,
            Uuid::from_u128(1),
            0,
            Vec2::ZERO,
            Vec2::new(0.0, 1.0),
            &Tuning::default(),
        )
    }

    #[test]
    fn owner_immunity_lasts_three_ticks() {
        let tuning = Tuning::default();
        let mut bullet = test_bullet();

        for _ in 0..3 {
            assert!(bullet.is_owner_immune(&tuning));
            bullet.tick_age();
        }
        assert!(!bullet.is_owner_immune(&tuning));
    }

    #[test]
    fn bullet_expires_at_lifetime() {
        let tuning = Tuning::default();
        let mut bullet = test_bullet();

        for _ in 0..tuning.bullet_lifetime_ticks {
            assert!(!bullet.is_expired());
            bullet.tick_age();
        }
        assert!(bullet.is_expired());
    }
}
