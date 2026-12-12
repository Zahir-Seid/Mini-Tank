//! Home: the landing menu. Modes live in the Play flow, not here.

use ply_engine::prelude::*;

use crate::app::{Action, AppState};
use crate::ui::{UiActions, theme, widgets};

pub fn draw(ui: &mut Ui<'_, ()>, app: &AppState, actions: &UiActions) {
    widgets::menu_shell(ui, app, actions, widgets::Nav::Play, |ui| {
        widgets::heading(ui, "MINITANK ARENA");
        widgets::note(ui, "ISOMETRIC TANK BRAWL", theme::RUST);
        widgets::divider(ui);
        widgets::note(
            ui,
            "Pick a game type, then a lobby size. Bots fill empty seats.",
            theme::TEXT_DIM,
        );
        widgets::spacer(ui, 8.0);
        widgets::button(ui, "PLAY GAME", actions, Action::OpenPlay);
        widgets::button(ui, "PRIVATE ROOM", actions, Action::OpenPrivateRoom);
    });
}
