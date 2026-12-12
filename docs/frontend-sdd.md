# MiniTank Arena: Frontend SDD

*Ply (Macroquad) client. Version 0.2 draft. December 9, 2026.*

## 1. Introduction

**Purpose.** This document defines the architecture of the MiniTank Arena game client: module structure, state management, networking, rendering, input, and cross-platform strategy.

**Goals**

- G1: One Rust codebase for desktop and web, with Android as Phase 2.
- G2: Server-authoritative play. The client sends one-button input only.
- G3: Share simulation code and protocol types with the server through a `core` crate.
- G4: The UI never blocks on I/O.

**Non-goals (v1):** spectators, replays, cosmetics, account management beyond login, in-app purchases, iOS, and client-side prediction (planned for milestone M5).

**References.** `docs/protocol.md` is the wire contract and wins any conflict with this document. `docs/source-reference.md` is a mechanics reference only. The server SDD and SPA define the backend.

**Assumptions.** Protocol version 2, ticket-based WebSocket authentication, server tick rate 30 Hz.

## 2. Architecture Overview

```
+---------------------------------------------------+
| client (Ply app)                                  |
|  UI screens --Action--> App/State (reducer)       |
|      ^ read-only             |                    |
|      |                       v                    |
|  Renderer <---- MatchView <- GameClient           |
|                                 ^    |            |
|  Input --down + press_seq-------+    v            |
|                                  NetClient        |
+----------------------------------|----------------+
                 HTTPS + WSS, JSON, protocol v2
+----------------------------------v----------------+
| server (Axum): auth, matchmaking, room actors      |
+----------------------------------------------------+
```

| Layer | Responsibility |
| --- | --- |
| UI | Screens and widgets built with Ply. Reads state, emits Actions. |
| App/State | Single `AppState`, Action reducer, Effect runner. |
| Game client | Turns snapshots into a renderable `MatchView`, interpolation, event dispatch. |
| Net | `NetClient` wrapper over Ply `net`, codec, connection state machine. |
| Platform | Storage, lifecycle, window and safe-area handling. |

**Key decisions**

| ID | Decision | Rationale |
| --- | --- | --- |
| D1 | Ply for UI, frame loop, and networking | Runs on desktop, web, and Android from one codebase. |
| D2 | Shared `core` crate | Protocol mismatches become compile errors. Prediction can reuse the server step later. |
| D3 | Polling I/O | Fits the frame loop. No async runtime in game code. |
| D4 | Single-owner state with an Action reducer | Testable, no shared mutable state. |
| D5 | Interpolation first, prediction later | The game is slow and one-button, so interpolation is enough for v1. |
| D6 | Procedural original art | Avoids asset licensing problems. |

## 3. Workspace and Module Structure

```
minitank/
  Cargo.toml              (virtual workspace, resolver 3)
  core/                   crate minitank-core: pure, no I/O, no async, no clock
    src/sim/              state, step, collision, map, tuning, rng, bot, ctf, phase,
                          player, powerup, projectile
    src/protocol/         message types, snapshot and room_state DTOs
    tests/fixtures/       28 golden JSON messages
  server/                 mini-Tank binary: Axum, auth, matchmaking, room actors (uses core)
  client/                 crate minitank-client (Ply); target layout for M2:
    src/main.rs           window config, Ply init, frame loop
    src/app/              state.rs, action.rs, reducer.rs, effects.rs, screen.rs
    src/net/              client.rs, conn.rs, auth.rs, codec.rs
    src/game/             view.rs, interp.rs, events.rs, predict.rs (M5)
    src/render/           camera.rs, world.rs, fx.rs, hud.rs
    src/input/            mapper.rs, touch.rs
    src/ui/               screens/, widgets/, theme.rs
    src/audio/            mod.rs
    src/platform/         storage.rs, lifecycle.rs
    assets/               fonts, sounds, sprites
```

**Dependency rules**

