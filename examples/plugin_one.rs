// v19: audit ONE plugin path in a dedicated process (vendor crashes can
// take down a whole-process audit; a per-plugin child isolates them).
//   cargo run --release --example plugin_one -- <path> <V2|V3|CLAP> [plugin_id]
// PROBE_ROLE=instr plays a held middle C instead of feeding noise.
// PROBE_PACED=1 sleeps one block between calls, like the audio callback.
use std::path::Path;

use slooper::vsthost::{open_pid, scan, VstKind};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // SCAN mode: enumerate one directory in an isolated child so a hostile
    // vendor module cannot abort the whole registry scan.
    if args.get(1).map(|s| s.as_str()) == Some("--scan") {
        let found = scan(&[Path::new(&args[2]).to_path_buf()]);
        for e in found {
            println!(
                "ENTRY {:?} inst={} err={:?} :: {}",
                e.kind,
                e.instrument,
                e.error,
                e.path.display()
            );
        }
        std::process::exit(0);
    }
    let path = Path::new(&args[1]);
    let kind = match args.get(2).map(|s| s.as_str()) {
        Some("V2") => VstKind::V2,
        Some("CLAP") => VstKind::Clap,
        _ => VstKind::V3,
    };
    let plugin_id = args.get(3).map(|s| s.as_str());
    let paced = std::env::var_os("PROBE_PACED").is_some();
    let pace = || {
        if paced {
            std::thread::sleep(std::time::Duration::from_micros(512 * 1_000_000 / 48_000));
        }
    };
    let name = std::env::var("PROBE_NAME").unwrap_or_else(|_| {
        path.file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    });
    let role = std::env::var("PROBE_ROLE").unwrap_or_default();
    match open_pid(path, kind, plugin_id, 48_000, None, None) {
        Err(e) => {
            println!("LOADFAIL {name} :: {e}");
            std::process::exit(2);
        }
        Ok(load) => {
            let entry = load.entry;
            if role == "instr" {
                let mut peak = 0.0f32;
                let mut out = vec![0f32; 512];
                let silence = [0f32; 512];
                entry.process_with_midi(&silence, &mut out, &[(0, [0x90, 60, 110])]);
                for _ in 0..120 {
                    entry.process(&silence, &mut out);
                    pace();
                    for x in out.iter() {
                        peak = peak.max(x.abs());
                    }
                }
                entry.all_notes_off();
                std::mem::forget(entry.clone());
                let v = if peak > 1e-4 { "ALIVE" } else { "SILENT" };
                println!("{v} instr {name} peak {peak:.4}");
            } else {
                let mut rng = 12345u32;
                let mut out_peak = 0.0f32;
                let mut diff = 0.0f32;
                let mut out = vec![0f32; 512];
                for _ in 0..60 {
                    let mut input = vec![0f32; 512];
                    for x in input.iter_mut() {
                        rng = rng.wrapping_mul(1_103_515_245).wrapping_add(12345);
                        *x = (((rng >> 16) as f32) / 32768.0 - 1.0) * 0.25;
                    }
                    entry.process(&input, &mut out);
                    pace();
                    for i in 0..512 {
                        out_peak = out_peak.max(out[i].abs());
                        diff = diff.max((out[i] - input[i]).abs());
                    }
                }
                std::mem::forget(entry.clone());
                let v = if out_peak < 1e-5 {
                    "BLACKHOLE"
                } else if diff < 1e-6 {
                    "ALIVE-DRY"
                } else {
                    "ALIVE"
                };
                println!("{v} effect {name} peak {out_peak:.4} diff {diff:.4}");
            }
            std::process::exit(0);
        }
    }
}
