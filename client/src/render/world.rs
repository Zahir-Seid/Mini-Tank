//! Isometric world rendering with procedural shapes.
//!
//! The simulation is top-down; this module projects it into a 2.5D diamond
//! view and draws every object sorted back-to-front (painter's algorithm).

use minitank_core::protocol::snapshot::{FlagDto, PowerupDto};
use minitank_core::sim::ctf::FlagStatus;
use minitank_core::sim::map::{Obstacle, ObstacleKind, ObstacleShape};
use minitank_core::sim::math::{Vec2, forward};
use minitank_core::sim::powerup::PowerUpKind;
use minitank_core::sim::state::GameMode;
use ply_engine::prelude::*;

use crate::game::events::FxKind;
use crate::game::interp::{self, BulletView, TankView};
use crate::game::view::MatchView;
use crate::render::camera::Camera;
use crate::render::{alpha, color, shade};
use crate::ui::theme;

const WALL_HEIGHT: f32 = 34.0;
const PILLAR_HEIGHT: f32 = 42.0;
const CRATE_HEIGHT: f32 = 26.0;
const TANK_LIFT: f32 = 10.0;

/// Screen-shake offset in screen pixels (max 6 px), driven by the newest
/// explosion effect.
pub fn shake_offset(view: &MatchView) -> (f32, f32) {
    let tick = view.latest_tick;
    let newest = view
        .fx
        .items
        .iter()
        .filter(|fx| fx.kind == FxKind::Explosion && fx.is_alive(tick))
        .max_by_key(|fx| fx.born_tick);
    match newest {
        Some(fx) => {
            let remaining = 1.0 - fx.age(tick) as f32 / fx.ttl as f32;
            let phase = fx.age(tick) as f32;
            let amplitude = 6.0 * remaining;
            (
                amplitude * (phase * 1.7).sin(),
                amplitude * (phase * 2.3).cos(),
            )
        }
        None => (0.0, 0.0),
    }
}

pub fn draw(view: &MatchView, camera: &Camera, shake_enabled: bool) {
    let camera = if shake_enabled {
        let (dx, dy) = shake_offset(view);
        camera.with_shake(dx, dy)
    } else {
        *camera
    };

    draw_floor(view, &camera);

    let mut items: Vec<Item> = Vec::new();
    for obstacle in &view.room.map.obstacles {
        items.push(Item::Obstacle(obstacle.clone()));
    }
    if let Some(snapshot) = view.snapshots.back() {
        for flag in &snapshot.flags {
            items.push(Item::Flag(flag.clone()));
        }
        for powerup in &snapshot.powerups {
            if powerup.active {
                items.push(Item::Powerup(powerup.clone()));
            }
        }
    }
    for bullet in interp::bullets_at(&view.snapshots, view.render_tick) {
        items.push(Item::Bullet(bullet));
    }
    for tank in interp::tanks_at(&view.snapshots, view.render_tick) {
        items.push(Item::Tank(tank));
    }
    let tick = view.latest_tick;
    for fx in &view.fx.items {
        let Some(position) = fx.position else {
            continue;
        };
        items.push(Item::Fx {
            kind: fx.kind,
            position,
            age: fx.age(tick),
            ttl: fx.ttl,
        });
    }

    items.sort_by(|a, b| {
        a.depth()
            .total_cmp(&b.depth())
            .then_with(|| a.rank().cmp(&b.rank()))
    });

    for item in items {
        match item {
            Item::Obstacle(obstacle) => draw_obstacle(&obstacle, &camera),
            Item::Tank(tank) => draw_tank(&tank, view, &camera),
            Item::Bullet(bullet) => draw_bullet(&bullet, &camera),
            Item::Powerup(powerup) => draw_powerup(&powerup, &camera),
            Item::Flag(flag) => draw_flag(&flag, &camera),
            Item::Fx {
                kind,
                position,
                age,
                ttl,
            } => draw_fx(kind, position, age, ttl, &camera),
        }
    }

    crate::render::backdrop::draw_vignette(screen_width(), screen_height());
}

/// One drawable in the depth-sorted list.
enum Item {
    Obstacle(Obstacle),
    Tank(TankView),
    Bullet(BulletView),
    Powerup(PowerupDto),
    Flag(FlagDto),
    Fx {
        kind: FxKind,
        position: Vec2,
        age: u32,
        ttl: u32,
    },
}