- `core` depends only on `serde` and small math helpers. It never touches Ply.
- `ui` depends on `app` (read state, emit Actions). `render` depends on `game`. `game` depends on `core`.
- `app` depends on `net` and `game`.
- Only `net/client.rs` may import Ply networking. Swapping the transport later touches one file.
- `render` and `ui` never mutate `AppState`.

**Shared in `core`:** simulation, map data, `Tuning`, protocol DTOs. **Client only:** everything else. Moving the server's `game/` module into `core` was completed in M1. The server keeps `room`, `ws`, `matchmaking`, and `auth`.

**Core features.** `minitank-core` is serde-only by default. The `openapi` and `json` features are enabled only by the server, so the client stays small and WASM-safe (`cargo check -p minitank-core --target wasm32-unknown-unknown` passes).

## 4. Application Lifecycle and Frame Loop

**Startup.** Initialise Ply and assets, load storage (token, settings), then go to Login or request a ticket if a token exists. A 401 from the ticket request sends the player to Login.

**Shutdown.** Send a leave message if in a room, close the WebSocket, flush settings.

**Frame pipeline**

```
loop each frame:
  1. poll input          -> ButtonState
  2. net.poll()          -> Vec<NetEvent>   (drain everything)
  3. reduce(NetEvent..)  -> AppState / MatchView
  4. fixed ticks         -> while acc >= 1/30 s: send_input()
  5. build UI            -> Vec<Action>
  6. reduce(Action..)    -> AppState, Effects
  7. run Effects         (HTTP, WS send, persist, sound)
  8. render              (camera, world, fx, hud, ui)
  9. next_frame().await
```

**Fixed timestep.** An accumulator drives input sending at 30 Hz regardless of render rate. Cap it at 5 ticks, and clear it when the app resumes from background to avoid a catch-up burst.

**Render clock.** `render_tick = latest_server_tick - INTERP_DELAY` with `INTERP_DELAY = 2 ticks (about 66 ms)`. The clock advances by `dt * 30` each frame and is nudged by at most 10 percent toward its target to absorb jitter.

## 5. Screen Flow and Navigation

| Screen | Purpose |
| --- | --- |
| Boot | Load assets and storage |
| Login | Username and password, calls login |
| Home | Quick Match, Private Room, Settings, Logout |
| Queueing | Waiting for a match, cancel always available |
| PrivateRoom | Create or join by code, host starts the room |
| Match | Server phases: Waiting, Countdown, Playing, RoundOver |
| MatchOver | Results, Rematch, Leave |
| Settings | Audio, keybinding, screen shake, debug overlay |
| Reconnecting | Overlay on any screen when the connection drops |

```
Boot -> Login -> Home -> Queueing -> Match -> MatchOver -> Home
                  |                   ^
                  +-> PrivateRoom ----+
any screen with a live room: conn lost -> Reconnecting -> Match | Home
```

| Trigger | Transition |
| --- | --- |
| Login success | Home |
| `match_found` | Match (send `join_room`) |
| `room_created` or successful join | PrivateRoom |
| Phase `match_over` | MatchOver |
| `error: superseded` | Home with a notice, no reconnect |
| Token rejected (401) | Login |
| game\_over message | Home with a 'room closed' notice |
| Reconnected, but no room\_state within 3 s | Home with a notice (the room is gone) |

The server fills empty seats with bots after its matchmaking timeout, so the client needs no queue timeout of its own. After `match_found` the client has 15 s to send `join_room`; an unclaimed seat is taken over by a bot. For a private room, the host receives `room_state` right after `room_created`, and `join_private_room` also answers with `room_state`.

## 6. State Management

| Category | Contents | Persisted |
| --- | --- | --- |
| Session | token, player id, username | token only |
| Connection | status, ping, request ids in flight | no |
| Lobby | queue status, private room, invite code | no |
| Match | static room data, snapshots, scores, chat | no |
| UI-local | text fields, focus, toasts, settings | settings only |

