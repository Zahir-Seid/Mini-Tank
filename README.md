# Mini-Tank

MiniTank Arena backend: a deterministic tank simulation in Rust, served over
HTTP + WebSocket with Redis-backed matchmaking.

## Requirements

- Rust (edition 2024 toolchain)
- Redis 7 (or use `docker compose`)
- Optional: Docker + Docker Compose

## Run locally

```bash
# 1. Start Redis
docker compose up -d redis

# 2. Configure
cp .env.example .env
# edit JWT_SECRET, REDIS_URL, etc.

# 3. Run the server
cargo run
```

The server listens on `http://127.0.0.1:3000`:

- WebSocket: `ws://127.0.0.1:3000/ws?ticket=<one-time ticket>` (mint it via `POST /auth/ws-ticket`)
- Swagger UI: `http://127.0.0.1:3000/swagger-ui`
- OpenAPI JSON: `http://127.0.0.1:3000/api-docs/openapi.json`

## Docker

```bash
docker compose up --build
```

This starts Redis and the app on port 3000. Set `JWT_SECRET` in the
environment (or a `.env` next to `docker-compose.yml`).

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

```bash
cargo test
cargo clippy --all-targets -- -D warnings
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
src/
  game/         deterministic simulation (no I/O, no wall clock)
  room/         per-room actor, commands, handle, manager
  matchmaking/  Redis queue, modes, shared service, HTTP handlers
  ws/           WebSocket gateway, protocol messages, router, connection registry
  auth/         JWT + middleware
docs/protocol.md  wire protocol (client contract)
```
