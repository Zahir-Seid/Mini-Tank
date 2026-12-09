//! Settings: volumes, screen shake, debug overlay, button rebinding.

use ply_engine::prelude::*;

use crate::app::state::VolumeChannel;
use crate::app::{Action, AppState};
use crate::ui::{UiActions, theme, widgets};

fn on_off(value: bool) -> &'static str {
    if value { "on" } else { "off" }
}

pub fn draw(ui: &mut Ui<'_, ()>, app: &AppState, actions: &UiActions) {
    widgets::centered(ui, |ui| {
        widgets::panel(ui, 440.0, |ui| {
            widgets::heading(ui, "Settings");

            for (label, channel, value) in [
                ("Master", VolumeChannel::Master, app.settings.master_volume),
                (
                    "Effects",
                    VolumeChannel::Effects,
                    app.settings.effects_volume,
                ),
                ("Music", VolumeChannel::Music, app.settings.music_volume),
            ] {
                widgets::button(
                    ui,
                    &format!("{label} volume: {:.0}%", value * 100.0),
                    actions,
                    Action::CycleVolume(channel),
                );
            }

            widgets::button(
                ui,
                &format!("Screen shake: {}", on_off(app.settings.screen_shake)),
                actions,
                Action::ToggleScreenShake,
            );
            widgets::button(
                ui,
                &format!("Debug overlay: {}", on_off(app.settings.debug_overlay)),
                actions,
                Action::ToggleDebugSetting,
            );
            if app.settings.rebinding {
                widgets::note(ui, "Press the new button key...", theme::ACCENT);
            } else {
                widgets::button(
                    ui,
                    &format!("Button key: {}", app.settings.button_key),
                    actions,
                    Action::BeginRebind,
                );
            }
            widgets::button(ui, "Back", actions, Action::CloseSettings);
        });
    });
}
