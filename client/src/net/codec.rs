//! Wire codec: JSON <-> `minitank-core` protocol types.
//!
//! There are no duplicated protocol DTOs here: client messages are wrapped in
//! the v2 envelope and server messages are decoded straight into the core
//! `ServerMessage` enum.

use minitank_core::protocol::messages::{ClientMessage, PROTOCOL_VERSION, ServerMessage};
use uuid::Uuid;

#[derive(serde::Serialize)]
struct Envelope<'a> {
    v: u8,
    #[serde(flatten)]
    payload: &'a ClientMessage,
}

/// Encode a client message with its protocol version.
pub fn encode_client(message: &ClientMessage) -> String {
    serde_json::to_string(&Envelope {
        v: PROTOCOL_VERSION,
        payload: message,
    })
    .expect("client messages always serialize")
}

/// Decode a server message. Unknown `type` values are ignored (forward
/// compatibility), malformed messages are reported as `None`.
pub fn decode_server(text: &str) -> Option<ServerMessage> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    match serde_json::from_value::<ServerMessage>(value) {
        Ok(message) => Some(message),
        Err(error) if error.to_string().starts_with("unknown variant") => None,
        Err(error) => {
            eprintln!("ignoring malformed server message: {error}");
            None
        }
    }
}

/// `POST /auth/register` and `POST /auth/login` response.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct AuthResponse {
    pub access_token: String,
    pub refresh_token: String,
    pub player_id: Uuid,
    pub username: String,
}

/// `POST /auth/refresh` response.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct TokenPair {
    pub access_token: String,
    pub refresh_token: String,
}

/// `POST /auth/ws-ticket` response.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct WsTicket {
    pub ticket: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_messages_carry_the_envelope() {
        let json = encode_client(&ClientMessage::Input {
            button: true,
            press_seq: 4,
        });
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["v"], 2);
        assert_eq!(value["type"], "input");
        assert_eq!(value["press_seq"], 4);
    }

    #[test]
    fn unknown_server_types_are_ignored() {
        assert!(decode_server(r#"{"type":"future_thing","x":1}"#).is_none());
        assert!(matches!(
            decode_server(r#"{"type":"pong","client_time":1,"server_time":2}"#),
            Some(ServerMessage::Pong { .. })
        ));
    }
}
