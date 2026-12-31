// Design probe for docs/PITCH-BEND-DESIGN.md: bend ONE note of a hosted
// instrument without its pitch wheel.
//
// A private copy of the plugin plays the note alone and unbent, faster than
// real time; the curve is then applied to that audio. Two shifters:
//   voiced = keeps formants and note timing. This is slooper's own
//           `audio::voice_shift`, on the same take it is compared with.
//   tape  = variable-rate read of a longer render: works on any sound, moves
//           formants, and speeds the sound's own motion with the pitch. This is
//           slooper's own `audio::bent_note`. It is measured against another
//           take, so a plugin that drifts from note to note shows that drift.
// `wheel` is the path before that design: the curve as MIDI pitch bend.
//
//   cargo run --profile citest --example bent_note_probe -- <plugin> <V2|V3|CLAP> [key] [wav dir]
//   Delay Lama needs WINELOADER (docs/host-notes.md). PROBE_ECHO_OFF=1 sets
//   Delay=0. PROBE_SHIFTER replaces `voiced`:
//     grain    = pitch-synchronous overlap-add, the first prototype
//     harmonic = harmonic resynthesis, the second
//     truth    = a synthetic voice at exactly the right pitch, with the
//                instrument's own levels and vibrato, to test the readers
//     off60, octave, rough = the same voice 60 cents sharp, an octave low, or
//                with every other period 4% short: they must object
//
// Columns, per plateau or glide of the curve, from nine points each:
//   err    = sounded pitch minus (unbent pitch at that moment + curve), cents,
//            median, then how many of the nine are within 50 cents
//   colour = median RMS dB between the harmonic levels and the unbent note's
//            spectral envelope at the same frequencies up to 4 kHz, overall
//            level removed: small = same vowel. The `scale` lines say what a
//            figure is worth.
// The `steady` lines read the same points with the instrument's own vibrato
// straightened as well as the curve. At -24 st the readers need up to a quarter
// of a second, more than a vibrato cycle, and misread even `truth` without it.
// `halfway` is the level halfway between harmonics: high = rough.
use slooper::arrange::Clip;
use slooper::audio::bent_note::{BentNote, Shifter};
use slooper::audio::voice_shift::shift;
use slooper::audio::{stage_edo_probe, EdoRes};
use slooper::hosttransport::HostTransport;
use slooper::midipat::{NBPt, Note, NoteBend, Pattern};
use slooper::tempo::TickCtx;
use slooper::vsthost::{open, StageEntry, VstKind};
use std::f64::consts::TAU;
use std::path::Path;
use std::time::Instant;

const SR: usize = 48_000;
const BLK: usize = 512;
const LEN: usize = SR * 8;
/// Above this YIN dip a sound has no usable single period.
const PERIODIC: f64 = 0.15;

/// Play `key` alone for `off` samples, plus raw events, for `len` samples.
fn play(e: &dyn StageEntry, key: u8, off: usize, len: usize, raw: &[(usize, [u8; 3])]) -> Vec<f32> {
    let mut ev = raw.to_vec();
    ev.push((0, [0x90, key, 100]));
    ev.push((off, [0x80, key, 0]));
    ev.sort_by_key(|e| e.0);
    let sil = [0.0f32; BLK];
    let mut out = vec![0.0f32; len.div_ceil(BLK) * BLK];
    let mut i = 0;
    for (b, o) in out.chunks_mut(BLK).enumerate() {
        let mut q = Vec::new();
        while i < ev.len() && ev[i].0 < (b + 1) * BLK {
            q.push((ev[i].0 - b * BLK, ev[i].1));
            i += 1;
        }
        e.process_with_midi(&sil, o, &q);
    }
    out.truncate(len);
    out
}

/// Let the copy ring out so the next render starts from silence.
fn drain(e: &dyn StageEntry) {
    e.all_notes_off();
    let sil = [0.0f32; BLK];
    let mut o = [0.0f32; BLK];
    let mut quiet = 0;
    for _ in 0..SR * 20 / BLK {
        e.process_with_midi(&sil, &mut o, &[]);
        quiet = if o.iter().all(|x| x.abs() < 1e-5) { quiet + 1 } else { 0 };
        if quiet > 8 {
            break;
        }
    }
}

/// YIN period around sample `c`, searched between `lo` and `hi` samples.
/// Returns (period, dip); a dip near 0 is a clean period.
fn yin(x: &[f32], c: usize, lo: f64, hi: f64) -> Option<(f64, f64)> {
    let b = hi.ceil() as usize + 1;
    let w = (b * 3 / 2).max(256);
    let at = c.checked_sub((w + b) / 2)?;
    let s = x.get(at..at + w + b + 1)?;
    if s.iter().all(|v| v.abs() < 1e-4) {
        return None;
    }
    let mut cum = 0.0;
    let n: Vec<f64> = (0..=b)
        .map(|t| {
            let d: f64 = (0..w).map(|i| (s[i] as f64 - s[i + t] as f64).powi(2)).sum();
            cum += d;
            if t == 0 { 1.0 } else { d * t as f64 / cum.max(1e-12) }
        })
        .collect();
    let r = (lo as usize).max(2)..b;
    let best = r.clone().min_by(|&p, &q| n[p].total_cmp(&n[q]))?;
    // Two periods fit as well as one: take the shortest that is as good.
    let mut t = r.clone().find(|&t| n[t] < n[best] + 0.02).unwrap_or(best);
    while t + 1 < b && n[t + 1] < n[t] {
        t += 1;
    }
    let (p, q, r) = (n[t - 1], n[t], n[t + 1]);
    let k = p - 2.0 * q + r;
    Some((t as f64 + if k.abs() > 1e-12 { (0.5 * (p - r) / k).clamp(-0.5, 0.5) } else { 0.0 }, q))
}

