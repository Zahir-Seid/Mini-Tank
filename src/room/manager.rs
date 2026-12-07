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
        rooms.insert(handle.room_id, handle);
    }

    pub async fn remove(&self, room_id: Uuid) {
        let mut rooms = self.rooms.write().await;
        rooms.remove(&room_id);
    }

    pub async fn get(&self, room_id: Uuid) -> AppResult<RoomHandle> {
        let rooms = self.rooms.read().await;
        rooms
            .get(&room_id)
            .cloned()
            .ok_or_else(|| AppError::RoomNotFound(room_id.to_string()))
    }

    pub async fn count(&self) -> usize {
        self.rooms.read().await.len()
    }

    pub async fn exists(&self, room_id: Uuid) -> bool {
        self.rooms.read().await.contains_key(&room_id)
    }
}
