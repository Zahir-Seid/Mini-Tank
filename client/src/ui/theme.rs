//! Shared palette and sizes.
//!
//! Art direction: rust-red accent over near-black glass, warm off-white text.
//! World/HUD colours are opaque hex for the macroquad renderer; the UI layers
//! that need translucency are RGBA tuples that Ply's `Color` accepts directly.

// ---- shell / menus -------------------------------------------------
pub const BACKGROUND: u32 = 0x0A0C10;
pub const PANEL: u32 = 0x14161C;
pub const PANEL_LIGHT: u32 = 0x1D2029;
pub const BUTTON: u32 = 0x1E1B1C;
pub const BUTTON_HOVER: u32 = 0x2E2627;
/// The rust-red accent that replaced the old gold chrome.
pub const RUST: u32 = 0xC4453A;
pub const RUST_DIM: u32 = 0x6E2A24;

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

// ---- translucent UI layers (RGBA) ----------------------------------
pub type UiColor = (u8, u8, u8, u8);

/// Left navigation column: nearly opaque so text stays readable.
pub const GLASS_DEEP: UiColor = (8, 9, 13, 228);
/// Content panels floating over the backdrop.
pub const GLASS: UiColor = (16, 18, 24, 205);
/// Chips and raised rows.
pub const GLASS_LIGHT: UiColor = (34, 36, 44, 190);
/// Hairline border on glass.
pub const GLASS_BORDER: UiColor = (255, 255, 255, 20);
/// Inner top highlight that sells the glass edge.
pub const GLASS_HIGHLIGHT: UiColor = (255, 255, 255, 8);
/// Selected navigation row.
pub const NAV_ACTIVE: UiColor = (196, 69, 58, 205);
/// Hover/soft selection.
pub const NAV_HOVER: UiColor = (196, 69, 58, 45);
/// Dim the whole screen behind a modal.
pub const OVERLAY: UiColor = (5, 6, 9, 150);

// ---- layout ---------------------------------------------------------
/// Size of the drawn tank emblem, and the logo row height.
pub const LOGO_SIZE: f32 = 52.0;
/// Where the navigation column places the emblem (its top-left corner).
pub const LOGO_X: f32 = 20.0;
pub const LOGO_Y: f32 = 22.0;

/// Tank colours by colour slot (Classic FFA).
pub const TANK_COLORS: [u32; 4] = [0x54E0E8, 0xFF7A5C, 0xB98BFF, 0x6EE787];
/// CTF teams: Red, Blue.
pub const TEAM_COLORS: [u32; 2] = [0xE8575E, 0x4C9DF0];
