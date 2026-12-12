//! Screen-space HUD: MOBA-style scoreboard, player chips, phase banners,
//! ability/buff dials, hints and the F3 debug overlay.

use minitank_core::sim::phase::{GamePhase, RoundWinner};
use minitank_core::sim::state::GameMode;
use ply_engine::prelude::*;

use crate::app::AppState;
use crate::app::screen::Screen;
use crate::game::view::MatchView;
use crate::render::{alpha, color, rounded_rect};
use crate::ui::theme;

pub fn draw_hud(app: &AppState) {
    let Some(view) = &app.match_view else {
        return;
    };

    draw_scoreboard(view);
    draw_player_chips(app, view);
    draw_ping(app);
    draw_phase(view);
    draw_buffs(app, view);
    draw_hint(app);
}

// ----------------------------------------------------------------------
// Top bar
// ----------------------------------------------------------------------

fn draw_scoreboard(view: &MatchView) {
    let screen_w = screen_width();
    let width = 380.0;
    let height = 58.0;
    let x = screen_w / 2.0 - width / 2.0;
    let y = 12.0;

    rounded_rect(x, y, width, height, 13.0, alpha(theme::RUST_DIM, 220));
    rounded_rect(
        x + 2.0,
        y + 2.0,
        width - 4.0,
        height - 4.0,
        11.0,
        alpha(theme::PANEL, 240),
    );

    let label = match view.room.mode {
        GameMode::Ctf => "CAPTURE THE FLAG",
        GameMode::Classic => "CLASSIC",
    };
    let dims = measure_text(label, None, 12, 1.0);
    draw_text(
        label,
        screen_w / 2.0 - dims.width / 2.0,
        y + 18.0,
        12.0,
        color(theme::TEXT_DIM),
    );

    let entries: Vec<(String, u32)> = match view.room.mode {
        GameMode::Ctf => {
            let red = view.scores.captures.first().copied().unwrap_or(0);
            let blue = view.scores.captures.get(1).copied().unwrap_or(0);
            vec![
                (format!("RED {red}"), theme::TEAM_COLORS[0]),
                (":".to_string(), theme::TEXT_DIM),
                (format!("{blue} BLUE"), theme::TEAM_COLORS[1]),
            ]
        }
        GameMode::Classic => view
            .room
            .players
            .iter()
            .map(|info| {
                let wins = view
                    .scores
                    .round_wins
                    .get(info.color_slot as usize)
                    .copied()
                    .unwrap_or(0);
                (
                    format!("P{} {wins}", info.color_slot + 1),
                    theme::TANK_COLORS[info.color_slot as usize % 4],
                )
            })
            .collect(),
    };
    draw_centered_entries(&entries, screen_w / 2.0, y + 42.0, 22);
}

fn draw_centered_entries(entries: &[(String, u32)], center_x: f32, y: f32, size: u16) {
    let gap = 14.0;
    let widths: Vec<f32> = entries
        .iter()
        .map(|(text, _)| measure_text(text, None, size, 1.0).width)
        .collect();
    let total: f32 = widths.iter().sum::<f32>() + gap * entries.len().saturating_sub(1) as f32;
    let mut x = center_x - total / 2.0;
    for ((text, tint), width) in entries.iter().zip(widths) {
        draw_text(text, x, y, size as f32, color(*tint));
        x += width + gap;
    }
}

fn draw_player_chips(app: &AppState, view: &MatchView) {
    let chip_w = 196.0;
    let mut y = 16.0;

    for info in &view.room.players {
        let tank = view.tank_at(info.id);
        let (alive, kills, deaths, bot) = tank
            .map(|tank| (tank.alive, tank.kills, tank.deaths, tank.bot))
            .unwrap_or((false, 0, 0, false));
        let tint = info
            .team
            .map(|team| theme::TEAM_COLORS[team as usize % 2])
            .unwrap_or(theme::TANK_COLORS[info.color_slot as usize % 4]);

        rounded_rect(14.0, y, chip_w, 24.0, 7.0, alpha(theme::PANEL, 220));
        draw_circle(
            28.0,
            y + 12.0,
            6.0,
            if alive {
                color(tint)
            } else {
                color(theme::WRECK)
            },
        );
        draw_circle_lines(28.0, y + 12.0, 6.0, 1.0, color(tint));

        let name: String = info.username.chars().take(10).collect();
        draw_text(
            &name,
            42.0,
            y + 17.0,
            14.0,
            if alive {
                color(theme::TEXT)
            } else {
                alpha(theme::TEXT_DIM, 180)
            },
        );

        let stat = format!("{kills}/{deaths}");
        let stat_w = measure_text(&stat, None, 13, 1.0).width;
        draw_text(
            &stat,
            14.0 + chip_w - stat_w - 8.0,
            y + 17.0,
            13.0,
            color(theme::TEXT_DIM),
        );
        if bot {
            draw_text(
                "BOT",
                14.0 + chip_w - stat_w - 40.0,
                y + 17.0,
                11.0,
                color(theme::ACCENT),
            );
        }

        let is_me = app
            .session
            .as_ref()
            .is_some_and(|session| session.player_id == info.id);
        if is_me {
            draw_rectangle_lines(14.0, y, chip_w, 24.0, 1.0, color(theme::RUST));
        }

        y += 28.0;
    }
}

