use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;
use uuid::Uuid;

use super::handle::RoomHandle;
use crate::error::{AppError, AppResult};

/// Shared across the whole app via Arc
#[derive(Clone, Default)]
pub struct RoomManager {
    rooms: Arc<RwLock<HashMap<Uuid, RoomHandle>>>,
}

impl RoomManager {
    pub fn new() -> Self {
        Self {
            rooms: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub async fn register(&self, handle: RoomHandle) {
        let mut rooms = self.rooms.write().await;
        rooms.retain(|_, existing| !existing.is_closed());
        rooms.insert(handle.room_id, handle);
    }

    pub async fn remove(&self, room_id: Uuid) {
        let mut rooms = self.rooms.write().await;
        rooms.remove(&room_id);
    }

    /// Fetch a live handle. A handle whose actor task is gone is removed
    /// lazily and reported as missing, so callers never treat it as usable.
    pub async fn get(&self, room_id: Uuid) -> AppResult<RoomHandle> {
        {
            let rooms = self.rooms.read().await;
            if let Some(handle) = rooms.get(&room_id)
                && !handle.is_closed()
            {
                return Ok(handle.clone());
            }
        }

        let mut rooms = self.rooms.write().await;
        if rooms.get(&room_id).is_some_and(RoomHandle::is_closed) {
            rooms.remove(&room_id);
        }
        Err(AppError::RoomNotFound(room_id.to_string()))
    }

    pub async fn count(&self) -> usize {
        let mut rooms = self.rooms.write().await;
        rooms.retain(|_, handle| !handle.is_closed());
        rooms.len()
    }

    pub async fn exists(&self, room_id: Uuid) -> bool {
        self.rooms
            .read()
            .await
            .get(&room_id)
            .is_some_and(|handle| !handle.is_closed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::{broadcast, mpsc};

    fn dead_handle(room_id: Uuid) -> RoomHandle {
        let (tx, rx) = mpsc::channel(1);
        drop(rx); // actor gone
        let (broadcast_tx, _) = broadcast::channel(1);
        RoomHandle::new(room_id, tx, broadcast_tx)
    }

    #[tokio::test]
    async fn closed_handle_is_never_treated_as_live() {
        let manager = RoomManager::new();
        let room_id = Uuid::new_v4();
        manager.register(dead_handle(room_id)).await;

        assert!(!manager.exists(room_id).await);
        assert!(manager.get(room_id).await.is_err(), "lazy removal");
        assert_eq!(manager.count().await, 0);
    }

    #[tokio::test]
    async fn live_handle_is_kept() {
        let manager = RoomManager::new();
        let room_id = Uuid::new_v4();
        let (tx, _rx) = mpsc::channel(1);
        let (broadcast_tx, _) = broadcast::channel(1);
        manager
            .register(RoomHandle::new(room_id, tx, broadcast_tx))
            .await;

        assert!(manager.exists(room_id).await);
        assert_eq!(manager.count().await, 1);
        assert!(manager.get(room_id).await.is_ok());
    }
}
