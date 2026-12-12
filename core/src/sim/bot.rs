//! Deterministic one-button bot brain.
//!
//! Bots v2: a navigation grid with A* pathing, waypoint steering through the
//! same `button`/`press_seq` interface a human uses, line-of-sight combat,
//! bullet evasion and CTF roles. Everything is pure: state comes in as
//! slices, randomness is a seeded [`SplitMix64`] owned by the brain, and all
//! constants live in [`BotTuning`](super::tuning::BotTuning).

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

use uuid::Uuid;

use super::ctf::{Flag, FlagStatus};
use super::map::{GameMap, Obstacle, ObstacleShape};
use super::math::{Vec2, angle_deg, angle_diff_deg, forward};
use super::player::{Input, Player};
use super::projectile::Bullet;
use super::rng::SplitMix64;
use super::state::GameMode;
use super::tuning::{BotTuning, Tuning};

// ------------------------------------------------------------------
// Navigation grid
// ------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GridPos {
    pub x: i32,
    pub y: i32,
}

/// Static walkability grid. Obstacles are inflated by the tank radius and
/// hazards are treated as walls, so a path never asks the tank to drive into
/// one.
#[derive(Debug, Clone)]
pub struct NavGrid {
    pub cell_size: f32,
    pub cols: i32,
    pub rows: i32,
    blocked: Vec<bool>,
}

fn point_in_obstacle(obstacle: &Obstacle, point: Vec2, padding: f32) -> bool {
    match obstacle.shape {
        ObstacleShape::Circle { radius } => {
            (point - obstacle.position).length() <= radius + padding
        }
        ObstacleShape::Box { half } => {
            let offset = point - obstacle.position;
            offset.x.abs() <= half.x + padding && offset.y.abs() <= half.y + padding
        }
    }
}

impl NavGrid {
    pub fn build(map: &GameMap, obstacles: &[Obstacle], tuning: &Tuning) -> Self {
        let cell_size = tuning.bot.nav_cell_size.max(8.0);
        let cols = (map.width / cell_size).ceil().max(1.0) as i32;
        let rows = (map.height / cell_size).ceil().max(1.0) as i32;
        let padding = tuning.tank_radius;
        let mut blocked = vec![false; (cols * rows) as usize];
        for y in 0..rows {
            for x in 0..cols {
                let center = Vec2::new((x as f32 + 0.5) * cell_size, (y as f32 + 0.5) * cell_size);
                let index = (y * cols + x) as usize;
                blocked[index] = obstacles
                    .iter()
                    .any(|obstacle| point_in_obstacle(obstacle, center, padding));
            }
        }
        Self {
            cell_size,
            cols,
            rows,
            blocked,
        }
    }

    fn index(&self, cell: GridPos) -> Option<usize> {
        if cell.x < 0 || cell.y < 0 || cell.x >= self.cols || cell.y >= self.rows {
            None
        } else {
            Some((cell.y * self.cols + cell.x) as usize)
        }
    }

    pub fn in_bounds(&self, cell: GridPos) -> bool {
        self.index(cell).is_some()
    }

    pub fn is_blocked(&self, cell: GridPos) -> bool {
        self.index(cell).is_none_or(|index| self.blocked[index])
    }

    pub fn is_walkable(&self, cell: GridPos) -> bool {
        !self.is_blocked(cell)
    }

    pub fn center(&self, cell: GridPos) -> Vec2 {
        Vec2::new(
            (cell.x as f32 + 0.5) * self.cell_size,
            (cell.y as f32 + 0.5) * self.cell_size,
        )
    }

    pub fn cell_of(&self, point: Vec2) -> GridPos {
        GridPos {
            x: (point.x / self.cell_size).floor() as i32,
            y: (point.y / self.cell_size).floor() as i32,
        }
    }

    /// Closest walkable cell, searching rings around `cell`.
    pub fn nearest_walkable(&self, cell: GridPos) -> Option<GridPos> {
        if self.is_walkable(cell) {
            return Some(cell);
        }
        for radius in 1i32..=8 {
            for dy in -radius..=radius {
                for dx in -radius..=radius {
                    if dx.abs() != radius && dy.abs() != radius {
                        continue;
                    }
                    let candidate = GridPos {
                        x: cell.x + dx,
                        y: cell.y + dy,
                    };
                    if self.is_walkable(candidate) {
                        return Some(candidate);
                    }
                }
            }
        }
        None
    }

    /// True when every sampled cell strictly ahead on the segment is
    /// walkable. The cell the segment starts in is ignored: a tank squeezed
    /// against an obstacle can stand in a padded cell and must still be able
    /// to move out.
    pub fn segment_clear(&self, from: Vec2, to: Vec2) -> bool {
        let delta = to - from;
        let distance = delta.length();
        if distance <= f32::EPSILON {
            return true;
        }
        let direction = delta * (1.0 / distance);
        // Start half a cell ahead, past the cell we are standing in.
        let start = (self.cell_size * 0.5).min(distance);
        let steps = ((distance - start) / (self.cell_size * 0.5)).ceil() as usize;
        for step in 0..=steps.max(1) {
            let t = start + (distance - start) * (step as f32 / steps.max(1) as f32);
            let point = from + direction * t;
            if self.is_blocked(self.cell_of(point)) {
                return false;
            }
        }
        true
    }
}

