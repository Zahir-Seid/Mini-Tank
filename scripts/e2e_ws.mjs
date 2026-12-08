// End-to-end WebSocket check for MiniTank Arena.
//
// Requires a running server (default 127.0.0.1:3000) and Redis. No npm
// dependencies: the WebSocket client is implemented on top of node:net.
//
// Usage:
//   node scripts/e2e_ws.mjs            # classic duel + CTF capture
//   node scripts/e2e_ws.mjs classic    # classic only
//   node scripts/e2e_ws.mjs ctf        # CTF only
//
// The classic scenario opens a private classic_2 room on map 1, has both
// clients duel over real one-button inputs, and waits for `round_over`.
// The CTF scenario opens a private ctf_2v2 room on map 5, navigates the red
// attacker to the blue flag and back, and waits for `flag_captured`.

import net from "node:net";
import crypto from "node:crypto";

const HOST = process.env.HOST ?? "127.0.0.1";
const PORT = Number(process.env.PORT ?? 3000);

// ---------------------------------------------------------------- HTTP

async function register(username) {
  const res = await fetch(`http://${HOST}:${PORT}/auth/register`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ username, password: "e2e" }),
  });
  if (!res.ok) throw new Error(`register ${username}: ${res.status}`);
  return res.json();
}

/// Mint a single-use WebSocket ticket for a JWT.
async function wsTicket(token) {
  const res = await fetch(`http://${HOST}:${PORT}/auth/ws-ticket`, {
    method: "POST",
    headers: { authorization: `Bearer ${token}` },
  });
  if (!res.ok) throw new Error(`ws-ticket: ${res.status}`);
  return (await res.json()).ticket;
}

// ---------------------------------------------------------------- WebSocket

class WsClient {
  constructor(name) {
    this.name = name;
    this.socket = null;
    this.buffer = Buffer.alloc(0);
    this.fragmentOpcode = 0;
    this.fragments = [];
    this.handlers = [];
    this.waiters = [];
    this.closed = false;
    this.jsonMessages = 0;
  }

  connect(ticket) {
    return new Promise((resolve, reject) => {
      const key = crypto.randomBytes(16).toString("base64");
      const socket = net.connect(PORT, HOST, () => {
        socket.write(
          `GET /ws?ticket=${encodeURIComponent(ticket)} HTTP/1.1\r\n` +
            `Host: ${HOST}:${PORT}\r\n` +
            `Upgrade: websocket\r\n` +
            `Connection: Upgrade\r\n` +
            `Sec-WebSocket-Key: ${key}\r\n` +
            `Sec-WebSocket-Version: 13\r\n\r\n`,
        );
      });
      this.socket = socket;
      let handshake = Buffer.alloc(0);
      const onData = (chunk) => {
        handshake = Buffer.concat([handshake, chunk]);
        const end = handshake.indexOf("\r\n\r\n");
        if (end < 0) return;
        const head = handshake.subarray(0, end).toString();
        if (!head.startsWith("HTTP/1.1 101")) {
          reject(new Error(`${this.name}: upgrade failed: ${head.split("\r\n")[0]}`));
          socket.destroy();
          return;
        }
        socket.off("data", onData);
        const rest = handshake.subarray(end + 4);
        socket.on("data", (data) => this.onData(data));
        if (rest.length) this.onData(rest);
        resolve();
      };
      socket.on("data", onData);
      socket.on("error", reject);
      socket.on("close", () => {
        this.closed = true;
        for (const waiter of this.waiters.splice(0)) waiter.reject(new Error(`${this.name}: socket closed`));
      });
    });
  }

