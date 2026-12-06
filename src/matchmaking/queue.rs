use redis::aio::ConnectionManager;
use uuid::Uuid;
use crate::error::{AppError, AppResult};

/// Redis key helpers
fn queue_key(mode: &str) -> String {
    format!("matchmaking:{}", mode)
}

fn player_room_key(player_id: Uuid) -> String {
    format!("player:{}:room", player_id)
}

pub struct MatchmakingQueue {
    redis: ConnectionManager,
}

impl MatchmakingQueue {
    pub fn new(redis: ConnectionManager) -> Self {
        Self { redis }
    }

    /// Add player to a mode queue
    pub async fn enqueue(&mut self, mode: &str, player_id: Uuid) -> AppResult<()> {
        let key = queue_key(mode);
        let already_in: bool = redis::cmd("LPOS")
            .arg(&key)
            .arg(player_id.to_string())
            .query_async(&mut self.redis)
            .await
            .map(|v: Option<i64>| v.is_some())
            .unwrap_or(false);

        if already_in {
            return Err(AppError::AlreadyInQueue);
        }

        redis::cmd("RPUSH")
            .arg(&key)
            .arg(player_id.to_string())
            .query_async::<i64>(&mut self.redis)
            .await
            .map_err(AppError::Redis)?;

        Ok(())
    }

    /// Remove player from a mode queue
    pub async fn dequeue(&mut self, mode: &str, player_id: Uuid) -> AppResult<()> {
        let key = queue_key(mode);
        redis::cmd("LREM")
            .arg(&key)
            .arg(0)
            .arg(player_id.to_string())
            .query_async::<i64>(&mut self.redis)
            .await
            .map_err(AppError::Redis)?;

        Ok(())
    }

    /// Pop exactly `count` players from the queue if enough are waiting
    pub async fn try_pop_group(
        &mut self,
        mode: &str,
        count: usize,
    ) -> AppResult<Option<Vec<Uuid>>> {
        let key = queue_key(mode);

        // Check length first
        let len: i64 = redis::cmd("LLEN")
            .arg(&key)
            .query_async(&mut self.redis)
            .await
            .map_err(AppError::Redis)?;

        if (len as usize) < count {
            return Ok(None);
        }

        // Pop `count` players atomically via pipeline
        let mut pipe = redis::pipe();
        for _ in 0..count {
            pipe.cmd("LPOP").arg(&key);
        }

        let ids: Vec<String> = pipe
            .query_async(&mut self.redis)
            .await
            .map_err(AppError::Redis)?;

        let players = ids
            .iter()
            .filter_map(|s| Uuid::parse_str(s).ok())
            .collect::<Vec<_>>();

        if players.len() == count {
            Ok(Some(players))
        } else {
            Ok(None)
        }
    }

    /// Record which room a player is in
    pub async fn set_player_room(&mut self, player_id: Uuid, room_id: Uuid) -> AppResult<()> {
        redis::cmd("SET")
            .arg(player_room_key(player_id))
            .arg(room_id.to_string())
            .arg("EX")
            .arg(3600u64) // expire after 1 hour
            .query_async::<String>(&mut self.redis)
            .await
            .map_err(AppError::Redis)?;

        Ok(())
    }

    /// Get which room a player is in
    pub async fn get_player_room(&mut self, player_id: Uuid) -> AppResult<Option<Uuid>> {
        let result: Option<String> = redis::cmd("GET")
            .arg(player_room_key(player_id))
            .query_async(&mut self.redis)
            .await
            .map_err(AppError::Redis)?;

        Ok(result.and_then(|s| Uuid::parse_str(&s).ok()))
    }

    /// Clear player room mapping on game end
    pub async fn clear_player_room(&mut self, player_id: Uuid) -> AppResult<()> {
        redis::cmd("DEL")
            .arg(player_room_key(player_id))
            .query_async::<i64>(&mut self.redis)
            .await
            .map_err(AppError::Redis)?;

        Ok(())
    }
}