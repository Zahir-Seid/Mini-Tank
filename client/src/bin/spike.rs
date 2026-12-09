//! Headless M0 spike driver.
//!
//! ```bash
//! SERVER_BIN=../target/debug/mini-Tank cargo run --bin spike
//! ```
//!
//! Without `SERVER_BIN` it talks to an already-running server and skips the
//! kill/restart step.

#[cfg(target_arch = "wasm32")]
fn main() {
    println!("the M0 spike driver runs natively; use the Ply app on the web");
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    use minitank_client::spike::{ChildServer, NoServer, SERVER_URL, ServerControl, Spike};

    let mut server: Box<dyn ServerControl> = match std::env::var("SERVER_BIN") {
        Ok(bin) => {
            let mut server = ChildServer::new(bin);
            server.start();
            Box::new(server)
        }
        Err(_) => Box::new(NoServer),
    };

    let mut spike = Spike::new(SERVER_URL, now());
    let mut max_update_ms: f64 = 0.0;
    let mut printed = 0usize;
    while !spike.done {
        let update_started = std::time::Instant::now();
        spike.update(now(), server.as_mut());
        max_update_ms = max_update_ms.max(update_started.elapsed().as_secs_f64() * 1000.0);
        // Stream new lines so an external watcher can follow the flow.
        for line in &spike.log[printed..] {
            println!("{line}");
        }
        printed = spike.log.len();
        std::thread::sleep(std::time::Duration::from_millis(5));
        if spike.elapsed() > 120.0 {
            break;
        }
    }

    for line in &spike.log[printed..] {
        println!("{line}");
    }
    println!("\n{}", spike.summary());
    println!("max update {max_update_ms:.2} ms");
    if spike.failed || !spike.done {
        std::process::exit(1);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn now() -> f64 {
    use std::sync::OnceLock;
    use std::time::Instant;
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}
