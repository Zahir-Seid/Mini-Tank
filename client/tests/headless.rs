//! Headless native client test: two `NetClient`s log in, quick-match
//! classic_2 and play 600 ticks against a running server.
//!
//! Skipped when nothing is listening on 127.0.0.1:3000. Start the server
//! (`cargo run -p mini-Tank`) plus Redis to run it.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use minitank_client::net::codec::{AuthResponse, WsTicket};
use minitank_client::net::{NetClient, NetEvent};
use minitank_core::protocol::messages::{ClientMessage, ServerMessage};
use uuid::Uuid;

const SERVER: &str = "http://127.0.0.1:3000";
const TICKS: u32 = 600;

#[derive(Default)]
struct Client {
    net: Option<NetClient>,
    username: String,
    token: Option<String>,
    ticket: Option<String>,
    ticket_requested: bool,
    connected: bool,
    room: Option<Uuid>,
    joined: bool,
    room_state: bool,
    snapshots: u32,
    reconnect: bool,
    press_seq: u32,
    button: bool,
}

impl Client {
    fn new(username: String) -> Self {
        Self {
            net: Some(NetClient::new(SERVER)),
            username,
            ..Default::default()
        }
    }

    fn net(&mut self) -> &mut NetClient {
        self.net.as_mut().expect("net client")
    }

    fn poll(&mut self) -> Vec<NetEvent> {
        let events = self.net().poll();
        for event in events.iter() {
            match event {
                NetEvent::HttpOk(id, body) => {
                    if self.token.is_none() {
                        if let Ok(auth) = serde_json::from_slice::<AuthResponse>(body) {
                            println!("{}: logged in as {}", self.username, auth.username);
                            self.token = Some(auth.access_token);
                        } else {
                            println!("{}: bad auth response {:?}", self.username, id);
                        }
                    } else if let Ok(ticket) = serde_json::from_slice::<WsTicket>(body) {
                        println!("{}: got ticket", self.username);
                        self.ticket = Some(ticket.ticket);
                    }
                }
                NetEvent::HttpErr(id, error) => {
                    println!("{}: http error {:?} {error:?}", self.username, id);
                }
                NetEvent::Connected => {
                    println!("{}: connected", self.username);
                    self.connected = true;
                }
                NetEvent::Message { message, .. } => match message.as_ref() {
                    ServerMessage::MatchFound { room_id, .. } => {
                        println!("{}: match found {room_id}", self.username);
                        self.room = Some(*room_id);
                    }
                    ServerMessage::RoomState { .. } => {
                        println!("{}: room_state", self.username);
                        self.room_state = true;
                    }
                    ServerMessage::PlayerReconnect { .. } => {
                        println!("{}: player_reconnect", self.username);
                        self.reconnect = true;
                    }
                    ServerMessage::Snapshot { .. } => self.snapshots += 1,
                    ServerMessage::Error { code, message } => {
                        println!("{}: server error {code} {message}", self.username);
                    }
                    _ => {}
                },
                NetEvent::Closed => {
                    println!("{}: closed", self.username);
                    self.connected = false;
                }
                NetEvent::Error(error) => println!("{}: ws error {error}", self.username),
            }
        }
        events
    }

    fn register(&mut self) {
        let username = self.username.clone();
        self.net().register(&username, "headless");
    }

    fn fetch_ticket(&mut self) {
        if self.ticket_requested {
            return;
        }
        if let Some(token) = self.token.clone() {
            self.net().ws_ticket(&token);
            self.ticket_requested = true;
        }
    }

    fn connect(&mut self) {
        if let Some(ticket) = self.ticket.take() {
            self.net().connect(&ticket);
        }
    }

    fn send(&mut self, message: ClientMessage) {
        self.net().send(&message);
    }

    fn close(&mut self) {
        self.net().close();
    }
}