/// Distance from `point` to the segment `a..b`.
fn segment_point_distance(a: Vec2, b: Vec2, point: Vec2) -> f32 {
    let ab = b - a;
    let length_sq = ab.length_sq();
    if length_sq <= f32::EPSILON {
        return (point - a).length();
    }
    let t = ((point - a).dot(ab) / length_sq).clamp(0.0, 1.0);
    (point - (a + ab * t)).length()
}

/// Precise check: would the tank's path clip a hazard within its radius?
/// The grid alone is cell-quantized and can miss a corner clip.
fn hazard_on_segment(obstacles: &[Obstacle], from: Vec2, to: Vec2, clearance: f32) -> bool {
    obstacles
        .iter()
        .filter(|obstacle| obstacle.is_hazard())
        .any(|hazard| {
            let radius = match hazard.shape {
                ObstacleShape::Circle { radius } => radius,
                ObstacleShape::Box { half } => half.x.min(half.y),
            };
            segment_point_distance(from, to, hazard.position) < radius + clearance
        })
}

/// A* over 8-connected walkable cells. Deterministic: ties break on the
/// position, and the neighbour order is fixed.
pub fn find_path(
    grid: &NavGrid,
    from: GridPos,
    to: GridPos,
    max_nodes: u32,
) -> Option<Vec<GridPos>> {
    let from = grid.nearest_walkable(from)?;
    let to = grid.nearest_walkable(to)?;
    if from == to {
        return Some(vec![to]);
    }

    const NEIGHBOURS: [(i32, i32); 8] = [
        (1, 0),
        (-1, 0),
        (0, 1),
        (0, -1),
        (1, 1),
        (1, -1),
        (-1, 1),
        (-1, -1),
    ];
    let heuristic = |cell: GridPos| {
        let dx = (cell.x - to.x).unsigned_abs();
        let dy = (cell.y - to.y).unsigned_abs();
        dx.max(dy) * 10 + dx.min(dy) * 4
    };
    let cost = |dx: i32, dy: i32| if dx != 0 && dy != 0 { 14 } else { 10 };

    let mut open: BinaryHeap<Reverse<(u32, u32, GridPos)>> = BinaryHeap::new();
    let mut best: HashMap<GridPos, u32> = HashMap::new();
    let mut came_from: HashMap<GridPos, GridPos> = HashMap::new();
    let mut expanded = 0u32;

    best.insert(from, 0);
    open.push(Reverse((heuristic(from), 0, from)));

    while let Some(Reverse((_, g, current))) = open.pop() {
        if current == to {
            let mut path = vec![to];
            let mut cursor = to;
            while let Some(previous) = came_from.get(&cursor) {
                path.push(*previous);
                cursor = *previous;
            }
            path.reverse();
            return Some(path);
        }
        if best.get(&current).is_some_and(|known| *known < g) {
            continue;
        }
        expanded += 1;
        if expanded > max_nodes {
            return None;
        }

        for (dx, dy) in NEIGHBOURS {
            let next = GridPos {
                x: current.x + dx,
                y: current.y + dy,
            };
            if !grid.is_walkable(next) {
                continue;
            }
            // No cutting corners through blocked diagonals.
            if dx != 0
                && dy != 0
                && (!grid.is_walkable(GridPos {
                    x: current.x + dx,
                    y: current.y,
                }) || !grid.is_walkable(GridPos {
                    x: current.x,
                    y: current.y + dy,
                }))
            {
                continue;
            }
            let tentative = g + cost(dx, dy);
            if best.get(&next).is_none_or(|known| tentative < *known) {
                best.insert(next, tentative);
                came_from.insert(next, current);
                open.push(Reverse((tentative + heuristic(next), tentative, next)));
            }
        }
    }
    None
}

// ------------------------------------------------------------------
// Brain
// ------------------------------------------------------------------

/// What a bot is trying to do in the current mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Fight,
    Capture,
    Return,
    Defend,
}

/// Read-only view of the world for one brain tick.
#[derive(Clone, Copy)]
pub struct BotContext<'a> {
    pub bot: &'a Player,
    pub players: &'a [Player],
    pub obstacles: &'a [Obstacle],
    pub bullets: &'a [Bullet],
    pub flags: &'a [Flag],
    pub mode: GameMode,
    pub tuning: &'a Tuning,
    pub tick: u64,
}

fn clamp_skill(skill: f32) -> f32 {
    skill.clamp(0.0, 1.0)
}

fn aim_tolerance(bots: &BotTuning, skill: f32) -> f32 {
    bots.aim_tolerance_deg + (1.0 - clamp_skill(skill)) * bots.aim_tolerance_skill_deg
}

fn reaction_ticks(bots: &BotTuning, skill: f32) -> u64 {
    (bots.reaction_ticks as f32 * (1.0 - clamp_skill(skill))).round() as u64
}

fn press_chance(bots: &BotTuning, skill: f32) -> f32 {
    // A tighter aim window means fewer aligned ticks. Compensate so a skilled
    // bot takes the shot decisively instead of shooting four times less.
    let wide = aim_tolerance(bots, 0.0).max(1.0);
    let narrow = aim_tolerance(bots, skill).max(1.0);
    let scale = wide / narrow;
    (bots.fire_chance * scale * (1.0 + bots.press_skill_bonus * clamp_skill(skill))).min(1.0)
}

fn evade_chance(bots: &BotTuning, skill: f32) -> f32 {
    bots.evade_base_chance + clamp_skill(skill) * bots.evade_skill_chance
}

fn is_enemy(bot: &Player, other: &Player) -> bool {
    other.id != bot.id && other.is_alive() && !(bot.team.is_some() && other.team == bot.team)
}

