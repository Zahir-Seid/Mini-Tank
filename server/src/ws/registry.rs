use std::collections::HashMap;
use std::sync::Arc;

use tokio::sync::{RwLock, mpsc};
use uuid::Uuid;

use minitank_core::protocol::messages::ServerMessage;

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
        if let Some(old) = inner.remove(&player_id) {
            // If the old socket is too backed up to take the notice, dropping
            // its sender closes the channel; its handler exits on the next
            // receive without touching the room.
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
            // A stalled client must never block the room actor or the
            // matchmaking timeout task; drop the push instead.
            let _ = tx.try_send(Outbound::Json(message.to_json()));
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
    use std::time::Duration;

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

        assert!(matches!(old_rx.recv().await, Some(Outbound::Superseded)));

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

    #[tokio::test]
    async fn full_outbound_channel_does_not_block_sends() {
        let registry = ConnectionRegistry::new();
        let player = Uuid::from_u128(3);
        let (tx, mut rx) = mpsc::channel(1);
        registry.register(player, 1, tx).await;

        // Fill the one-slot queue.
        registry
            .send(player, &ServerMessage::error(400, "first"))
            .await;

        // A second push must be dropped, never awaited: a stalled client may
        // not block the room actor or the matchmaking task.
        tokio::time::timeout(
            Duration::from_millis(100),
            registry.send(player, &ServerMessage::error(400, "dropped")),
        )
        .await
        .expect("send must not wait for capacity");

        match rx.recv().await {
            Some(Outbound::Json(json)) => {
                assert!(json.contains("first"));
                assert!(!json.contains("dropped"));
            }
            other => panic!("unexpected {other:?}"),
        }

        registry.unregister(player, 1).await;
        assert!(
            rx.recv().await.is_none(),
            "nothing was queued after fill and the sender is gone"
        );
    }

    #[tokio::test]
    async fn superseded_push_failure_drops_the_old_sender() {
        let registry = ConnectionRegistry::new();
        let player = Uuid::from_u128(4);
        let (old_tx, mut old_rx) = mpsc::channel(1);

        // Make the supersede notice impossible to enqueue.
        old_tx
            .try_send(Outbound::Json("occupied".into()))
            .expect("fill old channel");
        registry.register(player, 1, old_tx).await;

        let (new_tx, _new_rx) = mpsc::channel(1);
        registry.register(player, 2, new_tx).await;

        assert!(matches!(old_rx.recv().await, Some(Outbound::Json(_))));
        assert!(
            old_rx.recv().await.is_none(),
            "the replaced sender must be dropped"
        );
    }
}
