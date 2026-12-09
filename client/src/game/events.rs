//! Events from every snapshot are applied exactly once, even for snapshots
//! that rendering will skip.

use minitank_core::sim::state::GameEvent;

/// Simple visual effects with a lifetime in ticks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FxKind {
    Explosion,
    Hit,
    Muzzle,
    Pickup,
    Flag,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fx {
    pub kind: FxKind,
    pub position: Option<minitank_core::sim::math::Vec2>,
    pub born_tick: u64,
    pub ttl: u32,
}

impl Fx {
    pub fn age(&self, tick: u64) -> u32 {
        tick.saturating_sub(self.born_tick) as u32
    }

    pub fn is_alive(&self, tick: u64) -> bool {
        self.age(tick) < self.ttl
    }
}

#[derive(Debug, Default)]
pub struct FxState {
    pub items: Vec<Fx>,
    /// Total events applied, for tests and the debug overlay.
    pub applied: u64,
    /// Events per kind, for tests.
    pub counts: [u64; 5],
}

impl FxState {
    /// A fresh bullet: short muzzle flash at its spawn point.
    pub fn muzzle(&mut self, tick: u64, position: minitank_core::sim::math::Vec2) {
        self.counts[2] += 1;
        self.items.push(Fx {
            kind: FxKind::Muzzle,
            position: Some(position),
            born_tick: tick,
            ttl: 4,
        });
    }

    /// Apply one snapshot's events once. Callers must only pass each snapshot
    /// once (the view drops stale ticks before calling this).
    pub fn apply(&mut self, tick: u64, events: &[GameEvent]) {
        for event in events {
            self.applied += 1;
            let fx = match event {
                GameEvent::TankDestroyed { position, .. } => Fx {
                    kind: FxKind::Explosion,
                    position: Some(*position),
                    born_tick: tick,
                    ttl: 20,
                },
                GameEvent::BulletHit { position } => Fx {
                    kind: FxKind::Hit,
                    position: Some(*position),
                    born_tick: tick,
                    ttl: 8,
                },
                GameEvent::PowerupPicked { .. } => Fx {
                    kind: FxKind::Pickup,
                    position: None,
                    born_tick: tick,
                    ttl: 12,
                },
                GameEvent::FlagPicked { .. }
                | GameEvent::FlagDropped { .. }
                | GameEvent::FlagReturned { .. }
                | GameEvent::FlagCaptured { .. } => Fx {
                    kind: FxKind::Flag,
                    position: None,
                    born_tick: tick,
                    ttl: 15,
                },
                _ => continue,
            };
            let index = match fx.kind {
                FxKind::Explosion => 0,
                FxKind::Hit => 1,
                FxKind::Muzzle => 2,
                FxKind::Pickup => 3,
                FxKind::Flag => 4,
            };
            self.counts[index] += 1;
            self.items.push(fx);
        }
        // Keep only live effects; the list is bounded by the ring size.
        self.items.retain(|fx| fx.is_alive(tick));
    }
}