/// Is `other` solid traffic for `bot` in `mode`?
fn solid_tank(bot_id: Uuid, other: &Player, mode: GameMode) -> bool {
    other.id != bot_id && (other.is_alive() || (mode == GameMode::Classic && other.is_wreck()))
}

/// Nearest solid tank and whether it is an enemy, for crowd decisions.
fn nearest_solid_tank(ctx: &BotContext<'_>) -> Option<(Vec2, bool)> {
    ctx.players
        .iter()
        .filter(|other| solid_tank(ctx.bot.id, other, ctx.mode))
        .min_by(|a, b| {
            let da = (a.position - ctx.bot.position).length_sq();
            let db = (b.position - ctx.bot.position).length_sq();
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|other| (other.position, is_enemy(ctx.bot, other)))
}

/// Rotate toward `delta` (degrees, signed) using release-driven idle spin.
/// The spin direction is fixed until a release edge flips it, so when the
/// current spin turns the wrong way, alternate hold/release to flip it.
fn turn_toward(ctx: &BotContext<'_>, delta: f32) -> Input {
    let idle = Input {
        button: false,
        press_seq: ctx.bot.last_press_seq,
    };
    let want_positive = delta > 0.0;
    let spinning_positive = ctx.bot.spin_dir > 0;
    if want_positive == spinning_positive {
        return idle;
    }
    Input {
        button: !ctx.bot.held,
        press_seq: ctx.bot.last_press_seq,
    }
}

/// Would thrusting along `facing` push into another tank? Tanks that are
/// moving away are traffic, not blockers; wrecks are solid in Classic.
fn tank_ahead(ctx: &BotContext<'_>, facing: Vec2) -> bool {
    let clearance = ctx.tuning.tank_radius * 2.0 + ctx.tuning.bot.tank_margin;
    ctx.players.iter().any(|other| {
        if !solid_tank(ctx.bot.id, other, ctx.mode) {
            return false;
        }
        let to_other = other.position - ctx.bot.position;
        let distance = to_other.length();
        distance > 0.001
            && distance < clearance
            && (to_other * (1.0 / distance)).dot(facing) > 0.5
            && other.velocity.dot(facing) <= 0.0
    })
}

fn nearest_enemy<'a>(bot: &Player, players: &'a [Player]) -> Option<&'a Player> {
    players
        .iter()
        .filter(|other| is_enemy(bot, other))
        .min_by(|a, b| {
            let da = (a.position - bot.position).length_sq();
            let db = (b.position - bot.position).length_sq();
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        })
}

/// Nearest living enemy position. Kept for callers and tests.
pub fn nearest_target(bot: &Player, players: &[Player]) -> Option<Vec2> {
    nearest_enemy(bot, players).map(|enemy| enemy.position)
}

/// What the bot should head for, given the mode and flag state.
pub fn role_target(ctx: &BotContext<'_>) -> (Role, Vec2) {
    let bot = ctx.bot;
    if ctx.mode == GameMode::Ctf && !ctx.flags.is_empty() {
        let team = bot.team.unwrap_or(0);
        let my_flag = ctx.flags.iter().find(|flag| flag.team == team);
        let enemy_flag = ctx.flags.iter().find(|flag| flag.team != team);

        // Carrying the enemy flag beats every other duty: bring it home.
        // (Defending first would make a carrier chase the enemy carrier.)
        if bot.carrying_flag.is_some() {
            let base = my_flag
                .map(|flag| flag.base_position)
                .unwrap_or(bot.position);
            return (Role::Return, base);
        }

        if let Some(my_flag) = my_flag {
            match &my_flag.status {
                FlagStatus::Dropped { position, .. } => return (Role::Return, *position),
                FlagStatus::Carried { by_player } => {
                    let carrier = ctx
                        .players
                        .iter()
                        .find(|player| player.id == *by_player)
                        .map(|player| player.position)
                        .unwrap_or(my_flag.base_position);
                    return (Role::Defend, carrier);
                }
                FlagStatus::AtBase => {}
            }
        }
        if let Some(enemy_flag) = enemy_flag {
            match &enemy_flag.status {
                FlagStatus::AtBase => return (Role::Capture, enemy_flag.base_position),
                FlagStatus::Dropped { position, .. } => return (Role::Capture, *position),
                FlagStatus::Carried { by_player } => {
                    return if *by_player == bot.id {
                        (
                            Role::Return,
                            my_flag
                                .map(|flag| flag.base_position)
                                .unwrap_or(bot.position),
                        )
                    } else {
                        (
                            Role::Defend,
                            my_flag
                                .map(|flag| flag.base_position)
                                .unwrap_or(bot.position),
                        )
                    };
                }
            }
        }
    }

    match nearest_enemy(bot, ctx.players) {
        Some(enemy) => (Role::Fight, enemy.position),
        None => (Role::Fight, Vec2::new(640.0, 360.0)),
    }
}

/// Last steering decision, for diagnostics and the client debug overlay.
#[derive(Debug, Clone, Copy, Default)]
pub struct SteeringDebug {
    pub heading: f32,
    pub desired: f32,
    pub diff: f32,
    pub clear: bool,
    pub grid_clear: bool,
    /// Closest hazard surface along the next hold, in px (negative = inside).
    pub hazard_gap: f32,
    pub waypoint: Vec2,
}

