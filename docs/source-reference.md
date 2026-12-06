# Tank Mini-Game — Reverse-Engineered Reference

Reference for porting the tank mini-game from **2 3 4 Player Games** (`data.win`, package `com.ction.playergames`) to the Rust server.

- **Source artifact:** `E:\projects\Mini-Tank\data.win`
- **Extraction:** UndertaleModTool CLI `0.9.2.0` (`UndertaleModCli dump data.win -v -c <entry>`) + direct parsing of `ROOM`, `OBJT`, `SPRT`, `TPAG` chunks.
- **Scope:** tank mini-game only. Snake, Hand, Football, Skating, Sumo, Cat and the Cup shell are out of scope except where they define tank flow.
- **No Rust code was executed** and no Rust source was modified for this document.

> **Reference only.** This file records mechanics for the rework. Do not reuse the reference game's map coordinates, sprite/audio names, layouts, or other shipped data. MiniTank Arena maps, art, audio, and naming are original.

---

## TL;DR

The source tank game has **one combat ruleset**:

> 2–4 players, free-for-all, last tank alive wins, one bullet = one kill, no respawn, no timer.

“Settings” are only:

1. **Player count:** 2, 3 or 4.
2. **Map:** `rmTank1`, `rmTank2`, `rmTank3`.
3. **Cup context:** same round rules, but placement awards tournament points.

There is **no capture-the-flag, no team mode, no deathmatch score limit, no loadout, no pickups, and no other tank mode** anywhere in `data.win`.

---

## 1. Modes and settings (direct answer)

### 1.1 What the tank menu exposes

| Menu | Instances | Function |
|---|---|---|
| `rmTankMenu` | 3× `objPlayerSelect` at `(144,192)`, `(504,192)`, `(864,192)`; `objHome` at `(640,640)` | choose 2 / 3 / 4 players |
| `rmTankMap` | 3× `objMap` at `(144,192)`, `(504,192)`, `(864,192)`; `objHome` at `(640,640)` | choose map 1 / 2 / 3 |

Both tank menus use `objHome` (object index 5). `objHome.Mouse_7` always plays `sfxClick` and goes to `rmGameSelect`:

```gml
// objHome.Mouse_7
audio_play_sound(sfxClick, 1, false);
room_goto(rmGameSelect);
```

The gameplay rooms use a different object, `objHomeTanks`, as their in-match home button (sprite `sprHomeG1`, 100×98). It is placed once in every tank room:

| Room | `objHomeTanks` position |
|---|---|
| `rmTank1` | `(56, 352)` |
| `rmTank2` | `(64, 384)` |
| `rmTank3` | `(55, 386)` |
| `rmTankCup` | `(56, 352)` |

`objHomeTanks.Mouse_7` is cup-aware, so the same button exits to the map picker in a normal game and to the game select in a Cup:

```gml
// objHomeTanks.Mouse_7
if (global.cup == 1) room_goto(rmGameSelect);
else                 room_goto(rmTankMap);
```

So `objHomeTanks` is live code, not dead code. Only `rmTank4` and `rmTank1old` are unused.

`objPlayerSelect.Mouse_7` sets `global.players = 2/3/4`, then goes to `rmTankMap`.
`objMap.Mouse_7` switches on `image_index`:

```gml
case 0: room_goto(rmTank1); break;
case 1: room_goto(rmTank2); break;
case 2: room_goto(rmTank3); break;
case 3: room_goto(rmTank4); break;   // rmTank4 does not exist in this data file
```

So the menu has three playable maps. The fourth map slot is dead code in this build.
`rmTank1old` exists but is never referenced by any code entry; it is a 1024×768 legacy room.

### 1.2 The only two rule contexts

| Context | Rooms | Rules |
|---|---|---|
| **Standard** | `rmTank1/2/3` | 4-color FFA, last survivor, no points beyond the winner screen |
| **Cup** | `rmTankCup` | same combat, but each placement writes points to `global.playerN` for the tournament |

Cup is **not a different combat mode**. It uses the same one-hit, last-survivor round. It only changes what happens when a tank dies.

### 1.3 Cup tournament context

`objCupGameControl.Create` sets:

```gml
global.cup  = 1;
global.cup1 = 1; global.cup2 = 1; global.cup3 = 1; global.cup4 = 1;
global.player1 = 0; ... global.player4 = 0;
```

The Cup controller picks three distinct mini-games from:

| Room index | Room |
|---|---|
| 24 | `rmSnakeCup` |
| 25 | `rmCatCup` |
| 26 | `rmTankCup` |
| 27 | `rmSumoCup` |
| 28 | `rmSkateCup` |

