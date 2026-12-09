//! Ply UI: screens, widgets and theme.
//!
//! Widgets never call the network. They push [`Action`]s into the per-frame
//! buffer returned by [`build`]; the main loop reduces them after `show`.

pub mod screens;
pub mod theme;
pub mod widgets;

use std::cell::RefCell;
use std::rc::Rc;

use ply_engine::prelude::*;

use crate::app::screen::Screen;
use crate::app::{Action, AppState};

/// Per-frame action buffer shared with the `'static` widget callbacks.
#[derive(Clone, Default)]
pub struct UiActions(Rc<RefCell<Vec<Action>>>);

impl UiActions {
    pub fn push(&self, action: Action) {
        self.0.borrow_mut().push(action);
    }

    pub fn drain(&self) -> Vec<Action> {
        std::mem::take(&mut *self.0.borrow_mut())
    }
}

/// Build this frame's UI. The returned actions become valid after `show`.
pub fn build(ui: &mut Ui<'_, ()>, app: &AppState) -> UiActions {
    let actions = UiActions::default();
    match &app.screen {
        Screen::Boot => {
            widgets::centered(ui, |ui| {
                ui.text("MiniTank Arena", |text| {
                    text.font_size(40).color(theme::TEXT)
                });
                ui.text("loading...", |text| {
                    text.font_size(18).color(theme::TEXT_DIM)
                });
            });
        }
        Screen::Login => screens::login::draw(ui, app, &actions),
        Screen::Home => screens::home::draw(ui, app, &actions),
        Screen::Queueing => screens::queueing::draw(ui, app, &actions),
        Screen::Match => screens::match_screen::draw(ui, app, &actions),
        Screen::MatchOver => screens::match_over::draw(ui, app, &actions),
        Screen::Reconnecting { .. } => screens::match_screen::draw(ui, app, &actions),
    }
    actions
}
