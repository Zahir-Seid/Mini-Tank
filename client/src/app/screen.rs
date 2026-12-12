//! Screens and transitions.

/// Where a reconnect should land when it succeeds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconnectTarget {
    Home,
    Queueing,
    PrivateRoom,
    Settings,
    Match,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Screen {
    Boot,
    Login,
    Home,
    Play,
    Queueing,
    PrivateRoom,
    Settings,
    Match,
    MatchOver,
    /// Overlay shown while the connection is being restored.
    Reconnecting {
        return_to: ReconnectTarget,
    },
}

impl Screen {
    pub fn is_match_like(&self) -> bool {
        matches!(
            self,
            Screen::Match | Screen::MatchOver | Screen::Reconnecting { .. }
        )
    }

    pub fn label(&self) -> &'static str {
        match self {
            Screen::Boot => "Boot",
            Screen::Login => "Login",
            Screen::Home => "Home",
            Screen::Play => "Play",
            Screen::Queueing => "Queueing",
            Screen::PrivateRoom => "PrivateRoom",
            Screen::Settings => "Settings",
            Screen::Match => "Match",
            Screen::MatchOver => "MatchOver",
            Screen::Reconnecting { .. } => "Reconnecting",
        }
    }
}
