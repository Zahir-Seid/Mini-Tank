# MiniTank Arena — WebSocket Protocol (v2)

This document is the contract between the Rust server and the game client. It
matches the types in `src/ws/messages.rs`, `src/game/snapshot.rs` and the HTTP
handlers in `src/matchmaking/handler.rs`.

- **Transport:** WebSocket at `GET /ws?ticket=<one-time ticket>`. Mint the
  ticket with `POST /auth/ws-ticket` (Bearer JWT). Tickets are single-use and
  expire after 30 seconds; the JWT itself never appears in the WS query string.
- **Encoding:** UTF-8 JSON, one message per WebSocket text frame.
- **Version:** every client message carries `"v": 2`. The server rejects any
  other version with an `error` message and ignores the payload.
- **Identity:** all player identity comes from the JWT that minted the ticket.
  Clients never send `player_id`; the server derives it from the ticket.

## 1. Envelope

All client → server messages are JSON objects with `v` and `type`:

```json
{ "v": 2, "type": "input", "button": true, "press_seq": 4 }
```

All server → client messages are JSON objects with `type` (the server does not
echo `v` except on `room_state` and `snapshot`). Clients must ignore unknown
fields and unknown `type` values.

## 2. Client → server messages

### `join_room`

Attach this WebSocket to an existing room and subscribe to its snapshots. The
server replies with exactly one `room_state`, then a `snapshot` every tick.

```json
{ "v": 2, "type": "join_room", "room_id": "6f9c…" }
```

This only attaches an existing seat (reconnect) or a seat reserved for the
player by matchmaking. New players of a private room must use
`join_private_room` with the invite code; `join_room` alone never seats a
stranger.

The server replies with `room_state` only when the seat was accepted. Errors:

- `409` when `player:{id}:state` points at another live room (leave it first).
- `404` when the room no longer exists.
- `409` when the room is full.
- `403` when there is no seat or reservation for this player.

### `input`

One-button tank control. `press_seq` is monotonic: the client increments it on
every press edge and never reuses a value, including across rounds, rematches
and reconnects. The simulation fires when it sees a value greater than the last
one consumed — even if `button` is `false` (the sequence bump is the press
edge). Holding the button does not change `press_seq`. An input that does not
increase `press_seq` never fires.

```json
{ "v": 2, "type": "input", "button": true, "press_seq": 5 }
```

Inputs are queued per player and applied at the next simulation tick. At most
one pending input per player is kept (latest wins), so send the current state of
the button rather than a stream of stale presses. If no input arrives for 10
ticks, the server clears the held button (the tank stops thrusting).

### `matchmaking_join`

Enqueue for a mode. There is no immediate acknowledgement; when a match is
formed the server pushes `match_found` to every player in the group.

```json
{ "v": 2, "type": "matchmaking_join", "mode": "classic_2" }
```

Valid modes: `classic_2`, `classic_3`, `classic_4`, `ctf_2v2`, `ctf_3v3`.

### `matchmaking_leave`

Remove this player from every mode queue.

```json
{ "v": 2, "type": "matchmaking_leave" }
```

### `create_private_room`

Create a private room. The host is seated immediately. The server replies with
`room_created` containing the invite code, and then attaches the socket and
sends `room_state` (the same sequence a guest gets from `join_private_room`).
Over HTTP there is no socket to attach, so `POST /matchmaking/private` returns
only `{room_id, invite_code}` and the client must connect and send `join_room`.

```json
{ "v": 2, "type": "create_private_room", "mode": "ctf_2v2", "map_id": 4 }
```

The map must exist and match the mode family: maps 1–3 are Classic, maps 4–5
are CTF.

### `leave_room`

Leave the current room. The player's `player:{id}:state` assignment is
released, the tank is handed to a bot, and the room shuts down if no humans
remain. The socket stays open and can join matchmaking again.

```json
{ "v": 2, "type": "leave_room" }
```

### `join_private_room`

Join a private room by invite code. The server seats the player and sends
`room_state` directly (same as `join_room`).

```json
{ "v": 2, "type": "join_private_room", "invite_code": "K7QM2PQB4" }
```

Invite codes are 8 characters from an unambiguous alphabet (`A–Z` without
`I`/`O`, and `2–9`) and expire after one hour. Joining a private room leaves
any matchmaking queue. Failed code attempts are limited to 5 per 10 minutes
per player.

