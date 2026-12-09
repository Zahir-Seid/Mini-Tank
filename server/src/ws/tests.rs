//! WebSocket-level integration tests: real TCP, real Redis ticket.
//! Skipped when Redis is unreachable.

use std::net::SocketAddr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use uuid::Uuid;

use crate::AppState;
use crate::auth::handlers::{WsTicketData, ws_ticket_key};
use crate::test_support::test_state;

async fn mint_ticket(state: &AppState, player_id: Uuid) -> String {
    let ticket = Uuid::new_v4().to_string();
    let payload = serde_json::to_string(&WsTicketData {
        player_id,
        username: "ws-test".to_string(),
    })
    .expect("ticket payload");
    let mut redis = state.redis.clone();
    redis::cmd("SET")
        .arg(ws_ticket_key(&ticket))
        .arg(payload)
        .arg("EX")
        .arg(30)
        .query_async::<String>(&mut redis)
        .await
        .expect("ticket stored");
    ticket
}

async fn handshake(addr: SocketAddr, ticket: &str) -> TcpStream {
    let mut stream = TcpStream::connect(addr).await.expect("connect");
    let request = format!(
        "GET /ws?ticket={ticket} HTTP/1.1\r\n\
         Host: {addr}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Sec-WebSocket-Version: 13\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await.expect("request");

    let mut response = Vec::new();
    let mut byte = [0u8; 1];
    while !response.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).await.expect("handshake read");
        response.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&response);
    assert!(head.starts_with("HTTP/1.1 101"), "handshake failed: {head}");
    stream
}

/// Read one unmasked server text frame.
async fn read_text_frame(stream: &mut TcpStream) -> String {
    let mut header = [0u8; 2];
    stream.read_exact(&mut header).await.expect("frame header");
    assert_eq!(header[0] & 0x0f, 0x1, "expected a text frame");
    assert_eq!(header[1] & 0x80, 0, "server frames are not masked");

    let mut len = (header[1] & 0x7f) as usize;
    if len == 126 {
        let mut ext = [0u8; 2];
        stream.read_exact(&mut ext).await.expect("len16");
        len = u16::from_be_bytes(ext) as usize;
    } else if len == 127 {
        let mut ext = [0u8; 8];
        stream.read_exact(&mut ext).await.expect("len64");
        len = u64::from_be_bytes(ext) as usize;
    }

    let mut payload = vec![0u8; len];
    stream.read_exact(&mut payload).await.expect("payload");
    String::from_utf8(payload).expect("utf8")
}

fn masked_text_frame(payload: &[u8]) -> Vec<u8> {
    assert!(payload.len() < 65536);
    let mask = [0x11u8, 0x22, 0x33, 0x44];
    let mut frame = vec![0x81];
    if payload.len() < 126 {
        frame.push(0x80 | payload.len() as u8);
    } else {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    }
    frame.extend_from_slice(&mask);
    frame.extend(
        payload
            .iter()
            .enumerate()
            .map(|(i, byte)| byte ^ mask[i % 4]),
    );
    frame
}

#[tokio::test]
async fn oversize_frame_is_rejected() {
    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let app = crate::build_router(state.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let ticket = mint_ticket(&state, Uuid::new_v4()).await;
    let mut stream = handshake(addr, &ticket).await;

    // 32 KiB in one frame: above the 16 KiB frame cap.
    stream
        .write_all(&masked_text_frame(&vec![b'a'; 32 * 1024]))
        .await
        .expect("oversize frame written");

    let mut buf = [0u8; 1024];
    let closed = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match stream.read(&mut buf).await {
                Ok(0) => break true,
                Ok(n) => {
                    if n > 0 && (buf[0] & 0x0f) == 0x8 {
                        break true; // close frame
                    }
                }
                Err(_) => break true,
            }
        }
    })
    .await;

    assert_eq!(closed, Ok(true), "server must close the connection");
}

