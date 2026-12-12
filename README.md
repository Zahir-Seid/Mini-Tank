# Mini-Tank

MiniTank Arena backend: a deterministic tank simulation in Rust, served over
HTTP + WebSocket with Redis-backed matchmaking.

## Requirements

- Rust (edition 2024 toolchain; pinned in `rust-toolchain.toml`)
- Redis 7 (or use `docker compose`)
- Optional: Docker + Docker Compose
- Linux only: `libasound2-dev` + `pkg-config` to build the client's audio

## Run locally

```bash
# 1. Start Redis
docker compose up -d redis

# 2. Configure
cp .env.example .env
# edit JWT_SECRET, REDIS_URL, etc.

# 3. Run the server
cargo run -p mini-Tank
```

The server listens on `http://127.0.0.1:3000`:

- WebSocket: `ws://127.0.0.1:3000/ws?ticket=<one-time ticket>` (mint it via `POST /auth/ws-ticket`)
- Swagger UI: `http://127.0.0.1:3000/swagger-ui` (only when `ENABLE_SWAGGER=true`)
- OpenAPI JSON: `http://127.0.0.1:3000/api-docs/openapi.json`

## Docker

```bash
# Both secrets are required; compose refuses to start without them.
export JWT_SECRET=$(openssl rand -hex 32)
export REDIS_PASSWORD=$(openssl rand -hex 32)

docker compose up --build
```

This starts a password-protected Redis that is **not** published to the host,
and the app on port 3000. The image runs as an unprivileged user.

## Security and deployment

The server is locked down by default:

- `JWT_SECRET` is required. Release builds refuse to start unless it is at
  least 32 characters and different from the `.env.example` value.
- Access tokens are short-lived JWTs; refresh tokens rotate on use and are
  stored hashed in Redis (`REFRESH_TOKEN_TTL_DAYS`, default 7). Reusing a
  rotated token revokes its whole family.
- Redis should run with `requirepass` and must not be exposed publicly. Set
  `REDIS_URL=redis://:<password>@host:6379`.
- CORS is an allowlist. `CORS_ORIGINS=https://a.example,https://b.example`
  enables those origins; leave it empty for same-origin only.
- Swagger UI is off in release builds. Set `ENABLE_SWAGGER=true` to expose it.
- `TRUSTED_PROXY=true` makes the server read the client IP from
  `X-Forwarded-For`; only enable it behind your own reverse proxy.
- Requests without a bearer token return `401`; WebSocket upgrades without a
  ticket return `401`.
- Client-facing errors are generic; infrastructure details are logged
  server-side.
- Abuse limits (per connection and per IP/player) and the `MAX_ROOMS` cap are
  documented in [docs/protocol.md](docs/protocol.md).

Dependency advisories are checked in CI with `cargo audit`
(`.github/workflows/ci.yml`). The only ignores are the `zip` advisories pulled
in as a build-time dependency of `utoipa-swagger-ui` to unpack vendored Swagger
UI assets; no `zip` code ships in the server binary.

## Get a token

```bash
curl -s -X POST http://127.0.0.1:3000/auth/register \
  -H 'content-type: application/json' \
  -d '{"username":"alice","password":"secret"}'
```

Phase 1 identity is derived deterministically from the username (no database
yet), so logging in again with the same username returns the same player id.

## Play

- HTTP matchmaking: `POST /matchmaking/join` with `{"mode":"classic_2"}`, then
  connect to `/ws?ticket=...` and send `{"v":2,"type":"join_room","room_id":"..."}`
  when you receive `match_found`.
- Private rooms: `POST /matchmaking/private` with `{"mode":"ctf_2v2","map_id":4}`,
  then share the invite code and `POST /matchmaking/private/join`.
- Everything can also be done over the WebSocket alone (`matchmaking_join`,
  `create_private_room`, `join_private_room`, ...).

See [docs/protocol.md](docs/protocol.md) for every message and field.

## Modes

`classic_2`, `classic_3`, `classic_4`, `ctf_2v2`, `ctf_3v3`. Room capacity is
configured per mode (`MAX_PLAYERS_*`). Underfilled queues start with bots after
`MATCHMAKING_TIMEOUT_SECS`.

## Development

The repo is a Cargo workspace: `core` (shared simulation + protocol),
`server` (Axum backend) and `client` (Ply frontend).

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt
```

`cargo test` includes a WebSocket/matchmaking integration test that uses the
Redis at `REDIS_URL`; it is skipped automatically when Redis is unreachable.
Map previews can be eyeballed with:

```bash
cargo test map_previews_print -- --nocapture
```

An end-to-end WebSocket script (no npm dependencies) is in
`scripts/e2e_ws.mjs`; see the header of that file for usage.

## Layout

```
core/             shared crate: no I/O, no clock, no async runtime
  src/sim/        deterministic simulation (state, step, collision, map, tuning, rng)
  src/protocol/   wire DTOs and client/server message types
  tests/fixtures/ golden JSON for every protocol message
server/           Axum backend (depends on core)
  src/room/         per-room actor, commands, handle, manager
  src/matchmaking/  Redis queue, modes, shared service, HTTP handlers
  src/ws/           WebSocket gateway, router, connection registry
  src/auth/         JWT + middleware
client/           Ply frontend (M0 spike: NetClient + debug overlay)
docs/protocol.md  wire protocol (client contract)
```
