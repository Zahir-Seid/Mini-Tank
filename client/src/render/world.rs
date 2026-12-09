//! Draw the match world with procedural shapes.

use minitank_core::sim::ctf::FlagStatus;
use minitank_core::sim::map::{ObstacleKind, ObstacleShape};
use minitank_core::sim::math::forward;
use minitank_core::sim::powerup::PowerUpKind;
use minitank_core::sim::state::GameMode;
use ply_engine::prelude::*;

use crate::game::events::FxKind;
use crate::game::interp::{self, TankView};
use crate::game::view::MatchView;
use crate::render::camera::Camera;
use crate::render::color;
use crate::ui::theme;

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
    let mut camera = *camera;
    if shake_enabled {
        let (dx, dy) = shake_offset(view);
        camera.offset_x += dx;
        camera.offset_y += dy;
    }

    let (x, y, w, h) = camera.world_rect();
    draw_rectangle(x, y, w, h, color(theme::FLOOR));

    // Obstacles (static).
    for obstacle in &view.room.map.obstacles {
        let (cx, cy) = camera.point(obstacle.position.x, obstacle.position.y);
        match obstacle.shape {
            ObstacleShape::Box { half } => {
                let tint = match obstacle.kind {
                    ObstacleKind::Wall => theme::WALL,
                    ObstacleKind::Crate => theme::CRATE,
                    _ => theme::PILLAR,
                };
                let (bw, bh) = (camera.len(half.x * 2.0), camera.len(half.y * 2.0));
                draw_rectangle(cx - bw / 2.0, cy - bh / 2.0, bw, bh, color(tint));
            }
            ObstacleShape::Circle { radius } => {
                let tint = match obstacle.kind {
                    ObstacleKind::Hazard => theme::HAZARD,
                    _ => theme::PILLAR,
                };
                draw_circle(cx, cy, camera.len(radius), color(tint));
                if obstacle.kind == ObstacleKind::Hazard {
                    // Hazards kill on touch: mark them with a cross.
                    let r = camera.len(radius) * 0.5;
                    draw_line(cx - r, cy - r, cx + r, cy + r, 3.0, color(theme::BAD));
                    draw_line(cx - r, cy + r, cx + r, cy - r, 3.0, color(theme::BAD));
                }
            }
        }
    }

    // Flag bases.
    for (team, base) in view.room.map.flag_bases.iter().enumerate() {
        let (bx, by) = camera.point(base.x, base.y);
        let half = 14.0 * camera.scale;
        draw_rectangle_lines(
            bx - half,
            by - half,
            half * 2.0,
            half * 2.0,
            2.0,
            color(theme::TEAM_COLORS[team % 2]),
        );
    }

    if let Some(snapshot) = view.snapshots.back() {
        // Flags.
        for flag in &snapshot.flags {
            let (fx, fy) = camera.point(flag.position.x, flag.position.y);
            let tint = theme::TEAM_COLORS[flag.team as usize % 2];
            match &flag.status {
                FlagStatus::AtBase => {
                    let half = 9.0 * camera.scale;
                    draw_rectangle(fx - half, fy - half, half * 2.0, half * 2.0, color(tint));
                }
                FlagStatus::Carried { .. } => {
                    draw_circle(fx, fy, 8.0 * camera.scale, color(tint));
                }
                FlagStatus::Dropped { .. } => {
                    let half = 7.0 * camera.scale;
                    draw_rectangle(fx - half, fy - half, half * 2.0, half * 2.0, color(tint));
                    draw_rectangle_lines(
                        fx - half - 3.0,
                        fy - half - 3.0,
                        half * 2.0 + 6.0,
                        half * 2.0 + 6.0,
                        1.0,
                        color(theme::TEXT_DIM),
                    );
                }
            }
        }

        // Power-ups.
        for powerup in &snapshot.powerups {
            if !powerup.active {
                continue;
            }
            let (px, py) = camera.point(powerup.position.x, powerup.position.y);
            let size = 10.0 * camera.scale;
            let (tint, label) = match powerup.kind {
                PowerUpKind::Shield => (theme::ACCENT, "S"),
                PowerUpKind::RapidFire => (theme::BAD, "R"),
                PowerUpKind::MultiShot => (theme::GOOD, "M"),
            };
            draw_rectangle(px - size, py - size, size * 2.0, size * 2.0, color(tint));
            draw_text(
                label,
                px - 6.0,
                py + 6.0,
                18.0 * camera.scale,
                color(theme::BACKGROUND),
            );
        }
    }

    // Bullets: a short trail along the velocity.
    for bullet in interp::bullets_at(&view.snapshots, view.render_tick) {
        let (bx, by) = camera.point(bullet.position.x, bullet.position.y);
        let direction = bullet.velocity.normalized();
        draw_line(
            bx,
            by,
            bx - direction.x * 12.0 * camera.scale,
            by - direction.y * 12.0 * camera.scale,
            3.0,
            color(theme::BULLET),
        );
        draw_circle(bx, by, (3.0 * camera.scale).max(1.5), color(theme::BULLET));
    }

    // Tanks and wrecks.
    for tank in interp::tanks_at(&view.snapshots, view.render_tick) {
        draw_tank(&tank, view, &camera);
    }

    // Effects.
    let tick = view.latest_tick;
    for fx in &view.fx.items {
        let Some(position) = fx.position else {
            continue;
        };
        let (ex, ey) = camera.point(position.x, position.y);
        let age = fx.age(tick) as f32;
        match fx.kind {
            FxKind::Explosion => {
                let radius = camera.len(8.0 + age * 3.0);
                draw_circle_lines(ex, ey, radius, 2.0, color(theme::BAD));
                for i in 0..6 {
                    let angle = i as f32 * std::f32::consts::TAU / 6.0 + age * 0.2;
                    let distance = camera.len(4.0 + age * 2.0);
                    draw_circle(
                        ex + angle.cos() * distance,
                        ey + angle.sin() * distance,
                        2.5,
                        color(theme::CRATE),
                    );
                }
            }
            FxKind::Hit => {
                draw_circle_lines(
                    ex,
                    ey,
                    camera.len(4.0 + age * 1.5),
                    1.5,
                    color(theme::BULLET),
                );
            }
            FxKind::Muzzle => {
                draw_circle(ex, ey, camera.len(5.0), color(theme::BULLET));
            }
            FxKind::Pickup => {
                draw_circle_lines(ex, ey, camera.len(6.0 + age * 2.0), 2.0, color(theme::GOOD));
            }
            FxKind::Flag => {
                draw_circle_lines(
                    ex,
                    ey,
                    camera.len(10.0 + age * 2.0),
                    2.0,
                    color(theme::ACCENT),
                );
            }
        }
    }
}