fn draw_ping(app: &AppState) {
    let text = match app.ping.ewma_ms {
        Some(ms) => format!("{ms:.0} ms"),
        None => "-- ms".to_string(),
    };
    let width = measure_text(&text, None, 14, 1.0).width;
    let x = screen_width() - width - 32.0;
    rounded_rect(x, 16.0, width + 18.0, 24.0, 7.0, alpha(theme::PANEL, 220));
    draw_text(&text, x + 9.0, 33.0, 14.0, color(theme::TEXT_DIM));
}

// ----------------------------------------------------------------------
// Phase banners
// ----------------------------------------------------------------------

fn draw_phase(view: &MatchView) {
    match &view.phase {
        GamePhase::Waiting => {
            draw_centered_text("WAITING FOR PLAYERS", 96.0, 16, theme::TEXT_DIM);
        }
        GamePhase::Countdown { ticks_remaining } => draw_countdown(*ticks_remaining),
        GamePhase::InProgress => {}
        GamePhase::RoundOver { winner, .. } => {
            draw_big_banner("ROUND OVER", &winner_label(winner), winner_color(winner));
        }
        GamePhase::MatchOver { winner } => {
            draw_big_banner("MATCH OVER", &winner_label(winner), winner_color(winner));
        }
    }
}

fn draw_countdown(ticks_remaining: u32) {
    let seconds = ticks_remaining.div_ceil(30);
    let text = seconds.to_string();
    let size = 92u16;
    let dims = measure_text(&text, None, size, 1.0);
    let x = (screen_width() - dims.width) / 2.0;
    let y = screen_height() * 0.44;

    draw_text(&text, x, y, size as f32, color(theme::RUST));
    draw_centered_text("GET READY", y + 34.0, 20, theme::TEXT_DIM);
}

fn draw_big_banner(title: &str, subtitle: &str, tint: u32) {
    let size = 46u16;
    let dims = measure_text(title, None, size, 1.0);
    let x = (screen_width() - dims.width) / 2.0;
    let y = screen_height() * 0.42;

    draw_text(title, x, y, size as f32, color(tint));
    draw_centered_text(subtitle, y + 32.0, 22, theme::TEXT);
}

fn draw_centered_text(text: &str, y: f32, size: u16, tint: u32) {
    let dims = measure_text(text, None, size, 1.0);
    draw_text(
        text,
        (screen_width() - dims.width) / 2.0,
        y,
        size as f32,
        color(tint),
    );
}

fn winner_label(winner: &RoundWinner) -> String {
    match winner {
        RoundWinner::Player(slot) => format!("PLAYER {}", *slot + 1),
        RoundWinner::Team(0) => "RED TEAM WINS".to_string(),
        RoundWinner::Team(_) => "BLUE TEAM WINS".to_string(),
        RoundWinner::Draw => "DRAW".to_string(),
    }
}

fn winner_color(winner: &RoundWinner) -> u32 {
    match winner {
        RoundWinner::Player(slot) => theme::TANK_COLORS[*slot as usize % 4],
        RoundWinner::Team(team) => theme::TEAM_COLORS[*team as usize % 2],
        RoundWinner::Draw => theme::TEXT_DIM,
    }
}

// ----------------------------------------------------------------------
// Bottom bar
// ----------------------------------------------------------------------