/// One bot's persistent brain state (path cache, reaction delay, evade timer).
pub struct BotBrain {
    pub player_id: Uuid,
    /// Per-bot skill, 0..=1 (the tournament pits different skills).
    pub skill: f32,
    rng: SplitMix64,
    path: Vec<GridPos>,
    path_target: Option<GridPos>,
    path_built_tick: u64,
    reaction_until: u64,
    last_target: Option<Uuid>,
    evade_until: u64,
    /// Last position where the bot made progress, for stuck detection.
    stuck_anchor: Vec2,
    /// Consecutive pushing ticks without progress.
    stuck_ticks: u32,
    /// Released (idle spin) until this tick to escape a crowd.
    unstick_until: u64,
    /// Keep escaping the crowd until this tick, even after contact breaks.
    disengage_until: u64,
    /// Last steering decision (diagnostics only).
    pub last_steering: SteeringDebug,
}

impl BotBrain {
    pub fn new(player_id: Uuid, seed: u64, skill: f32) -> Self {
        Self {
            player_id,
            skill: clamp_skill(skill),
            rng: SplitMix64::new(seed),
            path: Vec::new(),
            path_target: None,
            path_built_tick: 0,
            reaction_until: 0,
            last_target: None,
            evade_until: 0,
            stuck_anchor: Vec2::ZERO,
            stuck_ticks: 0,
            unstick_until: 0,
            disengage_until: 0,
            last_steering: SteeringDebug::default(),
        }
    }

    /// Ensure the cached A* path is fresh and trim every reached waypoint.
    fn refresh_path(&mut self, ctx: &BotContext<'_>, grid: &NavGrid, target: Vec2) -> GridPos {
        let bots = &ctx.tuning.bot;
        let target_cell = grid
            .nearest_walkable(grid.cell_of(target))
            .unwrap_or(grid.cell_of(target));

        let stale =
            ctx.tick.saturating_sub(self.path_built_tick) >= bots.path_recompute_ticks as u64;
        if self.path.is_empty() || self.path_target != Some(target_cell) || stale {
            self.path = find_path(
                grid,
                grid.cell_of(ctx.bot.position),
                target_cell,
                bots.path_max_nodes,
            )
            .unwrap_or_default();
            self.path_target = Some(target_cell);
            self.path_built_tick = ctx.tick;
        }

        while self.path.len() > 1
            && (grid.center(self.path[0]) - ctx.bot.position).length() < bots.waypoint_radius
        {
            self.path.remove(0);
        }
        target_cell
    }

    /// Test/diagnostic hook: the cell currently being pathed to.
    pub fn debug_path_target(&self) -> Option<GridPos> {
        self.path_target
    }

    /// Detect pushing without progress. A jammed bot is released for a few
    /// ticks so it can turn away from the crowd.
    fn track_stuck(&mut self, ctx: &BotContext<'_>) {
        let bots = &ctx.tuning.bot;
        if !ctx.bot.held {
            self.stuck_anchor = ctx.bot.position;
            self.stuck_ticks = 0;
            return;
        }
        if (ctx.bot.position - self.stuck_anchor).length() > bots.stuck_distance {
            self.stuck_anchor = ctx.bot.position;
            self.stuck_ticks = 0;
            return;
        }
        self.stuck_ticks += 1;
        if self.stuck_ticks >= bots.stuck_window_ticks {
            self.stuck_ticks = 0;
            self.stuck_anchor = ctx.bot.position;
            self.unstick_until = ctx.tick + bots.unstick_ticks as u64;
        }
    }

    /// While jammed: face away from friendly traffic and back out, but turn
    /// *toward* an enemy so the combat branch gets a shot. Rotation is steered
    /// toward the chosen bearing instead of trusting the idle spin direction,
    /// which depends on the colour slot.
    fn crowd_input(&self, ctx: &BotContext<'_>, grid: &NavGrid) -> Input {
        let idle = Input {
            button: false,
            press_seq: ctx.bot.last_press_seq,
        };
        let Some((blocker, enemy)) = nearest_solid_tank(ctx) else {
            return idle;
        };

        let direction = if enemy {
            blocker - ctx.bot.position
        } else {
            ctx.bot.position - blocker
        };
        // `angle_deg` is a standard bearing; tank rotation faces it at
        // rotation = bearing - 90.
        let desired_rotation = crate::sim::math::wrap_deg(angle_deg(direction) - 90.0);
        let delta = angle_diff_deg(ctx.bot.rotation_deg, desired_rotation);
        if !enemy && delta.abs() <= ctx.tuning.rot_step_deg {
            let facing = forward(ctx.bot.rotation_deg);
            let ahead = ctx.bot.position + facing * ctx.tuning.bot.hold_clearance;
            if grid.segment_clear(ctx.bot.position, ahead) && !tank_ahead(ctx, facing) {
                // Facing away and clear: back out of the crowd.
                return Input {
                    button: true,
                    press_seq: ctx.bot.last_press_seq,
                };
            }
            return idle;
        }
        turn_toward(ctx, delta)
    }

    /// Incoming enemy bullets that will pass close in the next few ticks.
    fn threatened(&self, ctx: &BotContext<'_>) -> bool {
        let bots = &ctx.tuning.bot;
        let team = ctx.bot.team;
        ctx.bullets.iter().any(|bullet| {
            if bullet.owner == ctx.bot.id {
                return false;
            }
            if let Some(owner) = ctx.players.iter().find(|player| player.id == bullet.owner)
                && team.is_some()
                && owner.team == team
            {
                return false;
            }
            (1..=bots.evade_horizon).any(|step| {
                let predicted = bullet.position + bullet.velocity * step as f32;
                predicted.distance(ctx.bot.position) < bots.evade_margin + ctx.tuning.tank_radius
            })
        })
    }

