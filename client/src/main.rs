//! MiniTank Arena client entry point: Ply window, frame loop and wiring of
//! input -> net -> reducer -> effects -> render -> UI.

use minitank_client::app::effects;
use minitank_client::app::{Action, AppState, Effect, Screen, reduce};
use minitank_client::game::attract::Attract;
use minitank_client::game::view::TICK_RATE_HZ;
use minitank_client::input::InputMapper;
use minitank_client::net::NetClient;
use minitank_client::platform::storage::PlatformStorage;
use minitank_client::render::camera::Camera;
use minitank_client::render::{backdrop, hud, logo, world};
use minitank_client::ui::{self, theme};
use ply_engine::prelude::*;

/// Dev server. Override at build time for other environments.
const SERVER_URL: &str = "http://127.0.0.1:3000";

fn window_conf() -> macroquad::conf::Conf {
    macroquad::conf::Conf {
        miniquad_conf: miniquad::conf::Conf {
            window_title: "MiniTank Arena".to_owned(),
            window_width: 1100,
            window_height: 760,
            high_dpi: true,
            sample_count: 1,
            platform: miniquad::conf::Platform {
                webgl_version: miniquad::conf::WebGLVersion::WebGL2,
                ..Default::default()
            },
            ..Default::default()
        },
        draw_call_vertex_capacity: 100_000,
        draw_call_index_capacity: 100_000,
        ..Default::default()
    }
}

/// Run effects, reduce the actions they produce, and repeat until quiet.
async fn drain(
    effects: Vec<Effect>,
    app: &mut AppState,
    net: &mut NetClient,
    storage: Option<&PlatformStorage>,
) {
    let mut effects = effects;
    // Each round can at most start one request and then react to it.
    for _ in 0..4 {
        if effects.is_empty() {
            break;
        }
        let actions = effects::run(effects, net, app, storage).await;
        let mut next = Vec::new();
        for action in actions {
            next.extend(reduce(app, action));
        }
        effects = next;
    }
}