/// Read `x` at a fractional position with a Hann-windowed sinc; `cut` < 1
/// lowers the cutoff (needed when reading faster than real time).
fn sinc(x: &[f32], pos: f64, cut: f64) -> f64 {
    let h = 16.0 / cut;
    let (a, b) = ((pos - h).ceil().max(0.0) as usize, (pos + h).floor().max(0.0) as usize);
    (a..=b.min(x.len() - 1))
        .map(|i| {
            let d = pos - i as f64;
            let s = if d.abs() < 1e-9 { 1.0 } else { (TAU * 0.5 * d * cut).sin() / (TAU * 0.5 * d * cut) };
            x[i] as f64 * s * cut * (0.5 + 0.5 * (TAU * 0.5 * d / h).cos())
        })
        .sum()
}

/// Pitch marks one period apart, each aligned to the last by correlation.
/// They start on the loudest sample of a period: a grain cut anywhere else
/// loses the harmonics that fall between the old ones.
fn marks(x: &[f32], guess: f64) -> Vec<(f64, f64)> {
    let from = SR / 5;
    let top = (from..from + guess as usize).max_by(|&a, &b| x[a].abs().total_cmp(&x[b].abs())).unwrap_or(from);
    let walk = |dir: f64| {
        let mut m: Vec<(f64, f64)> = Vec::new();
        let (mut t, mut per) = (top as f64, guess);
        while t >= 0.0 && (t as usize) < x.len() {
            if let Some((p, dip)) = yin(x, t as usize, guess / 1.5, guess * 1.5) {
                if dip < PERIODIC {
                    per = p;
                }
            }
            if let Some(&(q, _)) = m.last() {
                let half = (per * 0.5) as i64;
                // Between samples too: whole-sample marks jitter the pitch.
                let g = |c: f64| {
                    let j = c.max(0.0) as usize;
                    let at = |j: usize| x.get(j).map_or(0.0, |v| *v as f64);
                    at(j) + (at(j + 1) - at(j)) * c.max(0.0).fract()
                };
                let score = |d: f64| -> f64 {
                    (-half..=half).map(|i| (g(q + i as f64) - g(t + d + i as f64)).powi(2)).sum()
                };
                let best = |ds: Vec<f64>| ds.into_iter().min_by(|&a, &b| score(a).total_cmp(&score(b))).unwrap_or(0.0);
                let r = (per * 0.12).ceil() as i64;
                let d = best((-r..=r).map(|d| d as f64).collect());
                t += best((-10..=10).map(|k| d + k as f64 * 0.1).collect());
            }
            m.push((t, per));
            t += per * dir;
        }
        m
    };
    let mut m = walk(-1.0);
    m.reverse();
    m.pop();
    m.extend(walk(1.0));
    m
}

/// Formant-keeping shift: two-period grains taken at the unbent pitch marks,
/// laid down at the bent period.
fn grain(x: &[f32], guess: f64, st: &dyn Fn(usize) -> f64) -> Vec<f32> {
    let m = marks(x, guess);
    let mut out = vec![0.0f64; x.len()];
    let (mut t, mut i) = (m[0].0.max(0.0), 0);
    while (t as usize) < x.len() {
        while i + 1 < m.len() && (m[i + 1].0 - t).abs() <= (m[i].0 - t).abs() {
            i += 1;
        }
        let (c, per) = m[i];
        let r = (st(t as usize) / 12.0).exp2();
        let (a, b) = ((t - per).ceil().max(0.0) as usize, (t + per) as usize);
        for (k, o) in out.iter_mut().enumerate().take(b + 1).skip(a) {
            let d = k as f64 - t;
            let w = 0.5 + 0.5 * (TAU * 0.5 * d / per).cos();
            let p = c + d;
            if p >= 0.0 {
                let j = p as usize;
                let g = |j: usize| x.get(j).map_or(0.0, |v| *v as f64);
                let f = p - j as f64;
                // Whole-sample source reads would jitter the period.
                let (y0, y1, y2, y3) = (g(j.saturating_sub(1)), g(j), g(j + 1), g(j + 2));
                let v = y1 + 0.5 * f * (y2 - y0 + f * (2.0 * y0 - 5.0 * y1 + 4.0 * y2 - y3 + f * (3.0 * (y1 - y2) + y3 - y0)));
                *o += v * w / r.sqrt();
            }
        }
        // The next grain comes when one bent period has passed, following the
        // curve: a jump takes effect at once, not after the old period.
        let mut left = 1.0;
        while left > 1e-9 && (t as usize) < x.len() {
            let speed = (st(t as usize) / 12.0).exp2() / per;
            let d = (left / speed).min(1.0);
            left -= speed * d;
            t += d;
        }
    }
    out.iter().map(|v| *v as f32).collect()
}

