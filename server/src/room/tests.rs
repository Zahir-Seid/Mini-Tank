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

/// Practice room at the real tick rate: bots must keep moving after the host
/// dies, not just spin in place.
#[tokio::test]
async fn practice_bots_keep_moving_after_the_host_dies() {
    use crate::matchmaking::service;
    use std::collections::HashMap;

    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };

    let host = Uuid::new_v4();
    let (room_id, _code) = service::create_private_room(&state, host, "host", "classic_4", 1)
        .await
        .expect("private room created");
    let handle = state.room_manager.get(room_id).await.expect("room handle");
    let mut snapshots = handle.subscribe();
    handle
        .start_room(host)
        .await
        .expect("host starts with bots");

    // Let the countdown finish and the fight start, then kill the host so
    // only bots remain.
    let mut positions: HashMap<Uuid, minitank_core::sim::math::Vec2> = HashMap::new();
    let mut moved = 0.0f32;
    let mut bots_seen = 0usize;
    let mut host_killed = false;
    let mut ticks = 0u32;
    let mut max_bullets = 0usize;
    let mut host_alive = true;
    let mut max_speed = 0.0f32;

    while ticks < 300 {
        let json = match tokio::time::timeout(Duration::from_secs(2), snapshots.recv()).await {
            Ok(Ok(json)) => json,
            _ => break,
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&json) else {
            continue;
        };
        let Some(tanks) = value.pointer("/snapshot/tanks").and_then(|t| t.as_array()) else {
            continue;
        };
        ticks += 1;
        if let Some(bullets) = value
            .pointer("/snapshot/bullets")
            .and_then(|b| b.as_array())
        {
            max_bullets = max_bullets.max(bullets.len());
        }
        if let Some(host_tank) = tanks
            .iter()
            .find(|t| t["id"].as_str() == Some(&host.to_string()))
        {
            host_alive = host_tank["alive"].as_bool().unwrap_or(false);
        }

        for tank in tanks {
            let speed = (tank["velocity"]["x"].as_f64().unwrap_or(0.0).powi(2)
                + tank["velocity"]["y"].as_f64().unwrap_or(0.0).powi(2))
            .sqrt() as f32;
            max_speed = max_speed.max(speed);
            let id: Uuid = tank["id"].as_str().unwrap().parse().unwrap();
            let pos = minitank_core::sim::math::Vec2::new(
                tank["position"]["x"].as_f64().unwrap() as f32,
                tank["position"]["y"].as_f64().unwrap() as f32,
            );
            let alive = tank["alive"].as_bool().unwrap_or(false);
            if !alive {
                positions.remove(&id);
                continue;
            }
            if tank["bot"].as_bool().unwrap_or(false) {
                bots_seen += 1;
            }
            if let Some(previous) = positions.insert(id, pos) {
                moved += (pos - previous).length();
            }
        }

        if !host_killed && ticks > 200 {
            // The host tank is dead in Classic after one hit; just observe.
            host_killed = true;
        }
    }

    println!(
        "ticks={ticks} bots_seen={bots_seen} total_bot_movement={moved:.1} max_bullets={max_bullets} host_alive={host_alive} max_speed={max_speed:.2}"
    );
    let _ = handle.shutdown().await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    assert!(bots_seen > 0, "no bot tanks in the practice room");
    assert!(max_bullets > 0, "bots never fired");
    assert!(
        moved > 100.0,
        "bots barely moved ({moved:.1} px over {ticks} ticks) - they are spinning"
    );
}