  onData(chunk) {
    this.buffer = Buffer.concat([this.buffer, chunk]);
    for (;;) {
      if (this.buffer.length < 2) return;
      const b0 = this.buffer[0];
      const b1 = this.buffer[1];
      const fin = (b0 & 0x80) !== 0;
      const opcode = b0 & 0x0f;
      const masked = (b1 & 0x80) !== 0;
      let len = b1 & 0x7f;
      let offset = 2;
      if (len === 126) {
        if (this.buffer.length < 4) return;
        len = this.buffer.readUInt16BE(2);
        offset = 4;
      } else if (len === 127) {
        if (this.buffer.length < 10) return;
        len = Number(this.buffer.readBigUInt64BE(2));
        offset = 10;
      }
      let mask = null;
      if (masked) {
        if (this.buffer.length < offset + 4) return;
        mask = this.buffer.subarray(offset, offset + 4);
        offset += 4;
      }
      if (this.buffer.length < offset + len) return;
      let payload = this.buffer.subarray(offset, offset + len);
      this.buffer = this.buffer.subarray(offset + len);
      if (mask) {
        payload = Buffer.from(payload);
        for (let i = 0; i < payload.length; i++) payload[i] ^= mask[i % 4];
      }

      if (opcode === 0x9) {
        this.writeFrame(0xa, payload);
        continue;
      }
      if (opcode === 0x8) {
        this.closed = true;
        this.socket.destroy();
        return;
      }
      if (opcode === 0x1 || opcode === 0x0) {
        if (opcode === 0x1) this.fragmentOpcode = 1;
        this.fragments.push(payload);
        if (fin) {
          const text = Buffer.concat(this.fragments).toString();
          this.fragments = [];
          this.fragmentOpcode = 0;
          this.dispatch(text);
        }
      }
      // binary/pong ignored
    }
  }

  dispatch(text) {
    this.jsonMessages += 1;
    let message;
    try {
      message = JSON.parse(text);
    } catch {
      return;
    }
    for (const handler of this.handlers) handler(message);
    for (let i = this.waiters.length - 1; i >= 0; i--) {
      const waiter = this.waiters[i];
      if (waiter.predicate(message)) {
        this.waiters.splice(i, 1);
        clearTimeout(waiter.timer);
        waiter.resolve(message);
      }
    }
  }

  onMessage(handler) {
    this.handlers.push(handler);
  }

  waitFor(predicate, timeoutMs = 120000, label = "message") {
    return new Promise((resolve, reject) => {
      const waiter = { predicate, resolve, reject };
      waiter.timer = setTimeout(() => {
        const index = this.waiters.indexOf(waiter);
        if (index >= 0) this.waiters.splice(index, 1);
        reject(new Error(`${this.name}: timeout waiting for ${label}`));
      }, timeoutMs);
      this.waiters.push(waiter);
    });
  }

  waitType(type, timeoutMs = 120000) {
    return this.waitFor((m) => m.type === type, timeoutMs, type);
  }

  writeFrame(opcode, payload) {
    if (!this.socket || this.socket.destroyed) return;
    const mask = crypto.randomBytes(4);
    const len = payload.length;
    let header;
    if (len < 126) {
      header = Buffer.from([0x80 | opcode, 0x80 | len]);
    } else if (len < 65536) {
      header = Buffer.alloc(4);
      header[0] = 0x80 | opcode;
      header[1] = 0x80 | 126;
      header.writeUInt16BE(len, 2);
    } else {
      header = Buffer.alloc(10);
      header[0] = 0x80 | opcode;
      header[1] = 0x80 | 127;
      header.writeBigUInt64BE(BigInt(len), 2);
    }
    const masked = Buffer.alloc(len);
    for (let i = 0; i < len; i++) masked[i] = payload[i] ^ mask[i % 4];
    this.socket.write(Buffer.concat([header, mask, masked]));
  }

  send(object) {
    this.writeFrame(0x1, Buffer.from(JSON.stringify(object)));
  }

  close() {
    if (this.socket && !this.socket.destroyed) this.socket.destroy();
  }
}

// ---------------------------------------------------------------- helpers

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function angleDiffDeg(from, to) {
  return (((to - from + 540) % 360) + 360) % 360 - 180;
}

function tankAngle(tank) {
  const rad = (tank.rotation_deg * Math.PI) / 180;
  return (Math.atan2(Math.cos(rad), -Math.sin(rad)) * 180) / Math.PI;
}

function dist(a, b) {
  return Math.hypot(a.x - b.x, a.y - b.y);
}