fn wait(
    clients: &mut [&mut Client],
    timeout: Duration,
    mut done: impl FnMut(&[&mut Client]) -> bool,
) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        for client in clients.iter_mut() {
            client.poll();
        }
        if done(clients) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn two_clients_play_600_ticks() {
    if std::net::TcpStream::connect("127.0.0.1:3000").is_err() {
        eprintln!("skipping: no server on 127.0.0.1:3000");
        return;
    }

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_millis();
    // Usernames are 3-20 chars: keep the unique suffix short.
    let suffix = stamp % 10_000_000;
    let mut a = Client::new(format!("hla{suffix}"));
    let mut b = Client::new(format!("hlb{suffix}"));

    a.register();
    b.register();
    assert!(
        wait(&mut [&mut a, &mut b], Duration::from_secs(15), |clients| {
            clients.iter().all(|client| client.token.is_some())
        }),
        "both clients must log in"
    );

    a.fetch_ticket();
    b.fetch_ticket();
    assert!(
        wait(&mut [&mut a, &mut b], Duration::from_secs(15), |clients| {
            clients.iter().all(|client| client.ticket.is_some())
        }),
        "both clients must get a ticket"
    );

    a.connect();
    b.connect();
    assert!(
        wait(&mut [&mut a, &mut b], Duration::from_secs(15), |clients| {
            clients.iter().all(|client| client.connected)
        }),
        "both sockets must connect"
    );

    for client in [&mut a, &mut b] {
        client.send(ClientMessage::MatchmakingJoin {
            mode: "classic_2".to_string(),
        });
    }
    assert!(
        wait(&mut [&mut a, &mut b], Duration::from_secs(30), |clients| {
            clients.iter().all(|client| client.room.is_some())
        }),
        "matchmaking must form a match"
    );

    for client in [&mut a, &mut b] {
        if let Some(room_id) = client.room
            && !client.joined
        {
            client.send(ClientMessage::JoinRoom { room_id });
            client.joined = true;
        }
    }
    assert!(
        wait(&mut [&mut a, &mut b], Duration::from_secs(15), |clients| {
            clients.iter().all(|client| client.room_state)
        }),
        "both clients must receive room_state"
    );

    // Reconnect within the server's grace window. The server re-attaches from
    // player:{id}:state, so the client must not send join_room.
    a.close();
    a.connected = false;
    a.room_state = false;
    a.reconnect = false;
    a.ticket = None;
    a.ticket_requested = false;
    a.fetch_ticket();
    assert!(
        wait(&mut [&mut a], Duration::from_secs(10), |clients| clients[0]
            .ticket
            .is_some()),
        "a new ticket after the reconnect"
    );
    a.connect();
    assert!(
        wait(&mut [&mut a], Duration::from_secs(10), |clients| clients[0]
            .connected),
        "the socket reconnects"
    );
    assert!(
        wait(&mut [&mut a], Duration::from_secs(10), |clients| clients[0]
            .room_state
            && clients[0].reconnect),
        "auto re-attach delivers room_state and player_reconnect"
    );

    let started = Instant::now();
    let mut tick = 0u32;
    while a.snapshots < TICKS {
        assert!(
            started.elapsed() < Duration::from_secs(90),
            "match did not deliver {TICKS} snapshots in time"
        );
        for client in [&mut a, &mut b] {
            client.poll();
        }
        // One input every 5 ticks, toggling the button and bumping press_seq
        // only on press edges.
        tick += 1;
        if tick.is_multiple_of(5) {
            for client in [&mut a, &mut b] {
                client.button = !client.button;
                if client.button {
                    client.press_seq += 1;
                }
                let (button, press_seq) = (client.button, client.press_seq);
                client.send(ClientMessage::Input { button, press_seq });
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }

    assert!(a.snapshots >= TICKS);
    println!("played {} snapshots (~{} s)", a.snapshots, TICKS / 30);
    a.close();
    b.close();
    std::thread::sleep(Duration::from_millis(200));
}

/// The realistic first match: one player queues alone and the server's
/// matchmaking timeout starts a room, filling the empty seats with bots.
/// Slow (~30 s timeout); run with `--ignored`.
#[test]
#[ignore = "waits for MATCHMAKING_TIMEOUT_SECS; owner: bot work"]
fn single_client_times_out_into_a_bot_match() {
    if std::net::TcpStream::connect("127.0.0.1:3000").is_err() {
        eprintln!("skipping: no server on 127.0.0.1:3000");
        return;
    }

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_millis();
    let mut solo = Client::new(format!("hls{}", stamp % 10_000_000));
    solo.register();
    assert!(
        wait(&mut [&mut solo], Duration::from_secs(15), |clients| clients
            [0]
        .token
        .is_some()),
        "login"
    );
    solo.fetch_ticket();
    assert!(
        wait(&mut [&mut solo], Duration::from_secs(15), |clients| clients
            [0]
        .ticket
        .is_some()),
        "ticket"
    );
    solo.connect();
    assert!(
        wait(&mut [&mut solo], Duration::from_secs(15), |clients| clients
            [0]
        .connected),
        "connected"
    );

    // classic_4 so a parallel classic_2 test cannot absorb this player.
    solo.send(ClientMessage::MatchmakingJoin {
        mode: "classic_4".to_string(),
    });

    let deadline = Instant::now() + Duration::from_secs(45);
    while solo.room.is_none() {
        assert!(
            Instant::now() < deadline,
            "timeout fill did not start a match"
        );
        solo.poll();
        std::thread::sleep(Duration::from_millis(10));
    }

    let room_id = solo.room.expect("room");
    solo.send(ClientMessage::JoinRoom { room_id });

    let deadline = Instant::now() + Duration::from_secs(20);
    let mut bots = 0usize;
    let mut players = 0usize;
    while Instant::now() < deadline {
        for event in solo.poll() {
            if let NetEvent::Message { message, .. } = event
                && let ServerMessage::Snapshot { snapshot, .. } = message.as_ref()
            {
                players = snapshot.tanks.len();
                bots = snapshot.tanks.iter().filter(|tank| tank.bot).count();
                if bots > 0 {
                    break;
                }
            }
        }
        if bots > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    println!("solo match: players={players} bots={bots}");
    assert!(bots > 0, "empty seats must be filled with bots");
    solo.close();
}
