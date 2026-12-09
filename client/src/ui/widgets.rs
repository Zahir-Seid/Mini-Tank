//! Reusable widgets. Each one pushes an [`Action`] instead of acting.

use ply_engine::prelude::*;

use crate::app::Action;
use crate::app::action::LoginField;
use crate::ui::UiActions;
use crate::ui::theme;

/// Full-screen column, centred, with a vertical gap.
pub fn centered(ui: &mut Ui<'_, ()>, children: impl FnOnce(&mut Ui<'_, ()>)) {
    ui.element()
        .width(grow!())
        .height(grow!())
        .layout(|layout| {
            layout
                .align(CenterX, CenterY)
                .direction(TopToBottom)
                .gap(12)
        })
        .children(children);
}

/// A fixed-width panel that stacks its children vertically.
pub fn panel(ui: &mut Ui<'_, ()>, width: f32, children: impl FnOnce(&mut Ui<'_, ()>)) {
    ui.element()
        .width(fixed!(width))
        .height(fit!())
        .background_color(theme::PANEL)
        .layout(|layout| {
            layout
                .align(Left, Top)
                .direction(TopToBottom)
                .gap(10)
                .padding(20)
        })
        .children(children);
}

/// A clickable button. The action is moved into the callback.
pub fn button(ui: &mut Ui<'_, ()>, label: &str, actions: &UiActions, action: Action) {
    let actions = actions.clone();
    let mut action = Some(action);
    ui.element()
        .width(grow!())
        .height(fixed!(44.0))
        .background_color(theme::BUTTON)
        .on_press(move |_, _| {
            if let Some(action) = action.take() {
                actions.push(action);
            }
        })
        .children(|ui| {
            ui.text(label, |text| text.font_size(18).color(theme::TEXT));
        });
}

/// A single-line text field mirroring its value into the app reducer.
pub fn login_field(
    ui: &mut Ui<'_, ()>,
    placeholder: &str,
    password: bool,
    field: LoginField,
    actions: &UiActions,
) {
    let actions = actions.clone();
    let submit_actions = actions.clone();
    ui.element()
        .width(grow!())
        .height(fixed!(40.0))
        .background_color(theme::BACKGROUND)
        .text_input(|input| {
            let input = input
                .placeholder(placeholder)
                .max_length(32)
                .font_size(18)
                .text_color(theme::TEXT)
                .placeholder_color(theme::TEXT_DIM)
                .on_changed(move |text| {
                    actions.push(Action::LoginFieldChanged {
                        field,
                        value: text.to_string(),
                    })
                });
            if password {
                input.password().on_submit(move |_| {
                    submit_actions.push(Action::LoginSubmitted);
                })
            } else {
                input
            }
        })
        .empty();
}

pub fn heading(ui: &mut Ui<'_, ()>, label: &str) {
    ui.text(label, |text| text.font_size(30).color(theme::TEXT));
}

pub fn note(ui: &mut Ui<'_, ()>, label: &str, color: u32) {
    ui.text(label, |text| text.font_size(15).color(color));
}