Tank Cup is room 26. Each Cup game writes `global.playerN`, the Cup score UI converts it to `global.pNcupscore` (`0→0, 1→+1, 2→+2, 3→+3, 4→+3`).

The Cup exit path is the in-room `objHomeTanks` button described in §1.1: since `global.cup == 1` during a Cup, pressing it goes straight to `rmGameSelect` instead of `rmTankMap`. In a normal game it returns to the map picker.

### 1.4 What this means for the Rust port

The Rust `GameMode` enum currently has:

```rust
pub enum GameMode {
    Deathmatch,
    CaptureTheFlag,
}
```

For a faithful port, the tank game needs:

```rust
pub enum RoundMode {
    Standard, // FFA last-survivor round
    Cup,      // same round + placement points
}
```

`CaptureTheFlag` has **no counterpart** in the source tank game. It can stay as an original Rust extra, but it should not be described as a port of this mini-game. Likewise, the current Rust “Deathmatch” is team-based first-to-10 kills, which is not the source deathmatch (see §9).

---

## 2. Room and flow

### 2.1 Standard flow

```
rmGameSelect (tank icon)
  └─ rmTankMenu        choose 2/3/4 players
       └─ rmTankMap    choose map
            └─ rmTank1 | rmTank2 | rmTank3
                 ├─ home button (objHomeTanks) → rmTankMap
                 └─ winner screen
                      ├─ Play  → room_restart()   (same map, fresh round)
                      └─ Menu  → rmGameSelect
```

### 2.2 Cup flow

```
rmCupMenu → rmCupGameSelect → rmCup (Cup hub)
  └─ objCupGameControl picks 3 distinct mini-games
       └─ rmTankCup (room 26)
            └─ objCupWinner → rmCup scores → next Cup game
```

### 2.3 Round end

- Winner object is created by the control object when the death count reaches the threshold.
- `objWinner.Create` stops audio, scale-tweens, sets `alarm[0] = 15`, plays `sfxWinner`.
- After three tweens (45 ticks), `objWinner.Alarm_0` sets `objPlay.alarm[0] = 1`, `objMenu.alarm[0] = 1`, creates `obj_banner`.
- `objPlay.Mouse_7` → `room_restart()`.
- `objMenu.Mouse_7` → `room_goto(rmGameSelect)`.

There is no automatic rematch, no lobby, and no per-round score screen.

---

## 3. Controls

### 3.1 One button per player

| Color | Player | Object | Key | Key code |
|---|---|---|---|---|
| Red | P1 | `objSplayer1` | `U` | 85 |
| Blue | P2 | `objSplayer2` | `I` | 73 |
| Green | P3 | `objTankGreen` | `P` | 80 |
| Yellow | P4 | `objTankYellow` | `O` | 79 |

One button does everything:

| Input | Result |
|---|---|
| **Pressed** (edge) | fire one bullet, play shoot sound, spawn muzzle flare |
| **Held** | apply forward force, lock rotation, loop drive sound |
| **Not held** | unlock rotation, spin ±7° this tick, zero velocity |
| **Released** (edge) | flip spin direction for next idle period |

On the press tick, both “pressed” and “held” are true, so the tank fires **and** starts thrusting on the same tick. On the release tick, both “not held” and “released” run, so the tank stops, rotates one step, then flips direction.

### 3.2 Exact GML (Red; other tanks identical except key, bullet, sound)

```gml
if (dead == 0)
{
    if (keyboard_check_pressed(ord("U")))
    {
        bulletred = instance_create(x, y, objBulletShooter);
        with (bulletred)
        {
            phy_rotation = other.phy_rotation;
            ldx = lengthdir_x(40, -phy_rotation - 90);
            ldy = lengthdir_y(40, -phy_rotation - 90);
            physics_apply_impulse(x, y, ldx, ldy);
        }
        audio_play_sound(sfxShoot, 1, false);
        instance_create(x, y, objFlare);
    }

    if (keyboard_check(ord("U")))
    {
        physics_apply_local_force(0, 0, 0, 1200);
        phy_fixed_rotation = 1;
        if (!audio_is_playing(sfxDrive))
            audio_play_sound(sfxDrive, 1, true);
    }

    if (!keyboard_check(ord("U")))
    {
        phy_fixed_rotation = 0;
        if (rot == 1) phy_rotation += 7;
        else          phy_rotation -= 7;
        phy_speed_y = 0;
        phy_speed_x = 0;
        audio_stop_sound(sfxDrive);
    }

    if (keyboard_check_released(ord("U")))
    {
        rot = !rot;
    }
}
```