#[macroquad::main(window_conf)]
async fn main() {
    static DEFAULT_FONT: FontAsset = FontAsset::Path("assets/fonts/NotoSans-Regular.ttf");
    let mut ply = Ply::<()>::new(&DEFAULT_FONT).await;

    let storage = match PlatformStorage::open().await {
        Ok(storage) => Some(storage),
        Err(error) => {
            println!("storage unavailable: {error}");
            None
        }
    };

    // F3 toggles the overlay; the env var enables it at startup for smoke runs.
    let mut audio = minitank_client::audio::AudioEngine::load().await;

    let mut app = AppState {
        debug_overlay: std::env::var("MINITANK_DEBUG").is_ok(),
        ..Default::default()
    };
    let mut net = NetClient::new(SERVER_URL);
    let mut mapper = InputMapper::default();

    // Boot: restore a saved session and settings if storage works.
    let boot = match &storage {
        Some(storage) => {
            let mut effects = reduce(&mut app, Action::StorageLoaded(storage.load_token().await));
            effects.extend(reduce(
                &mut app,
                Action::SettingsLoaded(storage.load_settings().await),
            ));
            effects
        }
        None => reduce(
            &mut app,
            Action::StorageUnavailable("could not open app storage".to_string()),
        ),
    };
    drain(boot, &mut app, &mut net, storage.as_ref()).await;

    // One buffer for the whole app: press callbacks fire at the start of the
    // next frame, from the previous frame's closures.
    let ui_actions = ui::UiActions::default();
    let mut last_frame = get_time();
    let mut accumulator = 0.0f64;
    let tick_length = 1.0 / TICK_RATE_HZ;
    let mut debug_log_at = 0.0f64;
    // Self-playing bot match behind the Home menu.
    let mut attract = Attract::new();
    // Cached half-resolution target: upscaling it blurs the ambient fight.
    let mut attract_target: Option<(u32, u32, RenderTarget)> = None;

    loop {
        let now = get_time();
        let dt = ((now - last_frame) as f64).clamp(0.0, 0.1);
        last_frame = now;

        if matches!(app.screen, Screen::Home) {
            attract.update(dt);
        }

        let mut actions: Vec<Action> = Vec::new();

        // Rebinding captures the next key and nothing else.
        if app.settings.rebinding {
            if let Some(key) = get_last_key_pressed() {
                actions.push(Action::KeyCaptured(format!("{key:?}")));
            }
        } else {
            if is_key_pressed(KeyCode::F3) {
                actions.push(Action::ToggleDebug);
            }
            if is_key_pressed(KeyCode::Escape) {
                if app.chat.open {
                    actions.push(Action::ToggleChat);
                } else {
                    actions.push(Action::TogglePause);
                }
            }
            if is_key_pressed(KeyCode::Enter)
                && app.screen.is_match_like()
                && !app.chat.open
                && !app.paused
            {
                actions.push(Action::ToggleChat);
            }
        }

        // One-button input. Only while in a match; a focused text field (the
        // login screen) never sees game input. macroquad-ply 0.4.14 exposes no
        // gamepad API, so gamepad A is not wired up.
        let game_input = app.screen.is_match_like() && !app.paused;
        let raw_down =
            game_input && (is_key_down(KeyCode::Space) || is_mouse_button_down(MouseButton::Left));
        let button = if game_input {
            mapper.poll(raw_down)
        } else {
            mapper.release()
        };

        for event in net.poll() {
            actions.push(Action::Net(event));
        }

        actions.push(Action::Tick { now, dt });
        accumulator = (accumulator + dt).min(0.25);
        while accumulator >= tick_length {
            accumulator -= tick_length;
            actions.push(Action::FixedTick { button });
        }

        let mut effects = Vec::new();
        for action in actions {
            effects.extend(reduce(&mut app, action));
        }
        drain(effects, &mut app, &mut net, storage.as_ref()).await;

        // World (behind the UI).
        clear_background(ply_engine::prelude::MacroquadColor::new(
            0.04, 0.05, 0.08, 1.0,
        ));
        if app.screen.is_match_like()
            && let Some(view) = &app.match_view
        {
            let camera = Camera::new(screen_width(), screen_height());
            world::draw(view, &camera, app.settings.screen_shake);
            hud::draw_hud(&app);
        } else if matches!(app.screen, Screen::Home) {
            // Ambient bot fight: rendered at half resolution and upscaled so
            // it reads as a soft, out-of-focus motion behind the glass.
            let (sw, sh) = (screen_width(), screen_height());
            let (tw, th) = (((sw * 0.4) as u32).max(1), ((sh * 0.4) as u32).max(1));
            if attract_target.as_ref().map(|(w, h, _)| (*w, *h)) != Some((tw, th)) {
                let target = render_target(tw, th);
                target.texture.set_filter(FilterMode::Linear);
                attract_target = Some((tw, th, target));
            }
            let target = &attract_target.as_ref().expect("just created").2;

            let mut target_camera = Camera2D::from_display_rect(Rect::new(0.0, 0.0, sw, sh));
            target_camera.render_target = Some(target.clone());
            set_camera(&target_camera);
            clear_background(ply_engine::prelude::MacroquadColor::new(
                0.04, 0.05, 0.08, 1.0,
            ));
            world::draw(attract.view(), &Camera::new(sw, sh), false);
            set_default_camera();

            draw_texture_ex(
                &target.texture,
                0.0,
                0.0,
                WHITE,
                DrawTextureParams {
                    dest_size: Some(vec2(sw, sh)),
                    flip_y: true,
                    ..Default::default()
                },
            );
            // Light veil: the blur already pushes the fight back.
            draw_rectangle(
                0.0,
                0.0,
                sw,
                sh,
                ply_engine::prelude::MacroquadColor::new(0.04, 0.05, 0.08, 0.35),
            );
        } else {
            backdrop::draw();
        }
        hud::draw_reconnecting(&app);

        // Ply UI, then reduce whatever the widgets pushed.
        {
            let mut ui = ply.begin();
            ui::build(&mut ui, &app, &ui_actions);
            ui.show(|_| {}).await;
        }
        // The tank emblem sits on top of the navigation glass.
        if matches!(
            app.screen,
            Screen::Home | Screen::Play | Screen::Settings | Screen::PrivateRoom
        ) {
            logo::draw(theme::LOGO_X, theme::LOGO_Y, theme::LOGO_SIZE);
        }
        let mut effects = Vec::new();
        for action in ui_actions.drain() {
            println!("ui action: {action:?}");
            effects.extend(reduce(&mut app, action));
        }
        drain(effects, &mut app, &mut net, storage.as_ref()).await;

        audio.set_volumes(
            app.settings.master_volume,
            app.settings.effects_volume,
            app.settings.music_volume,
        );
        for sound in app.pending_sounds.drain(..) {
            audio.play(sound);
        }
        if is_mouse_button_pressed(MouseButton::Left) {
            audio.unlock();
        }

        hud::draw_debug(&app, dt * 1000.0);
        hud::draw_toasts(&app);

        // Console mirror of the debug overlay, once per second.
        if app.debug_overlay && now - debug_log_at >= 1.0 {
            debug_log_at = now;
            println!(
                "debug screen={:?} fps={:.0} frame={:.2} ms snap_rate={:.1}/s snap_bytes={} conn={}",
                app.screen.label(),
                get_fps(),
                dt * 1000.0,
                app.stats.rate,
                app.stats.last_bytes,
                app.conn.label()
            );
        }

        next_frame().await;
    }
}
