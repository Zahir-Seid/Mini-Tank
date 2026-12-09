//! Every server message fixture must decode through the client codec.

use minitank_client::net::codec::decode_server;

#[test]
fn every_server_fixture_decodes() {
    let dir = format!("{}/../core/tests/fixtures", env!("CARGO_MANIFEST_DIR"));
    let mut count = 0;
    for entry in std::fs::read_dir(&dir).expect("fixtures directory") {
        let path = entry.expect("entry").path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if !name.starts_with("server_") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("fixture readable");
        assert!(decode_server(&text).is_some(), "{name} did not decode");
        count += 1;
    }
    assert!(
        count >= 12,
        "expected at least one fixture per server message type, got {count}"
    );
}
