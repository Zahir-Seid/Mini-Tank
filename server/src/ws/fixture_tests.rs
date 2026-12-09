//! The server decodes the same golden fixtures as `core`, and its wire
//! encoder reproduces them byte-for-byte at the JSON value level.

use std::fs;
use std::path::PathBuf;

use minitank_core::protocol::messages::{InboundEnvelope, ServerMessage};

fn fixtures() -> Vec<(String, serde_json::Value)> {
    // server/ and core/ are siblings in the workspace.
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../core/tests/fixtures");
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
fn server_decodes_and_reencodes_the_shared_fixtures() {
    for (name, value) in fixtures() {
        if name.starts_with("client_") {
            serde_json::from_value::<InboundEnvelope>(value)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
        } else {
            let message: ServerMessage = serde_json::from_value(value.clone())
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            let encoded: serde_json::Value =
                serde_json::from_str(&message.to_json()).expect("to_json is JSON");
            assert_eq!(encoded, value, "{name} re-encoded differently");
        }
    }
}
