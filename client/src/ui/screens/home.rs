//! Home: the landing shell. The navigation column is the menu; the content
//! area stays empty until a section is opened.

use ply_engine::prelude::*;

use crate::app::AppState;
use crate::ui::{UiActions, widgets};

pub fn draw(ui: &mut Ui<'_, ()>, app: &AppState, actions: &UiActions) {
    widgets::menu_shell(ui, app, actions, None, |_| {});
}