fn draw_tank(tank: &TankView, view: &MatchView, camera: &Camera) {
    let (tx, ty) = camera.point(tank.position.x, tank.position.y);
    let radius = camera.len(view.room.tuning.tank_radius);
    let tint = match tank.team {
        Some(team) => theme::TEAM_COLORS[team as usize % 2],
        None => theme::TANK_COLORS[tank.color_slot as usize % 4],
    };

    if !tank.alive {
        if view.room.mode == GameMode::Ctf {
            // Waiting to respawn: a ghost outline.
            draw_circle_lines(tx, ty, radius, 1.0, color(theme::TEXT_DIM));
            draw_text(
                "…",
                tx - 5.0,
                ty + 5.0,
                18.0 * camera.scale,
                color(theme::TEXT_DIM),
            );
        } else {
            // Classic: the wreck stays and still blocks.
            draw_circle(tx, ty, radius, color(theme::WRECK));
            draw_circle_lines(tx, ty, radius, 2.0, color(theme::TEXT_DIM));
        }
        return;
    }

    draw_circle(tx, ty, radius, color(tint));
    if tank.shield {
        draw_circle_lines(
            tx,
            ty,
            radius + 5.0 * camera.scale,
            2.0,
            color(theme::ACCENT),
        );
    }
    if tank.disconnected {
        draw_circle_lines(
            tx,
            ty,
            radius + 8.0 * camera.scale,
            1.0,
            color(theme::TEXT_DIM),
        );
    }
    if tank.bot {
        draw_circle_lines(tx, ty, radius * 0.55, 1.0, color(theme::BACKGROUND));
    }

    // Rotation 0 faces down, clockwise positive.
    let direction = forward(tank.rotation_deg);
    draw_line(
        tx,
        ty,
        tx + direction.x * radius,
        ty + direction.y * radius,
        4.0 * camera.scale,
        color(theme::BACKGROUND),
    );

    // Never rely on colour alone: team badge in CTF, number in Classic.
    let badge = match tank.team {
        Some(0) => "R".to_string(),
        Some(1) => "B".to_string(),
        _ => format!("{}", tank.color_slot + 1),
    };
    draw_text(
        &badge,
        tx - 5.0,
        ty + 5.0,
        20.0 * camera.scale,
        color(theme::BACKGROUND),
    );

    if let Some(team) = tank.carrying_flag {
        let flag_tint = theme::TEAM_COLORS[team as usize % 2];
        draw_rectangle(
            tx - 4.0,
            ty - radius - 14.0 * camera.scale,
            8.0,
            10.0 * camera.scale,
            color(flag_tint),
        );
    }
}
