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
        let desired = angle_deg(to_target);
        let diff = angle_diff_deg(current, desired);
        let skill = bots.skill.clamp(0.0, 1.0);
        let tolerance = bots.aim_tolerance_deg + (1.0 - skill) * bots.aim_tolerance_skill_deg;

        // Bullets are stopped by walls, pillars and crates; hazards let them
        // pass, so only real cover counts as a blocked firing line.
        let blocked = obstacles
            .iter()
            .filter(|obstacle| obstacle.blocks_bullets())
            .any(|obstacle| obstacle.raycast(bot.position, target).is_some());

        // Look-ahead in the travel direction. The spec forbids holding toward
        // a hazard, so the approach branch is gated on this.
        let look_ahead = bot.position + facing * bots.hazard_lookahead;
        let hazard_ahead = obstacles
            .iter()
            .filter(|obstacle| obstacle.is_hazard())
            .any(|obstacle| obstacle.raycast(bot.position, look_ahead).is_some());

        if diff.abs() < tolerance && !blocked && rng.chance(bots.fire_chance) {
            // Aimed: press once (fire edge).
            return Input {
                button: true,
                press_seq: bot.last_press_seq + 1,
            };
        }

        if dist > bots.approach_distance
            && diff.abs() < tolerance * bots.approach_tolerance_factor
            && !blocked
            && !hazard_ahead
            && rng.chance(bots.approach_chance)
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
    use crate::game::map::{GameMap, Obstacle};
    use crate::game::math::wrap_deg;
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