impl Item {
    fn position(&self) -> Vec2 {
        match self {
            Item::Obstacle(obstacle) => obstacle.position,
            Item::Tank(tank) => tank.position,
            Item::Bullet(bullet) => bullet.position,
            Item::Powerup(powerup) => powerup.position,
            Item::Flag(flag) => flag.position,
            Item::Fx { position, .. } => *position,
        }
    }

    fn depth(&self) -> f32 {
        let position = self.position();
        position.x + position.y
    }

    /// Tie-breaker for equal depth: ground decals first, actors last.
    fn rank(&self) -> u8 {
        match self {
            Item::Obstacle(_) => 0,
            Item::Flag(_) => 1,
            Item::Powerup(_) => 2,
            Item::Bullet(_) => 3,
            Item::Tank(_) => 4,
            Item::Fx { .. } => 5,
        }
    }
}

// ----------------------------------------------------------------------
// Floor
// ----------------------------------------------------------------------

fn draw_floor(view: &MatchView, camera: &Camera) {
    let width = view.room.map.width;
    let height = view.room.map.height;

    // Apron: the floor plane extended until it covers the whole window, so
    // wide screens never show empty background beside the arena diamond.
    let (min_x, min_y, max_x, max_y) =
        camera.visible_world_rect(screen_width(), screen_height());
    floor_quad(camera, min_x, min_y, max_x, max_y, shade(theme::FLOOR, 0.7));
    floor_grid(camera, min_x, min_y, max_x, max_y, alpha(theme::GRID, 150));

    // The playable arena sits on the apron, a touch brighter.
    floor_quad(camera, 0.0, 0.0, width, height, color(theme::FLOOR));
    floor_grid(camera, 0.0, 0.0, width, height, color(theme::GRID));

    // Arena border.
    let corners = [
        camera.point(0.0, 0.0),
        camera.point(width, 0.0),
        camera.point(width, height),
        camera.point(0.0, height),
    ];
    let border = color(theme::WALL);
    for i in 0..4 {
        let a = corners[i];
        let b = corners[(i + 1) % 4];
        draw_line(a.0, a.1, b.0, b.1, 2.0, border);
    }

    // Spawn pads and flag bases as ground decals.
    for (slot, point) in view.room.map.spawns_by_slot.iter().enumerate() {
        let (x, y) = camera.point(point.x, point.y);
        draw_ellipse(
            x,
            y,
            camera.len(36.0),
            camera.len(18.0),
            0.0,
            alpha(theme::TANK_COLORS[slot % 4], 45),
        );
    }
    let per_team = (view.room.map.team_spawns.len() / 2).max(1);
    for (i, point) in view.room.map.team_spawns.iter().enumerate() {
        let (x, y) = camera.point(point.x, point.y);
        draw_ellipse(
            x,
            y,
            camera.len(32.0),
            camera.len(16.0),
            0.0,
            alpha(theme::TEAM_COLORS[(i / per_team) % 2], 45),
        );
    }
    for (team, base) in view.room.map.flag_bases.iter().enumerate() {
        let (x, y) = camera.point(base.x, base.y);
        draw_ellipse_lines(
            x,
            y,
            camera.len(30.0),
            camera.len(15.0),
            0.0,
            2.0,
            color(theme::TEAM_COLORS[team % 2]),
        );
    }
}

/// Filled isometric rectangle between two world points.
fn floor_quad(
    camera: &Camera,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    fill: MacroquadColor,
) {
    let a = camera.point(min_x, min_y);
    let b = camera.point(max_x, min_y);
    let c = camera.point(max_x, max_y);
    let d = camera.point(min_x, max_y);
    draw_triangle(vec2(a.0, a.1), vec2(b.0, b.1), vec2(c.0, c.1), fill);
    draw_triangle(vec2(a.0, a.1), vec2(c.0, c.1), vec2(d.0, d.1), fill);
}

