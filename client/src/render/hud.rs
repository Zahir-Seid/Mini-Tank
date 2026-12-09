//! Screen-space HUD and the F3 debug overlay.

use minitank_core::sim::phase::GamePhase;
use minitank_core::sim::state::GameMode;
use ply_engine::prelude::*;

use crate::app::AppState;
use crate::app::screen::Screen;
use crate::render::color;
use crate::ui::theme;

pub fn draw_hud(app: &AppState) {
    let Some(view) = &app.match_view else {
        return;
    };

    // Round wins, top left.
    let wins: Vec<String> = view
        .scores
        .round_wins
        .iter()
        .enumerate()
        .map(|(slot, wins)| format!("{}:{wins}", slot + 1))
        .collect();
    draw_text(wins.join("  "), 16.0, 28.0, 22.0, color(theme::TEXT));

    // CTF captures under it.
    if view.room.mode == GameMode::Ctf && view.scores.captures.len() >= 2 {
        let text = format!(
            "Red {} - {} Blue",
            view.scores.captures[0], view.scores.captures[1]
        );
        draw_text(&text, 16.0, 54.0, 20.0, color(theme::TEXT_DIM));
    }

    // Phase banner, top centre.
    let banner = match &view.phase {
        GamePhase::Countdown { ticks_remaining } => {
            format!("Starting in {}", ticks_remaining.div_ceil(30))
        }
        _ => view.phase_label(),
    };
    let width = measure_text(&banner, None, 26, 1.0).width;
    draw_text(
        &banner,
        (screen_width() - width) / 2.0,
        30.0,
        26.0,
        color(theme::TEXT),
    );

    // Ping, top right.
    let ping = match app.ping.ewma_ms {
        Some(ms) => format!("{ms:.0} ms"),
        None => "-- ms".to_string(),
    };
    let width = measure_text(&ping, None, 18, 1.0).width;
    draw_text(
        &ping,
        screen_width() - width - 16.0,
        28.0,
        18.0,
        color(theme::TEXT_DIM),
    );

    // Buff icons with timers for the local tank.
    if let Some(player_id) = app.session.as_ref().map(|session| session.player_id)
        && let Some(tank) = view.tank_at(player_id)
    {
        let buffs = [
            ("S", tank.shield_ticks, theme::ACCENT),
            ("R", tank.rapid_ticks, theme::BAD),
            ("M", tank.multi_ticks, theme::GOOD),
        ];
        let mut x = screen_width() / 2.0 - 90.0;
        let y = screen_height() - 40.0;
        for (label, ticks, tint) in buffs {
            if ticks == 0 {
                continue;
            }
            draw_rectangle(x, y, 56.0, 28.0, color(theme::PANEL));
            draw_text(
                format!("{label} {:.1}", ticks as f32 / 30.0),
                x + 6.0,
                y + 19.0,
                16.0,
                color(tint),
            );
            x += 62.0;
        }
    }
}

pub fn draw_debug(app: &AppState, frame_ms: f64) {
    if !app.debug_overlay {
        return;
    }
    let view = app.match_view.as_ref();
    let lines = [
        format!(
            "screen: {:?}  conn: {}",
            app.screen.label(),
            app.conn.label()
        ),
        format!(
            "ping: {}",
            app.ping
                .ewma_ms
                .map(|ms| format!("{ms:.0} ms"))
                .unwrap_or_else(|| "--".to_string())
        ),
        format!("snapshot rate: {:.1}/s", app.stats.rate),
        format!(
            "interp depth: {:.1} ticks",
            view.map(|view| view.interpolation_depth()).unwrap_or(0.0)
        ),
        format!("frame: {frame_ms:.1} ms"),
        format!("last snapshot: {} B", app.stats.last_bytes),
        format!(
            "render tick: {:.1} / latest {}",
            view.map(|view| view.render_tick).unwrap_or(0.0),
            view.map(|view| view.latest_tick).unwrap_or(0)
        ),
        format!(
            "press_seq: {}  button: {}",
            app.press_seq, app.last_button.down
        ),
        format!(
            "fx applied: {}",
            view.map(|view| view.fx.applied).unwrap_or(0)
        ),
    ];
    let mut y = screen_height() - 16.0 - 18.0 * lines.len() as f32;
    for line in lines {
        draw_text(&line, 16.0, y, 18.0, color(theme::TEXT_DIM));
        y += 18.0;
    }
}

/// Reconnecting overlay drawn above the world.
pub fn draw_reconnecting(app: &AppState) {
    if !matches!(app.screen, Screen::Reconnecting { .. }) {
        return;
    }
    let text = format!("Reconnecting... ({})", app.conn.label());
    let width = measure_text(&text, None, 28, 1.0).width;
    draw_rectangle(
        0.0,
        screen_height() / 2.0 - 40.0,
        screen_width(),
        80.0,
        color(theme::PANEL),
    );
    draw_text(
        &text,
        (screen_width() - width) / 2.0,
        screen_height() / 2.0 + 10.0,
        28.0,
        color(theme::TEXT),
    );
}

/// Toast stack at the bottom left.
pub fn draw_toasts(app: &AppState) {
    let mut y = screen_height() - 40.0;
    for toast in app.toasts.iter().rev() {
        let width = measure_text(toast, None, 18, 1.0).width;
        draw_rectangle(12.0, y - 20.0, width + 20.0, 28.0, color(theme::PANEL));
        draw_text(toast, 22.0, y, 18.0, color(theme::TEXT));
        y -= 34.0;
    }
}
