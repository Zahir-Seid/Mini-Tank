//! Menu attract mode: a real local bot match running behind the Home menu.
//!
//! The client links the same simulation as the server, so the menu shows an
//! honest fight instead of a canned animation. Nothing here touches the
//! network, the audio engine or the player's session.

use std::collections::HashMap;

use minitank_core::sim::bot::{BotBrain, BotContext, NavGrid};
use minitank_core::sim::map::GameMap;
use minitank_core::sim::math::Vec2;
use minitank_core::sim::phase::GamePhase;
use minitank_core::sim::player::{Controller, Player};
use minitank_core::sim::state::{GameMode, GameState};
use minitank_core::sim::tuning::Tuning;
use uuid::Uuid;

use super::view::{MatchView, TICK_RATE_HZ};

/// Deathmatch maps the attract match rotates through.
const MAPS: [u8; 3] = [1, 2, 3];
const BOTS: u8 = 4;
const ROOM_ID: Uuid = Uuid::from_u128(0x00A7_7AC7);

/// A self-playing bot match plus the render view built from it.
pub struct Attract {
    state: GameState,
    tuning: Tuning,
    brains: HashMap<Uuid, BotBrain>,
    grid: NavGrid,
    view: MatchView,
    accumulator: f64,
    map_index: usize,
}

impl Attract {
    pub fn new() -> Self {
        Self::start(0)
    }

    fn start(map_index: usize) -> Self {
        let map_index = map_index % MAPS.len();
        let map_id = MAPS[map_index];
        let map = GameMap::by_id(map_id).expect("attract map");
        let tuning = Tuning::default();
        let seed = 0x5EED_0000 + map_id as u64;
        let mut state =
            GameState::with_powerups(GameMode::Classic, map, tuning.clone(), seed, true);

        let mut brains = HashMap::new();
        for i in 0..BOTS {
            let id = Uuid::from_u128(0xA000 + i as u128);
            let mut player = Player::new(id, format!("Attract {}", i + 1), i, None, Vec2::ZERO);
            player.controller = Controller::Bot;
            state.add_player(player);
            let bot_seed = seed ^ (id.as_u128() as u64).rotate_left(17) ^ i as u64;
            brains.insert(id, BotBrain::new(id, bot_seed, tuning.bot.skill));
        }
        // The menu wants action immediately: skip the ready-up countdown.
        state.phase = GamePhase::InProgress;

        let grid = NavGrid::build(&state.map, &state.obstacles, &tuning);
        let mut view = MatchView::new(state.room_state_dto(ROOM_ID));
        view.push(state.snapshot_dto(Vec::new()), 0);

        Self {
            state,
            tuning,
            brains,
            grid,
            view,
            accumulator: 0.0,
            map_index,
        }
    }

    /// The interpolated view for `render::world`.
    pub fn view(&self) -> &MatchView {
        &self.view
    }

    /// Advance the demo at the simulation rate.
    pub fn update(&mut self, dt: f64) {
        self.accumulator = (self.accumulator + dt).min(0.25);
        let step = 1.0 / TICK_RATE_HZ;
        while self.accumulator >= step {
            self.accumulator -= step;
            self.tick();
        }
    }

    fn tick(&mut self) {
        if matches!(self.state.phase, GamePhase::MatchOver { .. }) {
            // Rotate to the next map instead of freezing on the result.
            let next = self.map_index + 1;
            *self = Self::start(next);
            return;
        }

        let players = self.state.players.clone();
        let bullets = self.state.bullets.clone();
        let flags = self.state.flags.clone();
        let mut inputs = Vec::new();
        for bot in players.iter().filter(|player| player.is_bot()) {
            let Some(brain) = self.brains.get_mut(&bot.id) else {
                continue;
            };
            let ctx = BotContext {
                bot,
                players: &players,
                obstacles: &self.state.obstacles,
                bullets: &bullets,
                flags: &flags,
                mode: self.state.mode,
                tuning: &self.tuning,
                tick: self.state.tick,
            };
            inputs.push((bot.id, brain.compute_input(&ctx, &self.grid)));
        }
        for (id, input) in inputs {
            self.state.queue_input(id, input);
        }
        self.state.step();

        let events = std::mem::take(&mut self.state.events);
        self.view.push(self.state.snapshot_dto(events), 0);
        self.view.advance(1.0 / TICK_RATE_HZ);
    }
}

impl Default for Attract {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_attract_match_plays_itself() {
        let mut attract = Attract::new();
        for _ in 0..600 {
            attract.update(1.0 / TICK_RATE_HZ);
        }
        assert!(attract.view().received > 0, "no snapshots were produced");
        assert!(
            attract.view().latest_tick >= 500,
            "the match did not advance"
        );
        assert!(!attract.view().snapshots.is_empty());
        assert!(
            attract
                .view()
                .snapshots
                .back()
                .is_some_and(|snap| snap.tanks.len() == BOTS as usize),
            "all bots must be in the demo"
        );
    }

    #[test]
    fn the_demo_rotates_maps_after_a_match() {
        let mut attract = Attract::new();
        let first = attract.view().room.map.id;
        // A capped loop keeps the test fast even if a match runs long.
        for _ in 0..30_000 {
            attract.update(1.0 / TICK_RATE_HZ);
            if attract.view().room.map.id != first {
                return;
            }
        }
        panic!("the demo never rotated maps");
    }
}
