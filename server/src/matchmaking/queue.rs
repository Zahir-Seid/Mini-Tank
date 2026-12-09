use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use redis::aio::ConnectionManager;
use uuid::Uuid;

use crate::error::{AppError, AppResult};

/// Redis key helpers.
fn queue_key(mode: &str) -> String {
    format!("matchmaking:{}", mode)
}

fn since_key(mode: &str) -> String {
    format!("matchmaking:{}:since", mode)
}

fn names_key(mode: &str) -> String {
    format!("matchmaking:{}:names", mode)
}

fn player_state_key(player_id: Uuid) -> String {
    format!("player:{}:state", player_id)
}

/// One key per player: either queued in a mode or seated in a room.
pub const PLAYER_STATE_TTL_SECS: u64 = 3600;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayerState {
    Queued(String),
    Room(Uuid),
}

impl PlayerState {
    pub fn parse(value: &str) -> Option<Self> {
        if let Some(mode) = value.strip_prefix("queued:") {
            Some(PlayerState::Queued(mode.to_string()))
        } else {
            value
                .strip_prefix("room:")
                .and_then(|id| Uuid::parse_str(id).ok())
                .map(PlayerState::Room)
        }
    }

    pub fn queued(mode: &str) -> String {
        format!("queued:{mode}")
    }

    pub fn in_room(room_id: Uuid) -> String {
        format!("room:{room_id}")
    }
}

/// Delete the key only when it still holds `expected` (compare-and-delete).
const RELEASE_STATE_SCRIPT: &str = r#"
if redis.call('GET', KEYS[1]) == ARGV[1] then
    return redis.call('DEL', KEYS[1])
end
return 0
"#;

fn room_players_key(room_id: Uuid) -> String {
    format!("room:{}:players", room_id)
}

