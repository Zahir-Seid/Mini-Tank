//! The pure reducer: `Action` in, `Effect`s out. No I/O, no clock reads.

use minitank_core::protocol::messages::{ClientMessage, ServerMessage};

use crate::audio::Sound;
use crate::game::view::MatchView;
use crate::net::client::NetEvent;
use crate::net::codec::{AuthResponse, TokenPair, WsTicket};
use crate::net::conn::ConnState;

use super::action::{Action, Effect, LoginField};
use super::screen::{ReconnectTarget, Screen};
use super::state::{
    AppState, PendingRequest, Session, Settings, Stats, VolumeChannel, map_valid_for,
};
use minitank_core::sim::state::GameEvent;

pub fn reduce(state: &mut AppState, action: Action) -> Vec<Effect> {
    match action {
        Action::StorageLoaded(token) => {
            state.storage_available = true;
            match token {
                Some(raw) => match Session::from_storage(&raw) {
                    Some(session) => {
                        state.session = Some(session);
                        state.conn = ConnState::FetchingTicket;
                        state.refresh_attempted = false;
                        state.screen = Screen::Reconnecting {
                            return_to: ReconnectTarget::Home,
                        };
                        vec![Effect::FetchTicket]
                    }
                    None => {
                        // The saved session is unreadable: start clean.
                        state.screen = Screen::Login;
                        vec![Effect::PersistToken(None)]
                    }
                },
                None => {
                    state.screen = Screen::Login;
                    vec![]
                }
            }
        }
        Action::StorageUnavailable(error) => {
            state.storage_available = false;
            state.toast(format!(
                "Storage unavailable ({error}); session will not persist"
            ));
            state.screen = Screen::Login;
            vec![]
        }
        Action::Tick { now, dt } => reduce_tick(state, now, dt),
        Action::FixedTick { button } => reduce_fixed_tick(state, button),

        Action::LoginFieldChanged { field, value } => {
            match field {
                LoginField::Username => state.login.username = value,
                LoginField::Password => state.login.password = value,
            }
            state.login.error = None;
            vec![]
        }
        Action::ToggleAuthMode => {
            state.login.register = !state.login.register;
            state.login.error = None;
            vec![]
        }
        Action::LoginSubmitted => {
            let username = state.login.username.trim().to_string();
            let password = state.login.password.clone();
            if username.is_empty() || password.is_empty() {
                state.login.error = Some("Enter a username and password".to_string());
                return vec![];
            }
            state.login.error = None;
            if state.login.register {
                vec![Effect::Register { username, password }]
            } else {
                vec![Effect::Login { username, password }]
            }
        }
        Action::Logout => {
            let refresh_token = state
                .session
                .as_ref()
                .and_then(|session| session.refresh_token.clone());
            state.session = None;
            state.match_view = None;
            state.lobby = Default::default();
            state.conn = ConnState::Disconnected;
            state.pending = None;
            state.refresh_attempted = false;
            state.screen = Screen::Login;
            let mut effects = vec![Effect::CloseSocket, Effect::PersistToken(None)];
            // Revoke last: closing the socket cancels in-flight HTTP requests.
            if let Some(refresh_token) = refresh_token {
                effects.push(Effect::RevokeSession { refresh_token });
            }
            effects
        }

        Action::QuickMatch(mode) => {
            if state.session.is_none() {
                return vec![];
            }
            state.lobby.mode = Some(mode.clone());
            state.lobby.queued = true;
            state.screen = Screen::Queueing;
            let mut effects = Vec::new();
            if state.conn.is_open() {
                effects.push(Effect::Send(ClientMessage::MatchmakingJoin { mode }));
            } else {
                // Join as soon as the socket is open.
                state.lobby.pending_join = true;
                if matches!(state.conn, ConnState::Disconnected | ConnState::GivingUp) {
                    state.conn = ConnState::FetchingTicket;
                    effects.push(Effect::FetchTicket);
                }
            }
            effects
        }
        Action::OpenPlay => {
            state.play.family = None;
            state.screen = Screen::Play;
            vec![]
        }
        Action::SelectFamily(family) => {
            state.play.family = Some(family);
            vec![]
        }
        Action::BackFromPlay => {
            if state.play.family.is_some() {
                state.play.family = None;
            } else {
                state.screen = Screen::Home;
            }
            vec![]
        }
        Action::SetPractice(practice) => {
            state.play.practice = practice;
            vec![]
        }
        Action::Practice(mode) => {
            if state.session.is_none() {
                return vec![];
            }
            if !state.conn.is_open() {
                state.toast("Not connected - try again in a moment");
                return vec![];
            }
            state.lobby.practice = true;
            let map_id = default_map_for(&mode);
            vec![Effect::Send(ClientMessage::CreatePrivateRoom {
                mode,
                map_id,
            })]
        }
        Action::BackToMenu => {
            state.screen = Screen::Home;
            vec![]
        }
        Action::CancelQueue => {
            state.lobby.queued = false;
            state.lobby.pending_join = false;
            state.lobby.mode = None;
            state.screen = Screen::Home;
            vec![Effect::Send(ClientMessage::MatchmakingLeave)]
        }
        Action::Rematch => {
            if matches!(state.screen, Screen::MatchOver) {
                vec![Effect::Send(ClientMessage::Rematch)]
            } else {
                vec![]
            }
        }
        Action::LeaveRoom => leave_room(state),
        Action::TogglePause => {
            if state.screen.is_match_like() {
                state.paused = !state.paused;
            }
            vec![]
        }
        Action::QuitToMenu => leave_room(state),
        Action::QuitToDesktop => {
            state.paused = false;
            vec![Effect::Quit]
        }
        Action::RestartMatch => {
            // Only local bot play can restart from the pause menu: leave the
            // room and start a fresh practice match.
            if !state.lobby.practice_match {
                return vec![];
            }
            state.paused = false;
            state.match_view = None;
            state.lobby.practice = true;
            state.lobby.practice_match = false;
            // room_state moves us back into the Match screen.
            state.screen = Screen::Home;
            vec![
                Effect::Send(ClientMessage::LeaveRoom),
                Effect::Send(ClientMessage::CreatePrivateRoom {
                    mode: "classic_4".to_string(),
                    map_id: 1,
                }),
            ]
        }
        Action::ToggleDebug => {
            state.debug_overlay = !state.debug_overlay;
            vec![]
        }
        Action::DismissToasts => {
            state.toasts.clear();
            vec![]
        }

        Action::PrivateCodeChanged(code) => {
            state.private.join_code = code;
            vec![]
        }
        Action::PrivateModeChanged(mode) => {
            state.private.map_id = default_map_for(&mode);
            state.private.mode = mode;
            vec![]
        }
        Action::PrivateMapChanged(map_id) => {
            if map_valid_for(&state.private.mode, map_id) {
                state.private.map_id = map_id;
            }
            vec![]
        }
        Action::OpenPrivateRoom => {
            state.screen = Screen::PrivateRoom;
            vec![]
        }
        Action::CreatePrivate => {
            if state.session.is_none() || !state.conn.is_open() {
                state.toast("Not connected - try again in a moment");
                return vec![];
            }
            // Never send a map the mode cannot use (the server would 400).
            if !map_valid_for(&state.private.mode, state.private.map_id) {
                state.private.map_id = default_map_for(&state.private.mode);
            }
            state.private.is_host = true;
            state.lobby.in_private_lobby = true;
            vec![Effect::Send(ClientMessage::CreatePrivateRoom {
                mode: state.private.mode.clone(),
                map_id: state.private.map_id,
            })]
        }
        Action::JoinPrivate => {
            let code = state.private.join_code.trim().to_uppercase();
            if code.is_empty() {
                return vec![];
            }
            if state.session.is_none() || !state.conn.is_open() {
                state.toast("Not connected - try again in a moment");
                return vec![];
            }
            state.private.is_host = false;
            state.lobby.in_private_lobby = true;
            vec![Effect::Send(ClientMessage::JoinPrivateRoom {
                invite_code: code,
            })]
        }
        Action::StartPrivateRoom => {
            if !state.private.is_host {
                return vec![];
            }
            state.lobby.in_private_lobby = false;
            state.screen = Screen::Match;
            vec![Effect::Send(ClientMessage::StartRoom)]
        }
        Action::CopyInviteCode => match &state.private.invite_code {
            Some(code) => vec![Effect::CopyToClipboard(code.clone())],
            None => vec![],
        },
        Action::ToggleChat => {
            state.chat.open = !state.chat.open;
            vec![]
        }
        Action::ChatChanged(text) => {
            state.chat.input = text;
            vec![]
        }
        Action::SendChat => {
            let content = state.chat.input.trim().to_string();
            if content.is_empty() {
                return vec![];
            }
            state.chat.input.clear();
            vec![Effect::Send(ClientMessage::ChatMessage { content })]
        }
        Action::SettingsLoaded(raw) => {
            if let Some(raw) = raw
                && let Some(settings) = Settings::from_json(&raw)
            {
                state.debug_overlay = settings.debug_overlay;
                state.settings = settings;
            }
            vec![]
        }
        Action::OpenSettings => {
            state.screen = Screen::Settings;
            vec![]
        }
        Action::CycleVolume(channel) => {
            match channel {
                VolumeChannel::Master => {
                    state.settings.master_volume = Settings::cycle(state.settings.master_volume)
                }
                VolumeChannel::Effects => {
                    state.settings.effects_volume = Settings::cycle(state.settings.effects_volume)
                }
                VolumeChannel::Music => {
                    state.settings.music_volume = Settings::cycle(state.settings.music_volume)
                }
            }
            vec![Effect::SaveSettings(state.settings.to_json())]
        }
        Action::ToggleScreenShake => {
            state.settings.screen_shake = !state.settings.screen_shake;
            vec![Effect::SaveSettings(state.settings.to_json())]
        }
        Action::ToggleDebugSetting => {
            state.settings.debug_overlay = !state.settings.debug_overlay;
            state.debug_overlay = state.settings.debug_overlay;
            vec![Effect::SaveSettings(state.settings.to_json())]
        }
        Action::BeginRebind => {
            state.settings.rebinding = true;
            vec![]
        }
        Action::KeyCaptured(name) => {
            state.settings.button_key = name;
            state.settings.rebinding = false;
            vec![Effect::SaveSettings(state.settings.to_json())]
        }
        Action::PlayerJoined {
            player_id,
            username,
        } => {
            if let Some(view) = &mut state.match_view {
                view.add_player(player_id, username);
            }
            vec![]
        }
        Action::PlayerLeft { player_id } => {
            if let Some(view) = &mut state.match_view {
                view.remove_player(player_id);
            }
            vec![]
        }
        Action::PlayerReconnect { player_id } => {
            if let Some(view) = &mut state.match_view {
                view.mark_reconnected(player_id);
            }
            vec![]
        }

        Action::Net(event) => reduce_net(state, event),
        Action::RequestStarted { id, request } => {
            state.pending = Some((id, request));
            vec![]
        }
        Action::Toast(message) => {
            state.toast(message);
            vec![]
        }
    }
}