#[tokio::test]
async fn message_flood_disconnects() {
    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let app = crate::build_router(state.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let ticket = mint_ticket(&state, Uuid::new_v4()).await;
    let mut stream = handshake(addr, &ticket).await;

    // The bucket allows a burst of 20 and 60/s; 200 back-to-back messages
    // overflow it long enough to trigger the disconnect threshold.
    let frame = masked_text_frame(br#"{"v":2,"type":"ping","client_time":1}"#);
    let mut flood = Vec::new();
    for _ in 0..200 {
        flood.extend_from_slice(&frame);
    }
    stream.write_all(&flood).await.expect("flood written");

    let mut buf = [0u8; 4096];
    let closed = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match stream.read(&mut buf).await {
                Ok(0) => break true,
                Ok(n) => {
                    if n > 0 && (buf[0] & 0x0f) == 0x8 {
                        break true; // close frame
                    }
                }
                Err(_) => break true,
            }
        }
    })
    .await;

    assert_eq!(closed, Ok(true), "a sustained flood must disconnect");
}

#[tokio::test]
async fn missing_ticket_is_unauthorized() {
    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let app = crate::build_router(state.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let mut stream = TcpStream::connect(addr).await.expect("connect");
    let request = format!(
        "GET /ws HTTP/1.1\r\n\
         Host: {addr}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Sec-WebSocket-Version: 13\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await.expect("request");

    let mut response = Vec::new();
    let mut byte = [0u8; 1];
    while !response.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).await.expect("response read");
        response.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&response);
    assert!(head.starts_with("HTTP/1.1 401"), "got {head}");
}

#[tokio::test]
async fn host_gets_room_state_after_room_created() {
    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let app = crate::build_router(state.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let ticket = mint_ticket(&state, Uuid::new_v4()).await;
    let mut stream = handshake(addr, &ticket).await;

    let create = br#"{"v":2,"type":"create_private_room","mode":"classic_3","map_id":1}"#;
    stream
        .write_all(&masked_text_frame(create))
        .await
        .expect("create written");

    let first = tokio::time::timeout(Duration::from_secs(5), read_text_frame(&mut stream))
        .await
        .expect("room_created timed out");
    let first: serde_json::Value = serde_json::from_str(&first).expect("json");
    assert_eq!(first["type"], "room_created");

    // The host is seated at creation, so the socket attaches immediately:
    // room_state follows room_created without a join_room round trip.
    let second = tokio::time::timeout(Duration::from_secs(5), read_text_frame(&mut stream))
        .await
        .expect("room_state timed out");
    let second: serde_json::Value = serde_json::from_str(&second).expect("json");
    assert_eq!(second["type"], "room_state");
    assert_eq!(second["state"]["room_id"], first["room_id"]);
}

/// A player whose socket closes after a match formed (but before claiming the
/// seat) must land in the room when it reconnects inside the reservation
/// window. The close races with `room:<id>` being written, so cleanup must not
/// release that assignment.
#[tokio::test]
async fn reconnect_before_claiming_keeps_the_reserved_seat() {
    use crate::matchmaking::queue::{MatchmakingQueue, PlayerState};
    use crate::matchmaking::service;

    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };

    let _queue_guard = crate::test_support::QUEUE_LOCK.lock().await;

    let mut redis = state.redis.clone();
    let _ = redis::cmd("DEL")
        .arg("matchmaking:classic_2")
        .arg("matchmaking:classic_2:since")
        .arg("matchmaking:classic_2:names")
        .query_async::<i64>(&mut redis)
        .await;

    let player = Uuid::new_v4();
    let other = Uuid::new_v4();
    service::join_queue(&state, player, "reconnecter", "classic_2")
        .await
        .expect("player queues");
    let outcome = service::join_queue(&state, other, "other", "classic_2")
        .await
        .expect("other queues");
    let formed = outcome.match_found.expect("match formed");
    let room_id = formed.room_id;

    // The socket closes while the client is still queued: the gateway sees no
    // current room and runs the queue cleanup.
    service::leave_all_queues(&state, player)
        .await
        .expect("queue cleanup");

    let mut queue = MatchmakingQueue::new(state.redis.clone());
    let assignment = queue
        .get_player_state(player)
        .await
        .expect("state readable")
        .expect("assignment must survive queue cleanup");
    assert_eq!(
        PlayerState::parse(&assignment),
        Some(PlayerState::Room(room_id)),
        "cleanup must not release a room assignment"
    );

    // Reconnect: the gateway auto-reattaches from player:{id}:state.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let app = crate::build_router(state.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let ticket = mint_ticket(&state, player).await;
    let mut stream = handshake(addr, &ticket).await;

    let mut room_state = None;
    for _ in 0..10 {
        let text = tokio::time::timeout(Duration::from_secs(5), read_text_frame(&mut stream))
            .await
            .expect("frame timeout");
        let value: serde_json::Value = serde_json::from_str(&text).expect("json");
        if value["type"] == "room_state" {
            room_state = Some(value);
            break;
        }
    }
    let room_state = room_state.expect("room_state on reconnect");

    let seated = room_state["state"]["players"]
        .as_array()
        .expect("players array")
        .iter()
        .any(|p| p["id"] == player.to_string());
    assert!(
        seated,
        "reconnect must claim the reservation instead of leaving a ghost: {room_state}"
    );

    // Cleanup.
    if let Ok(handle) = state.room_manager.get(room_id).await {
        let _ = handle.shutdown().await;
    }
    let _ = queue
        .release_player_state(player, &PlayerState::in_room(room_id))
        .await;
    let _ = queue
        .release_player_state(other, &PlayerState::in_room(room_id))
        .await;
    let _ = redis::cmd("DEL")
        .arg("matchmaking:classic_2")
        .arg("matchmaking:classic_2:since")
        .arg("matchmaking:classic_2:names")
        .query_async::<i64>(&mut redis)
        .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
}