### 3.3 Behavioural consequences

- **No aim input.** The tank spins automatically while idle; the player only chooses *when* to lock the current angle.
- **No fire cooldown.** Fire rate is limited by how fast the player can tap. Holding the button does not autofire.
- **Tap = shot + small nudge.** Release immediately cancels velocity, so tapping does not build speed.
- **Spin alternates.** Each release flips `rot`, so idle rotation reverses direction.
- Dead tanks ignore input completely.

### 3.4 Touch buttons (`butPlayer1`–`butPlayer4`)

The mobile build adds four on-screen touch zones that inject the same key codes, so the tank code does not change between keyboard and touch:

| Object | Room position | Virtual key | Maps to |
|---|---|---|---|
| `butPlayer1` | `(0, 570)` | 85 | `U` (Red) |
| `butPlayer2` | `(1130, 0)` | 73 | `I` (Blue) |
| `butPlayer3` | `(1130, 570)` | 80 | `P` (Green) |
| `butPlayer4` | `(0, 0)` | 79 | `O` (Yellow) |

`butPlayerN.Create` calls `virtual_key_add` with a zone sized from the display:

```gml
height  = display_get_height();
height1 = display_get_height() / 2.7;
width   = display_get_width()  / 2.7;
width1  = display_get_width();
key_P1  = virtual_key_add(width1 - width1, height - height1, width, height1, 85);
```

`butPlayerN.Step` only animates the button: it sets `image_index = 1` while its key is held, else `0`. All gameplay logic stays in the tank objects.

---

## 4. Tank physics

### 4.1 Sprite and shape

| Property | Value |
|---|---|
| Sprites | `sprTankRed` 49, `sprTankGreen` 50, `sprTankYellow` 51, `sprTankBlue` 52 |
| Size | 40 × 44 px |
| Origin | `(20, 44)` — bottom-center, at the muzzle |
| Physics shape | circle, radius **22** |
| Density | **1.0** |
| Restitution | **0.1** |
| Linear damping | **5.0** |
| Angular damping | **0.1** |
| Friction | **0.2** |
| Fixed rotation | initial off; **on while driving** |

The sprite’s barrel points **down** in image space. At `phy_rotation = 0` the tank faces down. The bullet direction formula `-phy_rotation - 90` also points down at rotation 0, so **bullet direction and drive direction are the same axis**.

In screen coordinates (x right, y down), with `r = phy_rotation` in degrees:

```
forward = (dx, dy) = (-sin(r), cos(r))
```

- `r = 0` → `(0, +1)` = down.
- `r = 90` → `(-1, 0)` = left.
- Positive `phy_rotation` therefore rotates the nose clockwise on screen.

### 4.2 Movement model

While held:

- Force `1200 N` applied at local `(0, 1200)` — pure forward thrust.
- Rotation fixed; no torque.
- Box2D mass: circle radius 22 px at 10 px/m → radius 2.2 m → area ≈ `15.2 m²`; density `1.0` → mass ≈ `15.2 kg`.
- Acceleration ≈ `1200 / 15.2 ≈ 79 m/s² ≈ 790 px/s²`.
- Linear damping `5.0 /s` → terminal speed ≈ `79 / 5 ≈ 15.8 m/s ≈ 158 px/s ≈ 5.2 px/tick`.

On release:

- `phy_speed_x = 0`, `phy_speed_y = 0` → instant stop, no drift.
- Rotation resumes; `7°` per tick = `210°/s`; full turn ≈ 1.71 s.

A faithful discrete approximation at 30 Hz:

```text
v += forward * 26.3 px/tick      // 790 px/s² / 30
v *= 0.857                       // 1 / (1 + 5.0/30)
on release: v = 0
```

This is only for feel; the authoritative values are the force/damping/mass above.

### 4.3 Tank vs tank

`objPlayerShooter` is the parent of all four tanks. Its collision events with:

- `objPlayerShooter` (31),
- `objTree1` (42),
- `objWall` (45),
- `objFurneture` (27),

are **empty**. Tank-vs-tank is pure physics: both bodies are dynamic, density 1.0, restitution 0.1. They push each other; no damage, no code.

---

## 5. Firing and projectiles

### 5.1 Bullet objects

| Color | Object | Sprite | Size |
|---|---|---|---|
| Red | `objBulletShooter` | `sprBulletRed` 45 | 20 × 34 |
| Blue | `objBulletShooter2` | `sprBulletBlue` 46 | 20 × 34 |
| Yellow | `objBulletYellow` | `sprBulletYellow` 47 | 20 × 34 |
| Green | `objBulletGreen` | `sprBulletGreen` 48 | 20 × 34 |

