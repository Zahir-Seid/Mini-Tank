use serde::{Deserialize, Serialize};

/// Result of a round. Classic reports a color slot, CTF a team,
/// `Draw` when nobody survives / captures are tied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum RoundWinner {
    Player(u8),
    Team(u8),
    Draw,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum GamePhase {
    /// Waiting for players to join.
    Waiting,
    Countdown {
        ticks_remaining: u32,
    },
    InProgress,
    /// Showing the round result before the next round.
    RoundOver {
        winner: RoundWinner,
        ticks_remaining: u32,
    },
    /// Match finished.
    MatchOver {
        winner: RoundWinner,
    },
}

impl GamePhase {
    pub fn is_active(&self) -> bool {
        matches!(self, GamePhase::InProgress)
    }

    pub fn is_waiting(&self) -> bool {
        matches!(self, GamePhase::Waiting)
    }

    pub fn is_round_over(&self) -> bool {
        matches!(self, GamePhase::RoundOver { .. })
    }

    pub fn is_match_over(&self) -> bool {
        matches!(self, GamePhase::MatchOver { .. })
    }

    pub fn is_over(&self) -> bool {
        matches!(
            self,
            GamePhase::RoundOver { .. } | GamePhase::MatchOver { .. }
        )
    }
}
