//! Play flow: game type first, then lobby size (online or vs bots).

use ply_engine::prelude::*;

use crate::app::{Action, AppState};
use crate::ui::{UiActions, theme, widgets};

pub fn draw(ui: &mut Ui<'_, ()>, app: &AppState, actions: &UiActions) {
    widgets::menu_shell(ui, app, actions, Some(widgets::Nav::Play), |ui| {
        widgets::heading(ui, "PLAY");
        widgets::divider(ui);

        match app.play.family {
            None => {
                widgets::section(ui, "GAME TYPE");
                widgets::note(
                    ui,
                    "Deathmatch is free-for-all. Capture the Flag is team-based.",
                    theme::TEXT_DIM,
                );
                widgets::button(
                    ui,
                    "DEATHMATCH",
                    actions,
                    Action::SelectFamily(crate::app::state::ModeFamily::Deathmatch),
                );
                widgets::button(
                    ui,
                    "CAPTURE THE FLAG",
                    actions,
                    Action::SelectFamily(crate::app::state::ModeFamily::Ctf),
                );
            }
            Some(family) => {
                widgets::section(ui, family.label());

                // Online or bots.
                ui.element()
                    .width(grow!())
                    .height(fit!())
                    .layout(|layout| layout.direction(LeftToRight).gap(8))
                    .children(|ui| {
                        widgets::button_tinted(
                            ui,
                            "ONLINE",
                            actions,
                            Action::SetPractice(false),
                            if app.play.practice {
                                theme::BUTTON
                            } else {
                                theme::RUST
                            },
                        );
                        widgets::button_tinted(
                            ui,
                            "VS BOTS",
                            actions,
                            Action::SetPractice(true),
                            if app.play.practice {
                                theme::RUST
                            } else {
                                theme::BUTTON
                            },
                        );
                    });

                widgets::spacer(ui, 4.0);
                widgets::section(ui, "LOBBY SIZE");
                for (mode, label) in family.modes() {
                    let action = if app.play.practice {
                        Action::Practice(mode.to_string())
                    } else {
                        Action::QuickMatch(mode.to_string())
                    };
                    widgets::button(ui, label, actions, action);
                }

                widgets::spacer(ui, 4.0);
                widgets::button(ui, "BACK", actions, Action::BackFromPlay);
            }
        }
    });
}
