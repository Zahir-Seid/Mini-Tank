//! Reusable widgets. Each one pushes an [`Action`] instead of acting.

use ply_engine::prelude::*;

use crate::app::Action;
use crate::app::AppState;
use crate::app::action::LoginField;
use crate::ui::UiActions;
use crate::ui::theme;

/// Which left-nav entry is highlighted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nav {
    Play,
    PrivateRoom,
    Settings,
}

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

/// Fixed-height empty space.
pub fn spacer(ui: &mut Ui<'_, ()>, height: f32) {
    ui.element().width(grow!()).height(fixed!(height)).empty();
}

/// A framed glass card: translucent dark fill, hairline border, stacked
/// children.
pub fn panel(ui: &mut Ui<'_, ()>, width: f32, children: impl FnOnce(&mut Ui<'_, ()>)) {
    ui.element()
        .width(fixed!(width))
        .height(fit!())
        .background_color(theme::GLASS)
        .corner_radius(14.0)
        .border(|border| border.all(1).color(theme::GLASS_BORDER))
        .layout(|layout| {
            layout
                .align(Left, Top)
                .direction(TopToBottom)
                .gap(12)
                .padding(24)
        })
        .children(|ui| {
            // Inner top highlight: the glass edge catching the light.
            ui.element()
                .width(grow!())
                .height(fixed!(1.0))
                .background_color(theme::GLASS_HIGHLIGHT)
                .empty();
            children(ui);
        });
}

/// A clickable button. The action is moved into the callback.
pub fn button(ui: &mut Ui<'_, ()>, label: &str, actions: &UiActions, action: Action) {
    button_tinted(ui, label, actions, action, theme::GLASS_LIGHT);
}

/// A button with an explicit background (e.g. to mark a selection).
pub fn button_tinted(
    ui: &mut Ui<'_, ()>,
    label: &str,
    actions: &UiActions,
    action: Action,
    tint: impl Into<Color>,
) {
    let actions = actions.clone();
    let mut action = Some(action);
    ui.element()
        .width(grow!())
        .height(fixed!(44.0))
        .background_color(tint)
        .corner_radius(8.0)
        .border(|border| border.all(1).color(theme::GLASS_BORDER))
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
                        text.font_size(16).letter_spacing(1).color(theme::TEXT)
                    });
                });
        });
}

/// A left-navigation row.
pub fn nav_item(
    ui: &mut Ui<'_, ()>,
    label: &str,
    active: bool,
    action: Action,
    actions: &UiActions,
) {
    let actions = actions.clone();
    let mut action = Some(action);
    ui.element()
        .width(grow!())
        .height(fixed!(42.0))
        .background_color(if active {
            theme::NAV_ACTIVE
        } else {
            (0, 0, 0, 0)
        })
        .corner_radius(6.0)
        .layout(|layout| layout.align(Left, CenterY).padding((0, 14, 0, 14)))
        .on_press(move |_, _| {
            if let Some(action) = action.take() {
                actions.push(action);
            }
        })
        .children(|ui| {
            ui.text(label, |text| {
                let text = text.font_size(18).letter_spacing(2);
                if active {
                    text.color(theme::TEXT)
                } else {
                    text.color(theme::TEXT_DIM)
                }
            });
        });
}