```rust
pub struct AppState {
    pub screen: Screen,
    pub session: Option<Session>,
    pub conn: ConnState,
    pub lobby: LobbyState,
    pub match_view: Option<MatchView>,
    pub settings: Settings,
    pub toasts: Vec<Toast>,
}

pub enum Action {
    LoginSubmitted { username: String, password: String },
    QuickMatch(Mode),
    CancelQueue,
    CreatePrivate { mode: Mode, map_id: u8 },
    JoinPrivate(String),
    StartRoom,
    Rematch,
    LeaveRoom,
    SendChat(String),
    Logout,
    Net(NetEvent),
}

pub enum Effect {
    Http(HttpRequest),
    Send(ClientMsg),
    Persist(PersistKey),
    Play(Sound),
}

pub fn reduce(state: &mut AppState, action: Action) -> Vec<Effect>;
```

**Rules**

1. Only `reduce` mutates `AppState`. UI and renderer receive `&AppState`.
2. Widgets push Actions into a per-frame `Vec<Action>`. They never call the network.
3. The reducer is pure. Side effects are returned as `Effect` values and run by an effect runner, so the reducer can be unit tested with action sequences.
4. No `Rc<RefCell<_>>` and no global mutable state.
5. Leaving a match drops `MatchView`. Match state is never persisted.
6. Persistence uses Ply's `storage` feature. Read at Boot, written on change.

## 7. Networking Layer

```rust
pub struct NetClient { /* wraps Ply net handles */ }

impl NetClient {
    pub fn login(&mut self, user: &str, pass: &str) -> ReqId;
    pub fn ws_ticket(&mut self, token: &str) -> ReqId;
    pub fn connect(&mut self, ticket: &str);   // new connection id each call
    pub fn send(&mut self, msg: &ClientMsg);
    pub fn poll(&mut self) -> Vec<NetEvent>;   // drains everything
    pub fn close(&mut self);
}

pub enum NetEvent {
    HttpOk(ReqId, Vec<u8>),
    HttpErr(ReqId, HttpError),
    Connected,
    Message(ServerMsg),
    Closed,
    Error(String),
}
```

Ply function names were verified in M0 and are confined to `client/src/net.rs`: `net::post` and `net::request` for HTTP, and `ws_connect`, `send_text`, `recv`, and `close` for the WebSocket, which delivers `Connected`, `Text`, `Binary`, `Error`, and `Closed`. HTTP and WebSocket polling are non-blocking underneath. Ply request ids are global strings, so each `NetClient` prefixes its own.

**Auth flow:** login returns an access token (short-lived JWT) and a rotating
refresh token, then `POST /auth/ws-ticket` with the Bearer access token returns
a single-use ticket, then the client connects to `/ws?ticket=...`. Browsers
cannot set WebSocket headers, so the ticket works identically on every platform.
A ticket is never reused, so every connect or reconnect requests a new one. On
a `401` from `/auth/ws-ticket`, the client calls `POST /auth/refresh` once and
retries; if the refresh is also rejected, it clears the session and returns to
Login. `/auth/logout` revokes the refresh-token family.

**Connection state machine**

```
Disconnected -> FetchingTicket -> Connecting -> Open
      ^                                          |
      +------ Backoff <------ Closed/Error ------+
```

- Backoff: 0.5 s, 1, 2, 4, capped at 8 s, with jitter. Give up after 60 s and return to Home with an error.
- An abrupt server death reaches Ply as an `Error` before `Closed`. `NetClient` turns it into one `Error` and exactly one `Closed`, so consumers see one consistent sequence.
- After reconnecting, do not send `join_room`. The server re-attaches the seat from its stored room assignment and sends `room_state`, then `player_reconnect`. Treat `room_state` as a full reset of `MatchView`; a second `join_room` would only produce a duplicate. If no `room_state` follows `Connected` within 3 s (a client-side timeout), the room is gone, because rooms live in memory and a server restart ends them: show a notice and go Home.
- HTTP 401 on ticket request means the token expired: go to Login.

**Inbound pipeline:** drain all messages, check size limit, decode with serde, dispatch to the reducer. Only `room_state` and `snapshot` carry `v`: check it there (a value other than 2 is fatal) and never require it on other server messages.

