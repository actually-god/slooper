// v1950 (card t_492f8f04): change the pitch of a sung or resonant note and keep
// its formants, the peaks that make a vowel (docs/PITCH-BEND-DESIGN.md, step 4).
//
// The note's harmonic levels are measured all along it, read as a curve over
// frequency, and sampled again at the harmonics of the new pitch. One running
// phase plays them back, so a jump in pitch leaves no gap and no click.

/// A YIN dip above this means a sound without one clear period.
pub(super) const UNCLEAR: f32 = 0.4;
/// Peak level that counts as silence here (-80 dBFS).
const QUIET: f32 = 1e-4;
/// Level envelopes measured per second.
const FRAMES: usize = 375;
/// Limit on extra smoothing, in seconds either side of a frame.
const BLUR: f64 = 0.046;
/// Harmonics more than 80 dB below the strongest are taken to be that low.
const FLOOR: f32 = 1e-8;

/// Shift `x`, a mono recording of one note played on `key`, by the pitch factor
/// `ratio(sample)`. Timing and length stay the same. `None` when the note has
/// no clear pitch.
pub fn shift(x: &[f32], sr: usize, key: u8, ratio: &dyn Fn(usize) -> f64) -> Option<Vec<f32>> {
    let track = track(x, sr, key)?;
    let hop = sr / FRAMES;
    let mut fft = Fft::default();
    let powers: Vec<Vec<f32>> = track.iter().enumerate().map(|(j, p)| harmonics(x, j * hop, *p, &mut fft)).collect();
    let mut table = |j: usize| {
        let ratio = |j: usize| ratio(j * hop);
        // Smooth levels, never the pitch clock. At -24 st the period grows
        // by three source periods. Extend that radius to eight (two output
        // periods) to suppress alternating loud/quiet cycles. Limit the extra
        // smoothing so that low notes retain their attacks.
        let wide = (track[j] * (1.0 / ratio(j) - 1.0) / hop as f64).max(0.0);
        let wide = wide.max((wide * 8.0 / 3.0).min(BLUR * FRAMES as f64));
        let mut mean = vec![0.0; powers[j].len()];
        let mut total = 0.0;
        let (first, last) = ((j as f64 - wide).ceil().max(0.0) as usize, (j as f64 + wide) as usize);
        for (i, near) in powers.iter().enumerate().take(last + 1).skip(first) {
            let w = (0.5 + 0.5 * (std::f64::consts::PI * (i as f64 - j as f64) / (wide + 1.0)).cos()) as f32;
            mean.iter_mut().zip(near).for_each(|(m, p)| *m += p * w);
            total += w;
        }
        mean.iter_mut().for_each(|m| *m /= total);
        cycle(&mean, ratio(j), (0.45 * track[j] / ratio(j)) as usize, &mut fft)
    };
    let mut out = Vec::with_capacity(x.len());
    let mut phase = 0.0f64;
    let mut from = table(0);
    for j in 0..x.len().div_ceil(hop) {
        let to = table(j + 1);
        // Each table is only right near its own pitch, so in a jump the old
        // pitch fades out while the new one fades in.
        let near = |i: usize, j: usize| ratio(i).clamp(ratio(j * hop) * 0.94, ratio(j * hop) * 1.06);
        let mut old = phase;
        for i in j * hop..((j + 1) * hop).min(x.len()) {
            let t = (i % hop) as f64 / hop as f64;
            let period = track[j] + (track[j + 1] - track[j]) * t;
            old = (old + near(i, j) / period).fract();
            phase = (phase + near(i, j + 1) / period).fract();
            out.push(lookup(&from, old) * (1.0 - t as f32) + lookup(&to, phase) * t as f32);
        }
        from = to;
    }
    Some(out)
}

