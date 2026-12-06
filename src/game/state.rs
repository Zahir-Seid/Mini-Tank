use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use super::collision::circle_circle;
use super::ctf::Flag;
use super::map::{GameMap, Obstacle};
use super::math::{forward, Vec2};
use super::phase::{GamePhase, RoundWinner};
use super::player::{Input, Player, PlayerStatus};
use super::powerup::{PowerUp, PowerUpKind};
use super::projectile::Bullet;
use super::rng::SplitMix64;
use super::tuning::Tuning;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum GameMode {
    Classic,
    Ctf,
}

/// Client-facing simulation events (FX only; they never feed back into the sim).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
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

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PendingInput {
    pub player_id: Uuid,
    pub input: Input,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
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
    pub fn new(mode: GameMode, map: GameMap, tuning: Tuning, seed: u64) -> Self {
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
        for (i, spot) in map.powerup_spots.iter().enumerate() {
            let kind = match i % 3 {
                0 => PowerUpKind::Shield,
                1 => PowerUpKind::RapidFire,
                _ => PowerUpKind::MultiShot,
            };
            powerups.push(PowerUp::new(next_entity_id, kind, *spot));
            next_entity_id += 1;
        }

        let flags = if mode == GameMode::Ctf {
            vec![
                Flag::new(0, map.flag_base(0)),
                Flag::new(1, map.flag_base(1)),
            ]
        } else {
            Vec::new()
        };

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
            rng: SplitMix64::new(seed),
            next_entity_id,
            round: 1,
            round_wins: vec![0; 4],
            captures: vec![0; 2],
            ctf_ticks: 0,
            powerups_enabled: true,
            events: Vec::new(),
            pending_inputs: Vec::new(),
        }
    }

    pub fn add_player(&mut self, mut player: Player) {
        player.position = match self.mode {
            GameMode::Classic => self.map.spawn_for_slot(player.color_slot),
            GameMode::Ctf => self.map.team_spawn(player.team.unwrap_or(0)),
        };
        self.players.push(player);
    }

    pub fn queue_input(&mut self, player_id: Uuid, input: Input) {
        self.pending_inputs.push(PendingInput { player_id, input });
    }

    pub fn start_countdown(&mut self) {
        if self.phase.is_waiting() {
            self.phase = GamePhase::Countdown {
                ticks_remaining: self.tuning.countdown_ticks,
            };
        }
    }

    pub fn get_player_mut(&mut self, id: Uuid) -> Option<&mut Player> {
        self.players.iter_mut().find(|p| p.id == id)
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
        self.tick_timers();
        self.check_round_end();
    }

    // ------------------------------------------------------------------
    // 1. inputs
    // ------------------------------------------------------------------

    /// Returns `(fire_intents, release_intents)` as player indices.
    fn apply_inputs(&mut self) -> (Vec<usize>, Vec<usize>) {
        let pending = std::mem::take(&mut self.pending_inputs);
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
        let n = self.players.len();

        for i in 0..n {
            if !self.players[i].is_alive() {
                continue;
            }
            let speed = if self.players[i].carrying_flag.is_some() {
                tuning.flag_speed_factor
            } else {
                1.0
            };
            self.players[i].step_movement(&tuning, speed);
        }

        // Release flips spin after the idle rotation of this tick.
        for &i in releases {
            if self.players[i].is_alive() {
                self.players[i].on_release();
            }
        }

        for i in 0..n {
            if self.players[i].is_alive() {
                let v = self.players[i].velocity;
                self.players[i].position += v;
            }
        }

        self.clamp_to_arena(&tuning);

        for _ in 0..tuning.collision_iterations {
            for i in 0..n {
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

        for _ in 0..tuning.collision_iterations {
            for i in 0..n {
                for j in (i + 1)..n {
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
                        if solid_i && solid_j {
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

        self.clamp_to_arena(&tuning);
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

            let offsets: &[f32] = if multi {
                &[-1.0, 0.0, 1.0]
            } else {
                &[0.0]
            };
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
                self.events.push(GameEvent::ShieldAbsorbed { player_id: pid });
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
            self.events.push(GameEvent::PowerupPicked { player_id, kind });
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

        if let Some(killer_id) = killer {
            if let Some(ki) = self.players.iter().position(|p| p.id == killer_id) {
                self.players[ki].kills += 1;
            }
        }

        self.events.push(GameEvent::TankDestroyed {
            player_id,
            color_slot,
            position,
            killer,
        });

        if let Some(team) = carried {
            if let Some(fi) = self.flags.iter().position(|f| f.team == team) {
                self.flags[fi].drop(position, return_ticks);
                self.events.push(GameEvent::FlagDropped { team, position });
            }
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
                let position = self.map.team_spawn(team);
                self.players[pi].respawn(position, tuning.ctf_spawn_shield_ticks);
            }
        }

        for powerup in &mut self.powerups {
            powerup.tick();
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
                    if let RoundWinner::Player(slot) = winner {
                        if let Some(wins) = self.round_wins.get_mut(slot as usize) {
                            *wins += 1;
                        }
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
                    self.events
                        .push(GameEvent::MatchOver { winner: match_winner });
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
                GameMode::Ctf => self.map.team_spawn(self.players[i].team.unwrap_or(0)),
            };
            let player = &mut self.players[i];
            player.position = position;
            player.rotation_deg = 0.0;
            player.velocity = Vec2::ZERO;
            player.held = false;
            player.spin_dir = if player.color_slot % 2 == 0 { 1 } else { -1 };
            player.fire_cooldown = 0;
            player.shield_ticks = 0;
            player.rapid_ticks = 0;
            player.multi_ticks = 0;
            player.carrying_flag = None;
            if !player.is_disconnected() {
                player.status = PlayerStatus::Alive;
            }
        }
        self.bullets.clear();
        for powerup in &mut self.powerups {
            powerup.active = true;
            powerup.respawn_ticks = 0;
        }
        for flag in &mut self.flags {
            flag.reset();
        }
        self.reload_obstacles();
        self.ctf_ticks = 0;
    }

    fn reload_obstacles(&mut self) {
        self.obstacles = self.map.obstacles.clone();
        let mut id = 1u32;
        for obstacle in &mut self.obstacles {
            obstacle.id = id;
            id += 1;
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
        h.u64(match self.mode {
            GameMode::Classic => 0,
            GameMode::Ctf => 1,
        });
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
            h.u64(p.color_slot as u64);
            h.u64(p.team.map(|t| t as u64).unwrap_or(u64::MAX));
            match &p.status {
                PlayerStatus::Alive => h.u64(0),
                PlayerStatus::Bot => h.u64(1),
                PlayerStatus::Disconnected => h.u64(2),
                PlayerStatus::Dead { respawn_ticks } => {
                    h.u64(3);
                    h.u64(respawn_ticks.map(|n| n as u64).unwrap_or(u64::MAX));
                }
            }
            h.f32(p.position.x);
            h.f32(p.position.y);
            h.f32(p.rotation_deg);
            h.f32(p.velocity.x);
            h.f32(p.velocity.y);
            h.u64(p.spin_dir as i64 as u64);
            h.u64(p.held as u64);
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
        }

        h.u64(self.obstacles.len() as u64);
        for o in &self.obstacles {
            h.u64(o.id as u64);
            h.f32(o.position.x);
            h.f32(o.position.y);
            h.u64(o.hits_remaining as u64);
        }

        h.0
    }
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
    use crate::game::map::GameMap;

    fn test_map() -> GameMap {
        GameMap {
            id: 99,
            name: "Test Arena".to_string(),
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
            powerup_spots: vec![],
            obstacles: vec![],
        }
    }

    fn test_state(players: usize) -> GameState {
        let mut state = GameState::new(
            GameMode::Classic,
            test_map(),
            Tuning::default(),
            12_345,
        );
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
        state.phase = GamePhase::InProgress;
        state
    }

    #[test]
    fn movement_reaches_terminal_speed() {
        let mut state = test_state(2);
        let tuning = state.tuning.clone();
        state.players[0].held = true;
        for _ in 0..300 {
            state.players[0].step_movement(&tuning, 1.0);
        }
        let speed = state.players[0].velocity.length();
        assert!((5.0..=5.5).contains(&speed), "terminal speed was {speed}");
    }

    #[test]
    fn release_stops_and_flips_spin() {
        let mut state = test_state(2);
        let tuning = state.tuning.clone();
        let player = &mut state.players[0];
        player.held = true;
        player.step_movement(&tuning, 1.0);
        let spin = player.spin_dir;
        player.held = false;
        player.step_movement(&tuning, 1.0);
        player.on_release();
        assert_eq!(player.velocity, Vec2::ZERO);
        assert_eq!(player.spin_dir, -spin);
    }

    #[test]
    fn press_seq_edge_fires_exactly_once() {
        let mut state = test_state(2);
        let id = state.players[0].id;

        state.queue_input(
            id,
            Input {
                button: false,
                press_seq: 1,
            },
        );
        state.step();
        assert_eq!(state.bullets.len(), 1);

        state.queue_input(
            id,
            Input {
                button: false,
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
                button: false,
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
                button: false,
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
                button: false,
                press_seq: 1,
            },
        );

        for _ in 0..8 {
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
    fn deterministic_replay() {
        fn run(seed: u64) -> u64 {
            let mut state = test_state(2);
            state.rng = SplitMix64::new(seed);
            let ids: Vec<Uuid> = state.players.iter().map(|p| p.id).collect();

            for tick in 0..600u32 {
                if tick % 7 == 0 {
                    state.queue_input(
                        ids[0],
                        Input {
                            button: tick % 14 == 0,
                            press_seq: tick / 7 + 1,
                        },
                    );
                }
                if tick % 11 == 0 {
                    state.queue_input(
                        ids[1],
                        Input {
                            button: tick % 22 == 0,
                            press_seq: tick / 11 + 1,
                        },
                    );
                }
                state.step();
            }
            state.state_hash()
        }

        assert_eq!(run(42), run(42));
    }
}