### `rematch`

Vote to restart the match after `match_over`. The match restarts when every
human in the room has voted. A vote outside `match_over` receives an `error`
with code `409`.

```json
{ "v": 2, "type": "rematch" }
```

### `start_room`

Host-only early start for a private room. The host fills every empty seat with a
bot (at least two tanks in total) and starts the countdown. A non-host receives
an `error` with code `403`; a call outside the waiting phase, or a second call,
receives `409`.

```json
{ "v": 2, "type": "start_room" }
```

### `chat_message`

Send a chat message to the current room. Content is truncated to 200 characters.
Only seated players may chat; anyone else receives an `error` with code `409`.

```json
{ "v": 2, "type": "chat_message", "content": "gg" }
```

### `ping`

Measure latency.

```json
{ "v": 2, "type": "ping", "client_time": 1730000000000 }
```

## 3. Server → client messages

### `room_state` (once per attach)

Static data the client needs for the whole match. Sent exactly once after
`join_room` / `join_private_room` / reconnect, before the first snapshot.

```json
{
  "type": "room_state",
  "v": 2,
  "state": {
    "room_id": "…",
    "mode": "classic",
    "map": { "id": 1, "name": "Open Field", "ctf": false, "…": "…" },
    "players": [
      { "id": "…", "username": "alice", "color_slot": 0, "team": null }
    ],
    "tuning": { "tick_rate_hz": 30, "…": "…" }
  }
}
```

`mode` is `"classic"` or `"ctf"`. `team` is `0` (Red), `1` (Blue), or `null`
for Classic. `tuning` is the complete `Tuning` struct; the client must read
gameplay values from here instead of hard-coding them.

### `snapshot` (every tick)

Dynamic data only. It never repeats the map or tuning.

```json
{
  "type": "snapshot",
  "v": 2,
  "snapshot": {
    "tick": 1234,
    "phase": "in_progress",
    "round": 1,
    "tanks": [],
    "bullets": [],
    "powerups": [],
    "flags": [],
    "scores": { "round_wins": [0, 0, 0, 0], "captures": [0, 0], "ctf_ticks": 0 },
    "events": []
  }
}
```

#### `snapshot.tanks[]`

| field | type | notes |
| --- | --- | --- |
| `id` | UUID | player id |
| `color_slot` | u8 | 0–3 |
| `team` | u8? | 0/1 in CTF, `null` in Classic |
| `position` | `{x,y}` | screen coordinates, pixels |
| `rotation_deg` | f32 | 0° = down, positive = clockwise |
| `velocity` | `{x,y}` | pixels per tick |
| `alive` | bool | `false` while dead / waiting to respawn |
| `disconnected` | bool | connection gone, tank still simulated |
| `bot` | bool | driven by the server |
| `shield` / `rapid_fire` / `multi_shot` | bool | active buffs |
| `shield_ticks` / `rapid_ticks` / `multi_ticks` | u32 | remaining ticks for the HUD timers |
| `carrying_flag` | u8? | team of the carried flag |
| `kills` / `deaths` | u32 | lifetime of the match |
| `ack_seq` | u32 | highest `press_seq` the server has consumed for this tank (prediction reconciliation) |

#### `snapshot.bullets[]`

`{ "id": u32, "owner_slot": u8, "position": {x,y}, "velocity": {x,y} }`

#### `snapshot.powerups[]`

`{ "id": u32, "kind": "shield" | "rapid_fire" | "multi_shot", "position": {x,y}, "active": bool }`

#### `snapshot.flags[]`

`{ "team": u8, "status": <FlagStatus>, "position": {x,y} }`

`FlagStatus` is one of:

```json
"at_base"
{ "carried": { "by_player": "…" } }
{ "dropped": { "position": { "x": 1, "y": 2 }, "return_ticks": 240 } }
```

`position` is always the flag's current world position (base, carrier, or drop).

#### `snapshot.scores`

`{ "round_wins": [u32;4], "captures": [Red, Blue], "ctf_ticks": u32 }`

`round_wins` is indexed by colour slot (Classic) and is unused in CTF, where
team results live in `captures`. The array length follows the configured
colour-slot count.

#### `snapshot.events[]`

FX-only events produced by the tick that generated this snapshot. They never
feed back into the simulation.

