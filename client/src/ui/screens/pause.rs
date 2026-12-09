//! Esc menu overlay.

use ply_engine::prelude::*;

use crate::app::{Action, AppState};
use crate::ui::{UiActions, widgets};

pub fn draw(ui: &mut Ui<'_, ()>, app: &AppState, actions: &UiActions) {
    widgets::centered(ui, |ui| {
        widgets::panel(ui, 380.0, |ui| {
            widgets::heading(ui, "Paused");
            widgets::button(ui, "Resume", actions, Action::TogglePause);
            if app.lobby.practice_match {
                widgets::button(ui, "Restart match", actions, Action::RestartMatch);
            }
            widgets::button(ui, "Quit to menu", actions, Action::QuitToMenu);
            #[cfg(not(target_arch = "wasm32"))]
            widgets::button(ui, "Quit to desktop", actions, Action::QuitToDesktop);
        });
    });
}
