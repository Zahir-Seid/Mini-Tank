//! Room-level measurements and regressions.

use std::time::Duration;

use uuid::Uuid;

use crate::matchmaking::service;
use crate::test_support::test_state;

/// Bandwidth worst case: a full ctf_3v3 room (6 tanks, flags, power-ups)
/// must stay inside the SDD's 100 KB/s downstream budget at 30 Hz.
#[tokio::test]
async fn ctf_3v3_snapshot_bandwidth_stays_within_budget() {
    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };

    let host = Uuid::new_v4();
    let (room_id, _code) = service::create_private_room(&state, host, "host", "ctf_3v3", 5)
        .await
        .expect("private room created");
    let handle = state.room_manager.get(room_id).await.expect("room handle");
    // Subscribe before starting so the first snapshot is not missed.
    let mut snapshots = handle.subscribe();
    handle
        .start_room(host)
        .await
        .expect("host starts with bots");

    let mut sizes = Vec::new();
    let mut in_progress = 0;
    while sizes.len() < 400 {
        let json = match tokio::time::timeout(Duration::from_secs(2), snapshots.recv()).await {
            Ok(Ok(json)) => json,
            _ => break,
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&json) else {
            continue;
        };
        if value.get("type").and_then(|t| t.as_str()) != Some("snapshot") {
            continue;
        }
        let phase = value
            .pointer("/snapshot/phase")
            .cloned()
            .unwrap_or_default();
        sizes.push(json.len());
        if phase == serde_json::json!("in_progress") {
            in_progress += 1;
            if in_progress >= 60 {
                break;
            }
        }
    }

    let max = sizes.iter().max().copied().unwrap_or(0);
    let avg = sizes.iter().sum::<usize>() / sizes.len().max(1);
    let per_sec = avg * state.config.tick_rate_hz as usize;
    println!(
        "ctf_3v3 snapshots: n={} max={} B avg={} B ~{} B/s (budget 100000)",
        sizes.len(),
        max,
        avg,
        per_sec
    );

    let _ = handle.shutdown().await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    assert!(in_progress >= 60, "room never reached in_progress");
    assert!(
        per_sec <= 100_000,
        "downstream bandwidth over the SDD budget: {per_sec} B/s"
    );
}
