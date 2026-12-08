use std::sync::atomic::{AtomicU64, Ordering};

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
use crate::error::AppError;
use crate::matchmaking::queue::MatchmakingQueue;
use crate::room::handle::RoomHandle;

use super::messages::{ClientMessage, InboundEnvelope, PROTOCOL_VERSION, ServerMessage};
use super::registry::Outbound;
use super::router;

/// Monotonic id for one WebSocket connection. Never enters the simulation.
static NEXT_CONN_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Deserialize)]
pub struct WsQuery {
    /// Single-use ticket minted by `POST /auth/ws-ticket`.
    pub ticket: String,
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
    match redeem_ticket(&state, &query.ticket).await {
        Some(ticket) => ws.on_upgrade(move |socket| {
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

    // If this player already belongs to a room, re-attach them.
    if let Ok(Some(room_id)) = MatchmakingQueue::new(state.redis.clone())
        .get_player_room(player_id)
        .await
        && let Ok(handle) = state.room_manager.get(room_id).await
        && attach_room(&mut sender, &handle, &mut current_room_id, &mut snapshot_rx).await
    {
        // The room broadcasts `player_reconnect` to everyone, including us.
        let _ = handle.reconnect(player_id).await;
        info!(player_id = %player_id, room_id = %room_id, "Reconnected to room");
    }

    loop {
        tokio::select! {
            // Inbound: client → server
            msg = receiver.next() => {
                match msg {
                    Some(Ok(Message::Text(text))) => {
                        handle_inbound(
                            &text,
                            &state,
                            player_id,
                            &username,
                            &mut current_room_id,
                            &mut snapshot_rx,
                            &mut sender,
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
        handle_disconnect(&state, player_id, current_room_id).await;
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

fn error_code(error: &AppError) -> u16 {
    match error {
        AppError::RoomNotFound(_) => 404,
        AppError::RoomFull | AppError::PlayerAlreadyInRoom => 409,
        AppError::Unauthorized => 403,
        _ => 400,
    }
}

async fn handle_inbound(
    text: &str,
    state: &AppState,
    player_id: Uuid,
    username: &str,
    current_room_id: &mut Option<Uuid>,
    snapshot_rx: &mut Option<broadcast::Receiver<String>>,
    sender: &mut futures::stream::SplitSink<WebSocket, Message>,
) {
    // Parse envelope
    let envelope: InboundEnvelope = match serde_json::from_str(text) {
        Ok(envelope) => envelope,
        Err(_) => {
            let err = ServerMessage::error(400, "Invalid message format").to_json();
            let _ = sender.send(Message::Text(err.into())).await;
            return;
        }
    };

    // Version check
    if envelope.v != PROTOCOL_VERSION {
        let err = ServerMessage::error(400, "Unsupported protocol version").to_json();
        let _ = sender.send(Message::Text(err.into())).await;
        return;
    }

    // Attaching to a room needs the snapshot subscription, so it is handled
    // here rather than in the stateless router.
    match &envelope.payload {
        ClientMessage::JoinRoom { room_id } => {
            let room_id = *room_id;

            // A player attached to another live room must leave it first.
            let mut queue = MatchmakingQueue::new(state.redis.clone());
            match queue.get_player_room(player_id).await {
                Ok(Some(existing)) if existing != room_id => {
                    if state.room_manager.exists(existing).await {
                        let err = ServerMessage::error(409, "Already in a room").to_json();
                        let _ = sender.send(Message::Text(err.into())).await;
                        return;
                    }
                    // Stale key: the room is gone, clear it and continue.
                    let _ = queue.clear_player_room(player_id).await;
                }
                Ok(_) => {}
                Err(error) => warn!(player_id = %player_id, error = %error, "Room lookup failed"),
            }

            let handle = match state.room_manager.get(room_id).await {
                Ok(handle) => handle,
                Err(_) => {
                    let err = ServerMessage::error(404, "Room not found").to_json();
                    let _ = sender.send(Message::Text(err.into())).await;
                    return;
                }
            };
            match handle.join(player_id, username.to_string()).await {
                Ok(()) => {
                    attach_room(sender, &handle, current_room_id, snapshot_rx).await;
                }
                Err(error) => {
                    warn!(player_id = %player_id, error = %error, "Join room failed");
                    let err = ServerMessage::error(error_code(&error), error.to_string()).to_json();
                    let _ = sender.send(Message::Text(err.into())).await;
                }
            }
            return;
        }
        ClientMessage::JoinPrivateRoom { invite_code } => {
            match crate::matchmaking::service::join_private_room(
                state,
                player_id,
                username,
                invite_code,
            )
            .await
            {
                Ok(room_id) => {
                    if let Ok(handle) = state.room_manager.get(room_id).await {
                        attach_room(sender, &handle, current_room_id, snapshot_rx).await;
                    }
                }
                Err(error) => {
                    let err = ServerMessage::error(error_code(&error), error.to_string()).to_json();
                    let _ = sender.send(Message::Text(err.into())).await;
                }
            }
            return;
        }
        _ => {}
    }

    // Route message
    if let Some(response) = router::route(
        state,
        player_id,
        username,
        *current_room_id,
        envelope.payload,
    )
    .await
    {
        let json = response.to_json();
        let _ = sender.send(Message::Text(json.into())).await;
    }
}

async fn handle_disconnect(state: &AppState, player_id: Uuid, room_id: Option<Uuid>) {
    if let Some(room_id) = room_id
        && let Ok(handle) = state.room_manager.get(room_id).await
    {
        let _ = handle.disconnect(player_id).await;
    }
}
