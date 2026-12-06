use anyhow::Result;
use std::env;

#[derive(Debug, Clone)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub jwt_secret: String,
    pub jwt_expiry_hours: u64,
    pub redis_url: String,
    pub tick_rate_hz: u64,
    pub max_players_per_room: usize,
    pub reconnect_window_secs: u64,
    pub matchmaking_timeout_secs: u64,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        dotenvy::dotenv().ok();

        Ok(Self {
            host: env::var("HOST").unwrap_or_else(|_| "127.0.0.1".to_string()),
            port: env::var("PORT")
                .unwrap_or_else(|_| "3000".to_string())
                .parse()?,
            jwt_secret: env::var("JWT_SECRET")
                .expect("JWT_SECRET must be set"),
            jwt_expiry_hours: env::var("JWT_EXPIRY_HOURS")
                .unwrap_or_else(|_| "24".to_string())
                .parse()?,
            redis_url: env::var("REDIS_URL")
                .unwrap_or_else(|_| "redis://127.0.0.1:6379".to_string()),
            tick_rate_hz: env::var("TICK_RATE_HZ")
                .unwrap_or_else(|_| "30".to_string())
                .parse()?,
            max_players_per_room: env::var("MAX_PLAYERS_PER_ROOM")
                .unwrap_or_else(|_| "6".to_string())
                .parse()?,
            reconnect_window_secs: env::var("RECONNECT_WINDOW_SECS")
                .unwrap_or_else(|_| "5".to_string())
                .parse()?,
            matchmaking_timeout_secs: env::var("MATCHMAKING_TIMEOUT_SECS")
                .unwrap_or_else(|_| "30".to_string())
                .parse()?,
        })
    }

    /// Tick interval in milliseconds (33ms at 30Hz)
    pub fn tick_interval_ms(&self) -> u64 {
        1000 / self.tick_rate_hz
    }
}