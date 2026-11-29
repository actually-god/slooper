// v192 (card t_fa986181, SAMP-NOTE-2): multi-key note-hold / voice-coupling
// audit rig for the BUNDLED script synths.
//
// Follow-up instrumentation for the SAMP-NOTE-1 fix (v183, card t_a5130261):
// the sampler used to discard every note_off, so several held keys rang until
// the LAST key lifted. This rig drives each bundled script synth through the
// exact host render path (`render_midi_events` — the same offline driver the
// v183 pins use) and measures two laws per script:
//
//   PROBE 1 "decouple": hold key A + key B for a full second (past every
//     bundled attack/overshoot envelope), release ONLY A. Spectral band
//     power at f(A) and f(B) before/after the off answers independently:
//       rA = power_A(after)/power_A(before), rB likewise.
//     - A collapses >> B              -> per-key release (SAMP-NOTE-1 clean)
//     - A and B collapse together     -> off-A killed B, which never offs: COUPLED
//     - both keep ringing at decay    -> ring-out design (pluck/percussion);
//       PROBE 2 decides finite-decay vs ring-forever.
//   PROBE 2 "tail": single key, off at 1 s, render 6 s; last 100 ms window
//     whose band power exceeds onset-20 dB gives the tail length; the FINAL
//     window vs onset separates "decays on its decay param" from a voice that
//     outlives the render window (the pre-v183 class).
//
// Voice identity by FREQUENCY: notes are ET A440 (the scripts' own
// `440.0 * 2^((vnote-69)/12)` law); probe 1 uses 60/64 (261.6/329.6 Hz —
// well separated, harmonically unrelated), probe 2's pluck row uses 48
// (130.8 Hz, where the KS decay-law deviation measures cleanest). A
// Hann-windowed DFT line in a ±3 % band reads exactly which key's voice is
// sounding (v183 pin lesson: amplitude/envelope windows are contaminated by
// the released voice's own fade tail).
//
// drums has no pitch law: kick (note 36) and OPEN HAT (note 46 — the CHOKE
// class: hats/cymbals choke on off, kick/snare/toms ring out by design) get
// dedicated bands [30,150] / [5000,9500] Hz.
// granular maps notes to buffer POSITIONS (asset-bound); with no host assets
// the rig is silent there -> "rig-silent, static verdict" (see card table).
//
// Channel-identity and pedal interlocks are NOT measurable with same-pitch
// voices — those verdicts cite source lines (card comment), not this rig.
//
// Usage:  cargo run --example audit_note_hold
// Prints one row per stem; exits 0 (measurement rig, not an assertion pin).
use slooper::audio::render_midi_events;
use slooper::synth::Registry;
use std::sync::Arc;

const SR: usize = 48_000;
const WIN: usize = 4_800; // 100 ms probe windows

// seconds -> sample index.
const fn sec(t: f64) -> usize {
    (t * SR as f64) as usize
}

/// Hann-windowed DFT power summed over a log grid of lines in [f_lo, f_hi].
/// Windows compared by this rig are always the SAME length, so the missing
/// normalization cancels in every ratio.
fn band(x: &[f32], f_lo: f64, f_hi: f64) -> f64 {
    let n = x.len();
    if n < 2 {
        return 0.0;
    }
    let nl = 24usize;
    let mut tot = 0.0f64;
    for i in 0..nl {
        let f = f_lo * (f_hi / f_lo).powf(i as f64 / (nl - 1) as f64);
        let w = std::f64::consts::TAU * f / SR as f64;
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (k, s) in x.iter().enumerate() {
            let win = 0.5 - 0.5 * (std::f64::consts::TAU * k as f64 / (n - 1) as f64).cos();
            let a = w * k as f64;
            re += *s as f64 * a.cos() * win;
            im += *s as f64 * a.sin() * win;
        }
        tot += re * re + im * im;
    }
    tot / nl as f64
}

fn rms(x: &[f32]) -> f64 {
    x.iter().map(|s| (*s as f64) * (*s as f64)).sum::<f64>() / x.len().max(1) as f64
}

