use std::net::SocketAddr;

use axum::{Extension, Json, extract::State, http::HeaderMap};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::auth::jwt::Claims;
use crate::error::{AppError, AppResult};
use crate::limits::{ClientAddr, RateLimiter, client_ip};

// -------------------------------------------------------
// Request / Response types
// -------------------------------------------------------

#[derive(Debug, Deserialize, ToSchema)]
pub struct RegisterRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AuthResponse {
    pub token: String,
    pub player_id: Uuid,
    pub username: String,
}

// -------------------------------------------------------
// Handlers
// -------------------------------------------------------

/// Usernames are 3-20 characters: ASCII letters, digits, `_` and `-`.
pub fn validate_username(username: &str) -> bool {
    let length = username.chars().count();
    (3..=20).contains(&length)
        && username
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// 10 auth requests per minute per client IP.
async fn enforce_auth_rate_limit(
    state: &AppState,
    headers: &HeaderMap,
    peer: Option<SocketAddr>,
) -> AppResult<()> {
    let ip = client_ip(headers, peer, state.config.trusted_proxy);
    let mut limiter = RateLimiter::new(state.redis.clone());
    if !limiter.hit(&format!("auth:{ip}"), 10, 60).await? {
        return Err(AppError::RateLimited);
    }
    Ok(())
}

/// Phase-1 identity: stable per username until Postgres lands.
///
/// A real deployment must look up the player row by username and reuse its
/// UUID. Until then, both register and login derive the same UUID from the
/// username so a player keeps their id across sessions.
fn dev_player_id(username: &str) -> Uuid {
    fn fnv1a(mut hash: u64, bytes: &[u8]) -> u64 {
        for byte in bytes {
            hash ^= *byte as u64;
            hash = hash.wrapping_mul(0x1000_0000_01b3);
        }
        hash
    }
    let low = fnv1a(0xcbf2_9ce4_8422_2325, username.as_bytes());
    let high = fnv1a(0x8422_2325_cbf2_9ce4, username.as_bytes());
    Uuid::from_u128(((high as u128) << 64) | low as u128)
}

/// Register a new player (dev mode — no DB yet, returns JWT directly)
#[utoipa::path(
    post,
    path = "/auth/register",
    tag = "auth",
    request_body = RegisterRequest,
    responses(
        (status = 200, description = "Registered successfully", body = AuthResponse),
        (status = 409, description = "Username already taken"),
    )
)]
pub async fn register(
    State(state): State<AppState>,
    headers: HeaderMap,
    client: ClientAddr,
    Json(body): Json<RegisterRequest>,
) -> AppResult<Json<AuthResponse>> {
    enforce_auth_rate_limit(&state, &headers, client.0).await?;

    // Phase 1: no DB yet
    // Real implementation will check DB for existing username
    if !validate_username(&body.username) {
        return Err(AppError::InvalidUsername);
    }
    if body.password.trim().is_empty() {
        return Err(AppError::InvalidCredentials);
    }

    let player_id = dev_player_id(&body.username);
    let token = state.jwt.generate(player_id, &body.username)?;

    Ok(Json(AuthResponse {
        token,
        player_id,
        username: body.username,
    }))
}

/// Login with username and password
#[utoipa::path(
    post,
    path = "/auth/login",
    tag = "auth",
    request_body = LoginRequest,
    responses(
        (status = 200, description = "Login successful", body = AuthResponse),
        (status = 401, description = "Invalid credentials"),
    )
)]
pub async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    client: ClientAddr,
    Json(body): Json<LoginRequest>,
) -> AppResult<Json<AuthResponse>> {
    enforce_auth_rate_limit(&state, &headers, client.0).await?;

    // Phase 1: no DB
    // Real implementation will verify password hash from DB
    if !validate_username(&body.username) {
        return Err(AppError::InvalidUsername);
    }
    if body.password.trim().is_empty() {
        return Err(AppError::InvalidCredentials);
    }

    let player_id = dev_player_id(&body.username);
    let token = state.jwt.generate(player_id, &body.username)?;

    Ok(Json(AuthResponse {
        token,
        player_id,
        username: body.username,
    }))
}

// -------------------------------------------------------
// WebSocket ticket
// -------------------------------------------------------

/// Lifetime of a one-time WebSocket ticket.
pub const WS_TICKET_TTL_SECS: u64 = 30;

/// Redis key for a single-use WS ticket.
pub fn ws_ticket_key(ticket: &str) -> String {
    format!("ws:ticket:{ticket}")
}

/// Atomically read and delete a ticket so it can only be redeemed once.
const REDEEM_TICKET_SCRIPT: &str = r#"
local value = redis.call('GET', KEYS[1])
if value then
    redis.call('DEL', KEYS[1])
end
return value
"#;

/// Redeem a WS ticket. Returns `None` if it is unknown, expired or reused.
pub async fn redeem_ws_ticket(
    redis: &mut redis::aio::ConnectionManager,
    ticket: &str,
) -> Option<WsTicketData> {
    let value: Option<String> = redis::cmd("EVAL")
        .arg(REDEEM_TICKET_SCRIPT)
        .arg(1)
        .arg(ws_ticket_key(ticket))
        .query_async(redis)
        .await
        .ok()?;
    serde_json::from_str(&value?).ok()
}

/// Identity stored in the ticket. The ticket replaces the JWT in the WS query
/// string, which would otherwise leak into logs, proxies and browser history.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WsTicketData {
    pub player_id: Uuid,
    pub username: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct WsTicketResponse {
    pub ticket: String,
    /// Seconds until the ticket expires.
    pub expires_in: u64,
}

/// Mint a single-use ticket for the WebSocket upgrade.
#[utoipa::path(
    post,
    path = "/auth/ws-ticket",
    tag = "auth",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Single-use WS ticket", body = WsTicketResponse),
        (status = 401, description = "Missing or invalid token"),
    )
)]
pub async fn ws_ticket(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
) -> AppResult<Json<WsTicketResponse>> {
    let player_id = claims.player_id()?;
    let ticket = Uuid::new_v4().to_string();
    let payload = serde_json::to_string(&WsTicketData {
        player_id,
        username: claims.username.clone(),
    })?;

    let mut redis = state.redis.clone();
    redis::cmd("SET")
        .arg(ws_ticket_key(&ticket))
        .arg(payload)
        .arg("EX")
        .arg(WS_TICKET_TTL_SECS)
        .query_async::<String>(&mut redis)
        .await
        .map_err(AppError::Redis)?;

    Ok(Json(WsTicketResponse {
        ticket,
        expires_in: WS_TICKET_TTL_SECS,
    }))
}