/// Harmonic resynthesis for a monophonic, voiced sound. Measure the spectral
/// envelope in Hz and sample it at the NEW harmonic frequencies. Advance one
/// shared phase at the requested pitch; even sparsely spaced cycles cannot
/// accidentally carry the old pitch or leave gaps.
fn harmonic(x: &[f32], guess: f64, st: &dyn Fn(usize) -> f64) -> Vec<f32> {
    const H: usize = 160;
    const HOP: usize = 128;
    let f = marks(x, guess);
    let mut frames = Vec::new();
    for at in (0..x.len() + HOP).step_by(HOP) {
        let i = f.partition_point(|m| m.0 < at as f64).min(f.len() - 1);
        let period = f[i].1;
        let sr = SR as f64;
        let hz = sr / period;
        let ratio = (st(at) / 12.0).exp2();
        let mut amp = [0.0f64; H];
        let half = (period * 2.0).ceil() as i64;
        let n = (10000.0 / hz).ceil().min((H - 1) as f64) as usize;
        let window: Vec<f64> = (-half..=half)
            .map(|d| 0.5 + 0.5 * (std::f64::consts::PI * d as f64 / half as f64).cos())
            .collect();
        for (k, a) in amp[..=n].iter_mut().enumerate().skip(1) {
            let mut re = 0.0;
            let mut im = 0.0;
            let (sn, cs) = (TAU * k as f64 / period).sin_cos();
            let (mut u, mut v) = (-TAU * k as f64 * half as f64 / period).sin_cos();
            for (d, w) in (-half..=half).zip(&window) {
                if let Some(&y) = x.get((at as i64 + d) as usize) {
                    re += v * y as f64 * w;
                    im += u * y as f64 * w;
                }
                (u, v) = (u * cs + v * sn, v * cs - u * sn);
            }
            *a = 2.0 * re.hypot(im) / half as f64;
        }
        amp[0] = amp[1];
        let mut out = [0.0f64; H];
        for (k, y) in out.iter_mut().enumerate().skip(1) {
            let v = k as f64 * ratio;
            let j = v as usize;
            if j + 1 < H && v * hz < 9000.0 {
                *y = (amp[j].max(1e-6).ln() * (1.0 - v.fract()) + amp[j + 1].max(1e-6).ln() * v.fract()).exp();
            }
        }
        frames.push((period, out));
    }
    let mut phase = 0.0f64;
    (0..x.len()).map(|i| {
        let j = i / HOP;
        let t = (i % HOP) as f64 / HOP as f64;
        let (p, a) = &frames[j];
        let (q, b) = &frames[j + 1];
        let ratio = (st(i) / 12.0).exp2();
        phase = (phase + TAU * ratio / (p + (q - p) * t)).rem_euclid(TAU);
        let (sn, cs) = phase.sin_cos();
        let (mut u, mut v) = (sn, cs);
        let mut y = 0.0f64;
        for k in 1..H {
            y += v * (a[k] + (b[k] - a[k]) * t);
            (u, v) = (u * cs + v * sn, v * cs - u * sn);
        }
        y as f32
    }).collect()
}

/// Where a tape read at the curve's speed has got to after `n` samples.
fn tape_pos(n: usize, st: &dyn Fn(usize) -> f64) -> Vec<f64> {
    let mut p = 0.0;
    (0..=n)
        .map(|i| {
            let q = p;
            p += (st(i) / 12.0).exp2();
            q
        })
        .collect()
}

/// Undo the curve around sample `c`: a sound that follows it comes out at the
/// unbent pitch, and a glide stops smearing the reading.
fn unbend(y: &[f32], c: usize, half: usize, st: &dyn Fn(usize) -> f64) -> Vec<f32> {
    straighten(y, c, half, &|i| (-st(i) / 12.0).exp2())
}

/// `half` samples each side of `c`, read at a speed of `speed(sample)`.
fn straighten(y: &[f32], c: usize, half: usize, speed: &dyn Fn(usize) -> f64) -> Vec<f32> {
    let step = |p: f64| speed(p.max(0.0) as usize);
    let (mut left, mut right) = (Vec::new(), Vec::new());
    let (mut p, mut q) = (c as f64, c as f64);
    for _ in 0..half {
        right.push(sinc(y, p, 1.0) as f32);
        p += step(p);
        q -= step(q);
        left.push(if q >= 0.0 { sinc(y, q, 1.0) as f32 } else { 0.0 });
    }
    left.reverse();
    left.extend(right);
    left
}