fn invite_key(code: &str) -> String {
    format!("invite:{}", code)
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Atomic "pop exactly N if at least N are waiting" script.
const POP_SCRIPT: &str = r#"
local key = KEYS[1]
local since = KEYS[2]
local n = tonumber(ARGV[1])
if redis.call('LLEN', key) < n then
    return {}
end
local out = {}
for i = 1, n do
    local id = redis.call('LPOP', key)
    redis.call('HDEL', since, id)
    out[i] = id
end
return out
"#;

/// Atomic enqueue: reject duplicates, then push + record wait timestamp/name.
const ENQUEUE_SCRIPT: &str = r#"
if redis.call('LPOS', KEYS[1], ARGV[1]) then
    return 0
end
redis.call('RPUSH', KEYS[1], ARGV[1])
redis.call('HSET', KEYS[2], ARGV[1], ARGV[2])
redis.call('HSET', KEYS[3], ARGV[1], ARGV[3])
return 1
"#;

pub struct MatchmakingQueue {
    redis: ConnectionManager,
}

impl MatchmakingQueue {
    pub fn new(redis: ConnectionManager) -> Self {
        Self { redis }
    }

    /// Add player to a mode queue. Returns `AlreadyInQueue` if present.
    pub async fn enqueue(&mut self, mode: &str, player_id: Uuid, username: &str) -> AppResult<()> {
        let inserted: i64 = redis::cmd("EVAL")
            .arg(ENQUEUE_SCRIPT)
            .arg(3)
            .arg(queue_key(mode))
            .arg(since_key(mode))
            .arg(names_key(mode))
            .arg(player_id.to_string())
            .arg(now_secs())
            .arg(username)
            .query_async(&mut self.redis)
            .await
            .map_err(AppError::Redis)?;

        if inserted == 0 {
            return Err(AppError::AlreadyInQueue);
        }
        Ok(())
    }

    /// Remove player from a mode queue.
    pub async fn dequeue(&mut self, mode: &str, player_id: Uuid) -> AppResult<()> {
        let id = player_id.to_string();
        let mut pipe = redis::pipe();
        pipe.cmd("LREM")
            .arg(queue_key(mode))
            .arg(0)
            .arg(&id)
            .ignore();
        pipe.cmd("HDEL").arg(since_key(mode)).arg(&id).ignore();
        pipe.cmd("HDEL").arg(names_key(mode)).arg(&id).ignore();
        pipe.query_async::<()>(&mut self.redis)
            .await
            .map_err(AppError::Redis)?;
        Ok(())
    }

    /// Atomically pop exactly `count` players if enough are waiting.
    pub async fn try_pop_group(
        &mut self,
        mode: &str,
        count: usize,
    ) -> AppResult<Option<Vec<Uuid>>> {
        if count == 0 {
            return Ok(None);
        }
        let ids: Vec<String> = redis::cmd("EVAL")
            .arg(POP_SCRIPT)
            .arg(2)
            .arg(queue_key(mode))
            .arg(since_key(mode))
            .arg(count)
            .query_async(&mut self.redis)
            .await
            .map_err(AppError::Redis)?;

        let players: Vec<Uuid> = ids
            .iter()
            .filter_map(|value| Uuid::parse_str(value).ok())
            .collect();
        if players.len() == count {
            Ok(Some(players))
        } else {
            Ok(None)
        }
    }

    /// Fetch and delete the queued usernames for a popped group.
    pub async fn take_usernames(
        &mut self,
        mode: &str,
        players: &[Uuid],
    ) -> AppResult<HashMap<Uuid, String>> {
        if players.is_empty() {
            return Ok(HashMap::new());
        }
        let mut cmd = redis::cmd("HMGET");
        cmd.arg(names_key(mode));
        for player in players {
            cmd.arg(player.to_string());
        }
        let names: Vec<Option<String>> = cmd
            .query_async(&mut self.redis)
            .await
            .map_err(AppError::Redis)?;

        let mut cmd = redis::cmd("HDEL");
        cmd.arg(names_key(mode));
        for player in players {
            cmd.arg(player.to_string());
        }
        cmd.query_async::<i64>(&mut self.redis)
            .await
            .map_err(AppError::Redis)?;

        Ok(players
            .iter()
            .zip(names)
            .filter_map(|(player, name)| name.map(|name| (*player, name)))
            .collect())
    }

    pub async fn waiting_count(&mut self, mode: &str) -> AppResult<usize> {
        let len: i64 = redis::cmd("LLEN")
            .arg(queue_key(mode))
            .query_async(&mut self.redis)
            .await
            .map_err(AppError::Redis)?;
        Ok(len.max(0) as usize)
    }

    /// Seconds the oldest waiting player has been queued, if any.
    pub async fn oldest_wait_secs(&mut self, mode: &str) -> AppResult<Option<u64>> {
        let since: HashMap<String, String> = redis::cmd("HGETALL")
            .arg(since_key(mode))
            .query_async(&mut self.redis)
            .await
            .map_err(AppError::Redis)?;
        let oldest = since
            .values()
            .filter_map(|value| value.parse::<u64>().ok())
            .min();
        Ok(oldest.map(|ts| now_secs().saturating_sub(ts)))
    }

    /// Pop a timed-out underfilled group, capped at `required`.
    pub async fn pop_timed_out(
        &mut self,
        mode: &str,
        required: usize,
        timeout_secs: u64,
    ) -> AppResult<Option<Vec<Uuid>>> {
        let waiting = self.waiting_count(mode).await?;
        if waiting == 0 {
            return Ok(None);
        }
        match self.oldest_wait_secs(mode).await? {
            Some(age) if age >= timeout_secs => {
                let count = waiting.min(required);
                self.try_pop_group(mode, count).await
            }
            _ => Ok(None),
        }
    }

    /// Remove a player from every mode queue (used by WS `matchmaking_leave`).
    pub async fn dequeue_all(&mut self, player_id: Uuid) -> AppResult<()> {
        for mode in crate::matchmaking::modes::MODE_KEYS {
            self.dequeue(mode, player_id).await?;
        }
        Ok(())
    }

    /// Current one-key player state (`queued:<mode>` or `room:<id>`).
    pub async fn get_player_state(&mut self, player_id: Uuid) -> AppResult<Option<String>> {
        redis::cmd("GET")
            .arg(player_state_key(player_id))
            .query_async(&mut self.redis)
            .await
            .map_err(AppError::Redis)
    }

    /// Acquire the player state key if it is free (`SET NX EX`).
    pub async fn try_acquire_player_state(
        &mut self,
        player_id: Uuid,
        value: &str,
    ) -> AppResult<bool> {
        let result: Option<String> = redis::cmd("SET")
            .arg(player_state_key(player_id))
            .arg(value)
            .arg("NX")
            .arg("EX")
            .arg(PLAYER_STATE_TTL_SECS)
            .query_async(&mut self.redis)
            .await
            .map_err(AppError::Redis)?;
        Ok(result.is_some())
    }

    /// Overwrite the player state (match formation, queued -> room).
    pub async fn set_player_state(&mut self, player_id: Uuid, value: &str) -> AppResult<()> {
        redis::cmd("SET")
            .arg(player_state_key(player_id))
            .arg(value)
            .arg("EX")
            .arg(PLAYER_STATE_TTL_SECS)
            .query_async::<String>(&mut self.redis)
            .await
            .map_err(AppError::Redis)?;
        Ok(())
    }

    /// Release the key only if it still holds `expected`.
    pub async fn release_player_state(
        &mut self,
        player_id: Uuid,
        expected: &str,
    ) -> AppResult<bool> {
        let removed: i64 = redis::cmd("EVAL")
            .arg(RELEASE_STATE_SCRIPT)
            .arg(1)
            .arg(player_state_key(player_id))
            .arg(expected)
            .query_async(&mut self.redis)
            .await
            .map_err(AppError::Redis)?;
        Ok(removed > 0)
    }

    /// Track the room roster in Redis for cleanup/debugging.
    /// Drop a player from a room's roster (they left).
    pub async fn remove_room_player(&mut self, room_id: Uuid, player_id: Uuid) -> AppResult<()> {
        redis::cmd("SREM")
            .arg(room_players_key(room_id))
            .arg(player_id.to_string())
            .query_async::<i64>(&mut self.redis)
            .await
            .map_err(AppError::Redis)?;
        Ok(())
    }

    pub async fn add_room_player(&mut self, room_id: Uuid, player_id: Uuid) -> AppResult<()> {
        let mut pipe = redis::pipe();
        pipe.cmd("SADD")
            .arg(room_players_key(room_id))
            .arg(player_id.to_string())
            .ignore();
        pipe.cmd("EXPIRE")
            .arg(room_players_key(room_id))
            .arg(3600u64)
            .ignore();
        pipe.query_async::<()>(&mut self.redis)
            .await
            .map_err(AppError::Redis)?;
        Ok(())
    }

    /// Store an invite code -> room id mapping. Returns false on collision.
    pub async fn store_invite(
        &mut self,
        code: &str,
        room_id: Uuid,
        ttl_secs: u64,
    ) -> AppResult<bool> {
        let result: Option<String> = redis::cmd("SET")
            .arg(invite_key(code))
            .arg(room_id.to_string())
            .arg("NX")
            .arg("EX")
            .arg(ttl_secs)
            .query_async(&mut self.redis)
            .await
            .map_err(AppError::Redis)?;
        Ok(result.is_some())
    }

    pub async fn get_invite(&mut self, code: &str) -> AppResult<Option<Uuid>> {
        let result: Option<String> = redis::cmd("GET")
            .arg(invite_key(code))
            .query_async(&mut self.redis)
            .await
            .map_err(AppError::Redis)?;
        Ok(result.and_then(|value| Uuid::parse_str(&value).ok()))
    }
}
