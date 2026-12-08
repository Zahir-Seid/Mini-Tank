use std::collections::HashMap;
use std::sync::Arc;

use tokio::sync::{RwLock, mpsc};
use uuid::Uuid;

use super::messages::ServerMessage;

/// A message pushed to one WebSocket connection by the registry.
#[derive(Debug, Clone)]
pub enum Outbound {
    /// Serialized server message.
    Json(String),
    /// A newer connection for the same player replaced this one.
    Superseded,
}

#[derive(Debug, Clone)]
struct Connection {
    conn_id: u64,
    tx: mpsc::Sender<Outbound>,
}

/// Local player_id -> newest outbound channel registry.
///
/// This is the single-instance notification path for matchmaking results and
/// server pushes. Redis remains the source of truth for queues and room
/// assignments; a multi-instance deployment would replace the local send with
/// a Redis pub/sub fan-out (see `docs/protocol.md`).
///
/// One player may open several sockets. The newest connection wins: the older
/// channel receives [`Outbound::Superseded`] and is replaced. Unregistering is
/// id-scoped so an old connection can never remove the new one.
#[derive(Clone, Default)]
pub struct ConnectionRegistry {
    inner: Arc<RwLock<HashMap<Uuid, Connection>>>,
}

impl ConnectionRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a connection. The newest connection wins: an older channel
    /// for the same player receives [`Outbound::Superseded`] and is replaced.
    pub async fn register(&self, player_id: Uuid, conn_id: u64, tx: mpsc::Sender<Outbound>) {
        let mut inner = self.inner.write().await;
        if let Some(old) = inner.get(&player_id) {
            let _ = old.tx.try_send(Outbound::Superseded);
        }
        inner.insert(player_id, Connection { conn_id, tx });
    }

    /// Remove the entry only when it still belongs to `conn_id`.
    pub async fn unregister(&self, player_id: Uuid, conn_id: u64) {
        let mut inner = self.inner.write().await;
        if inner
            .get(&player_id)
            .is_some_and(|conn| conn.conn_id == conn_id)
        {
            inner.remove(&player_id);
        }
    }

    /// True when `conn_id` is still the newest connection for this player.
    pub async fn is_current(&self, player_id: Uuid, conn_id: u64) -> bool {
        self.inner
            .read()
            .await
            .get(&player_id)
            .is_some_and(|conn| conn.conn_id == conn_id)
    }

    /// Drop a player's connection entry regardless of id (room cleanup).
    pub async fn remove(&self, player_id: Uuid) {
        self.inner.write().await.remove(&player_id);
    }

    pub async fn send(&self, player_id: Uuid, message: &ServerMessage) {
        let tx = self
            .inner
            .read()
            .await
            .get(&player_id)
            .map(|conn| conn.tx.clone());
        if let Some(tx) = tx {
            let _ = tx.send(Outbound::Json(message.to_json())).await;
        }
    }

    pub async fn send_many(&self, player_ids: &[Uuid], message: &ServerMessage) {
        for player_id in player_ids {
            self.send(*player_id, message).await;
        }
    }

    #[cfg(test)]
    pub async fn is_connected(&self, player_id: Uuid) -> bool {
        self.inner.read().await.contains_key(&player_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn newest_connection_wins_and_old_one_is_superseded() {
        let registry = ConnectionRegistry::new();
        let player = Uuid::from_u128(1);
        let (old_tx, mut old_rx) = mpsc::channel(4);
        let (new_tx, mut new_rx) = mpsc::channel(4);

        registry.register(player, 1, old_tx).await;
        assert!(registry.is_current(player, 1).await);
        registry.register(player, 2, new_tx).await;
        assert!(!registry.is_current(player, 1).await);
        assert!(registry.is_current(player, 2).await);

        assert!(matches!(
            old_rx.recv().await,
            Some(Outbound::Superseded)
        ));

        registry
            .send(player, &ServerMessage::error(400, "hello"))
            .await;
        match new_rx.recv().await {
            Some(Outbound::Json(json)) => assert!(json.contains("hello")),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[tokio::test]
    async fn stale_unregister_keeps_the_newest_connection() {
        let registry = ConnectionRegistry::new();
        let player = Uuid::from_u128(2);
        let (tx, mut rx) = mpsc::channel(4);

        registry.register(player, 7, tx).await;
        registry.unregister(player, 6).await;
        assert!(registry.is_connected(player).await);

        registry
            .send(player, &ServerMessage::error(400, "still here"))
            .await;
        assert!(matches!(rx.recv().await, Some(Outbound::Json(_))));

        registry.unregister(player, 7).await;
        assert!(!registry.is_connected(player).await);
    }
}