/// Grid lines every 80 world units across a world rectangle.
fn floor_grid(
    camera: &Camera,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    grid: MacroquadColor,
) {
    let step = 80.0;
    let mut x = (min_x / step).floor() * step;
    while x <= max_x {
        let a = camera.point(x, min_y);
        let b = camera.point(x, max_y);
        draw_line(a.0, a.1, b.0, b.1, 1.0, grid);
        x += step;
    }
    let mut y = (min_y / step).floor() * step;
    while y <= max_y {
        let a = camera.point(min_x, y);
        let b = camera.point(max_x, y);
        draw_line(a.0, a.1, b.0, b.1, 1.0, grid);
        y += step;
    }
}

// ----------------------------------------------------------------------
// Obstacles
// ----------------------------------------------------------------------

fn obstacle_height(kind: ObstacleKind) -> f32 {
    match kind {
        ObstacleKind::Wall => WALL_HEIGHT,
        ObstacleKind::Pillar => PILLAR_HEIGHT,
        ObstacleKind::Crate => CRATE_HEIGHT,
        ObstacleKind::Hazard => 8.0,
    }
}

fn draw_obstacle(obstacle: &Obstacle, camera: &Camera) {
    match obstacle.shape {
        ObstacleShape::Box { half } => {
            let (top, side_a, side_b) = match obstacle.kind {
                ObstacleKind::Crate => (
                    color(theme::CRATE),
                    shade(theme::CRATE, 0.7),
                    shade(theme::CRATE, 0.5),
                ),
                _ => (
                    color(theme::WALL),
                    shade(theme::WALL, 0.72),
                    shade(theme::WALL, 0.52),
                ),
            };
            draw_box(
                camera,
                obstacle.position,
                half,
                obstacle_height(obstacle.kind),
                top,
                side_a,
                side_b,
            );
        }
        ObstacleShape::Circle { radius } => {
            if obstacle.kind == ObstacleKind::Hazard {
                draw_hazard(camera, obstacle.position, radius);
            } else {
                draw_cylinder(
                    camera,
                    obstacle.position,
                    radius,
                    obstacle_height(obstacle.kind),
                    color(theme::PILLAR),
                    shade(theme::PILLAR, 0.55),
                );
            }
        }
    }
}

fn draw_box(
    camera: &Camera,
    center: Vec2,
    half: Vec2,
    height: f32,
    top: MacroquadColor,
    side_a: MacroquadColor,
    side_b: MacroquadColor,
) {
    let lift = camera.lift(height);
    let (ax, ay) = camera.point(center.x - half.x, center.y - half.y);
    let (bx, by) = camera.point(center.x + half.x, center.y - half.y);
    let (cx, cy) = camera.point(center.x + half.x, center.y + half.y);
    let (dx, dy) = camera.point(center.x - half.x, center.y + half.y);

    // Ground shadow, offset away from the light.
    quad(
        (ax + 6.0, ay + 4.0),
        (bx + 6.0, by + 4.0),
        (cx + 6.0, cy + 4.0),
        (dx + 6.0, dy + 4.0),
        color(theme::SHADOW),
    );

    // Visible faces: +x and +y point toward the viewer.
    quad(
        (bx, by),
        (cx, cy),
        (cx, cy - lift),
        (bx, by - lift),
        side_a,
    );
    quad(
        (cx, cy),
        (dx, dy),
        (dx, dy - lift),
        (cx, cy - lift),
        side_b,
    );

    // Top face.
    quad(
        (ax, ay - lift),
        (bx, by - lift),
        (cx, cy - lift),
        (dx, dy - lift),
        top,
    );

    // Bevel: catch the light on the two back edges.
    let highlight = alpha(theme::TEXT, 34);
    draw_line(ax, ay - lift, bx, by - lift, 1.0, highlight);
    draw_line(ax, ay - lift, dx, dy - lift, 1.0, highlight);
}

