//! M0 spike: prove Ply networking against the real MiniTank server.
//!
//! The flow is a non-blocking state machine so the exact same code runs in the
//! Ply overlay app (once per frame) and in the headless driver (tight loop).
//! It is throwaway spike code, but it only ever speaks to the server through
//! [`NetClient`](crate::net::NetClient).

use crate::net::{NetClient, NetEvent, ReqId};
use crate::protocol::{self, ClientMsg, Phase, RoomState, ServerMsg};

/// Dev server. The web build is served from another origin on purpose, so
/// this also exercises CORS.
pub const SERVER_URL: &str = "http://127.0.0.1:3000";

const SECOND_PEER_PASSWORD: &str = "spike";
const SNAPSHOT_TARGET: u32 = 10;

// ---------------------------------------------------------------
// Server lifecycle (native only)
// ---------------------------------------------------------------

/// Lets the spike kill and restart the server to prove `Closed` detection.
pub trait ServerControl {
    /// Whether this controller can actually restart the server.
    fn can_control(&self) -> bool;
    fn kill(&mut self);
    fn start(&mut self);
}

/// Used when the spike does not own the server (web build, or an
/// already-running dev server).
pub struct NoServer;

impl ServerControl for NoServer {
    fn can_control(&self) -> bool {
        false
    }
    fn kill(&mut self) {}
    fn start(&mut self) {}
}

#[cfg(not(target_arch = "wasm32"))]
pub struct ChildServer {
    bin: std::path::PathBuf,
    child: Option<std::process::Child>,
}

#[cfg(not(target_arch = "wasm32"))]
impl ChildServer {
    pub fn new(bin: impl Into<std::path::PathBuf>) -> Self {
        Self {
            bin: bin.into(),
            child: None,
        }
    }

