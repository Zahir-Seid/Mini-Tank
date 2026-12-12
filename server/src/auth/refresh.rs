//! Opaque refresh tokens with rotation and reuse detection, stored in Redis.
//!
//! Tokens are keyed by their SHA-256 hash, so a Redis dump never contains
//! usable credentials. Every login opens a token *family*; a refresh rotates
//! the token inside its family, and presenting an already-rotated token means
//! it leaked: the whole family is revoked.

use redis::aio::ConnectionManager;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{AppError, AppResult};

const REFRESH_PREFIX: &str = "auth:refresh:";
const USED_PREFIX: &str = "auth:refresh:used:";
const FAMILY_PREFIX: &str = "auth:refresh:family:";

/// Identity carried by a live refresh token.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RefreshSession {
    pub player_id: Uuid,
    pub username: String,
    pub family: Uuid,
}

/// What a rotation did with the presented token.
#[derive(Debug)]
pub enum Rotated {
    /// A live token was consumed and replaced by `token`.
    Ok {
        session: RefreshSession,
        token: String,
    },
    /// The token had already been rotated; its family was revoked.
    Reused,
    /// Unknown or expired token.
    Invalid,
}

/// A fresh opaque token: 256 bits from two v4 UUIDs.
pub fn new_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

/// Hex SHA-256 of a token: the only form ever stored.
pub fn hash_token(token: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn live_key(hash: &str) -> String {
    format!("{REFRESH_PREFIX}{hash}")
}

fn used_key(hash: &str) -> String {
    format!("{USED_PREFIX}{hash}")
}

fn family_key(family: &str) -> String {
    format!("{FAMILY_PREFIX}{family}")
}

/// Open a new token family and return its first refresh token.
pub async fn issue(
    redis: &mut ConnectionManager,
    player_id: Uuid,
    username: &str,
    ttl_secs: u64,
) -> AppResult<String> {
    let token = new_token();
    let hash = hash_token(&token);
    let family = Uuid::new_v4();
    let session = RefreshSession {
        player_id,
        username: username.to_string(),
        family,
    };
    let json = serde_json::to_string(&session)?;
    let family_key = family_key(&family.to_string());

    redis::pipe()
        .cmd("SET")
        .arg(live_key(&hash))
        .arg(json)
        .arg("EX")
        .arg(ttl_secs)
        .ignore()
        .cmd("SADD")
        .arg(&family_key)
        .arg(&hash)
        .ignore()
        .cmd("EXPIRE")
        .arg(&family_key)
        .arg(ttl_secs)
        .ignore()
        .query_async::<()>(redis)
        .await
        .map_err(AppError::Redis)?;

    Ok(token)
}

/// Consume `presented` and rotate it. Reuse of a rotated token revokes the
/// whole family.
pub async fn rotate(
    redis: &mut ConnectionManager,
    presented: &str,
    ttl_secs: u64,
) -> AppResult<Rotated> {
    let old_hash = hash_token(presented);
    // GETDEL is atomic: two concurrent refreshes cannot both consume it.
    let stored: Option<String> = redis::cmd("GETDEL")
        .arg(live_key(&old_hash))
        .query_async(redis)
        .await
        .map_err(AppError::Redis)?;

    let Some(json) = stored else {
        // A tombstone means this token was already rotated: it leaked.
        let family: Option<String> = redis::cmd("GET")
            .arg(used_key(&old_hash))
            .query_async(redis)
            .await
            .map_err(AppError::Redis)?;
        if let Some(family) = family {
            revoke_family(redis, &family).await?;
            return Ok(Rotated::Reused);
        }
        return Ok(Rotated::Invalid);
    };

    let session: RefreshSession = serde_json::from_str(&json)?;
    let token = new_token();
    let new_hash = hash_token(&token);
    let json = serde_json::to_string(&session)?;
    let family_key = family_key(&session.family.to_string());

    redis::pipe()
        .cmd("SET")
        .arg(live_key(&new_hash))
        .arg(json)
        .arg("EX")
        .arg(ttl_secs)
        .ignore()
        .cmd("SET")
        .arg(used_key(&old_hash))
        .arg(session.family.to_string())
        .arg("EX")
        .arg(ttl_secs)
        .ignore()
        .cmd("SADD")
        .arg(&family_key)
        .arg(&new_hash)
        .ignore()
        .cmd("EXPIRE")
        .arg(&family_key)
        .arg(ttl_secs)
        .ignore()
        .query_async::<()>(redis)
        .await
        .map_err(AppError::Redis)?;

    Ok(Rotated::Ok { session, token })
}

/// Revoke the family that `presented` belongs to (logout). Unknown tokens are
/// a no-op: logging out twice must not fail.
pub async fn revoke(redis: &mut ConnectionManager, presented: &str) -> AppResult<()> {
    let hash = hash_token(presented);
    let live: Option<String> = redis::cmd("GET")
        .arg(live_key(&hash))
        .query_async(redis)
        .await
        .map_err(AppError::Redis)?;

    let family = match live {
        Some(json) => serde_json::from_str::<RefreshSession>(&json)?
            .family
            .to_string(),
        // Already rotated: the tombstone still points at the family.
        None => {
            let used: Option<String> = redis::cmd("GET")
                .arg(used_key(&hash))
                .query_async(redis)
                .await
                .map_err(AppError::Redis)?;
            match used {
                Some(family) => family,
                None => return Ok(()),
            }
        }
    };

    revoke_family(redis, &family).await
}

async fn revoke_family(redis: &mut ConnectionManager, family: &str) -> AppResult<()> {
    let key = family_key(family);
    let members: Vec<String> = redis::cmd("SMEMBERS")
        .arg(&key)
        .query_async(redis)
        .await
        .map_err(AppError::Redis)?;

    let mut pipe = redis::pipe();
    for hash in members {
        pipe.cmd("DEL").arg(live_key(&hash)).ignore();
    }
    pipe.cmd("DEL").arg(&key).ignore();
    pipe.query_async::<()>(redis)
        .await
        .map_err(AppError::Redis)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_hashed_and_unique() {
        let a = new_token();
        let b = new_token();
        assert_ne!(a, b);
        assert_eq!(hash_token(&a).len(), 64);
        assert_ne!(hash_token(&a), hash_token(&b));
        assert!(
            !hash_token(&a).contains(&a),
            "the raw token must not be stored"
        );
    }
}
