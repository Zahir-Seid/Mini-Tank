//! Shared palette and sizes. Original, colour-blind-safe-ish hues; every tank
//! also gets a number marker so colour is never the only signal.

pub const BACKGROUND: u32 = 0x10141C;
pub const FLOOR: u32 = 0x1C2430;
pub const WALL: u32 = 0x4A5568;
pub const PILLAR: u32 = 0x5B6B80;
pub const CRATE: u32 = 0x8A6D3B;
pub const HAZARD: u32 = 0x7A3B4A;
pub const BULLET: u32 = 0xF2E06B;
pub const WRECK: u32 = 0x2A2F38;
pub const TEXT: u32 = 0xE6EAF0;
pub const TEXT_DIM: u32 = 0x9AA4B2;
pub const ACCENT: u32 = 0x4FC3F7;
pub const BAD: u32 = 0xEF5350;
pub const GOOD: u32 = 0x66BB6A;

/// Tank colours by colour slot (classic FFA).
pub const TANK_COLORS: [u32; 4] = [0x4FC3F7, 0xFF8A65, 0xBA68C8, 0x81C784];
/// CTF teams: Red, Blue.
pub const TEAM_COLORS: [u32; 2] = [0xE57373, 0x64B5F6];

pub const PANEL: u32 = 0x1E2633;
pub const BUTTON: u32 = 0x2C3A4E;
pub const BUTTON_HOVER: u32 = 0x3A4C66;

/// Isometric world extras.
pub const SHADOW: u32 = 0x0B0E13;
pub const GRID: u32 = 0x232D3B;
pub const TREAD: u32 = 0x141A22;
pub const BARREL: u32 = 0xC3CCD9;