fn reduce_net(state: &mut AppState, event: NetEvent) -> Vec<Effect> {
    match event {
        NetEvent::HttpOk(id, body) => reduce_http_ok(state, id, &body),
        NetEvent::HttpErr(id, error) => reduce_http_err(state, id, error.status, &error.message),
        NetEvent::Connected => {
            state.conn = ConnState::Open;
            let mut effects = Vec::new();
            if let Screen::Reconnecting { return_to } = state.screen.clone() {
                if state.match_view.is_some() && return_to == ReconnectTarget::Match {
                    // The server re-attaches from player:{id}:state; wait for
                    // its room_state, but do not wait forever.
                    state.reconnect_deadline = Some(state.now + 5.0);
                } else {
                    state.screen = Screen::Home;
                    if state.lobby.queued {
                        state.lobby.queued = false;
                        state.lobby.mode = None;
                        state.toast("Reconnected - queue was cancelled");
                    }
                }
            }
            if state.lobby.pending_join
                && let Some(mode) = state.lobby.mode.clone()
            {
                state.lobby.pending_join = false;
                effects.push(Effect::Send(ClientMessage::MatchmakingJoin { mode }));
            }
            effects
        }
        NetEvent::Message { message, bytes } => reduce_server(state, *message, bytes),
        NetEvent::Closed => reduce_lost(state),
        NetEvent::Error(message) => {
            state.toast(format!("Connection error: {message}"));
            reduce_lost(state)
        }
    }
}

