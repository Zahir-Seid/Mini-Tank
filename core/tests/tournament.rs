//! Seeded bot-vs-bot tournament harness with death-cause diagnostics.
//!
//! Deterministic: same seeds, same tables. Supports 1v1 Classic and
//! 2v2 CTF (one or two players per team).

use std::collections::HashMap;

use minitank_core::sim::bot::{BotBrain, BotContext, NavGrid};
use minitank_core::sim::map::{GameMap, Obstacle};
use minitank_core::sim::math::Vec2;
use minitank_core::sim::phase::{GamePhase, RoundWinner};
use minitank_core::sim::player::{Controller, Player};
use minitank_core::sim::state::{GameEvent, GameMode, GameState};
use minitank_core::sim::tuning::Tuning;
use uuid::Uuid;

/// Safety cap so a stuck match cannot hang the harness.
const MAX_TICKS: u64 = 40_000;
/// A death within this many ticks of respawning counts as "just respawned".
const RESPAWN_GRACE: u64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeathCause {
    Bullet,
    Hazard,
    Other,
}

#[derive(Debug, Clone)]
pub struct DeathRecord {
    pub cause: DeathCause,
    pub holding: bool,
    pub hazard_distance: f32,
    pub just_respawned: bool,
}

#[derive(Debug, Default, Clone)]
pub struct TournamentResult {
    pub matches: u32,
    pub wins_a: u32,
    pub wins_b: u32,
    pub draws: u32,
    pub rounds: u32,
    pub ticks: u64,
    pub deaths: Vec<DeathRecord>,
    pub matches_with_capture: u32,
    /// Matches that did not reach MatchOver (or had no CTF capture).
    pub timeouts: u32,
    pub round_wins_a: u32,
    pub round_wins_b: u32,
    pub shots_a: u32,
    pub shots_b: u32,
    pub kills_a: u32,
    pub kills_b: u32,
}

impl TournamentResult {
    pub fn win_rate_a(&self) -> f64 {
        if self.matches == 0 {
            0.0
        } else {
            self.wins_a as f64 / self.matches as f64
        }
    }

    /// Share of decided rounds won by side A (mirror-match skew).
    pub fn round_share_a(&self) -> f64 {
        let total = self.round_wins_a + self.round_wins_b;
        if total == 0 {
            0.5
        } else {
            self.round_wins_a as f64 / total as f64
        }
    }

    pub fn capture_rate(&self) -> f64 {
        if self.matches == 0 {
            0.0
        } else {
            self.matches_with_capture as f64 / self.matches as f64
        }
    }

    pub fn timeout_rate(&self) -> f64 {
        if self.matches == 0 {
            0.0
        } else {
            self.timeouts as f64 / self.matches as f64
        }
    }

    pub fn average_round_ticks(&self) -> f64 {
        if self.rounds == 0 {
            0.0
        } else {
            self.ticks as f64 / self.rounds as f64
        }
    }

    pub fn hazard_death_share(&self) -> f64 {
        if self.deaths.is_empty() {
            0.0
        } else {
            self.deaths
                .iter()
                .filter(|death| death.cause == DeathCause::Hazard)
                .count() as f64
                / self.deaths.len() as f64
        }
    }

    fn cause_records(&self, cause: DeathCause) -> Vec<&DeathRecord> {
        self.deaths
            .iter()
            .filter(|death| death.cause == cause)
            .collect()
    }