/// Magnitude spectrum of `x` under a Hann window, zero-padded to 2^17.
fn spectrum(x: &[f32]) -> Vec<f64> {
    let n = 1usize << 17;
    let mut a = vec![(0.0f64, 0.0f64); n];
    for (i, v) in x.iter().enumerate() {
        let w = 0.5 - 0.5 * (TAU * i as f64 / x.len() as f64).cos();
        a[i.reverse_bits() >> (usize::BITS - 17)].0 = *v as f64 * w;
    }
    let mut len = 2;
    while len <= n {
        let tw: Vec<(f64, f64)> = (0..len / 2).map(|k| (-TAU * k as f64 / len as f64).sin_cos()).collect();
        for c in a.chunks_mut(len) {
            for (k, &(s, co)) in tw.iter().enumerate() {
                let (p, q) = (c[k], c[k + len / 2]);
                let t = (q.0 * co - q.1 * s, q.0 * s + q.1 * co);
                c[k] = (p.0 + t.0, p.1 + t.1);
                c[k + len / 2] = (p.0 - t.0, p.1 - t.1);
            }
        }
        len *= 2;
    }
    a[..n / 2].iter().map(|v| v.0.hypot(v.1)).collect()
}

/// Second opinion on pitch, sharing nothing with `yin`: the harmonic series
/// that best fits the spectrum (energy on the harmonics, none halfway
/// between them). Cents from `f0`, and how far the halfway points lie below
/// the harmonics of `f0` in dB (near 0 = the sound really is an octave low).
fn comb(x: &[f32], f0: f64) -> (f64, f64) {
    let sp = spectrum(x);
    let at = |f: f64| {
        let b = f * (1usize << 17) as f64 / SR as f64;
        let i = b as usize;
        if i + 1 < sp.len() { sp[i] + (sp[i + 1] - sp[i]) * b.fract() } else { 0.0 }
    };
    let score = |f: f64| {
        let (mut sum, mut norm) = (0.0, 0.0);
        for k in 1..=((4000.0 / f) as usize).max(1) {
            let w = 1.0 / (k as f64).sqrt();
            sum += w * (at(k as f64 * f).sqrt() - at((k as f64 - 0.5) * f).sqrt());
            norm += w * w;
        }
        sum / f64::sqrt(norm)
    };
    let hz = |c: i32| f0 * (c as f64 / 1200.0).exp2();
    let best = (-2600..=2600).max_by(|&a, &b| score(hz(a)).total_cmp(&score(hz(b)))).unwrap_or(0);
    let n = ((4000.0 / f0) as usize).max(1);
    let on: f64 = (1..=n).map(|k| at(k as f64 * f0).powi(2)).sum();
    let off: f64 = (1..=n).map(|k| at((k as f64 - 0.5) * f0).powi(2)).sum();
    (best as f64, 10.0 * (off / on).log10())
}

fn db_levels(x: &[f32], at: usize, f0: f64) -> Vec<(f64, f64)> {
    levels(&x[at - 4096..at + 4096], f0)
}

/// Levels in dB of the harmonics of `f0` up to 4 kHz in all of `s`.
fn levels(s: &[f32], f0: f64) -> Vec<(f64, f64)> {
    let w = s.len();
    (1..)
        .map(|k| k as f64 * f0)
        .take_while(|f| *f < 4000.0)
        .map(|f| {
            let (mut re, mut im) = (0.0, 0.0);
            for (i, v) in s.iter().enumerate() {
                let h = 0.5 - 0.5 * (TAU * i as f64 / w as f64).cos();
                let a = TAU * f * i as f64 / SR as f64;
                re += *v as f64 * h * a.cos();
                im += *v as f64 * h * a.sin();
            }
            (f, 10.0 * (re * re + im * im).max(1e-9).log10())
        })
        .collect()
}

/// RMS dB between the harmonic levels `y` and the envelope drawn by `dry`.
fn colour(y: &[(f64, f64)], dry: &[(f64, f64)]) -> f64 {
    let top = dry.iter().fold(-200.0f64, |m, v| m.max(v.1));
    let d: Vec<f64> = y
        .iter()
        .filter(|(f, _)| *f >= dry[0].0)
        .filter_map(|&(f, l)| {
            let j = dry.iter().position(|v| v.0 >= f)?;
            let (a, b) = (dry[j.saturating_sub(1)], dry[j]);
            let e = if b.0 > a.0 { a.1 + (b.1 - a.1) * (f - a.0) / (b.0 - a.0) } else { b.1 };
            (e > top - 45.0).then_some(l - e)
        })
        .collect();
    let mean = d.iter().sum::<f64>() / d.len().max(1) as f64;
    (d.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / d.len().max(1) as f64).sqrt()
}

/// The period at any sample of `x`, vibrato included.
fn periods(x: &[f32], guess: f64) -> impl Fn(usize) -> f64 {
    let mut last = guess;
    let grid: Vec<f64> = (0..x.len() / 240 + 2)
        .map(|i| {
            last = yin(x, i * 240, guess / 1.5, guess * 1.5).filter(|v| v.1 < 0.4).map_or(last, |v| v.0);
            last
        })
        .collect();
    move |i| {
        let j = (i / 240).min(grid.len() - 2);
        grid[j] + (grid[j + 1] - grid[j]) * (i as f64 / 240.0 - j as f64).min(1.0)
    }
}