/// Power of each harmonic of the note around sample `at`, seen through a window
/// of two periods each side. Index 0 repeats the first harmonic.
fn harmonics(x: &[f32], at: usize, period: f64, fft: &mut Fft) -> Vec<f32> {
    let half = (2.0 * period).ceil() as usize;
    let mut buf = vec![(0.0, 0.0); (8.0 * period) as usize];
    buf.resize(buf.len().next_power_of_two(), (0.0, 0.0));
    let bins = buf.len() as f64 / period;
    let mut sum = 0.0;
    for (i, b) in buf.iter_mut().take(2 * half).enumerate() {
        let w = 0.5 - 0.5 * (std::f64::consts::PI * i as f64 / half as f64).cos() as f32;
        sum += w;
        b.0 = (at + i).checked_sub(half).and_then(|i| x.get(i)).map_or(0.0, |v| v * w);
    }
    fft.run(&mut buf);
    (0..(period / 2.0) as usize)
        .map(|k| {
            let b = k.max(1) as f64 * bins;
            let (i, t) = (b as usize, b.fract() as f32);
            let mag = |i: usize| buf[i].0.hypot(buf[i].1);
            (2.0 / sum * (mag(i) + (mag(i + 1) - mag(i)) * t)).powi(2)
        })
        .collect()
}

/// One cycle of a note with `count` harmonics at `ratio` times the pitch where
/// `powers` was measured. Silent when not even one harmonic fits.
fn cycle(powers: &[f32], ratio: f64, count: usize, fft: &mut Fft) -> Vec<f32> {
    let peak = powers.iter().fold(0.0f32, |m, v| m.max(*v));
    if peak < 1e-14 || count == 0 {
        return vec![0.0; 8];
    }
    let level = |i: usize| 0.5 * powers[i.min(powers.len() - 1)].max(peak * FLOOR).ln();
    let n = (8 * count).next_power_of_two();
    let gain = 0.5 * (ratio as f32).ln(); // the same energy per second
    let new = |k: usize| {
        let v = k.clamp(1, count) as f64 * ratio;
        let (i, t) = (v as usize, v.fract() as f32);
        gain + level(i) + (level(i + 1) - level(i)) * t
    };
    // Phases of a filter with these levels (minimum phase): a pulse that rings
    // out, as in a voice. All in phase it would be a spike.
    let mut buf: Vec<(f32, f32)> = (0..n).map(|i| (new(i.min(n - i)) / n as f32, 0.0)).collect();
    fft.run(&mut buf);
    for (i, b) in buf.iter_mut().enumerate() {
        *b = (b.0 * if i == 0 || i == n / 2 { 1.0 } else if i < n / 2 { 2.0 } else { 0.0 }, 0.0);
    }
    fft.run(&mut buf);
    for (k, b) in buf.iter_mut().enumerate() {
        let (sin, cos) = b.1.sin_cos();
        let level = if (1..=count).contains(&k) { b.0.exp() } else { 0.0 };
        *b = (level * cos, -level * sin);
    }
    fft.run(&mut buf);
    buf.iter().map(|b| b.0).collect()
}

/// Read a cycle at `phase` (0 to 1), smoothly between its samples.
fn lookup(table: &[f32], phase: f64) -> f32 {
    let p = phase * table.len() as f64;
    let (i, t) = (p as usize, p.fract() as f32);
    let [a, b, c, d] = [table.len() - 1, 0, 1, 2].map(|o| table[(i + o) % table.len()]);
    b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)))
}

/// The note's period in samples at every level frame, two more than fit in it.
/// `None` when most of it has no clear period.
fn track(x: &[f32], sr: usize, key: u8) -> Option<Vec<f64>> {
    let hop = sr / FRAMES;
    let frames = x.len().div_ceil(hop) + 2;
    // Two octaves each way: many patches do not sound at the key's own pitch.
    let want = sr as f64 / (440.0 * ((key as f64 - 69.0) / 12.0).exp2());
    let mut seen: Vec<_> = (1..32).filter_map(|i| period(x, x.len() * i / 32, want / 4.5, want * 4.5)).collect();
    seen.sort_by(|a, b| a.1.total_cmp(&b.1));
    if seen.get(seen.len() / 2)?.1 > UNCLEAR {
        return None;
    }
    seen.truncate(seen.len() / 2 + 1);
    seen.sort_by(|a, b| a.0.total_cmp(&b.0));
    let usual = seen[seen.len() / 2].0;

    let every = 4;
    let mut last = None;
    let mut knots: Vec<Option<f64>> = (0..=frames / every + 1)
        .map(|i| {
            let clear = period(x, i * every * hop, usual / 1.5, usual * 1.5).filter(|p| p.1 < UNCLEAR);
            last = clear.map(|p| p.0).or(last);
            last
        })
        .collect();
    let first = knots.iter().find_map(|k| *k)?;
    knots.iter_mut().for_each(|k| *k = k.or(Some(first)));
    let at = |i: usize| knots[i].unwrap_or(first);
    Some((0..frames).map(|j| at(j / every) + (at(j / every + 1) - at(j / every)) * (j % every) as f64 / every as f64).collect())
}

