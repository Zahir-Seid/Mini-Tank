use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    // Auth errors
    #[error("Invalid credentials")]
    InvalidCredentials,

    #[error("Token expired")]
    TokenExpired,

    #[error("Invalid token")]
    InvalidToken,

    #[error("Unauthorized")]
    Unauthorized,

    // Room errors
    #[error("Room not found: {0}")]
    RoomNotFound(String),

    #[error("Room is full")]
    RoomFull,

    #[error("Room already exists")]
    RoomAlreadyExists,

    // Matchmaking errors
    #[error("Already in queue")]
    AlreadyInQueue,

    #[error("Not in queue")]
    NotInQueue,

    // Player errors
    #[error("Player not found: {0}")]
    PlayerNotFound(String),

    #[error("Player already in room")]
    PlayerAlreadyInRoom,

    // Game errors
    #[error("Invalid game mode")]
    InvalidGameMode,

    #[error("Invalid map for this mode")]
    InvalidMap,

    #[error("Invalid username: 3-20 characters, letters, digits, '_' or '-'")]
    InvalidUsername,

    #[error("Too many requests")]
    RateLimited,

    #[error("Server is at capacity, try again later")]
    ServerBusy,

    #[error("Game already started")]
    GameAlreadyStarted,

    // Infrastructure errors
    #[error("Redis error: {0}")]
    Redis(#[from] redis::RedisError),

    #[error("Internal server error")]
    Internal(#[from] anyhow::Error),

    #[error("Serialization error: {0}")]
    Serialization(#[from] serde_json::Error),
}

// The JSON shape we send back on errors
#[derive(Serialize)]
struct ErrorResponse {
    error: String,
    code: u16,
}

// Convert AppError into an Axum HTTP response automatically
impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = match &self {
            AppError::InvalidCredentials => StatusCode::UNAUTHORIZED,
            AppError::TokenExpired => StatusCode::UNAUTHORIZED,
            AppError::InvalidToken => StatusCode::UNAUTHORIZED,
            AppError::Unauthorized => StatusCode::FORBIDDEN,

            AppError::RoomNotFound(_) => StatusCode::NOT_FOUND,
            AppError::RoomFull => StatusCode::CONFLICT,
            AppError::RoomAlreadyExists => StatusCode::CONFLICT,

            AppError::AlreadyInQueue => StatusCode::CONFLICT,
            AppError::NotInQueue => StatusCode::BAD_REQUEST,

            AppError::PlayerNotFound(_) => StatusCode::NOT_FOUND,
            AppError::PlayerAlreadyInRoom => StatusCode::CONFLICT,

            AppError::InvalidGameMode => StatusCode::BAD_REQUEST,
            AppError::InvalidMap => StatusCode::BAD_REQUEST,
            AppError::InvalidUsername => StatusCode::BAD_REQUEST,
            AppError::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            AppError::ServerBusy => StatusCode::SERVICE_UNAVAILABLE,
            AppError::GameAlreadyStarted => StatusCode::CONFLICT,

            AppError::Redis(_) => StatusCode::SERVICE_UNAVAILABLE,
            AppError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
            AppError::Serialization(_) => StatusCode::BAD_REQUEST,
        };

        let body = Json(ErrorResponse {
            error: self.to_string(),
            code: status.as_u16(),
        });

        (status, body).into_response()
    }
}

// Handy type alias — handlers return this
pub type AppResult<T> = Result<T, AppError>;
