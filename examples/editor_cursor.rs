// Editor cursor probe (card t_27e60e3a): open a plugin's own editor (VST2,
// VST3 or CLAP), wait for it to paint and settle, then run an external
// cursor sampler against the container window id.
//
//   cargo run --example editor_cursor <sampler> <plugin>...
use std::path::Path;
use std::time::Duration;

use slooper::vsthost::{open, VstKind};

fn main() {
    let mut args = std::env::args().skip(1);
    let sampler = args.next().expect("sampler path");
    for path in args {
        probe(&sampler, &path);
    }
}

fn probe(sampler: &str, path: &str) {
    let kind = if path.ends_with(".clap") {
        VstKind::Clap
    } else if path.ends_with(".vst3") {
        VstKind::V3
    } else {
        VstKind::V2
    };
    let load = match open(Path::new(path), kind, 48_000, None) {
        Ok(l) => l,
        Err(e) => return println!("== {path}: load failed: {e}"),
    };
    let entry = load.entry;
    if !entry.has_editor() {
        return println!("== {path}: no editor");
    }
    let opened = match kind {
        VstKind::V2 => {
            let handle = entry.vst2_handle().expect("vst2 handle");
            slooper::vstedit::open_editor(
                &handle,
                path,
                entry.name(),
                entry.params().clone(),
                entry.descs().len(),
            )
        }
        VstKind::V3 => entry.open_vst3_editor(48_000, entry.name()),
        VstKind::Clap => entry.open_clap_editor(48_000, entry.name()),
    };
    let mut win = match opened {
        Ok(w) => w,
        Err(e) => return println!("== {path}: open_editor: {e}"),
    };
    for _ in 0..150 {
        std::thread::sleep(Duration::from_millis(100));
        if win.painted() || win.open_failed() || win.is_closed() {
            break;
        }
    }
    if win.painted() {
        std::thread::sleep(Duration::from_millis(2500));
        println!("== {path}: painted");
        let _ = std::process::Command::new(sampler)
            .args(["win", &format!("{:#x}", win.xid())])
            .status();
    } else {
        println!("== {path}: never painted (failed={})", win.open_failed());
    }
    win.close();
    std::thread::sleep(Duration::from_millis(300));
}
