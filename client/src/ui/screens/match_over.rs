//! Results: rematch or leave.

use ply_engine::prelude::*;

use crate::app::{Action, AppState};
use crate::ui::{UiActions, theme, widgets};

pub fn draw(ui: &mut Ui<'_, ()>, app: &AppState, actions: &UiActions) {
    widgets::centered(ui, |ui| {
        widgets::panel(ui, 420.0, |ui| {
            widgets::heading(ui, "Match over");
            if let Some(view) = &app.match_view {
                let wins = view
                    .scores
                    .round_wins
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(" - ");
                widgets::note(ui, &format!("round wins: {wins}"), theme::TEXT);
            }
            widgets::button(ui, "Rematch", actions, Action::Rematch);
            widgets::button(ui, "Leave", actions, Action::LeaveRoom);
        });
    });
}