- Sprite origin: `(10, 34)` — bottom-center, same convention as the tank.
- Physics shape: **box 4 × 4 px**, centered on origin.
- Density `0.5`, restitution `0.1`, linear damping `0.1`, friction `0.2`.
- Impulse `40` along `-phy_rotation - 90`.
- No angular velocity, no gravity.

### 5.2 Effective speed

The 4×4 box at 10 px/m gives mass ≈ `0.08 kg`, so impulse `40` would produce `500 m/s` before clamping. Box2D clamps translation to `2 m` per step (`20 px` at 10 px/m), so the effective speed is about **20 px/tick** (`600 px/s`).

The owner does not hit itself in normal play: the bullet spawns at the muzzle (tank origin) and the first physics step moves it about 20 px, roughly to the edge of the 22 px tank circle. The exact Box2D contact ordering was not runtime-verified; treat the self-hit avoidance as inferred from the spawn point and step distance, not as a measured rule.

### 5.3 Bullet collisions

| Collision | Object | Result |
|---|---|---|
| `objWall` (45) | wall + `objWallOval` (parent 45) | create `objHit`, destroy bullet |
| `objFurneture` (27) | furniture + `objPcouch` (parent 27) | create `objHit`, destroy bullet |
| Outside room (`Other_0`) | — | destroy bullet |
| Tank (`objPlayerShooter` children) | handled **tank-side** | create `objTankHit`, destroy bullet, kill tank |
| Tree (`objTree1/2`) | **no collision event** | bullet passes through |
| Other bullets | **no collision event** | bullets pass through each other |

Tank-side bullet collision (e.g. `objSplayer1.Collision_22/23/24/25`) is the only place a tank dies from a shot. It destroys the bullet, creates `objTankHit` at the bullet position, and runs the death block.

### 5.4 No lifetime

There is no `alarm`, `lifetime`, or range limit on bullets. They exist until they hit a wall/couch/tank or leave the room.

---

## 6. Damage, death, and round scoring

### 6.1 One hit = one kill

There is no HP. A tank that touches any bullet dies immediately. The death block:

```gml
instance_create(other.x, other.y, objTankHit);  // explosion at bullet position
with (other.id) instance_destroy();             // destroy bullet

phy_fixed_rotation = 1;
if (dead == 0)
{
    dead = 1;
    depth = -9;
    sprite_index = sprTankDead;
    image_speed = 0;
    global.red = 0;        // clear this color's alive flag
    alarm[0] = 1;
}
```

- The dead tank **remains in the room** as `sprTankDead` (40×44 physics circle). It still blocks movement and still absorbs bullets (bullets die on it and create another explosion, but `dead == 1` prevents a second death).
- `Alarm_0` increments `global.points` (death counter) and, in Cup mode, records placement.
- No respawn, no health, no invulnerability, no assist credit.

### 6.2 Round thresholds

`global.points` is the **number of deaths this round**, not kills.

| Players | Round ends at | Winner | Draw at |
|---|---|---|---|
| 4 | `points == 3` | last survivor | `points == 4` |
| 3 | `points == 2` | last survivor | `points == 3` |
| 2 | `points == 1` | last survivor | `points == 2` |

Why: the control object for 4 players ends at 3 deaths; 3-player variant at 2; 2-player variant at 1. The draw threshold is one higher, for the case where the last two tanks die on the same tick (`global.points` jumps past the win threshold).

### 6.3 Winner and draw

- Winner check reads the surviving color flag: `global.red == 1`, `global.blue == 1`, etc.
- Winner sprite: `sprWinnerRed`, `sprWinnerBlue`, `sprWinnerYellow`, `sprWinnerGreen`.
- Draw: `sprDraw` at room center; `image_speed = 0`.

### 6.4 Control variants

| Room players | Object created | Round end | Draw |
|---|---|---|---|
| 4 | `objTankControl` | `points == 3` | `points == 4` |
| 3 | `objTankControl3` | `points == 2` | `points == 3` |
| 2 | `objTankControl2` | `points == 1` | `points == 2` |

`objTankControl.Create` downgrades itself:

```gml
if (global.players == 3) { instance_create(x, y, objTankControl3); instance_destroy(); exit; }
if (global.players == 2) { instance_create(x, y, objTankControl2); instance_destroy(); exit; }
```

Cup uses the same pattern with `objTankControlCup → objTankCup2/3`.

