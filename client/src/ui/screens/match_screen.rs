//! In-match UI: the chat box. The world and HUD are drawn by `render`.

use ply_engine::prelude::*;

use crate::app::{Action, AppState};
use crate::ui::{UiActions, theme, widgets};

pub fn draw(ui: &mut Ui<'_, ()>, app: &AppState, actions: &UiActions) {
    if !app.chat.open && app.chat.lines.is_empty() {
        return;
    }

    ui.element()
        .width(grow!())
        .height(grow!())
        .layout(|layout| layout.align(Left, Bottom).padding(12))
        .children(|ui| {
            widgets::panel(ui, 540.0, |ui| {
                for line in app.chat.lines.iter().rev().take(6).rev() {
                    ui.text(&format!("{}: {}", line.username, line.content), |text| {
                        text.font_size(14).color(theme::TEXT)
                    });
                }
                if app.chat.open {
                    widgets::text_field(
                        ui,
                        "message, Enter to send",
                        false,
                        actions,
                        Action::ChatChanged,
                        Some(Action::SendChat),
                    );
                }
            });
        });
}
