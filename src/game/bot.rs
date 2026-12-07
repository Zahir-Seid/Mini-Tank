use super::map::Obstacle;
use super::math::{Vec2, angle_deg, angle_diff_deg, forward};
use super::player::{Input, Player};
use super::rng::SplitMix64;
use super::tuning::Tuning;

/// Bot brain. Bots drive the same one-button interface as humans:
/// no direct rotation, no direct firing, only `button` + `press_seq`.
pub struct BotBrain;

impl BotBrain {
    /// `skill` is 0..=1. Higher skill means tighter aim tolerance.
    pub fn compute_input(
        bot: &Player,
        target: Option<Vec2>,
        obstacles: &[Obstacle],
        _tuning: &Tuning,
        rng: &mut SplitMix64,
        skill: f32,
    ) -> Input {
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
        let skill = skill.clamp(0.0, 1.0);
        let tolerance = 6.0 + (1.0 - skill) * 18.0;

        // Bullets are stopped by walls, pillars and crates; hazards let them
        // pass, so only real cover counts as a blocked firing line.
        let blocked = obstacles
            .iter()
            .filter(|obstacle| obstacle.blocks_bullets())
            .any(|obstacle| obstacle.raycast(bot.position, target).is_some());

        // Look-ahead in the travel direction. The spec forbids holding toward
        // a hazard, so the approach branch is gated on this.
        let look_ahead = bot.position + facing * 60.0;
        let hazard_ahead = obstacles
            .iter()
            .filter(|obstacle| obstacle.is_hazard())
            .any(|obstacle| obstacle.raycast(bot.position, look_ahead).is_some());

        if diff.abs() < tolerance && !blocked && rng.chance(0.25) {
            // Aimed: press once (fire edge).
            return Input {
                button: true,
                press_seq: bot.last_press_seq + 1,
            };
        }

        if dist > 120.0
            && diff.abs() < tolerance * 2.0
            && !blocked
            && !hazard_ahead
            && rng.chance(0.6)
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

/// Nearest living enemy position.
pub fn nearest_target(bot: &Player, players: &[Player]) -> Option<Vec2> {
    players
        .iter()
        .filter(|p| p.id != bot.id && p.is_alive())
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
                1.0,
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
                1.0,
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
                BotBrain::compute_input(&bot, Some(target), &[], &Tuning::default(), &mut rng, 1.0);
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
                0.5,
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
}