fn reduce_http_ok(state: &mut AppState, id: crate::net::client::ReqId, body: &[u8]) -> Vec<Effect> {
    let Some((pending_id, pending)) = state.pending.take() else {
        return vec![];
    };
    if pending_id != id {
        state.pending = Some((pending_id, pending));
        return vec![];
    }

    match pending {
        PendingRequest::Auth { .. } => match serde_json::from_slice::<AuthResponse>(body) {
            Ok(auth) => {
                state.session = Some(Session {
                    token: auth.access_token,
                    refresh_token: Some(auth.refresh_token),
                    player_id: auth.player_id,
                    username: auth.username,
                });
                state.refresh_attempted = false;
                state.login.password.clear();
                state.login.error = None;
                state.conn = ConnState::FetchingTicket;
                state.screen = Screen::Home;
                let persisted = state.session.as_ref().map(Session::to_storage);
                vec![Effect::PersistToken(persisted), Effect::FetchTicket]
            }
            Err(error) => {
                state.login.error = Some(format!("Bad server response ({error})"));
                vec![]
            }
        },
        PendingRequest::Ticket => match serde_json::from_slice::<WsTicket>(body) {
            Ok(ticket) => {
                // The access token worked: a future expiry may refresh again.
                state.refresh_attempted = false;
                state.conn = ConnState::Connecting;
                vec![Effect::Connect {
                    ticket: ticket.ticket,
                }]
            }
            Err(error) => {
                state.toast(format!("Bad ticket response ({error})"));
                state.conn.on_lost(state.now);
                vec![]
            }
        },
        PendingRequest::Refresh => match serde_json::from_slice::<TokenPair>(body) {
            Ok(pair) => {
                let Some(session) = &mut state.session else {
                    return vec![];
                };
                session.token = pair.access_token;
                session.refresh_token = Some(pair.refresh_token);
                let persisted = state.session.as_ref().map(Session::to_storage);
                // Retry the request that hit the expired access token.
                vec![Effect::PersistToken(persisted), Effect::FetchTicket]
            }
            Err(error) => {
                state.toast(format!("Bad refresh response ({error})"));
                end_session(state)
            }
        },
    }
}

fn reduce_http_err(
    state: &mut AppState,
    id: crate::net::client::ReqId,
    status: Option<u16>,
    message: &str,
) -> Vec<Effect> {
    let Some((pending_id, pending)) = state.pending.take() else {
        return vec![];
    };
    if pending_id != id {
        state.pending = Some((pending_id, pending));
        return vec![];
    }

    match status {
        Some(401) => {
            if matches!(pending, PendingRequest::Ticket) {
                // The access token expired. Refresh once; a second 401 for
                // the same expiry ends the session instead of looping.
                if !state.refresh_attempted
                    && let Some(refresh_token) = state
                        .session
                        .as_ref()
                        .and_then(|session| session.refresh_token.clone())
                {
                    state.refresh_attempted = true;
                    return vec![Effect::RefreshToken { refresh_token }];
                }
                end_session(state)
            } else if matches!(pending, PendingRequest::Refresh) {
                // The refresh token itself is expired or revoked.
                end_session(state)
            } else {
                state.login.error = Some("Invalid username or password".to_string());
                vec![]
            }
        }
        Some(429) => {
            retry_after_transient(state, &pending);
            state.toast("Too many requests - slow down a little");
            vec![]
        }
        Some(503) => {
            retry_after_transient(state, &pending);
            state.toast("Server is busy - try again shortly");
            vec![]
        }
        _ => {
            retry_after_transient(state, &pending);
            state.toast(format!("Request failed: {message}"));
            vec![]
        }
    }
}

/// Drop every room-scoped bit of state and tell the server to release the
/// seat. The socket stays open: `leave_room` is all the server needs.
fn leave_room(state: &mut AppState) -> Vec<Effect> {
    state.match_view = None;
    state.lobby = Default::default();
    state.private.invite_code = None;
    state.private.is_host = false;
    state.chat = Default::default();
    state.paused = false;
    state.screen = Screen::Home;
    vec![Effect::Send(ClientMessage::LeaveRoom)]
}

/// A failed ticket/refresh request must not strand the client: let the
/// connection state machine schedule the next attempt.
fn retry_after_transient(state: &mut AppState, pending: &PendingRequest) {
    match pending {
        PendingRequest::Ticket => {
            state.conn.on_lost(state.now);
        }
        PendingRequest::Refresh => {
            // The next ticket 401 may refresh again.
            state.refresh_attempted = false;
            state.conn.on_lost(state.now);
        }
        PendingRequest::Auth { .. } => {}
    }
}

