//! Home: quick match per Classic mode.

use ply_engine::prelude::*;

use crate::app::{Action, AppState};
use crate::ui::{UiActions, theme, widgets};

pub fn draw(ui: &mut Ui<'_, ()>, app: &AppState, actions: &UiActions) {
    widgets::centered(ui, |ui| {
        widgets::panel(ui, 420.0, |ui| {
            widgets::heading(ui, "Quick Match");
            if let Some(session) = &app.session {
                widgets::note(
                    ui,
                    &format!("signed in as {}", session.username),
                    theme::TEXT_DIM,
                );
            }
            for (mode, label) in [
                ("classic_2", "Classic 1v1"),
                ("classic_3", "Classic 3 players"),
                ("classic_4", "Classic 4 players"),
            ] {
                widgets::button(ui, label, actions, Action::QuickMatch(mode.to_string()));
            }
            widgets::button(ui, "Practice (vs bots)", actions, Action::Practice);
            widgets::button(ui, "Log out", actions, Action::Logout);
        });
    });
}