| `type` | payload |
| --- | --- |
| `tank_destroyed` | `player_id`, `color_slot`, `position`, `killer` (UUID?) |
| `bullet_hit` | `position` |
| `shield_absorbed` | `player_id` |
| `powerup_picked` | `player_id`, `kind` |
| `flag_picked` | `team`, `player_id` |
| `flag_dropped` | `team`, `position` |
| `flag_returned` | `team` |
| `flag_captured` | `team` |
| `round_over` | `winner` |
| `match_over` | `winner` |

`winner` (`RoundWinner`) is serialized as:

```json
{ "player": 2 }   // Classic, color slot
{ "team": 1 }     // CTF
"draw"
```

### `match_found`

Pushed to every queued player when a match is formed.

```json
{ "type": "match_found", "room_id": "…", "countdown_secs": 5 }
```

The client should then open/reuse its WebSocket and send `join_room`. The seat is
reserved for 15 seconds. Unclaimed seats are taken over by bots, and a room where
no human claims a seat shuts down.

### `room_created`

Response to `create_private_room`.

```json
{ "type": "room_created", "room_id": "…", "invite_code": "K7QM2PQB4" }
```

### `chat_message`

```json
{ "type": "chat_message", "player_id": "…", "username": "alice", "content": "gg" }
```

### `player_joined` / `player_left` / `player_reconnect`

```json
{ "type": "player_joined", "player_id": "…", "username": "alice" }
{ "type": "player_left", "player_id": "…" }
{ "type": "player_reconnect", "player_id": "…" }
```

`player_left` means the socket closed. The tank keeps playing for the reconnect
grace window (`RECONNECT_WINDOW_SECS`, default 5 s); after it expires the server
sets `bot = true` and the tank stays in play.

### `pong`

```json
{ "type": "pong", "client_time": 1730000000000, "server_time": 1730000000021 }
```

### `error`

```json
{ "type": "error", "code": 400, "message": "Not in a room" }
```

### `match_over`

Sent as a discrete message at the phase boundary. Round results are only sent
inside `snapshot.events` (`round_over`), not as a separate message.

```json
{ "type": "match_over", "winner": { "team": 0 } }
```

### `game_over`

Sent when the room's broadcast channel closes (room torn down).

```json
{ "type": "game_over", "winner_team": null }
```

## 4. Phases

`snapshot.phase` is one of:

```json
"waiting"
{ "countdown": { "ticks_remaining": 90 } }
"in_progress"
{ "round_over": { "winner": { "player": 0 }, "ticks_remaining": 90 } }
{ "match_over": { "winner": { "team": 1 } } }
```

## 5. HTTP endpoints

All endpoints except `/auth/register`, `/auth/login`, `/auth/refresh`,
`/auth/logout` and `/ws` require `Authorization: Bearer <JWT>`. Player identity
is always taken from the token.

| method | path | body | response |
| --- | --- | --- | --- |
| POST | `/auth/register` | `{username, password}` | `{access_token, refresh_token, expires_in, player_id, username}` |
| POST | `/auth/login` | `{username, password}` | `{access_token, refresh_token, expires_in, player_id, username}` |
| POST | `/auth/refresh` | `{refresh_token}` | `{access_token, refresh_token, expires_in}` |
| POST | `/auth/logout` | `{refresh_token}` | `204` |
| POST | `/auth/ws-ticket` | — (Bearer) | `{ticket, expires_in}` |
| POST | `/matchmaking/join` | `{mode}` | `{queued, mode, match_found}` |
| POST | `/matchmaking/leave` | `{mode}` | `{removed}` |
| POST | `/matchmaking/private` | `{mode, map_id}` | `{room_id, invite_code}` |
| POST | `/matchmaking/private/join` | `{invite_code}` | `{room_id}` |

The HTTP matchmaking endpoints share the same service code as the WebSocket
messages. `/auth/*` is temporary phase-1 identity: the player UUID is derived
deterministically from the username until a database is added.

## 6. Modes, maps, capacity

| mode | family | players | default map |
| --- | --- | --- | --- |
| `classic_2` | Classic | 2 | 1 Open Field |
| `classic_3` | Classic | 3 | 1 Open Field |
| `classic_4` | Classic | 4 | 1 Open Field |
| `ctf_2v2` | CTF | 4 | 4 Twin Bridges |
| `ctf_3v3` | CTF | 6 | 4 Twin Bridges |

