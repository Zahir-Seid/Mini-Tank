//! M0 spike overlay: a debug text view over the shared spike state machine.
//!
//! Run with `SERVER_BIN=../target/debug/mini-Tank cargo run` to let the spike
//! kill and restart the server as part of step 6.

use minitank_client::spike::{SERVER_URL, Spike};
use ply_engine::prelude::*;

fn window_conf() -> macroquad::conf::Conf {
    macroquad::conf::Conf {
        miniquad_conf: miniquad::conf::Conf {
            window_title: "MiniTank M0 spike".to_owned(),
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

fn make_server() -> Box<dyn minitank_client::spike::ServerControl> {
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(bin) = std::env::var("SERVER_BIN") {
        use minitank_client::spike::{ChildServer, ServerControl};
        let mut server = ChildServer::new(bin);
        server.start();
        return Box::new(server);
    }
    Box::new(minitank_client::spike::NoServer)
}

#[macroquad::main(window_conf)]
async fn main() {
    static DEFAULT_FONT: FontAsset = FontAsset::Path("assets/fonts/NotoSans-Regular.ttf");
    static MONO_FONT: FontAsset = FontAsset::Path("assets/fonts/NotoSansMono-Regular.ttf");
    let mut ply = Ply::<()>::new(&DEFAULT_FONT).await;

    // M0/M2 prep: prove that Ply storage works on this platform (the saved
    // login depends on it). Printed once and shown in the overlay.
    let storage_line = probe_storage().await;
    println!("{storage_line}");

    let mut server = make_server();
    let mut spike = Spike::new(SERVER_URL, get_time());
    let mut printed = 0usize;

    loop {
        let frame_started = get_time();
        spike.update(get_time(), server.as_mut());

        // Mirror new lines to the console as well as the overlay.
        for line in &spike.log[printed..] {
            println!("{line}");
        }
        printed = spike.log.len();

        clear_background(BLACK);
        let mut ui = ply.begin();
        ui.element()
            .width(grow!())
            .height(grow!())
            .layout(|layout| layout.align(Left, Top).direction(TopToBottom))
            .children(|ui| {
                ui.text(&storage_line, |text| text.font_size(16).color(0x88CC88));
                ui.text(
                    &format!(
                        "MiniTank M0 spike | {:.1}s | {} | update {:.1} ms",
                        spike.elapsed(),
                        if spike.done {
                            spike.summary()
                        } else {
                            "running".to_string()
                        },
                        (get_time() - frame_started) * 1000.0
                    ),
                    |text| text.font_size(20).color(0xFFFFFF),
                );
                for line in spike.recent_log(22) {
                    // Keep each entry on one line: the overlay is not a log
                    // viewer, and long lines would run off screen.
                    let line: String = line.chars().take(118).collect();
                    ui.text(&line, |text| {
                        text.font(&MONO_FONT).font_size(14).color(0xCCCCCC)
                    });
                }
            });
        ui.show(|_| {}).await;

        next_frame().await;
    }
}

/// Write, read back and compare one value through Ply storage.
async fn probe_storage() -> String {
    let storage = match Storage::new("minitank").await {
        Ok(storage) => storage,
        Err(error) => return format!("storage: open failed ({error})"),
    };
    let value = format!("probe-{}", get_time() as u64);
    if let Err(error) = storage.save_string("m0_probe.txt", &value).await {
        return format!("storage: save failed ({error})");
    }
    match storage.load_string("m0_probe.txt").await {
        Ok(Some(loaded)) if loaded == value => format!("storage: OK ({loaded})"),
        Ok(other) => format!("storage: read-back mismatch ({other:?})"),
        Err(error) => format!("storage: load failed ({error})"),
    }
}
