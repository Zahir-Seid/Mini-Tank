//! Persistent storage through Ply (file on desktop, browser storage on web).
//!
//! Only the session (access + refresh token, as one JSON blob) is persisted. A
//! failed storage backend degrades to "no saved session": the app falls back
//! to the Login screen.

use ply_engine::storage::Storage;

const SESSION_KEY: &str = "session.jwt";
const SETTINGS_KEY: &str = "settings.json";

pub struct PlatformStorage {
    storage: Storage,
}

impl PlatformStorage {
    /// Open the app's storage root. Errors are returned so the caller can
    /// fall back to an in-memory/no-session mode.
    pub async fn open() -> Result<Self, String> {
        Storage::new("minitank")
            .await
            .map(|storage| Self { storage })
    }

    pub async fn load_token(&self) -> Option<String> {
        match self.storage.load_string(SESSION_KEY).await {
            Ok(Some(token)) if !token.is_empty() => Some(token),
            Ok(_) => None,
            Err(error) => {
                eprintln!("storage: could not read the session token: {error}");
                None
            }
        }
    }

    pub async fn load_settings(&self) -> Option<String> {
        self.storage.load_string(SETTINGS_KEY).await.ok().flatten()
    }

    pub async fn save_settings(&self, json: &str) -> Result<(), String> {
        self.storage.save_string(SETTINGS_KEY, json).await
    }

    pub async fn save_token(&self, token: Option<&str>) -> Result<(), String> {
        match token {
            Some(token) => self.storage.save_string(SESSION_KEY, token).await,
            None => {
                // Removing a missing key is not an error.
                let _ = self.storage.remove(SESSION_KEY).await;
                Ok(())
            }
        }
    }
}
