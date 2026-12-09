use serde::{Deserialize, Serialize};

use super::collision::{Contact, circle_aabb, circle_circle, segment_aabb, segment_circle};
use super::math::Vec2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum ObstacleShape {
    Box { half: Vec2 },
    Circle { radius: f32 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GameMap {
    pub id: u8,
    /// Original MiniTank Arena name.
    pub name: String,
    /// Primary mode. CTF maps must be left/right symmetric.
    pub ctf: bool,
    pub width: f32,
    pub height: f32,
    /// Four color-slot spawns for Classic.
    pub spawns_by_slot: Vec<Vec2>,
    /// Red and Blue team spawns for CTF.
    /// Team spawn points, 3 per team: `team_spawns[team * 3 + index]`.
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
            3 => Some(Self::map_crossroads()),
            4 => Some(Self::map_twin_bridges()),
            5 => Some(Self::map_fortress()),
            _ => None,
        }
    }

    /// All map ids available in phase 1.
    pub fn all_ids() -> &'static [u8] {
        &[1, 2, 3, 4, 5]
    }

    /// Default map for a mode: Classic -> 1, CTF -> 4.
    pub fn default_for(ctf: bool) -> u8 {
        if ctf { 4 } else { 1 }
    }

    pub fn spawn_for_slot(&self, slot: u8) -> Vec2 {
        self.spawns_by_slot
            .get(slot as usize)
            .copied()
            .unwrap_or(Vec2::new(self.width * 0.5, self.height * 0.5))
    }

    /// Spawn point for the `index`-th player of a team (0-based within team).
    pub fn team_spawn(&self, team: u8, index: usize) -> Vec2 {
        let per_team = (self.team_spawns.len() / 2).max(1);
        self.team_spawns
            .get(team as usize * per_team + index)
            .copied()
            .or_else(|| self.team_spawns.get(team as usize * per_team).copied())
            .unwrap_or(Vec2::new(self.width * 0.5, self.height * 0.5))
    }

    pub fn flag_base(&self, team: u8) -> Vec2 {
        self.flag_bases
            .get(team as usize)
            .copied()
            .unwrap_or_else(|| self.team_spawn(team, 0))
    }

    fn map_open_field() -> GameMap {
        GameMap {
            id: 1,
            name: "Open Field".to_string(),
            ctf: false,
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
                Vec2::new(760.0, 180.0),
                Vec2::new(520.0, 540.0),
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
            ctf: false,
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
                Vec2::new(640.0, 80.0),
                Vec2::new(640.0, 640.0),
                Vec2::new(760.0, 360.0),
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

    fn map_crossroads() -> GameMap {
        GameMap {
            id: 3,
            name: "Crossroads".to_string(),
            ctf: false,
            width: 1280.0,
            height: 720.0,
            spawns_by_slot: vec![
                Vec2::new(160.0, 160.0),
                Vec2::new(1120.0, 160.0),
                Vec2::new(160.0, 560.0),
                Vec2::new(1120.0, 560.0),
            ],
            team_spawns: vec![Vec2::new(120.0, 360.0), Vec2::new(1160.0, 360.0)],
            flag_bases: vec![Vec2::new(100.0, 360.0), Vec2::new(1180.0, 360.0)],
            powerup_spots: vec![
                Vec2::new(400.0, 360.0),
                Vec2::new(880.0, 360.0),
                Vec2::new(640.0, 120.0),
            ],
            obstacles: vec![
                Obstacle::wall(640.0, 360.0, 140.0, 18.0),
                Obstacle::wall(640.0, 360.0, 18.0, 140.0),
                Obstacle::pillar(420.0, 240.0, 34.0),
                Obstacle::pillar(860.0, 240.0, 34.0),
                Obstacle::pillar(420.0, 480.0, 34.0),
                Obstacle::pillar(860.0, 480.0, 34.0),
                Obstacle::crate_box(500.0, 360.0, 26.0),
                Obstacle::crate_box(780.0, 360.0, 26.0),
                Obstacle::hazard(320.0, 360.0, 26.0),
                Obstacle::hazard(960.0, 360.0, 26.0),
            ],
        }
    }

    fn map_twin_bridges() -> GameMap {
        GameMap {
            id: 4,
            name: "Twin Bridges".to_string(),
            ctf: true,
            width: 1280.0,
            height: 720.0,
            spawns_by_slot: vec![
                Vec2::new(160.0, 160.0),
                Vec2::new(160.0, 560.0),
                Vec2::new(1120.0, 160.0),
                Vec2::new(1120.0, 560.0),
            ],
            team_spawns: vec![
                Vec2::new(140.0, 300.0),
                Vec2::new(140.0, 360.0),
                Vec2::new(140.0, 420.0),
                Vec2::new(1140.0, 300.0),
                Vec2::new(1140.0, 360.0),
                Vec2::new(1140.0, 420.0),
            ],
            flag_bases: vec![Vec2::new(100.0, 360.0), Vec2::new(1180.0, 360.0)],
            powerup_spots: vec![
                Vec2::new(640.0, 360.0),
                Vec2::new(480.0, 140.0),
                Vec2::new(800.0, 140.0),
            ],
            obstacles: vec![
                Obstacle::wall(400.0, 360.0, 18.0, 200.0),
                Obstacle::wall(880.0, 360.0, 18.0, 200.0),
                Obstacle::wall(640.0, 200.0, 120.0, 18.0),
                Obstacle::wall(640.0, 520.0, 120.0, 18.0),
                Obstacle::pillar(300.0, 180.0, 30.0),
                Obstacle::pillar(980.0, 180.0, 30.0),
                Obstacle::pillar(300.0, 540.0, 30.0),
                Obstacle::pillar(980.0, 540.0, 30.0),
                Obstacle::crate_box(640.0, 300.0, 26.0),
                Obstacle::crate_box(640.0, 420.0, 26.0),
                Obstacle::hazard(640.0, 100.0, 24.0),
                Obstacle::hazard(640.0, 620.0, 24.0),
            ],
        }
    }

    fn map_fortress() -> GameMap {
        GameMap {
            id: 5,
            name: "Fortress".to_string(),
            ctf: true,
            width: 1280.0,
            height: 720.0,
            spawns_by_slot: vec![
                Vec2::new(160.0, 160.0),
                Vec2::new(160.0, 560.0),
                Vec2::new(1120.0, 160.0),
                Vec2::new(1120.0, 560.0),
            ],
            team_spawns: vec![
                Vec2::new(140.0, 300.0),
                Vec2::new(140.0, 360.0),
                Vec2::new(140.0, 420.0),
                Vec2::new(1140.0, 300.0),
                Vec2::new(1140.0, 360.0),
                Vec2::new(1140.0, 420.0),
            ],
            flag_bases: vec![Vec2::new(100.0, 360.0), Vec2::new(1180.0, 360.0)],
            powerup_spots: vec![
                Vec2::new(640.0, 360.0),
                Vec2::new(480.0, 120.0),
                Vec2::new(800.0, 120.0),
                Vec2::new(640.0, 680.0),
            ],
            obstacles: vec![
                Obstacle::wall(640.0, 240.0, 180.0, 18.0),
                Obstacle::wall(640.0, 480.0, 180.0, 18.0),
                Obstacle::wall(520.0, 360.0, 18.0, 120.0),
                Obstacle::wall(760.0, 360.0, 18.0, 120.0),
                Obstacle::pillar(400.0, 360.0, 28.0),
                Obstacle::pillar(880.0, 360.0, 28.0),
                Obstacle::crate_box(300.0, 240.0, 26.0),
                Obstacle::crate_box(980.0, 240.0, 26.0),
                Obstacle::crate_box(300.0, 480.0, 26.0),
                Obstacle::crate_box(980.0, 480.0, 26.0),
                Obstacle::hazard(640.0, 120.0, 24.0),
                Obstacle::hazard(640.0, 600.0, 24.0),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::tuning::Tuning;

    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    fn assert_point_clear(map: &GameMap, point: Vec2, what: &str) {
        let radius = Tuning::default().tank_radius;
        assert!(
            point.x >= radius
                && point.x <= map.width - radius
                && point.y >= radius
                && point.y <= map.height - radius,
            "{what} {point:?} is outside map {} bounds",
            map.id
        );
        for obstacle in &map.obstacles {
            if let Some(contact) = obstacle.contact(point, radius) {
                panic!(
                    "{what} {point:?} overlaps {:?} obstacle {:?} in map {} (penetration {})",
                    obstacle.kind, obstacle.id, map.id, contact.penetration
                );
            }
        }
    }

    fn obstacle_inside_arena(map: &GameMap, obstacle: &Obstacle) {
        match obstacle.shape {
            ObstacleShape::Box { half } => {
                assert!(
                    obstacle.position.x - half.x >= 0.0
                        && obstacle.position.x + half.x <= map.width
                        && obstacle.position.y - half.y >= 0.0
                        && obstacle.position.y + half.y <= map.height,
                    "obstacle {:?} leaves map {} bounds",
                    obstacle.id,
                    map.id
                );
            }
            ObstacleShape::Circle { radius } => {
                assert!(
                    obstacle.position.x - radius >= 0.0
                        && obstacle.position.x + radius <= map.width
                        && obstacle.position.y - radius >= 0.0
                        && obstacle.position.y + radius <= map.height,
                    "obstacle {:?} leaves map {} bounds",
                    obstacle.id,
                    map.id
                );
            }
        }
    }

    fn has_mirror(map: &GameMap, obstacle: &Obstacle) -> bool {
        let mirrored = Vec2::new(map.width - obstacle.position.x, obstacle.position.y);
        map.obstacles.iter().any(|other| {
            other.kind == obstacle.kind
                && other.shape == obstacle.shape
                && approx(other.position.x, mirrored.x)
                && approx(other.position.y, mirrored.y)
        })
    }

    #[test]
    fn known_maps_load() {
        for &id in GameMap::all_ids() {
            assert!(GameMap::by_id(id).is_some(), "map {id} missing");
        }
        assert!(GameMap::by_id(0).is_none());
        assert!(GameMap::by_id(99).is_none());
        assert_eq!(GameMap::default_for(false), 1);
        assert_eq!(GameMap::default_for(true), 4);
    }

    #[test]
    fn ctf_maps_have_three_spawns_per_team() {
        for &id in GameMap::all_ids() {
            let map = GameMap::by_id(id).unwrap();
            if !map.ctf {
                continue;
            }
            assert!(
                map.team_spawns.len() >= 6,
                "map {id} needs >= 3 spawns per team, has {}",
                map.team_spawns.len()
            );
            for team in 0..2u8 {
                for index in 0..3 {
                    let point = map.team_spawn(team, index);
                    assert_point_clear(&map, point, &format!("map {id} team {team} spawn {index}"));
                }
            }
        }
    }

    #[test]
    fn maps_are_valid_and_symmetric() {
        for &id in GameMap::all_ids() {
            let map = GameMap::by_id(id).unwrap();
            assert!(map.width > 0.0 && map.height > 0.0);
            assert_eq!(map.spawns_by_slot.len(), 4, "map {id} needs 4 spawns");
            assert!(!map.powerup_spots.is_empty(), "map {id} needs power-ups");

            for (slot, spawn) in map.spawns_by_slot.iter().enumerate() {
                assert_point_clear(&map, *spawn, &format!("spawn slot {slot}"));
            }
            for (i, spawn) in map.team_spawns.iter().enumerate() {
                assert_point_clear(&map, *spawn, &format!("team spawn {i}"));
            }
            for (team, base) in map.flag_bases.iter().enumerate() {
                assert_point_clear(&map, *base, &format!("team {team} flag base"));
            }
            for (i, spot) in map.powerup_spots.iter().enumerate() {
                assert_point_clear(&map, *spot, &format!("power-up spot {i}"));
            }
            for obstacle in &map.obstacles {
                obstacle_inside_arena(&map, obstacle);
            }

            if map.ctf {
                // 3 spawn points per team, indexed by position in team.
                assert!(
                    map.team_spawns.len() >= 6,
                    "map {id} needs >= 3 team spawns per team"
                );
                assert_eq!(map.team_spawns.len() % 2, 0);
                let per_team = map.team_spawns.len() / 2;
                for index in 0..per_team {
                    let a = map.team_spawn(0, index);
                    let b = map.team_spawn(1, index);
                    assert!(
                        approx(a.x + b.x, map.width) && approx(a.y, b.y),
                        "map {id} team spawn {index} is not mirrored: {a:?} vs {b:?}"
                    );
                }
                assert_eq!(map.flag_bases.len(), 2);
                let [a, b] = [map.flag_bases[0], map.flag_bases[1]];
                assert!(approx(a.x + b.x, map.width) && approx(a.y, b.y));
                for spot in &map.powerup_spots {
                    let mirrored = Vec2::new(map.width - spot.x, spot.y);
                    assert!(
                        map.powerup_spots
                            .iter()
                            .any(|other| approx(other.x, mirrored.x) && approx(other.y, mirrored.y)),
                        "map {id} power-up spot {spot:?} has no mirror"
                    );
                }
                for obstacle in &map.obstacles {
                    assert!(
                        has_mirror(&map, obstacle),
                        "map {id} obstacle {:?} at {:?} has no mirror",
                        obstacle.id,
                        obstacle.position
                    );
                }
            }
        }
    }

    #[test]
    fn map_previews_print() {
        const COLS: usize = 64;
        const ROWS: usize = 36;
        for &id in GameMap::all_ids() {
            let map = GameMap::by_id(id).unwrap();
            let mut grid = vec![vec!['.'; COLS]; ROWS];

            for obstacle in &map.obstacles {
                let glyph = match obstacle.kind {
                    ObstacleKind::Wall => '#',
                    ObstacleKind::Pillar => 'O',
                    ObstacleKind::Crate => 'C',
                    ObstacleKind::Hazard => 'X',
                };
                for (row, cells) in grid.iter_mut().enumerate() {
                    for (col, cell) in cells.iter_mut().enumerate() {
                        let center = Vec2::new(
                            (col as f32 + 0.5) * map.width / COLS as f32,
                            (row as f32 + 0.5) * map.height / ROWS as f32,
                        );
                        if obstacle.contact(center, 0.0).is_some() {
                            *cell = glyph;
                        }
                    }
                }
            }

            let mut mark = |point: Vec2, glyph: char| {
                let col = ((point.x / map.width) * COLS as f32) as usize;
                let row = ((point.y / map.height) * ROWS as f32) as usize;
                if row < ROWS && col < COLS {
                    grid[row][col] = glyph;
                }
            };
            for (slot, spawn) in map.spawns_by_slot.iter().enumerate() {
                mark(*spawn, char::from(b'1' + slot as u8));
            }
            for spawn in &map.team_spawns {
                mark(*spawn, 'T');
            }
            for base in &map.flag_bases {
                mark(*base, 'F');
            }
            for spot in &map.powerup_spots {
                mark(*spot, 'P');
            }

            println!(
                "\n=== Map {id}: {} ({}) ===",
                map.name,
                if map.ctf { "CTF" } else { "Classic" }
            );
            for row in &grid {
                println!("{}", row.iter().collect::<String>());
            }
        }
    }
}