/// note -> equal-tempered A440 frequency (the scripts' law is
/// `440 * 2^((vnote-69)/12)`, vnote = identity at default tuning).
fn mf(note: u8) -> f64 {
    440.0 * 2f64.powf((note as f64 - 69.0) / 12.0)
}
fn band_of(note: u8) -> (f64, f64) {
    let f = mf(note);
    (f * 0.97, f * 1.03)
}

/// Fresh temp registry seeded with the EMBEDDED bundle (never the user's
/// possibly-drifted ~/.local/share/slooper/synths copy).
fn bundle_registry() -> Registry {
    let dir = std::env::temp_dir().join("sp-audit-v192");
    let _ = std::fs::remove_dir_all(&dir);
    std::env::set_var("SLOOPER_SYNTHS_DIR", &dir);
    Registry::open(dir)
}

fn render(
    inst: &Arc<slooper::synth::Instance>,
    ev: &mut [(u64, u8, u8, u8, u8)],
    len: usize,
) -> Vec<f32> {
    let mut out = vec![0f32; len];
    render_midi_events(inst, ev, 0, len, &mut out);
    out
}

/// PROBE 1: two keys up for a full second (clears every bundled attack and
/// the attack-overshoot settle), only note A offs at 1 s. Windows: pre
/// 0.80–0.90 s (full sustain), post 1.40–1.50 s, late 4.0–4.1 s.
fn probe_decouple(inst: &Arc<slooper::synth::Instance>, a: u8, b: u8) -> (f64, f64) {
    let off_a = SR as u64; // 1.000 s
    let mut ev = vec![
        (0, 3u8, 0u8, a, 100u8),
        (0, 3, 0, b, 100),
        (off_a, 0, 0, a, 0),
    ];
    let x = render(inst, &mut ev, 5 * SR);
    let pre = sec(0.8);
    let late = sec(4.0);
    let (la, lb) = (band_of(a), band_of(b));
    let a1 = band(&x[pre..pre + WIN], la.0, la.1).max(1e-9);
    let b1 = band(&x[pre..pre + WIN], lb.0, lb.1).max(1e-9);
    // Both ratios read the LATE window (3 s past the off): every release
    // stage the bundle ships (worst tau = pad param max 5 s) has decayed
    // >-20 dB there if it was keyed, while a ring-out still sits ~unity.
    let ra = band(&x[late..late + WIN], la.0, la.1) / a1;
    let rb = band(&x[late..late + WIN], lb.0, lb.1) / b1;
    (ra, rb)
}

/// PROBE 2: one key struck at 0, off at 1 s, 6 s render; tail = last 100 ms
/// window above onset-20 dB minus off time; `end` = final-window/onset ratio
/// (ring-forever detector).
fn probe_tail(inst: &Arc<slooper::synth::Instance>, note: u8, lo: f64, hi: f64) -> (f64, f64) {
    let off = SR as u64;
    let mut ev = vec![(0, 3u8, 0u8, note, 100u8), (off, 0u8, 0u8, note, 0u8)];
    let total = 6 * SR;
    let x = render(inst, &mut ev, total);
    let onset = band(&x[sec(0.8)..sec(0.8) + WIN], lo, hi);
    let floor = onset / 100.0;
    let mut last = off as f64 / SR as f64;
    let mut t = off as usize;
    while t + WIN <= total {
        if band(&x[t..t + WIN], lo, hi) > floor {
            last = t as f64 / SR as f64;
        }
        t += WIN;
    }
    let end = band(&x[total - WIN..total], lo, hi);
    (last - off as f64 / SR as f64, end / onset.max(1e-9))
}

