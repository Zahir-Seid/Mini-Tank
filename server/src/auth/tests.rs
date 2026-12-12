//! Auth integration tests. The WS ticket test uses the real Redis from
//! `REDIS_URL` and is skipped when it is unreachable, like the matchmaking
//! integration test.

use axum::Extension;
use axum::extract::State;
use uuid::Uuid;

use crate::auth::handlers::{redeem_ws_ticket, ws_ticket, ws_ticket_key};
use crate::auth::jwt::Claims;
use crate::test_support::test_state;

#[tokio::test]
async fn ws_ticket_is_single_use_and_short_lived() {
    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };

    let player_id = Uuid::new_v4();
    let claims = Claims {
        sub: player_id.to_string(),
        username: "ticket-user".to_string(),
        iat: 0,
        exp: u64::MAX,
    };

    let axum::Json(response) = ws_ticket(State(state.clone()), Extension(claims))
        .await
        .expect("ticket minted");
    assert_eq!(response.expires_in, 30);

    let mut redis = state.redis.clone();
    let ttl: i64 = redis::cmd("TTL")
        .arg(ws_ticket_key(&response.ticket))
        .query_async(&mut redis)
        .await
        .expect("ttl readable");
    assert!((0..=30).contains(&ttl), "ticket ttl was {ttl}");

    let first = redeem_ws_ticket(&mut redis, &response.ticket)
        .await
        .expect("first redeem succeeds");
    assert_eq!(first.player_id, player_id);
    assert_eq!(first.username, "ticket-user");

    assert!(
        redeem_ws_ticket(&mut redis, &response.ticket)
            .await
            .is_none(),
        "a ticket must only be usable once"
    );
}

#[tokio::test]
async fn refresh_tokens_rotate_and_reuse_revokes_the_family() {
    use crate::auth::refresh::{self, Rotated};

    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };
    let mut redis = state.redis.clone();
    let player_id = Uuid::new_v4();

    let first = refresh::issue(&mut redis, player_id, "alice", 60)
        .await
        .expect("first token issued");

    let Rotated::Ok {
        session,
        token: second,
    } = refresh::rotate(&mut redis, &first, 60)
        .await
        .expect("rotate")
    else {
        panic!("a live token must rotate");
    };
    assert_eq!(session.player_id, player_id);
    assert_eq!(session.username, "alice");

    // Presenting the already-rotated token is reuse: the family is revoked.
    assert!(matches!(
        refresh::rotate(&mut redis, &first, 60)
            .await
            .expect("reuse"),
        Rotated::Reused
    ));
    assert!(
        matches!(
            refresh::rotate(&mut redis, &second, 60)
                .await
                .expect("after reuse"),
            Rotated::Invalid
        ),
        "the rotated descendant must die with its family"
    );

    // Logout revokes the live token too.
    let third = refresh::issue(&mut redis, player_id, "alice", 60)
        .await
        .expect("third token issued");
    refresh::revoke(&mut redis, &third).await.expect("revoked");
    assert!(matches!(
        refresh::rotate(&mut redis, &third, 60)
            .await
            .expect("after logout"),
        Rotated::Invalid
    ));
    // Logging out twice is a no-op, not an error.
    refresh::revoke(&mut redis, &third)
        .await
        .expect("idempotent");
}

#[test]
fn usernames_are_bounded_and_charset_limited() {
    use crate::auth::handlers::validate_username;

    for valid in ["abc", "Player_1", "a-b-c", &"x".repeat(20)] {
        assert!(validate_username(valid), "{valid:?} should be valid");
    }
    for invalid in [
        "",
        "ab",
        &"x".repeat(21),
        "space name",
        "héllo",
        "semi;colon",
    ] {
        assert!(!validate_username(invalid), "{invalid:?} should be invalid");
    }
}

#[tokio::test]
async fn auth_body_limit_rejects_oversize_payloads() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::Service;

    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };
    let mut app = crate::build_router(state);

    // The auth router caps bodies at 16 KiB.
    let username = "x".repeat(20 * 1024);
    let body = format!(r#"{{"username":"{username}","password":"x"}}"#);
    let request = Request::builder()
        .method("POST")
        .uri("/auth/register")
        .header("content-type", "application/json")
        .body(Body::from(body))
        .expect("request");

    let response = app.call(request).await.expect("response");
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn missing_bearer_token_is_unauthorized() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::Service;

    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };
    let mut app = crate::build_router(state);

    let request = Request::builder()
        .method("POST")
        .uri("/matchmaking/join")
        .header("content-type", "application/json")
        .body(Body::from(r#"{"mode":"classic_2"}"#))
        .expect("request");

    let response = app.call(request).await.expect("response");
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}