fn draw_cylinder(
    camera: &Camera,
    center: Vec2,
    radius: f32,
    height: f32,
    top: MacroquadColor,
    side: MacroquadColor,
) {
    let (cx, cy) = camera.point(center.x, center.y);
    let rx = camera.len(radius) * 1.2;
    let ry = camera.len(radius) * 0.6;
    let lift = camera.lift(height);

    draw_ellipse(
        cx + 4.0,
        cy + 3.0,
        rx * 2.0,
        ry * 2.0,
        0.0,
        color(theme::SHADOW),
    );
    draw_ellipse(cx, cy, rx * 2.0, ry * 2.0, 0.0, side);
    draw_rectangle(cx - rx, cy - lift, rx * 2.0, lift, side);
    draw_ellipse(cx, cy - lift, rx * 2.0, ry * 2.0, 0.0, top);
    draw_ellipse(
        cx - rx * 0.2,
        cy - lift - ry * 0.2,
        rx * 1.1,
        ry * 0.9,
        0.0,
        alpha(theme::TEXT, 24),
    );
}

fn draw_hazard(camera: &Camera, center: Vec2, radius: f32) {
    let (cx, cy) = camera.point(center.x, center.y);
    let pulse = 1.0 + 0.07 * (get_time() as f32 * 4.0).sin();
    let rx = camera.len(radius) * 1.15 * pulse;
    let ry = camera.len(radius) * 0.58 * pulse;
    let thorn = color(theme::BAD);

    draw_ellipse(
        cx + 3.0,
        cy + 2.0,
        rx * 2.0,
        ry * 2.0,
        0.0,
        color(theme::SHADOW),
    );
    draw_ellipse(
        cx,
        cy,
        rx * 2.0,
        ry * 2.0,
        0.0,
        shade(theme::HAZARD, 0.7),
    );

    for i in 0..8 {
        let angle = i as f32 * std::f32::consts::TAU / 8.0;
        let bx = cx + angle.cos() * rx;
        let by = cy + angle.sin() * ry;
        let tip = (
            cx + angle.cos() * rx * 1.3,
            cy + angle.sin() * ry * 1.6 - camera.len(6.0),
        );
        draw_triangle(
            vec2(bx - 3.0, by),
            vec2(bx + 3.0, by),
            vec2(tip.0, tip.1),
            thorn,
        );
    }
    draw_ellipse(
        cx,
        cy - camera.len(3.0),
        rx * 1.1,
        ry * 1.1,
        0.0,
        color(theme::HAZARD),
    );
}

// ----------------------------------------------------------------------
// Tanks
// ----------------------------------------------------------------------

