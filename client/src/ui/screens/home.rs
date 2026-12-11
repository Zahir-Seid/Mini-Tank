//! Home: mode picker, quick match, practice and navigation.

use ply_engine::prelude::*;

use crate::app::{Action, AppState};
use crate::ui::{UiActions, theme, widgets};

pub fn draw(ui: &mut Ui<'_, ()>, app: &AppState, actions: &UiActions) {
    widgets::centered(ui, |ui| {
        widgets::panel(ui, 460.0, |ui| {
            widgets::heading(ui, "MiniTank Arena");
            widgets::note(ui, "ISOMETRIC TANK BRAWL", theme::GOLD);
            widgets::divider(ui);
            if let Some(session) = &app.session {
                widgets::note(
                    ui,
                    &format!("signed in as {}", session.username),
                    theme::TEXT_DIM,
                );
            }

            widgets::note(ui, "mode", theme::TEXT_DIM);
            ui.element()
                .width(grow!())
                .height(fit!())
                .layout(|layout| layout.direction(TopToBottom).gap(8))
                .children(|ui| {
                    for (mode, label) in [
                        ("classic_2", "Classic 1v1"),
                        ("classic_3", "Classic 3 players"),
                        ("classic_4", "Classic 4 players"),
                    ] {
                        let tint = if app.selected_mode == mode {
                            theme::ACCENT
                        } else {
                            theme::BUTTON
                        };
                        widgets::button_tinted(
                            ui,
                            label,
                            actions,
                            Action::SelectMode(mode.to_string()),
                            tint,
                        );
                    }
                });

            widgets::button(
                ui,
                "Quick Match",
                actions,
                Action::QuickMatch(app.selected_mode.clone()),
            );
            widgets::button(ui, "Practice (vs bots)", actions, Action::Practice);
            widgets::button(ui, "Private room", actions, Action::OpenPrivateRoom);
            widgets::button(ui, "Settings", actions, Action::OpenSettings);
            widgets::button(ui, "Log out", actions, Action::Logout);
        });
    });
}
