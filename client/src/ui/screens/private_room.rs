//! Private room: create, join by code, roster and host start.

use ply_engine::prelude::*;

use crate::app::{Action, AppState};
use crate::ui::{UiActions, theme, widgets};

fn mode_button(
    ui: &mut Ui<'_, ()>,
    label: &str,
    selected: bool,
    actions: &UiActions,
    action: Action,
) {
    let tint = if selected {
        theme::ACCENT
    } else {
        theme::BUTTON
    };
    widgets::button_tinted(ui, label, actions, action, tint);
}

pub fn draw(ui: &mut Ui<'_, ()>, app: &AppState, actions: &UiActions) {
    widgets::centered(ui, |ui| {
        widgets::panel(ui, 560.0, |ui| {
            widgets::heading(ui, "Private room");

            if app.private.invite_code.is_some() {
                // ---- in a room ----
                let code = app.private.invite_code.clone().unwrap_or_default();
                widgets::note(ui, &format!("invite code: {code}"), theme::TEXT);
                widgets::button(ui, "Copy code", actions, Action::CopyInviteCode);

                if let Some(view) = &app.match_view {
                    widgets::note(ui, "players", theme::TEXT_DIM);
                    for player in &view.room.players {
                        let you = app
                            .session
                            .as_ref()
                            .map(|session| session.player_id == player.id)
                            .unwrap_or(false);
                        widgets::note(
                            ui,
                            &format!(
                                "  {} ({}){}",
                                player.username,
                                player.color_slot + 1,
                                if you { " - you" } else { "" }
                            ),
                            theme::TEXT,
                        );
                    }
                }

                if app.private.is_host {
                    widgets::button(ui, "Start match", actions, Action::StartPrivateRoom);
                } else {
                    widgets::note(ui, "waiting for the host to start", theme::TEXT_DIM);
                }
                widgets::button(ui, "Leave", actions, Action::LeaveRoom);
            } else {
                // ---- create ----
                widgets::note(ui, "create", theme::TEXT_DIM);
                ui.element()
                    .width(grow!())
                    .height(fit!())
                    .layout(|layout| layout.direction(TopToBottom).gap(8))
                    .children(|ui| {
                        for mode in ["classic_2", "classic_3", "classic_4", "ctf_2v2", "ctf_3v3"] {
                            mode_button(
                                ui,
                                mode,
                                app.private.mode == mode,
                                actions,
                                Action::PrivateModeChanged(mode.to_string()),
                            );
                        }
                        for map_id in 1..=5u8 {
                            mode_button(
                                ui,
                                &format!("map {map_id}"),
                                app.private.map_id == map_id,
                                actions,
                                Action::PrivateMapChanged(map_id),
                            );
                        }
                    });
                widgets::button(ui, "Create room", actions, Action::CreatePrivate);

                // ---- join ----
                widgets::note(ui, "join", theme::TEXT_DIM);
                widgets::text_field(
                    ui,
                    "invite code",
                    false,
                    actions,
                    Action::PrivateCodeChanged,
                    Some(Action::JoinPrivate),
                );
                widgets::button(ui, "Join room", actions, Action::JoinPrivate);
                widgets::button(ui, "Back", actions, Action::CloseSettings);
            }
        });
    });
}
