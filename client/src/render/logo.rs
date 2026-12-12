//! The MiniTank emblem: a rust-red badge with a white tank glyph.
//!
//! Drawn after the Ply UI so it sits on top of the navigation glass. The UI
//! reserves its space with [`theme::LOGO_SIZE`].

use ply_engine::prelude::*;

use super::{alpha, color, rounded_rect};
use crate::ui::theme;

/// Draw the emblem with its top-left corner at `(x, y)`.
pub fn draw(x: f32, y: f32, size: f32) {
    let s = size / 52.0;
    let badge = color(theme::RUST);
    let glyph = alpha(theme::TEXT, 235);

    rounded_rect(x, y, 52.0 * s, 52.0 * s, 13.0 * s, badge);

    // Tracks.
    rounded_rect(
        x + 10.0 * s,
        y + 13.0 * s,
        9.0 * s,
        28.0 * s,
        4.0 * s,
        glyph,
    );
    rounded_rect(
        x + 33.0 * s,
        y + 13.0 * s,
        9.0 * s,
        28.0 * s,
        4.0 * s,
        glyph,
    );
    // Hull.
    rounded_rect(
        x + 17.0 * s,
        y + 16.0 * s,
        18.0 * s,
        22.0 * s,
        3.0 * s,
        glyph,
    );
    // Turret and barrel.
    draw_circle(x + 26.0 * s, y + 26.0 * s, 7.0 * s, badge);
    draw_line(
        x + 26.0 * s,
        y + 26.0 * s,
        x + 37.0 * s,
        y + 15.0 * s,
        4.0 * s,
        glyph,
    );
}