/// True when the segment a→b comes within `radius` of point c.
function segmentHitsCircle(a, b, c, radius) {
  const dx = b.x - a.x;
  const dy = b.y - a.y;
  const lengthSq = dx * dx + dy * dy;
  const t =
    lengthSq === 0
      ? 0
      : Math.max(0, Math.min(1, ((c.x - a.x) * dx + (c.y - a.y) * dy) / lengthSq));
  const closest = { x: a.x + t * dx, y: a.y + t * dy };
  return dist(closest, c) < radius;
}

async function openRoom({ mode, mapId, players }) {
  // players: [{ account, ws }]
  const host = players[0];
  // Register the waiters before sending so no reply can arrive unobserved.
  const stateWaiters = players.map((player) => player.ws.waitType("room_state", 10000));
  host.ws.send({ v: 2, type: "create_private_room", mode, map_id: mapId });
  const created = await host.ws.waitType("room_created", 10000);
  const roomId = created.room_id;

  for (const player of players.slice(1)) {
    player.ws.send({ v: 2, type: "join_private_room", invite_code: created.invite_code });
  }
  // Host attaches to the room stream.
  host.ws.send({ v: 2, type: "join_room", room_id: roomId });

  await Promise.all(stateWaiters);
  return roomId;
}

// ---------------------------------------------------------------- classic

async function classicScenario() {
  console.log("\n=== Classic duel (classic_2, map 1) ===");
  const suffix = Date.now().toString(36);
  const accounts = await Promise.all([
    register(`e2e_c1_${suffix}`),
    register(`e2e_c2_${suffix}`),
  ]);
  const clients = accounts.map((account, index) => {
    const ws = new WsClient(`classic-${index}`);
    return { account, ws, id: account.player_id };
  });
  for (const client of clients) {
    const ticket = await wsTicket(client.account.token);
    await client.ws.connect(ticket);
  }

  await openRoom({ mode: "classic_2", mapId: 1, players: clients });
  console.log("room ready, waiting for countdown");

  const pressSeq = new Map(clients.map((client) => [client.id, 0]));
  const sendInput = (client, button, fire = false) => {
    let seq = pressSeq.get(client.id);
    if (fire) {
      seq += 1;
      pressSeq.set(client.id, seq);
    }
    client.ws.send({ v: 2, type: "input", button, press_seq: seq });
  };

  // One client is the attacker, the other stands still as a target. The
  // attacker approaches with the button held (no new press_seq -> no fire),
  // then fires once close and aligned.
  const debug = process.env.DEBUG_E2E === "1";
  let debugTicks = 0;
  let shots = 0;
  const attacker = clients[0];
  const dummy = clients[1];
  let lastPhase = null;
  attacker.ws.onMessage((message) => {
    if (message.type !== "snapshot") return;
    const snapshot = message.snapshot;
    const phaseKind =
      typeof snapshot.phase === "string" ? snapshot.phase : Object.keys(snapshot.phase)[0];
    if (phaseKind !== lastPhase) {
      lastPhase = phaseKind;
      console.log(
        `phase ${JSON.stringify(snapshot.phase)} round=${snapshot.round} scores=${JSON.stringify(snapshot.scores)} tanks=${JSON.stringify(snapshot.tanks.map((tank) => ({ id: tank.id.slice(0, 4), alive: tank.alive, deaths: tank.deaths, kills: tank.kills, pos: [Math.round(tank.position.x), Math.round(tank.position.y)] })))}`,
      );
    }
    if (snapshot.events?.length) {
      console.log(`events t=${snapshot.tick}: ${JSON.stringify(snapshot.events)}`);
    }
    if (snapshot.phase !== "in_progress") return;
    const me = snapshot.tanks.find((tank) => tank.id === attacker.id);
    const target = snapshot.tanks.find((tank) => tank.id === dummy.id);
    if (!me || !target || !me.alive || !target.alive) return;
    const desired =
      (Math.atan2(target.position.y - me.position.y, target.position.x - me.position.x) * 180) /
      Math.PI;
    const diff = angleDiffDeg(tankAngle(me), desired);
    const distance = dist(me.position, target.position);
      if (debug && ++debugTicks % 60 === 0) {
      console.log(
        `t=${snapshot.tick} me=${Math.round(me.position.x)},${Math.round(me.position.y)} ` +
          `foe=${Math.round(target.position.x)},${Math.round(target.position.y)} ` +
          `dist=${Math.round(distance)} diff=${Math.round(diff)} bullets=${snapshot.bullets.length} shots=${shots} ` +
          `alive=${me.alive}/${target.alive} deaths=${me.deaths}/${target.deaths}`,
      );
    }
    if (distance > 110) {
      // Approach: hold without a new press edge so no bullet is fired.
      sendInput(attacker, Math.abs(diff) < 25);
    } else if (Math.abs(diff) < 12) {
      shots += 1;
      sendInput(attacker, true, true); // new press_seq -> fire
    } else {
      sendInput(attacker, false);
    }
  });

  // Exercise chat and ping while the duel runs. Register the waiters first so
  // a fast reply cannot arrive before we start listening.
  const chatWaiter = clients[0].ws.waitType("chat_message", 5000);
  const pongWaiter = clients[0].ws.waitType("pong", 5000);
  clients[0].ws.send({ v: 2, type: "chat_message", content: "e2e hello" });
  clients[0].ws.send({ v: 2, type: "ping", client_time: Date.now() });
  await chatWaiter;
  await pongWaiter;

  // `round_over` is a snapshot event (there is no separate server message).
  const isRoundOver = (message) =>
    message.type === "snapshot" &&
    ((typeof message.snapshot.phase === "object" && message.snapshot.phase.round_over) ||
      (message.snapshot.events?.some((event) => event.type === "round_over") ?? false));
  const winner = await Promise.race(
    clients.map((client) => client.ws.waitFor(isRoundOver, 180000, "round_over")),
  );
  console.log(`round_over: ${JSON.stringify(winner.snapshot.phase)}`);
  await sleep(1000);
  for (const client of clients) client.ws.close();
  await sleep(200);
  return winner;
}