### 6.5 Cup placement points

In Cup mode, `Alarm_0` runs first:

```gml
if (global.cup == 1)
{
    switch (global.points)
    {
        case 0: global.player1 = 0; break;
        case 1: global.player1 = 1; break;
        case 2: global.player1 = 2; break;
        case 3: global.player1 = 3; break;
        case 4: global.player1 = 3; break;
    }
}
global.points += 1;
```

So the death order determines placement:

| Players | Deaths award | Survivor bonus | Max Cup points |
|---|---|---|---|
| 4 | 0, 1, 2 | **+3** | 3 |
| 3 | 0, 1 | **+2** | 2 |
| 2 | 0 | **+2** | 2 |

The Cup UI then adds the value to `pNcupscore` (`0→0, 1→+1, 2→+2, 3→+3`).

Note: in a 4-player Cup round the first eliminated gets **0**, second **1**, third **2**, survivor **3**. In 3-player: 0, 1, survivor 2. In 2-player: loser 0, winner 2 (not 1).

---

## 7. Maps

### 7.1 Common room settings

| Property | Value |
|---|---|
| Size | 1280 × 720 |
| Speed | 30 FPS |
| Gravity | `(0, 0)` |
| Meters per pixel | `0.1` |
| Background | `0xC0C0C0` |
| View bounds | `(0, 0, 1024, 768)` |
| Flags | clear background |

Walls exist at negative/edge coordinates, e.g. `(-32, 0)`, `(0, -32)`, `(1280, 0)`, `(0, 720)`, forming a closed border. The playable area is the 1280×720 room.

### 7.2 Spawns

| Room | Red P1 | Blue P2 | Green P3 | Yellow P4 |
|---|---|---|---|---|
| `rmTank1` | `(272, 624)` | `(1008, 112)` | `(1032, 664)` | `(224, 192)` |
| `rmTank2` | `(448, 528)` | `(832, 160)` | `(928, 544)` | `(448, 288)` |
| `rmTank3` | `(256, 576)` | `(1024, 208)` | `(1024, 576)` | `(256, 208)` |
| `rmTankCup` | same as `rmTank1` | same as `rmTank1` | same as `rmTank1` | same as `rmTank1` |

2-player games use only Red + Blue. 3-player games use Red + Blue + Green. 4-player games use all four. The unused tanks destroy themselves in `Create` (`global.players < 3/4`).

### 7.3 Exact layouts

Coordinates are instance positions (sprite origins). All four tank rooms use these same object types:
`objWall` = 32×32 static box; `objWallOval` = static circle r=35; `objTree1` = lethal static circle r=24; `objTree2` = lethal static circle; `objPcouch` = 32×32 dynamic box, density 1.8.

#### `rmTank1`

```text
red spawn:    (272,624)
blue spawn:   (1008,112)
green spawn:  (1032,664)
yellow spawn: (224,192)

walls (16):
(0,720), (0,-32), (1280,0), (-32,0), (0,96), (64,64), (96,0), (1152,0),
(0,592), (64,624), (96,656), (1216,592), (1184,624), (1152,656), (1184,64), (1216,96)

ovals (19):
(282,219), (48,336), (416,152), (640,32), (928,160), (1060,544), (922,607),
(475,606), (639,682), (272,480), (260,510), (992,360), (1040,344), (1080,368),
(283,501), (1048,368), (72,344), (64,384), (32,384)

tree1 (17):
(346,112), (208,248), (178,432), (416,496), (464,528), (992,504), (952,544),
(736,592), (480,316), (536,244), (624,336), (900,392), (1152,360), (816,80),
(848,128), (992,192), (656,208)

tree2 (4):
(448,688), (352,176), (864,336), (832,400)
```

#### `rmTank2`

```text
red spawn:    (448,528)
blue spawn:   (832,160)
green spawn:  (928,544)
yellow spawn: (448,288)

walls (69):
(-32,0), (0,720), (0,-32), (1280,-17), (160,256), (480,64), (512,0), (672,128),
(800,192), (704,448), (192,480), (288,544), (288,128), (288,160), (256,224),
(864,416), (640,448), (640,288), (672,352), (416,352), (544,288), (512,416),
(448,576), (416,608), (608,640), (0,0), (0,32), (0,64), (0,96), (0,128),
(896,736), (896,704), (928,672), (960,640), (880,736), (992,624), (0,320),
(0,352), (0,384), (0,416), (0,592), (32,592), (64,624), (96,688), (96,656),
(1152,0), (1152,32), (1184,64), (1248,96), (1216,96), (1152,688), (1152,656),
(1184,624), (1216,592), (1248,592), (1088,480), (1056,512), (1056,288),
(1088,288), (1120,288), (1120,320), (1120,352), (1088,352), (1056,352),
(1056,320), (1088,320), (1056,96), (1024,96), (992,96)

tree1 (7):
(512,256), (416,576), (384,368), (608,608), (832,416), (640,256), (960,256)
```

