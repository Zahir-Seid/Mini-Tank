use anyhow::Result;
use std::env;

#[derive(Debug, Clone)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub jwt_secret: String,
    pub jwt_expiry_hours: u64,
    /// Lifetime of a refresh token (and its rotated descendants).
    pub refresh_token_ttl_days: u64,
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
    /// Browser origins allowed to call the HTTP API. Empty means same-origin.
    pub cors_origins: Vec<String>,
    /// Serve Swagger UI. Defaults to on in debug builds, off in release.
    pub enable_swagger: bool,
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
                .map_err(|_| anyhow::anyhow!("JWT_SECRET must be set"))?,
            jwt_expiry_hours: env::var("JWT_EXPIRY_HOURS")
                .unwrap_or_else(|_| "24".to_string())
                .parse()?,
            refresh_token_ttl_days: env::var("REFRESH_TOKEN_TTL_DAYS")
                .unwrap_or_else(|_| "7".to_string())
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
            trusted_proxy: parse_bool("TRUSTED_PROXY", false),
            max_rooms: parse_usize("MAX_ROOMS", 1000)?,
            cors_origins: env::var("CORS_ORIGINS")
                .map(|value| {
                    value
                        .split(',')
                        .map(str::trim)
                        .filter(|origin| !origin.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            enable_swagger: parse_bool("ENABLE_SWAGGER", cfg!(debug_assertions)),
        })
    }

    /// Reject settings that are unsafe or would break the simulation.
    pub fn validate(&self) -> Result<()> {
        anyhow::ensure!(self.tick_rate_hz >= 1, "TICK_RATE_HZ must be at least 1");

        if jwt_secret_is_weak(&self.jwt_secret) {
            if cfg!(debug_assertions) {
                tracing::warn!("JWT_SECRET is weak; set a 32+ character secret before deploying");
            } else {
                anyhow::bail!(
                    "JWT_SECRET must be at least 32 characters and must not be the example value"
                );
            }
        }
        Ok(())
    }

    /// Tick interval in milliseconds (33ms at 30Hz)
    pub fn tick_interval_ms(&self) -> u64 {
        1000 / self.tick_rate_hz.max(1)
    }

    /// Refresh-token lifetime in seconds.
    pub fn refresh_token_ttl_secs(&self) -> u64 {
        self.refresh_token_ttl_days * 24 * 3600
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

fn parse_bool(key: &str, default: bool) -> bool {
    match env::var(key) {
        Ok(value) => matches!(
            value.to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ),
        Err(_) => default,
    }
}

/// A secret that release builds must refuse: too short or the shipped example.
fn jwt_secret_is_weak(secret: &str) -> bool {
    secret.len() < 32 || secret == "change_this_in_production"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config {
            host: "127.0.0.1".into(),
            port: 3000,
            jwt_secret: "x".repeat(32),
            jwt_expiry_hours: 24,
            refresh_token_ttl_days: 7,
            redis_url: "redis://127.0.0.1:6379".into(),
            tick_rate_hz: 30,
            countdown_secs: 5,
            max_players_classic_2: 2,
            max_players_classic_3: 3,
            max_players_classic_4: 4,
            max_players_ctf_2v2: 4,
            max_players_ctf_3v3: 6,
            reconnect_window_secs: 5,
            matchmaking_timeout_secs: 30,
            trusted_proxy: false,
            max_rooms: 1000,
            cors_origins: Vec::new(),
            enable_swagger: false,
        }
    }

    #[test]
    fn valid_config_passes() {
        assert!(config().validate().is_ok());
    }

    #[test]
    fn tick_rate_zero_is_rejected() {
        let mut config = config();
        config.tick_rate_hz = 0;
        assert!(config.validate().is_err());
        assert_eq!(config.tick_interval_ms(), 1000, "must not divide by zero");
    }

    #[test]
    fn release_rejects_weak_or_example_jwt_secrets() {
        assert!(jwt_secret_is_weak("change_this_in_production"));
        assert!(jwt_secret_is_weak("short"));
        assert!(!jwt_secret_is_weak(&"x".repeat(32)));
    }
}