/// The shared menu frame: left navigation column plus a content area with the
/// account chip on the right. `active` is `None` on the landing screen, where
/// no section has been opened yet.
pub fn menu_shell(
    ui: &mut Ui<'_, ()>,
    app: &AppState,
    actions: &UiActions,
    active: Option<Nav>,
    content: impl FnOnce(&mut Ui<'_, ()>),
) {
    ui.element()
        .width(grow!())
        .height(grow!())
        .layout(|layout| layout.direction(LeftToRight))
        .children(|ui| {
            navigation(ui, actions, active);
            ui.element()
                .width(grow!())
                .height(grow!())
                .layout(|layout| {
                    layout
                        .direction(TopToBottom)
                        .gap(14)
                        .padding((18, 24, 20, 18))
                })
                .children(|ui| {
                    top_bar(ui, app);
                    content(ui);
                });
        });
}

fn navigation(ui: &mut Ui<'_, ()>, actions: &UiActions, active: Option<Nav>) {
    let is_active = |nav: Nav| active == Some(nav);
    ui.element()
        .width(fixed!(252.0))
        .height(grow!())
        .background_color(theme::GLASS_DEEP)
        .layout(|layout| {
            layout
                .direction(TopToBottom)
                .gap(4)
                .padding((22, 20, 20, 20))
        })
        .children(|ui| {
            // The tank emblem itself is drawn by `render::logo` on top of the
            // UI; this row reserves its space and sets the wordmark beside it.
            ui.element()
                .width(grow!())
                .height(fixed!(theme::LOGO_SIZE))
                .layout(|layout| layout.align(Left, CenterY).padding((0, 0, 0, 64)))
                .children(|ui| {
                    ui.text("MINITANK", |text| {
                        text.font_size(24).letter_spacing(3).color(theme::TEXT)
                    });
                });
            spacer(ui, 26.0);
            nav_item(ui, "PLAY", is_active(Nav::Play), Action::OpenPlay, actions);
            nav_item(
                ui,
                "PRIVATE ROOM",
                is_active(Nav::PrivateRoom),
                Action::OpenPrivateRoom,
                actions,
            );
            nav_item(
                ui,
                "SETTINGS",
                is_active(Nav::Settings),
                Action::OpenSettings,
                actions,
            );
            // Push the session entries to the bottom.
            ui.element().width(grow!()).height(grow!()).empty();
            nav_item(ui, "LOG OUT", false, Action::Logout, actions);
            #[cfg(not(target_arch = "wasm32"))]
            nav_item(ui, "QUIT TO DESKTOP", false, Action::QuitToDesktop, actions);
        });
}

fn top_bar(ui: &mut Ui<'_, ()>, app: &AppState) {
    let username = app
        .session
        .as_ref()
        .map(|session| session.username.clone())
        .unwrap_or_else(|| "guest".to_string());
    ui.element()
        .width(grow!())
        .height(fixed!(30.0))
        .layout(|layout| layout.align(Right, CenterY))
        .children(|ui| {
            ui.element()
                .width(fit!())
                .height(fixed!(30.0))
                .background_color(theme::GLASS_LIGHT)
                .corner_radius(15.0)
                .layout(|layout| {
                    layout
                        .direction(LeftToRight)
                        .align(CenterX, CenterY)
                        .gap(8)
                        .padding((0, 14, 0, 12))
                })
                .children(|ui| {
                    ui.element()
                        .width(fixed!(8.0))
                        .height(fixed!(8.0))
                        .background_color(theme::RUST)
                        .corner_radius(4.0)
                        .empty();
                    ui.text(&format!("signed in as {username}"), |text| {
                        text.font_size(13).color(theme::TEXT_DIM)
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
        .background_color(theme::GLASS_LIGHT)
        .corner_radius(8.0)
        .border(|border| border.all(1).color(theme::GLASS_BORDER))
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
        text.font_size(34).letter_spacing(3).color(theme::TEXT)
    });
}

/// Small uppercase section label, Rust-menu style.
pub fn section(ui: &mut Ui<'_, ()>, label: &str) {
    ui.text(label, |text| {
        text.font_size(13).letter_spacing(2).color(theme::RUST)
    });
}

pub fn note(ui: &mut Ui<'_, ()>, label: &str, color: u32) {
    ui.text(label, |text| text.font_size(15).color(color));
}

/// Thin rule, full width.
pub fn divider(ui: &mut Ui<'_, ()>) {
    ui.element()
        .width(grow!())
        .height(fixed!(1.0))
        .background_color(theme::GLASS_BORDER)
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
            ui.text(label, |text| text.font_size(12).color(theme::BACKGROUND));
        });
}
