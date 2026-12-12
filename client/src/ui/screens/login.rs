//! Login / register screen.

use ply_engine::prelude::*;

use crate::app::action::LoginField;
use crate::app::{Action, AppState};
use crate::ui::{UiActions, theme, widgets};

pub fn draw(ui: &mut Ui<'_, ()>, app: &AppState, actions: &UiActions) {
    widgets::centered(ui, |ui| {
        widgets::panel(ui, 460.0, |ui| {
            widgets::heading(ui, "MINITANK ARENA");
            widgets::note(ui, "ISOMETRIC TANK BRAWL", theme::RUST);
            widgets::divider(ui);
            widgets::note(
                ui,
                if app.login.register {
                    "Create an account"
                } else {
                    "Welcome back"
                },
                theme::TEXT_DIM,
            );
            widgets::login_field(ui, "username", false, LoginField::Username, actions);
            widgets::login_field(ui, "password", true, LoginField::Password, actions);
            if let Some(error) = &app.login.error {
                widgets::note(ui, error, theme::BAD);
            }
            widgets::button(
                ui,
                if app.login.register {
                    "Create account"
                } else {
                    "Log in"
                },
                actions,
                Action::LoginSubmitted,
            );
            widgets::button(
                ui,
                if app.login.register {
                    "Have an account? Log in"
                } else {
                    "No account? Register"
                },
                actions,
                Action::ToggleAuthMode,
            );
        });
    });
}
