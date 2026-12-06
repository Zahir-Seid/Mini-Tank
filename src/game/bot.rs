use super::map::Obstacle;
use super::math::{angle_deg, angle_diff_deg, forward, Vec2};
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
        let desired = angle_deg(to_target);
        let diff = angle_diff_deg(bot.rotation_deg, desired);
        let skill = skill.clamp(0.0, 1.0);
        let tolerance = 6.0 + (1.0 - skill) * 18.0;

        let facing = forward(bot.rotation_deg);
        let look = bot.position + facing * dist.min(400.0);
        let blocked = obstacles
            .iter()
            .filter(|o| !o.is_hazard())
            .any(|o| o.raycast(bot.position, look).is_some());

        let hazard_ahead = obstacles.iter().filter(|o| o.is_hazard()).any(|o| {
            o.raycast(bot.position, bot.position + facing * 60.0)
                .is_some()
        });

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
