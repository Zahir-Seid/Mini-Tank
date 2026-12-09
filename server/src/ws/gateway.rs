use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use axum::{
    extract::{
        Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    response::IntoResponse,
};
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use tokio::sync::{broadcast, mpsc};
use tracing::{info, warn};
use uuid::Uuid;

use crate::AppState;
use crate::auth::handlers::WsTicketData;
use crate::limits::TokenBucket;
use crate::matchmaking::queue::{MatchmakingQueue, PlayerState};
use crate::room::handle::RoomHandle;

use super::registry::Outbound;
use super::router;
use minitank_core::protocol::messages::{
    ClientMessage, InboundEnvelope, PROTOCOL_VERSION, ServerMessage,
};

/// Monotonic id for one WebSocket connection. Never enters the simulation.
static NEXT_CONN_ID: AtomicU64 = AtomicU64::new(1);

/// Inbound message rate: 60 per second with a small burst.
const WS_MESSAGE_RATE_PER_SEC: f64 = 60.0;
const WS_MESSAGE_BURST: f64 = 20.0;
/// Consecutive over-limit messages before the connection is closed.
const WS_OVERFLOW_DISCONNECT: u32 = 10;
/// Largest accepted WebSocket message / frame.
const WS_MAX_MESSAGE_BYTES: usize = 64 * 1024;
const WS_MAX_FRAME_BYTES: usize = 16 * 1024;

#[derive(Debug, Deserialize)]
pub struct WsQuery {
    /// Single-use ticket minted by `POST /auth/ws-ticket`.
    #[serde(default)]
    pub ticket: Option<String>,
}

/// Redeem the one-time ticket. See `auth::handlers::redeem_ws_ticket`.
async fn redeem_ticket(state: &AppState, ticket: &str) -> Option<WsTicketData> {
    let mut redis = state.redis.clone();
    crate::auth::handlers::redeem_ws_ticket(&mut redis, ticket).await
}

// WebSocket upgrade handler — registered in main.rs
pub async fn ws_handler(
    ws: WebSocketUpgrade,
    Query(query): Query<WsQuery>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    let Some(ticket) = query.ticket.as_deref().filter(|ticket| !ticket.is_empty()) else {
        return (axum::http::StatusCode::UNAUTHORIZED, "Missing ticket").into_response();
    };

    match redeem_ticket(&state, ticket).await {
        Some(ticket) => ws
            .max_message_size(WS_MAX_MESSAGE_BYTES)
            .max_frame_size(WS_MAX_FRAME_BYTES)
            .on_upgrade(move |socket| {
                handle_socket(socket, state, ticket.player_id, ticket.username)
            }),
        None => (
            axum::http::StatusCode::UNAUTHORIZED,
            "Invalid or expired ticket",
        )
            .into_response(),
    }
}

async fn handle_socket(socket: WebSocket, state: AppState, player_id: Uuid, username: String) {
    let (mut sender, mut receiver) = socket.split();
    let conn_id = NEXT_CONN_ID.fetch_add(1, Ordering::Relaxed);

    // Local outbound channel so matchmaking results and other server pushes
    // reach this connection. The registry keeps only the newest connection.
    let (out_tx, mut out_rx) = mpsc::channel::<Outbound>(64);
    state.connections.register(player_id, conn_id, out_tx).await;

    // Each connection tracks which room it's in.
    let mut current_room_id: Option<Uuid> = None;
    // Snapshot broadcast subscription — set when the client joins a room.
    let mut snapshot_rx: Option<broadcast::Receiver<String>> = None;
    // A newer connection replaced this one: close without touching the room.
    let mut superseded = false;

    info!(player_id = %player_id, conn_id, "WebSocket connection established");

    // If this player already belongs to a room, re-attach them. A socket that
    // reconnects after a match formed but before it claimed its seat must claim
    // the reservation here, otherwise the seat is handed to a bot while the
    // client is attached to the room.
    if let Ok(Some(value)) = MatchmakingQueue::new(state.redis.clone())
        .get_player_state(player_id)
        .await
        && let Some(PlayerState::Room(room_id)) = PlayerState::parse(&value)
        && let Ok(handle) = state.room_manager.get(room_id).await
    {
        match handle
            .claim_seat(player_id, username.clone(), conn_id)
            .await
        {
            Ok(claimed) => {
                attach_room(&mut sender, &handle, &mut current_room_id, &mut snapshot_rx).await;
                if !claimed {
                    // Already seated: room_state goes first, then the
                    // player_reconnect broadcast.
                    let _ = handle.reconnect(player_id, conn_id).await;
                }
                info!(player_id = %player_id, room_id = %room_id, claimed, "Re-attached to room");
            }
            Err(error) => {
                warn!(player_id = %player_id, room_id = %room_id, error = %error, "Re-attach failed");
                let err = ServerMessage::error(router::ws_error_code(&error), error.to_string())
                    .to_json();
                let _ = sender.send(Message::Text(err.into())).await;
            }
        }
    }

    let mut bucket = TokenBucket::new(WS_MESSAGE_RATE_PER_SEC, WS_MESSAGE_BURST);
    let mut overflow = 0u32;

    loop {
        tokio::select! {
            // Inbound: client → server
            msg = receiver.next() => {
                match msg {
                    Some(Ok(Message::Text(text))) => {
                        if !bucket.try_acquire(Instant::now()) {
                            overflow += 1;
                            if overflow >= WS_OVERFLOW_DISCONNECT {
                                let err = ServerMessage::error(429, "rate limit exceeded").to_json();
                                let _ = sender.send(Message::Text(err.into())).await;
                                warn!(player_id = %player_id, "WebSocket rate limit exceeded");
                                break;
                            }
                            continue;
                        }
                        overflow = 0;
                        handle_inbound(
                            &text,
                            &state,
                            &mut InboundContext {
                                player_id,
                                username: &username,
                                conn_id,
                                current_room_id: &mut current_room_id,
                                snapshot_rx: &mut snapshot_rx,
                                sender: &mut sender,
                            },
                        ).await;
                    }
                    Some(Ok(Message::Close(_))) | None => {
                        info!(player_id = %player_id, "WebSocket closed");
                        break;
                    }
                    Some(Err(e)) => {
                        warn!(player_id = %player_id, error = %e, "WebSocket error");
                        break;
                    }
                    _ => {} // ping/pong/binary ignored
                }
            }

            // Registry push: matchmaking results, server notices
            pushed = out_rx.recv() => {
                match pushed {
                    Some(Outbound::Json(json)) => {
                        if sender.send(Message::Text(json.into())).await.is_err() {
                            break;
                        }
                    }
                    Some(Outbound::Superseded) => {
                        let err = ServerMessage::error(409, "connection superseded").to_json();
                        let _ = sender.send(Message::Text(err.into())).await;
                        superseded = true;
                        break;
                    }
                    None => break,
                }
            }

            // Outbound: room snapshot → client
            snapshot = async {
                if let Some(rx) = snapshot_rx.as_mut() {
                    rx.recv().await
                } else {
                    // Park forever if not subscribed
                    std::future::pending().await
                }
            } => {
                match snapshot {
                    Ok(json) => {
                        if sender.send(Message::Text(json.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        warn!(player_id = %player_id, skipped = n, "Client lagged, snapshots dropped");
                    }
                    Err(_) => {
                        // Room broadcast channel closed — room ended
                        let msg = ServerMessage::GameOver { winner_team: None }.to_json();
                        let _ = sender.send(Message::Text(msg.into())).await;
                        break;
                    }
                }
            }
        }
    }

    // Even if the Superseded push was lost (full channel), the registry id
    // check keeps an old connection from marking the player disconnected.
    let superseded_by_registry = !state.connections.is_current(player_id, conn_id).await;
    state.connections.unregister(player_id, conn_id).await;
    if !superseded && !superseded_by_registry {
        handle_disconnect(&state, player_id, current_room_id, conn_id).await;
    }
    info!(player_id = %player_id, conn_id, "WebSocket handler exited");
}

/// Subscribe to a room and send its static `room_state` once.
async fn attach_room(
    sender: &mut futures::stream::SplitSink<WebSocket, Message>,
    handle: &RoomHandle,
    current_room_id: &mut Option<Uuid>,
    snapshot_rx: &mut Option<broadcast::Receiver<String>>,
) -> bool {
    *current_room_id = Some(handle.room_id);
    *snapshot_rx = Some(handle.subscribe());

    match handle.room_state().await {
        Ok(state_dto) => {
            let json = ServerMessage::RoomState {
                v: PROTOCOL_VERSION,
                state: state_dto,
            }
            .to_json();
            sender.send(Message::Text(json.into())).await.is_ok()
        }
        Err(_) => {
            let err = ServerMessage::error(404, "Room not found").to_json();
            let _ = sender.send(Message::Text(err.into())).await;
            false
        }
    }
}

/// Per-socket state threaded through one inbound message.
struct InboundContext<'a> {
    player_id: Uuid,
    username: &'a str,
    conn_id: u64,
    current_room_id: &'a mut Option<Uuid>,
    snapshot_rx: &'a mut Option<broadcast::Receiver<String>>,
    sender: &'a mut futures::stream::SplitSink<WebSocket, Message>,
}

async fn handle_inbound(text: &str, state: &AppState, ctx: &mut InboundContext<'_>) {
    // Parse envelope
    let envelope: InboundEnvelope = match serde_json::from_str(text) {
        Ok(envelope) => envelope,
        Err(_) => {
            let err = ServerMessage::error(400, "Invalid message format").to_json();
            let _ = ctx.sender.send(Message::Text(err.into())).await;
            return;
        }
    };

    // Version check
    if envelope.v != PROTOCOL_VERSION {
        let err = ServerMessage::error(400, "Unsupported protocol version").to_json();
        let _ = ctx.sender.send(Message::Text(err.into())).await;
        return;
    }

    // Attaching to a room needs the snapshot subscription, so it is handled
    // here rather than in the stateless router.
    match &envelope.payload {
        ClientMessage::JoinRoom { room_id } => {
            let room_id = *room_id;

            // A player attached to another live room must leave it first.
            let mut queue = MatchmakingQueue::new(state.redis.clone());
            match queue.get_player_state(ctx.player_id).await {
                Ok(Some(value)) => match PlayerState::parse(&value) {
                    Some(PlayerState::Room(existing)) if existing != room_id => {
                        if state.room_manager.exists(existing).await {
                            let err = ServerMessage::error(409, "Already in a room").to_json();
                            let _ = ctx.sender.send(Message::Text(err.into())).await;
                            return;
                        }
                        // Stale state: the room is gone, clear it and continue.
                        let _ = queue.release_player_state(ctx.player_id, &value).await;
                    }
                    _ => {}
                },
                Ok(None) => {}
                Err(error) => {
                    warn!(ctx.player_id = %ctx.player_id, error = %error, "Room lookup failed")
                }
            }

            let handle = match state.room_manager.get(room_id).await {
                Ok(handle) => handle,
                Err(_) => {
                    let err = ServerMessage::error(404, "Room not found").to_json();
                    let _ = ctx.sender.send(Message::Text(err.into())).await;
                    return;
                }
            };
            match handle
                .join_connection(ctx.player_id, ctx.username.to_string(), ctx.conn_id)
                .await
            {
                Ok(()) => {
                    attach_room(ctx.sender, &handle, ctx.current_room_id, ctx.snapshot_rx).await;
                }
                Err(error) => {
                    warn!(ctx.player_id = %ctx.player_id, error = %error, "Join room failed");
                    let err =
                        ServerMessage::error(router::ws_error_code(&error), error.to_string())
                            .to_json();
                    let _ = ctx.sender.send(Message::Text(err.into())).await;
                }
            }
            return;
        }
        ClientMessage::LeaveRoom => {
            let mut queue = MatchmakingQueue::new(state.redis.clone());
            let room_id = match *ctx.current_room_id {
                Some(room_id) => Some(room_id),
                None => match queue.get_player_state(ctx.player_id).await {
                    Ok(Some(value)) => match PlayerState::parse(&value) {
                        Some(PlayerState::Room(room_id)) => Some(room_id),
                        _ => None,
                    },
                    _ => None,
                },
            };

            if let Some(room_id) = room_id {
                // Drop the roster entry and the assignment first so the room's
                // cleanup cannot push a game_over to a player who just left.
                let mut redis = state.redis.clone();
                let _ = redis::cmd("SREM")
                    .arg(format!("room:{room_id}:players"))
                    .arg(ctx.player_id.to_string())
                    .query_async::<i64>(&mut redis)
                    .await;
                let _ = queue
                    .release_player_state(ctx.player_id, &PlayerState::in_room(room_id))
                    .await;
                if let Ok(handle) = state.room_manager.get(room_id).await {
                    let _ = handle.leave(ctx.player_id).await;
                }
            }

            *ctx.current_room_id = None;
            *ctx.snapshot_rx = None;
            return;
        }
        ClientMessage::JoinPrivateRoom { invite_code } => {
            match crate::matchmaking::service::join_private_room(
                state,
                ctx.player_id,
                ctx.username,
                invite_code,
                ctx.conn_id,
            )
            .await
            {
                Ok(room_id) => {
                    if let Ok(handle) = state.room_manager.get(room_id).await {
                        attach_room(ctx.sender, &handle, ctx.current_room_id, ctx.snapshot_rx)
                            .await;
                    }
                }
                Err(error) => {
                    let err =
                        ServerMessage::error(router::ws_error_code(&error), error.to_string())
                            .to_json();
                    let _ = ctx.sender.send(Message::Text(err.into())).await;
                }
            }
            return;
        }
        _ => {}
    }

    // Route message
    if let Some(response) = router::route(
        state,
        ctx.player_id,
        ctx.username,
        *ctx.current_room_id,
        envelope.payload,
    )
    .await
    {
        // `room_created` means the host is already seated. Attach the socket
        // right after it so the host gets `room_state` exactly like a guest
        // who joined with an invite code.
        let created_room = match &response {
            ServerMessage::RoomCreated { room_id, .. } => Some(*room_id),
            _ => None,
        };
        let json = response.to_json();
        let _ = ctx.sender.send(Message::Text(json.into())).await;
        if let Some(room_id) = created_room
            && let Ok(handle) = state.room_manager.get(room_id).await
        {
            attach_room(ctx.sender, &handle, ctx.current_room_id, ctx.snapshot_rx).await;
        }
    }
}

async fn handle_disconnect(state: &AppState, player_id: Uuid, room_id: Option<Uuid>, conn_id: u64) {
    if let Some(room_id) = room_id {
        if let Ok(handle) = state.room_manager.get(room_id).await {
            let _ = handle.disconnect(player_id, conn_id).await;
        }
    } else {
        // Not in a room: a queued player leaves the queue when their socket
        // closes, so a later match does not reserve a seat for a ghost.
        let _ = crate::matchmaking::service::leave_all_queues(state, player_id).await;
    }
}
