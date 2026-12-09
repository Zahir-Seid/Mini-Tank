//! Draw the match world with procedural shapes.

use minitank_core::sim::ctf::FlagStatus;
use minitank_core::sim::map::{ObstacleKind, ObstacleShape};
use minitank_core::sim::math::forward;
use ply_engine::prelude::*;

use crate::game::events::FxKind;
use crate::game::interp;
use crate::game::view::MatchView;
use crate::render::camera::Camera;
use crate::render::color;
use crate::ui::theme;

pub fn draw(view: &MatchView, camera: &Camera) {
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
                draw_rectangle(
                    cx - camera.len(half.x),
                    cy - camera.len(half.y),
                    camera.len(half.x * 2.0),
                    camera.len(half.y * 2.0),
                    color(tint),
                );
            }
            ObstacleShape::Circle { radius } => {
                let tint = match obstacle.kind {
                    ObstacleKind::Hazard => theme::HAZARD,
                    _ => theme::PILLAR,
                };
                draw_circle(cx, cy, camera.len(radius), color(tint));
            }
        }
    }

    // Flag bases.
    for base in &view.room.map.flag_bases {
        let (bx, by) = camera.point(base.x, base.y);
        let half = 12.0 * camera.scale;
        draw_rectangle_lines(
            bx - half,
            by - half,
            half * 2.0,
            half * 2.0,
            2.0,
            color(theme::TEXT_DIM),
        );
    }

    if let Some(snapshot) = view.snapshots.back() {
        // Flags.
        for flag in &snapshot.flags {
            let (fx, fy) = camera.point(flag.position.x, flag.position.y);
            let tint = theme::TEAM_COLORS[flag.team as usize % 2];
            match &flag.status {
                FlagStatus::AtBase => {
                    let half = 8.0 * camera.scale;
                    draw_rectangle(fx - half, fy - half, half * 2.0, half * 2.0, color(tint));
                }
                FlagStatus::Carried { .. } => draw_circle(fx, fy, 7.0 * camera.scale, color(tint)),
                FlagStatus::Dropped { .. } => {
                    let half = 6.0 * camera.scale;
                    draw_rectangle(fx - half, fy - half, half * 2.0, half * 2.0, color(tint));
                }
            }
        }

        // Power-ups.
        for powerup in &snapshot.powerups {
            if !powerup.active {
                continue;
            }
            let (px, py) = camera.point(powerup.position.x, powerup.position.y);
            let size = 9.0 * camera.scale;
            draw_rectangle(
                px - size,
                py - size,
                size * 2.0,
                size * 2.0,
                color(theme::GOOD),
            );
        }
    }

    // Bullets: extrapolated from velocity.
    for bullet in interp::bullets_at(&view.snapshots, view.render_tick) {
        let (bx, by) = camera.point(bullet.position.x, bullet.position.y);
        draw_circle(bx, by, (4.0 * camera.scale).max(2.0), color(theme::BULLET));
    }

    // Tanks and wrecks.
    for tank in interp::tanks_at(&view.snapshots, view.render_tick) {
        let (tx, ty) = camera.point(tank.position.x, tank.position.y);
        let radius = camera.len(view.room.tuning.tank_radius);
        let tint = match tank.team {
            Some(team) => theme::TEAM_COLORS[team as usize % 2],
            None => theme::TANK_COLORS[tank.color_slot as usize % 4],
        };
        if !tank.alive {
            draw_circle(tx, ty, radius, color(theme::WRECK));
            draw_circle_lines(tx, ty, radius, 2.0, color(theme::TEXT_DIM));
            continue;
        }

        draw_circle(tx, ty, radius, color(tint));
        if tank.shield {
            draw_circle_lines(
                tx,
                ty,
                radius + 4.0 * camera.scale,
                2.0,
                color(theme::ACCENT),
            );
        }
        if tank.disconnected {
            draw_circle_lines(
                tx,
                ty,
                radius + 7.0 * camera.scale,
                1.0,
                color(theme::TEXT_DIM),
            );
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
        // Never rely on colour alone: number the tank by colour slot.
        draw_text(
            format!("{}", tank.color_slot + 1),
            tx - 5.0,
            ty + 5.0,
            20.0 * camera.scale,
            color(theme::BACKGROUND),
        );
    }

    // Effects: expanding rings.
    let tick = view.latest_tick;
    for fx in &view.fx.items {
        let Some(position) = fx.position else {
            continue;
        };
        let (ex, ey) = camera.point(position.x, position.y);
        let age = fx.age(tick) as f32;
        let radius = camera.len(6.0 + age * 2.5);
        let tint = match fx.kind {
            FxKind::Explosion => theme::BAD,
            FxKind::Hit => theme::BULLET,
            _ => theme::GOOD,
        };
        draw_circle_lines(ex, ey, radius, 2.0, color(tint));
    }
}