fn draw_tank(tank: &TankView, view: &MatchView, camera: &Camera) {
    let (tx, ty) = camera.point(tank.position.x, tank.position.y);
    let radius = camera.len(view.room.tuning.tank_radius);
    let lift = camera.lift(TANK_LIFT);
    let tint = match tank.team {
        Some(team) => theme::TEAM_COLORS[team as usize % 2],
        None => theme::TANK_COLORS[tank.color_slot as usize % 4],
    };

    draw_ellipse(
        tx,
        ty,
        radius * 2.2,
        radius * 1.1,
        0.0,
        color(theme::SHADOW),
    );

    if !tank.alive {
        if view.room.mode == GameMode::Ctf {
            // Waiting to respawn: a ghost footprint.
            draw_ellipse_lines(
                tx,
                ty,
                radius * 2.0,
                radius * 1.0,
                0.0,
                1.5,
                color(theme::TEXT_DIM),
            );
            draw_text(
                "...",
                tx - radius * 0.4,
                ty - lift,
                16.0,
                color(theme::TEXT_DIM),
            );
        } else {
            // Classic: the wreck stays and still blocks.
            draw_ellipse(
                tx,
                ty - lift * 0.3,
                radius * 1.8,
                radius * 0.9,
                0.0,
                color(theme::WRECK),
            );
            draw_line(
                tx - radius * 0.5,
                ty - lift * 0.3 - radius * 0.35,
                tx + radius * 0.5,
                ty - lift * 0.3 + radius * 0.35,
                2.0,
                color(theme::TEXT_DIM),
            );
            draw_line(
                tx - radius * 0.5,
                ty - lift * 0.3 + radius * 0.35,
                tx + radius * 0.5,
                ty - lift * 0.3 - radius * 0.35,
                2.0,
                color(theme::TEXT_DIM),
            );
        }
        return;
    }

    // Project the facing direction; normalize in screen space.
    let direction = forward(tank.rotation_deg);
    let (mut fx, mut fy) = camera.dir(direction.x, direction.y);
    let length = (fx * fx + fy * fy).sqrt().max(0.001);
    fx /= length;
    fy /= length;
    let (px, py) = (-fy, fx);
    let screen_angle = fy.atan2(fx).to_degrees();

    // Angular tank silhouette aligned to the projected facing.
    let fwd = (fx, fy);
    let side = (px, py);
    let center = (tx, ty - lift);

    let hull_len = radius * 0.8;
    let hull_half = radius * 0.55;
    let tread_gap = radius * 0.66;
    let tread_half = radius * 0.24;

    // Base plate: gives the tank thickness under the details.
    draw_ellipse(
        tx,
        ty - lift * 0.35,
        radius * 2.0,
        radius * 1.2,
        screen_angle,
        shade(tint, 0.3),
    );

    // Treads: solid blocks with track links.
    for sign in [-1.0f32, 1.0] {
        let inner = sign * (tread_gap - tread_half);
        let outer = sign * (tread_gap + tread_half);
        let front_inner = offset(center, fwd, side, hull_len, inner);
        let front_outer = offset(center, fwd, side, hull_len, outer);
        let back_inner = offset(center, fwd, side, -hull_len, inner);
        let back_outer = offset(center, fwd, side, -hull_len, outer);

        quad(
            front_inner,
            front_outer,
            back_outer,
            back_inner,
            color(theme::TREAD),
        );

        // Rounded tread ends.
        let front_center = offset(center, fwd, side, hull_len, sign * tread_gap);
        let back_center = offset(center, fwd, side, -hull_len, sign * tread_gap);
        draw_circle(front_center.0, front_center.1, tread_half, color(theme::TREAD));
        draw_circle(back_center.0, back_center.1, tread_half, color(theme::TREAD));

        let links = 5;
        for link in 0..links {
            let along = -hull_len + (link as f32 + 0.5) * (2.0 * hull_len / links as f32);
            let a = offset(center, fwd, side, along, inner);
            let b = offset(center, fwd, side, along, outer);
            draw_line(a.0, a.1, b.0, b.1, 1.0, alpha(theme::TEXT_DIM, 60));
        }
    }

    // Hull: rear block plus a pointed nose.
    let rear_left = offset(center, fwd, side, -hull_len, -hull_half);
    let rear_right = offset(center, fwd, side, -hull_len, hull_half);
    let front_left = offset(center, fwd, side, hull_len * 0.8, -hull_half);
    let front_right = offset(center, fwd, side, hull_len * 0.8, hull_half);
    let nose = offset(center, fwd, side, hull_len * 1.05, 0.0);

    quad(rear_left, rear_right, front_right, front_left, color(tint));
    draw_triangle(
        vec2(front_left.0, front_left.1),
        vec2(front_right.0, front_right.1),
        vec2(nose.0, nose.1),
        color(tint),
    );

    // Hull outline.
    let outline = shade(tint, 0.45);
    draw_line(rear_left.0, rear_left.1, front_left.0, front_left.1, 1.5, outline);
    draw_line(rear_right.0, rear_right.1, front_right.0, front_right.1, 1.5, outline);
    draw_line(front_left.0, front_left.1, nose.0, nose.1, 1.5, outline);
    draw_line(front_right.0, front_right.1, nose.0, nose.1, 1.5, outline);
    draw_line(rear_left.0, rear_left.1, rear_right.0, rear_right.1, 1.5, outline);

    // Round turret with a dome highlight.
    let turret = offset(center, fwd, side, radius * 0.08, 0.0);
    let turret_y = turret.1 - lift * 0.3;
    draw_circle(
        turret.0,
        turret_y + radius * 0.08,
        radius * 0.42,
        shade(tint, 0.45),
    );
    draw_circle(turret.0, turret_y, radius * 0.4, shade(tint, 0.85));
    draw_circle(
        turret.0 - radius * 0.1,
        turret_y - radius * 0.1,
        radius * 0.16,
        alpha(theme::TEXT, 45),
    );

    // Short thick barrel with a muzzle brake.
    let muzzle = offset(center, fwd, side, radius * 1.3, 0.0);
    let muzzle_y = muzzle.1 - lift * 0.3;
    draw_line(
        turret.0,
        turret_y,
        muzzle.0,
        muzzle_y,
        radius * 0.2,
        shade(tint, 0.5),
    );
    draw_line(
        turret.0,
        turret_y - radius * 0.05,
        muzzle.0,
        muzzle_y - radius * 0.05,
        radius * 0.13,
        color(theme::BARREL),
    );
    draw_circle(muzzle.0, muzzle_y, radius * 0.16, color(theme::BARREL));

    // Status rings.
    if tank.shield {
        let pulse = 1.0 + 0.06 * (get_time() as f32 * 6.0).sin();
        draw_ellipse_lines(
            tx,
            ty - lift,
            radius * 2.1 * pulse,
            radius * 1.35 * pulse,
            screen_angle,
            2.0,
            color(theme::ACCENT),
        );
    }
    if tank.disconnected {
        draw_ellipse_lines(
            tx,
            ty,
            radius * 2.4,
            radius * 1.2,
            0.0,
            1.0,
            color(theme::TEXT_DIM),
        );
    }
    if tank.bot {
        draw_circle_lines(
            tx,
            ty - lift * 1.25,
            radius * 0.3,
            1.0,
            color(theme::BACKGROUND),
        );
    }

    // Badge: never rely on colour alone.
    let badge = match tank.team {
        Some(0) => "R".to_string(),
        Some(1) => "B".to_string(),
        _ => format!("{}", tank.color_slot + 1),
    };
    let dims = measure_text(&badge, None, 17, 1.0);
    draw_text(
        &badge,
        tx - dims.width / 2.0,
        ty - lift * 2.4,
        17.0,
        color(theme::TEXT),
    );

    // Carried flag.
    if let Some(team) = tank.carrying_flag {
        let flag = color(theme::TEAM_COLORS[team as usize % 2]);
        draw_line(
            tx,
            ty - lift * 2.0,
            tx,
            ty - lift * 2.0 - 18.0,
            2.0,
            color(theme::TEXT_DIM),
        );
        draw_triangle(
            vec2(tx, ty - lift * 2.0 - 18.0),
            vec2(tx, ty - lift * 2.0 - 8.0),
            vec2(tx + 12.0, ty - lift * 2.0 - 13.0),
            flag,
        );
    }
}

