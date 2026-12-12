//! Waiting for a match. Cancel always works.

use ply_engine::prelude::*;

use crate::app::{Action, AppState};
use crate::ui::{UiActions, theme, widgets};

pub fn draw(ui: &mut Ui<'_, ()>, app: &AppState, actions: &UiActions) {
    widgets::centered(ui, |ui| {
        widgets::panel(ui, 420.0, |ui| {
            widgets::heading(ui, "Finding a match");
            if let Some(mode) = &app.lobby.mode {
                widgets::note(ui, crate::app::state::mode_label(mode), theme::TEXT);
            }
            widgets::note(
                ui,
                "Bots fill empty seats after the timeout.",
                theme::TEXT_DIM,
            );
            widgets::button(ui, "Cancel", actions, Action::CancelQueue);
        });
    });
}