// ---------------------------------------------------------------- CTF

async function ctfScenario() {
  console.log("\n=== CTF capture (ctf_2v2, map 5) ===");
  const suffix = Date.now().toString(36);
  const accounts = await Promise.all(
    Array.from({ length: 4 }, (_, index) => register(`e2e_t${index}_${suffix}`)),
  );
  const clients = accounts.map((account, index) => {
    const ws = new WsClient(`ctf-${index}`);
    return { account, ws, id: account.player_id };
  });
  for (const client of clients) {
    const ticket = await wsTicket(client.account.token);
    await client.ws.connect(ticket);
  }

  const attacker = clients[0];
  let ownBase = null;
  let enemyBase = null;
  let pressSeq = 0;
  let carrying = false;
  let waypointIndex = 0;
  let waypoints = [];
  let lastPosition = null;
  let stuckTicks = 0;
  let holding = false;
  let wasAlive = false;
  let hazards = [];

  const sendMove = (button) => {
    holding = button;
    attacker.ws.send({ v: 2, type: "input", button, press_seq: pressSeq });
  };

  const plan = () => {
    if (!ownBase || !enemyBase) return;
    const corridorY = 195;
    if (!carrying) {
      waypoints = [
        { x: ownBase.x + 40, y: corridorY },
        { x: enemyBase.x - 40, y: corridorY },
        { x: enemyBase.x, y: enemyBase.y },
      ];
    } else {
      waypoints = [
        { x: enemyBase.x - 40, y: corridorY },
        { x: ownBase.x + 40, y: corridorY },
        { x: ownBase.x, y: ownBase.y },
      ];
    }
    waypointIndex = 0;
  };

  const captured = attacker.ws.waitFor(
    (message) =>
      message.type === "snapshot" &&
      (message.snapshot.events.some((event) => event.type === "flag_captured" && event.team === 0) ||
        (message.snapshot.scores?.captures?.[0] ?? 0) > 0),
    240000,
    "flag_captured",
  );

  attacker.ws.onMessage((message) => {
    if (message.type === "room_state") {
      const map = message.state.map;
      const me = message.state.players.find((player) => player.id === attacker.id);
      const team = me?.team ?? 0;
      ownBase = map.flag_bases[team];
      enemyBase = map.flag_bases[team === 0 ? 1 : 0];
      hazards = map.obstacles
        .filter((obstacle) => obstacle.kind === "hazard")
        .map((obstacle) => ({
          x: obstacle.position.x,
          y: obstacle.position.y,
          radius: obstacle.shape.circle.radius,
        }));
      plan();
      return;
    }
    if (message.type !== "snapshot") return;
    const snapshot = message.snapshot;
    const me = snapshot.tanks.find((tank) => tank.id === attacker.id);
    if (!me || !ownBase || !enemyBase) return;
    if (!me.alive) {
      wasAlive = false;
      sendMove(false);
      return;
    }
    if (!wasAlive) {
      wasAlive = true;
      plan();
    }
    const nowCarrying = me.carrying_flag !== null && me.carrying_flag !== undefined;
    if (nowCarrying !== carrying) {
      carrying = nowCarrying;
      plan();
    }
    if (snapshot.phase !== "in_progress") {
      sendMove(false);
      return;
    }
    const target = waypoints[waypointIndex];
    if (!target) return;
    if (dist(me.position, target) < 40 && waypointIndex < waypoints.length - 1) {
      waypointIndex += 1;
    }
    const desired =
      (Math.atan2(target.y - me.position.y, target.x - me.position.x) * 180) / Math.PI;
    const diff = angleDiffDeg(tankAngle(me), desired);

    // Unstick: if holding produced no movement, spin for a while.
    if (holding && lastPosition && dist(lastPosition, me.position) < 0.5) stuckTicks += 1;
    else stuckTicks = 0;
    lastPosition = me.position;

    if (process.env.DEBUG_E2E === "1" && snapshot.tick % 30 === 0) {
      console.log(
        `t=${snapshot.tick} pos=${Math.round(me.position.x)},${Math.round(me.position.y)} ` +
          `wp=${waypointIndex}/${waypoints.length} target=${Math.round(target.x)},${Math.round(target.y)} ` +
          `diff=${Math.round(diff)} carrying=${carrying} stuck=${stuckTicks} alive=${me.alive}`,
      );
    }

    if (stuckTicks > 20) {
      sendMove(false);
      if (stuckTicks > 45) stuckTicks = 0;
      return;
    }

    // Never hold toward a hazard (tank radius 22).
    const facingAngle = (tankAngle(me) * Math.PI) / 180;
    const ahead = {
      x: me.position.x + Math.cos(facingAngle) * 80,
      y: me.position.y + Math.sin(facingAngle) * 80,
    };
    const hazardAhead = hazards.some((hazard) =>
      segmentHitsCircle(me.position, ahead, hazard, hazard.radius + 24),
    );
    sendMove(!hazardAhead && Math.abs(diff) < 10);
  });

  // Open the room only after the handler is registered, so the room_state
  // message is never missed.
  const host = clients[0];
  const stateWaiters = clients.map((client) => client.ws.waitType("room_state", 10000));
  host.ws.send({ v: 2, type: "create_private_room", mode: "ctf_2v2", map_id: 5 });
  const created = await host.ws.waitType("room_created", 10000);
  for (const client of clients.slice(1)) {
    client.ws.send({ v: 2, type: "join_private_room", invite_code: created.invite_code });
  }
  host.ws.send({ v: 2, type: "join_room", room_id: created.room_id });
  await Promise.all(stateWaiters);
  console.log("room ready, waiting for countdown");

  await captured;
  console.log("flag captured by red");
  for (const client of clients) client.ws.close();
  await sleep(200);
}

// ---------------------------------------------------------------- main

const which = process.argv[2] ?? "all";
try {
  if (which === "all" || which === "classic") await classicScenario();
  if (which === "all" || which === "ctf") await ctfScenario();
  console.log("\nE2E OK");
  process.exit(0);
} catch (error) {
  console.error("\nE2E FAILED:", error.message);
  process.exit(1);
}
