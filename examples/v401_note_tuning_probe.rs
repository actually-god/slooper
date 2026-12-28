// v401 ACCEPTANCE PROBE (card t_8497ae2e): per-note VST3 tuning on a REAL
// hosted plugin. Drives the EXACT live mapper (`stage_edo`, tuned flag = the
// entry's own `note_tuning()`) and reports, per note, the measured cents
// error against the exact EDO pitch: each key SOLO (control — validates the
// measurement chain + the plugin's tuning scale) and then the whole CHORD
// (the case a shared channel bend cannot satisfy).
//
//   cargo run --release --example v401_note_tuning_probe -- <plugin.vst3> [N] [keys,comma]
//   (N default 19; keys default 61,64,67; root 60; ROOT env overrides)
//   FORCE_BEND=1 forces the legacy channel-bend path for an A/B on the same plugin.
use std::path::Path;

use slooper::vsthost::{open, VstKind};

const SR: f64 = 48_000.0;
const BLK: usize = 512;

fn goertzel_hann(x: &[f32], f: f64) -> f64 {
    let n = x.len() as f64;
    let w = 2.0 * std::f64::consts::PI * f / SR;
    let c = 2.0 * w.cos();
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    for (i, &v) in x.iter().enumerate() {
        let h = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n).cos();
        let s = v as f64 * h + c * s1 - s2;
        s2 = s1;
        s1 = s;
    }
    s1 * s1 + s2 * s2 - c * s1 * s2
}

/// Peak offset (cents, 0.25-cent scan) within +-`span` of `f0`.
fn peak_cents(x: &[f32], f0: f64, span: f64) -> (f64, f64) {
    let mut best = (0.0f64, -1.0f64);
    let steps = (span * 4.0) as i32;
    for s in -steps..=steps {
        let c = s as f64 / 4.0;
        let p = goertzel_hann(x, f0 * 2f64.powf(c / 1200.0));
        if p > best.1 {
            best = (c, p);
        }
    }
    best
}

fn render(entry: &dyn slooper::vsthost::StageEntry, keys: &[u8], tuned: bool) -> Vec<f32> {
    entry.all_notes_off();
    entry.flush();
    let sil = vec![0f32; BLK];
    let mut out = vec![0f32; BLK];
    for _ in 0..8 {
        entry.process_with_midi(&sil, &mut out, &[]);
    }
    let mut evq: Vec<(usize, [u8; 3])> = Vec::new();
    let mut res = slooper::audio::EdoRes::default();
    for &k in keys {
        slooper::audio::stage_edo_probe(&mut evq, 8, 3, 0, k, 110, &mut res, tuned);
    }
    let mut all = Vec::new();
    for b in 0..96 {
        let ev: &[(usize, [u8; 3])] = if b == 0 { &evq } else { &[] };
        entry.process_with_midi(&sil, &mut out, ev);
        all.extend_from_slice(&out);
    }
    entry.all_notes_off();
    for _ in 0..16 {
        entry.process_with_midi(&sil, &mut out, &[]);
    }
    all[(0.6 * SR) as usize..].to_vec() // skip attack/latency
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let path = Path::new(&a[1]);
    let n: u32 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(19);
    let keys: Vec<u8> = a
        .get(3)
        .map(|s| s.split(',').filter_map(|k| k.parse().ok()).collect())
        .unwrap_or_else(|| vec![61, 64, 67]);
    let root: u8 = std::env::var("ROOT").ok().and_then(|s| s.parse().ok()).unwrap_or(60);
    let load = match open(path, VstKind::V3, SR as u32, None) {
        Ok(l) => l,
        Err(e) => {
            println!("LOADFAIL {e}");
            std::process::exit(2);
        }
    };
    let entry = load.entry;
    let native = entry.note_tuning();
    let tuned = native && std::env::var_os("FORCE_BEND").is_none();
    println!(
        "PROBE {path:?} N={n} root={root} keys={keys:?} advertises_kTuning={native} path={}",
        if tuned { "PER-NOTE" } else { "CHANNEL-BEND" }
    );
    entry.set_bend_range(2);
    let freq = |k: u8| 440.0 * 2f64.powf(slooper::tune::key(n, root, k) / 12.0);
    // Control: 12-EDO key 69 must read ~0 cents (validates the chain).
    slooper::tune::set(12, 69);
    let x = render(entry.as_ref(), &[69], false);
    let (c, p) = peak_cents(&x, 440.0, 60.0);
    println!("CONTROL 12-EDO A4 offset={c:+.2} cents power={p:.3e}");
    slooper::tune::set(n, root);
    for &k in &keys {
        let x = render(entry.as_ref(), &[k], tuned);
        let (c, p) = peak_cents(&x, freq(k), 60.0);
        println!("SOLO  key={k} expect_hz={:.3} error_cents={c:+.2} power={p:.3e}", freq(k));
    }
    let x = render(entry.as_ref(), &keys, tuned);
    for &k in &keys {
        let (c, p) = peak_cents(&x, freq(k), 60.0);
        println!("CHORD key={k} expect_hz={:.3} error_cents={c:+.2} power={p:.3e}", freq(k));
    }
    println!("DIAG drops={}", entry.midi_drops());
    std::mem::forget(entry.clone());
    println!("PROBE DONE");
    std::process::exit(0);
}