**Snapshot handling.** Keep a ring of the last 8 snapshots ordered by tick, ignoring any tick not newer than the latest. Apply the `events[]` of every snapshot exactly once, even snapshots that rendering will skip, so effects and sounds are never lost on a slow frame.

**Outbound**

- Send at most one input message per tick.
- Send on every button change, plus a heartbeat every 5 ticks, because the server forces `held = false` after 10 ticks of silence.
- `press_seq` is a `u32` that increases on every press edge and never resets, across rematches and reconnects.
- A tap that presses and releases within one frame is sent as `button = false` with an incremented `press_seq`. The server fires on a new sequence number.
- Ping every 2 s. RTT is smoothed with an EWMA and shown in the debug overlay.

The server allows 60 messages per second per connection (burst 20) and closes connections that flood it. The client sends at most 30 per second.

**Server errors**

| Error | Client behaviour |
| --- | --- |
| `superseded` | Show 'opened in another window', stop reconnecting |
| room full or not found | Toast, return to Home |
| invalid mode or code | Toast, stay on screen |
| unsupported version | Fatal 'update required' screen |
| unknown message type | Ignore and log |
| join\_room answered with 404 | Room no longer exists (rooms are in memory, so a server restart ends them): notice, return to Home |
| 409 on join\_room or a queue join | Another room or queue slot is already held: notice; reconnecting re-attaches to the live room |
| 429 rate limited | Toast 'slow down', keep the connection, wait 2 s before repeating the action |
| 503 server at capacity | Toast 'servers busy', stay on Home |

## 8. Game Client Core

`MatchView` holds the static `room_state` (map, mode, players, needed tuning values), the snapshot ring, scores, phase, chat, and derived render data.

**Interpolation**

- Tanks: linear interpolation between the two snapshots around `render_tick`. Angles use the shortest path. If positions differ by more than 100 px between snapshots (respawn), snap instead.
- Bullets: spawned and removed by id. Between snapshots, extrapolate along the bullet `velocity` carried in the snapshot.
- Wrecks, obstacles, and flags are not interpolated.
- Tanks flagged `disconnected` are drawn dimmed, and tanks flagged `bot` carry a small bot marker.

**Events to FX**

| Event | Effect | Sound |
| --- | --- | --- |
| tank\_destroyed | explosion, wreck | explosion |
| bullet\_hit | spark | impact |
| powerup\_picked | pickup ring | pickup |
| flag\_picked, dropped, returned, captured | flag pulse, banner | matching cue |
| round\_over | result banner | fanfare |
| shield\_absorbed | shield flash | shield pop |

**Prediction (milestone M5).** Predict the local tank only, using the shared `core` step. Each tank in a snapshot carries `ack_seq`, the last `press_seq` the server consumed for that tank. Keep an input history keyed by `press_seq`, discard acknowledged inputs, replay the rest on top of the authoritative state, snap if the error exceeds 4 px, otherwise blend over 3 frames.

**Float determinism.** `sin` and `cos` may differ slightly between native and WASM. Reconciliation must tolerate small differences, and state hashes are never compared across platforms.

## 9. Rendering

**Coordinates.** The world is 1280 by 720 with y pointing down. Camera scale is `min(w/1280, h/720)`, centred, with letterbox bars in the theme background colour. HUD is drawn in screen space and respects safe-area insets on mobile.

**Layers (back to front)**

| Z | Layer |
| --- | --- |
| 0 | Floor |
| 1 | Walls, pillars, crates |
| 2 | Hazards |
| 3 | Wrecks |
| 4 | Flags, bases, power-ups |
| 5 | Bullets |
| 6 | Tanks, shield ring, carried flag |
| 7 | Effects |
| 8 | HUD |
| 9 | UI overlays |

**Orientation.** Rotation 0 faces down. The forward vector is `(-sin r, cos r)`. Draw sprites rotated by `r` degrees, clockwise positive on screen.

