//! Animated menu backdrop: a drifting isometric grid, soft glows and a
//! vignette. Drawn behind every non-match screen.

use ply_engine::prelude::*;

use super::camera::{Camera, WORLD_HEIGHT, WORLD_WIDTH};
use super::{alpha, color, mix};
use crate::ui::theme;

pub fn draw() {
    let (sw, sh) = (screen_width(), screen_height());
    let now = get_time() as f32;

    // Vertical gradient in bands (macroquad has no gradient primitive).
    let bands = 32;
    let band_h = sh / bands as f32 + 1.0;
    for i in 0..bands {
        let t = i as f32 / (bands - 1) as f32;
        let hex = mix(
            theme::BACKGROUND,
            mix(theme::PANEL, theme::BACKGROUND, 0.35),
            t,
        );
        draw_rectangle(0.0, i as f32 * band_h, sw, band_h, color(hex));
    }

    // Drifting arena grid.
    let camera = Camera::new(sw, sh);
    let drift = (now * 10.0) % 80.0;
    let grid = alpha(theme::ACCENT, 14);

    let lines_x = ((WORLD_WIDTH + 160.0) / 80.0) as i32;
    for i in 0..=lines_x {
        let x = -80.0 + drift + i as f32 * 80.0;
        let a = camera.point(x, 0.0);
        let b = camera.point(x, WORLD_HEIGHT);
        draw_line(a.0, a.1, b.0, b.1, 1.0, grid);
    }
    let lines_y = ((WORLD_HEIGHT + 160.0) / 80.0) as i32;
    for i in 0..=lines_y {
        let y = -80.0 + drift + i as f32 * 80.0;
        let a = camera.point(0.0, y);
        let b = camera.point(WORLD_WIDTH, y);
        draw_line(a.0, a.1, b.0, b.1, 1.0, grid);
    }

    // Arena outline.
    let corners = camera.arena_corners();
    for i in 0..4 {
        let a = corners[i];
        let b = corners[(i + 1) % 4];
        draw_line(a.0, a.1, b.0, b.1, 2.0, alpha(theme::GOLD, 26));
    }

    // Slow glow orbs.
    for i in 0..6 {
        let phase = now * 0.12 + i as f32 * 1.7;
        let x = sw * (0.5 + 0.38 * phase.cos());
        let y = sh * (0.5 + 0.32 * (phase * 1.3).sin());
        let tint = if i % 2 == 0 {
            theme::ACCENT
        } else {
            theme::GOLD
        };
        for (radius, a) in [(120.0, 5u8), (72.0, 8), (34.0, 12)] {
            draw_circle(x, y, radius, alpha(tint, a));
        }
    }

    draw_vignette(sw, sh);
}

/// Darken the screen edges in stepped strips.
pub fn draw_vignette(sw: f32, sh: f32) {
    for i in 0..6 {
        let a = 70u8.saturating_sub(i as u8 * 11);
        let thickness = 16.0;
        let offset = i as f32 * thickness;
        draw_rectangle(0.0, offset, sw, thickness, alpha(theme::SHADOW, a));
        draw_rectangle(
            0.0,
            sh - offset - thickness,
            sw,
            thickness,
            alpha(theme::SHADOW, a),
        );
        draw_rectangle(offset, 0.0, thickness, sh, alpha(theme::SHADOW, a));
        draw_rectangle(
            sw - offset - thickness,
            0.0,
            thickness,
            sh,
            alpha(theme::SHADOW, a),
        );
    }
}