/// leave_room releases the seat assignment and shuts the room down when the
/// last human leaves; the tank is handed to a bot first.
#[tokio::test]
async fn leave_room_releases_the_seat_and_shuts_the_room_down() {
    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let app = crate::build_router(state.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let player = Uuid::new_v4();
    let ticket = mint_ticket(&state, player).await;
    let mut stream = handshake(addr, &ticket).await;

    let create = br#"{"v":2,"type":"create_private_room","mode":"classic_3","map_id":1}"#;
    stream
        .write_all(&masked_text_frame(create))
        .await
        .expect("create written");

    let created = tokio::time::timeout(Duration::from_secs(5), read_text_frame(&mut stream))
        .await
        .expect("room_created timed out");
    let created: serde_json::Value = serde_json::from_str(&created).expect("json");
    assert_eq!(created["type"], "room_created");
    let room_id: Uuid = created["room_id"]
        .as_str()
        .expect("room id")
        .parse()
        .expect("uuid");

    let attached = tokio::time::timeout(Duration::from_secs(5), read_text_frame(&mut stream))
        .await
        .expect("room_state timed out");
    let attached: serde_json::Value = serde_json::from_str(&attached).expect("json");
    assert_eq!(attached["type"], "room_state");

    let leave = br#"{"v":2,"type":"leave_room"}"#;
    stream
        .write_all(&masked_text_frame(leave))
        .await
        .expect("leave written");

    // The assignment disappears and the room (no humans left) shuts down.
    let mut redis = state.redis.clone();
    let key = format!("player:{player}:state");
    let released = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let exists: i64 = redis::cmd("EXISTS")
                .arg(&key)
                .query_async(&mut redis)
                .await
                .unwrap_or(1);
            if exists == 0 && state.room_manager.get(room_id).await.is_err() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(
        released.is_ok(),
        "leave_room must release the assignment and shut the room down"
    );
}

/// Restarting a local match sends leave_room and then create_private_room on
/// the same socket. The old assignment must be gone by then.
#[tokio::test]
async fn leave_then_create_again_on_the_same_socket() {
    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let app = crate::build_router(state.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let player = Uuid::new_v4();
    let ticket = mint_ticket(&state, player).await;
    let mut stream = handshake(addr, &ticket).await;

    let create = br#"{"v":2,"type":"create_private_room","mode":"classic_4","map_id":1}"#;
    stream
        .write_all(&masked_text_frame(create))
        .await
        .expect("create written");
    let created = tokio::time::timeout(Duration::from_secs(5), read_text_frame(&mut stream))
        .await
        .expect("room_created timed out");
    let created: serde_json::Value = serde_json::from_str(&created).expect("json");
    assert_eq!(created["type"], "room_created");

    // The practice flow: host starts the room (bots fill it) and plays a bit.
    let start = br#"{"v":2,"type":"start_room"}"#;
    stream
        .write_all(&masked_text_frame(start))
        .await
        .expect("start written");
    for _ in 0..5 {
        let _ = tokio::time::timeout(Duration::from_secs(2), read_text_frame(&mut stream))
            .await
            .expect("frame timed out");
    }

    let leave = br#"{"v":2,"type":"leave_room"}"#;
    stream
        .write_all(&masked_text_frame(leave))
        .await
        .expect("leave written");
    stream
        .write_all(&masked_text_frame(create))
        .await
        .expect("second create written");

    // Skip the snapshot stream of the room we left until the second answer.
    let mut second = serde_json::Value::Null;
    for _ in 0..50 {
        let text = tokio::time::timeout(Duration::from_secs(5), read_text_frame(&mut stream))
            .await
            .expect("frame timed out");
        let value: serde_json::Value = serde_json::from_str(&text).expect("json");
        match value["type"].as_str() {
            Some("room_created") => {
                second = value;
                break;
            }
            Some("error") => {
                panic!("second create rejected: {value}");
            }
            _ => {}
        }
    }
    assert_eq!(
        second["type"], "room_created",
        "restart must create a new room"
    );
}

/// Creating a room while already in one leaves the old room first, so a
/// restart cannot fail with "Player already in room".
#[tokio::test]
async fn create_private_room_again_implicitly_leaves_the_old_one() {
    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let app = crate::build_router(state.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let player = Uuid::new_v4();
    let ticket = mint_ticket(&state, player).await;
    let mut stream = handshake(addr, &ticket).await;

    let create = br#"{"v":2,"type":"create_private_room","mode":"classic_4","map_id":1}"#;
    stream
        .write_all(&masked_text_frame(create))
        .await
        .expect("create written");
    let first = tokio::time::timeout(Duration::from_secs(5), read_text_frame(&mut stream))
        .await
        .expect("room_created timed out");
    let first: serde_json::Value = serde_json::from_str(&first).expect("json");
    assert_eq!(first["type"], "room_created");
    let first_room: Uuid = first["room_id"]
        .as_str()
        .expect("id")
        .parse()
        .expect("uuid");

    // No leave_room in between.
    stream
        .write_all(&masked_text_frame(create))
        .await
        .expect("second create written");

    let mut second_room = None;
    for _ in 0..50 {
        let text = tokio::time::timeout(Duration::from_secs(5), read_text_frame(&mut stream))
            .await
            .expect("frame timed out");
        let value: serde_json::Value = serde_json::from_str(&text).expect("json");
        match value["type"].as_str() {
            Some("room_created") => {
                second_room = value["room_id"].as_str().map(str::to_string);
                break;
            }
            Some("error") => panic!("second create rejected: {value}"),
            _ => {}
        }
    }
    let second_room = second_room.expect("second room_created");
    assert_ne!(second_room, first_room.to_string());

    // The old room had no humans left, so it shut down.
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if state.room_manager.get(first_room).await.is_err() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("old room must shut down");
}
