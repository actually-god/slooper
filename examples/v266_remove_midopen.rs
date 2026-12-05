// v266 (card t_f7c0d075) REPRO RIG — remove-while-opening at the loader seam.
//
// Simulates the exact UI-thread sequence the user reported, in a small
// dedicated process (vendor teardown can take the process down; the exit
// code + crash note are the evidence):
//
//   add_fx_plugin   ->  vsthost::open_async_pid(...)  (row shows "loading")
//   remove_fx_row   ->  the ChainRow is dropped, and with it its open_rx,
//                       while the loader thread is still inside open_pid.
//
// Then the process keeps living like the app would (a few seconds of
// frames). If the process aborts during that window, the seam is proven.
//
//   cargo run --release --example v264_remove_midopen -- <path> [V2|V3|CLAP] [plugin_id]
//   KEEP=1 ... = baseline: never remove (drain the verdict) — must stay alive.
//   GRACE_MS     = how long to show "loading" before the removal (default 5).
use std::path::Path;

use slooper::vsthost::{open_async_pid, VstKind};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = Path::new(&args[1]);
    let kind = match args.get(2).map(|s| s.as_str()) {
        Some("V2") => VstKind::V2,
        Some("CLAP") => VstKind::Clap,
        _ => VstKind::V3,
    };
    let id = args.get(3).cloned();
    let keep = std::env::var("KEEP").is_ok();
    let grace_ms: u64 = std::env::var("GRACE_MS").ok().and_then(|s| s.parse().ok()).unwrap_or(5);

    println!("[repro] opening {} ({:?}) id={id:?}", path.display(), kind);
    let rx = open_async_pid(path, kind, id.as_deref(), 48_000, None, None);

    // A couple of frames so the row really is in the "loading" state.
    std::thread::sleep(std::time::Duration::from_millis(grace_ms));

    if keep {
        let t0 = std::time::Instant::now();
        loop {
            match rx.try_recv() {
                Ok(Ok(_)) => {
                    println!("[repro] loaded after {:.0?} (KEEP baseline)", t0.elapsed());
                    break;
                }
                Ok(Err(e)) => {
                    println!("[repro] load failed: {e} (KEEP baseline)");
                    break;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    println!("[repro] loader gone (KEEP baseline)");
                    break;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    if t0.elapsed().as_secs() > 60 {
                        println!("[repro] baseline timed out still loading");
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
            }
        }
    } else {
        println!("[repro] REMOVING the row mid-open (dropping open_rx)");
        drop(rx); // exactly what `fx_rows[i].remove(k)` does to the row
    }

    // The app lives on: pump frames for ~6 s. A freeze+abort class shows up
    // here (loader finishes -> verdict dropped -> teardown runs).
    for i in 0..60 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if i % 10 == 9 {
            println!("[repro] t={}s alive", (i + 1) / 10);
        }
    }
    println!("[repro] ALIVE");
}