Capacity per mode comes from `MAX_PLAYERS_CLASSIC_2`, `MAX_PLAYERS_CLASSIC_3`,
`MAX_PLAYERS_CLASSIC_4`, `MAX_PLAYERS_CTF_2V2`, `MAX_PLAYERS_CTF_3V3`.

Maps:

1. Open Field (Classic)
2. Corridor (Classic)
3. Crossroads (Classic)
4. Twin Bridges (CTF)
5. Fortress (CTF)

If a queue is still underfilled after `MATCHMAKING_TIMEOUT_SECS`, the oldest
waiting group is started and the remaining slots are filled with bots.

## 7. Reconnect flow

1. The socket closes → server sends `player_left` and starts the grace timer.
2. The tank keeps its slot, color, team and score. A disconnected tank stays in
   play for the whole grace window and can still be shot. If it dies, CTF
   respawns it on the normal timer but Classic does not: a dead Classic tank
   stays a wreck. Resetting the round does not clear the disconnected state;
   only a reconnect does.
3. Reconnect with a valid ticket (minted from the JWT). The server looks up
   `player:{id}:state` on connect: if it points at a live room, the server
   re-attaches the socket by itself and sends `room_state` then
   `player_reconnect`. The client must **not** send `join_room` after a plain
   reconnect; doing so attaches a second time and produces a duplicate
   `room_state`.
4. If the grace timer expires first, the tank becomes bot-controlled and the
   player keeps their slot.
5. Rooms are in-memory and ephemeral: a server restart loses them. A
   `join_room` for a room that no longer exists returns `404 Room not found`;
   the client should show a notice and go Home.

## 8. Operations notes

Redis is the source of truth for queue membership and room assignment:

- `matchmaking:{mode}` — FIFO list of player ids.
- `matchmaking:{mode}:since` / `:names` — wait timestamps and usernames.
- `player:{id}:state` — the one assignment per player: `queued:<mode>` or
  `room:<id>`, TTL 1 hour. Acquired with `SET NX`; released on leave,
  disconnect from the queue, and room cleanup.
- `rate:{bucket}` — fixed-window counters (`auth:<ip>`, `queue:<player>`,
  `private:<player>`, `invite-fail:<player>`).
- `room:{id}:players` — roster set, TTL 1 hour.
- `invite:{code}` — invite code → room id, TTL 1 hour.
- `ws:ticket:{ticket}` — ticket → player identity JSON, TTL 30 s. Redeemed
  atomically with a GET+DEL Lua script, so a ticket works exactly once.

Queue pops use a Lua script so "pop N if at least N are waiting" is atomic.

Abuse limits: 60 WS messages/s per connection (burst 20), 64 KiB WS messages,
16 KiB frames, 16 KiB auth bodies. Per IP/player: 10 auth requests/min,
10 queue joins/min, 5 private rooms/min, 5 failed invite codes per 10 min.
Exceeding a limit returns `429` (`error` over WS) and sustained WS flooding
closes the connection. At `MAX_ROOMS` capacity, room creation returns `503`.

Usernames are 3–20 characters: ASCII letters, digits, `_` and `-`.
`ConnectionRegistry` (player id → outbound channel) is local to one server
instance; a multi-instance deployment replaces that push with Redis pub/sub and
keeps the keys above as the source of truth.

## 9. Deployment and authentication responses

- Protected HTTP endpoints require `Authorization: Bearer <JWT>`. A missing,
  malformed, expired or invalid token returns `401`; an authenticated player
  attempting a forbidden action returns `403`.
- Refresh tokens are opaque, rotate on every use and are stored in Redis by
  hash. Presenting an already-rotated token revokes its whole family (`401`).
  Logout revokes the family; the client logs out when a refresh fails.
- `GET /ws` requires a ticket. A missing/empty ticket or an already-redeemed
  one returns `401`.
- CORS is an explicit allowlist from `CORS_ORIGINS` (comma-separated). Empty
  means no cross-origin browser access.
- Swagger UI and the OpenAPI document are served only when `ENABLE_SWAGGER=true`
  (default: on in debug builds, off in release).
- Redis is expected to be private and password-protected. `player:{id}:state`
  and the queue keys are the only cross-instance state.
- Error responses are `{ "error": "<generic message>", "code": <status> }` for
  HTTP and `{ "type": "error", "code": <status>, "message": "..." }` over WS.
  Internal details (Redis/serialization) are logged, never sent to clients.
