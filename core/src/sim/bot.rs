use super::map::Obstacle;
use super::math::{Vec2, angle_deg, angle_diff_deg, forward};
use super::player::{Input, Player};
use super::rng::SplitMix64;
use super::tuning::Tuning;

/// Bot brain. Bots drive the same one-button interface as humans:
/// no direct rotation, no direct firing, only `button` + `press_seq`.
pub struct BotBrain;

impl BotBrain {
    /// Drive a bot through the same one-button interface as a human.
    /// Behavior constants live in `Tuning::bot`.
    pub fn compute_input(
        bot: &Player,
        target: Option<Vec2>,
        obstacles: &[Obstacle],
        tuning: &Tuning,
        rng: &mut SplitMix64,
    ) -> Input {
        let bots = &tuning.bot;
        let idle = Input {
            button: false,
            press_seq: bot.last_press_seq,
        };
        if !bot.is_alive() {
            return idle;
        }
        let Some(target) = target else {
            return idle;
        };

        let to_target = target - bot.position;
        let dist = to_target.length();
        // `forward()` uses 0° = down, while `angle_deg` is atan2 in screen
        // space. Compare the actual facing vector's angle instead of mixing
        // the two conventions.
        let facing = forward(bot.rotation_deg);
        let current = angle_deg(facing);
        let target_angle = angle_deg(to_target);
        let skill = bots.skill.clamp(0.0, 1.0);
        let tolerance = bots.aim_tolerance_deg + (1.0 - skill) * bots.aim_tolerance_skill_deg;

        // Bullets are stopped by walls, pillars and crates; hazards let them
        // pass, so only real cover counts as a blocked firing line. Keep the
        // nearest hit distance to steer around the cover.
        let mut blocking: Option<(Vec2, f32)> = None;
        for obstacle in obstacles
            .iter()
            .filter(|obstacle| obstacle.blocks_bullets())
        {
            if let Some(distance) = obstacle.raycast(bot.position, target)
                && blocking.is_none_or(|(_, best)| distance < best)
            {
                blocking = Some((obstacle.position, distance));
            }
        }
        let blocked = blocking.is_some();

        // Look-ahead in the travel direction. The spec forbids holding toward
        // a hazard, so the approach branch is gated on this.
        let look_ahead = bot.position + facing * bots.hazard_lookahead;
        let hazard_ahead = obstacles
            .iter()
            .filter(|obstacle| obstacle.is_hazard())
            .any(|obstacle| obstacle.raycast(bot.position, look_ahead).is_some());

        // Cover blocks the firing line: follow the obstacle's tangent toward
        // the side the target is on instead of spinning in place forever.
        let desired = match blocking {
            Some((center, distance)) => {
                let hit = bot.position + to_target.normalized() * distance;
                let away = (hit - bot.position).normalized();
                let mut tangent = Vec2::new(-away.y, away.x);
                if tangent.dot(target - center) < 0.0 {
                    tangent = Vec2::new(away.y, -away.x);
                }
                angle_deg(tangent)
            }
            None => target_angle,
        };
        let diff = angle_diff_deg(current, desired);

        if diff.abs() < tolerance && !blocked && rng.chance(bots.fire_chance) {
            // Aimed: press once (fire edge).
            return Input {
                button: true,
                press_seq: bot.last_press_seq + 1,
            };
        }

        // Close in when far, or whenever cover blocks the shot.
        let wants_distance = blocked || dist > bots.approach_distance;
        // Once a bot starts thrusting, keep holding while it stays aimed:
        // velocity is zeroed on every release, so a per-tick coin flip would
        // stutter one-tick bursts instead of moving.
        if wants_distance
            && diff.abs() < tolerance * bots.approach_tolerance_factor
            && !hazard_ahead
            && (bot.held || rng.chance(bots.approach_chance))
        {
            // Approach without a new press edge.
            return Input {
                button: true,
                press_seq: bot.last_press_seq,
            };
        }

        // Idle: let the automatic spin search for the target angle.
        idle
    }
}