#### `rmTank3`

```text
red spawn:    (256,576)
blue spawn:   (1024,208)
green spawn:  (1024,576)
yellow spawn: (256,208)

walls (24):
(-32,0), (0,720), (0,-32), (1280,0), (1152,0), (1152,32), (1184,64), (1216,96),
(1248,96), (96,656), (96,688), (64,624), (32,592), (0,592), (1152,688),
(1152,656), (1184,624), (1216,592), (1248,592), (0,96), (32,96), (64,64),
(96,32), (96,0)

ovals (12):
(624,672), (648,641), (654,684), (1201,374), (1245,366), (1227,397),
(622,55), (653,68), (643,32), (61,369), (75,393), (35,387)

couches (64):
(256,480), (288,480), (224,480), (192,480), (320,480),
(192,240), (224,240), (256,240), (288,240), (320,240),
(960,480), (992,480), (1024,480), (1056,480),
(960,240), (992,240), (1024,240), (1056,240), (1088,240), (1088,480),
(960,608), (992,608), (1024,608), (1056,608), (1088,608),
(192,608), (224,608), (256,608), (288,608), (320,608),
(352,512), (352,544), (352,576),
(160,512), (160,544), (160,576),
(192,112), (224,112), (256,112), (288,112), (320,112),
(960,112), (992,112), (1024,112), (1056,112), (1088,112),
(352,144), (352,176), (352,208),
(160,144), (160,176), (160,208),
(928,144), (928,176), (928,208),
(1120,144), (1120,176), (1120,208),
(928,512), (928,544), (928,576),
(1120,512), (1120,544), (1120,576)
```

#### `rmTankCup`

Instance-for-instance identical to `rmTank1` except the control object:

- `rmTank1`: `objTankControl` at `(184, 24)`
- `rmTankCup`: `objTankControlCup` at `(172, 52)`

All spawns, walls, ovals, trees, and tree2 positions are the same. The Cup variant is selected by the control object, not by different geometry.

#### `rmTank1old`

Legacy 1024×768 layout. No code entry references it. Not selectable. Do not port.

### 7.4 Collision summary

| Pair | Result |
|---|---|
| Tank ↔ wall / oval | physics block (events empty) |
| Tank ↔ couch | physics block; couch is heavy (density 1.8) |
| Tank ↔ tank | physics push |
| Tank ↔ tree | tank dies, tree destroyed; `objTree1` also spawns `objTreeHit` |
| Tank ↔ bullet | tank dies, bullet destroyed, explosion |
| Bullet ↔ wall / oval | bullet destroyed, `objHit` |
| Bullet ↔ couch / furniture | bullet destroyed, `objHit` |
| Bullet ↔ tree | **passes through** |
| Bullet ↔ bullet | **passes through** |
| Bullet ↔ dead tank | bullet destroyed, explosion; no second death |
| Bullet ↔ room edge | bullet destroyed |

Trees are lethal terrain, not cover. Couches/walls are cover. This is easy to get wrong in a port.

### 7.5 In-room UI instances

Besides terrain and tanks, every tank room contains the same UI objects:

| Object | `rmTank1` / `rmTankCup` | `rmTank2` | `rmTank3` | Role |
|---|---|---|---|---|
| `objHomeTanks` | `(56, 352)` | `(64, 384)` | `(55, 386)` | in-match home button; cup-aware (§1.1) |
| `objStart` | `(640, 360)` | `(640, 360)` | `(640, 360)` | start banner |
| `objPlay` | `(1364, 360)` | `(1364, 360)` | `(1364, 360)` | replay button, moved on-screen by the winner flow |
| `objMenu` | `(-82, 360)` | `(-82, 360)` | `(-82, 360)` | menu button, moved on-screen by the winner flow |
| `butPlayer1` | `(0, 570)` | `(0, 570)` | `(0, 570)` | Red touch zone |
| `butPlayer2` | `(1130, 0)` | `(1130, 0)` | `(1130, 0)` | Blue touch zone |
| `butPlayer3` | `(1130, 570)` | `(1130, 570)` | `(1130, 570)` | Green touch zone |
| `butPlayer4` | `(0, 0)` | `(0, 0)` | `(0, 0)` | Yellow touch zone |
| control | `objTankControl` `(184, 24)` | `objTankControl` `(173, 27)` | `objTankControl` `(168, 23)` | round controller |
| Cup control | `objTankControlCup` `(172, 52)` | — | — | Cup round controller |