    /// Compute this tick's input. The only interface is the one button.
    pub fn compute_input(&mut self, ctx: &BotContext<'_>, grid: &NavGrid) -> Input {
        let bots = &ctx.tuning.bot;
        let idle = Input {
            button: false,
            press_seq: ctx.bot.last_press_seq,
        };
        if !ctx.bot.is_alive() {
            return idle;
        }

        self.track_stuck(ctx);
        if ctx.tick < self.unstick_until || ctx.tick < self.disengage_until {
            // Jammed: steer out of the crowd and back out.
            return self.crowd_input(ctx, grid);
        }

        // Evade: release so the tank turns away from the incoming line.
        if ctx.tick < self.evade_until {
            return idle;
        }
        if self.threatened(ctx) && self.rng.chance(evade_chance(bots, self.skill)) {
            self.evade_until = ctx.tick + bots.evade_cooldown_ticks as u64;
            return idle;
        }

        let (_, target) = role_target(ctx);
        let enemy = nearest_enemy(ctx.bot, ctx.players);
        if let Some(enemy) = enemy
            && self.last_target != Some(enemy.id)
        {
            self.last_target = Some(enemy.id);
            self.reaction_until = ctx.tick + reaction_ticks(bots, self.skill);
        }

        let target_cell = self.refresh_path(ctx, grid, target);
        let heading = angle_deg(forward(ctx.bot.rotation_deg));
        let tolerance = aim_tolerance(bots, self.skill);

        // Pick the farthest path cell that is both aligned and safe to hold
        // toward. String pulling alone can cut a corner across a hazard.
        // Hysteresis: once thrusting, tolerate a wider alignment window so
        // the hold is not broken every tick by the zigzagging path.
        let align_factor = bots.approach_tolerance_factor;
        let facing = forward(ctx.bot.rotation_deg);
        let tank_blocked = tank_ahead(ctx, facing);
        let mut waypoint = grid.center(self.path.first().copied().unwrap_or(target_cell));
        let mut hold_allowed = false;
        for cell in self.path.iter().take(8) {
            let center = grid.center(*cell);
            let candidate = angle_diff_deg(heading, angle_deg(center - ctx.bot.position));
            if candidate.abs() > tolerance * align_factor {
                continue;
            }
            let ahead = ctx.bot.position + facing * bots.hold_clearance;
            let clear = !tank_blocked
                && grid.segment_clear(ctx.bot.position, ahead)
                && !hazard_on_segment(
                    ctx.obstacles,
                    ctx.bot.position,
                    ahead,
                    ctx.tuning.tank_radius + bots.hazard_margin,
                );
            if !clear {
                break;
            }
            waypoint = center;
            hold_allowed = true;
        }
        let desired = angle_deg(waypoint - ctx.bot.position);
        let diff = angle_diff_deg(heading, desired);

        // Combat: only with a clear line, in range, aimed and reacted.
        if ctx.tick >= self.reaction_until
            && let Some(enemy) = enemy
        {
            let to_enemy = enemy.position - ctx.bot.position;
            let distance = to_enemy.length();
            let clear = !ctx
                .obstacles
                .iter()
                .filter(|obstacle| obstacle.blocks_bullets())
                .any(|obstacle| obstacle.raycast(ctx.bot.position, enemy.position).is_some());
            let enemy_diff = angle_diff_deg(heading, angle_deg(to_enemy)).abs();
            if clear
                && distance <= bots.los_range
                && enemy_diff < tolerance
                && self.rng.chance(press_chance(bots, self.skill))
            {
                // Fire without forcing a thrust: a new press_seq is enough,
                // and the button keeps whatever the steering decided.
                return Input {
                    button: ctx.bot.held,
                    press_seq: ctx.bot.last_press_seq + 1,
                };
            }
        }

        // Steering: hold only when roughly aimed and the way ahead is safe.
        let ahead = ctx.bot.position + facing * bots.hold_clearance;
        let hazard_gap = ctx
            .obstacles
            .iter()
            .filter(|obstacle| obstacle.is_hazard())
            .map(|hazard| {
                let radius = match hazard.shape {
                    ObstacleShape::Circle { radius } => radius,
                    ObstacleShape::Box { half } => half.x.min(half.y),
                };
                segment_point_distance(ctx.bot.position, ahead, hazard.position)
                    - radius
                    - ctx.tuning.tank_radius
            })
            .fold(f32::MAX, f32::min);
        self.last_steering = SteeringDebug {
            heading,
            desired,
            diff,
            clear: hold_allowed,
            grid_clear: grid.segment_clear(ctx.bot.position, ahead),
            hazard_gap,
            waypoint,
        };
        if hold_allowed && diff.abs() < tolerance * align_factor {
            return Input {
                button: true,
                press_seq: ctx.bot.last_press_seq,
            };
        }

        // A tank in the way: turn away and back out instead of pushing.
        if tank_blocked {
            // Commit briefly, or pathing turns the bot straight back in.
            self.disengage_until = ctx.tick + bots.unstick_ticks as u64;
            return self.crowd_input(ctx, grid);
        }

        // Corner escape: no path cell passed the aligned+safe test, but any
        // safe heading that still points toward the waypoint gets the tank
        // unwedged (collision slides it along the obstacle).
        let to_waypoint = (waypoint - ctx.bot.position).normalized();
        let ahead = ctx.bot.position + facing * bots.hold_clearance;
        if ctx.mode == GameMode::Ctf
            && facing.dot(to_waypoint) > 0.3
            && !tank_ahead(ctx, facing)
            && grid.segment_clear(ctx.bot.position, ahead)
            && !hazard_on_segment(
                ctx.obstacles,
                ctx.bot.position,
                ahead,
                ctx.tuning.tank_radius + bots.hazard_margin,
            )
        {
            return Input {
                button: true,
                press_seq: ctx.bot.last_press_seq,
            };
        }

        idle
    }
}

