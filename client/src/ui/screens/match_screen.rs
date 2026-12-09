//! In-match UI. The world itself is drawn by `render::world`; this only adds
//! the small on-screen affordances.

use ply_engine::prelude::*;

use crate::app::AppState;
use crate::ui::UiActions;

pub fn draw(_ui: &mut Ui<'_, ()>, _app: &AppState, _actions: &UiActions) {
    // HUD and debug overlay are rendered in screen space by `render::hud`.
}