---

## 8. Assets and audio

### 8.1 Sprites

| Sprite | Index | Size | Origin |
|---|---|---|---|
| `sprTankRed` | 49 | 40×44 | (20,44) |
| `sprTankGreen` | 50 | 40×44 | (20,44) |
| `sprTankYellow` | 51 | 40×44 | (20,44) |
| `sprTankBlue` | 52 | 40×44 | (20,44) |
| `sprTankDead` | — | 40×44 | (20,44) |
| `sprBulletRed` | 45 | 20×34 | (10,34) |
| `sprWall` | 58 | 32×32 | (0,0) |
| `sprWallOval` | 64 | 70×70 | (35,35) |
| `sprTree1` | 61 | 61×61 | (30,30) |
| `sprTree2` | 60 | 44×43 | (22,21) |
| `sprTankHit` | 59 | 75×75 | (37,37) |
| `sprImpact` | 54 | 52×54 | (26,27) |
| `sprHomeG1` | 120 | 100×98 | — |

Tank art faces down at rotation 0; origin is at the muzzle. This is why bullets spawn exactly at `(x, y)`.

### 8.2 Audio

| Name | Use |
|---|---|
| `sfxShoot` | every shot |
| `sfxDrive` | Red drive loop |
| `sfxDrive2` | Blue drive loop (pitch 1.1) |
| `sfxDrive3` | Green drive loop |
| `sfxDrive4` | Yellow drive loop |
| `sfxTankExplo` | tank explosion (`objTankHit`) |
| `sfxWinner` | winner screen |
| `sfxStart` | round start banner |
| `sfxClick` | menu click |
| `musicTanks` | looping tank music |

The Rust server does not render; these names matter only if the client uses source asset names.

---

## 9. Current Rust vs source

| Area | Source truth | Current Rust | Action |
|---|---|---|---|
| Tick | 30 FPS | `TICK_RATE_HZ=30` | keep |
| Arena | 1280×720 | 800×600 (`map.rs`) | replace |
| Players | 2–4 FFA colors | 2 teams, up to 6 | replace |
| Spawns | 4 fixed per map | 2 team zones | replace |
| Input | 1 button: press/hold/release | rotate + move + fire | rewrite |
| Rotation | auto ±7°/tick, flips on release | client rotation input | rewrite |
| Movement | force 1200, damping 5, stop on release | constant 3 px/tick | rewrite |
| Fire | press-edge, no cooldown | held, 10/5-tick cooldown | rewrite |
| Projectile | impulse 40, ~20 px/tick, no lifetime | 8 px/tick, 90 ticks | rewrite |
| Damage | one hit = death | 100 HP, 25 damage | remove HP |
| Death | wreck stays, no respawn | 180-tick respawn | remove respawn |
| Win | last survivor, deaths `N-1` | first team to 10 kills | rewrite |
| Draw | all dead same tick | none | add |
| Round reset | `room_restart()` | none | add |
| Countdown | none (1 s banner) | 5 s countdown | remove or optional |
| Walls | static physics, bullets blocked | `collision.rs` empty | add |
| Trees | kill tanks, bullets pass | none | add |
| Couches | heavy static, bullets blocked | none | add |
| Maps | 3 exact layouts | 2 arbitrary layouts | import |
| CTF | **does not exist** | full mode | keep as extra or drop |
| Power-ups | **do not exist** | 3 kinds, unused | drop for port |
| Bots | **do not exist** | disconnect bot | keep as server extra |
| Cup | placement points | none | add |

### 9.1 What “Deathmatch” means in each

| | Source | Rust |
|---|---|---|
| Team model | 4-color FFA | Red vs Blue |
| Life model | one hit, no respawn | 100 HP, respawn |
| Round end | `N-1` deaths | first team to 10 kills |
| Match structure | single round, room restart | continuous match |
| Score | death counter for round flow | team kill counter |

If the Rust mode keeps the name `Deathmatch`, it still needs the source life/round rules to be a port.

---

## 10. Port checklist

1. **Mode model**
   - Replace `GameMode::{Deathmatch, CaptureTheFlag}` with a tank round mode:
     `RoundMode::{Standard, Cup}`.
   - Keep CTF as a separate optional mode only if desired; it is not source content.

