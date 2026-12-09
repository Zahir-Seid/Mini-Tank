use crate::error::{AppError, AppResult};
use minitank_core::sim::state::GameMode;

/// One playable matchmaking mode.
#[derive(Debug, Clone, Copy)]
pub struct ModeSpec {
    /// Queue key used by the client and Redis.
    pub key: &'static str,
    pub mode: GameMode,
    /// Default number of players. The per-mode env config may override it.
    pub players: usize,
    pub ctf: bool,
}

/// Every mode the server accepts. Keep this as the single source of truth;
/// the HTTP handlers, WS router and background filler all read from here.
pub const MODES: &[ModeSpec] = &[
    ModeSpec {
        key: "classic_2",
        mode: GameMode::Classic,
        players: 2,
        ctf: false,
    },
    ModeSpec {
        key: "classic_3",
        mode: GameMode::Classic,
        players: 3,
        ctf: false,
    },
    ModeSpec {
        key: "classic_4",
        mode: GameMode::Classic,
        players: 4,
        ctf: false,
    },
    ModeSpec {
        key: "ctf_2v2",
        mode: GameMode::Ctf,
        players: 4,
        ctf: true,
    },
    ModeSpec {
        key: "ctf_3v3",
        mode: GameMode::Ctf,
        players: 6,
        ctf: true,
    },
];

/// Plain queue keys, for code that only needs to sweep every queue.
pub const MODE_KEYS: &[&str] = &["classic_2", "classic_3", "classic_4", "ctf_2v2", "ctf_3v3"];

pub fn spec(key: &str) -> AppResult<ModeSpec> {
    MODES
        .iter()
        .copied()
        .find(|spec| spec.key == key)
        .ok_or(AppError::InvalidGameMode)
}