fn reduce_server(state: &mut AppState, message: ServerMessage, bytes: usize) -> Vec<Effect> {
    match message {
        ServerMessage::MatchFound { room_id, .. } => {
            state.lobby.room_id = Some(room_id);
            state.screen = Screen::Match;
            vec![Effect::Send(ClientMessage::JoinRoom { room_id })]
        }
        ServerMessage::RoomState { state: room, .. } => {
            state.match_view = Some(MatchView::new(room));
            state.stats = Stats::default();
            state.reconnect_deadline = None;
            state.screen = if state.lobby.in_private_lobby {
                Screen::PrivateRoom
            } else {
                Screen::Match
            };
            if state.lobby.practice {
                state.lobby.practice = false;
                state.lobby.practice_match = true;
                // The host is already seated: this fills every empty seat
                // with bots and starts the countdown.
                vec![Effect::Send(ClientMessage::StartRoom)]
            } else {
                vec![]
            }
        }
        ServerMessage::Snapshot { snapshot, .. } => {
            let previous_bullets: std::collections::HashSet<u32> = state
                .match_view
                .as_ref()
                .and_then(|view| view.snapshots.back())
                .map(|snap| snap.bullets.iter().map(|bullet| bullet.id).collect())
                .unwrap_or_default();
            if snapshot
                .bullets
                .iter()
                .any(|bullet| !previous_bullets.contains(&bullet.id))
            {
                state.pending_sounds.push(Sound::Shot);
            }
            state
                .pending_sounds
                .extend(sounds_for_events(&snapshot.events));

            if let Some(view) = &mut state.match_view
                && view.push(snapshot, bytes)
            {
                state.stats.snapshots += 1;
                state.stats.last_bytes = bytes;
                if view.is_match_over() {
                    state.screen = Screen::MatchOver;
                } else if matches!(state.screen, Screen::MatchOver) {
                    // A rematch restarts the match without a new room_state:
                    // the next snapshot's phase is what closes the results
                    // panel.
                    state.screen = Screen::Match;
                }
            }
            vec![]
        }
        ServerMessage::Pong { client_time, .. } => {
            if let Some((sent_time, sent_at)) = state.ping.sent
                && sent_time == client_time
            {
                let rtt = (state.now - sent_at) * 1000.0;
                state.ping.ewma_ms = Some(match state.ping.ewma_ms {
                    Some(previous) => previous * 0.8 + rtt * 0.2,
                    None => rtt,
                });
                state.ping.sent = None;
            }
            vec![]
        }
        ServerMessage::Error { code, message } => reduce_server_error(state, code, &message),
        ServerMessage::MatchOver { .. } => {
            state.screen = Screen::MatchOver;
            vec![]
        }
        ServerMessage::GameOver { .. } => {
            state.match_view = None;
            state.lobby.room_id = None;
            state.lobby.practice_match = false;
            state.toast("The room was closed");
            state.screen = Screen::Home;
            vec![]
        }
        ServerMessage::RoomCreated {
            room_id,
            invite_code,
        } => {
            if state.lobby.practice {
                return vec![];
            }
            state.private.invite_code = Some(invite_code);
            state.private.is_host = true;
            state.lobby.room_id = Some(room_id);
            state.screen = Screen::PrivateRoom;
            vec![]
        }
        ServerMessage::PlayerJoined {
            player_id,
            username,
        } => {
            if let Some(view) = &mut state.match_view {
                view.add_player(player_id, username);
            }
            vec![]
        }
        ServerMessage::PlayerLeft { player_id } => {
            if let Some(view) = &mut state.match_view {
                view.remove_player(player_id);
            }
            vec![]
        }
        ServerMessage::PlayerReconnect { player_id } => {
            if let Some(view) = &mut state.match_view {
                view.mark_reconnected(player_id);
            }
            vec![]
        }
        ServerMessage::ChatMessage {
            username, content, ..
        } => {
            let content = super::chat::escape_chat(&content);
            state.chat.push(username, content);
            vec![]
        }
    }
}

fn default_map_for(mode: &str) -> u8 {
    if mode.starts_with("ctf") { 4 } else { 1 }
}

fn sounds_for_events(events: &[GameEvent]) -> Vec<Sound> {
    events
        .iter()
        .map(|event| match event {
            GameEvent::TankDestroyed { .. } => Sound::Explosion,
            GameEvent::BulletHit { .. } | GameEvent::ShieldAbsorbed { .. } => Sound::Hit,
            GameEvent::PowerupPicked { .. } => Sound::Pickup,
            GameEvent::FlagPicked { .. }
            | GameEvent::FlagDropped { .. }
            | GameEvent::FlagReturned { .. }
            | GameEvent::FlagCaptured { .. } => Sound::Flag,
            GameEvent::RoundOver { .. } => Sound::RoundOver,
            GameEvent::MatchOver { .. } => Sound::MatchOver,
        })
        .collect()
}

/// Drop the session and send the user back to Login. Used when the access
/// token cannot be refreshed (or the refresh token is gone too).
fn end_session(state: &mut AppState) -> Vec<Effect> {
    state.session = None;
    state.refresh_attempted = false;
    state.pending = None;
    state.conn = ConnState::Disconnected;
    state.screen = Screen::Login;
    state.toast("Session expired - log in again");
    vec![Effect::PersistToken(None)]
}

fn reduce_server_error(state: &mut AppState, code: u16, message: &str) -> Vec<Effect> {
    match code {
        401 => {
            state.session = None;
            state.refresh_attempted = false;
            state.conn = ConnState::Disconnected;
            state.screen = Screen::Login;
            vec![Effect::PersistToken(None), Effect::CloseSocket]
        }
        404 if state.screen.is_match_like() => {
            state.match_view = None;
            state.lobby.room_id = None;
            state.screen = Screen::Home;
            state.toast("That room no longer exists");
            vec![]
        }
        429 => {
            state.toast("Too many requests - slow down a little");
            vec![]
        }
        503 => {
            state.toast("Server is busy - try again shortly");
            vec![]
        }
        _ => {
            state.toast(format!("{message} ({code})"));
            vec![]
        }
    }
}

/// The socket is gone: start backoff and show the reconnecting overlay when it
/// matters.
fn reduce_lost(state: &mut AppState) -> Vec<Effect> {
    if matches!(
        state.conn,
        ConnState::Backoff { .. } | ConnState::GivingUp | ConnState::Disconnected
    ) {
        return vec![];
    }

    if matches!(state.screen, Screen::Match | Screen::MatchOver) {
        state.screen = Screen::Reconnecting {
            return_to: ReconnectTarget::Match,
        };
        state.reconnect_deadline = None;
    } else if matches!(state.screen, Screen::Queueing) {
        state.lobby.queued = false;
        state.lobby.mode = None;
        state.lobby.pending_join = false;
        state.toast("Connection lost - queue cancelled");
        state.screen = Screen::Home;
    }

    if state.session.is_some() {
        state.conn.on_lost(state.now);
    } else {
        state.conn = ConnState::Disconnected;
    }
    vec![]
}