2. **Player model**
   - Remove `health`, `max_health`, `respawn_ticks`, shield/fire-rate/multi-shot fields for the tank mode.
   - Add: `color` (Red/Blue/Green/Yellow), `alive`, `spin_dir` (+1/−1), `velocity` (or physics body).
   - Keep `kills/deaths` only for stats; round flow uses a death counter.

3. **Input**
   - Client sends one button state per player per tick.
   - Server derives `pressed`, `held`, `released` edges.
   - Ensure edge detection is tick-accurate; do not use client-side cooldowns.

4. **Movement**
   - Idle: `rotation += 7 * spin_dir`; `velocity = 0`.
   - Held: `velocity += forward * 26.3`; `velocity *= 0.857`; rotation locked.
   - Released: `velocity = 0`; `spin_dir *= -1`.
   - `forward = (-sin(rotation), cos(rotation))` in screen coordinates.

5. **Firing**
   - On press edge: spawn bullet at tank position, direction = forward, speed ≈ 20 px/tick.
   - No cooldown, no lifetime, no gravity.
   - Bullet dies on wall/oval/couch/tank/room edge; passes through trees and other bullets.

6. **Damage and round**
   - Bullet hit → tank dead, bullet gone, explosion event.
   - Dead tank remains as a static/dynamic wreck that blocks and absorbs bullets.
   - `deaths += 1`; end at `players - 1`; draw at `players`.
   - No respawn. Restart recreates the room state.

7. **Cup**
   - On death, record placement: death order 0, 1, 2; survivor bonus +3 (4p) / +2 (3p/2p).
   - Feed `playerN` into the Cup score layer.

8. **Maps**
   - Import the exact coordinates from §7.
   - Implement circle-vs-box and circle-vs-circle collision for walls, ovals, trees, couches.
   - Spawn only the colors for the current player count.

9. **Assets**
   - Server-side authoritative simulation does not need sprites/audio.
   - If the client uses source names, keep `sprTank*`, `sprBullet*`, `sprWall*`, `sfxShoot`, `musicTanks`, etc.

---

## 11. Verification notes and open items

- **Confirmed by GML:** controls, fire impulse, one-hit death, no respawn, round thresholds, Cup points, map instance layouts, physics values, sprite sizes/origins.
- **Confirmed by room-instance scan:** `objHomeTanks` is present in all four tank gameplay rooms (positions in §1.1 and §7.5); it is the live cup-aware in-match home button. `objHome` is only in the two menu rooms.
- **Derived, not runtime-measured:** tank terminal speed (~5.2 px/tick) and bullet effective speed (~20 px/tick). Both follow from Box2D mass/damping/translation clamp.
- **Unused/legacy:** `rmTank1old`, the `rmTank4` map slot, and `rmTankCup` geometry duplication.
- **`objTankControl_Alarm_1`** has no visible code entry despite `alarm[1] = 10` in the 2/3-player variants. The visible transition is handled by the winner/banner flow, so this is not blocking.
- **Sprite orientation:** verified by exporting `sprTankRed` — barrel points down, origin at the muzzle. Bullet direction and thrust are the same axis.

---

## Appendix A — Object index map used by events

| Index | Object |
|---|---|
| 21 | `objHit` |
| 22 | `objBulletShooter` |
| 23 | `objBulletShooter2` |
| 24 | `objBulletYellow` |
| 25 | `objBulletGreen` |
| 26 | `objFlare` |
| 27 | `objFurneture` |
| 28 | `objTankControl` |
| 29 | `objTankControl2` |
| 30 | `objTankControl3` |
| 31 | `objPlayerShooter` |
| 32 | `objSplayer1` |
| 33 | `objTankGreen` |
| 34 | `objTankYellow` |
| 35 | `objSplayer2` |
| 36 | `objImpact` |
| 40 | `objTankHit` |
| 41 | `objTree2` |
| 42 | `objTree1` |
| 43 | `objPcouch` |
| 44 | `objMap` |
| 45 | `objWall` |
| 46 | `objTreeHit` |
| 47 | `objWallOval` |

## Appendix B — Reproduction

```powershell
# decompile a single event or a list (one -c per entry; -v required for this file)
& "$env:TEMP\utmtcli\UndertaleModCli.exe" dump "E:\projects\Mini-Tank\data.win" `
    -v -o "$env:TEMP\utmt_gml" `
    -c gml_Object_objSplayer1_Step_0 `
    -c gml_Object_objSplayer1_Collision_22
```

The file triggers a benign `EXTN` padding warning; without `-v` the CLI aborts.