// ----------------------------------------------------------------------
// Bullets, power-ups, flags, effects
// ----------------------------------------------------------------------

fn draw_bullet(bullet: &BulletView, camera: &Camera) {
    let (bx, by) = camera.point(bullet.position.x, bullet.position.y);
    let lift = camera.lift(12.0);

    draw_ellipse(bx, by, 8.0, 4.0, 0.0, color(theme::SHADOW));

    let (dx, dy) = camera.dir(bullet.velocity.x, bullet.velocity.y);
    let length = (dx * dx + dy * dy).sqrt().max(0.001);
    let (dx, dy) = (dx / length, dy / length);

    draw_line(
        bx - dx * 14.0,
        by - lift - dy * 14.0,
        bx,
        by - lift,
        3.0,
        color(theme::BULLET),
    );
    draw_circle(bx, by - lift, 3.5, color(theme::BULLET));
}

fn draw_powerup(powerup: &PowerupDto, camera: &Camera) {
    let (px, py) = camera.point(powerup.position.x, powerup.position.y);
    let bob = (get_time() as f32 * 3.0 + powerup.id as f32).sin() * 3.0;
    let lift = camera.lift(16.0) + bob;
    let spin = get_time() as f32 * 45.0;
    let (tint, label) = match powerup.kind {
        PowerUpKind::Shield => (theme::ACCENT, "S"),
        PowerUpKind::RapidFire => (theme::BAD, "R"),
        PowerUpKind::MultiShot => (theme::GOOD, "M"),
    };

    draw_ellipse(px, py, 14.0, 7.0, 0.0, color(theme::SHADOW));
    draw_poly(px, py - lift, 4, camera.len(11.0), spin, color(tint));
    draw_poly_lines(
        px,
        py - lift,
        4,
        camera.len(11.0),
        spin,
        1.5,
        shade(tint, 0.55),
    );
    let dims = measure_text(label, None, 15, 1.0);
    draw_text(
        label,
        px - dims.width / 2.0,
        py - lift + 5.0,
        15.0,
        color(theme::BACKGROUND),
    );
}

