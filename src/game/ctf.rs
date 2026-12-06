use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use super::math::Vec2;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum FlagStatus {
    AtBase,
    Carried { by_player: Uuid },
    /// Dropped on death. Auto-returns when `return_ticks` reaches 0.
    Dropped {
        position: Vec2,
        return_ticks: u32,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Flag {
    /// 0 = Red, 1 = Blue.
    pub team: u8,
    pub status: FlagStatus,
    pub base_position: Vec2,
}

impl Flag {
    pub fn new(team: u8, base_position: Vec2) -> Self {
        Self {
            team,
            status: FlagStatus::AtBase,
            base_position,
        }
    }

    pub fn is_at_base(&self) -> bool {
        matches!(self.status, FlagStatus::AtBase)
    }

    pub fn carrier(&self) -> Option<Uuid> {
        match &self.status {
            FlagStatus::Carried { by_player } => Some(*by_player),
            _ => None,
        }
    }

    pub fn pick_up(&mut self, player_id: Uuid) {
        self.status = FlagStatus::Carried {
            by_player: player_id,
        };
    }

    pub fn drop(&mut self, position: Vec2, return_ticks: u32) {
        self.status = FlagStatus::Dropped {
            position,
            return_ticks,
        };
    }

    pub fn reset(&mut self) {
        self.status = FlagStatus::AtBase;
    }

    /// Tick a dropped flag's auto-return timer. Returns true when it returned.
    pub fn tick_dropped(&mut self) -> bool {
        let should_return =
            if let FlagStatus::Dropped { return_ticks, .. } = &mut self.status {
                if *return_ticks > 0 {
                    *return_ticks -= 1;
                }
                *return_ticks == 0
            } else {
                false
            };
        if should_return {
            self.status = FlagStatus::AtBase;
        }
        should_return
    }
}