/// Nearest living enemy position. Teammates are never targets: in CTF both
/// teammates share a team, in Classic every other tank is an enemy.
pub fn nearest_target(bot: &Player, players: &[Player]) -> Option<Vec2> {
    players
        .iter()
        .filter(|p| p.id != bot.id && p.is_alive() && !(bot.team.is_some() && p.team == bot.team))
        .min_by(|a, b| {
            let da = (a.position - bot.position).length_sq();
            let db = (b.position - bot.position).length_sq();
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|p| p.position)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::map::{GameMap, Obstacle};
    use crate::sim::math::wrap_deg;
    use uuid::Uuid;

    fn bot_at(position: Vec2) -> Player {
        Player::new(Uuid::from_u128(1), "bot".to_string(), 0, None, position)
    }

    /// Point the tank at `target` using the sim's rotation convention.
    fn aim_at(bot: &mut Player, target: Vec2) {
        let to = target - bot.position;
        bot.rotation_deg = wrap_deg(angle_deg(to) - 90.0);
    }

    fn hazard_at(map: &GameMap) -> Obstacle {
        map.obstacles
            .iter()
            .find(|obstacle| obstacle.is_hazard())
            .expect("test map needs a hazard")
            .clone()
    }

    #[test]
    fn never_holds_toward_a_hazard() {
        let map = GameMap::by_id(1).unwrap();
        let hazard = hazard_at(&map);
        let mut bot = bot_at(hazard.position - Vec2::new(60.0, 0.0));
        let target = hazard.position + Vec2::new(300.0, 0.0);
        aim_at(&mut bot, target);

        for seed in 0..256 {
            let mut rng = SplitMix64::new(seed);
            let input = BotBrain::compute_input(
                &bot,
                Some(target),
                &map.obstacles,
                &Tuning::default(),
                &mut rng,
            );
            let holding = input.button && input.press_seq == bot.last_press_seq;
            assert!(
                !holding,
                "bot held toward a hazard with seed {seed}: {input:?}"
            );
        }
    }

    #[test]
    fn fires_only_with_a_clear_line() {
        let wall = Obstacle::wall(100.0, 0.0, 10.0, 100.0);
        let mut bot = bot_at(Vec2::new(0.0, 0.0));
        let target = Vec2::new(200.0, 0.0);
        aim_at(&mut bot, target);

        for seed in 0..256 {
            let mut rng = SplitMix64::new(seed);
            let input = BotBrain::compute_input(
                &bot,
                Some(target),
                std::slice::from_ref(&wall),
                &Tuning::default(),
                &mut rng,
            );
            assert_eq!(
                input.press_seq, bot.last_press_seq,
                "fired through a wall with seed {seed}: {input:?}"
            );
        }
    }

    #[test]
    fn fires_at_a_clear_target() {
        let mut bot = bot_at(Vec2::new(0.0, 0.0));
        let target = Vec2::new(200.0, 0.0);
        aim_at(&mut bot, target);

        let fired = (0..256).any(|seed| {
            let mut rng = SplitMix64::new(seed);
            let input =
                BotBrain::compute_input(&bot, Some(target), &[], &Tuning::default(), &mut rng);
            input.press_seq > bot.last_press_seq
        });
        assert!(fired, "bot never fired with a clear line");
    }

    #[test]
    fn blocked_bot_circles_cover_instead_of_spinning_forever() {
        let map = GameMap::by_id(1).expect("map 1");
        // A target on the far side of two pillars from the bot.
        let mut bot = bot_at(Vec2::new(100.0, 240.0));
        let target = Some(Vec2::new(1180.0, 240.0));
        let tuning = Tuning::default();
        let mut rng = SplitMix64::new(7);

        // Sweep every facing: with cover in the way at least some facings
        // must produce a thrust toward a flank, never an endless idle.
        let mut thrust = false;
        for step in 0..720 {
            bot.rotation_deg = step as f32 * 0.5;
            let input = BotBrain::compute_input(&bot, target, &map.obstacles, &tuning, &mut rng);
            if input.button && input.press_seq == bot.last_press_seq {
                thrust = true;
                break;
            }
        }
        assert!(thrust, "a bot behind cover must try to move around it");
    }

    #[test]
    fn two_bots_close_in_and_fight() {
        use crate::sim::player::Controller;
        use crate::sim::state::{GameMode, GameState};

        let mut state = GameState::new(
            GameMode::Classic,
            GameMap::by_id(1).expect("map 1"),
            Tuning::default(),
            7,
        );
        let id_a = Uuid::from_u128(1);
        let id_b = Uuid::from_u128(2);
        let mut a = Player::new(id_a, "a".to_string(), 0, None, Vec2::ZERO);
        a.controller = Controller::Bot;
        let mut b = Player::new(id_b, "b".to_string(), 1, None, Vec2::ZERO);
        b.controller = Controller::Bot;
        state.add_player(a);
        state.add_player(b);
        // Opposite sides with pillars in between.
        state.players[0].position = Vec2::new(100.0, 240.0);
        state.players[1].position = Vec2::new(1180.0, 240.0);
        state.phase = crate::sim::phase::GamePhase::InProgress;

        let initial_entities = state.next_entity_id;
        let mut rng = SplitMix64::new(11);

        for _ in 0..1200 {
            let players = state.players.clone();
            for bot in players.iter().filter(|p| p.is_bot()) {
                let input = BotBrain::compute_input(
                    bot,
                    nearest_target(bot, &players),
                    &state.obstacles,
                    &state.tuning,
                    &mut rng,
                );
                state.queue_input(bot.id, input);
            }
            state.step();
        }

        assert!(
            state.next_entity_id > initial_entities,
            "bots must fire at each other"
        );
    }

    #[test]
    fn only_uses_the_button_and_press_seq() {
        let map = GameMap::by_id(4).unwrap();
        let mut bot = bot_at(map.spawns_by_slot[0]);
        let target = map.spawns_by_slot[1];
        aim_at(&mut bot, target);

        for seed in 0..64 {
            let mut rng = SplitMix64::new(seed);
            let input = BotBrain::compute_input(
                &bot,
                Some(target),
                &map.obstacles,
                &Tuning::default(),
                &mut rng,
            );
            assert!(
                input.press_seq == bot.last_press_seq || input.press_seq == bot.last_press_seq + 1,
                "press_seq jumped: {input:?}"
            );
            if !input.button {
                assert_eq!(
                    input.press_seq, bot.last_press_seq,
                    "release must not create a fire edge"
                );
            }
        }
    }

    #[test]
    fn never_targets_a_teammate() {
        let bot = Player::new(
            Uuid::from_u128(1),
            "bot".to_string(),
            0,
            Some(0),
            Vec2::ZERO,
        );
        let teammate = Player::new(
            Uuid::from_u128(2),
            "mate".to_string(),
            1,
            Some(0),
            Vec2::new(10.0, 0.0),
        );
        let enemy = Player::new(
            Uuid::from_u128(3),
            "enemy".to_string(),
            2,
            Some(1),
            Vec2::new(500.0, 0.0),
        );

        let target =
            nearest_target(&bot, &[teammate.clone(), enemy.clone()]).expect("an enemy is present");
        assert_eq!(
            target, enemy.position,
            "must aim at the enemy, not the teammate"
        );

        // Only a teammate left: no target at all.
        assert!(nearest_target(&bot, &[teammate]).is_none());

        // Classic has no teams: every other tank is an enemy.
        let classic_bot = Player::new(Uuid::from_u128(4), "solo".to_string(), 0, None, Vec2::ZERO);
        let other = Player::new(
            Uuid::from_u128(5),
            "other".to_string(),
            1,
            None,
            Vec2::new(50.0, 0.0),
        );
        assert!(nearest_target(&classic_bot, &[other]).is_some());
    }
}
