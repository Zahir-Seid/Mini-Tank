//! Seeded bot-vs-bot tournament harness.
//!
//! Plays `matches` seeded games of bot A (skill `skill_a`) against bot B
//! (skill `skill_b`) on one map/mode and aggregates win rate, average round
//! length and hazard deaths. Deterministic: same seeds, same tables.

use std::collections::HashMap;

use minitank_core::sim::bot::{BotBrain, BotContext, NavGrid};
use minitank_core::sim::map::GameMap;
use minitank_core::sim::math::Vec2;
use minitank_core::sim::phase::{GamePhase, RoundWinner};
use minitank_core::sim::player::{Controller, Player};
use minitank_core::sim::state::{GameEvent, GameMode, GameState};
use minitank_core::sim::tuning::Tuning;
use uuid::Uuid;

/// Safety cap so a stuck match cannot hang the harness.
const MAX_TICKS: u64 = 40_000;

#[derive(Debug, Default, Clone)]
pub struct TournamentResult {
    pub matches: u32,
    pub wins_a: u32,
    pub wins_b: u32,
    pub draws: u32,
    pub rounds: u32,
    pub ticks: u64,
    /// Tanks destroyed by something without a killer (hazards).
    pub hazard_deaths: u32,
}

impl TournamentResult {
    pub fn win_rate_a(&self) -> f64 {
        if self.matches == 0 {
            0.0
        } else {
            self.wins_a as f64 / self.matches as f64
        }
    }

    pub fn average_round_ticks(&self) -> f64 {
        if self.rounds == 0 {
            0.0
        } else {
            self.ticks as f64 / self.rounds as f64
        }
    }

    pub fn hazard_rate(&self) -> f64 {
        if self.rounds == 0 {
            0.0
        } else {
            self.hazard_deaths as f64 / self.rounds as f64
        }
    }
}

fn run_match(
    mode: GameMode,
    map_id: u8,
    skill_a: f32,
    skill_b: f32,
    seed: u64,
    result: &mut TournamentResult,
) {
    let map = GameMap::by_id(map_id).unwrap_or_else(|| GameMap::by_id(1).expect("map 1"));
    let tuning = Tuning::default();
    let mut state = GameState::with_powerups(mode, map, tuning.clone(), seed, true);

    let id_a = Uuid::from_u128(0xA);
    let id_b = Uuid::from_u128(0xB);
    let team = |mode: GameMode, team| (mode == GameMode::Ctf).then_some(team);
    let mut a = Player::new(id_a, "A".to_string(), 0, team(mode, 0), Vec2::ZERO);
    a.controller = Controller::Bot;
    let mut b = Player::new(id_b, "B".to_string(), 1, team(mode, 1), Vec2::ZERO);
    b.controller = Controller::Bot;
    state.add_player(a);
    state.add_player(b);
    state.start_countdown();

    let grid = NavGrid::build(&state.map, &state.obstacles, &tuning);
    let mut brains = HashMap::new();
    brains.insert(id_a, BotBrain::new(id_a, seed ^ 0xA, skill_a));
    brains.insert(id_b, BotBrain::new(id_b, seed ^ 0xB, skill_b));

    let mut ticks = 0u64;
    while !matches!(state.phase, GamePhase::MatchOver { .. }) && ticks < MAX_TICKS {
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

        for event in std::mem::take(&mut state.events) {
            if let GameEvent::TankDestroyed { killer: None, .. } = event {
                result.hazard_deaths += 1;
            }
        }
    }

    result.ticks += ticks;
    result.matches += 1;
    result.rounds += state.round;
    match &state.phase {
        GamePhase::MatchOver { winner } => match winner {
            RoundWinner::Player(slot) => {
                if *slot == 0 {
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
        // Timed out: treat as a draw.
        _ => result.draws += 1,
    }
}

/// Runs a seeded tournament and returns the aggregate.
pub fn run_tournament(
    mode: GameMode,
    map_id: u8,
    skill_a: f32,
    skill_b: f32,
    matches: u32,
    base_seed: u64,
) -> TournamentResult {
    let mut result = TournamentResult::default();
    for index in 0..matches {
        run_match(
            mode,
            map_id,
            skill_a,
            skill_b,
            base_seed + index as u64,
            &mut result,
        );
    }
    result
}

#[test]
fn skilled_bot_beats_weak_bot_in_classic() {
    let result = run_tournament(GameMode::Classic, 1, 1.0, 0.2, 20, 1000);
    println!(
        "classic map 1, skill 1.0 vs 0.2: win rate {:.2}, avg round {:.0} ticks, hazard rate {:.3}, draws {}",
        result.win_rate_a(),
        result.average_round_ticks(),
        result.hazard_rate(),
        result.draws
    );
    assert!(
        result.win_rate_a() > 0.7,
        "skill 1.0 must beat skill 0.2 in >70% of matches, got {:.2}",
        result.win_rate_a()
    );
    assert!(
        result.hazard_rate() <= 0.02,
        "bots ended rounds in hazards too often: {:.3}",
        result.hazard_rate()
    );
}

/// Prints the win-rate table across the maps. Not asserted: it documents the
/// balance and is cheap enough to keep in the suite.
#[test]
fn tournament_table() {
    for (mode, map_id) in [
        (GameMode::Classic, 1),
        (GameMode::Classic, 2),
        (GameMode::Classic, 3),
        (GameMode::Ctf, 4),
        (GameMode::Ctf, 5),
    ] {
        let result = run_tournament(mode, map_id, 1.0, 0.2, 6, 500);
        println!(
            "{mode:?} map {map_id}: A {:.2} | B {:.2} | draws {} | avg round {:.0} ticks | hazard {:.3}",
            result.win_rate_a(),
            1.0 - result.win_rate_a() - result.draws as f64 / result.matches.max(1) as f64,
            result.draws,
            result.average_round_ticks(),
            result.hazard_rate()
        );
    }
}
