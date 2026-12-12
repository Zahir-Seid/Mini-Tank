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

/// Build this frame's UI into the app-wide action buffer.
///
/// The buffer must outlive the frame: Ply processes a pointer press at the
/// start of the next frame, so the callback that fires is the one registered
/// last frame, and it still has to deliver its action.
pub fn build(ui: &mut Ui<'_, ()>, app: &AppState, actions: &UiActions) {
    // The pause menu replaces the screen's own UI while it is open.
    if app.paused {
        screens::pause::draw(ui, app, actions);
        return;
    }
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
        Screen::Login => screens::login::draw(ui, app, actions),
        Screen::Home => screens::home::draw(ui, app, actions),
        Screen::Play => screens::play::draw(ui, app, actions),
        Screen::Queueing => screens::queueing::draw(ui, app, actions),
        Screen::PrivateRoom => screens::private_room::draw(ui, app, actions),
        Screen::Settings => screens::settings::draw(ui, app, actions),
        Screen::Match => screens::match_screen::draw(ui, app, actions),
        Screen::MatchOver => screens::match_over::draw(ui, app, actions),
        Screen::Reconnecting { .. } => screens::match_screen::draw(ui, app, actions),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::AppState;
    use crate::app::screen::Screen;
    use ply_engine::math::{Dimensions, Vector2};
    use ply_engine::render_commands::RenderCommandConfig;

    fn app() -> AppState {
        AppState {
            screen: Screen::Login,
            ..Default::default()
        }
    }

    /// Lay out one frame and return the centre of the "Log in" label.
    fn layout(ply: &mut Ply<()>, app: &AppState, actions: &UiActions) -> Vector2 {
        let mut ui = ply.begin();
        build(&mut ui, app, actions);
        let commands = ui.eval();
        let label = commands
            .iter()
            .find(|command| {
                matches!(&command.config, RenderCommandConfig::Text(text) if text.text == "Log in")
            })
            .expect("login button label is laid out");
        let box_ = label.bounding_box;
        Vector2::new(box_.x + box_.width / 2.0, box_.y + box_.height / 2.0)
    }

    #[test]
    fn login_button_emits_an_action() {
        let mut ply = Ply::<()>::new_headless(Dimensions::new(1100.0, 760.0));
        ply.set_measure_text_function(|_, _| Dimensions::new(120.0, 20.0));
        let app = app();
        let actions = UiActions::default();

        let position = layout(&mut ply, &app, &actions);

        // Press after the same frame's layout (Ply's own test pattern).
        ply.pointer_state(position, true);

        assert!(
            actions
                .drain()
                .iter()
                .any(|action| matches!(action, Action::LoginSubmitted)),
            "the Log in button did not emit LoginSubmitted"
        );
    }

    /// Every screen (and the pause overlay) must lay out without panicking.
    #[test]
    fn every_screen_builds() {
        use crate::app::screen::ReconnectTarget;

        let mut ply = Ply::<()>::new_headless(Dimensions::new(1100.0, 760.0));
        ply.set_measure_text_function(|_, _| Dimensions::new(120.0, 20.0));

        let screens = [
            Screen::Boot,
            Screen::Login,
            Screen::Home,
            Screen::Play,
            Screen::Queueing,
            Screen::PrivateRoom,
            Screen::Settings,
            Screen::Match,
            Screen::MatchOver,
            Screen::Reconnecting {
                return_to: ReconnectTarget::Match,
            },
        ];
        for screen in screens {
            let app = AppState {
                screen,
                ..Default::default()
            };
            let actions = UiActions::default();
            let mut ui = ply.begin();
            build(&mut ui, &app, &actions);
            let _ = ui.eval();
        }

        // Pause overlay over a match.
        let app = AppState {
            screen: Screen::Match,
            paused: true,
            ..Default::default()
        };
        let actions = UiActions::default();
        let mut ui = ply.begin();
        build(&mut ui, &app, &actions);
        let _ = ui.eval();
    }

    /// The real app reads the mouse at the start of the next frame, so the
    /// callback that fires is the previous frame's. Its action must still be
    /// delivered by the long-lived buffer.
    #[test]
    fn press_between_frames_still_emits_the_action() {
        let mut ply = Ply::<()>::new_headless(Dimensions::new(1100.0, 760.0));
        ply.set_measure_text_function(|_, _| Dimensions::new(120.0, 20.0));
        let app = app();
        let actions = UiActions::default();

        // Frame 1: register callbacks and lay out.
        let position = layout(&mut ply, &app, &actions);

        // Frame boundary: the press is processed before frame 2's UI exists.
        ply.pointer_state(position, true);

        // Frame 2: rebuild.
        let _ = layout(&mut ply, &app, &actions);

        assert!(
            actions
                .drain()
                .iter()
                .any(|action| matches!(action, Action::LoginSubmitted)),
            "an action from the previous frame's callback was lost"
        );
    }
}
