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
    /// Countdown before each round starts, in seconds.
    pub countdown_secs: u64,
    /// Per-mode room sizes. `MAX_PLAYERS_PER_ROOM` is no longer global.
    pub max_players_classic_2: usize,
    pub max_players_classic_3: usize,
    pub max_players_classic_4: usize,
    pub max_players_ctf_2v2: usize,
    pub max_players_ctf_3v3: usize,
    pub reconnect_window_secs: u64,
    pub matchmaking_timeout_secs: u64,
    /// Trust `X-Forwarded-For` for the client IP (only behind our own proxy).
    pub trusted_proxy: bool,
    /// Hard cap on live rooms; new rooms are refused past it.
    pub max_rooms: usize,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        dotenvy::dotenv().ok();

        Ok(Self {
            host: env::var("HOST").unwrap_or_else(|_| "127.0.0.1".to_string()),
            port: env::var("PORT")
                .unwrap_or_else(|_| "3000".to_string())
                .parse()?,
            jwt_secret: env::var("JWT_SECRET").expect("JWT_SECRET must be set"),
            jwt_expiry_hours: env::var("JWT_EXPIRY_HOURS")
                .unwrap_or_else(|_| "24".to_string())
                .parse()?,
            redis_url: env::var("REDIS_URL")
                .unwrap_or_else(|_| "redis://127.0.0.1:6379".to_string()),
            tick_rate_hz: env::var("TICK_RATE_HZ")
                .unwrap_or_else(|_| "30".to_string())
                .parse()?,
            countdown_secs: env::var("COUNTDOWN_SECS")
                .unwrap_or_else(|_| "5".to_string())
                .parse()?,
            max_players_classic_2: parse_usize("MAX_PLAYERS_CLASSIC_2", 2)?,
            max_players_classic_3: parse_usize("MAX_PLAYERS_CLASSIC_3", 3)?,
            max_players_classic_4: parse_usize("MAX_PLAYERS_CLASSIC_4", 4)?,
            max_players_ctf_2v2: parse_usize("MAX_PLAYERS_CTF_2V2", 4)?,
            max_players_ctf_3v3: parse_usize("MAX_PLAYERS_CTF_3V3", 6)?,
            reconnect_window_secs: env::var("RECONNECT_WINDOW_SECS")
                .unwrap_or_else(|_| "5".to_string())
                .parse()?,
            matchmaking_timeout_secs: env::var("MATCHMAKING_TIMEOUT_SECS")
                .unwrap_or_else(|_| "30".to_string())
                .parse()?,
            trusted_proxy: env::var("TRUSTED_PROXY")
                .map(|value| matches!(value.as_str(), "1" | "true" | "yes"))
                .unwrap_or(false),
            max_rooms: parse_usize("MAX_ROOMS", 1000)?,
        })
    }

    /// Tick interval in milliseconds (33ms at 30Hz)
    pub fn tick_interval_ms(&self) -> u64 {
        1000 / self.tick_rate_hz
    }

    pub fn max_players_for(&self, mode: &str) -> Option<usize> {
        match mode {
            "classic_2" => Some(self.max_players_classic_2),
            "classic_3" => Some(self.max_players_classic_3),
            "classic_4" => Some(self.max_players_classic_4),
            "ctf_2v2" => Some(self.max_players_ctf_2v2),
            "ctf_3v3" => Some(self.max_players_ctf_3v3),
            _ => None,
        }
    }
}

fn parse_usize(key: &str, default: usize) -> Result<usize> {
    match env::var(key) {
        Ok(value) => Ok(value.parse()?),
        Err(_) => Ok(default),
    }
}