    /// One-line summary plus a death-cause table.
    pub fn report(&self, label: &str) {
        println!(
            "{label}: matches={} A={} B={} draws={} avg_round={:.0} ticks capture_rate={:.2} timeout_rate={:.2}",
            self.matches,
            self.wins_a,
            self.wins_b,
            self.draws,
            self.average_round_ticks(),
            self.capture_rate(),
            self.timeout_rate()
        );
        let total = self.deaths.len().max(1) as f64;
        for cause in [DeathCause::Bullet, DeathCause::Hazard, DeathCause::Other] {
            let records = self.cause_records(cause);
            if records.is_empty() {
                continue;
            }
            let holding =
                records.iter().filter(|death| death.holding).count() as f64 / records.len() as f64;
            let respawned = records.iter().filter(|death| death.just_respawned).count() as f64
                / records.len() as f64;
            let average_hazard = records
                .iter()
                .map(|death| death.hazard_distance)
                .sum::<f32>()
                / records.len() as f32;
            println!(
                "  {cause:?}: n={} ({:.1}%) holding={:.0}% avg_hazard_dist={:.1} just_respawned={:.0}%",
                records.len(),
                records.len() as f64 / total * 100.0,
                holding * 100.0,
                average_hazard,
                respawned * 100.0
            );
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct MatchConfig {
    pub mode: GameMode,
    pub map_id: u8,
    /// Players per side: 1 = 1v1 (or 2v2 in CTF), 2 = 4-player Classic.
    pub per_team: usize,
    pub skill_a: f32,
    pub skill_b: f32,
}

fn nearest_hazard_distance(obstacles: &[Obstacle], point: Vec2) -> f32 {
    obstacles
        .iter()
        .filter(|obstacle| obstacle.is_hazard())
        .map(|hazard| {
            let radius = match hazard.shape {
                minitank_core::sim::map::ObstacleShape::Circle { radius } => radius,
                minitank_core::sim::map::ObstacleShape::Box { half } => half.x.min(half.y),
            };
            (point - hazard.position).length() - radius
        })
        .fold(f32::MAX, f32::min)
}

fn run_match(config: MatchConfig, seed: u64, result: &mut TournamentResult) {
    let map = GameMap::by_id(config.map_id).unwrap_or_else(|| GameMap::by_id(1).expect("map 1"));
    let tuning = Tuning::default();
    let mut state = GameState::with_powerups(config.mode, map, tuning.clone(), seed, true);

    let total = config.per_team * 2;
    let mut owners: HashMap<Uuid, bool> = HashMap::new(); // true = side A
    for index in 0..total {
        let side_a = index % 2 == 0;
        let team = (config.mode == GameMode::Ctf).then_some(if side_a { 0 } else { 1 });
        let id = Uuid::from_u128(1 + index as u128);
        let mut player = Player::new(
            id,
            format!("{}", if side_a { 'A' } else { 'B' }),
            index as u8,
            team,
            Vec2::ZERO,
        );
        player.controller = Controller::Bot;
        state.add_player(player);
        owners.insert(id, side_a);
    }
    state.start_countdown();

    let grid = NavGrid::build(&state.map, &state.obstacles, &tuning);
    let mut brains: HashMap<Uuid, BotBrain> = owners
        .iter()
        .map(|(id, side_a)| {
            let skill = if *side_a {
                config.skill_a
            } else {
                config.skill_b
            };
            // Seed from the id, never from HashMap iteration order.
            let bot_seed = seed ^ (id.as_u128() as u64).rotate_left(7);
            (*id, BotBrain::new(*id, bot_seed, skill))
        })
        .collect();

    let mut respawned_at: HashMap<Uuid, u64> = HashMap::new();
    let mut known_bullets: std::collections::HashSet<u32> = std::collections::HashSet::new();
    let mut captures = 0u32;
    let mut ticks = 0u64;

    while !matches!(state.phase, GamePhase::MatchOver { .. })
        && ticks < MAX_TICKS
        // Harness-only cap: the server rules for drawn rounds are unchanged.
        && state.round <= 5
    {
        let alive_before: HashMap<Uuid, bool> = state
            .players
            .iter()
            .map(|player| (player.id, player.is_alive()))
            .collect();

        let players = state.players.clone();
        let bullets = state.bullets.clone();
        let flags = state.flags.clone();
        let mut inputs = Vec::new();
        for bot in players.iter().filter(|player| player.is_bot()) {
            let brain = brains.get_mut(&bot.id).expect("brain");
            let ctx = BotContext {
                bot,
                players: &players,
                obstacles: &state.obstacles,
                bullets: &bullets,
                flags: &flags,
                mode: state.mode,
                tuning: &tuning,
                tick: state.tick,
            };
            inputs.push((bot.id, brain.compute_input(&ctx, &grid)));
        }
        for (id, input) in inputs {
            state.queue_input(id, input);
        }
        state.step();
        ticks += 1;

        for bullet in &state.bullets {
            if known_bullets.insert(bullet.id) {
                if owners.get(&bullet.owner).copied().unwrap_or(false) {
                    result.shots_a += 1;
                } else {
                    result.shots_b += 1;
                }
            }
        }

        for player in &state.players {
            let was_alive = alive_before.get(&player.id).copied().unwrap_or(false);
            if !was_alive && player.is_alive() {
                respawned_at.insert(player.id, state.tick);
            }
        }

        for event in std::mem::take(&mut state.events) {
            match event {
                GameEvent::TankDestroyed {
                    player_id,
                    position,
                    killer,
                    ..
                } => {
                    if let Some(killer) = killer
                        && let Some(side_a) = owners.get(&killer)
                    {
                        if *side_a {
                            result.kills_a += 1;
                        } else {
                            result.kills_b += 1;
                        }
                    }
                    let hazard_distance = nearest_hazard_distance(&state.obstacles, position);
                    let cause = if killer.is_some() {
                        DeathCause::Bullet
                    } else if hazard_distance <= tuning.tank_radius + 2.0 {
                        DeathCause::Hazard
                    } else {
                        DeathCause::Other
                    };
                    let holding = state
                        .players
                        .iter()
                        .find(|player| player.id == player_id)
                        .map(|player| player.held)
                        .unwrap_or(false);
                    let just_respawned = respawned_at
                        .get(&player_id)
                        .map(|at| state.tick.saturating_sub(*at) < RESPAWN_GRACE)
                        .unwrap_or(false);
                    result.deaths.push(DeathRecord {
                        cause,
                        holding,
                        hazard_distance,
                        just_respawned,
                    });
                }
                GameEvent::FlagCaptured { .. } => captures += 1,
                GameEvent::RoundOver { winner } => match winner {
                    RoundWinner::Player(slot) => {
                        let owner = state
                            .players
                            .iter()
                            .find(|player| player.color_slot == slot)
                            .and_then(|player| owners.get(&player.id).copied())
                            .unwrap_or(false);
                        if owner {
                            result.round_wins_a += 1
                        } else {
                            result.round_wins_b += 1
                        }
                    }
                    RoundWinner::Team(team) => {
                        if team == 0 {
                            result.round_wins_a += 1
                        } else {
                            result.round_wins_b += 1
                        }
                    }
                    RoundWinner::Draw => {}
                },
                _ => {}
            }
        }
    }

    result.ticks += ticks;
    result.matches += 1;
    result.rounds += state.round;
    let finished = matches!(state.phase, GamePhase::MatchOver { .. });
    if config.mode == GameMode::Ctf {
        if captures > 0 {
            result.matches_with_capture += 1;
        } else {
            result.timeouts += 1;
        }
    } else if !finished {
        result.timeouts += 1;
    }

    match &state.phase {
        GamePhase::MatchOver { winner } => match winner {
            RoundWinner::Player(slot) => {
                let owner = state
                    .players
                    .iter()
                    .find(|player| player.color_slot == *slot)
                    .and_then(|player| owners.get(&player.id).copied())
                    .unwrap_or(false);
                if owner {
                    result.wins_a += 1
                } else {
                    result.wins_b += 1
                }
            }
            RoundWinner::Team(team) => {
                if *team == 0 {
                    result.wins_a += 1
                } else {
                    result.wins_b += 1
                }
            }
            RoundWinner::Draw => result.draws += 1,
        },
        _ => result.draws += 1,
    }
}

/// Runs a seeded tournament and returns the aggregate.
pub fn run_tournament(config: MatchConfig, matches: u32, base_seed: u64) -> TournamentResult {
    let mut result = TournamentResult::default();
    for index in 0..matches {
        run_match(config, base_seed + index as u64, &mut result);
    }
    result
}

fn classic(skill_a: f32, skill_b: f32) -> MatchConfig {
    MatchConfig {
        mode: GameMode::Classic,
        map_id: 1,
        per_team: 1,
        skill_a,
        skill_b,
    }
}

fn ctf_2v2(skill_a: f32, skill_b: f32) -> MatchConfig {
    MatchConfig {
        mode: GameMode::Ctf,
        map_id: 4,
        per_team: 2,
        skill_a,
        skill_b,
    }
}

/// Mirror match: equal skill on both sides. With fighting bots the arena is
/// not perfectly handed (spin parity, A* tie-breaks), so a 40-60 band would
/// be luck. This guards against gross one-sidedness instead; the both-sides
/// skill-gap tournaments are the real balance measures.
#[test]
fn mirror_match_is_balanced() {
    let result = run_tournament(classic(1.0, 1.0), 12, 7000);
    result.report("mirror classic map 1 (1.0 vs 1.0)");
    println!(
        "  round wins: A {} / B {} -> A share {:.2}",
        result.round_wins_a,
        result.round_wins_b,
        result.round_share_a()
    );
    assert!(
        (0.25..=0.75).contains(&result.round_share_a()),
        "mirror match skew: A round share {:.2}",
        result.round_share_a()
    );
}

/// CTF 2v2 acceptance: skilled bots must actually capture, rarely time out,
/// and rarely die to hazards.
#[test]
#[ignore = "slow: 12 seeded 2v2 matches (~22 s); run with --ignored; owner: bot work"]
fn ctf_2v2_acceptance() {
    let result = run_tournament(ctf_2v2(1.0, 0.2), 12, 3000);
    result.report("ctf_2v2 map 4 (1.0 vs 0.2)");
    assert!(
        result.capture_rate() > 0.8,
        "capture rate {:.2}",
        result.capture_rate()
    );
    assert!(
        result.timeout_rate() < 0.2,
        "timeout rate {:.2}",
        result.timeout_rate()
    );
    assert!(
        result.hazard_death_share() <= 0.05,
        "hazard share of deaths {:.3}",
        result.hazard_death_share()
    );
}

/// Fast Classic regression for CI.
#[test]
fn classic_regression_fast() {
    for map_id in [1u8, 2, 3] {
        let config = MatchConfig {
            map_id,
            ..classic(1.0, 0.2)
        };
        let result = run_tournament(config, 20, 1000);
        result.report(&format!("classic map {map_id} (1.0 vs 0.2, n=20)"));
        assert!(
            result.win_rate_a() > 0.65,
            "map {map_id}: win rate {:.2}",
            result.win_rate_a()
        );
        assert!(
            result.hazard_death_share() <= 0.02,
            "map {map_id}: hazard share {:.3}",
            result.hazard_death_share()
        );
    }
}

/// Long Classic regression: 100 seeded matches per map with a statistical
/// margin. Run with `cargo test -p minitank-core --test tournament -- --ignored`.
#[test]
#[ignore = "300 seeded matches; owner: bot work"]
fn classic_regression_100_matches_per_map() {
    for map_id in [1u8, 2, 3] {
        let config = MatchConfig {
            map_id,
            ..classic(1.0, 0.2)
        };
        let result = run_tournament(config, 100, 2000);
        result.report(&format!("classic map {map_id} (1.0 vs 0.2, n=100)"));
        let n = result.matches as f64;
        let p = result.win_rate_a();
        // 95% Wilson lower bound: a margin that does not depend on luck.
        let z = 1.96;
        let centre = (p + z * z / (2.0 * n)) / (1.0 + z * z / n);
        let spread = z * ((p * (1.0 - p) / n) + z * z / (4.0 * n * n)).sqrt() / (1.0 + z * z / n);
        let lower = centre - spread;
        println!("  wilson 95% lower bound: {lower:.3}");
        assert!(lower > 0.6, "map {map_id}: lower bound {lower:.3}");
        assert!(p > 0.7, "map {map_id}: win rate {p:.2}");
    }
}

/// 100 seeded matches per map with the skills swapped between sides, for a
/// side-bias-free win rate. Long: `cargo test ... -- --ignored`.
#[test]
#[ignore = "600 seeded matches; owner: bot work"]
fn classic_100_matches_per_map_both_sides() {
    // `MAPS=1` narrows the run while bisecting.
    let maps: Vec<u8> = std::env::var("MAPS")
        .ok()
        .map(|value| {
            value
                .split(',')
                .filter_map(|part| part.parse().ok())
                .collect()
        })
        .unwrap_or_else(|| vec![1, 2, 3]);
    for map_id in maps {
        let forward = run_tournament(
            MatchConfig {
                map_id,
                ..classic(1.0, 0.2)
            },
            100,
            2000,
        );
        let reverse = run_tournament(
            MatchConfig {
                map_id,
                ..classic(0.2, 1.0)
            },
            100,
            5000,
        );
        let high_wins = forward.wins_a + reverse.wins_b;
        let matches = forward.matches + reverse.matches;
        let rate = high_wins as f64 / matches as f64;
        let hazard = (forward.hazard_death_share() + reverse.hazard_death_share()) / 2.0;
        println!(
            "map {map_id}: skill 1.0 win rate {rate:.3} ({high_wins}/{matches}), hazard share {hazard:.4}"
        );
        assert!(rate > 0.65, "map {map_id}: win rate {rate:.3}");
        assert!(hazard <= 0.02, "map {map_id}: hazard share {hazard:.4}");
    }
}
