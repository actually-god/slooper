// v297 PROBE (card t_3ae5cef9): does a hosted plugin follow the CURVE bend
// wire (curve_wire currency, auto-widened RPN0) at the right pitch, and what
// does its own params list say about bend range?
//   v297_bend_probe <path> <V2|V3|CLAP> [range] [st]
use std::path::Path;
use slooper::vsthost::{open, StageEntry, VstKind};
const SR: f64 = 48_000.0;
const BLK: usize = 512;
fn zc_hz(x: &[f32], skip_s: f64) -> Option<f64> {
    let skip = (skip_s * SR) as usize;
    if x.len() <= skip + 4 { return None; }
    let seg = &x[skip..];
    let peak = seg.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    if peak < 0.005 { return None; }
    let thr = peak * 0.15;
    let (mut state, mut cross) = (0i8, 0u64);
    for &v in seg {
        if v > thr && state != 1 { if state == -1 { cross += 1; } state = 1; }
        else if v < -thr && state != -1 { if state == 1 { cross += 1; } state = -1; }
    }
    Some((cross as f64 / 2.0) / (seg.len() as f64 / SR))
}
// curve_wire is pub(crate): mirror its offset-binary 0.004 st encoding.
fn cw(ch: u8, st: f32) -> [u8; 3] {
    let q = (st * 250.0).round().clamp(-8191.0, 8191.0) as i16;
    let raw = (q + 8192) as u16;
    [0xE0 | ch, (raw & 0x7F) as u8, (((raw >> 7) & 0x7F) as u8) | 0x80]
}
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let kind = match a.get(2).map(|s| s.as_str()) { Some("V2") => VstKind::V2, _ => VstKind::V3 };
    let range: u8 = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(2);
    let st: f32 = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(2.0);
    let load = open(Path::new(&a[1]), kind, SR as u32, None).unwrap_or_else(|e| { println!("LOADFAIL {e}"); std::process::exit(2) });
    let e = load.entry;
    for (i, d) in e.descs().iter().enumerate() {
        let n = d.name.to_lowercase();
        if n.contains("bend") || n.contains("range") || n.contains("glide") || n.contains("pitch") || n.contains("mpe") || n.contains("wheel") {
            println!("PARAM {i} {:?} def={:?}", d.name, e.params().get(i));
        }
    }
    println!("NPARAMS {}", e.descs().len());
    let ch: u8 = std::env::var("PROBE_CH").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    e.set_bend_range(range);
    if std::env::var("PROBE_FMT").is_ok() {
        for v in [0.0f32, 0.0556, 0.1111, 0.1667, 0.2222, 0.2778, 0.3333, 0.5, 0.6667, 0.8333, 1.0] {
            let t = e.descs()[5].name.clone();
            println!("FMT v={v:.4} text={t:?}");
        }
    }
    if let Ok(v) = std::env::var("PROBE_BR") { let v: f32 = v.parse().unwrap(); e.set_param(5, v); println!("SET param5={v} -> {:?} desc={:?}", e.params().get(5), e.descs()[5]); }
    let sil = vec![0f32; BLK];
    let mut out = vec![0f32; BLK * 2];
    let mut run = |label: &str, bend: Option<f32>| {
        e.all_notes_off(); e.flush();
        let mut all = Vec::new();
        for _ in 0..8 { e.process_with_midi(&sil, &mut out[..BLK], &[]); all.extend_from_slice(&out[..BLK]); }
        for b in 0..48 {
            let mut ev: Vec<(usize, [u8; 3])> = Vec::new();
            if b == 0 {
                if let Some(s) = bend { ev.push((0, cw(ch, s))); }
                ev.push((8, [0x90 | ch, 60, 110]));
            }
            e.process_with_midi(&sil, &mut out[..BLK], &ev);
            all.extend_from_slice(&out[..BLK]);
        }
        let hz = zc_hz(&all, 0.25);
        let eff = hz.map(|h| 12.0 * (h / 260.5566).log2());
        println!("DIAG {label}: eff_st={eff:.3?} hz={hz:?} drops={}", e.midi_drops());
    };
    run("control", None);
    run(&format!("curve_{st}st_range{range}"), Some(st));
    run(&format!("curve_-{st}st"), Some(-st));
    println!("expect st {st}; ratio {:.5}", 2f64.powf(st as f64 / 12.0));
    std::mem::forget(e);
    std::process::exit(0);
}
