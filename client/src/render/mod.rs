//! Rendering: camera, world and HUD. Procedural shapes only.

pub mod camera;
pub mod hud;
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