fn reduce_tick(state: &mut AppState, now: f64, dt: f64) -> Vec<Effect> {
    state.now = now;
    let mut effects = Vec::new();

    if state.conn.tick(now) {
        if state.session.is_some() {
            effects.push(Effect::FetchTicket);
        } else {
            state.conn = ConnState::Disconnected;
        }
    }
    if matches!(state.conn, ConnState::GivingUp) {
        state.conn = ConnState::Disconnected;
        state.toast("Could not reconnect to the server");
        if state.match_view.is_some() {
            state.match_view = None;
            state.screen = Screen::Home;
        } else if !matches!(state.screen, Screen::Login) {
            state.screen = Screen::Home;
        }
    }

    if let Some(view) = &mut state.match_view {
        view.advance(dt);
    }

    if state.conn.is_open() && now - state.last_ping_at >= 2.0 {
        state.last_ping_at = now;
        let client_time = (now * 1000.0) as u64;
        state.ping.sent = Some((client_time, now));
        effects.push(Effect::Send(ClientMessage::Ping { client_time }));
    }

    if let Some(deadline) = state.reconnect_deadline
        && now >= deadline
    {
        state.reconnect_deadline = None;
        state.match_view = None;
        state.lobby.room_id = None;
        state.screen = Screen::Home;
        state.toast("Could not restore the match");
    }

    if state.stats.snapshots > 0 && now - state.stats.window_started >= 1.0 {
        let elapsed = now - state.stats.window_started;
        state.stats.rate = state.stats.snapshots as f64 / elapsed;
        state.stats.snapshots = 0;
        state.stats.window_started = now;
    }

    effects
}

