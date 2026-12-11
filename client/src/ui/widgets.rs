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

/// A framed card: gold rim, dark panel, stacked children.
pub fn panel(ui: &mut Ui<'_, ()>, width: f32, children: impl FnOnce(&mut Ui<'_, ()>)) {
    ui.element()
        .width(fixed!(width))
        .height(fit!())
        .background_color(theme::GOLD_DIM)
        .corner_radius(16.0)
        .layout(|layout| {
            layout
                .align(Left, Top)
                .direction(TopToBottom)
                .padding(2)
        })
        .children(|ui| {
            ui.element()
                .width(grow!())
                .height(fit!())
                .background_color(theme::PANEL)
                .corner_radius(14.0)
                .border(|border| border.all(1).color(theme::GOLD))
                .layout(|layout| {
                    layout
                        .align(Left, Top)
                        .direction(TopToBottom)
                        .gap(12)
                        .padding(22)
                })
                .children(children);
        });
}

/// A clickable button. The action is moved into the callback.
pub fn button(ui: &mut Ui<'_, ()>, label: &str, actions: &UiActions, action: Action) {
    button_tinted(ui, label, actions, action, theme::BUTTON);
}

/// A button with an explicit background (e.g. to mark a selection).
pub fn button_tinted(
    ui: &mut Ui<'_, ()>,
    label: &str,
    actions: &UiActions,
    action: Action,
    tint: u32,
) {
    let actions = actions.clone();
    let mut action = Some(action);
    ui.element()
        .width(grow!())
        .height(fixed!(46.0))
        .background_color(tint)
        .corner_radius(10.0)
        .border(|border| border.all(1).color(theme::GOLD_DIM))
        .on_press(move |_, _| {
            if let Some(action) = action.take() {
                actions.push(action);
            }
        })
        .children(|ui| {
            ui.element()
                .width(grow!())
                .height(grow!())
                .layout(|layout| layout.align(CenterX, CenterY))
                .children(|ui| {
                    ui.text(label, |text| {
                        text.font_size(17).letter_spacing(1).color(theme::TEXT)
                    });
                });
        });
}

/// A single-line text field that maps its value into an [`Action`].
pub fn text_field<F>(
    ui: &mut Ui<'_, ()>,
    placeholder: &str,
    password: bool,
    actions: &UiActions,
    on_changed: F,
    on_submit: Option<Action>,
) where
    F: Fn(String) -> Action + 'static,
{
    let actions = actions.clone();
    let submit_actions = actions.clone();
    let actions_changed = actions.clone();
    ui.element()
        .width(grow!())
        .height(fixed!(42.0))
        .background_color(theme::PANEL_LIGHT)
        .corner_radius(8.0)
        .border(|border| border.all(1).color(theme::GOLD_DIM))
        .text_input(|input| {
            let input = input
                .placeholder(placeholder)
                .max_length(32)
                .font_size(18)
                .text_color(theme::TEXT)
                .placeholder_color(theme::TEXT_DIM)
                .on_changed(move |text| actions_changed.push(on_changed(text.to_string())));
            let input = if password { input.password() } else { input };
            let mut submit = on_submit;
            if submit.is_some() {
                let mut action = submit.take();
                input.on_submit(move |_| {
                    if let Some(action) = action.take() {
                        submit_actions.push(action);
                    }
                })
            } else {
                input
            }
        })
        .empty();
}

/// Login-specific field.
pub fn login_field(
    ui: &mut Ui<'_, ()>,
    placeholder: &str,
    password: bool,
    field: LoginField,
    actions: &UiActions,
) {
    let on_submit = password.then_some(Action::LoginSubmitted);
    text_field(
        ui,
        placeholder,
        password,
        actions,
        move |value| Action::LoginFieldChanged { field, value },
        on_submit,
    );
}

pub fn heading(ui: &mut Ui<'_, ()>, label: &str) {
    ui.text(label, |text| {
        text.font_size(32).letter_spacing(2).color(theme::GOLD)
    });
}

pub fn note(ui: &mut Ui<'_, ()>, label: &str, color: u32) {
    ui.text(label, |text| text.font_size(15).color(color));
}

/// Thin gold rule, full width.
pub fn divider(ui: &mut Ui<'_, ()>) {
    ui.element()
        .width(grow!())
        .height(fixed!(1.0))
        .background_color(theme::GOLD_DIM)
        .empty();
}

/// Small rounded label.
pub fn badge(ui: &mut Ui<'_, ()>, label: &str, tint: u32) {
    ui.element()
        .width(fit!())
        .height(fixed!(22.0))
        .background_color(tint)
        .corner_radius(11.0)
        .layout(|layout| layout.padding((2, 10, 2, 10)))
        .children(|ui| {
            ui.text(label, |text| {
                text.font_size(12).color(theme::BACKGROUND)
            });
        });
}