**Art.** v1 uses procedural shapes (circles, rounded rectangles) in an original palette, replaced by original sprites later. Use a colour-blind-safe palette and add a non-colour marker (team badge or number) so colour is never the only signal.

**Effects.** Explosion particles, muzzle flash, shield pop, flag pulse, and screen shake (maximum 6 px, off by a setting).

**HUD.** Round and match score, phase banner and countdown, buff icons with timers, flag status, kill feed, and the debug overlay (ping, snapshot rate, interpolation depth, frame time).

## 10. Input

The game has one button.

```rust
pub struct ButtonState { pub down: bool, pub press_edges: u32 }
```

| Source | Binding |
| --- | --- |
| Keyboard | Space, rebindable |
| Mouse | Left button on the canvas |
| Gamepad | A button |
| Touch | One large zone covering the lower part of the screen, outside HUD |

The mapper merges sources into `down` and a count of press edges per frame. Each outgoing message sends `down` and increases `press_seq` by the edge count.

**Focus rules**

- If a text input is focused or a modal is open, game input is ignored and the button is forced up.
- On window blur or app background, send a release immediately.
- On resume, the button state starts as up.

**Known engine limits (checked 2026-12-09).** `ply-engine` 1.1.1 is the latest
published version, and it bundles `macroquad-ply` 0.4.14, which exposes no
gamepad API and no window-focus event. Gamepad A input and release-on-blur are
therefore not implemented; recheck when Ply adds them.

## 11. UI Design (Ply)

- **Widgets:** Button, TextField (with password mode), Panel, Toast, Modal, ChatBox, PlayerList, ModePicker.
- **Layout:** Ply flex layout. A compact layout (logical width under 700 px) stacks vertically. Touch targets are at least 48 dp.
- **Theme:** colours, spacing, radii, and font sizes are tokens in `ui/theme.rs`. No magic numbers inside screens.
- **Accessibility:** use Ply's accessibility labels on interactive elements, keep a logical focus order, and never use colour alone to convey state.
- **Chat:** Ply rich-text styling uses inline markup, so user chat text must be escaped before display and rendered as plain text.

## 12. Audio

A `Sound` enum maps to the event table in section 8. Music loops during matches. Master, effects, and music volumes are stored in Settings. Web browsers require a user gesture before audio starts, so audio initialises on the first click on the Login screen. Mute when the app goes to the background. All assets are original (WAV or OGG).

## 13. Cross-Platform Strategy

|  | Desktop | Web (WASM) | Android (Phase 2) |
| --- | --- | --- | --- |
| Build | `cargo build` | `plyx web` | `plyx apk` |
| Network | Ply net | Ply net via browser APIs | Ply net |
| Storage | file | Ply storage (web backend still to verify; not enabled in M0) | file, weaker than OS keystore |
| Input | keyboard, mouse, gamepad | keyboard, mouse, touch | touch |
| Audio | native | needs user gesture | native |
| Release rule | any | `wss` and `https` only | `wss` and `https` only |

- **Server URL:** a build-time setting. The web build uses the same origin as the API to avoid CORS, behind Nginx.
- **Mobile lifecycle:** on background, close politely. On resume, run the reconnect flow. Cap rendering at 60 fps. Phones change networks often, so consider a longer reconnect grace window for mobile clients on the server.
- **Android gate:** build a minimal APK that completes login, ticket, and one WebSocket round trip before any Android UI work.

## 14. Error Handling and Resilience

| Condition | Detection | UX | Recovery |
| --- | --- | --- | --- |
| Connection lost | `Closed` or `Error` | Reconnecting overlay | Backoff reconnect with a new ticket |
| Snapshots stop | no snapshot for 2 s | 'Connection unstable' banner | Reconnect after 5 s |
| Version mismatch | `v` differs | Fatal 'update required' | None |
| Token expired | 401 | Login screen | Re-login |
| Server shutdown | `Closed` | Reconnecting overlay | Reconnect, else Home |
| Malformed message | decode error | none, logged | Drop message |