fn draw_flag(flag: &FlagDto, camera: &Camera) {
    let (fx, fy) = camera.point(flag.position.x, flag.position.y);
    let tint = theme::TEAM_COLORS[flag.team as usize % 2];

    draw_ellipse(fx, fy, 16.0, 8.0, 0.0, color(theme::SHADOW));

    let top = fy - camera.lift(40.0);
    let wave = (get_time() as f32 * 3.0 + flag.team as f32).sin() * 2.5;
    draw_line(fx, fy, fx, top, 2.0, color(theme::TEXT_DIM));
    draw_triangle(
        vec2(fx, top),
        vec2(fx, top + 13.0),
        vec2(fx + 15.0, top + 6.5 + wave),
        color(tint),
    );

    match &flag.status {
        FlagStatus::Dropped { .. } => {
            draw_ellipse_lines(fx, fy, 22.0, 11.0, 0.0, 1.0, color(theme::TEXT_DIM));
        }
        FlagStatus::Carried { .. } => {
            draw_circle(fx, top + 6.5, 3.0, color(tint));
        }
        FlagStatus::AtBase => {}
    }
}

fn draw_fx(kind: FxKind, position: Vec2, age: u32, ttl: u32, camera: &Camera) {
    let (ex, ey) = camera.point(position.x, position.y);
    let life = 1.0 - (age as f32 / ttl.max(1) as f32).clamp(0.0, 1.0);
    let lift = camera.lift(12.0);

    match kind {
        FxKind::Explosion => {
            let radius = camera.len(10.0 + age as f32 * 3.0) * (0.4 + 0.6 * life);
            draw_circle(
                ex,
                ey - lift,
                radius.max(1.0),
                alpha(theme::BAD, (120.0 * life) as u8),
            );
            draw_circle_lines(
                ex,
                ey - lift,
                radius.max(1.0),
                2.0,
                color(theme::CRATE),
            );
            draw_circle(
                ex,
                ey - lift,
                radius.max(1.0) * 0.55,
                alpha(theme::BULLET, (140.0 * life) as u8),
            );
            for i in 0..6 {
                let angle = i as f32 * std::f32::consts::TAU / 6.0 + age as f32 * 0.2;
                let distance = camera.len(4.0 + age as f32 * 2.0);
                let particle = if i % 2 == 0 {
                    theme::CRATE
                } else {
                    theme::BAD
                };
                draw_circle(
                    ex + angle.cos() * distance,
                    ey - lift + angle.sin() * distance,
                    2.5,
                    color(particle),
                );
            }
        }
        FxKind::Hit => {
            draw_circle_lines(
                ex,
                ey - lift,
                camera.len(4.0 + age as f32 * 1.5),
                1.5,
                color(theme::BULLET),
            );
        }
        FxKind::Muzzle => {
            draw_circle(ex, ey - lift, camera.len(5.0), alpha(theme::BULLET, 200));
        }
        FxKind::Pickup => {
            draw_circle_lines(
                ex,
                ey - lift,
                camera.len(6.0 + age as f32 * 2.0),
                2.0,
                color(theme::GOOD),
            );
        }
        FxKind::Flag => {
            draw_circle_lines(
                ex,
                ey - lift,
                camera.len(10.0 + age as f32 * 2.0),
                2.0,
                color(theme::ACCENT),
            );
        }
    }
}

// ----------------------------------------------------------------------
// Helpers
// ----------------------------------------------------------------------

/// Fill a screen-space quad with two triangles.
fn quad(
    a: (f32, f32),
    b: (f32, f32),
    c: (f32, f32),
    d: (f32, f32),
    fill: MacroquadColor,
) {
    draw_triangle(vec2(a.0, a.1), vec2(b.0, b.1), vec2(c.0, c.1), fill);
    draw_triangle(vec2(a.0, a.1), vec2(c.0, c.1), vec2(d.0, d.1), fill);
}

/// Point at `along` the forward axis and `across` the side axis.
fn offset(
    origin: (f32, f32),
    forward: (f32, f32),
    side: (f32, f32),
    along: f32,
    across: f32,
) -> (f32, f32) {
    (
        origin.0 + forward.0 * along + side.0 * across,
        origin.1 + forward.1 * along + side.1 * across,
    )
}
