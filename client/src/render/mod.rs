//! Rendering: isometric camera, world, HUD, backdrop. Procedural shapes only.

pub mod backdrop;
pub mod camera;
pub mod hud;
pub mod iso;
pub mod logo;
pub mod world;

use ply_engine::prelude::*;

/// Hex palette entry -> macroquad colour.
pub fn color(hex: u32) -> MacroquadColor {
    MacroquadColor::from_rgba(
        ((hex >> 16) & 0xff) as u8,
        ((hex >> 8) & 0xff) as u8,
        (hex & 0xff) as u8,
        255,
    )
}

/// Hex palette entry -> macroquad colour with alpha.
pub fn alpha(hex: u32, alpha: u8) -> MacroquadColor {
    MacroquadColor::from_rgba(
        ((hex >> 16) & 0xff) as u8,
        ((hex >> 8) & 0xff) as u8,
        (hex & 0xff) as u8,
        alpha,
    )
}

/// Darken (factor < 1) or lighten (factor > 1) a hex colour.
pub fn shade(hex: u32, factor: f32) -> MacroquadColor {
    let channel = |shift: u32| {
        ((((hex >> shift) & 0xff) as f32) * factor).clamp(0.0, 255.0) as u8
    };
    MacroquadColor::from_rgba(channel(16), channel(8), channel(0), 255)
}

/// Linear blend between two hex colours.
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let channel = |shift: u32| {
        let from = ((a >> shift) & 0xff) as f32;
        let to = ((b >> shift) & 0xff) as f32;
        (from + (to - from) * t) as u32
    };
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

/// Filled rounded rectangle (rectangle plus four corner circles).
pub fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32, fill: MacroquadColor) {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    if r <= 0.5 {
        draw_rectangle(x, y, w, h, fill);
        return;
    }
    draw_rectangle(x + r, y, w - 2.0 * r, h, fill);
    draw_rectangle(x, y + r, r, h - 2.0 * r, fill);
    draw_rectangle(x + w - r, y + r, r, h - 2.0 * r, fill);
    draw_circle(x + r, y + r, r, fill);
    draw_circle(x + w - r, y + r, r, fill);
    draw_circle(x + r, y + h - r, r, fill);
    draw_circle(x + w - r, y + h - r, r, fill);
}
