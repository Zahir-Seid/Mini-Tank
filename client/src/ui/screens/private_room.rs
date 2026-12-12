//! Private room: create, join by code, roster and host start.

use ply_engine::prelude::*;

use crate::app::state::{map_valid_for, mode_label};
use crate::app::{Action, AppState};
use crate::ui::{UiActions, theme, widgets};

fn choice_button(
    ui: &mut Ui<'_, ()>,
    label: &str,
    selected: bool,
    actions: &UiActions,
    action: Action,
) {
    widgets::button_tinted(
        ui,
        label,
        actions,
        action,
        if selected { theme::RUST } else { theme::BUTTON },
    );
}

pub fn draw(ui: &mut Ui<'_, ()>, app: &AppState, actions: &UiActions) {
    widgets::menu_shell(ui, app, actions, Some(widgets::Nav::PrivateRoom), |ui| {
        widgets::heading(ui, "PRIVATE ROOM");
        widgets::divider(ui);

        if app.private.invite_code.is_some() {
            // ---- in a room ----
            let code = app.private.invite_code.clone().unwrap_or_default();
            widgets::section(ui, "INVITE CODE");
            widgets::note(ui, &code, theme::TEXT);
            widgets::button(ui, "COPY CODE", actions, Action::CopyInviteCode);

            if let Some(view) = &app.match_view {
                widgets::section(ui, "PLAYERS");
                for player in &view.room.players {
                    let you = app
                        .session
                        .as_ref()
                        .map(|session| session.player_id == player.id)
                        .unwrap_or(false);
                    widgets::note(
                        ui,
                        &format!(
                            "{} ({}){}",
                            player.username,
                            player.color_slot + 1,
                            if you { " - you" } else { "" }
                        ),
                        theme::TEXT,
                    );
                }
            }

            if app.private.is_host {
                widgets::button(ui, "START MATCH", actions, Action::StartPrivateRoom);
            } else {
                widgets::note(ui, "Waiting for the host to start.", theme::TEXT_DIM);
            }
            widgets::button(ui, "LEAVE", actions, Action::LeaveRoom);
        } else {
            // ---- create ----
            widgets::section(ui, "CREATE");
            for mode in ["classic_2", "classic_3", "classic_4", "ctf_2v2", "ctf_3v3"] {
                choice_button(
                    ui,
                    mode_label(mode),
                    app.private.mode == mode,
                    actions,
                    Action::PrivateModeChanged(mode.to_string()),
                );
            }

            widgets::section(ui, "MAP");
            ui.element()
                .width(grow!())
                .height(fit!())
                .layout(|layout| layout.direction(LeftToRight).gap(8))
                .children(|ui| {
                    for map_id in 1..=5u8 {
                        if !map_valid_for(&app.private.mode, map_id) {
                            continue;
                        }
                        let name = minitank_core::sim::map::GameMap::by_id(map_id)
                            .map(|map| map.name)
                            .unwrap_or_else(|| format!("MAP {map_id}"));
                        choice_button(
                            ui,
                            &name,
                            app.private.map_id == map_id,
                            actions,
                            Action::PrivateMapChanged(map_id),
                        );
                    }
                });
            widgets::button(ui, "CREATE ROOM", actions, Action::CreatePrivate);

            // ---- join ----
            widgets::section(ui, "JOIN");
            widgets::text_field(
                ui,
                "invite code",
                false,
                actions,
                Action::PrivateCodeChanged,
                Some(Action::JoinPrivate),
            );
            widgets::button(ui, "JOIN ROOM", actions, Action::JoinPrivate);
            widgets::button(ui, "BACK", actions, Action::BackToMenu);
        }
    });
}
