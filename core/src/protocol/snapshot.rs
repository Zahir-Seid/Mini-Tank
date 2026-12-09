use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::sim::ctf::FlagStatus;
use crate::sim::map::GameMap;
use crate::sim::math::Vec2;
use crate::sim::phase::GamePhase;
use crate::sim::powerup::PowerUpKind;
use crate::sim::state::{GameEvent, GameMode, GameState};
use crate::sim::tuning::Tuning;

/// Static data sent once when a client attaches to a room.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RoomStateDto {
    pub room_id: Uuid,
    pub mode: GameMode,
    pub map: GameMap,
    pub players: Vec<PlayerInfoDto>,
    pub tuning: Tuning,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PlayerInfoDto {
    pub id: Uuid,
    pub username: String,
    pub color_slot: u8,
    pub team: Option<u8>,
}

/// Per-tick dynamic data only. Never contains the map or static tuning.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SnapshotDto {
    pub tick: u64,
    pub phase: GamePhase,
    pub round: u32,
    pub tanks: Vec<TankDto>,
    pub bullets: Vec<BulletDto>,
    pub powerups: Vec<PowerupDto>,
    pub flags: Vec<FlagDto>,
    pub scores: ScoresDto,
    pub events: Vec<GameEvent>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TankDto {
    pub id: Uuid,
    pub color_slot: u8,
    pub team: Option<u8>,
    pub position: Vec2,
    pub rotation_deg: f32,
    pub velocity: Vec2,
    pub alive: bool,
    pub disconnected: bool,
    pub bot: bool,
    pub shield: bool,
    pub rapid_fire: bool,
    pub multi_shot: bool,
    /// Remaining buff ticks, for HUD timers.
    pub shield_ticks: u32,
    pub rapid_ticks: u32,
    pub multi_ticks: u32,
    pub carrying_flag: Option<u8>,
    pub kills: u32,
    pub deaths: u32,
    /// Highest `press_seq` the server has consumed for this tank. Clients use
    /// it to reconcile predicted input.
    pub ack_seq: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct BulletDto {
    pub id: u32,
    pub owner_slot: u8,
    pub position: Vec2,
    pub velocity: Vec2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PowerupDto {
    pub id: u32,
    pub kind: PowerUpKind,
    pub position: Vec2,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct FlagDto {
    pub team: u8,
    pub status: FlagStatus,
    pub position: Vec2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ScoresDto {
    pub round_wins: Vec<u32>,
    pub captures: Vec<u32>,
    pub ctf_ticks: u32,
}

impl GameState {
    pub fn room_state_dto(&self, room_id: Uuid) -> RoomStateDto {
        RoomStateDto {
            room_id,
            mode: self.mode,
            map: self.map.clone(),
            players: self
                .players
                .iter()
                .map(|player| PlayerInfoDto {
                    id: player.id,
                    username: player.username.clone(),
                    color_slot: player.color_slot,
                    team: player.team,
                })
                .collect(),
            tuning: self.tuning.clone(),
        }
    }

    pub fn snapshot_dto(&self, events: Vec<GameEvent>) -> SnapshotDto {
        SnapshotDto {
            tick: self.tick,
            phase: self.phase.clone(),
            round: self.round,
            tanks: self
                .players
                .iter()
                .map(|player| TankDto {
                    id: player.id,
                    color_slot: player.color_slot,
                    team: player.team,
                    position: player.position,
                    rotation_deg: player.rotation_deg,
                    velocity: player.velocity,
                    alive: player.is_alive(),
                    disconnected: player.is_disconnected(),
                    bot: player.is_bot(),
                    shield: player.shield_ticks > 0,
                    rapid_fire: player.rapid_ticks > 0,
                    multi_shot: player.multi_ticks > 0,
                    shield_ticks: player.shield_ticks,
                    rapid_ticks: player.rapid_ticks,
                    multi_ticks: player.multi_ticks,
                    carrying_flag: player.carrying_flag,
                    kills: player.kills,
                    deaths: player.deaths,
                    ack_seq: player.last_press_seq,
                })
                .collect(),
            bullets: self
                .bullets
                .iter()
                .map(|bullet| BulletDto {
                    id: bullet.id,
                    owner_slot: bullet.owner_slot,
                    position: bullet.position,
                    velocity: bullet.velocity,
                })
                .collect(),
            powerups: self
                .powerups
                .iter()
                .map(|powerup| PowerupDto {
                    id: powerup.id,
                    kind: powerup.kind,
                    position: powerup.position,
                    active: powerup.active,
                })
                .collect(),
            flags: self
                .flags
                .iter()
                .map(|flag| {
                    let position = match &flag.status {
                        FlagStatus::AtBase => flag.base_position,
                        FlagStatus::Dropped { position, .. } => *position,
                        FlagStatus::Carried { by_player } => self
                            .players
                            .iter()
                            .find(|player| player.id == *by_player)
                            .map(|player| player.position)
                            .unwrap_or(flag.base_position),
                    };
                    FlagDto {
                        team: flag.team,
                        status: flag.status.clone(),
                        position,
                    }
                })
                .collect(),
            scores: ScoresDto {
                round_wins: self.round_wins.clone(),
                captures: self.captures.clone(),
                ctf_ticks: self.ctf_ticks,
            },
            events,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::player::Player;

    fn ctf_state() -> GameState {
        let mut state = GameState::new(
            GameMode::Ctf,
            GameMap::by_id(4).unwrap(),
            Tuning::default(),
            7,
        );
        state.add_player(Player::new(
            Uuid::from_u128(1),
            "a".to_string(),
            0,
            Some(0),
            Vec2::ZERO,
        ));
        state.add_player(Player::new(
            Uuid::from_u128(2),
            "b".to_string(),
            1,
            Some(1),
            Vec2::ZERO,
        ));
        state
    }

    #[test]
    fn room_state_has_static_map_and_roster() {
        let state = ctf_state();
        let room_id = Uuid::from_u128(99);
        let dto = state.room_state_dto(room_id);

        assert_eq!(dto.room_id, room_id);
        assert_eq!(dto.mode, GameMode::Ctf);
        assert_eq!(dto.map.id, 4);
        assert_eq!(dto.players.len(), 2);
        assert_eq!(dto.players[0].username, "a");
        assert_eq!(dto.players[1].team, Some(1));
        assert_eq!(dto.tuning.tick_rate_hz, 30);
    }

    #[test]
    fn snapshot_has_dynamic_data_and_events() {
        let mut state = ctf_state();
        state.tick = 42;
        state.phase = GamePhase::InProgress;
        state.players[0].position = Vec2::new(10.0, 20.0);
        state.players[0].shield_ticks = 5;
        state.players[1].carrying_flag = Some(0);

        let events = vec![GameEvent::BulletHit {
            position: Vec2::new(1.0, 2.0),
        }];
        let dto = state.snapshot_dto(events);

        assert_eq!(dto.tick, 42);
        assert_eq!(dto.tanks.len(), 2);
        assert_eq!(dto.tanks[0].position, Vec2::new(10.0, 20.0));
        assert!(dto.tanks[0].shield);
        assert_eq!(dto.tanks[1].carrying_flag, Some(0));
        assert_eq!(dto.flags.len(), 2);
        assert_eq!(dto.events.len(), 1);
    }

    #[test]
    fn reset_match_clears_scores_and_starts_countdown() {
        let mut state = ctf_state();
        state.captures = vec![2, 1];
        state.round_wins = vec![1, 2, 0, 0];
        state.round = 3;
        state.players[0].kills = 5;

        state.reset_match();

        assert_eq!(state.captures, vec![0, 0]);
        assert_eq!(state.round_wins, vec![0, 0, 0, 0]);
        assert_eq!(state.round, 1);
        assert_eq!(state.players[0].kills, 0);
        assert!(matches!(state.phase, GamePhase::Countdown { .. }));
    }
}
