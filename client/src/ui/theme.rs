//! Shared palette and sizes.
//!
//! Art direction: dark "arena" UI (obsidian panels, gold trim, cyan and ember
//! accents) with bright, readable gameplay colours. Every tank also carries a
//! letter or number marker, so colour is never the only signal.

// ---- shell / menus -------------------------------------------------
pub const BACKGROUND: u32 = 0x0B0E17;
pub const PANEL: u32 = 0x121828;
pub const PANEL_LIGHT: u32 = 0x1A2235;
pub const BUTTON: u32 = 0x223052;
pub const BUTTON_HOVER: u32 = 0x2E4166;
pub const GOLD: u32 = 0xD9B25F;
pub const GOLD_DIM: u32 = 0x6E5A2E;

// ---- text ----------------------------------------------------------
pub const TEXT: u32 = 0xF3EFE4;
pub const TEXT_DIM: u32 = 0x98A2B8;
pub const ACCENT: u32 = 0x54E0E8;
pub const BAD: u32 = 0xFF5C6B;
pub const GOOD: u32 = 0x4BE3A2;

// ---- arena ---------------------------------------------------------
pub const FLOOR: u32 = 0x151B2B;
pub const GRID: u32 = 0x202A42;
pub const WALL: u32 = 0x3C4C6E;
pub const PILLAR: u32 = 0x4E6188;
pub const CRATE: u32 = 0x8C6234;
pub const HAZARD: u32 = 0x5A2131;
pub const BULLET: u32 = 0xFFE08A;
pub const WRECK: u32 = 0x242A3A;
pub const SHADOW: u32 = 0x05070C;
pub const TREAD: u32 = 0x0E1420;
pub const BARREL: u32 = 0xD8DEEA;

/// Tank colours by colour slot (Classic FFA).
pub const TANK_COLORS: [u32; 4] = [0x54E0E8, 0xFF7A5C, 0xB98BFF, 0x6EE787];
/// CTF teams: Red, Blue.
pub const TEAM_COLORS: [u32; 2] = [0xE8575E, 0x4C9DF0];
