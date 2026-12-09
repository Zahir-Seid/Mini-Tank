use std::time::Instant;

use redis::aio::ConnectionManager;

use crate::error::{AppError, AppResult};

// ----------------------------------------------------------------
// Per-connection token bucket (in memory, one per WebSocket)
// ----------------------------------------------------------------

/// Sliding token bucket used to rate-limit one WebSocket connection.
#[derive(Debug)]
pub struct TokenBucket {
    rate_per_sec: f64,
    capacity: f64,
    tokens: f64,
    last_refill: Instant,
}

impl TokenBucket {
    pub fn new(rate_per_sec: f64, burst: f64) -> Self {
        Self {
            rate_per_sec,
            capacity: burst,
            tokens: burst,
            last_refill: Instant::now(),
        }
    }

    /// Refill from elapsed time and consume one token if available.
    pub fn try_acquire(&mut self, now: Instant) -> bool {
        let elapsed = now
            .saturating_duration_since(self.last_refill)
            .as_secs_f64();
        if elapsed > 0.0 {
            self.tokens = (self.tokens + elapsed * self.rate_per_sec).min(self.capacity);
            self.last_refill = now;
        }
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

// ----------------------------------------------------------------
// Redis fixed-window limiter
// ----------------------------------------------------------------

/// INCR + EXPIRE in one script: the window starts at the first hit.
const FIXED_WINDOW_SCRIPT: &str = r#"
local current = redis.call('INCR', KEYS[1])
if current == 1 then
    redis.call('EXPIRE', KEYS[1], ARGV[1])
end
return current
"#;

/// Counts hits per key in Redis so the limit is shared by every process.
pub struct RateLimiter {
    redis: ConnectionManager,
}

impl RateLimiter {
    pub fn new(redis: ConnectionManager) -> Self {
        Self { redis }
    }

    /// Record one hit. Returns `true` while the caller is under `limit`.
    pub async fn hit(&mut self, key: &str, limit: u64, window_secs: u64) -> AppResult<bool> {
        let count: u64 = redis::cmd("EVAL")
            .arg(FIXED_WINDOW_SCRIPT)
            .arg(1)
            .arg(format!("rate:{key}"))
            .arg(window_secs)
            .query_async(&mut self.redis)
            .await
            .map_err(AppError::Redis)?;
        Ok(count <= limit)
    }

    /// Forget a counter (e.g. after a successful invite-code join).
    pub async fn reset(&mut self, key: &str) -> AppResult<()> {
        redis::cmd("DEL")
            .arg(format!("rate:{key}"))
            .query_async::<i64>(&mut self.redis)
            .await
            .map_err(AppError::Redis)?;
        Ok(())
    }
}

/// Client IP for rate limiting. `X-Forwarded-For` is only trusted when the
/// deployment explicitly says it sits behind our proxy; otherwise the socket
/// peer address is used (never a client-supplied header).
pub fn client_ip(
    headers: &axum::http::HeaderMap,
    peer: Option<std::net::SocketAddr>,
    trusted_proxy: bool,
) -> String {
    if trusted_proxy
        && let Some(value) = headers
            .get("x-forwarded-for")
            .and_then(|value| value.to_str().ok())
        && let Some(first) = value.split(',').next()
        && let Ok(ip) = first.trim().parse::<std::net::IpAddr>()
    {
        return ip.to_string();
    }
    peer.map(|addr| addr.ip().to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

/// Socket peer address, if the server was started with connect info.
pub struct ClientAddr(pub Option<std::net::SocketAddr>);

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for ClientAddr {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        let peer = parts
            .extensions
            .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
            .map(|info| info.0);
        Ok(ClientAddr(peer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn token_bucket_allows_burst_then_refills() {
        let start = Instant::now();
        let mut bucket = TokenBucket::new(60.0, 3.0);

        assert!(bucket.try_acquire(start));
        assert!(bucket.try_acquire(start));
        assert!(bucket.try_acquire(start));
        assert!(!bucket.try_acquire(start), "burst exhausted");

        // 60 msg/s -> one token after ~17ms.
        assert!(bucket.try_acquire(start + Duration::from_millis(20)));
        assert!(!bucket.try_acquire(start + Duration::from_millis(20)));
    }

    #[test]
    fn token_bucket_caps_at_burst_after_idle() {
        let start = Instant::now();
        let mut bucket = TokenBucket::new(60.0, 3.0);
        let later = start + Duration::from_secs(10);
        for _ in 0..3 {
            assert!(bucket.try_acquire(later));
        }
        assert!(!bucket.try_acquire(later), "refill must clamp to burst");
    }

    #[test]
    fn client_ip_trusts_forwarded_header_only_behind_a_proxy() {
        use axum::http::HeaderMap;

        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "203.0.113.7, 10.0.0.1".parse().unwrap());
        let peer = Some("127.0.0.1:5000".parse().unwrap());

        assert_eq!(
            client_ip(&headers, peer, false),
            "127.0.0.1",
            "untrusted header must be ignored"
        );
        assert_eq!(client_ip(&headers, peer, true), "203.0.113.7");
        assert_eq!(client_ip(&HeaderMap::new(), peer, true), "127.0.0.1");
        assert_eq!(client_ip(&HeaderMap::new(), None, false), "unknown");
    }

    #[tokio::test]
    async fn fixed_window_limiter_blocks_the_eleventh_hit() {
        let Ok(client) = redis::Client::open(
            std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6379".into()),
        ) else {
            eprintln!("skipping: Redis unavailable");
            return;
        };
        let Ok(redis) = redis::aio::ConnectionManager::new(client).await else {
            eprintln!("skipping: Redis unavailable");
            return;
        };
        let mut limiter = RateLimiter::new(redis);
        let key = format!("test:{}", uuid::Uuid::new_v4());

        for hit in 1..=10 {
            assert!(
                limiter.hit(&key, 10, 60).await.unwrap(),
                "hit {hit} allowed"
            );
        }
        assert!(
            !limiter.hit(&key, 10, 60).await.unwrap(),
            "the 11th hit is blocked"
        );
    }
}
