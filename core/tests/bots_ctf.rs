//! CTF bot diagnostics: solo captures from every spawn, with no enemies.
//!
//! A failure here is a navigation/rule problem, not a combat problem.

use minitank_core::sim::bot::{BotBrain, BotContext, NavGrid};
use minitank_core::sim::map::GameMap;
use minitank_core::sim::math::Vec2;
use minitank_core::sim::phase::GamePhase;
use minitank_core::sim::player::{Controller, Player};
use minitank_core::sim::state::{GameMode, GameState};
use minitank_core::sim::tuning::Tuning;
use uuid::Uuid;

/// 100 s of simulation.
const SOLO_BUDGET: u64 = 3000;

struct SoloOutcome {
    captured: bool,
    ticks: u64,
    hazard_deaths: u32,
}

#[test]
fn diagnose_one_solo_run() {
    let spawn = std::env::var("SPAWN")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let _ = run_solo(4, 0, spawn, 42);
}

fn run_solo(map_id: u8, team: u8, spawn_index: usize, seed: u64) -> SoloOutcome {
    let map = GameMap::by_id(map_id).expect("ctf map");
    let tuning = Tuning::default();
    let grid = NavGrid::build(&map, &map.obstacles, &tuning);
    let spawn = map.team_spawn(team, spawn_index);

    let mut state = GameState::with_powerups(GameMode::Ctf, map, tuning.clone(), seed, true);
    let id = Uuid::from_u128(1);
    let mut player = Player::new(id, "solo".to_string(), 0, Some(team), Vec2::ZERO);
    player.controller = Controller::Bot;
    state.add_player(player);
    // add_player places by seat; start from the requested spawn instead.
    state.players[0].position = spawn;
    state.phase = GamePhase::InProgress;

    let mut brain = BotBrain::new(id, seed, 1.0);
    let mut captured = false;
    let mut hazard_deaths = 0;

    for tick in 0..SOLO_BUDGET {
        let players = state.players.clone();
        let bullets = state.bullets.clone();
        let flags = state.flags.clone();
        let bot = state.players[0].clone();
        let ctx = BotContext {
            bot: &bot,
            players: &players,
            obstacles: &state.obstacles,
            bullets: &bullets,
            flags: &flags,
            mode: state.mode,
            tuning: &tuning,
            tick: state.tick,
        };
        let input = brain.compute_input(&ctx, &grid);
        if tick % 100 == 0 || (800..860).contains(&tick) {
            let (role, target) = minitank_core::sim::bot::role_target(&ctx);
            println!(
                "t={tick} bot=({:.0},{:.0}) phase={:?} round={} status={:?} deaths={} role={role:?} target=({:.0},{:.0}) carry={:?} flags={:?} held={} path_target={:?}",
                bot.position.x,
                bot.position.y,
                state.phase,
                state.round,
                bot.status,
                bot.deaths,
                target.x,
                target.y,
                bot.carrying_flag,
                flags
                    .iter()
                    .map(|f| (f.team, f.status.clone()))
                    .collect::<Vec<_>>(),
                bot.held,
                brain.debug_path_target(),
            );
            let ahead = bot.position
                + minitank_core::sim::math::forward(bot.rotation_deg) * tuning.bot.hold_clearance;
            let mut first_blocked = None;
            for step in 0..=12 {
                let t = step as f32 / 12.0;
                let point = bot.position + (ahead - bot.position) * t;
                let cell = grid.cell_of(point);
                if grid.is_blocked(cell) {
                    first_blocked = Some((cell, point));
                    break;
                }
            }
            println!(
                "    steering: {:?} input={:?} here_blocked={} first_blocked={first_blocked:?}",
                brain.last_steering,
                input,
                grid.is_blocked(grid.cell_of(bot.position))
            );
        }
        state.queue_input(id, input);
        state.step();

        for event in std::mem::take(&mut state.events) {
            match event {
                minitank_core::sim::state::GameEvent::FlagCaptured { .. } => captured = true,
                minitank_core::sim::state::GameEvent::TankDestroyed {
                    killer, position, ..
                } => {
                    if killer.is_none() {
                        hazard_deaths += 1;
                    }
                    println!(
                        "    DEATH t={tick} at ({:.0},{:.0}) killer={killer:?}",
                        position.x, position.y
                    );
                }
                _ => {}
            }
        }
        if captured
            || matches!(
                state.phase,
                GamePhase::RoundOver { .. } | GamePhase::MatchOver { .. }
            )
        {
            return SoloOutcome {
                captured,
                ticks: tick + 1,
                hazard_deaths,
            };
        }
    }

    SoloOutcome {
        captured,
        ticks: SOLO_BUDGET,
        hazard_deaths,
    }
}

#[test]
fn solo_bot_captures_from_every_ctf_spawn() {
    let mut failures = Vec::new();
    let mut rows = Vec::new();
    for map_id in [4u8, 5u8] {
        for team in [0u8, 1u8] {
            for spawn_index in 0..3usize {
                let outcome = run_solo(map_id, team, spawn_index, 42 + spawn_index as u64);
                rows.push(format!(
                    "map {map_id} team {team} spawn {spawn_index}: captured={} ticks={} hazard_deaths={}",
                    outcome.captured, outcome.ticks, outcome.hazard_deaths
                ));
                if !outcome.captured {
                    failures.push(format!("map {map_id} team {team} spawn {spawn_index}"));
                }
            }
        }
    }
    for row in &rows {
        println!("{row}");
    }
    assert!(
        failures.is_empty(),
        "solo capture failed from: {}",
        failures.join(", ")
    );
}
