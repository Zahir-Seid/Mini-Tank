//! Results: rematch or leave.

use minitank_core::sim::phase::{GamePhase, RoundWinner};
use ply_engine::prelude::*;

use crate::app::{Action, AppState};
use crate::ui::{UiActions, theme, widgets};

pub fn draw(ui: &mut Ui<'_, ()>, app: &AppState, actions: &UiActions) {
    widgets::centered(ui, |ui| {
        widgets::panel(ui, 420.0, |ui| {
            widgets::heading(ui, "Match over");
            widgets::divider(ui);
            if let Some(view) = &app.match_view {
                if let GamePhase::MatchOver { winner } = &view.phase {
                    let label = match winner {
                        RoundWinner::Player(slot) => format!("Player {} wins", *slot + 1),
                        RoundWinner::Team(0) => "Red team wins".to_string(),
                        RoundWinner::Team(_) => "Blue team wins".to_string(),
                        RoundWinner::Draw => "Draw".to_string(),
                    };
                    widgets::note(ui, &label, theme::RUST);
                }
                let wins = view
                    .scores
                    .round_wins
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(" - ");
                widgets::note(ui, &format!("round wins: {wins}"), theme::TEXT);
            }
            widgets::button_tinted(ui, "REMATCH", actions, Action::Rematch, theme::RUST);
            widgets::button(ui, "LEAVE", actions, Action::LeaveRoom);
        });
    });
}
