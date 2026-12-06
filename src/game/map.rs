use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::collision::{circle_aabb, circle_circle, segment_aabb, segment_circle, Contact};
use super::math::Vec2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ObstacleKind {
    /// Static box. Blocks tanks and bullets.
    Wall,
    /// Static circle. Blocks tanks and bullets.
    Pillar,
    /// Static box. Blocks both; destructible when tuning allows.
    Crate,
    /// Static circle. Kills tanks on touch; bullets pass through.
    Hazard,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ObstacleShape {
    Box { half: Vec2 },
    Circle { radius: f32 },
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Obstacle {
    /// Assigned deterministically by `GameState` at map load.
    pub id: u32,
    pub kind: ObstacleKind,
    pub position: Vec2,
    pub shape: ObstacleShape,
    /// Crate hit points remaining (unused for other kinds).
    pub hits_remaining: u8,
}

impl Obstacle {
    pub fn wall(x: f32, y: f32, half_w: f32, half_h: f32) -> Self {
        Self {
            id: 0,
            kind: ObstacleKind::Wall,
            position: Vec2::new(x, y),
            shape: ObstacleShape::Box {
                half: Vec2::new(half_w, half_h),
            },
            hits_remaining: 0,
        }
    }

    pub fn pillar(x: f32, y: f32, radius: f32) -> Self {
        Self {
            id: 0,
            kind: ObstacleKind::Pillar,
            position: Vec2::new(x, y),
            shape: ObstacleShape::Circle { radius },
            hits_remaining: 0,
        }
    }

    pub fn crate_box(x: f32, y: f32, half: f32) -> Self {
        Self {
            id: 0,
            kind: ObstacleKind::Crate,
            position: Vec2::new(x, y),
            shape: ObstacleShape::Box {
                half: Vec2::new(half, half),
            },
            hits_remaining: 0,
        }
    }

    pub fn hazard(x: f32, y: f32, radius: f32) -> Self {
        Self {
            id: 0,
            kind: ObstacleKind::Hazard,
            position: Vec2::new(x, y),
            shape: ObstacleShape::Circle { radius },
            hits_remaining: 0,
        }
    }

    pub fn blocks_tanks(&self) -> bool {
        !matches!(self.kind, ObstacleKind::Hazard)
    }

    pub fn blocks_bullets(&self) -> bool {
        !matches!(self.kind, ObstacleKind::Hazard)
    }

    pub fn is_hazard(&self) -> bool {
        matches!(self.kind, ObstacleKind::Hazard)
    }

    pub fn is_crate(&self) -> bool {
        matches!(self.kind, ObstacleKind::Crate)
    }

    /// Overlap between this obstacle and a circle.
    pub fn contact(&self, center: Vec2, radius: f32) -> Option<Contact> {
        match self.shape {
            ObstacleShape::Box { half } => circle_aabb(center, radius, self.position, half),
            ObstacleShape::Circle { radius: r } => circle_circle(center, radius, self.position, r),
        }
    }

    /// First intersection `t in [0, 1]` of a segment with this obstacle.
    pub fn raycast(&self, from: Vec2, to: Vec2) -> Option<f32> {
        match self.shape {
            ObstacleShape::Box { half } => segment_aabb(from, to, self.position, half),
            ObstacleShape::Circle { radius } => segment_circle(from, to, self.position, radius),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct GameMap {
    pub id: u8,
    /// Original MiniTank Arena name.
    pub name: String,
    pub width: f32,
    pub height: f32,
    /// Four color-slot spawns for Classic.
    pub spawns_by_slot: Vec<Vec2>,
    /// Red and Blue team spawns for CTF.
    pub team_spawns: Vec<Vec2>,
    /// Red and Blue flag bases for CTF.
    pub flag_bases: Vec<Vec2>,
    pub powerup_spots: Vec<Vec2>,
    pub obstacles: Vec<Obstacle>,
}

impl GameMap {
    pub fn by_id(id: u8) -> Option<GameMap> {
        match id {
            1 => Some(Self::map_open_field()),
            2 => Some(Self::map_corridor()),
            // Maps 3-5 (3 Classic + 2 CTF) are added in WP4.
            _ => None,
        }
    }

    pub fn spawn_for_slot(&self, slot: u8) -> Vec2 {
        self.spawns_by_slot
            .get(slot as usize)
            .copied()
            .unwrap_or(Vec2::new(self.width * 0.5, self.height * 0.5))
    }

    pub fn team_spawn(&self, team: u8) -> Vec2 {
        self.team_spawns
            .get(team as usize)
            .copied()
            .unwrap_or(Vec2::new(self.width * 0.5, self.height * 0.5))
    }

    pub fn flag_base(&self, team: u8) -> Vec2 {
        self.flag_bases
            .get(team as usize)
            .copied()
            .unwrap_or_else(|| self.team_spawn(team))
    }

    fn map_open_field() -> GameMap {
        GameMap {
            id: 1,
            name: "Open Field".to_string(),
            width: 1280.0,
            height: 720.0,
            spawns_by_slot: vec![
                Vec2::new(200.0, 180.0),
                Vec2::new(1080.0, 180.0),
                Vec2::new(200.0, 540.0),
                Vec2::new(1080.0, 540.0),
            ],
            team_spawns: vec![Vec2::new(160.0, 360.0), Vec2::new(1120.0, 360.0)],
            flag_bases: vec![Vec2::new(120.0, 360.0), Vec2::new(1160.0, 360.0)],
            powerup_spots: vec![
                Vec2::new(640.0, 360.0),
                Vec2::new(640.0, 180.0),
                Vec2::new(640.0, 540.0),
            ],
            obstacles: vec![
                Obstacle::wall(640.0, 100.0, 120.0, 20.0),
                Obstacle::wall(640.0, 620.0, 120.0, 20.0),
                Obstacle::pillar(400.0, 240.0, 36.0),
                Obstacle::pillar(880.0, 240.0, 36.0),
                Obstacle::pillar(400.0, 480.0, 36.0),
                Obstacle::pillar(880.0, 480.0, 36.0),
                Obstacle::crate_box(620.0, 200.0, 28.0),
                Obstacle::crate_box(660.0, 520.0, 28.0),
                Obstacle::hazard(300.0, 360.0, 26.0),
                Obstacle::hazard(980.0, 360.0, 26.0),
            ],
        }
    }

    fn map_corridor() -> GameMap {
        GameMap {
            id: 2,
            name: "Corridor".to_string(),
            width: 1280.0,
            height: 720.0,
            spawns_by_slot: vec![
                Vec2::new(160.0, 120.0),
                Vec2::new(1120.0, 120.0),
                Vec2::new(160.0, 600.0),
                Vec2::new(1120.0, 600.0),
            ],
            team_spawns: vec![Vec2::new(120.0, 360.0), Vec2::new(1160.0, 360.0)],
            flag_bases: vec![Vec2::new(100.0, 360.0), Vec2::new(1180.0, 360.0)],
            powerup_spots: vec![
                Vec2::new(640.0, 360.0),
                Vec2::new(640.0, 80.0),
                Vec2::new(640.0, 640.0),
            ],
            obstacles: vec![
                Obstacle::wall(280.0, 200.0, 200.0, 18.0),
                Obstacle::wall(1000.0, 200.0, 200.0, 18.0),
                Obstacle::wall(280.0, 520.0, 200.0, 18.0),
                Obstacle::wall(1000.0, 520.0, 200.0, 18.0),
                Obstacle::wall(640.0, 360.0, 18.0, 80.0),
                Obstacle::pillar(400.0, 360.0, 30.0),
                Obstacle::pillar(880.0, 360.0, 30.0),
                Obstacle::crate_box(640.0, 250.0, 26.0),
                Obstacle::crate_box(640.0, 470.0, 26.0),
                Obstacle::hazard(320.0, 360.0, 26.0),
                Obstacle::hazard(960.0, 360.0, 26.0),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_maps_load() {
        assert!(GameMap::by_id(1).is_some());
        assert!(GameMap::by_id(2).is_some());
        assert!(GameMap::by_id(99).is_none());
    }

    #[test]
    fn spawns_are_inside_arena() {
        for id in [1u8, 2] {
            let map = GameMap::by_id(id).unwrap();
            for p in map
                .spawns_by_slot
                .iter()
                .chain(map.team_spawns.iter())
                .chain(map.flag_bases.iter())
            {
                assert!(p.x >= 0.0 && p.x <= map.width);
                assert!(p.y >= 0.0 && p.y <= map.height);
            }
        }
    }
}