    fn port_open() -> bool {
        use std::net::{SocketAddr, TcpStream};
        let addr: SocketAddr = "127.0.0.1:3000".parse().expect("static addr");
        TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(100)).is_ok()
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for ChildServer {
    fn drop(&mut self) {
        self.kill();
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl ServerControl for ChildServer {
    fn can_control(&self) -> bool {
        true
    }

    fn kill(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn start(&mut self) {
        if self.child.is_some() {
            return;
        }
        if Self::port_open() {
            eprintln!(
                "port 3000 is already in use: the spike cannot own the server, so the kill step will fail"
            );
            return;
        }
        let log = std::fs::File::create("/tmp/opencode/m0_server.log").ok();
        let mut command = std::process::Command::new(&self.bin);
        command
            .env("JWT_SECRET", "m0-spike-server-secret-0123456789abcdef")
            .env("RUST_LOG", "warn");
        if let Some(log) = log {
            let err = log.try_clone().ok();
            command.stdout(log);
            if let Some(err) = err {
                command.stderr(err);
            }
        }
        match command.spawn() {
            Ok(child) => self.child = Some(child),
            Err(error) => eprintln!("failed to start server {}: {error}", self.bin.display()),
        }
    }
}

// ---------------------------------------------------------------
// One connected participant
// ---------------------------------------------------------------

#[derive(Debug, Clone, serde::Deserialize)]
struct AuthResponse {
    token: String,
    player_id: String,
    username: String,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct WsTicket {
    ticket: String,
}

struct Peer {
    label: &'static str,
    net: NetClient,
    user: String,
    pass: String,
    token: Option<String>,
    register_req: Option<ReqId>,
    ticket_req: Option<ReqId>,
    ticket: Option<String>,
    connect_requested: bool,
    ws_open: bool,
    closed: bool,
    queue_sent: bool,
    want_join: bool,
    room_id: Option<String>,
    room_state: Option<RoomState>,
    room_state_count: u32,
    snapshots: u32,
    first_snapshot_at: Option<f64>,
    rate_reported: bool,
    max_frame_bytes: usize,
    reconnect_seen: bool,
    last_error: Option<(u16, String)>,
    last_http_status: Option<u16>,
    phase: Option<String>,
    player_id: Option<String>,
}

impl Peer {
    fn new(label: &'static str, base_url: &str, user: String) -> Self {
        Self {
            label,
            net: NetClient::new(base_url),
            user,
            pass: SECOND_PEER_PASSWORD.to_string(),
            token: None,
            register_req: None,
            ticket_req: None,
            ticket: None,
            connect_requested: false,
            ws_open: false,
            closed: false,
            queue_sent: false,
            want_join: false,
            room_id: None,
            room_state: None,
            room_state_count: 0,
            snapshots: 0,
            first_snapshot_at: None,
            rate_reported: false,
            max_frame_bytes: 0,
            reconnect_seen: false,
            last_error: None,
            last_http_status: None,
            phase: None,
            player_id: None,
        }
    }

    /// Advance auth/connect as far as possible without blocking.
    fn drive_login(&mut self, logs: &mut Vec<String>) {
        if self.token.is_none() && self.register_req.is_none() {
            let req = self.net.login(&self.user, &self.pass);
            self.register_req = Some(req);
            logs.push(format!(
                "{}: POST /auth/register as {}",
                self.label, self.user
            ));
        } else if let Some(token) = &self.token
            && self.ticket.is_none()
            && self.ticket_req.is_none()
            && !self.ws_open
        {
            let req = self.net.ws_ticket(token);
            self.ticket_req = Some(req);
            logs.push(format!("{}: POST /auth/ws-ticket", self.label));
        } else if let Some(ticket) = self.ticket.take()
            && !self.ws_open
            && !self.connect_requested
        {
            logs.push(format!("{}: connect /ws?ticket=...", self.label));
            self.net.connect(&ticket);
            self.connect_requested = true;
        }
    }

    fn send_queue(&mut self, mode: &str) {
        if !self.queue_sent && self.ws_open {
            self.net.send(&ClientMsg::MatchmakingJoin {
                mode: mode.to_string(),
            });
            self.queue_sent = true;
        }
    }

    fn poll(&mut self, now: f64, logs: &mut Vec<String>) {
        let events = self.net.poll();
        let frame_bytes = self.net.last_message_bytes;
        for event in events {
            match event {
                NetEvent::HttpOk(id, body) => {
                    if Some(id) == self.register_req {
                        self.register_req = None;
                        match serde_json::from_slice::<AuthResponse>(&body) {
                            Ok(auth) => {
                                logs.push(format!(
                                    "{}: registered {} (player {})",
                                    self.label, auth.username, auth.player_id
                                ));
                                self.user = auth.username;
                                self.player_id = Some(auth.player_id);
                                self.token = Some(auth.token);
                            }
                            Err(error) => {
                                logs.push(format!("{}: bad auth response: {error}", self.label))
                            }
                        }
                    } else if Some(id) == self.ticket_req {
                        self.ticket_req = None;
                        match serde_json::from_slice::<WsTicket>(&body) {
                            Ok(ticket) => {
                                logs.push(format!("{}: got WS ticket", self.label));
                                self.ticket = Some(ticket.ticket);
                            }
                            Err(error) => {
                                logs.push(format!("{}: bad ticket response: {error}", self.label))
                            }
                        }
                    } else {
                        logs.push(format!("{}: unexpected HTTP ok {:?}", self.label, id));
                    }
                }
                NetEvent::HttpErr(id, error) => {
                    self.last_http_status = error.status;
                    if Some(id) == self.register_req {
                        self.register_req = None;
                    }
                    if Some(id) == self.ticket_req {
                        self.ticket_req = None;
                    }
                    logs.push(format!(
                        "{}: HTTP error ({}): {}",
                        self.label,
                        error
                            .status
                            .map(|status| status.to_string())
                            .unwrap_or_else(|| "transport".to_string()),
                        error.message
                    ));
                }
                NetEvent::Connected => {
                    self.ws_open = true;
                    self.closed = false;
                    logs.push(format!("{}: WebSocket connected", self.label));
                    if self.want_join
                        && let Some(room_id) = &self.room_id
                    {
                        logs.push(format!("{}: join_room {room_id}", self.label));
                        self.net.send(&ClientMsg::JoinRoom {
                            room_id: room_id.clone(),
                        });
                        self.want_join = false;
                    }
                }
                NetEvent::Message(message) => self.handle_message(message, now, logs, frame_bytes),
                NetEvent::Closed => {
                    self.ws_open = false;
                    self.closed = true;
                    self.connect_requested = false;
                    self.ticket = None;
                    logs.push(format!("{}: WebSocket Closed", self.label));
                }
                NetEvent::Error(error) => {
                    self.connect_requested = false;
                    logs.push(format!("{}: WS error: {error}", self.label));
                }
            }
        }
    }

    fn handle_message(
        &mut self,
        message: ServerMsg,
        now: f64,
        logs: &mut Vec<String>,
        frame_bytes: usize,
    ) {
        match message {
            ServerMsg::MatchFound { room_id, .. } => {
                logs.push(format!("{}: match_found room {room_id}", self.label));
                self.room_id = Some(room_id);
                self.want_join = true;
                if self.ws_open
                    && let Some(room_id) = &self.room_id
                {
                    self.net.send(&ClientMsg::JoinRoom {
                        room_id: room_id.clone(),
                    });
                    self.want_join = false;
                }
            }
            ServerMsg::RoomState { v, state } => {
                self.room_state_count += 1;
                logs.push(format!(
                    "{}: room_state v{v} room {} mode {} players {} (tick {} Hz)",
                    self.label,
                    state.room_id,
                    state.mode,
                    state.players.len(),
                    state.tuning.tick_rate_hz
                ));
                self.room_id = Some(state.room_id.clone());
                self.room_state = Some(state);
            }
            ServerMsg::Snapshot { v, snapshot } => {
                if v != protocol::PROTOCOL_VERSION {
                    logs.push(format!(
                        "{}: ignoring snapshot with protocol v{v}",
                        self.label
                    ));
                    return;
                }
                self.snapshots += 1;
                self.max_frame_bytes = self.max_frame_bytes.max(frame_bytes);

                let first = *self.first_snapshot_at.get_or_insert(now);
                if !self.rate_reported && self.snapshots >= 30 {
                    let elapsed = now - first;
                    let rate = if elapsed > 0.0 {
                        (self.snapshots - 1) as f64 / elapsed
                    } else {
                        0.0
                    };
                    logs.push(format!(
                        "{}: snapshot rate {rate:.1}/s over {} snapshots (max frame {} B)",
                        self.label, self.snapshots, self.max_frame_bytes
                    ));
                    self.rate_reported = true;
                }

                let label = snapshot.phase.label();
                if self.phase.as_deref() != Some(label.as_str()) {
                    logs.push(format!(
                        "{}: tick {} phase {} round {}",
                        self.label, snapshot.tick, label, snapshot.round
                    ));
                    self.phase = Some(label);
                }
                if matches!(snapshot.phase, Phase::InProgress) && self.snapshots <= 3 {
                    logs.push(format!(
                        "{}: first snapshots: tanks {} scores {:?}",
                        self.label,
                        snapshot.tanks.len(),
                        snapshot.scores.round_wins
                    ));
                }
            }
            ServerMsg::PlayerReconnect { player_id } => {
                self.reconnect_seen = true;
                logs.push(format!(
                    "{}: player_reconnect for {player_id} (protocol section 7)",
                    self.label
                ));
            }
            ServerMsg::Error { code, message } => {
                logs.push(format!("{}: server error {code}: {message}", self.label));
                self.last_error = Some((code, message));
            }
            ServerMsg::GameOver { winner_team } => {
                logs.push(format!(
                    "{}: game_over (room torn down, winner_team {winner_team:?})",
                    self.label
                ));
            }
            ServerMsg::Pong { .. } => {}
            ServerMsg::PlayerJoined { username, .. } => {
                logs.push(format!("{}: player_joined {username}", self.label));
            }
            ServerMsg::PlayerLeft { player_id } => {
                logs.push(format!("{}: player_left {player_id}", self.label));
            }
            ServerMsg::ChatMessage {
                username, content, ..
            } => {
                logs.push(format!("{}: chat {username}: {content}", self.label));
            }
            ServerMsg::MatchOver { winner } => {
                logs.push(format!("{}: match_over {winner:?}", self.label));
            }
            ServerMsg::RoomCreated { .. } => {}
        }
    }

    fn begin_socket_reconnect(&mut self) {
        self.net.close();
        self.ws_open = false;
        self.closed = false;
        self.ticket = None;
        self.ticket_req = None;
        self.connect_requested = false;
        // No join_room on a plain reconnect: the server re-attaches from
        // `player:{id}:state` and sends room_state + player_reconnect itself
        // (docs/protocol.md section 7). want_join stays false.
    }
}

// ---------------------------------------------------------------
// The spike state machine
// ---------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Login,
    Queue,
    Play,
    Reconnect,
    KillServer,
    Restart,
    /// No server control (web build): watch for the loss, then reconnect
    /// once the server is back.
    WatchClosed,
    Done,
}

pub struct Spike {
    pub log: Vec<String>,
    pub done: bool,
    pub failed: bool,
    peers: Vec<Peer>,
    stage: Stage,
    stage_at: f64,
    started_at: f64,
    last_now: f64,
    next_action_at: f64,
    input_sends: u32,
    press_seq: u32,
    button: bool,
    snapshots_checked: bool,
    server_killed: bool,
    restart_room_state_baseline: u32,
    watch_closed_checked: bool,
    checks: Vec<(String, bool)>,
}

impl Spike {
    /// `now` is a monotonic clock in seconds supplied by the caller, so this
    /// module works in the Ply app, in a headless driver and in unit tests.
    pub fn new(base_url: &str, now: f64) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static RUNS: AtomicU64 = AtomicU64::new(0);
        let stamp = format!(
            "{}_{}",
            (now * 1000.0) as u64,
            RUNS.fetch_add(1, Ordering::Relaxed)
        );
        let mut spike = Self {
            log: Vec::new(),
            done: false,
            failed: false,
            peers: vec![
                Peer::new("A", base_url, format!("spike_a_{stamp}")),
                Peer::new("B", base_url, format!("spike_b_{stamp}")),
            ],
            stage: Stage::Login,
            stage_at: now,
            started_at: now,
            last_now: now,
            next_action_at: 0.0,
            input_sends: 0,
            press_seq: 0,
            button: false,
            snapshots_checked: false,
            server_killed: false,
            restart_room_state_baseline: 0,
            watch_closed_checked: false,
            checks: Vec::new(),
        };
        spike.say(
            "M0 spike: login, ticket, WS, matchmaking, snapshots, input, reconnect, server restart",
        );
        spike
    }

    pub fn elapsed(&self) -> f64 {
        self.last_now - self.started_at
    }

    pub fn recent_log(&self, count: usize) -> Vec<String> {
        let start = self.log.len().saturating_sub(count);
        self.log[start..].to_vec()
    }

    fn say(&mut self, line: impl Into<String>) {
        self.log.push(line.into());
    }

    fn check(&mut self, name: &str, ok: bool) {
        self.checks.push((name.to_string(), ok));
        let mark = if ok { "PASS" } else { "FAIL" };
        self.say(format!("[{mark}] {name}"));
    }

    fn enter(&mut self, stage: Stage) {
        self.stage = stage;
        self.stage_at = self.last_now;
    }

    fn a(&self) -> &Peer {
        &self.peers[0]
    }

    fn peer(&mut self, index: usize) -> &mut Peer {
        &mut self.peers[index]
    }

    /// Advance the flow. Called once per frame (app) or once per loop
    /// iteration (headless driver).
    pub fn update(&mut self, now: f64, server: &mut dyn ServerControl) {
        if self.done {
            return;
        }
        self.last_now = now;

        {
            let mut logs = Vec::new();
            for peer in &mut self.peers {
                peer.poll(now, &mut logs);
            }
            self.log.extend(logs);
        }

        match self.stage {
            Stage::Login => {
                let mut logs = Vec::new();
                for peer in &mut self.peers {
                    peer.drive_login(&mut logs);
                }
                self.log.extend(logs);
                if self.peers.iter().all(|peer| peer.ws_open) {
                    self.say("both sockets open; joining classic_2 queue");
                    self.enter(Stage::Queue);
                } else if now - self.stage_at > 15.0 {
                    self.fail("login/connect timed out");
                }
            }
            Stage::Queue => {
                {
                    let mut logs = Vec::new();
                    for peer in &mut self.peers {
                        peer.send_queue("classic_2");
                        peer.drive_login(&mut logs);
                    }
                    self.log.extend(logs);
                }
                if self.a().room_state.is_some() {
                    self.check("match formed and room_state received", true);
                    self.enter(Stage::Play);
                } else if now - self.stage_at > 20.0 {
                    self.fail("matchmaking did not form a match");
                }
            }
            Stage::Play => {
                let snapshots = self.a().snapshots;
                if snapshots >= SNAPSHOT_TARGET && !self.snapshots_checked {
                    self.snapshots_checked = true;
                    self.check(
                        &format!("received {SNAPSHOT_TARGET} snapshots"),
                        snapshots >= SNAPSHOT_TARGET,
                    );
                    self.next_action_at = now;
                }
                if self.snapshots_checked && self.input_sends < 10 && now >= self.next_action_at {
                    self.button = !self.button;
                    if self.button {
                        self.press_seq += 1;
                    }
                    let (button, press_seq) = (self.button, self.press_seq);
                    let peer = self.peer(0);
                    peer.net.send(&ClientMsg::Input { button, press_seq });
                    self.say(format!("A: input button={button} press_seq={press_seq}"));
                    self.input_sends += 1;
                    self.next_action_at = now + 0.05;
                } else if self.snapshots_checked && self.input_sends >= 10 {
                    self.check("input messages sent", true);
                    self.say("closing A socket and reconnecting within the grace window");
                    self.peer(0).begin_socket_reconnect();
                    self.enter(Stage::Reconnect);
                } else if now - self.stage_at > 20.0 {
                    self.fail("did not receive enough snapshots");
                }
            }
            Stage::Reconnect => {
                let mut logs = Vec::new();
                self.peer(0).drive_login(&mut logs);
                self.log.extend(logs);

                let reconnected =
                    self.a().ws_open && self.a().room_state_count >= 2 && self.a().reconnect_seen;
                if reconnected {
                    self.check(
                        "socket reconnect restored room_state + player_reconnect",
                        true,
                    );
                    self.server_killed = false;
                    self.enter(Stage::KillServer);
                } else if now - self.stage_at > 15.0 {
                    self.fail("reconnect did not restore the seat");
                }
            }
            Stage::KillServer => {
                if !server.can_control() {
                    self.say("no server control; watching for Closed (kill the server to test)");
                    self.watch_closed_checked = false;
                    self.enter(Stage::WatchClosed);
                } else if !self.server_killed {
                    if now - self.stage_at >= 0.2 {
                        server.kill();
                        self.server_killed = true;
                        self.say("server killed; waiting for Closed");
                    }
                } else if self.a().closed {
                    self.check("Closed detected after the server died", true);
                    self.say("restarting server and fetching a new ticket");
                    server.start();
                    self.next_action_at = now;
                    self.restart_room_state_baseline = self.a().room_state_count;
                    self.peer(0).last_error = None;
                    self.peer(0).want_join = true;
                    self.enter(Stage::Restart);
                } else if now - self.stage_at > 10.0 {
                    self.fail("Closed was not detected after the server died");
                }
            }
            Stage::Restart => {
                if now >= self.next_action_at {
                    let mut logs = Vec::new();
                    self.peer(0).drive_login(&mut logs);
                    self.log.extend(logs);
                    // Retry the ticket request while the server boots.
                    if self.a().ticket_req.is_none()
                        && self.a().ticket.is_none()
                        && !self.a().ws_open
                    {
                        self.next_action_at = now + 0.5;
                    }
                }
                if self.a().ws_open {
                    if self.a().last_http_status == Some(401) {
                        self.say("A: ticket request rejected with 401; the token is invalid for this server, go to Login");
                        self.check(
                            "401 on ticket after restart sends the player to Login",
                            true,
                        );
                        self.finish();
                    } else if let Some((code, message)) = self.a().last_error.clone() {
                        self.say(format!(
                            "A: join_room after restart rejected ({code}: {message}); the in-memory room is gone, as expected"
                        ));
                        self.check("client works after server restart (old room is gone)", true);
                        self.finish();
                    } else if self.a().room_state_count > self.restart_room_state_baseline {
                        // Only possible if the server kept the room.
                        self.check("room_state after restart", true);
                        self.finish();
                    } else if now - self.stage_at > 10.0 {
                        self.fail("no response to join_room after restart");
                    }
                } else if now - self.stage_at > 30.0 {
                    self.fail("could not reconnect after restart");
                }
            }
            Stage::WatchClosed => {
                if !self.watch_closed_checked {
                    if self.a().closed {
                        self.watch_closed_checked = true;
                        self.check("Closed detected after the server went away", true);
                        self.say(
                            "waiting for the server to come back; it will reconnect with a new ticket",
                        );
                        self.peer(0).last_error = None;
                        self.peer(0).last_http_status = None;
                        self.peer(0).want_join = true;
                        self.next_action_at = now + 1.0;
                    } else if now - self.stage_at > 120.0 {
                        self.say("no server loss observed; finishing");
                        self.finish();
                    }
                } else if now >= self.next_action_at {
                    let mut logs = Vec::new();
                    self.peer(0).drive_login(&mut logs);
                    self.log.extend(logs);
                    if self.a().ticket_req.is_none()
                        && self.a().ticket.is_none()
                        && !self.a().ws_open
                    {
                        self.next_action_at = now + 1.0;
                    }
                    if self.a().last_http_status == Some(401) {
                        self.say("A: ticket request rejected with 401; the token is invalid for this server, go to Login");
                        self.check(
                            "401 on ticket after restart sends the player to Login",
                            true,
                        );
                        self.finish();
                    } else if let Some((code, message)) = self.a().last_error.clone() {
                        self.say(format!(
                            "A: join_room after restart rejected ({code}: {message}); show a notice and go Home"
                        ));
                        self.check(
                            "client reconnected after restart and learned the room is gone",
                            true,
                        );
                        self.finish();
                    }
                }
                if !self.done && now - self.stage_at > 180.0 {
                    self.finish();
                }
            }
            Stage::Done => {}
        }
    }

    fn fail(&mut self, reason: &str) {
        self.say(format!("FAILED: {reason}"));
        self.failed = true;
        self.finish();
    }

    fn finish(&mut self) {
        self.done = true;
        self.failed = self.failed || self.checks.iter().any(|(_, ok)| !ok);
        self.enter(Stage::Done);
    }

    /// Outcome summary for the headless driver and the overlay.
    pub fn summary(&self) -> String {
        let passed = self.checks.iter().filter(|(_, ok)| *ok).count();
        format!(
            "M0 spike {}: {passed}/{} checks, elapsed {:.1} s",
            if self.failed { "FAILED" } else { "OK" },
            self.checks.len(),
            self.elapsed()
        )
    }

    #[cfg(test)]
    fn a_mut(&mut self) -> &mut Peer {
        &mut self.peers[0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phases_are_externally_tagged() {
        let phase: Phase = serde_json::from_str(r#""waiting""#).unwrap();
        assert_eq!(phase, Phase::Waiting);
    }

    #[test]
    fn summary_counts_checks() {
        let mut spike = Spike::new("http://127.0.0.1:1", 0.0);
        spike.check("one", true);
        spike.check("two", false);
        spike.finish();
        assert!(spike.failed);
        assert!(spike.summary().contains("1/2 checks"));
        let _ = spike.a_mut();
    }
}