fn draw_buffs(app: &AppState, view: &MatchView) {
    let Some(player_id) = app.session.as_ref().map(|session| session.player_id) else {
        return;
    };
    let Some(tank) = view.tank_at(player_id) else {
        return;
    };
    let tuning = &view.room.tuning;
    let buffs = [
        (
            "S",
            tank.shield_ticks,
            tuning.shield_max_ticks,
            theme::ACCENT,
        ),
        ("R", tank.rapid_ticks, tuning.rapid_ticks, theme::BAD),
        ("M", tank.multi_ticks, tuning.multi_ticks, theme::GOOD),
    ];
    let active: Vec<(&str, u32, u32, u32)> = buffs
        .iter()
        .filter(|entry| entry.1 > 0)
        .map(|entry| (entry.0, entry.1, entry.2, entry.3))
        .collect();
    if active.is_empty() {
        return;
    }

    let radius = 24.0;
    let spacing = 66.0;
    let start = screen_width() / 2.0 - (active.len() as f32 - 1.0) * spacing / 2.0;
    let y = screen_height() - 58.0;

    for (i, entry) in active.iter().enumerate() {
        let (label, ticks, max, tint) = *entry;
        let x = start + i as f32 * spacing;
        draw_circle(x, y, radius, alpha(theme::PANEL, 235));
        draw_circle_lines(x, y, radius, 2.0, color(tint));

        let fraction = (ticks as f32 / max.max(1) as f32).clamp(0.0, 1.0);
        draw_arc(
            x,
            y,
            28,
            radius - 4.0,
            -90.0,
            3.0,
            360.0 * fraction,
            color(tint),
        );

        let dims = measure_text(label, None, 20, 1.0);
        draw_text(
            label,
            x - dims.width / 2.0,
            y + 7.0,
            20.0,
            color(theme::TEXT),
        );
        let seconds = format!("{:.1}", ticks as f32 / 30.0);
        let dims = measure_text(&seconds, None, 11, 1.0);
        draw_text(
            &seconds,
            x - dims.width / 2.0,
            y + radius + 14.0,
            11.0,
            color(theme::TEXT_DIM),
        );
    }
}

fn draw_hint(app: &AppState) {
    if !app.screen.is_match_like() || app.paused {
        return;
    }
    let text = "SPACE / CLICK  drive + fire";
    let width = measure_text(text, None, 13, 1.0).width;
    draw_text(
        text,
        screen_width() - width - 18.0,
        screen_height() - 18.0,
        13.0,
        color(theme::TEXT_DIM),
    );
}

// ----------------------------------------------------------------------
// Overlays
// ----------------------------------------------------------------------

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
        draw_text(&line, 16.0, y, 16.0, color(theme::TEXT_DIM));
        y += 18.0;
    }
}

/// Reconnecting overlay drawn above the world.
pub fn draw_reconnecting(app: &AppState) {
    if !matches!(app.screen, Screen::Reconnecting { .. }) {
        return;
    }
    let text = format!("Reconnecting... ({})", app.conn.label());
    let width = measure_text(&text, None, 26, 1.0).width;
    let (screen_w, screen_h) = (screen_width(), screen_height());

    rounded_rect(
        screen_w / 2.0 - width / 2.0 - 28.0,
        screen_h / 2.0 - 34.0,
        width + 56.0,
        68.0,
        12.0,
        alpha(theme::RUST_DIM, 220),
    );
    rounded_rect(
        screen_w / 2.0 - width / 2.0 - 25.0,
        screen_h / 2.0 - 31.0,
        width + 50.0,
        62.0,
        10.0,
        alpha(theme::PANEL, 245),
    );
    draw_text(
        &text,
        screen_w / 2.0 - width / 2.0,
        screen_h / 2.0 + 8.0,
        26.0,
        color(theme::TEXT),
    );
}

/// Toast stack at the bottom left.
pub fn draw_toasts(app: &AppState) {
    let mut y = screen_height() - 40.0;
    for toast in app.toasts.iter().rev() {
        let width = measure_text(toast, None, 16, 1.0).width;
        rounded_rect(
            12.0,
            y - 20.0,
            width + 22.0,
            28.0,
            8.0,
            alpha(theme::PANEL, 235),
        );
        draw_rectangle(12.0, y - 20.0, 3.0, 28.0, color(theme::RUST));
        draw_text(toast, 24.0, y, 16.0, color(theme::TEXT));
        y -= 34.0;
    }
}