/// A synthetic voice, `period(sample)` long, bent by `ratio(sample)`, with the
/// harmonic levels `dry` (Hz, dB) at every pitch. Shares no code with the
/// shifters. `rough` shortens every other period by 4%.
fn voice(dry: &[(f64, f64)], period: &dyn Fn(usize) -> f64, ratio: &dyn Fn(usize) -> f64, rough: bool) -> Vec<f32> {
    let (mut phase, mut odd) = (0.0, false);
    (0..LEN)
        .map(|i| {
            let f = SR as f64 / period(i) * ratio(i) * if rough && odd { 1.04 } else { 1.0 };
            phase += f / SR as f64;
            if phase >= 1.0 {
                phase -= 1.0;
                odd = !odd;
            }
            let y: f64 = (1..=(4000.0 / f) as usize)
                .map(|k| {
                    let hz = k as f64 * f;
                    let j = dry.partition_point(|v| v.0 < hz).clamp(1, dry.len() - 1);
                    let (a, b) = (dry[j - 1], dry[j]);
                    let db = a.1 + (b.1 - a.1) * ((hz - a.0) / (b.0 - a.0)).clamp(0.0, 1.0);
                    10f64.powf(db / 20.0) * (TAU * k as f64 * phase).cos()
                })
                .sum();
            (y * 1e-4 * ratio(i).sqrt()) as f32
        })
        .collect()
}