fn reduce_fixed_tick(state: &mut AppState, button: crate::input::ButtonState) -> Vec<Effect> {
    state.last_button = button;
    if state.paused || !matches!(state.screen, Screen::Match | Screen::MatchOver) {
        return vec![];
    }

    state.input_tick = state.input_tick.wrapping_add(1);
    if button.press_edges > 0 {
        state.press_seq = state.press_seq.wrapping_add(button.press_edges);
    }

    let changed = button.down != state.last_sent_button;
    let heartbeat = state.input_tick.is_multiple_of(5);
    if changed || heartbeat || button.press_edges > 0 {
        state.last_sent_button = button.down;
        vec![Effect::Send(ClientMessage::Input {
            button: button.down,
            press_seq: state.press_seq,
        })]
    } else {
        vec![]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::ButtonState;
    use crate::net::client::HttpError;
    use minitank_core::protocol::messages::ServerMessage;
    use minitank_core::sim::phase::{GamePhase, RoundWinner};

    fn fixture(name: &str) -> ServerMessage {
        let path = format!(
            "{}/../core/tests/fixtures/{}",
            env!("CARGO_MANIFEST_DIR"),
            name
        );
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        serde_json::from_str(&text).expect("fixture decodes")
    }

    /// A state with a saved session and an open socket (no Redis needed).
    fn logged_in() -> AppState {
        let mut state = AppState::default();
        reduce(&mut state, Action::StorageLoaded(Some("jwt".to_string())));
        state.pending = Some((crate::net::client::ReqId(1), PendingRequest::Ticket));
        let effects = reduce(
            &mut state,
            Action::Net(NetEvent::HttpOk(
                crate::net::client::ReqId(1),
                br#"{"ticket":"ticket","expires_in":30}"#.to_vec(),
            )),
        );
        assert!(matches!(effects[0], Effect::Connect { .. }));
        reduce(&mut state, Action::Net(NetEvent::Connected));
        assert!(state.conn.is_open());
        assert_eq!(state.screen, Screen::Home);
        state
    }

    #[test]
    fn login_submits_and_stores_the_session() {
        let mut state = AppState::default();
        reduce(&mut state, Action::StorageLoaded(None));
        assert_eq!(state.screen, Screen::Login);

        reduce(
            &mut state,
            Action::LoginFieldChanged {
                field: LoginField::Username,
                value: "alice".to_string(),
            },
        );
        reduce(
            &mut state,
            Action::LoginFieldChanged {
                field: LoginField::Password,
                value: "secret".to_string(),
            },
        );
        let effects = reduce(&mut state, Action::LoginSubmitted);
        assert!(matches!(effects[0], Effect::Login { .. }));

        reduce(
            &mut state,
            Action::RequestStarted {
                id: crate::net::client::ReqId(7),
                request: PendingRequest::Auth { register: false },
            },
        );
        let body = serde_json::json!({
            "access_token":"jwt",
            "refresh_token":"refresh",
            "expires_in":900,
            "player_id":"11111111-1111-1111-1111-111111111111",
            "username":"alice"
        })
        .to_string();
        let effects = reduce(
            &mut state,
            Action::Net(NetEvent::HttpOk(
                crate::net::client::ReqId(7),
                body.into_bytes(),
            )),
        );
        let session = state.session.as_ref().unwrap();
        assert_eq!(session.username, "alice");
        assert_eq!(session.refresh_token.as_deref(), Some("refresh"));
        assert_eq!(state.screen, Screen::Home);
        assert!(matches!(effects[0], Effect::PersistToken(Some(_))));
        assert!(matches!(effects[1], Effect::FetchTicket));
    }

    #[test]
    fn expired_access_token_refreshes_once_then_logs_out() {
        let mut state = logged_in();
        state.session.as_mut().unwrap().refresh_token = Some("refresh-1".to_string());

        state.pending = Some((crate::net::client::ReqId(20), PendingRequest::Ticket));
        let effects = reduce(
            &mut state,
            Action::Net(NetEvent::HttpErr(
                crate::net::client::ReqId(20),
                HttpError {
                    status: Some(401),
                    message: "expired".to_string(),
                },
            )),
        );
        assert!(matches!(
            effects.as_slice(),
            [Effect::RefreshToken { refresh_token }] if refresh_token == "refresh-1"
        ));
        assert!(state.refresh_attempted);

        // A second 401 before the ticket succeeds must not refresh again.
        state.pending = Some((crate::net::client::ReqId(21), PendingRequest::Ticket));
        let effects = reduce(
            &mut state,
            Action::Net(NetEvent::HttpErr(
                crate::net::client::ReqId(21),
                HttpError {
                    status: Some(401),
                    message: "expired".to_string(),
                },
            )),
        );
        assert!(matches!(effects.as_slice(), [Effect::PersistToken(None)]));
        assert_eq!(state.screen, Screen::Login);
        assert!(state.session.is_none());
    }

    #[test]
    fn refresh_success_updates_the_session_and_retries_the_ticket() {
        let mut state = logged_in();
        state.session.as_mut().unwrap().refresh_token = Some("refresh-1".to_string());
        state.pending = Some((crate::net::client::ReqId(30), PendingRequest::Refresh));

        let body = serde_json::json!({
            "access_token":"jwt-2",
            "refresh_token":"refresh-2",
            "expires_in":900
        })
        .to_string();
        let effects = reduce(
            &mut state,
            Action::Net(NetEvent::HttpOk(
                crate::net::client::ReqId(30),
                body.into_bytes(),
            )),
        );

        let session = state.session.as_ref().unwrap();
        assert_eq!(session.token, "jwt-2");
        assert_eq!(session.refresh_token.as_deref(), Some("refresh-2"));
        assert!(matches!(
            effects.as_slice(),
            [Effect::PersistToken(Some(_)), Effect::FetchTicket]
        ));
    }

    #[test]
    fn rejected_refresh_token_logs_out() {
        let mut state = logged_in();
        state.session.as_mut().unwrap().refresh_token = Some("refresh-1".to_string());
        state.pending = Some((crate::net::client::ReqId(40), PendingRequest::Refresh));

        let effects = reduce(
            &mut state,
            Action::Net(NetEvent::HttpErr(
                crate::net::client::ReqId(40),
                HttpError {
                    status: Some(401),
                    message: "expired".to_string(),
                },
            )),
        );

        assert!(matches!(effects.as_slice(), [Effect::PersistToken(None)]));
        assert_eq!(state.screen, Screen::Login);
        assert!(state.session.is_none());
    }

    #[test]
    fn queue_match_room_state_and_snapshot() {
        let mut state = logged_in();
        let effects = reduce(&mut state, Action::QuickMatch("classic_2".to_string()));
        assert_eq!(state.screen, Screen::Queueing);
        assert!(matches!(
            effects[0],
            Effect::Send(ClientMessage::MatchmakingJoin { .. })
        ));

        let room_id = uuid::Uuid::from_u128(42);
        let effects = reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(ServerMessage::MatchFound {
                    room_id,
                    countdown_secs: 5,
                }),
                bytes: 10,
            }),
        );
        assert_eq!(state.screen, Screen::Match);
        assert!(matches!(
            effects[0],
            Effect::Send(ClientMessage::JoinRoom { .. })
        ));

        reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(fixture("server_room_state.json")),
                bytes: 100,
            }),
        );
        assert!(state.match_view.is_some());
        assert_eq!(state.screen, Screen::Match);

        reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(fixture("server_snapshot.json")),
                bytes: 1234,
            }),
        );
        assert_eq!(state.stats.snapshots, 1);
        assert_eq!(state.stats.last_bytes, 1234);
    }

    #[test]
    fn rematch_snapshot_closes_the_match_over_screen() {
        let mut state = logged_in();
        reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(fixture("server_room_state.json")),
                bytes: 100,
            }),
        );

        // The match ends: the results panel takes over.
        let mut over = fixture("server_snapshot.json");
        if let ServerMessage::Snapshot { snapshot, .. } = &mut over {
            snapshot.tick = 100;
            snapshot.phase = GamePhase::MatchOver {
                winner: RoundWinner::Draw,
            };
        }
        reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(over),
                bytes: 100,
            }),
        );
        assert_eq!(state.screen, Screen::MatchOver);

        // A rematch resets the phase and only broadcasts snapshots: the panel
        // must close without waiting for a room_state that never comes.
        let mut restarted = fixture("server_snapshot.json");
        if let ServerMessage::Snapshot { snapshot, .. } = &mut restarted {
            snapshot.tick = 101;
        }
        reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(restarted),
                bytes: 100,
            }),
        );
        assert_eq!(state.screen, Screen::Match);
    }

    #[test]
    fn connection_loss_while_matched_shows_reconnecting() {
        let mut state = logged_in();
        reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(fixture("server_room_state.json")),
                bytes: 100,
            }),
        );
        assert_eq!(state.screen, Screen::Match);

        reduce(&mut state, Action::Net(NetEvent::Closed));
        assert_eq!(
            state.screen,
            Screen::Reconnecting {
                return_to: ReconnectTarget::Match
            }
        );
        assert!(state.conn.is_backoff());

        // A new ticket opens a socket and the server re-attaches the room.
        reduce(
            &mut state,
            Action::Tick {
                now: 10.0,
                dt: 0.016,
            },
        );
        reduce(&mut state, Action::Net(NetEvent::Connected));
        assert!(state.conn.is_open());
        reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(fixture("server_room_state.json")),
                bytes: 100,
            }),
        );
        assert_eq!(state.screen, Screen::Match);
        assert!(state.reconnect_deadline.is_none());
    }

    #[test]
    fn game_over_goes_home() {
        let mut state = logged_in();
        reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(fixture("server_room_state.json")),
                bytes: 100,
            }),
        );
        reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(fixture("server_game_over.json")),
                bytes: 50,
            }),
        );
        assert_eq!(state.screen, Screen::Home);
        assert!(state.match_view.is_none());
    }

    #[test]
    fn join_404_goes_home_with_a_notice() {
        let mut state = logged_in();
        reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(fixture("server_room_state.json")),
                bytes: 100,
            }),
        );
        reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(ServerMessage::Error {
                    code: 404,
                    message: "Room not found".to_string(),
                }),
                bytes: 40,
            }),
        );
        assert_eq!(state.screen, Screen::Home);
        assert!(state.match_view.is_none());
        assert!(state.toasts.iter().any(|t| t.contains("no longer exists")));
    }

    #[test]
    fn ticket_401_returns_to_login() {
        let mut state = logged_in();
        state.pending = Some((crate::net::client::ReqId(9), PendingRequest::Ticket));
        let effects = reduce(
            &mut state,
            Action::Net(NetEvent::HttpErr(
                crate::net::client::ReqId(9),
                HttpError {
                    status: Some(401),
                    message: "unauthorized".to_string(),
                },
            )),
        );
        assert_eq!(state.screen, Screen::Login);
        assert!(state.session.is_none());
        assert!(matches!(effects[0], Effect::PersistToken(None)));
    }

    #[test]
    fn backoff_gives_up_after_the_window() {
        let mut state = logged_in();
        reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(fixture("server_room_state.json")),
                bytes: 100,
            }),
        );
        reduce(&mut state, Action::Net(NetEvent::Closed));
        assert!(state.conn.is_backoff());
        // Past the 60 s window the next loss gives up.
        reduce(
            &mut state,
            Action::Tick {
                now: 100.0,
                dt: 0.016,
            },
        );
        reduce(&mut state, Action::Net(NetEvent::Closed));
        reduce(
            &mut state,
            Action::Tick {
                now: 200.0,
                dt: 0.016,
            },
        );
        assert_eq!(state.screen, Screen::Home);
    }

    #[test]
    fn input_messages_are_rate_limited_to_one_per_tick() {
        let mut state = logged_in();
        reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(fixture("server_room_state.json")),
                bytes: 100,
            }),
        );

        let press = ButtonState {
            down: true,
            press_edges: 1,
        };
        let effects = reduce(&mut state, Action::FixedTick { button: press });
        assert!(matches!(
            effects[0],
            Effect::Send(ClientMessage::Input {
                button: true,
                press_seq: 1
            })
        ));

        // Held: no message until the 5-tick heartbeat.
        let held = ButtonState {
            down: true,
            press_edges: 0,
        };
        for _ in 0..3 {
            assert!(reduce(&mut state, Action::FixedTick { button: held }).is_empty());
        }
        let effects = reduce(&mut state, Action::FixedTick { button: held });
        assert!(matches!(
            effects[0],
            Effect::Send(ClientMessage::Input { .. })
        ));
    }

    #[test]
    fn tap_within_one_frame_fires_with_button_up() {
        let mut state = logged_in();
        reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(fixture("server_room_state.json")),
                bytes: 100,
            }),
        );

        // Press and release inside one frame: one edge, button already up.
        let tap = ButtonState {
            down: false,
            press_edges: 1,
        };
        let effects = reduce(&mut state, Action::FixedTick { button: tap });
        assert!(matches!(
            effects.as_slice(),
            [Effect::Send(ClientMessage::Input {
                button: false,
                press_seq: 1
            })]
        ));
    }

    #[test]
    fn press_seq_is_monotonic_across_matches() {
        let mut state = logged_in();
        reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(fixture("server_room_state.json")),
                bytes: 100,
            }),
        );
        reduce(
            &mut state,
            Action::FixedTick {
                button: ButtonState {
                    down: true,
                    press_edges: 1,
                },
            },
        );
        let seq = state.press_seq;
        reduce(&mut state, Action::LeaveRoom);
        reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(fixture("server_room_state.json")),
                bytes: 100,
            }),
        );
        reduce(
            &mut state,
            Action::FixedTick {
                button: ButtonState {
                    down: false,
                    press_edges: 0,
                },
            },
        );
        reduce(
            &mut state,
            Action::FixedTick {
                button: ButtonState {
                    down: true,
                    press_edges: 1,
                },
            },
        );
        assert!(state.press_seq > seq);
    }

    #[test]
    fn leave_room_keeps_the_socket_open() {
        let mut state = logged_in();
        reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(fixture("server_room_state.json")),
                bytes: 100,
            }),
        );

        let effects = reduce(&mut state, Action::LeaveRoom);
        assert_eq!(state.screen, Screen::Home);
        assert!(state.match_view.is_none());
        assert!(state.conn.is_open(), "leaving must not drop the connection");
        assert!(matches!(
            effects.as_slice(),
            [Effect::Send(ClientMessage::LeaveRoom)]
        ));
    }

    #[test]
    fn practice_creates_a_room_then_starts_it() {
        let mut state = logged_in();
        let effects = reduce(&mut state, Action::Practice("classic_4".to_string()));
        let [Effect::Send(ClientMessage::CreatePrivateRoom { mode, map_id })] = effects.as_slice()
        else {
            panic!("practice must create a private room, got {effects:?}");
        };
        assert_eq!(mode, "classic_4", "practice is host + three bots");
        assert_eq!(*map_id, 1);

        let effects = reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(fixture("server_room_state.json")),
                bytes: 100,
            }),
        );
        assert_eq!(state.screen, Screen::Match);
        assert!(matches!(
            effects.as_slice(),
            [Effect::Send(ClientMessage::StartRoom)]
        ));
    }

    #[test]
    fn play_flow_picks_family_then_mode() {
        use crate::app::state::ModeFamily;

        let mut state = logged_in();
        reduce(&mut state, Action::OpenPlay);
        assert_eq!(state.screen, Screen::Play);
        assert_eq!(state.play.family, None);

        reduce(&mut state, Action::SelectFamily(ModeFamily::Ctf));
        assert_eq!(state.play.family, Some(ModeFamily::Ctf));

        // Back once clears the family, twice leaves the flow.
        reduce(&mut state, Action::BackFromPlay);
        assert!(state.play.family.is_none());
        reduce(&mut state, Action::BackFromPlay);
        assert_eq!(state.screen, Screen::Home);

        // Practice follows the chosen mode and its default map.
        reduce(&mut state, Action::OpenPlay);
        reduce(&mut state, Action::SetPractice(true));
        let effects = reduce(&mut state, Action::Practice("ctf_2v2".to_string()));
        let [Effect::Send(ClientMessage::CreatePrivateRoom { mode, map_id })] = effects.as_slice()
        else {
            panic!("practice must create a private room, got {effects:?}");
        };
        assert_eq!(mode, "ctf_2v2");
        assert_eq!(*map_id, 4);
    }

    #[test]
    fn esc_menu_toggles_and_restart_is_practice_only() {
        let mut state = logged_in();

        // Outside a match, Esc does nothing.
        reduce(&mut state, Action::TogglePause);
        assert!(!state.paused);

        reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(fixture("server_room_state.json")),
                bytes: 100,
            }),
        );
        reduce(&mut state, Action::TogglePause);
        assert!(state.paused);

        // Online matches cannot restart from the menu.
        assert!(reduce(&mut state, Action::RestartMatch).is_empty());

        state.lobby.practice_match = true;
        let effects = reduce(&mut state, Action::RestartMatch);
        assert!(matches!(effects[0], Effect::Send(ClientMessage::LeaveRoom)));
        assert!(matches!(
            effects[1],
            Effect::Send(ClientMessage::CreatePrivateRoom { .. })
        ));
        assert!(!state.paused);
    }

    #[test]
    fn quit_to_menu_leaves_the_room() {
        let mut state = logged_in();
        reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(fixture("server_room_state.json")),
                bytes: 100,
            }),
        );
        reduce(&mut state, Action::TogglePause);
        state.private.invite_code = Some("ABCDEFGH".to_string());

        let effects = reduce(&mut state, Action::QuitToMenu);
        assert_eq!(state.screen, Screen::Home);
        assert!(!state.paused);
        assert!(state.match_view.is_none());
        // The room is left, so the Private room screen must not keep showing
        // its in-room view.
        assert!(state.private.invite_code.is_none());
        assert!(!state.private.is_host);
        assert!(matches!(
            effects.as_slice(),
            [Effect::Send(ClientMessage::LeaveRoom)]
        ));
    }

    #[test]
    fn toasts_are_bounded() {
        let mut state = AppState::default();
        for i in 0..10 {
            reduce(&mut state, Action::Toast(format!("t{i}")));
        }
        assert_eq!(state.toasts.len(), 4);
        assert_eq!(state.toasts.last().unwrap(), "t9");
    }

    #[test]
    fn private_room_create_start_flow() {
        let mut state = logged_in();
        reduce(&mut state, Action::OpenPrivateRoom);
        assert_eq!(state.screen, Screen::PrivateRoom);

        let effects = reduce(&mut state, Action::CreatePrivate);
        assert!(matches!(
            effects.as_slice(),
            [Effect::Send(ClientMessage::CreatePrivateRoom { .. })]
        ));

        let room_id = uuid::Uuid::from_u128(7);
        reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(ServerMessage::RoomCreated {
                    room_id,
                    invite_code: "ABCDEFGH".to_string(),
                }),
                bytes: 60,
            }),
        );
        assert_eq!(state.private.invite_code.as_deref(), Some("ABCDEFGH"));
        assert!(state.private.is_host);

        // The host's room_state keeps the lobby screen open.
        reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(fixture("server_room_state.json")),
                bytes: 100,
            }),
        );
        assert_eq!(state.screen, Screen::PrivateRoom);

        let effects = reduce(&mut state, Action::StartPrivateRoom);
        assert_eq!(state.screen, Screen::Match);
        assert!(matches!(
            effects.as_slice(),
            [Effect::Send(ClientMessage::StartRoom)]
        ));
    }

    #[test]
    fn join_private_room_by_code() {
        let mut state = logged_in();
        reduce(
            &mut state,
            Action::PrivateCodeChanged("abcdefgh".to_string()),
        );
        let effects = reduce(&mut state, Action::JoinPrivate);
        assert!(matches!(
            effects.as_slice(),
            [Effect::Send(ClientMessage::JoinPrivateRoom { invite_code })] if invite_code == "ABCDEFGH"
        ));
        assert!(state.lobby.in_private_lobby);
    }

    #[test]
    fn settings_actions_persist() {
        let mut state = logged_in();
        let effects = reduce(&mut state, Action::CycleVolume(VolumeChannel::Master));
        assert!(matches!(effects.as_slice(), [Effect::SaveSettings(_)]));

        let before = state.settings.screen_shake;
        reduce(&mut state, Action::ToggleScreenShake);
        assert_eq!(state.settings.screen_shake, !before);

        reduce(&mut state, Action::BeginRebind);
        assert!(state.settings.rebinding);
        let effects = reduce(&mut state, Action::KeyCaptured("KeyZ".to_string()));
        assert_eq!(state.settings.button_key, "KeyZ");
        assert!(!state.settings.rebinding);
        assert!(matches!(effects.as_slice(), [Effect::SaveSettings(_)]));
    }

    #[test]
    fn chat_sends_and_escapes_incoming_markup() {
        let mut state = logged_in();
        reduce(&mut state, Action::ToggleChat);
        assert!(state.chat.open);
        reduce(&mut state, Action::ChatChanged("hello".to_string()));
        let effects = reduce(&mut state, Action::SendChat);
        assert!(matches!(
            effects.as_slice(),
            [Effect::Send(ClientMessage::ChatMessage { content })] if content == "hello"
        ));
        assert!(state.chat.input.is_empty());

        reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(ServerMessage::ChatMessage {
                    player_id: uuid::Uuid::from_u128(1),
                    username: "bob".to_string(),
                    content: "<b>hi</b>".to_string(),
                }),
                bytes: 40,
            }),
        );
        let line = state.chat.lines.last().expect("chat line");
        assert!(!line.content.contains('<'));
        assert!(!line.content.contains('>'));
    }

    #[test]
    fn roster_tracks_player_joined_and_left() {
        let mut state = logged_in();
        reduce(
            &mut state,
            Action::Net(NetEvent::Message {
                message: Box::new(fixture("server_room_state.json")),
                bytes: 100,
            }),
        );
        let before = state.match_view.as_ref().unwrap().room.players.len();
        let id = uuid::Uuid::from_u128(55);
        reduce(
            &mut state,
            Action::PlayerJoined {
                player_id: id,
                username: "newbie".to_string(),
            },
        );
        assert_eq!(
            state.match_view.as_ref().unwrap().room.players.len(),
            before + 1
        );
        reduce(&mut state, Action::PlayerLeft { player_id: id });
        assert_eq!(
            state.match_view.as_ref().unwrap().room.players.len(),
            before
        );
    }
}
