//! Animated menu backdrop: a drifting isometric grid, a faded tank motif and
//! a vignette. Drawn behind every non-match screen.

use ply_engine::prelude::*;

use super::camera::{Camera, WORLD_HEIGHT, WORLD_WIDTH};
use super::{alpha, color, mix, rounded_rect};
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

    draw_tank_motif(sw, sh);

    // Drifting arena grid.
    let camera = Camera::new(sw, sh);
    let drift = (now * 10.0) % 80.0;
    let grid = alpha(theme::RUST, 13);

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
        draw_line(a.0, a.1, b.0, b.1, 2.0, alpha(theme::RUST, 34));
    }

    draw_vignette(sw, sh);
}

/// A huge, faded tank behind the menu content: the Rust-menu artwork slot,
/// drawn with our own silhouette.
fn draw_tank_motif(sw: f32, sh: f32) {
    let scale = (sw.min(sh) / 760.0).max(0.55);
    let cx = sw * 0.7;
    let cy = sh * 0.58;

    // Ground shadow.
    draw_ellipse(
        cx,
        cy + 100.0 * scale,
        640.0 * scale,
        220.0 * scale,
        0.0,
        alpha(theme::SHADOW, 130),
    );

    // Tracks with links.
    for side in [-1.0f32, 1.0] {
        let tx = cx + side * 190.0 * scale;
        rounded_rect(
            tx - 45.0 * scale,
            cy - 120.0 * scale,
            90.0 * scale,
            320.0 * scale,
            32.0 * scale,
            alpha(theme::RUST, 16),
        );
        for link in 0..7 {
            let y = cy - 96.0 * scale + link as f32 * 42.0 * scale;
            draw_line(
                tx - 32.0 * scale,
                y,
                tx + 32.0 * scale,
                y,
                2.0 * scale,
                alpha(theme::RUST, 12),
            );
        }
    }

    // Hull with a pointed nose.
    let hull = alpha(theme::RUST, 14);
    draw_rectangle(
        cx - 145.0 * scale,
        cy - 110.0 * scale,
        290.0 * scale,
        300.0 * scale,
        hull,
    );
    draw_triangle(
        vec2(cx - 145.0 * scale, cy - 110.0 * scale),
        vec2(cx + 145.0 * scale, cy - 110.0 * scale),
        vec2(cx, cy - 210.0 * scale),
        hull,
    );

    // Turret and barrel.
    draw_circle(cx, cy + 10.0 * scale, 100.0 * scale, alpha(theme::RUST, 18));
    draw_circle(cx, cy + 10.0 * scale, 62.0 * scale, alpha(theme::RUST, 12));
    draw_line(
        cx,
        cy + 10.0 * scale,
        cx + 260.0 * scale,
        cy - 150.0 * scale,
        22.0 * scale,
        alpha(theme::RUST, 16),
    );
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
