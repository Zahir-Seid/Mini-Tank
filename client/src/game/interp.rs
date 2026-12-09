//! Interpolation between authoritative snapshots. Pure functions, no I/O.
//!
//! Tanks interpolate between the two snapshots around the render tick
//! (shortest-angle rotation, snap on respawn-sized jumps). Bullets extrapolate
//! along their velocity because they live for a handful of ticks.

use std::collections::VecDeque;

use minitank_core::protocol::snapshot::{BulletDto, SnapshotDto, TankDto};
use minitank_core::sim::math::Vec2;

/// A position jump larger than this means respawn/teleport: snap, don't slide.
pub const SNAP_DISTANCE: f32 = 100.0;

#[derive(Debug, Clone, PartialEq)]
pub struct TankView {
    pub id: uuid::Uuid,
    pub color_slot: u8,
    pub team: Option<u8>,
    pub position: Vec2,
    pub rotation_deg: f32,
    pub alive: bool,
    pub disconnected: bool,
    pub bot: bool,
    pub shield: bool,
    pub shield_ticks: u32,
    pub rapid_ticks: u32,
    pub multi_ticks: u32,
    pub carrying_flag: Option<u8>,
    pub kills: u32,
    pub deaths: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BulletView {
    pub id: u32,
    pub owner_slot: u8,
    pub position: Vec2,
    pub velocity: Vec2,
}

/// Shortest signed rotation from `from` to `to`, in degrees.
pub fn shortest_angle_delta(from: f32, to: f32) -> f32 {
    let mut delta = (to - from) % 360.0;
    if delta > 180.0 {
        delta -= 360.0;
    } else if delta < -180.0 {
        delta += 360.0;
    }
    delta
}

pub fn lerp_angle(from: f32, to: f32, t: f32) -> f32 {
    from + shortest_angle_delta(from, to) * t
}

pub fn lerp_vec(from: Vec2, to: Vec2, t: f32) -> Vec2 {
    Vec2::new(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t)
}

/// The snapshots around `render_tick` plus the interpolation factor.
/// Snapshots are ordered oldest to newest.
pub fn bracket(
    snapshots: &VecDeque<SnapshotDto>,
    render_tick: f64,
) -> Option<(&SnapshotDto, &SnapshotDto, f32)> {
    let oldest = snapshots.front()?;
    let mut older = oldest;
    for snapshot in snapshots {
        if snapshot.tick as f64 <= render_tick {
            older = snapshot;
        } else {
            break;
        }
    }
    let newer = snapshots
        .iter()
        .find(|snapshot| snapshot.tick > older.tick)
        .unwrap_or(older);
    let span = (newer.tick - older.tick) as f64;
    let t = if span > 0.0 {
        ((render_tick - older.tick as f64) / span).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    Some((older, newer, t))
}

fn tank_view(tank: &TankDto, position: Vec2, rotation_deg: f32) -> TankView {
    TankView {
        id: tank.id,
        color_slot: tank.color_slot,
        team: tank.team,
        position,
        rotation_deg,
        alive: tank.alive,
        disconnected: tank.disconnected,
        bot: tank.bot,
        shield: tank.shield,
        shield_ticks: tank.shield_ticks,
        rapid_ticks: tank.rapid_ticks,
        multi_ticks: tank.multi_ticks,
        carrying_flag: tank.carrying_flag,
        kills: tank.kills,
        deaths: tank.deaths,
    }
}

/// Interpolated tanks at `render_tick`.
pub fn tanks_at(snapshots: &VecDeque<SnapshotDto>, render_tick: f64) -> Vec<TankView> {
    let Some((older, newer, t)) = bracket(snapshots, render_tick) else {
        return Vec::new();
    };
    newer
        .tanks
        .iter()
        .map(|tank| {
            let previous = older.tanks.iter().find(|other| other.id == tank.id);
            match previous {
                Some(previous) if previous.position.distance(tank.position) > SNAP_DISTANCE => {
                    tank_view(tank, tank.position, tank.rotation_deg)
                }
                Some(previous) => tank_view(
                    tank,
                    lerp_vec(previous.position, tank.position, t),
                    lerp_angle(previous.rotation_deg, tank.rotation_deg, t),
                ),
                None => tank_view(tank, tank.position, tank.rotation_deg),
            }
        })
        .collect()
}

/// Bullets extrapolated from the newest snapshot at or before `render_tick`.
pub fn bullets_at(snapshots: &VecDeque<SnapshotDto>, render_tick: f64) -> Vec<BulletView> {
    let Some(newest) = snapshots.back() else {
        return Vec::new();
    };
    let base = snapshots
        .iter()
        .rev()
        .find(|snapshot| (snapshot.tick as f64) <= render_tick)
        .unwrap_or(newest);
    let ahead = (render_tick - base.tick as f64).max(0.0) as f32;
    base.bullets
        .iter()
        .map(|bullet| bullet_view(bullet, ahead))
        .collect()
}

fn bullet_view(bullet: &BulletDto, ahead: f32) -> BulletView {
    BulletView {
        id: bullet.id,
        owner_slot: bullet.owner_slot,
        position: Vec2::new(
            bullet.position.x + bullet.velocity.x * ahead,
            bullet.position.y + bullet.velocity.y * ahead,
        ),
        velocity: bullet.velocity,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use minitank_core::protocol::snapshot::ScoresDto;
    use minitank_core::sim::phase::GamePhase;
    use uuid::Uuid;

    fn tank(id: u128, x: f32, y: f32, rotation_deg: f32) -> TankDto {
        TankDto {
            id: Uuid::from_u128(id),
            color_slot: 0,
            team: None,
            position: Vec2::new(x, y),
            rotation_deg,
            velocity: Vec2::ZERO,
            alive: true,
            disconnected: false,
            bot: false,
            shield: false,
            rapid_fire: false,
            multi_shot: false,
            shield_ticks: 0,
            rapid_ticks: 0,
            multi_ticks: 0,
            carrying_flag: None,
            kills: 0,
            deaths: 0,
            ack_seq: 0,
        }
    }

    fn snapshot(tick: u64, tanks: Vec<TankDto>, bullets: Vec<BulletDto>) -> SnapshotDto {
        SnapshotDto {
            tick,
            phase: GamePhase::InProgress,
            round: 1,
            tanks,
            bullets,
            powerups: Vec::new(),
            flags: Vec::new(),
            scores: ScoresDto {
                round_wins: vec![0, 0, 0, 0],
                captures: vec![0, 0],
                ctf_ticks: 0,
            },
            events: Vec::new(),
        }
    }

    fn ring(snapshots: Vec<SnapshotDto>) -> VecDeque<SnapshotDto> {
        snapshots.into_iter().collect()
    }

    #[test]
    fn interpolates_between_snapshots() {
        let ring = ring(vec![
            snapshot(10, vec![tank(1, 0.0, 0.0, 0.0)], vec![]),
            snapshot(11, vec![tank(1, 10.0, 20.0, 90.0)], vec![]),
        ]);
        let tanks = tanks_at(&ring, 10.5);
        assert_eq!(tanks.len(), 1);
        assert_eq!(tanks[0].position, Vec2::new(5.0, 10.0));
        assert_eq!(tanks[0].rotation_deg, 45.0);
    }

    #[test]
    fn snaps_on_respawn_sized_jumps() {
        let ring = ring(vec![
            snapshot(10, vec![tank(1, 0.0, 0.0, 0.0)], vec![]),
            snapshot(11, vec![tank(1, 500.0, 0.0, 180.0)], vec![]),
        ]);
        let tanks = tanks_at(&ring, 10.5);
        assert_eq!(tanks[0].position, Vec2::new(500.0, 0.0));
        assert_eq!(tanks[0].rotation_deg, 180.0);
    }

    #[test]
    fn rotation_takes_the_shortest_path() {
        assert_eq!(shortest_angle_delta(350.0, 10.0), 20.0);
        assert_eq!(shortest_angle_delta(10.0, 350.0), -20.0);
        assert_eq!(lerp_angle(350.0, 10.0, 0.5), 360.0);
    }

    #[test]
    fn bullets_extrapolate_with_velocity() {
        let ring = ring(vec![snapshot(
            10,
            vec![],
            vec![BulletDto {
                id: 7,
                owner_slot: 0,
                position: Vec2::new(0.0, 0.0),
                velocity: Vec2::new(2.0, -1.0),
            }],
        )]);
        let bullets = bullets_at(&ring, 10.5);
        assert_eq!(bullets[0].position, Vec2::new(1.0, -0.5));
    }

    #[test]
    fn empty_ring_is_empty() {
        assert!(tanks_at(&ring(vec![]), 1.0).is_empty());
        assert!(bullets_at(&ring(vec![]), 1.0).is_empty());
    }
}