// Re-exported helpers used by tests.
#[allow(dead_code)]
fn _unused(_: HashSet<GridPos>) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::player::Controller;
    use crate::sim::state::GameState;
    use crate::sim::tuning::Tuning;

    fn grid(map_id: u8) -> (GameMap, NavGrid, Tuning) {
        let map = GameMap::by_id(map_id).expect("map");
        let tuning = Tuning::default();
        let grid = NavGrid::build(&map, &map.obstacles, &tuning);
        (map, grid, tuning)
    }

    fn context<'a>(
        bot: &'a Player,
        players: &'a [Player],
        obstacles: &'a [Obstacle],
        bullets: &'a [Bullet],
        flags: &'a [Flag],
        tuning: &'a Tuning,
        tick: u64,
    ) -> BotContext<'a> {
        BotContext {
            bot,
            players,
            obstacles,
            bullets,
            flags,
            mode: GameMode::Classic,
            tuning,
            tick,
        }
    }

    fn bot_at(id: u128, position: Vec2) -> Player {
        let mut player = Player::new(Uuid::from_u128(id), format!("bot{id}"), 0, None, position);
        player.controller = Controller::Bot;
        player
    }

    #[test]
    fn grid_blocks_obstacles_and_hazards() {
        let (map, grid, tuning) = grid(1);
        let wall = map
            .obstacles
            .iter()
            .find(|obstacle| obstacle.kind == super::super::map::ObstacleKind::Wall)
            .expect("wall");
        assert!(grid.is_blocked(grid.cell_of(wall.position)), "walls block");
        let hazard = map
            .obstacles
            .iter()
            .find(|obstacle| obstacle.kind == super::super::map::ObstacleKind::Hazard)
            .expect("hazard");
        assert!(
            grid.is_blocked(grid.cell_of(hazard.position)),
            "hazards block"
        );
        assert!(grid.cell_size >= 8.0);
        assert_eq!(grid.cell_size, tuning.bot.nav_cell_size);
    }

    #[test]
    fn path_goes_around_a_wall() {
        let (map, grid, _) = grid(1);
        let wall = map
            .obstacles
            .iter()
            .find(|obstacle| obstacle.kind == super::super::map::ObstacleKind::Wall)
            .expect("wall");
        let from = grid.cell_of(Vec2::new(wall.position.x, wall.position.y - 150.0));
        let to = grid.cell_of(Vec2::new(wall.position.x, wall.position.y + 150.0));
        let path = find_path(&grid, from, to, 5000).expect("path around the wall");
        assert!(
            path.len() > 2,
            "must not be a straight line through the wall"
        );
        assert!(path.iter().all(|cell| grid.is_walkable(*cell)));
        // Deterministic.
        assert_eq!(Some(path), find_path(&grid, from, to, 5000));
    }

    #[test]
    fn no_path_when_the_target_is_enclosed() {
        let (map, _, tuning) = grid(1);
        // A grid that is entirely blocked except the start.
        let mut grid = NavGrid::build(&map, &map.obstacles, &tuning);
        for y in 0..grid.rows {
            for x in 0..grid.cols {
                grid.blocked[(y * grid.cols + x) as usize] = true;
            }
        }
        let start = GridPos { x: 1, y: 1 };
        let target = GridPos { x: 5, y: 5 };
        grid.blocked[(grid.cols + 1) as usize] = false;
        grid.blocked[(5 * grid.cols + 5) as usize] = false;
        assert!(find_path(&grid, start, target, 100).is_none());
    }

    #[test]
    fn bot_never_holds_into_a_hazard() {
        let map = GameMap::by_id(1).expect("map");
        let tuning = Tuning::default();
        let grid = NavGrid::build(&map, &map.obstacles, &tuning);
        let hazard = map
            .obstacles
            .iter()
            .find(|obstacle| obstacle.is_hazard())
            .expect("hazard");

        // Stand 40 px from the hazard, facing it.
        let bot = bot_at(1, hazard.position - Vec2::new(40.0, 0.0));
        let direction = (hazard.position - bot.position).normalized();
        let mut bot = bot;
        bot.rotation_deg = super::super::math::angle_deg(direction) + 90.0;
        let players = vec![bot.clone()];
        let ctx = context(&bot, &players, &map.obstacles, &[], &[], &tuning, 0);
        let mut brain = BotBrain::new(bot.id, 1, 0.6);
        // Whatever the decision, it must not hold when the clearance crosses.
        for _ in 0..20 {
            let input = brain.compute_input(&ctx, &grid);
            if input.button {
                let ahead = bot.position + forward(bot.rotation_deg) * tuning.bot.hold_clearance;
                assert!(
                    grid.segment_clear(bot.position, ahead),
                    "held toward a blocked cell"
                );
            }
        }
    }

    #[test]
    fn incoming_bullet_makes_the_bot_release() {
        let map = GameMap::by_id(1).expect("map");
        let tuning = Tuning::default();
        let grid = NavGrid::build(&map, &map.obstacles, &tuning);
        let bot = bot_at(1, Vec2::new(300.0, 300.0));
        let players = vec![bot.clone()];
        let bullet = Bullet {
            id: 1,
            owner: Uuid::from_u128(2),
            owner_slot: 1,
            position: Vec2::new(300.0, 220.0),
            velocity: Vec2::new(0.0, 20.0),
            age: 0,
            lifetime: 120,
        };
        let bullets = [bullet];
        let ctx = context(&bot, &players, &map.obstacles, &bullets, &[], &tuning, 10);
        let mut brain = BotBrain::new(bot.id, 2, 1.0);
        // With skill 1 and a bullet on a collision course, the evade branch
        // wins over any steering.
        let mut tuning_high = tuning.clone();
        tuning_high.bot.skill = 1.0;
        let ctx = BotContext {
            tuning: &tuning_high,
            ..ctx
        };
        let input = brain.compute_input(&ctx, &grid);
        assert!(!input.button, "must release to turn away");
        assert!(brain.evade_until > 10);
    }

    #[test]
    fn ctf_roles_follow_the_flag_state() {
        let tuning = Tuning::default();
        let mut bot = Player::new(
            Uuid::from_u128(1),
            "a".to_string(),
            0,
            Some(0),
            Vec2::new(640.0, 360.0),
        );
        bot.controller = Controller::Bot;
        let players = vec![bot.clone()];
        let flags = vec![
            Flag::new(0, Vec2::new(100.0, 360.0)),
            Flag::new(1, Vec2::new(1180.0, 360.0)),
        ];
        let ctx = BotContext {
            bot: &bot,
            players: &players,
            obstacles: &[],
            bullets: &[],
            flags: &flags,
            mode: GameMode::Ctf,
            tuning: &tuning,
            tick: 0,
        };
        let (role, target) = role_target(&ctx);
        assert_eq!(role, Role::Capture);
        assert_eq!(target, Vec2::new(1180.0, 360.0));

        // Own flag dropped: go return it.
        let mut dropped = flags.clone();
        dropped[0].status = FlagStatus::Dropped {
            position: Vec2::new(400.0, 300.0),
            return_ticks: 100,
        };
        let ctx = BotContext {
            flags: &dropped,
            ..ctx
        };
        let (role, target) = role_target(&ctx);
        assert_eq!(role, Role::Return);
        assert_eq!(target, Vec2::new(400.0, 300.0));

        // Enemy carrying our flag: defend the carrier.
        let mut carried = flags.clone();
        carried[0].status = FlagStatus::Carried {
            by_player: Uuid::from_u128(9),
        };
        let ctx = BotContext {
            flags: &carried,
            ..ctx
        };
        assert_eq!(role_target(&ctx).0, Role::Defend);
    }

    #[test]
    fn a_carrier_heads_home_before_defending() {
        let tuning = Tuning::default();
        let mut bot = Player::new(
            Uuid::from_u128(1),
            "carrier".to_string(),
            0,
            Some(0),
            Vec2::new(640.0, 360.0),
        );
        bot.controller = Controller::Bot;
        bot.carrying_flag = Some(1);
        let players = vec![bot.clone()];
        // The bot's own flag is carried by an enemy: defending used to win.
        let mut flags = vec![
            Flag::new(0, Vec2::new(100.0, 360.0)),
            Flag::new(1, Vec2::new(1180.0, 360.0)),
        ];
        flags[0].status = FlagStatus::Carried {
            by_player: Uuid::from_u128(9),
        };
        let ctx = BotContext {
            bot: &bot,
            players: &players,
            obstacles: &[],
            bullets: &[],
            flags: &flags,
            mode: GameMode::Ctf,
            tuning: &tuning,
            tick: 0,
        };
        let (role, target) = role_target(&ctx);
        assert_eq!(role, Role::Return);
        assert_eq!(target, Vec2::new(100.0, 360.0), "own flag base");
    }

    #[test]
    fn a_tank_ahead_blocks_thrust() {
        let map = GameMap::by_id(1).expect("map");
        let tuning = Tuning::default();
        let bot = bot_at(1, Vec2::new(300.0, 300.0));

        let blocked = vec![bot.clone(), bot_at(2, Vec2::new(330.0, 300.0))];
        let ctx = context(&bot, &blocked, &map.obstacles, &[], &[], &tuning, 100);
        assert!(tank_ahead(&ctx, Vec2::new(1.0, 0.0)), "a tank 30px ahead");
        assert!(!tank_ahead(&ctx, Vec2::new(-1.0, 0.0)), "nothing behind");

        // A tank moving away is traffic, not a blocker.
        let mut ahead = bot_at(2, Vec2::new(330.0, 300.0));
        ahead.velocity = Vec2::new(5.0, 0.0);
        let traffic = vec![bot.clone(), ahead];
        let ctx = context(&bot, &traffic, &map.obstacles, &[], &[], &tuning, 100);
        assert!(!tank_ahead(&ctx, Vec2::new(1.0, 0.0)));

        // Beyond the clearance there is no block.
        let far = vec![bot.clone(), bot_at(2, Vec2::new(360.0, 300.0))];
        let ctx = context(&bot, &far, &map.obstacles, &[], &[], &tuning, 100);
        assert!(!tank_ahead(&ctx, Vec2::new(1.0, 0.0)));
    }

    #[test]
    fn head_on_bots_break_out_of_a_jam() {
        let map = GameMap::by_id(1).expect("map");
        let tuning = Tuning::default();
        let grid = NavGrid::build(&map, &map.obstacles, &tuning);
        let mut state = GameState::with_powerups(GameMode::Classic, map, tuning.clone(), 3, false);

        state.add_player(bot_at(1, Vec2::ZERO));
        state.add_player(bot_at(2, Vec2::ZERO));
        // Nose to nose in open ground.
        state.players[0].position = Vec2::new(400.0, 360.0);
        state.players[0].rotation_deg = 270.0;
        state.players[1].position = Vec2::new(452.0, 360.0);
        state.players[1].rotation_deg = 90.0;
        state.phase = crate::sim::phase::GamePhase::InProgress;

        let mut brains: HashMap<Uuid, BotBrain> = HashMap::new();
        brains.insert(
            state.players[0].id,
            BotBrain::new(state.players[0].id, 11, 0.6),
        );
        brains.insert(
            state.players[1].id,
            BotBrain::new(state.players[1].id, 22, 0.6),
        );

        let mut contact_ticks = 0;
        let mut ticks = 0;
        for _ in 0..900 {
            if matches!(state.phase, crate::sim::phase::GamePhase::MatchOver { .. }) {
                break;
            }
            let players = state.players.clone();
            let bullets = state.bullets.clone();
            let flags = state.flags.clone();
            let mut inputs = Vec::new();
            for bot in players.iter().filter(|player| player.is_bot()) {
                let brain = brains.get_mut(&bot.id).expect("brain");
                let ctx = BotContext {
                    bot,
                    players: &players,
                    obstacles: &state.obstacles,
                    bullets: &bullets,
                    flags: &flags,
                    mode: state.mode,
                    tuning: &tuning,
                    tick: state.tick,
                };
                inputs.push((bot.id, brain.compute_input(&ctx, &grid)));
            }
            for (id, input) in inputs {
                state.queue_input(id, input);
            }
            state.step();
            ticks += 1;
            if (state.players[0].position - state.players[1].position).length()
                < tuning.tank_radius * 2.0 + 2.0
            {
                contact_ticks += 1;
            }
        }
        let kills = state.players[0].kills + state.players[1].kills;
        assert!(
            kills > 0,
            "head-on bots must resolve the duel instead of locking in contact \
             ({contact_ticks}/{ticks} ticks in contact)"
        );
        assert!(
            contact_ticks < ticks,
            "bots stayed welded together for the whole run"
        );
    }

    #[test]
    fn skill_scales_tolerance_reaction_and_press_rate() {
        let low = BotTuning {
            skill: 0.0,
            ..Default::default()
        };
        let high = BotTuning {
            skill: 1.0,
            ..Default::default()
        };
        assert!(aim_tolerance(&low, 0.0) > aim_tolerance(&high, 1.0));
        assert!(reaction_ticks(&low, 0.0) > reaction_ticks(&high, 1.0));
        assert_eq!(reaction_ticks(&high, 1.0), 0);
        assert!(press_chance(&low, 0.0) < press_chance(&high, 1.0));
        assert!(evade_chance(&low, 0.0) < evade_chance(&high, 1.0));
    }

    #[test]
    #[ignore = "known gap: bots rarely line up shots (rounds are long and often drawn); owner: bot work"]
    fn practice_bots_eventually_fire() {
        // Two bots in a real arena must shoot within a bounded number of ticks.
        let map = GameMap::by_id(1).expect("map");
        let tuning = Tuning::default();
        let grid = NavGrid::build(&map, &map.obstacles, &tuning);
        let mut state = GameState::new(GameMode::Classic, map, tuning.clone(), 7);
        let id_a = Uuid::from_u128(1);
        let id_b = Uuid::from_u128(2);
        let mut a = Player::new(id_a, "a".to_string(), 0, None, Vec2::ZERO);
        a.controller = Controller::Bot;
        let mut b = Player::new(id_b, "b".to_string(), 1, None, Vec2::ZERO);
        b.controller = Controller::Bot;
        state.add_player(a);
        state.add_player(b);
        state.phase = crate::sim::phase::GamePhase::InProgress;

        let mut brains: HashMap<Uuid, BotBrain> = HashMap::new();
        brains.insert(id_a, BotBrain::new(id_a, 11, 0.6));
        brains.insert(id_b, BotBrain::new(id_b, 22, 0.6));
        let initial_entities = state.next_entity_id;

        for _ in 0..1800 {
            let players = state.players.clone();
            let bullets = state.bullets.clone();
            let flags = state.flags.clone();
            let mut inputs = Vec::new();
            for bot in players.iter().filter(|player| player.is_bot()) {
                let brain = brains.get_mut(&bot.id).expect("brain");
                let ctx = BotContext {
                    bot,
                    players: &players,
                    obstacles: &state.obstacles,
                    bullets: &bullets,
                    flags: &flags,
                    mode: state.mode,
                    tuning: &tuning,
                    tick: state.tick,
                };
                inputs.push((bot.id, brain.compute_input(&ctx, &grid)));
            }
            for (id, input) in inputs {
                state.queue_input(id, input);
            }
            state.step();
        }

        assert!(
            state.next_entity_id > initial_entities,
            "bots never fired in 1800 ticks"
        );
    }
}
