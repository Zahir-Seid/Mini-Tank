//! Golden protocol fixtures: every client and server message type has one
//! JSON example, and each is deserialized and round-tripped through the core
//! types. The server test suite reads the same files.

use std::fs;
use std::path::PathBuf;

use minitank_core::protocol::messages::{InboundEnvelope, ServerMessage};

fn fixtures() -> Vec<(String, serde_json::Value)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut out = Vec::new();
    for entry in fs::read_dir(&dir).expect("fixtures directory") {
        let path = entry.expect("fixture entry").path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let name = path
            .file_name()
            .expect("fixture name")
            .to_string_lossy()
            .into_owned();
        let text = fs::read_to_string(&path).expect("fixture readable");
        let value: serde_json::Value = serde_json::from_str(&text).expect("fixture is JSON");
        out.push((name, value));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(!out.is_empty(), "no fixtures found");
    out
}

#[test]
fn client_fixtures_round_trip() {
    let mut count = 0;
    for (name, value) in fixtures() {
        if !name.starts_with("client_") {
            continue;
        }
        let envelope: InboundEnvelope =
            serde_json::from_value(value.clone()).unwrap_or_else(|error| panic!("{name}: {error}"));
        // Compare through the string encoder: `to_value` widens f32 to f64.
        let text = serde_json::to_string(&envelope).expect("serialize");
        let encoded: serde_json::Value = serde_json::from_str(&text).expect("re-parse");
        assert_eq!(encoded, value, "{name} did not round-trip");
        count += 1;
    }
    assert_eq!(count, 10, "one fixture per client message type");
}

#[test]
fn server_fixtures_round_trip() {
    let mut count = 0;
    for (name, value) in fixtures() {
        if name.starts_with("client_") {
            continue;
        }
        let message: ServerMessage =
            serde_json::from_value(value.clone()).unwrap_or_else(|error| panic!("{name}: {error}"));
        // Compare through the string encoder: `to_value` widens f32 to f64.
        let text = serde_json::to_string(&message).expect("serialize");
        let encoded: serde_json::Value = serde_json::from_str(&text).expect("re-parse");
        assert_eq!(encoded, value, "{name} did not round-trip");
        count += 1;
    }
    assert!(
        count >= 12,
        "one fixture per server message type, got {count}"
    );
}
