//! Everything the client remembers between frames. Mutated only by `reduce`.

use uuid::Uuid;

use crate::game::view::MatchView;
use crate::input::ButtonState;
use crate::net::client::ReqId;
use crate::net::conn::ConnState;

use super::screen::{ReconnectTarget, Screen};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Session {
    pub token: String,
    pub player_id: Uuid,
    pub username: String,
}

#[derive(Debug, Clone, Default)]
pub struct LoginForm {
    pub username: String,
    pub password: String,
    /// true = register, false = login.
    pub register: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct LobbyState {
    pub mode: Option<String>,
    pub room_id: Option<Uuid>,
    pub queued: bool,
    /// Send the queue join as soon as the socket is open.
    pub pending_join: bool,
    /// The next room_state is a practice room: start it with bots.
    pub practice: bool,
    /// The current match was started from Practice (local bot play).
    pub practice_match: bool,
}

#[derive(Debug, Clone, Default)]
pub struct PingState {
    /// Smoothed round-trip time in milliseconds.
    pub ewma_ms: Option<f64>,
    /// (client_time sent, local seconds when sent).
    pub sent: Option<(u64, f64)>,
}

#[derive(Debug, Clone, Default)]
pub struct Stats {
    pub snapshots: u32,
    pub window_started: f64,
    pub rate: f64,
    pub last_bytes: usize,
}

/// The HTTP request currently in flight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingRequest {
    Auth { register: bool },
    Ticket,
}

pub struct AppState {
    pub screen: Screen,
    pub session: Option<Session>,
    pub conn: ConnState,
    pub login: LoginForm,
    pub lobby: LobbyState,
    pub match_view: Option<MatchView>,
    pub toasts: Vec<String>,
    pub pending: Option<(ReqId, PendingRequest)>,
    /// Monotonic seconds, injected by `Action::Tick`.
    pub now: f64,
    /// Monotonic for the whole app session; never reset by reconnect/rematch.
    pub press_seq: u32,
    pub last_sent_button: bool,
    pub input_tick: u32,
    pub last_ping_at: f64,
    pub ping: PingState,
    pub stats: Stats,
    pub storage_available: bool,
    /// If the socket reopens but no room_state arrives by then, the room is gone.
    pub reconnect_deadline: Option<f64>,
    pub debug_overlay: bool,
    pub last_button: ButtonState,
    /// Esc menu is open.
    pub paused: bool,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            screen: Screen::Boot,
            session: None,
            conn: ConnState::Disconnected,
            login: LoginForm::default(),
            lobby: LobbyState::default(),
            match_view: None,
            toasts: Vec::new(),
            pending: None,
            now: 0.0,
            press_seq: 0,
            last_sent_button: false,
            input_tick: 0,
            last_ping_at: 0.0,
            ping: PingState::default(),
            stats: Stats::default(),
            storage_available: false,
            reconnect_deadline: None,
            debug_overlay: false,
            last_button: ButtonState::default(),
            paused: false,
        }
    }
}

impl AppState {
    pub fn toast(&mut self, message: impl Into<String>) {
        let message = message.into();
        // Keep only the newest few toasts.
        self.toasts.push(message);
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub fn reconnect_target(&self) -> Option<ReconnectTarget> {
        match &self.screen {
            Screen::Reconnecting { return_to } => Some(*return_to),
            _ => None,
        }
    }
}
