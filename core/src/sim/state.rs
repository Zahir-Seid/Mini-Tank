use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::collision::circle_circle;
use super::ctf::{Flag, FlagStatus};
use super::map::{GameMap, Obstacle, ObstacleKind, ObstacleShape};
use super::math::{Vec2, forward};
use super::phase::{GamePhase, RoundWinner};
use super::player::{Controller, Input, Player, PlayerStatus};
use super::powerup::{PowerUp, PowerUpKind};
use super::projectile::Bullet;
use super::rng::SplitMix64;
use super::tuning::Tuning;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum GameMode {
    Classic,
    Ctf,
}

/// Client-facing simulation events (FX only; they never feed back into the sim).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GameEvent {
    TankDestroyed {
        player_id: Uuid,
        color_slot: u8,
        position: Vec2,
        killer: Option<Uuid>,
    },
    BulletHit {
        position: Vec2,
    },
    ShieldAbsorbed {
        player_id: Uuid,
    },
    PowerupPicked {
        player_id: Uuid,
        kind: PowerUpKind,
    },
    FlagPicked {
        team: u8,
        player_id: Uuid,
    },
    FlagDropped {
        team: u8,
        position: Vec2,
    },
    FlagReturned {
        team: u8,
    },
    FlagCaptured {
        team: u8,
    },
    RoundOver {
        winner: RoundWinner,
    },
    MatchOver {
        winner: RoundWinner,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PendingInput {
    pub player_id: Uuid,
    pub input: Input,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GameState {
    pub tick: u64,
    pub phase: GamePhase,
    pub mode: GameMode,
    pub map: GameMap,
    pub tuning: Tuning,
    pub players: Vec<Player>,
    pub bullets: Vec<Bullet>,
    pub powerups: Vec<PowerUp>,
    pub flags: Vec<Flag>,
    pub obstacles: Vec<Obstacle>,
    pub rng: SplitMix64,
    pub next_entity_id: u32,
    pub round: u32,
    /// Round wins per color slot (Classic).
    pub round_wins: Vec<u32>,
    /// Captures per team (CTF).
    pub captures: Vec<u32>,
    pub ctf_ticks: u32,
    pub powerups_enabled: bool,
    pub events: Vec<GameEvent>,
    #[serde(skip)]
    pub pending_inputs: Vec<PendingInput>,
}

impl GameState {
    /// Convenience constructor for tests; production code chooses power-ups
    /// explicitly through `with_powerups`.
    #[cfg(test)]
    pub fn new(mode: GameMode, map: GameMap, tuning: Tuning, seed: u64) -> Self {
        Self::with_powerups(mode, map, tuning, seed, true)
    }

    pub fn with_powerups(
        mode: GameMode,
        map: GameMap,
        tuning: Tuning,
        seed: u64,
        powerups_enabled: bool,
    ) -> Self {
        let mut rng = SplitMix64::new(seed);

        let mut obstacles = map.obstacles.clone();
        let mut next_entity_id = 1u32;
        for obstacle in &mut obstacles {
            obstacle.id = next_entity_id;
            next_entity_id += 1;
            if obstacle.is_crate() {
                obstacle.hits_remaining = tuning.crate_hits;
            }
        }

        let mut powerups = Vec::new();
        if powerups_enabled {
            for spot in &map.powerup_spots {
                let kind = PowerUpKind::random(&mut rng);
                powerups.push(PowerUp::new(next_entity_id, kind, *spot));
                next_entity_id += 1;
            }
        }

        let flags = if mode == GameMode::Ctf {
            vec![
                Flag::new(0, map.flag_base(0)),
                Flag::new(1, map.flag_base(1)),
            ]
        } else {
            Vec::new()
        };

        let color_slots = tuning.color_slots as usize;

        Self {
            tick: 0,
            phase: GamePhase::Waiting,
            mode,
            map,
            tuning,
            players: Vec::new(),
            bullets: Vec::new(),
            powerups,
            flags,
            obstacles,
            rng,
            next_entity_id,
            round: 1,
            round_wins: vec![0; color_slots],
            captures: vec![0; 2],
            ctf_ticks: 0,
            powerups_enabled,
            events: Vec::new(),
            pending_inputs: Vec::new(),
        }
    }

    pub fn add_player(&mut self, mut player: Player) {
        player.position = match self.mode {
            GameMode::Classic => self.map.spawn_for_slot(player.color_slot),
            GameMode::Ctf => {
                let team = player.team.unwrap_or(0);
                let index = self.players.iter().filter(|p| p.team == Some(team)).count();
                self.map.team_spawn(team, index)
            }
        };
        self.players.push(player);
    }

    /// Queue one input sample per player. A newer sample replaces an older
    /// one for the same player, matching the one-input-per-tick rule.
    pub fn queue_input(&mut self, player_id: Uuid, input: Input) {
        if let Some(pending) = self
            .pending_inputs
            .iter_mut()
            .find(|p| p.player_id == player_id)
        {
            pending.input = input;
        } else {
            self.pending_inputs.push(PendingInput { player_id, input });
        }
    }

    pub fn start_countdown(&mut self) {
        if self.phase.is_waiting() {
            self.phase = GamePhase::Countdown {
                ticks_remaining: self.tuning.countdown_ticks,
            };
        }
    }

    pub fn get_player(&self, id: Uuid) -> Option<&Player> {
        self.players.iter().find(|p| p.id == id)
    }

    pub fn get_player_mut(&mut self, id: Uuid) -> Option<&mut Player> {
        self.players.iter_mut().find(|p| p.id == id)
    }

    /// Deterministic ordering key for pending inputs: color slot first,
    /// player id only as a tie-breaker.
    fn input_order_key(&self, player_id: Uuid) -> (u8, Uuid) {
        self.players
            .iter()
            .find(|p| p.id == player_id)
            .map(|p| (p.color_slot, p.id))
            .unwrap_or((u8::MAX, player_id))
    }

    /// Master update. Deterministic: no async, no I/O, no wall clock, no `rand`.
    pub fn step(&mut self) {
        match self.phase.clone() {
            GamePhase::Waiting => {}
            GamePhase::Countdown { ticks_remaining } => {
                let remaining = ticks_remaining.saturating_sub(1);
                if remaining == 0 {
                    self.phase = GamePhase::InProgress;
                } else {
                    self.phase = GamePhase::Countdown {
                        ticks_remaining: remaining,
                    };
                }
            }
            GamePhase::InProgress => self.tick_in_progress(),
            GamePhase::RoundOver {
                winner,
                ticks_remaining,
            } => {
                let remaining = ticks_remaining.saturating_sub(1);
                if remaining == 0 {
                    self.after_round_over(winner);
                } else {
                    self.phase = GamePhase::RoundOver {
                        winner,
                        ticks_remaining: remaining,
                    };
                }
            }
            GamePhase::MatchOver { .. } => {}
        }
        self.tick += 1;
    }

    fn tick_in_progress(&mut self) {
        let (fires, releases) = self.apply_inputs();
        self.move_tanks(&releases);
        self.spawn_bullets(fires);
        self.move_bullets();
        self.resolve_hazards();
        self.collect_powerups();
        self.resolve_flags();
        self.tick_timers();
        self.check_round_end();
    }

    // ------------------------------------------------------------------
    // 1. inputs
    // ------------------------------------------------------------------

    /// Returns `(fire_intents, release_intents)` as player indices.
    fn apply_inputs(&mut self) -> (Vec<usize>, Vec<usize>) {
        // A connection that stops sending input must not keep driving the
        // tank forever: clear `held` after the timeout.
        let timeout = self.tuning.input_timeout_ticks;
        for player in &mut self.players {
            player.input_age = player.input_age.saturating_add(1);
            if player.input_age >= timeout {
                player.held = false;
            }
        }

        let mut pending = std::mem::take(&mut self.pending_inputs);
        pending.sort_by_key(|item| self.input_order_key(item.player_id));
        let mut fires = Vec::new();
        let mut releases = Vec::new();

        for item in pending {
            let Some(idx) = self.players.iter().position(|p| p.id == item.player_id) else {
                continue;
            };
            let player = &mut self.players[idx];
            let was_held = player.held;
            let released = was_held && !item.input.button;
            let alive = player.is_alive();
            let fire = player.apply_input(item.input.button, item.input.press_seq);

            if released {
                releases.push(idx);
            }
            if fire && alive {
                fires.push(idx);
            }
        }

        (fires, releases)
    }

    // ------------------------------------------------------------------
    // 2. movement + spin
    // ------------------------------------------------------------------

    fn move_tanks(&mut self, releases: &[usize]) {
        let tuning = self.tuning.clone();

        for player in self.players.iter_mut() {
            if !player.is_alive() {
                continue;
            }
            let speed = if player.carrying_flag.is_some() {
                tuning.flag_speed_factor
            } else {
                1.0
            };
            player.step_movement(&tuning, speed);
        }

        // Release flips spin after the idle rotation of this tick.
        for &i in releases {
            if self.players[i].is_alive() {
                self.players[i].on_release();
            }
        }

        for player in self.players.iter_mut() {
            if player.is_alive() {
                let v = player.velocity;
                player.position += v;
            }
        }

        self.clamp_to_arena(&tuning);

        for _ in 0..tuning.collision_iterations.max(1) {
            self.resolve_obstacle_collisions(&tuning);
            self.resolve_tank_collisions(&tuning);
            self.clamp_to_arena(&tuning);
        }

        // Tank-tank separation can push a tank into geometry. One final
        // obstacle pass guarantees nobody ends the tick embedded in a wall.
        self.resolve_obstacle_collisions(&tuning);
        self.clamp_to_arena(&tuning);
    }

    fn resolve_obstacle_collisions(&mut self, tuning: &Tuning) {
        for i in 0..self.players.len() {
            if !self.players[i].is_alive() {
                continue;
            }
            for oi in 0..self.obstacles.len() {
                if !self.obstacles[oi].blocks_tanks() {
                    continue;
                }
                if let Some(contact) =
                    self.obstacles[oi].contact(self.players[i].position, tuning.tank_radius)
                {
                    self.players[i].position += contact.normal * contact.penetration;
                    contact.slide_velocity(&mut self.players[i].velocity);
                }
            }
        }
    }

    fn resolve_tank_collisions(&mut self, tuning: &Tuning) {
        for i in 0..self.players.len() {
            for j in (i + 1)..self.players.len() {
                let solid_i = self.players[i].is_alive()
                    || (self.mode == GameMode::Classic && self.players[i].is_wreck());
                let solid_j = self.players[j].is_alive()
                    || (self.mode == GameMode::Classic && self.players[j].is_wreck());
                if !solid_i && !solid_j {
                    continue;
                }
                if let Some(contact) = circle_circle(
                    self.players[i].position,
                    tuning.tank_radius,
                    self.players[j].position,
                    tuning.tank_radius,
                ) {
                    // Wrecks are immovable: a tank-wreck pair moves only the
                    // tank. Two live tanks split the correction evenly.
                    let wreck_i = solid_i && self.players[i].is_wreck();
                    let wreck_j = solid_j && self.players[j].is_wreck();
                    if wreck_i && wreck_j {
                        continue;
                    } else if wreck_i {
                        self.players[j].position -= contact.normal * contact.penetration;
                    } else if wreck_j {
                        self.players[i].position += contact.normal * contact.penetration;
                    } else if solid_i && solid_j {
                        let half = contact.penetration * 0.5;
                        self.players[i].position += contact.normal * half;
                        self.players[j].position -= contact.normal * half;
                    } else if solid_i {
                        self.players[i].position += contact.normal * contact.penetration;
                    } else {
                        self.players[j].position -= contact.normal * contact.penetration;
                    }
                }
            }
        }
    }

    fn clamp_to_arena(&mut self, tuning: &Tuning) {
        let r = tuning.tank_radius;
        let max_x = self.map.width - r;
        let max_y = self.map.height - r;
        for p in &mut self.players {
            if p.is_alive() {
                p.position.x = p.position.x.clamp(r, max_x);
                p.position.y = p.position.y.clamp(r, max_y);
            }
        }
    }

    // ------------------------------------------------------------------
    // 3. shooting
    // ------------------------------------------------------------------

    fn spawn_bullets(&mut self, fires: Vec<usize>) {
        let tuning = self.tuning.clone();

        for idx in fires {
            if self.players[idx].fire_cooldown > 0 {
                continue;
            }
            let (owner, slot, muzzle, direction, multi) = {
                let p = &self.players[idx];
                let dir = forward(p.rotation_deg);
                (
                    p.id,
                    p.color_slot,
                    p.position + dir * tuning.muzzle_offset,
                    dir,
                    p.multi_ticks > 0,
                )
            };

            let offsets: &[f32] = if multi { &[-1.0, 0.0, 1.0] } else { &[0.0] };
            for offset in offsets {
                let dir = direction.rotated_deg(offset * tuning.multishot_spread_deg);
                let id = self.next_entity_id;
                self.next_entity_id += 1;
                self.bullets
                    .push(Bullet::new(id, owner, slot, muzzle, dir, &tuning));
            }

            let cooldown = self.players[idx].fire_cooldown_for(&tuning);
            self.players[idx].fire_cooldown = cooldown;
        }
    }

    // ------------------------------------------------------------------
    // 4. bullets (sub-stepped)
    // ------------------------------------------------------------------

    fn move_bullets(&mut self) {
        let substeps = self.tuning.bullet_substeps.max(1);
        let mut bi = 0;

        while bi < self.bullets.len() {
            let step = self.bullets[bi].velocity * (1.0 / substeps as f32);
            let mut remove = false;

            for _ in 0..substeps {
                self.bullets[bi].advance(step);
                if self.bullet_hits(bi) {
                    remove = true;
                    break;
                }
            }

            if !remove {
                self.bullets[bi].tick_age();
                remove = self.bullets[bi].is_expired();
            }

            if remove {
                self.bullets.remove(bi);
            } else {
                bi += 1;
            }
        }
    }

    /// Returns true when the bullet must be removed.
    fn bullet_hits(&mut self, bi: usize) -> bool {
        let tuning = self.tuning.clone();
        let position = self.bullets[bi].position;
        let owner = self.bullets[bi].owner;
        let immune = self.bullets[bi].is_owner_immune(&tuning);
        let radius = tuning.bullet_radius;
        let shooter_team = self
            .players
            .iter()
            .find(|p| p.id == owner)
            .and_then(|p| p.team);

        if position.x < 0.0
            || position.y < 0.0
            || position.x > self.map.width
            || position.y > self.map.height
        {
            self.events.push(GameEvent::BulletHit { position });
            return true;
        }

        for oi in 0..self.obstacles.len() {
            if !self.obstacles[oi].blocks_bullets() {
                continue;
            }
            if self.obstacles[oi].contact(position, radius).is_none() {
                continue;
            }
            if self.obstacles[oi].is_crate() && tuning.crates_destructible {
                self.obstacles[oi].hits_remaining =
                    self.obstacles[oi].hits_remaining.saturating_sub(1);
                if self.obstacles[oi].hits_remaining == 0 {
                    self.obstacles.remove(oi);
                }
            }
            self.events.push(GameEvent::BulletHit { position });
            return true;
        }

        for pi in 0..self.players.len() {
            let (alive, wreck, id, ppos) = {
                let p = &self.players[pi];
                (
                    p.is_alive(),
                    self.mode == GameMode::Classic && p.is_wreck(),
                    p.id,
                    p.position,
                )
            };
            if !alive && !wreck {
                continue;
            }
            if id == owner && immune {
                continue;
            }
            // Friendly fire is off in CTF: bullets pass through teammates.
            if self.mode == GameMode::Ctf
                && shooter_team.is_some()
                && shooter_team == self.players[pi].team
            {
                continue;
            }
            if circle_circle(position, radius, ppos, tuning.tank_radius).is_none() {
                continue;
            }

            if wreck {
                self.events.push(GameEvent::BulletHit { position });
                return true;
            }

            if self.players[pi].has_shield() {
                self.players[pi].shield_ticks = 0;
                let pid = self.players[pi].id;
                self.events
                    .push(GameEvent::ShieldAbsorbed { player_id: pid });
                return true;
            }

            self.kill_player(pi, Some(owner));
            return true;
        }

        false
    }

    // ------------------------------------------------------------------
    // 5. hazards, pickups
    // ------------------------------------------------------------------

    fn resolve_hazards(&mut self) {
        let tuning = self.tuning.clone();
        let mut deaths = Vec::new();

        for pi in 0..self.players.len() {
            if !self.players[pi].is_alive() {
                continue;
            }
            for obstacle in &self.obstacles {
                if obstacle.is_hazard()
                    && obstacle
                        .contact(self.players[pi].position, tuning.tank_radius)
                        .is_some()
                {
                    deaths.push(pi);
                    break;
                }
            }
        }

        for pi in deaths {
            self.kill_player(pi, None);
        }
    }

    fn collect_powerups(&mut self) {
        if !self.powerups_enabled {
            return;
        }
        let tuning = self.tuning.clone();
        let mut picked: Vec<(usize, usize)> = Vec::new();

        for pi in 0..self.players.len() {
            if !self.players[pi].is_alive() {
                continue;
            }
            for ui in 0..self.powerups.len() {
                if !self.powerups[ui].active {
                    continue;
                }
                if circle_circle(
                    self.players[pi].position,
                    tuning.tank_radius,
                    self.powerups[ui].position,
                    tuning.powerup_pickup_radius,
                )
                .is_some()
                {
                    picked.push((pi, ui));
                }
            }
        }

        for (pi, ui) in picked {
            if !self.powerups[ui].active || !self.players[pi].is_alive() {
                continue;
            }
            let kind = self.powerups[ui].kind;
            match kind {
                PowerUpKind::Shield => self.players[pi].shield_ticks = tuning.shield_max_ticks,
                PowerUpKind::RapidFire => self.players[pi].rapid_ticks = tuning.rapid_ticks,
                PowerUpKind::MultiShot => self.players[pi].multi_ticks = tuning.multi_ticks,
            }
            let player_id = self.players[pi].id;
            {
                let powerup = &mut self.powerups[ui];
                powerup.collect(&tuning, &mut self.rng);
            }
            self.events
                .push(GameEvent::PowerupPicked { player_id, kind });
        }
    }

    /// CTF flags: enemy pickup, teammate return of a dropped flag, and capture
    /// when the carrier touches its own base while its own flag is home.
    fn resolve_flags(&mut self) {
        if self.mode != GameMode::Ctf {
            return;
        }
        let tuning = self.tuning.clone();

        // Process players in color-slot order so simultaneous touches are
        // deterministic regardless of message/join order.
        let mut order: Vec<usize> = (0..self.players.len()).collect();
        order.sort_by_key(|&i| (self.players[i].color_slot, self.players[i].id));

        for pi in order {
            if !self.players[pi].is_alive() {
                continue;
            }
            let player_team = match self.players[pi].team {
                Some(team) => team,
                None => continue,
            };
            let player_id = self.players[pi].id;
            let player_pos = self.players[pi].position;

            // Capture: carrying an enemy flag and touching own base while own
            // flag is at base.
            if let Some(carried_team) = self.players[pi].carrying_flag
                && carried_team != player_team
            {
                let own_at_base = self
                    .flags
                    .iter()
                    .any(|flag| flag.team == player_team && flag.is_at_base());
                let own_base = self.map.flag_base(player_team);
                if own_at_base
                    && circle_circle(
                        player_pos,
                        tuning.tank_radius,
                        own_base,
                        tuning.flag_capture_radius,
                    )
                    .is_some()
                {
                    if let Some(fi) = self.flags.iter().position(|flag| flag.team == carried_team) {
                        self.flags[fi].reset();
                    }
                    self.players[pi].carrying_flag = None;
                    if let Some(captures) = self.captures.get_mut(player_team as usize) {
                        *captures += 1;
                    }
                    self.events
                        .push(GameEvent::FlagCaptured { team: player_team });
                    continue;
                }
            }

            for fi in 0..self.flags.len() {
                let flag_team = self.flags[fi].team;
                let (at_base, dropped_pos) = match &self.flags[fi].status {
                    FlagStatus::AtBase => (true, None),
                    FlagStatus::Dropped { position, .. } => (false, Some(*position)),
                    FlagStatus::Carried { .. } => (false, None),
                };

                // Teammate touch returns a dropped own flag instantly.
                if let Some(position) = dropped_pos
                    && flag_team == player_team
                {
                    if circle_circle(
                        player_pos,
                        tuning.tank_radius,
                        position,
                        tuning.flag_pickup_radius,
                    )
                    .is_some()
                    {
                        self.flags[fi].reset();
                        self.events
                            .push(GameEvent::FlagReturned { team: flag_team });
                    }
                    continue;
                }

                // Enemy touch picks up a flag that is at base or dropped.
                if flag_team != player_team
                    && (at_base || dropped_pos.is_some())
                    && self.players[pi].carrying_flag.is_none()
                {
                    let position = dropped_pos.unwrap_or(self.flags[fi].base_position);
                    if circle_circle(
                        player_pos,
                        tuning.tank_radius,
                        position,
                        tuning.flag_pickup_radius,
                    )
                    .is_some()
                    {
                        self.flags[fi].pick_up(player_id);
                        self.players[pi].carrying_flag = Some(flag_team);
                        self.events.push(GameEvent::FlagPicked {
                            team: flag_team,
                            player_id,
                        });
                        break;
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // 6. deaths
    // ------------------------------------------------------------------

    fn kill_player(&mut self, pi: usize, killer: Option<Uuid>) {
        if !self.players[pi].is_alive() {
            return;
        }
        let position = self.players[pi].position;
        let color_slot = self.players[pi].color_slot;
        let player_id = self.players[pi].id;
        let carried = self.players[pi].carrying_flag;
        let respawn = if self.mode == GameMode::Ctf {
            Some(self.tuning.ctf_respawn_ticks)
        } else {
            None
        };
        let return_ticks = self.tuning.flag_return_ticks;

        self.players[pi].kill(respawn);

        if let Some(killer_id) = killer
            && let Some(ki) = self.players.iter().position(|p| p.id == killer_id)
        {
            self.players[ki].kills += 1;
        }

        self.events.push(GameEvent::TankDestroyed {
            player_id,
            color_slot,
            position,
            killer,
        });

        if let Some(team) = carried
            && let Some(fi) = self.flags.iter().position(|f| f.team == team)
        {
            self.flags[fi].drop(position, return_ticks);
            self.events.push(GameEvent::FlagDropped { team, position });
        }
    }

    // ------------------------------------------------------------------
    // 7. timers
    // ------------------------------------------------------------------

    fn tick_timers(&mut self) {
        let tuning = self.tuning.clone();

        for pi in 0..self.players.len() {
            self.players[pi].tick_timers();

            let mut respawn = false;
            if let PlayerStatus::Dead {
                respawn_ticks: Some(n),
            } = &mut self.players[pi].status
            {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    respawn = true;
                }
            }
            if respawn {
                let team = self.players[pi].team.unwrap_or(0);
                let index = self.players[..pi]
                    .iter()
                    .filter(|p| p.team == Some(team))
                    .count();
                let position = self.map.team_spawn(team, index);
                self.players[pi].respawn(position, tuning.ctf_spawn_shield_ticks);
            }
        }

        let rng = &mut self.rng;
        for powerup in &mut self.powerups {
            powerup.tick(rng);
        }

        let mut returned = Vec::new();
        for flag in &mut self.flags {
            if flag.tick_dropped() {
                returned.push(flag.team);
            }
        }
        for team in returned {
            self.events.push(GameEvent::FlagReturned { team });
        }

        if self.mode == GameMode::Ctf {
            self.ctf_ticks = self.ctf_ticks.saturating_add(1);
        }
    }

    // ------------------------------------------------------------------
    // 8. phase transitions
    // ------------------------------------------------------------------

    fn check_round_end(&mut self) {
        if !matches!(self.phase, GamePhase::InProgress) {
            return;
        }

        match self.mode {
            GameMode::Classic => {
                let alive: Vec<u8> = self
                    .players
                    .iter()
                    .filter(|p| p.is_alive())
                    .map(|p| p.color_slot)
                    .collect();

                if alive.len() <= 1 {
                    let winner = if alive.len() == 1 {
                        RoundWinner::Player(alive[0])
                    } else {
                        RoundWinner::Draw
                    };
                    if let RoundWinner::Player(slot) = winner
                        && let Some(wins) = self.round_wins.get_mut(slot as usize)
                    {
                        *wins += 1;
                    }
                    self.end_round(winner);
                }
            }
            GameMode::Ctf => {
                let mut winner = None;
                for (team, captures) in self.captures.iter().enumerate() {
                    if *captures >= self.tuning.ctf_captures_to_win {
                        winner = Some(RoundWinner::Team(team as u8));
                    }
                }
                if winner.is_none() && self.ctf_ticks >= self.tuning.ctf_time_limit_ticks {
                    winner = Some(match self.captures[0].cmp(&self.captures[1]) {
                        std::cmp::Ordering::Greater => RoundWinner::Team(0),
                        std::cmp::Ordering::Less => RoundWinner::Team(1),
                        std::cmp::Ordering::Equal => RoundWinner::Draw,
                    });
                }
                if let Some(winner) = winner {
                    self.end_round(winner);
                }
            }
        }
    }

    fn end_round(&mut self, winner: RoundWinner) {
        self.phase = GamePhase::RoundOver {
            winner,
            ticks_remaining: self.tuning.round_over_ticks,
        };
        self.events.push(GameEvent::RoundOver { winner });
    }

    fn after_round_over(&mut self, winner: RoundWinner) {
        match self.mode {
            GameMode::Ctf => {
                self.phase = GamePhase::MatchOver { winner };
                self.events.push(GameEvent::MatchOver { winner });
            }
            GameMode::Classic => {
                if let Some(match_winner) = self.classic_match_winner() {
                    self.phase = GamePhase::MatchOver {
                        winner: match_winner,
                    };
                    self.events.push(GameEvent::MatchOver {
                        winner: match_winner,
                    });
                } else if self.round >= self.tuning.rounds_to_win * 2 - 1 {
                    // Best-of-N exhausted (draws kept anyone from reaching the
                    // target): award it to the most wins, or call it a draw.
                    let best = self.round_wins.iter().copied().max().unwrap_or(0);
                    let leaders = self.round_wins.iter().filter(|wins| **wins == best).count();
                    let winner = if leaders == 1 {
                        let slot = self
                            .round_wins
                            .iter()
                            .position(|wins| *wins == best)
                            .unwrap_or(0);
                        RoundWinner::Player(slot as u8)
                    } else {
                        RoundWinner::Draw
                    };
                    self.phase = GamePhase::MatchOver { winner };
                    self.events.push(GameEvent::MatchOver { winner });
                } else {
                    self.start_next_round();
                }
            }
        }
    }

    fn classic_match_winner(&self) -> Option<RoundWinner> {
        self.round_wins
            .iter()
            .enumerate()
            .find(|(_, wins)| **wins >= self.tuning.rounds_to_win)
            .map(|(slot, _)| RoundWinner::Player(slot as u8))
    }

    fn start_next_round(&mut self) {
        self.round += 1;
        self.reset_round();
        self.phase = GamePhase::Countdown {
            ticks_remaining: self.tuning.countdown_ticks,
        };
    }

    fn reset_round(&mut self) {
        for i in 0..self.players.len() {
            let position = match self.mode {
                GameMode::Classic => self.map.spawn_for_slot(self.players[i].color_slot),
                GameMode::Ctf => {
                    let team = self.players[i].team.unwrap_or(0);
                    let index = self.players[..i]
                        .iter()
                        .filter(|p| p.team == Some(team))
                        .count();
                    self.map.team_spawn(team, index)
                }
            };
            let player = &mut self.players[i];
            player.position = position;
            player.rotation_deg = 0.0;
            player.velocity = Vec2::ZERO;
            player.held = false;
            player.spin_dir = if player.color_slot.is_multiple_of(2) {
                1
            } else {
                -1
            };
            player.fire_cooldown = 0;
            player.shield_ticks = 0;
            player.rapid_ticks = 0;
            player.multi_ticks = 0;
            player.carrying_flag = None;
            // A missing connection is a connection fact, not a round fact:
            // only a reconnect clears it.
            if !player.is_disconnected() {
                player.status = PlayerStatus::Alive;
            }
        }
        self.bullets.clear();
        let rng = &mut self.rng;
        for powerup in &mut self.powerups {
            powerup.active = true;
            powerup.respawn_ticks = 0;
            powerup.kind = PowerUpKind::random(rng);
        }
        for flag in &mut self.flags {
            flag.reset();
        }
        self.reload_obstacles();
        self.ctf_ticks = 0;
    }

    /// Reset the whole match after a rematch vote passes.
    pub fn reset_match(&mut self) {
        self.round = 1;
        self.round_wins.fill(0);
        self.captures.fill(0);
        self.ctf_ticks = 0;
        self.pending_inputs.clear();
        self.events.clear();
        for player in &mut self.players {
            player.kills = 0;
            player.deaths = 0;
            // `last_press_seq` stays monotonic across rematches: the client
            // keeps incrementing it, and resetting it would let stale
            // presses fire again.
        }
        self.reset_round();
        self.phase = GamePhase::Countdown {
            ticks_remaining: self.tuning.countdown_ticks,
        };
    }

    fn reload_obstacles(&mut self) {
        self.obstacles = self.map.obstacles.clone();
        for obstacle in &mut self.obstacles {
            // Obstacles are entities too: allocate from the shared counter so
            // ids never collide with bullets/power-ups across rounds.
            obstacle.id = self.next_entity_id;
            self.next_entity_id += 1;
            if obstacle.is_crate() {
                obstacle.hits_remaining = self.tuning.crate_hits;
            }
        }
    }

    // ------------------------------------------------------------------
    // Determinism hash
    // ------------------------------------------------------------------

    pub fn state_hash(&self) -> u64 {
        let mut h = StateHasher::new();
        h.u64(self.tick);
        h.u64(self.map.id as u64);
        h.u64(match self.mode {
            GameMode::Classic => 0,
            GameMode::Ctf => 1,
        });
        h.u64(self.powerups_enabled as u64);
        hash_tuning(&mut h, &self.tuning);
        hash_phase(&mut h, &self.phase);
        h.u64(self.round as u64);
        for wins in &self.round_wins {
            h.u64(*wins as u64);
        }
        for captures in &self.captures {
            h.u64(*captures as u64);
        }
        h.u64(self.ctf_ticks as u64);
        h.u64(self.rng.state());
        h.u64(self.next_entity_id as u64);

        h.u64(self.players.len() as u64);
        for p in &self.players {
            h.bytes(p.id.as_bytes());
            h.u64(p.seat as u64);
            h.u64(p.color_slot as u64);
            h.u64(p.team.map(|t| t as u64).unwrap_or(u64::MAX));
            match &p.status {
                PlayerStatus::Alive => h.u64(0),
                PlayerStatus::Dead { respawn_ticks } => {
                    h.u64(1);
                    h.u64(respawn_ticks.map(|n| n as u64).unwrap_or(u64::MAX));
                }
                PlayerStatus::Disconnected => h.u64(2),
            }
            h.u64(match p.controller {
                Controller::Human => 0,
                Controller::Bot => 1,
            });
            h.f32(p.position.x);
            h.f32(p.position.y);
            h.f32(p.rotation_deg);
            h.f32(p.velocity.x);
            h.f32(p.velocity.y);
            h.u64(p.spin_dir as i64 as u64);
            h.u64(p.held as u64);
            h.u64(p.input_age as u64);
            h.u64(p.last_press_seq as u64);
            h.u64(p.fire_cooldown as u64);
            h.u64(p.shield_ticks as u64);
            h.u64(p.rapid_ticks as u64);
            h.u64(p.multi_ticks as u64);
            h.u64(p.kills as u64);
            h.u64(p.deaths as u64);
            h.u64(p.carrying_flag.map(|t| t as u64).unwrap_or(u64::MAX));
        }

        h.u64(self.bullets.len() as u64);
        for b in &self.bullets {
            h.u64(b.id as u64);
            h.bytes(b.owner.as_bytes());
            h.u64(b.owner_slot as u64);
            h.f32(b.position.x);
            h.f32(b.position.y);
            h.f32(b.velocity.x);
            h.f32(b.velocity.y);
            h.u64(b.age as u64);
            h.u64(b.lifetime as u64);
        }

        h.u64(self.powerups.len() as u64);
        for p in &self.powerups {
            h.u64(p.id as u64);
            h.u64(match p.kind {
                PowerUpKind::Shield => 0,
                PowerUpKind::RapidFire => 1,
                PowerUpKind::MultiShot => 2,
            });
            h.f32(p.position.x);
            h.f32(p.position.y);
            h.u64(p.active as u64);
            h.u64(p.respawn_ticks as u64);
        }

        h.u64(self.flags.len() as u64);
        for f in &self.flags {
            h.u64(f.team as u64);
            h.f32(f.base_position.x);
            h.f32(f.base_position.y);
            match &f.status {
                FlagStatus::AtBase => h.u64(0),
                FlagStatus::Carried { by_player } => {
                    h.u64(1);
                    h.bytes(by_player.as_bytes());
                }
                FlagStatus::Dropped {
                    position,
                    return_ticks,
                } => {
                    h.u64(2);
                    h.f32(position.x);
                    h.f32(position.y);
                    h.u64(*return_ticks as u64);
                }
            }
        }

        h.u64(self.obstacles.len() as u64);
        for o in &self.obstacles {
            h.u64(o.id as u64);
            h.u64(match o.kind {
                ObstacleKind::Wall => 0,
                ObstacleKind::Pillar => 1,
                ObstacleKind::Crate => 2,
                ObstacleKind::Hazard => 3,
            });
            match o.shape {
                ObstacleShape::Box { half } => {
                    h.u64(0);
                    h.f32(half.x);
                    h.f32(half.y);
                }
                ObstacleShape::Circle { radius } => {
                    h.u64(1);
                    h.f32(radius);
                }
            }
            h.f32(o.position.x);
            h.f32(o.position.y);
            h.u64(o.hits_remaining as u64);
        }

        h.u64(self.pending_inputs.len() as u64);
        let mut pending: Vec<&PendingInput> = self.pending_inputs.iter().collect();
        pending.sort_by_key(|item| self.input_order_key(item.player_id));
        for item in pending {
            h.bytes(item.player_id.as_bytes());
            h.u64(item.input.button as u64);
            h.u64(item.input.press_seq as u64);
        }

        h.0
    }
}

fn hash_tuning(h: &mut StateHasher, t: &Tuning) {
    h.u64(t.tick_rate_hz as u64);
    h.u64(t.color_slots as u64);
    h.f32(t.tank_radius);
    h.f32(t.rot_step_deg);
    h.f32(t.accel);
    h.f32(t.damping);
    h.u64(t.input_timeout_ticks as u64);
    h.u64(t.fire_cooldown as u64);
    h.u64(t.rapid_fire_cooldown as u64);
    h.f32(t.muzzle_offset);
    h.f32(t.bullet_speed);
    h.f32(t.bullet_radius);
    h.u64(t.bullet_lifetime_ticks as u64);
    h.u64(t.bullet_owner_immunity_ticks as u64);
    h.u64(t.bullet_substeps as u64);
    h.u64(t.shield_max_ticks as u64);
    h.u64(t.rapid_ticks as u64);
    h.u64(t.multi_ticks as u64);
    h.f32(t.multishot_spread_deg);
    h.u64(t.powerup_respawn_min_ticks as u64);
    h.u64(t.powerup_respawn_max_ticks as u64);
    h.f32(t.powerup_pickup_radius);
    h.u64(t.ctf_respawn_ticks as u64);
    h.u64(t.ctf_spawn_shield_ticks as u64);
    h.u64(t.flag_return_ticks as u64);
    h.u64(t.ctf_captures_to_win as u64);
    h.u64(t.ctf_time_limit_ticks as u64);
    h.f32(t.flag_pickup_radius);
    h.f32(t.flag_capture_radius);
    h.f32(t.flag_speed_factor);
    h.u64(t.rounds_to_win as u64);
    h.u64(t.countdown_ticks as u64);
    h.u64(t.round_over_ticks as u64);
    h.u64(t.crate_hits as u64);
    h.u64(t.crates_destructible as u64);
    h.u64(t.collision_iterations as u64);
    h.f32(t.bot.skill);
    h.f32(t.bot.aim_tolerance_deg);
    h.f32(t.bot.aim_tolerance_skill_deg);
    h.f32(t.bot.fire_chance);
    h.f32(t.bot.approach_distance);
    h.f32(t.bot.approach_tolerance_factor);
    h.f32(t.bot.approach_chance);
    h.f32(t.bot.hazard_lookahead);
}

fn hash_phase(h: &mut StateHasher, phase: &GamePhase) {
    match phase {
        GamePhase::Waiting => h.u64(0),
        GamePhase::Countdown { ticks_remaining } => {
            h.u64(1);
            h.u64(*ticks_remaining as u64);
        }
        GamePhase::InProgress => h.u64(2),
        GamePhase::RoundOver {
            winner,
            ticks_remaining,
        } => {
            h.u64(3);
            h.u64(*ticks_remaining as u64);
            hash_winner(h, *winner);
        }
        GamePhase::MatchOver { winner } => {
            h.u64(4);
            hash_winner(h, *winner);
        }
    }
}

fn hash_winner(h: &mut StateHasher, winner: RoundWinner) {
    match winner {
        RoundWinner::Player(slot) => {
            h.u64(0);
            h.u64(slot as u64);
        }
        RoundWinner::Team(team) => {
            h.u64(1);
            h.u64(team as u64);
        }
        RoundWinner::Draw => h.u64(2),
    }
}

/// Small FNV-1a hasher so determinism checks do not depend on `std` hashing.
struct StateHasher(u64);

impl StateHasher {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= b as u64;
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn u64(&mut self, value: u64) {
        self.bytes(&value.to_le_bytes());
    }

    fn f32(&mut self, value: f32) {
        self.u64(value.to_bits() as u64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::map::GameMap;
    use crate::sim::math::forward;

    fn test_map() -> GameMap {
        GameMap {
            id: 99,
            name: "Test Arena".to_string(),
            ctf: false,
            width: 1280.0,
            height: 720.0,
            spawns_by_slot: vec![
                Vec2::new(200.0, 200.0),
                Vec2::new(400.0, 200.0),
                Vec2::new(200.0, 400.0),
                Vec2::new(400.0, 400.0),
            ],
            team_spawns: vec![Vec2::new(100.0, 360.0), Vec2::new(1180.0, 360.0)],
            flag_bases: vec![Vec2::new(80.0, 360.0), Vec2::new(1200.0, 360.0)],
            powerup_spots: vec![Vec2::new(640.0, 360.0)],
            obstacles: vec![],
        }
    }

    fn add_test_players(state: &mut GameState, players: usize) {
        for i in 0..players {
            let player = Player::new(
                Uuid::from_u128(100 + i as u128),
                format!("p{i}"),
                i as u8,
                None,
                Vec2::ZERO,
            );
            state.add_player(player);
        }
    }

    fn test_state_with(players: usize, seed: u64, powerups_enabled: bool) -> GameState {
        let mut state = GameState::with_powerups(
            GameMode::Classic,
            test_map(),
            Tuning::default(),
            seed,
            powerups_enabled,
        );
        add_test_players(&mut state, players);
        state.phase = GamePhase::InProgress;
        state
    }

    fn test_state(players: usize) -> GameState {
        test_state_with(players, 12_345, true)
    }

    #[test]
    fn movement_reaches_terminal_speed_through_step() {
        let mut state = test_state(2);
        let id = state.players[0].id;

        for _ in 0..60 {
            state.queue_input(
                id,
                Input {
                    button: true,
                    press_seq: 1,
                },
            );
            state.step();
        }

        let speed = state.players[0].velocity.length();
        assert!((5.0..=5.4).contains(&speed), "terminal speed was {speed}");
    }

    #[test]
    fn release_stops_and_flips_spin_through_step() {
        let mut state = test_state(2);
        let id = state.players[0].id;

        for _ in 0..10 {
            state.queue_input(
                id,
                Input {
                    button: true,
                    press_seq: 1,
                },
            );
            state.step();
        }

        let spin = state.players[0].spin_dir;
        let bullets_before_release = state.bullets.len();
        state.queue_input(
            id,
            Input {
                button: false,
                press_seq: 1,
            },
        );
        state.step();

        assert_eq!(state.players[0].velocity, Vec2::ZERO);
        assert_eq!(state.players[0].spin_dir, -spin);
        assert_eq!(
            state.bullets.len(),
            bullets_before_release,
            "releasing with the same press_seq must not fire"
        );
    }

    #[test]
    fn press_seq_edge_fires_exactly_once() {
        let mut state = test_state(2);
        let id = state.players[0].id;

        state.queue_input(
            id,
            Input {
                button: true,
                press_seq: 1,
            },
        );
        state.step();
        assert_eq!(state.bullets.len(), 1);

        state.queue_input(
            id,
            Input {
                button: true,
                press_seq: 1,
            },
        );
        state.step();
        assert_eq!(state.bullets.len(), 1, "same press_seq must not fire again");

        for _ in 0..7 {
            state.step();
        }
        state.queue_input(
            id,
            Input {
                button: true,
                press_seq: 2,
            },
        );
        state.step();
        assert_eq!(state.bullets.len(), 2);
    }

    #[test]
    fn bullet_is_blocked_by_wall() {
        let mut state = test_state(2);
        state
            .obstacles
            .push(Obstacle::wall(200.0, 320.0, 80.0, 10.0));
        let id = state.players[0].id;
        state.queue_input(
            id,
            Input {
                button: true,
                press_seq: 1,
            },
        );

        for _ in 0..12 {
            state.step();
        }
        assert!(state.bullets.is_empty(), "bullet should hit the wall");
    }

    #[test]
    fn bullet_passes_through_hazard() {
        let mut state = test_state(2);
        state.obstacles.push(Obstacle::hazard(200.0, 280.0, 30.0));
        let id = state.players[0].id;
        state.queue_input(
            id,
            Input {
                button: true,
                press_seq: 1,
            },
        );
        state.step();
        state.queue_input(
            id,
            Input {
                button: false,
                press_seq: 1,
            },
        );
        for _ in 0..7 {
            state.step();
        }
        assert!(
            state.bullets.iter().any(|b| b.owner == id),
            "bullets must pass through hazards"
        );
    }

    #[test]
    fn hazard_kills_tank() {
        let mut state = test_state(2);
        let position = state.players[0].position;
        state
            .obstacles
            .push(Obstacle::hazard(position.x, position.y, 30.0));

        state.step();
        assert!(state.players[0].is_dead());
    }

    #[test]
    fn simultaneous_last_deaths_is_draw() {
        let mut state = test_state(2);
        let tuning = state.tuning.clone();
        let p0 = state.players[0].clone();
        let p1 = state.players[1].clone();

        state.bullets.push(Bullet::new(
            9001,
            p0.id,
            0,
            p1.position,
            Vec2::new(0.0, 1.0),
            &tuning,
        ));
        state.bullets.push(Bullet::new(
            9002,
            p1.id,
            1,
            p0.position,
            Vec2::new(0.0, 1.0),
            &tuning,
        ));

        state.step();
        assert!(matches!(
            state.phase,
            GamePhase::RoundOver {
                winner: RoundWinner::Draw,
                ..
            }
        ));
    }

    #[test]
    fn deterministic_replay_from_input_log() {
        let mut log: Vec<(u32, usize, Input)> = Vec::new();
        for tick in 0..600u32 {
            if tick % 7 == 0 {
                log.push((
                    tick,
                    0,
                    Input {
                        button: tick % 14 == 0,
                        press_seq: tick / 7 + 1,
                    },
                ));
            }
            if tick % 11 == 0 {
                log.push((
                    tick,
                    1,
                    Input {
                        button: tick % 22 == 0,
                        press_seq: tick / 11 + 1,
                    },
                ));
            }
        }

        fn run(seed: u64, log: &[(u32, usize, Input)]) -> u64 {
            let mut state = test_state(2);
            state.rng = SplitMix64::new(seed);
            let ids: Vec<Uuid> = state.players.iter().map(|p| p.id).collect();
            let mut cursor = 0;

            for tick in 0..600u32 {
                while cursor < log.len() && log[cursor].0 == tick {
                    let (_, player, input) = log[cursor];
                    state.queue_input(ids[player], input);
                    cursor += 1;
                }
                state.step();
            }

            assert!(
                state.powerups.iter().any(|powerup| powerup.active),
                "determinism run should include active power-ups"
            );
            state.state_hash()
        }

        assert_eq!(run(42, &log), run(42, &log));
    }

    #[test]
    fn pending_inputs_affect_state_hash() {
        let mut a = test_state(2);
        let mut b = test_state(2);
        let id = a.players[0].id;

        a.queue_input(
            id,
            Input {
                button: true,
                press_seq: 1,
            },
        );
        b.queue_input(
            id,
            Input {
                button: false,
                press_seq: 1,
            },
        );

        assert_ne!(a.state_hash(), b.state_hash());
    }

    #[test]
    fn pending_input_keeps_latest_per_player() {
        let mut state = test_state(2);
        let id = state.players[0].id;

        state.queue_input(
            id,
            Input {
                button: true,
                press_seq: 1,
            },
        );
        state.queue_input(
            id,
            Input {
                button: false,
                press_seq: 2,
            },
        );

        assert_eq!(state.pending_inputs.len(), 1);
        assert_eq!(state.pending_inputs[0].player_id, id);
        assert_eq!(state.pending_inputs[0].input.press_seq, 2);
        assert!(!state.pending_inputs[0].input.button);
    }

    #[test]
    fn pending_inputs_apply_in_color_slot_order() {
        let mut state = test_state(2);
        let slot0 = state.players[0].id;
        let slot1 = state.players[1].id;

        // Queue the higher slot first; processing must still be slot 0, slot 1.
        state.queue_input(
            slot1,
            Input {
                button: true,
                press_seq: 1,
            },
        );
        state.queue_input(
            slot0,
            Input {
                button: true,
                press_seq: 1,
            },
        );
        state.step();

        assert_eq!(state.bullets.len(), 2);
        assert_eq!(state.bullets[0].owner_slot, 0);
        assert_eq!(state.bullets[1].owner_slot, 1);
    }

    #[test]
    fn entity_counter_never_resets_mid_match() {
        let mut state = test_state(2);
        let id = state.players[0].id;

        state.queue_input(
            id,
            Input {
                button: true,
                press_seq: 1,
            },
        );
        state.step();
        let after_first_shot = state.next_entity_id;
        assert!(after_first_shot > 1);

        state.reset_round();
        state.phase = GamePhase::InProgress;
        state.queue_input(
            id,
            Input {
                button: true,
                press_seq: 2,
            },
        );
        state.step();

        assert!(state.next_entity_id > after_first_shot);
        let shot = state
            .bullets
            .iter()
            .find(|b| b.owner == id)
            .expect("second shot should exist");
        assert!(shot.id >= after_first_shot);
    }

    #[test]
    fn tank_separation_does_not_leave_tank_inside_obstacle() {
        let mut state = test_state(2);
        let tuning = state.tuning.clone();
        state
            .obstacles
            .push(Obstacle::wall(300.0, 200.0, 10.0, 100.0));

        // Player 0 is just left of the wall; player 1 pushes them into it.
        state.players[0].position = Vec2::new(267.0, 200.0);
        state.players[1].position = Vec2::new(255.0, 200.0);
        state.players[0].velocity = Vec2::ZERO;
        state.players[1].velocity = Vec2::ZERO;

        state.step();

        for player in &state.players {
            for obstacle in &state.obstacles {
                if let Some(contact) = obstacle.contact(player.position, tuning.tank_radius) {
                    assert!(
                        contact.penetration <= 1e-3,
                        "tank ended inside obstacle: penetration {}",
                        contact.penetration
                    );
                }
            }
        }
    }

    #[test]
    fn seeded_powerup_spawns_are_identical() {
        let a = test_state_with(2, 7, true);
        let b = test_state_with(2, 7, true);

        assert_eq!(a.powerups.len(), 1);
        assert_eq!(a.powerups[0].id, b.powerups[0].id);
        assert_eq!(a.powerups[0].kind, b.powerups[0].kind);

        let mut expected_rng = SplitMix64::new(7);
        assert_eq!(a.powerups[0].kind, PowerUpKind::random(&mut expected_rng));
        assert_eq!(a.state_hash(), b.state_hash());
    }

    #[test]
    fn powerups_disabled_spawns_nothing() {
        let mut state = test_state_with(2, 7, false);

        assert!(!state.powerups_enabled);
        assert!(state.powerups.is_empty());

        for _ in 0..10 {
            state.step();
        }
        assert!(state.powerups.is_empty());
        assert!(
            !state
                .events
                .iter()
                .any(|e| matches!(e, GameEvent::PowerupPicked { .. }))
        );
    }

    #[test]
    fn powerup_respawn_sequence_is_seeded() {
        fn respawn_sequence(seed: u64) -> Vec<PowerUpKind> {
            let mut state = test_state_with(2, seed, true);
            let mut kinds = vec![state.powerups[0].kind];

            for _ in 0..20 {
                state.powerups[0].active = false;
                state.powerups[0].respawn_ticks = 1;
                state.step();
                kinds.push(state.powerups[0].kind);
            }
            kinds
        }

        assert_eq!(respawn_sequence(123), respawn_sequence(123));
    }

    #[test]
    fn shield_absorbs_exactly_one_hit() {
        let mut state = test_state(2);
        let tuning = state.tuning.clone();
        let target_id = state.players[0].id;
        let shooter_id = state.players[1].id;

        state.players[0].shield_ticks = tuning.shield_max_ticks;
        let position = state.players[0].position;
        state.bullets.push(Bullet::new(
            9001,
            shooter_id,
            1,
            position,
            Vec2::new(0.0, 1.0),
            &tuning,
        ));
        state.step();

        assert!(state.players[0].is_alive());
        assert_eq!(state.players[0].shield_ticks, 0);
        assert!(state.events.iter().any(|event| matches!(
            event,
            GameEvent::ShieldAbsorbed { player_id } if *player_id == target_id
        )));

        let position = state.players[0].position;
        state.bullets.push(Bullet::new(
            9002,
            shooter_id,
            1,
            position,
            Vec2::new(0.0, 1.0),
            &tuning,
        ));
        state.step();

        assert!(state.players[0].is_dead(), "second hit must kill");
    }

    #[test]
    fn rapid_fire_shortens_the_cooldown() {
        fn shots_after_one_recovery_tick(rapid: bool) -> usize {
            let mut state = test_state(2);
            let tuning = state.tuning.clone();
            let id = state.players[0].id;
            if rapid {
                state.players[0].rapid_ticks = tuning.rapid_ticks;
            }

            state.queue_input(
                id,
                Input {
                    button: true,
                    press_seq: 1,
                },
            );
            state.step();
            state.step();
            state.queue_input(
                id,
                Input {
                    button: true,
                    press_seq: 2,
                },
            );
            state.step();

            state.bullets.iter().filter(|b| b.owner == id).count()
        }

        assert_eq!(shots_after_one_recovery_tick(true), 2);
        assert_eq!(shots_after_one_recovery_tick(false), 1);
    }

    #[test]
    fn multishot_spawns_three_bullets_with_spread() {
        let mut state = test_state(2);
        let tuning = state.tuning.clone();
        let id = state.players[0].id;
        state.players[0].multi_ticks = tuning.multi_ticks;

        state.queue_input(
            id,
            Input {
                button: true,
                press_seq: 1,
            },
        );
        state.step();

        let bullets: Vec<&Bullet> = state.bullets.iter().filter(|b| b.owner == id).collect();
        assert_eq!(bullets.len(), 3);

        for (bullet, offset) in bullets.iter().zip([-1.0, 0.0, 1.0]) {
            assert!(bullet.is_owner_immune(&tuning));
            let expected = forward(0.0).rotated_deg(offset * tuning.multishot_spread_deg);
            let actual = bullet.velocity.normalized();
            assert!((actual.x - expected.x).abs() < 1e-4);
            assert!((actual.y - expected.y).abs() < 1e-4);
        }
    }

    #[test]
    fn different_powerups_stack_and_same_kind_refreshes() {
        let mut state = test_state(2);
        let tuning = state.tuning.clone();
        let position = state.players[0].position;

        state.powerups = vec![
            PowerUp::new(101, PowerUpKind::Shield, position),
            PowerUp::new(102, PowerUpKind::RapidFire, position),
            PowerUp::new(103, PowerUpKind::MultiShot, position),
        ];
        state.step();

        assert_eq!(state.players[0].shield_ticks, tuning.shield_max_ticks - 1);
        assert_eq!(state.players[0].rapid_ticks, tuning.rapid_ticks - 1);
        assert_eq!(state.players[0].multi_ticks, tuning.multi_ticks - 1);
        assert!(state.powerups.iter().all(|powerup| !powerup.active));
        assert_eq!(
            state
                .events
                .iter()
                .filter(|event| matches!(event, GameEvent::PowerupPicked { .. }))
                .count(),
            3
        );

        state.players[0].shield_ticks = 5;
        let position = state.players[0].position;
        state
            .powerups
            .push(PowerUp::new(104, PowerUpKind::Shield, position));
        state.step();

        assert_eq!(state.players[0].shield_ticks, tuning.shield_max_ticks - 1);
        assert!(state.players[0].shield_ticks <= tuning.shield_max_ticks);
        assert!(state.players[0].rapid_ticks > 0);
        assert!(state.players[0].multi_ticks > 0);
    }

    #[test]
    fn buffs_clear_on_death() {
        let mut state = test_state(2);
        let player = &mut state.players[0];
        player.shield_ticks = 100;
        player.rapid_ticks = 100;
        player.multi_ticks = 100;

        player.kill(None);

        assert_eq!(player.shield_ticks, 0);
        assert_eq!(player.rapid_ticks, 0);
        assert_eq!(player.multi_ticks, 0);
    }

    #[test]
    fn buff_timers_tick_down_each_step() {
        let mut state = test_state(2);
        state.players[0].shield_ticks = 2;
        state.players[0].rapid_ticks = 2;
        state.players[0].multi_ticks = 2;

        state.step();
        assert_eq!(state.players[0].shield_ticks, 1);
        assert_eq!(state.players[0].rapid_ticks, 1);
        assert_eq!(state.players[0].multi_ticks, 1);

        state.step();
        assert_eq!(state.players[0].shield_ticks, 0);
        assert_eq!(state.players[0].rapid_ticks, 0);
        assert_eq!(state.players[0].multi_ticks, 0);
    }

    // ------------------------------------------------------------------
    // CTF
    // ------------------------------------------------------------------

    fn ctf_state(players: usize) -> GameState {
        let mut state =
            GameState::with_powerups(GameMode::Ctf, test_map(), Tuning::default(), 999, false);
        for i in 0..players {
            let team = (i % 2) as u8;
            let player = Player::new(
                Uuid::from_u128(200 + i as u128),
                format!("c{i}"),
                i as u8,
                Some(team),
                Vec2::ZERO,
            );
            state.add_player(player);
        }
        state.phase = GamePhase::InProgress;
        state
    }

    #[test]
    fn ctf_full_flag_lifecycle() {
        let mut state = ctf_state(2);
        let red_base = state.flags[0].base_position;
        let blue_base = state.flags[1].base_position;
        let blue_id = state.players[1].id;

        // Keep Red's defender away from the flag.
        state.players[0].position = Vec2::new(640.0, 100.0);

        // Blue touches Red's flag at base -> pickup.
        state.players[1].position = red_base;
        state.step();
        assert!(matches!(
            state.flags[0].status,
            FlagStatus::Carried { by_player } if by_player == blue_id
        ));
        assert_eq!(state.players[1].carrying_flag, Some(0));
        assert!(state.events.iter().any(|event| matches!(
            event,
            GameEvent::FlagPicked { team: 0, player_id } if *player_id == blue_id
        )));

        // Carrier dies -> flag drops at the death position.
        state.kill_player(1, None);
        let drop_pos = state.players[1].position;
        assert!(matches!(
            state.flags[0].status,
            FlagStatus::Dropped { position, .. } if position == drop_pos
        ));
        assert!(
            state
                .events
                .iter()
                .any(|event| matches!(event, GameEvent::FlagDropped { team: 0, .. }))
        );

        // Red touches its dropped flag -> instant return.
        state.players[0].position = drop_pos;
        state.step();
        assert!(state.flags[0].is_at_base());
        assert!(
            state
                .events
                .iter()
                .any(|event| matches!(event, GameEvent::FlagReturned { team: 0 }))
        );

        // Revive Blue, pick up again, then capture at Blue's own base.
        state.players[1].status = PlayerStatus::Alive;
        state.players[0].position = Vec2::new(640.0, 100.0);

        state.players[1].position = red_base;
        state.step();
        assert_eq!(state.players[1].carrying_flag, Some(0));

        state.players[1].position = blue_base;
        state.step();
        assert_eq!(state.captures[1], 1);
        assert!(
            state.flags[0].is_at_base(),
            "enemy flag resets after capture"
        );
        assert_eq!(state.players[1].carrying_flag, None);
        assert!(
            state
                .events
                .iter()
                .any(|event| matches!(event, GameEvent::FlagCaptured { team: 1 }))
        );
    }

    #[test]
    fn ctf_dropped_flag_auto_returns() {
        let mut state = ctf_state(2);
        let red_base = state.flags[0].base_position;

        state.players[0].position = Vec2::new(640.0, 100.0);
        state.players[1].position = red_base;
        state.step();
        state.kill_player(1, None);

        // Move everyone away from the drop so only the timer can return it.
        state.players[0].position = Vec2::new(640.0, 100.0);
        state.players[1].position = Vec2::new(640.0, 600.0);

        for _ in 0..state.tuning.flag_return_ticks {
            state.step();
        }

        assert!(state.flags[0].is_at_base());
        assert!(
            state
                .events
                .iter()
                .any(|event| matches!(event, GameEvent::FlagReturned { team: 0 }))
        );
    }

    #[test]
    fn ctf_capture_requires_own_flag_at_base() {
        let mut state = ctf_state(2);
        let blue_base = state.flags[1].base_position;

        state.players[0].position = Vec2::new(640.0, 100.0);
        state.flags[0].pick_up(state.players[1].id);
        state.players[1].carrying_flag = Some(0);
        state.flags[1].drop(Vec2::new(640.0, 600.0), state.tuning.flag_return_ticks);
        state.players[1].position = blue_base;

        state.step();
        assert_eq!(state.captures[1], 0, "own flag must be home to capture");

        state.flags[1].reset();
        state.players[1].position = blue_base;
        state.step();
        assert_eq!(state.captures[1], 1);
    }

    #[test]
    fn ctf_friendly_fire_is_off() {
        let mut state = ctf_state(4);
        let tuning = state.tuning.clone();

        let friendly_shooter = state.players[0].id;
        let enemy_shooter = state.players[1].id;

        state.players[0].position = Vec2::new(600.0, 200.0);
        state.players[1].position = Vec2::new(900.0, 200.0);
        state.players[2].position = Vec2::new(600.0, 360.0);
        state.players[3].position = Vec2::new(200.0, 600.0);

        state.bullets.push(Bullet::new(
            5000,
            friendly_shooter,
            0,
            Vec2::new(600.0, 340.0),
            Vec2::new(0.0, 1.0),
            &tuning,
        ));
        state.step();
        assert!(
            state.players[2].is_alive(),
            "friendly bullet must pass through"
        );

        state.bullets.push(Bullet::new(
            5001,
            enemy_shooter,
            1,
            Vec2::new(600.0, 180.0),
            Vec2::new(0.0, 1.0),
            &tuning,
        ));
        state.step();
        assert!(state.players[0].is_dead(), "enemy bullet must kill");
    }

    #[test]
    fn ctf_respawn_grants_spawn_shield() {
        let mut state = ctf_state(2);
        let team = state.players[0].team.unwrap();
        let spawn = state.map.team_spawn(team, 0);

        state.kill_player(0, None);
        for _ in 0..state.tuning.ctf_respawn_ticks {
            state.step();
        }

        assert!(state.players[0].is_alive());
        assert_eq!(state.players[0].position, spawn);
        assert_eq!(
            state.players[0].shield_ticks,
            state.tuning.ctf_spawn_shield_ticks
        );
    }

    #[test]
    fn ctf_tie_at_timeout_is_draw() {
        let mut state = ctf_state(2);
        state.captures = vec![2, 2];
        state.ctf_ticks = state.tuning.ctf_time_limit_ticks - 1;

        state.step();

        assert!(matches!(
            state.phase,
            GamePhase::RoundOver {
                winner: RoundWinner::Draw,
                ..
            }
        ));
        assert!(state.events.iter().any(|event| matches!(
            event,
            GameEvent::RoundOver {
                winner: RoundWinner::Draw
            }
        )));
    }

    // ------------------------------------------------------------------
    // PKG-B regressions
    // ------------------------------------------------------------------

    #[test]
    fn ctf_teammates_spawn_at_distinct_team_points() {
        let mut map = test_map();
        map.ctf = true;
        map.team_spawns = vec![
            Vec2::new(100.0, 300.0),
            Vec2::new(100.0, 360.0),
            Vec2::new(100.0, 420.0),
            Vec2::new(1180.0, 300.0),
            Vec2::new(1180.0, 360.0),
            Vec2::new(1180.0, 420.0),
        ];
        let mut state = GameState::with_powerups(GameMode::Ctf, map, Tuning::default(), 1, false);
        for i in 0..4u128 {
            let team = (i % 2) as u8;
            state.add_player(Player::new(
                Uuid::from_u128(i),
                format!("p{i}"),
                i as u8,
                Some(team),
                Vec2::ZERO,
            ));
        }

        assert_eq!(state.players[0].position, Vec2::new(100.0, 300.0));
        assert_eq!(state.players[1].position, Vec2::new(1180.0, 300.0));
        assert_eq!(state.players[2].position, Vec2::new(100.0, 360.0));
        assert_eq!(state.players[3].position, Vec2::new(1180.0, 360.0));

        // CTF color comes from the team, not the seat.
        assert_eq!(state.players[0].color_slot, 0);
        assert_eq!(state.players[1].color_slot, 1);
        assert_eq!(state.players[2].color_slot, 0);
        assert_eq!(state.players[3].color_slot, 1);
    }

    #[test]
    fn reset_round_keeps_disconnected_status() {
        let mut state = test_state(2);
        state.players[0].status = PlayerStatus::Disconnected;
        state.players[1].kill(None);

        state.reset_round();

        assert_eq!(
            state.players[0].status,
            PlayerStatus::Disconnected,
            "only a reconnect may clear the disconnected state"
        );
        assert_eq!(state.players[1].status, PlayerStatus::Alive);
    }

    #[test]
    fn classic_disconnected_tank_stays_a_wreck_after_bot_takeover() {
        let mut state = test_state(2);
        state.players[0].status = PlayerStatus::Disconnected;
        // The reconnect grace window expired: a bot now drives the tank.
        state.players[0].controller = Controller::Bot;

        state.kill_player(0, None);

        assert!(
            matches!(
                state.players[0].status,
                PlayerStatus::Dead {
                    respawn_ticks: None
                }
            ),
            "Classic never schedules a respawn"
        );

        for _ in 0..(state.tuning.ctf_respawn_ticks + 10) {
            state.tick_timers();
        }
        assert!(!state.players[0].is_alive());
        assert!(
            state.players[0].is_wreck(),
            "a dead Classic tank stays a wreck: one-hit-kill keeps holding"
        );
    }

    #[test]
    fn ctf_disconnected_tank_respawns_on_schedule() {
        let mut state = ctf_state(2);
        state.players[0].status = PlayerStatus::Disconnected;
        state.kill_player(0, None);

        for _ in 0..state.tuning.ctf_respawn_ticks {
            state.tick_timers();
        }

        assert!(
            state.players[0].is_alive(),
            "CTF respawns dead tanks after ctf_respawn_ticks"
        );
    }

    #[test]
    fn state_hash_covers_map_tuning_and_entity_counter() {
        let base = ctf_state(2).state_hash();

        let mut map_changed = ctf_state(2);
        map_changed.map.id += 1;
        assert_ne!(map_changed.state_hash(), base, "map id must affect hash");

        let mut tuning_changed = ctf_state(2);
        tuning_changed.tuning.accel += 0.01;
        assert_ne!(tuning_changed.state_hash(), base, "tuning must affect hash");

        let mut counter_changed = ctf_state(2);
        counter_changed.next_entity_id += 1;
        assert_ne!(
            counter_changed.state_hash(),
            base,
            "entity counter must affect hash"
        );
    }

    #[test]
    fn state_hash_covers_flag_status_and_carrier() {
        let base = ctf_state(2).state_hash();
        let red_id = ctf_state(2).players[0].id;
        let blue_id = ctf_state(2).players[1].id;

        let mut carried_by_red = ctf_state(2);
        carried_by_red.flags[0].pick_up(red_id);
        assert_ne!(
            carried_by_red.state_hash(),
            base,
            "flag status must affect hash"
        );

        let mut carried_by_blue = ctf_state(2);
        carried_by_blue.flags[0].pick_up(blue_id);
        assert_ne!(
            carried_by_red.state_hash(),
            carried_by_blue.state_hash(),
            "flag carrier must affect hash"
        );

        let mut dropped = ctf_state(2);
        dropped.flags[0].drop(Vec2::new(1.0, 2.0), 10);
        assert_ne!(dropped.state_hash(), base, "dropped flag must affect hash");
    }

    #[test]
    fn state_hash_covers_obstacle_kind_and_shape() {
        let mut wall = ctf_state(2);
        wall.obstacles = vec![Obstacle::wall(300.0, 300.0, 10.0, 10.0)];
        let mut pillar = ctf_state(2);
        pillar.obstacles = vec![Obstacle::pillar(300.0, 300.0, 10.0)];

        assert_ne!(
            wall.state_hash(),
            pillar.state_hash(),
            "obstacle kind/shape must affect hash"
        );
    }

    #[test]
    fn rematch_does_not_reset_press_seq() {
        let mut state = test_state(2);
        state.players[0].last_press_seq = 7;

        state.reset_match();

        assert_eq!(
            state.players[0].last_press_seq, 7,
            "press_seq is monotonic for the whole match"
        );
    }

    #[test]
    fn press_seq_bump_fires_even_when_button_is_false() {
        let mut state = test_state(2);
        let id = state.players[0].id;

        state.queue_input(
            id,
            Input {
                button: true,
                press_seq: 1,
            },
        );
        state.step();
        assert_eq!(state.bullets.len(), 1);

        for _ in 0..state.tuning.fire_cooldown {
            state.step();
        }

        state.queue_input(
            id,
            Input {
                button: false,
                press_seq: 2,
            },
        );
        state.step();

        assert_eq!(
            state.bullets.len(),
            2,
            "a new press_seq is a press edge even on release"
        );
    }

    #[test]
    fn wreck_is_immovable_in_tank_separation() {
        let mut state = test_state(2);
        state.players[1].kill(None);
        let wreck_position = state.players[1].position;
        state.players[0].position = wreck_position - Vec2::new(30.0, 0.0);

        let tuning = state.tuning.clone();
        state.resolve_tank_collisions(&tuning);

        assert_eq!(
            state.players[1].position, wreck_position,
            "a wreck must not be pushed"
        );
        assert!(
            state.players[0].position.x < wreck_position.x - 30.0,
            "the live tank absorbs the whole separation"
        );
    }

    #[test]
    fn held_clears_after_input_timeout() {
        let mut state = test_state(2);
        let id = state.players[0].id;
        state.queue_input(
            id,
            Input {
                button: true,
                press_seq: 1,
            },
        );
        state.step();
        assert!(state.players[0].held);

        for _ in 0..state.tuning.input_timeout_ticks {
            state.step();
        }

        assert!(
            !state.players[0].held,
            "held must clear after {} ticks without input",
            state.tuning.input_timeout_ticks
        );
    }

    #[test]
    fn round_wins_are_sized_by_seat_count() {
        let tuning = Tuning {
            color_slots: 2,
            ..Default::default()
        };
        let state = GameState::new(GameMode::Classic, test_map(), tuning, 7);
        assert_eq!(state.round_wins.len(), 2);
    }
}