Logging uses the `log` facade. Tokens and tickets are never logged. F3 toggles the debug overlay.

## 15. Security Considerations

- The session (access + refresh token) is stored in persistent storage. A
  ticket is single use, lives about 30 seconds, and is never stored.
- Release builds require `https` and `wss`. Debug builds may use plain HTTP for localhost.
- Treat all server data as untrusted for stability: no `unwrap` or `expect` on network data, bounds-check indices, ignore unknown message types, and reject frames over 64 KB.
- Version mismatch is fatal. Unknown types are ignored for forward compatibility.
- The client holds no authority. Position, health, and results always come from the server.
- Chat is rendered as plain text (see section 11).

## 16. Performance Budget

| Item | Target |
| --- | --- |
| Frame time | 60 fps on desktop, at least 30 fps on a mid-range Android phone |
| Downstream bandwidth | 100 KB/s or less for 6 players (measure first, add delta snapshots if exceeded) |
| WASM size | 10 MB or less compressed |
| Memory | under 200 MB |
| Per-frame allocation | reuse buffers in the frame loop |

The debug overlay is the measurement tool. Treat these targets as hypotheses to confirm in M2.

## 17. Testing Strategy

- **Core:** simulation and determinism tests live with the shared crate.
- **Protocol contract:** golden JSON fixtures in `core/tests/fixtures`, decoded by both server and client tests.
- **Reducer tests:** feed Action sequences and assert state and Effects. No Ply needed.
- **Interpolation tests:** scripted snapshot sequences with an expected render output.
- **Headless client:** a native binary using `NetClient` without rendering. Two instances log in, join `classic_2`, and play 600 ticks against the server in `docker compose`. This runs in CI.
- **Manual matrix:** platform by scenario (login, quick match, private room, CTF, reconnect, background, resize, touch).

## 18. Risks and Open Questions

| Risk | Mitigation |
| --- | --- |
| Ply is young and has a single maintainer | Pin the version, isolate net behind `NetClient` |
| WebSocket in WASM fails | Verified in M0: upgrade, snapshots, and inputs work in a browser. Fallback if a browser or phone regresses: `plaza_ws` for the socket only |
| Android untested | Phase 2 spike before any UI work |
| Float drift between platforms | Tolerant reconciliation, no cross-platform hash checks |
| Snapshot bandwidth | Measure, then add delta snapshots |
| CORS and mixed content | Same-origin hosting, `wss` only |
| Token storage on mobile | Document the limitation, revisit with a keystore |
| Player disconnects while queued, then a match forms | Server integration test: a reconnect within 15 s must land in the reserved seat |
| wss behind a proxy untested | Test behind Nginx before M4 |

**Open questions**

- Q1 (resolved in M1): snapshots carry `ack_seq` for each tank.
- Q2: How is the server base URL configured per environment?
- Q3: Is chat moderation in scope for v1?
- Q4: Is key rebinding needed in v1?
- Q5: Should the 5 s reconnect grace be longer for mobile clients?
- Q6: Does the automatic re-attach claim a reserved seat when a queued player reconnects after a match forms? A server test is pending.
- Q7: Does Ply storage work on web? Check first in M2.

## 19. Implementation Roadmap

| Milestone | Scope | Exit criteria |
| --- | --- | --- |
| M0 Spike | Login, ticket, WebSocket on native and web | First `room_state` and 10 snapshots received on both; reconnect works |
| M1 Core extraction | Shared `core` crate, protocol fixtures | Server builds on `core`, fixtures pass on both sides |
| M2 Desktop slice | Login, quick match, render, input, interpolation | A full Classic round playable against bots |
| M3 Full flows | Private rooms, CTF, power-ups, HUD, audio, reconnect | All server modes playable |
| M4 Web | `plyx web` build, Nginx hosting | Public demo URL works |
| M5 Prediction and polish | Local prediction, effects, settings | Feels responsive at 150 ms RTT |
| M6 Android | APK spike, touch layout, release build | Playable on a physical device |