fn main() {
    println!("v192 SAMP-NOTE-2 note-hold/voice-coupling audit (offline host render path, sr=48k)");
    println!("probe1: hold 60+64 x1s, off 60 | probe2: single note, off @1s, 6s render");
    println!("stem        probe1(rA/rB or bandRatios)          probe2(tail_s, end/onset)     verdict");
    let reg = bundle_registry();
    let errs = reg.errors();
    if !errs.is_empty() {
        eprintln!("BUNDLE COMPILE ERRORS: {errs:?}");
        std::process::exit(2);
    }

    // ---- pitched scripts --------------------------------------------------
    // pluck's probe-2 note is 48 (130.8 Hz): the KS loop's decay-law
    // deviation (per-round-trip vs per-sample) scales with period, so the
    // low string measures it cleanest; the decouple probe still uses 60/64.
    for (stem, tail_note) in [
        ("tri_osc", 60u8),
        ("pad", 60u8),
        ("additive", 60u8),
        ("fm", 60u8),
        ("piano", 60u8),
        ("pluck", 48u8),
    ] {
        let Some(inst) = reg.create_instance(stem, SR as f64, &[]) else {
            println!("{stem:<12} INSTANCE-FAIL");
            continue;
        };
        let (ra, rb) = probe_decouple(&inst, 60, 64);
        let (lo, hi) = band_of(tail_note);
        let (tail, endr) = probe_tail(&inst, tail_note, lo, hi);
        let verdict = if ra <= 0.05 && rb <= 0.05 {
            "COUPLED: off-A killed B (B never offs)"
        } else if ra <= rb.max(1e-9) / 10.0 && rb > 0.05 {
            "per-key release (clean)"
        } else if endr > 0.1 {
            "no per-key off; rings PAST render (decay law broken)"
        } else if ra > 0.05 && rb > 0.05 {
            "ring-out BOTH (no per-key release; decays on param)"
        } else {
            "MIXED — read ratios"
        };
        println!(
            "{stem:<12} r60={ra:.2e}  r64={rb:.2e}         tail={tail:.2}s end/onset={endr:.1e}  {verdict}"
        );
    }

    // ---- drums: kick 36 rings by design; open hat 46 is the CHOKE class --
    if let Some(inst) = reg.create_instance("drums", SR as f64, &[]) {
        let (kick, hat) = ((30.0, 150.0), (5_000.0, 9_500.0));
        // decouple: hold kick + open hat, release ONLY the hat.
        let mut ev = vec![
            (0, 3u8, 0u8, 36u8, 110u8),
            (0, 3, 0, 46, 110),
            (SR as u64, 0, 0, 46, 0),
        ];
        let x = render(&inst, &mut ev, 3 * SR);
        let pre = sec(0.8);
        let post = sec(1.4);
        let k1 = band(&x[pre..pre + WIN], kick.0, kick.1).max(1e-9);
        let h1 = band(&x[pre..pre + WIN], hat.0, hat.1).max(1e-9);
        let rk = band(&x[post..post + WIN], kick.0, kick.1) / k1;
        let rh = band(&x[post..post + WIN], hat.0, hat.1) / h1;
        let choked = rh <= rk.max(1e-9) / 30.0 && rh < 0.01;
        println!(
            "drums-hat    hatR={rh:.2e}  kickR={rk:.2e}       —                           {}",
            if choked { "per-key CHOKE on off (clean)" } else { "ANOMALY: hat did not choke distinctly" }
        );
        // ring-out law: single kick, tail must end on its own decay.
        let (ktail, kend) = probe_tail(&inst, 36, kick.0, kick.1);
        println!(
            "drums-kick   (ring-out by design)               tail={ktail:.2}s end/onset={kend:.1e}  {}",
            if kend > 0.1 { "RING-FOREVER (anomaly)" } else { "decays (design)" }
        );
    }

    // ---- granular: asset-bound (no host assets in a bare rig) -------------
    if let Some(inst) = reg.create_instance("granular", SR as f64, &[]) {
        let mut ev = vec![(0, 3u8, 0u8, 60u8, 110u8), (SR as u64, 0, 0, 60, 0)];
        let x = render(&inst, &mut ev, 3 * SR);
        let pre = rms(&x[sec(0.8)..sec(0.8) + WIN]);
        let post = rms(&x[sec(1.8)..sec(1.8) + WIN]); // 0.8 s past off
        if pre < 1e-9 {
            println!("granular     RIG-SILENT (asset-bound cloud)        —                           static verdict (card)");
        } else {
            println!(
                "granular     post/pre RMS {:.2e}                     —                           {}",
                post / pre,
                if post / pre < 1e-3 { "cloud releases (clean)" } else { "cloud PERSISTS past off" }
            );
        }
    }
    println!("== AUDIT-NOTE-HOLD DONE ==");
}