fn wav(path: &Path, x: &[f32]) {
    let n = (x.len() * 2) as u32;
    let mut b = b"RIFF".to_vec();
    b.extend((36 + n).to_le_bytes());
    b.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    b.extend((SR as u32).to_le_bytes());
    b.extend((SR as u32 * 2).to_le_bytes());
    b.extend(b"\x02\0\x10\0data");
    b.extend(n.to_le_bytes());
    for v in x {
        b.extend(((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(path, b).expect("write wav");
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let kind = match a[2].as_str() {
        "V2" => VstKind::V2,
        "V3" => VstKind::V3,
        _ => VstKind::Clap,
    };
    let key: u8 = a.get(3).map_or(60, |k| k.parse().expect("key"));
    let t = Instant::now();
    let live = open(Path::new(&a[1]), kind, SR as u32, None).expect("open").entry;
    let first = t.elapsed();
    let t = Instant::now();
    let e = open(Path::new(&a[1]), kind, SR as u32, None).expect("open").entry;
    println!("{} | open {:.0} ms, private copy {:.0} ms", live.name(), first.as_secs_f64() * 1e3, t.elapsed().as_secs_f64() * 1e3);

    if std::env::var_os("PROBE_ECHO_OFF").is_some() {
        for source in [&live, &e] {
            let delay = source.descs().iter().position(|p| p.name.trim() == "Delay").expect("Delay knob");
            source.set_param(delay, 0.0);
        }
        println!("Delay set to 0");
    }
    // Holds, glides, two near-instant jumps, both ends of the range.
    let pts = [
        (0.0, 0.0), (0.12, 0.0), (0.24, 1200.0), (0.32, 1200.0), (0.44, 0.0), (0.48, 0.0), (0.4801, -1200.0),
        (0.56, -1200.0), (0.70, -2400.0), (0.78, -2400.0), (0.7801, 2400.0), (0.86, 2400.0), (1.0, 0.0),
    ];
    let nb = NoteBend::new(pts.map(|(t, c)| NBPt::plain(t, c)));
    let st = |i: usize| nb.cents_at((i as f32 / LEN as f32).min(1.0)) as f64 * 0.01;

    drain(&*e);
    let t = Instant::now();
    let dry = play(&*e, key, LEN, LEN, &[]);
    let speed = LEN as f64 / SR as f64 / t.elapsed().as_secs_f64();
    let want = SR as f64 / (440.0 * ((key as f64 - 69.0) / 12.0).exp2());
    let mut seen: Vec<(f64, f64)> = (SR / 2..LEN - SR / 2)
        .step_by(SR / 20)
        .filter_map(|c| yin(&dry, c, want / 2.6, want * 2.6))
        .collect();
    seen.sort_by(|a, b| a.0.total_cmp(&b.0));
    if seen.is_empty() {
        println!("silent: needs a patch first");
        std::process::exit(1);
    }
    let guess = seen[seen.len() / 2].0;
    let mut dips: Vec<f64> = seen.iter().map(|v| v.1).collect();
    dips.sort_by(f64::total_cmp);
    let dip = dips[dips.len() / 2];
    println!("render {speed:.0}x real time | key {key} sounds at {:.1} Hz | period dip {dip:.3}", SR as f64 / guess);

    let t = Instant::now();
    let method = std::env::var("PROBE_SHIFTER").unwrap_or("voiced".into());
    let method = method.as_str();
    let ratio = |i: usize| (st(i) / 12.0).exp2();
    let grained = match method {
        "voiced" => shift(&dry, SR, key, &ratio).expect("no clear pitch"),
        "grain" => grain(&dry, guess, &st),
        "harmonic" => harmonic(&dry, guess, &st),
        control => {
            let off = match control {
                "truth" | "rough" => 1.0,
                "off60" => (0.05f64).exp2(),
                "octave" => 0.5,
                _ => panic!("PROBE_SHIFTER={control}?"),
            };
            let own = periods(&dry, guess);
            let (c, f) = (SR, SR as f64 / own(SR));
            let levels = levels(&straighten(&dry, c, 4096, &|j| own(j) / own(c)), f);
            voice(&levels, &own, &|i| ratio(i) * off, control == "rough")
        }
    };
    let g_ms = t.elapsed().as_secs_f64() * 1e3 / (LEN / SR) as f64;
    let pos = tape_pos(LEN, &st);
    drain(&*e);
    let src = play(&*e, key, pos[LEN] as usize, pos[LEN] as usize + 64, &[]);
    // Tape is slooper's own renderer. LEN is 7,680 ticks at 120 BPM.
    let mut pat = Pattern::new(120);
    pat.len_ticks = 7_680;
    pat.notes = vec![Note { ch: 0, note: key, vel: 100, press: 0, start: 0, len: 7_680, bend: Some(0) }];
    pat.note_bends = vec![nb.clone()];
    let t = Instant::now();
    let note = BentNote::new(&pat, &Clip::new(0, 0), 0, SR as u32, TickCtx::legacy()).expect("the clip plays it");
    let mut taped = note.render(&*e, &HostTransport::idle(), Shifter::Tape).expect("the plugin crashed");
    let tape_ms = t.elapsed().as_secs_f64() * 1e3 / (LEN / SR) as f64;
    println!("cost per second of note: {method} {g_ms:.1} ms, tape {tape_ms:.1} ms with its plugin render, sounds for {:.2} s", taped.len() as f64 / SR as f64);
    taped.resize(LEN, 0.0);

    // The same curve as slooper sends it before the design: kind 7 -> wheel.
    let (mut res, mut raw, mut last) = (EdoRes::default(), Vec::new(), i16::MIN);
    for i in 0..LEN {
        let u = (st(i) * 1000.0).round() as i16;
        if i % 16 == 0 && u != last {
            let [lo, hi] = u.to_le_bytes();
            stage_edo_probe(&mut raw, i, 7, 0, lo, hi, &mut res, false);
            last = u;
        }
    }
    drain(&*live);
    let wheel = play(&*live, key, LEN, LEN, &raw);

    let (dry_t, src_t) = (periods(&dry, guess), periods(&src, guess));
    // Moves all 81 points, to tell a wrong pitch from an unlucky reading.
    let nudge: usize = std::env::var("PROBE_NUDGE").map_or(0, |v| v.parse().expect("samples"));
    let mut steady = [0usize; 3];
    let mut steady_figs: [Vec<f64>; 5] = Default::default();
    let tape_ref = |i: usize| yin(&src, pos[i] as usize, guess / 1.5, guess * 1.5);
    let dry_ref = |i: usize| yin(&dry, i, guess / 1.5, guess * 1.5);
    let spots: [(&str, f64); 9] = [
        ("hold 0", 0.09), ("glide 0..+12", 0.18), ("hold +12", 0.28), ("glide +12..0", 0.38), ("hold -12", 0.52),
        ("glide -12..-24", 0.63), ("hold -24", 0.74), ("hold +24", 0.82), ("glide +24..0", 0.93),
    ];
    println!("{:<16}{:>21}{:>21}{:>21}", "", "wheel err ok colour", format!("{method} err ok colour"), "tape err ok colour");
    let mut second = [[0usize; 2]; 3];
    let mut odd = Vec::new();
    let mut both = [0usize; 3];
    // Five same-note repeat captures, plus a slight deliberate vowel change.
    // All controls use the same part of the note and remove overall level.
    let controls = e.descs().iter().position(|p| p.name.trim() == "Vowel").map(|v| {
        let was = e.params().get(v);
        let mut pulls = Vec::new();
        for val in [was, was, was, was, was, (was - 0.10).max(0.0)] {
            e.set_param(v, val);
            drain(&*e);
            pulls.push(play(&*e, key, LEN, LEN, &[]));
        }
        e.set_param(v, was);
        pulls
    });
    let (mut pitch_period, mut pitch_spectrum, mut colours) = (Vec::new(), Vec::new(), Vec::new());
    let (mut repeats, mut vowels, mut rough) = (Vec::new(), Vec::new(), Vec::new());
    for (name, at) in spots {
        print!("{name:<16}");
        for (k, y) in [&wheel, &grained, &taped].into_iter().enumerate() {
            let (mut errs, mut cols) = (Vec::new(), Vec::new());
            for q in -4..=4 {
                let i = ((at + q as f64 * 0.004) * LEN as f64) as usize + nudge;
                let base = if k == 2 { tape_ref(i) } else { dry_ref(i) };
                let (Some((p0, _)), Some((d0, _))) = (base, dry_ref(i)) else { continue };
                // Wide enough to hold both a followed and an ignored curve.
                let ratio = (st(i) / 12.0).exp2();
                let (lo, hi) = (p0.min(p0 * ratio) / 1.4, p0.max(p0 * ratio) * 1.4);
                let half = (hi * 2.0) as usize + 256;
                let Some((flat, _)) = yin(&unbend(y, i, half, &st), half, lo, hi) else { continue };
                let e = 1200.0 * (p0 / flat).log2();
                errs.push(e);
                // Same quarter second for both, the bent one straightened.
                let (src, c) = if k == 2 { (&src, pos[i] as usize) } else { (&dry, i) };
                let span = |r: f64| (6144.0 * r) as usize;
                let f = SR as f64 / p0;
                let near = span(if k == 2 { ratio } else { 1.0 });
                let (base, dry_sub) = comb(&src[c.saturating_sub(near)..(c + near).min(src.len())], f);
                let (got2, sub) = comb(&unbend(y, i, span(1.0), &st), f);
                let e2 = got2 - base;
                if k == 1 {
                    pitch_period.push(e.abs());
                    pitch_spectrum.push(e2.abs());
                    // Straighten pitch over the analysis window, then label
                    // each harmonic with its actual frequency in the original
                    // audio. Comparing harmonic numbers would count the pitch
                    // change itself as a vowel change.
                    let b = unbend(y, i, 4096, &st);
                    let mut shifted = db_levels(&b, 4096, f);
                    shifted.iter_mut().for_each(|v| v.0 *= ratio);
                    let reference = db_levels(&dry, i, f);
                    colours.push(colour(&shifted, &reference));
                    if let Some(ref pulls) = controls {
                        for (j, x) in pulls.iter().enumerate() {
                            if let Some((p, _)) = yin(x, i, guess / 1.2, guess * 1.2) {
                                let z = colour(&db_levels(x, i, SR as f64 / p), &reference);
                                if j == 5 { vowels.push(z); } else { repeats.push(z); }
                            }
                        }
                    }
                    if matches!(q, 1 | 2) && name == "hold -24" {
                        odd.push(format!("recheck {:.3}s: {e:.1} period, {e2:.1} spectrum cents, halfway {sub:.0} dB", i as f64 / SR as f64));
                    }
                }
                second[k][0] += (e2.abs() < 50.0) as usize;
                second[k][1] += 1;
                both[k] += (e.abs() >= 50.0 && e2.abs() >= 50.0) as usize;
                // Again, with the vibrato straightened too.
                let own = |j: usize| if k == 2 { src_t(pos[j.min(LEN)] as usize) } else { dry_t(j) };
                let speed = |j: usize| own(j) / own(i) / (st(j) / 12.0).exp2();
                let f_own = SR as f64 / own(i);
                let v = yin(&straighten(y, i, half, &speed), half, lo, hi).map_or(9999.0, |f| 1200.0 * (own(i) / f.0).log2());
                let (v2, gap) = comb(&straighten(y, i, span(1.0), &speed), f_own);
                steady[k] += (v.abs() >= 50.0 && v2.abs() >= 50.0) as usize;
                if k == 1 {
                    // Four periods each, over the same stretch of the note.
                    let w = 2.0 * p0 * (1.0 / ratio).max(1.0);
                    let mut bent = levels(&straighten(y, i, (w * ratio) as usize, &speed), f_own);
                    bent.iter_mut().for_each(|v| v.0 *= ratio);
                    let flat = levels(&straighten(&dry, i, w as usize, &|j| own(j) / own(i)), f_own);
                    for (all, v) in steady_figs.iter_mut().zip([v.abs(), v2.abs(), colour(&bent, &flat), gap]) {
                        all.push(v);
                    }
                    if name == "hold -24" {
                        steady_figs[4].push(gap);
                        rough.push(sub);
                    }
                }
                if k == 1 && (e.abs() >= 50.0 || e2.abs() >= 50.0) {
                    odd.push(format!("{name} at {:.2} s: period reader {e:.0}, spectrum reader {e2:.0} cents; halfway level {sub:.0} dB (unbent {dry_sub:.0})", i as f64 / SR as f64));
                }
                let got = flat / ratio;
                cols.push(colour(&db_levels(y, i, SR as f64 / got), &db_levels(&dry, i, SR as f64 / d0)));
            }
            let ok = errs.iter().filter(|e| e.abs() < 50.0).count();
            errs.sort_by(f64::total_cmp);
            cols.sort_by(f64::total_cmp);
            match errs.get(errs.len() / 2) {
                Some(e) => print!("{e:>10.1} {ok}/{} {:>6.1}", errs.len(), cols[cols.len() / 2]),
                None => print!("{:>21}", "-"),
            }
        }
        println!();
    }
    let [w, g, t] = second.map(|v| format!("{}/{}", v[0], v[1]));
    println!("spectrum reader, within 50 cents: wheel {w}, {method} {g}, tape {t}");
    println!("missed by both readers: wheel {}, {method} {}, tape {}", both[0], both[1], both[2]);
    for o in odd {
        println!("{method} pitch detail: {o}");
    }
    let fmt = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        if v.is_empty() { "no data".to_string() } else {
            format!("n={} median={:.1}, p95={:.1}, max={:.1}", v.len(), v[v.len() / 2], v[(v.len() - 1) * 95 / 100], v[v.len() - 1])
        }
    };
    println!("{method} absolute pitch error, cents: period {}, spectrum {}", fmt(&mut pitch_period), fmt(&mut pitch_spectrum));
    println!("{method} halfway level at -24 st, dB: {}", fmt(&mut rough));
    println!("steady, missed by both readers: wheel {}, {method} {}, tape {}", steady[0], steady[1], steady[2]);
    for (what, v) in ["period reader, cents", "spectrum reader, cents", "colour, dB", "halfway, dB", "halfway at -24 st, dB"].iter().zip(&mut steady_figs) {
        println!("steady, {method} {what}: {}", fmt(v));
    }
    println!("pitch-aware colour dB: {method} {}, same-note repeats {}, Vowel -0.10 {}", fmt(&mut colours), fmt(&mut repeats), fmt(&mut vowels));
    // Jumps: is there a click?
    let jumps = [("0 -> -12", 0.48), ("-24 -> +24", 0.78)];
    for (name, at) in jumps {
        for (tag, y) in [(method, &grained), ("tape", &taped)] {
            let i = (at * LEN as f64) as usize;
            let step = |r: std::ops::Range<usize>| r.map(|k| (y[k] - y[k - 1]).abs()).fold(0.0f32, f32::max);
            let near = step(i - 240..i + 240);
            let usual = step(i - SR / 5..i - 480).max(step(i + 480..i + SR / 5));
            let new = i + SR / 500;
            let p = dry_ref(i).map_or(guess, |v| v.0) * (-st(new) / 12.0).exp2();
            let w = ((p * 1.2).ceil() as usize + 1) * 5 / 4 + 130;
            let ok = |d: usize| {
                yin(y, new - SR / 500 + d * SR / 1000 + w, p / 1.2, p * 1.2).is_some_and(|(g, _)| (1200.0 * (g / p).log2()).abs() < 50.0)
            };
            let settle = (0..200).find(|&d| (d..d + 5).all(ok));
            println!(
                "jump {name} {tag}: largest sample step {:.2}x the largest around it, new pitch holds from {} ms",
                near / usual, settle.map_or("-".into(), |d| d.to_string())
            );
        }
    }
    // What a colour figure means: the plugin's own octaves, and its own vowel.
    let level = |e: &dyn StageEntry, k: u8| {
        drain(e);
        let x = play(e, k, SR * 2, SR * 2, &[]);
        let p = yin(&x, SR, guess / 4.5, guess * 4.5).map_or(guess, |v| v.0);
        (db_levels(&x, SR, SR as f64 / p), SR as f64 / p)
    };
    let home = level(&*e, key);
    for _ in 0..3 {
        let (l, f) = level(&*e, key);
        println!("scale: key {key} played again, unbent: colour {:.1}, {:+.1} cents", colour(&l, &home.0), 1200.0 * (f / home.1).log2());
    }
    for k in [key - 12, key + 12] {
        let (l, f) = level(&*e, k);
        println!("scale: key {k} played by the plugin ({f:.1} Hz) vs key {key}: colour {:.1}", colour(&l, &home.0));
    }
    if let Some(v) = e.descs().iter().position(|d| d.name.trim() == "Vowel") {
        let was = e.params().get(v);
        for x in [0.0, 0.25, 0.4, 0.6, 0.75, 1.0] {
            e.set_param(v, x);
            println!("scale: Vowel {was:.2} -> {x:.2}: colour {:.1}", colour(&level(&*e, key).0, &home.0));
        }
        e.set_param(v, was);
    }
    // Does the note before it change a note (portamento, one voice)?
    for prev in [key - 12, key + 7] {
        drain(&*e);
        play(&*e, prev, SR / 2, SR / 2, &[]);
        drain(&*e);
        let x = play(&*e, key, SR, SR, &[]);
        let c: Vec<String> = [0.05, 0.1, 0.2, 0.4, 0.8]
            .iter()
            .map(|t| match yin(&x, (t * SR as f64) as usize, guess / 2.6, guess * 2.6) {
                Some((p, _)) => format!("{:.0}", 1200.0 * (guess / p).log2()),
                None => "-".into(),
            })
            .collect();
        println!("after key {prev} rang out: cents at 50/100/200/400/800 ms = {}", c.join(" "));
    }
    // Which shifter? The right answer exists: the plugin's own octaves.
    let t = Instant::now();
    let pick = Shifter::pick(&*e, SR as u32, &HostTransport::idle()).expect("the plugin crashed");
    println!("shifter for this patch: {pick:?}, chosen in {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    let far = Shifter::distances(&*e, SR as u32, &HostTransport::idle()).expect("the plugin crashed");
    for (key, d) in [48, 60, 72].iter().zip(far) {
        match d {
            Some((voice, tape)) => println!("key {key}, dB from its own octaves: voiced {voice:.1}, tape {tape:.1}"),
            None => println!("key {key}: no clear pitch"),
        }
    }
    // One voice or many: a held key, then a fifth on top of it.
    drain(&*e);
    let two = play(&*e, key, SR, SR, &[(SR / 4, [0x90, key + 7, 100])]);
    let up = guess * (-7.0f64 / 12.0).exp2();
    if let Some((p, dip)) = yin(&two, SR * 3 / 4, up / 1.2, guess * 2.2) {
        println!("held key {key} plus key {}: {:.1} Hz, dip {dip:.3}", key + 7, SR as f64 / p);
    }
    if let Some(d) = a.get(4) {
        for (n, x) in [("unbent", &dry), ("wheel", &wheel), (method, &grained), ("tape", &taped)] {
            wav(&Path::new(d).join(format!("{n}.wav")), x);
        }
    }
    // Plugin libraries are never unloaded; skip their exit handlers too.
    std::process::exit(0);
}
