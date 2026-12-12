//! Actions into the reducer and effects out of it.

use minitank_core::protocol::messages::ClientMessage;

use crate::input::ButtonState;
use crate::net::client::{NetEvent, ReqId};

use super::state::{ModeFamily, PendingRequest, VolumeChannel};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginField {
    Username,
    Password,
}

#[derive(Debug)]
pub enum Action {
    /// Boot finished reading persisted state.
    StorageLoaded(Option<String>),
    StorageUnavailable(String),

    /// Wall clock, injected every frame (time is data, not a dependency).
    Tick {
        now: f64,
        dt: f64,
    },
    /// Fixed 30 Hz simulation tick.
    FixedTick {
        button: ButtonState,
    },

    Net(NetEvent),

    LoginFieldChanged {
        field: LoginField,
        value: String,
    },
    ToggleAuthMode,
    LoginSubmitted,
    Logout,

    QuickMatch(String),
    /// Open the two-step Play flow.
    OpenPlay,
    /// Step one of the Play flow: Deathmatch or CTF.
    SelectFamily(ModeFamily),
    /// Step back: clear the family, or leave the Play flow.
    BackFromPlay,
    /// Play the chosen mode against bots instead of matchmaking.
    TogglePractice,
    /// Create a private room and immediately start it with bots.
    Practice(String),
    CancelQueue,
    /// Home mode picker (classic_2/3/4).
    SelectMode(String),
    /// Leave the current menu section for Home.
    BackToMenu,

    // ---- private rooms ----
    PrivateCodeChanged(String),
    PrivateModeChanged(String),
    PrivateMapChanged(u8),
    OpenPrivateRoom,
    CreatePrivate,
    JoinPrivate,
    StartPrivateRoom,
    CopyInviteCode,

    // ---- chat ----
    ToggleChat,
    ChatChanged(String),
    SendChat,

    // ---- settings ----
    SettingsLoaded(Option<String>),
    OpenSettings,
    CloseSettings,
    CycleVolume(VolumeChannel),
    ToggleScreenShake,
    ToggleDebugSetting,
    BeginRebind,
    KeyCaptured(String),

    // ---- roster ----
    PlayerJoined {
        player_id: uuid::Uuid,
        username: String,
    },
    PlayerLeft {
        player_id: uuid::Uuid,
    },
    PlayerReconnect {
        player_id: uuid::Uuid,
    },

    Rematch,
    LeaveRoom,
    TogglePause,
    QuitToMenu,
    QuitToDesktop,
    RestartMatch,

    ToggleDebug,
    DismissToasts,

    /// An effect runner started an HTTP request.
    RequestStarted {
        id: ReqId,
        request: PendingRequest,
    },
    /// An effect runner needs a toast shown.
    Toast(String),
}

/// Side effects requested by `reduce`. Executed by the effect runner.
#[derive(Debug)]
pub enum Effect {
    Register {
        username: String,
        password: String,
    },
    Login {
        username: String,
        password: String,
    },
    FetchTicket,
    Connect {
        ticket: String,
    },
    Send(ClientMessage),
    /// Exchange the refresh token for a new access token.
    RefreshToken { refresh_token: String },
    /// Best-effort server-side revocation on logout.
    RevokeSession { refresh_token: String },
    CloseSocket,
    PersistToken(Option<String>),
    /// Exit the process (native only; the web UI hides the option).
    Quit,
    SaveSettings(String),
    CopyToClipboard(String),
}
