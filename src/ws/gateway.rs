use axum::{
    extract::{ws::{Message, WebSocket, WebSocketUpgrade}, Query, State},
    response::IntoResponse,
};
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use tokio::sync::broadcast;
use tracing::{info, warn};
use uuid::Uuid;

use crate::AppState;
use super::messages::{InboundEnvelope, ServerMessage};
use super::router;

const PROTOCOL_VERSION: u8 = 2;

#[derive(Debug, Deserialize)]
pub struct WsQuery {
    /// JWT token passed as query param on WS upgrade
    pub token: String,
}


// Replace the stub function with real validation
fn extract_player_id_from_token(state: &AppState, token: &str) -> Option<uuid::Uuid> {
    state.jwt.validate(token)
        .ok()
        .and_then(|claims| claims.player_id().ok()) // .and_then(|claims: crate::auth::jwt::Claims| claims.player_id().ok())
}


// WebSocket upgrade handler — registered in main.rs
pub async fn ws_handler(
    ws: WebSocketUpgrade,
    Query(query): Query<WsQuery>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    let player_id = extract_player_id_from_token(&state, &query.token);

    match player_id {
        Some(id) => ws.on_upgrade(move |socket| handle_socket(socket, state, id)),
        None => (axum::http::StatusCode::UNAUTHORIZED, "Invalid token").into_response(),
    }
}

async fn handle_socket(socket: WebSocket, state: AppState, player_id: Uuid) {
    let (mut sender, mut receiver) = socket.split();

    // Each connection tracks which room it's in
    let mut current_room_id: Option<Uuid> = None;
    // Snapshot broadcast subscription — set when player joins a room
    let mut snapshot_rx: Option<broadcast::Receiver<String>> = None;

    info!(player_id = %player_id, "WebSocket connection established");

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

    info!(player_id = %player_id, "WebSocket handler exited");
}

async fn handle_inbound(
    text: &str,
    state: &AppState,
    player_id: Uuid,
    current_room_id: &mut Option<Uuid>,
    _snapshot_rx: &mut Option<broadcast::Receiver<String>>,
    sender: &mut futures::stream::SplitSink<WebSocket, Message>,
) {
    // Parse envelope
    let envelope: InboundEnvelope = match serde_json::from_str(text) {
        Ok(e) => e,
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

    // Route message
    if let Some(response) = router::route(state, player_id, *current_room_id, envelope.payload).await {
        let json = response.to_json();
        let _ = sender.send(Message::Text(json.into())).await;
    }
}

async fn handle_disconnect(state: &AppState, player_id: Uuid, room_id: Option<Uuid>) {
    if let Some(room_id) = room_id {
        if let Ok(handle) = state.room_manager.get(room_id).await {
            let _ = handle.player_disconnect(player_id).await;
        }
    }
}