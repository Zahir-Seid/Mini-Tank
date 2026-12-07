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
use crate::matchmaking::queue::MatchmakingQueue;
use crate::room::handle::RoomHandle;

use super::messages::{ClientMessage, InboundEnvelope, PROTOCOL_VERSION, ServerMessage};
use super::router;

#[derive(Debug, Deserialize)]
pub struct WsQuery {
    /// JWT token passed as query param on WS upgrade
    pub token: String,
}

fn extract_claims(state: &AppState, token: &str) -> Option<(Uuid, String)> {
    let claims = state.jwt.validate(token).ok()?;
    let player_id = claims.player_id().ok()?;
    Some((player_id, claims.username))
}

// WebSocket upgrade handler — registered in main.rs
pub async fn ws_handler(
    ws: WebSocketUpgrade,
    Query(query): Query<WsQuery>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    match extract_claims(&state, &query.token) {
        Some((player_id, username)) => {
            ws.on_upgrade(move |socket| handle_socket(socket, state, player_id, username))
        }
        None => (axum::http::StatusCode::UNAUTHORIZED, "Invalid token").into_response(),
    }
}

async fn handle_socket(socket: WebSocket, state: AppState, player_id: Uuid, username: String) {
    let (mut sender, mut receiver) = socket.split();

    // Local outbound channel so matchmaking results and other server pushes
    // reach this connection (defect 4).
    let (out_tx, mut out_rx) = mpsc::channel::<String>(64);
    state.connections.register(player_id, out_tx).await;

    // Each connection tracks which room it's in.
    let mut current_room_id: Option<Uuid> = None;
    // Snapshot broadcast subscription — set when the client joins a room.
    let mut snapshot_rx: Option<broadcast::Receiver<String>> = None;

    info!(player_id = %player_id, "WebSocket connection established");

    // Defect 8: if this player already belongs to a room, re-attach them.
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
                        handle_disconnect(&state, player_id, current_room_id).await;
                        break;
                    }
                    Some(Err(e)) => {
                        warn!(player_id = %player_id, error = %e, "WebSocket error");
                        handle_disconnect(&state, player_id, current_room_id).await;
                        break;
                    }
                    _ => {} // ping/pong/binary ignored
                }
            }

            // Registry push: matchmaking results, server notices
            pushed = out_rx.recv() => {
                let Some(json) = pushed else { break };
                if sender.send(Message::Text(json.into())).await.is_err() {
                    break;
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

    state.connections.unregister(player_id).await;
    info!(player_id = %player_id, "WebSocket handler exited");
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
            let handle = match state.room_manager.get(room_id).await {
                Ok(handle) => handle,
                Err(_) => {
                    let err = ServerMessage::error(404, "Room not found").to_json();
                    let _ = sender.send(Message::Text(err.into())).await;
                    return;
                }
            };
            if let Err(error) = handle.join(player_id, username.to_string()).await {
                warn!(player_id = %player_id, error = %error, "Join room failed");
            }
            attach_room(sender, &handle, current_room_id, snapshot_rx).await;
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
                    let err = ServerMessage::error(404, error.to_string()).to_json();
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
