use axum::{Json, extract::State};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::error::{AppError, AppResult};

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
    Json(body): Json<RegisterRequest>,
) -> AppResult<Json<AuthResponse>> {
    // Phase 1: no DB — generate a UUID per username deterministically for dev
    // Real implementation will check DB for existing username
    if body.username.trim().is_empty() || body.password.trim().is_empty() {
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
    Json(body): Json<LoginRequest>,
) -> AppResult<Json<AuthResponse>> {
    // Phase 1: no DB — accept any non-empty credentials, return JWT
    // Real implementation will verify password hash from DB
    if body.username.trim().is_empty() || body.password.trim().is_empty() {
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