/// The repeating period of `x` around sample `at`, between `lo` and `hi`
/// samples, and how far the sound is from repeating exactly (YIN: 0 = exact).
/// `None` in silence. A short recording is searched only for periods that fit.
pub(super) fn period(x: &[f32], at: usize, lo: f64, hi: f64) -> Option<(f64, f32)> {
    let max = hi.min((x.len() as f64 - 6.0) / 2.5).ceil() as usize + 1;
    let len = (max * 3 / 2).max(256);
    // Centred on the samples that a lag in the middle of the range compares.
    let from = at.saturating_sub((len + (lo * hi).sqrt() as usize) / 2).min(x.len().checked_sub(len + max + 1)?);
    let x = &x[from..from + len + max + 1];
    if x.iter().all(|v| v.abs() < QUIET) {
        return None;
    }
    let mut total = 0.0;
    let dips: Vec<f32> = (0..=max)
        .map(|lag| {
            let mut sum = [0.0f32; 8];
            for (a, b) in x[..len].as_chunks::<8>().0.iter().zip(x[lag..].as_chunks::<8>().0) {
                for ((s, a), b) in sum.iter_mut().zip(a).zip(b) {
                    *s += (a - b) * (a - b);
                }
            }
            let diff: f32 = sum.iter().sum();
            total += diff;
            if lag == 0 { 1.0 } else { diff * lag as f32 / total.max(1e-12) }
        })
        .collect();
    // The lowest points, between samples too: a high note is only a few samples
    // long. Two periods repeat as well as one, so take the shortest as good.
    let lows = ((lo as usize).max(2)..max).filter(|&l| dips[l] <= dips[l - 1] && dips[l] < dips[l + 1]).map(|l| {
        let (a, b, c) = (dips[l - 1], dips[l], dips[l + 1]);
        let bend = a - 2.0 * b + c;
        (l as f64 + (0.5 * (a - c) / bend) as f64, (b - (a - c) * (a - c) / (8.0 * bend)).max(0.0))
    });
    let best = lows.clone().map(|l| l.1).min_by(f32::total_cmp)?;
    lows.clone().find(|l| l.1 < best + 0.02)
}

/// In-place forward FFT for any power of two. Keeps its twiddle factors.
#[derive(Default)]
struct Fft(Vec<(f32, f32)>);

impl Fft {
    fn run(&mut self, x: &mut [(f32, f32)]) {
        let n = x.len();
        if self.0.len() < n / 2 {
            let step = -std::f64::consts::PI / (n / 2) as f64;
            self.0 = (0..n / 2).map(|i| (i as f64 * step).sin_cos()).map(|(s, c)| (c as f32, s as f32)).collect();
        }
        let turns = &self.0;
        let shift = usize::BITS - n.trailing_zeros();
        for i in 0..n {
            let j = i.reverse_bits() >> shift;
            if i < j {
                x.swap(i, j);
            }
        }
        let mut half = 1;
        while half < n {
            let step = turns.len() / half;
            for part in x.chunks_exact_mut(2 * half) {
                let (a, b) = part.split_at_mut(half);
                for ((a, b), w) in a.iter_mut().zip(b).zip(turns.iter().step_by(step)) {
                    let t = (b.0 * w.0 - b.1 * w.1, b.0 * w.1 + b.1 * w.0);
                    *b = (a.0 - t.0, a.1 - t.1);
                    *a = (a.0 + t.0, a.1 + t.1);
                }
            }
            half *= 2;
        }
    }
}
