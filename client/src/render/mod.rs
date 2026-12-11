//! Rendering: isometric camera, world and HUD. Procedural shapes only.

pub mod camera;
pub mod hud;
pub mod iso;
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