**Status (December 9, 2026).** M0 and M1 are done. M0: login, ticket, WebSocket, input, and reconnect pass on native, and the web build ran in a browser with a 101 upgrade, snapshots at about 30 per second, and inputs flowing. Measured: worst frame 1.76 ms, about 31 KB/s per client (Classic, 2 players, 1050 B per snapshot), 1.6 MB WASM. Not yet verified: wss behind a proxy, storage on web, Firefox and phone browsers, CTF snapshot size. M1: the workspace has `minitank-core`, the server, and the client; `core` builds for wasm32; `ack_seq` was added to each tank; 28 golden fixtures are decoded by both core and server. M2 is next.

## Appendix A. Message Catalogue (client view)

Names follow `docs/protocol.md`, which is authoritative.

**Client to server**

| Type | Fields |
| --- | --- |
| input | button, press\_seq |
| join\_room | room\_id |
| matchmaking\_join | mode |
| matchmaking\_leave | none |
| create\_private\_room | mode, map\_id |
| join\_private\_room | invite\_code |
| start\_room | none (host only) |
| rematch | none |
| chat\_message | content |
| ping | client\_time |

**Server to client**

| Type | Notes |
| --- | --- |
| room\_state | Sent once on join: map, mode, players, tuning |
| snapshot | Every tick: tick, phase, round, tanks (with ack\_seq, velocity, alive, disconnected, bot), bullets (with velocity), power-ups, flags, scores, events |
| match\_found | room\_id, countdown\_secs (send join\_room within 15 s) |
| room\_created | room\_id, invite\_code (the host then receives room\_state) |
| player\_joined, player\_left | roster changes |
| chat\_message | sender and text |
| pong | client\_time, server\_time |
| error | code, message |
| match\_over | final result (round\_over is a snapshot event) |
| player\_reconnect | player\_id; the tank is human-controlled again |
| game\_over | winner\_team; the room was torn down, return to Home |

## Appendix B. Match Phase Diagram

```
Waiting -> Countdown -> InProgress -> RoundOver -> Countdown (next round)
                                          |
                                          +-> MatchOver -> (Rematch) Countdown
```

## Appendix C. Glossary

| Term | Meaning |
| --- | --- |
| Snapshot | Server state for one tick, dynamic data only |
| Tick | One 30 Hz simulation step |
| Ticket | Single-use credential for opening a WebSocket |
| press\_seq | Monotonic counter of press edges, used by the server to fire exactly once per press |
| Interpolation delay | Deliberate render lag (about 2 ticks) that smooths network jitter |
| Effect | A requested side effect returned by the reducer |

## M3 implementation notes (client v0.1)

Recorded while implementing M3; `docs/protocol.md` remains authoritative.

- `leave_room` now exists as a client message (it did not when this document
  was written). The server releases `player:{id}:state`, turns the seat into a
  bot, and shuts the room down when no humans remain. Creating a private room
  also leaves the current room first, so a restart cannot get stuck.
- Reconnect: the server re-attaches from `player:{id}:state` on connect. The
  client must not send `join_room` after a reconnect; `room_state` is a full
  reset of `MatchView`. A `join_room` 404 means the room is gone (rooms are
  in-memory and do not survive a server restart): show a notice and go Home.
- The host receives `room_state` immediately after `room_created` over the
  WebSocket, so the host path matches the guest path. The HTTP create endpoint
  still requires a follow-up `join_room`.
- Snapshot tanks carry `shield_ticks` / `rapid_ticks` / `multi_ticks`, so HUD
  buff timers come from the server instead of being guessed from `Tuning`.
- `ply-engine` 1.1.1 (macroquad-ply 0.4.14) exposes no gamepad API and no
  window-focus event. Gamepad A input and release-on-blur are therefore not
  implemented; audio cannot be muted when the app is backgrounded.
- Ply processes pointer presses at the start of the next frame. The UI action
  buffer must live for the whole app, not one frame, or every click is lost.
- Ply `Storage` works on desktop; the web backend is verified separately in a
  browser (it is the same `storage` feature).
