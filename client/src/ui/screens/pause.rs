//! Esc menu overlay.

use ply_engine::prelude::*;

use crate::app::{Action, AppState};
use crate::ui::{UiActions, theme, widgets};

pub fn draw(ui: &mut Ui<'_, ()>, app: &AppState, actions: &UiActions) {
    widgets::centered(ui, |ui| {
        widgets::panel(ui, 380.0, |ui| {
            widgets::heading(ui, "Paused");
            widgets::button_tinted(ui, "RESUME", actions, Action::TogglePause, theme::RUST);
            if app.lobby.practice_match {
                widgets::button(ui, "RESTART MATCH", actions, Action::RestartMatch);
            }
            widgets::button(ui, "QUIT TO MENU", actions, Action::QuitToMenu);
            #[cfg(not(target_arch = "wasm32"))]
            widgets::button(ui, "QUIT TO DESKTOP", actions, Action::QuitToDesktop);
        });
    });
}
