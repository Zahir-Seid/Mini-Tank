use std::collections::HashMap;
use std::sync::Arc;

use tokio::sync::{RwLock, mpsc};
use uuid::Uuid;

use super::messages::ServerMessage;

/// Local player_id -> outbound channel registry.
///
/// This is the single-instance notification path for matchmaking results and
/// server pushes. Redis remains the source of truth for queues and room
/// assignments; a multi-instance deployment would replace the local send with
/// a Redis pub/sub fan-out (see `docs/protocol.md`).
#[derive(Clone, Default)]
pub struct ConnectionRegistry {
    inner: Arc<RwLock<HashMap<Uuid, mpsc::Sender<String>>>>,
}

impl ConnectionRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn register(&self, player_id: Uuid, tx: mpsc::Sender<String>) {
        self.inner.write().await.insert(player_id, tx);
    }

    pub async fn unregister(&self, player_id: Uuid) {
        self.inner.write().await.remove(&player_id);
    }

    pub async fn send(&self, player_id: Uuid, message: &ServerMessage) {
        let tx = self.inner.read().await.get(&player_id).cloned();
        if let Some(tx) = tx {
            let _ = tx.send(message.to_json()).await;
        }
    }

    pub async fn send_many(&self, player_ids: &[Uuid], message: &ServerMessage) {
        for player_id in player_ids {
            self.send(*player_id, message).await;
        }
    }

    pub async fn is_connected(&self, player_id: Uuid) -> bool {
        self.inner.read().await.contains_key(&player_id)
    }
}
