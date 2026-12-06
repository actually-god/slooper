//! v39: master-output metering — ITU-R BS.1770-4 loudness (LUFS), an
//! EBU Tech 3342 loudness range, sample peak/hold and a real-time
//! spectrum analyzer for the MASTER OUT panel.
//!
//! All of the math runs on the GUI thread; the realtime callback only
//! copies post-master-gain stereo samples into the lock-free [`MeterRing`].
//!
//! Standard notes (research 2026-11-04, EBU R 128 / ITU-R BS.1770-4):
//! - K-weighting is two biquad stages: a high shelf (fc 1681.9744509555319 Hz,
//!   +4 dB, Q 0.7071752369554193) then a high-pass (fc 38.13547087613982 Hz,
//!   Q 0.5003270373253953). Coefficients are derived from the RBJ-style
//!   formulas below; at 48 kHz they must match the spec constants
//!   (stage 1 b0 = 1.53512485958697, a1 = −1.69065929318241 — verified by
//!   unit test, matching the reference tables every conformant meter uses).
//! - Loudness in LUFS/LKFS = −0.691 + 10·log10(mean-square of the
//!   K-weighted signal); stereo = plain L+R power sum (both weights 1.0).
//! - Momentary = 400 ms window, Short-term = 3 s, both ungated.
//! - Integrated = mean over 400 ms gating blocks (100 ms hop) that pass
//!   the absolute gate (−70 LUFS) AND the relative gate (10 LU below the
//!   absolutely-gated mean). Silence therefore never drags I down.
//! - LRA (EBU Tech 3342): P95 − P10 of the short-term series sampled
//!   every 100 ms, after dropping values below −70 LUFS. v231 keeps this
//!   series over the last [`LRA_HISTORY_HOURS`] hours (exact within cap).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

/// Offset of the K-weighted loudness scale (BS.1770-4 eq. 1).
const LUFS_OFFSET: f64 = -0.691;

#[derive(Clone, Copy)]
struct Biquad {
    a1: f32,
    a2: f32,
    b0: f32,
    b1: f32,
    b2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl Biquad {
    #[inline(always)]
    fn run(&mut self, x0: f32) -> f32 {
        let y0 = self.b0 * x0 + self.b1 * self.x1 + self.b2 * self.x2
            - self.a1 * self.y1
            - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x0;
        self.y2 = self.y1;
        self.y1 = y0;
        y0
    }
}

/// Stage 1 of the BS.1770-4 K-weighting pre-filter (high shelf).
fn k_stage1(sr: f32) -> Biquad {
    let gain_db = 3.99984385397f64;
    let q = 0.7071752369554193f64;
    let fc = 1_681.974_450_955_532_f64;
    let k = (std::f64::consts::PI * fc / sr as f64).tan();
    let vh = 10.0f64.powf(gain_db / 20.0);
    let vb = vh.powf(0.499666774155);
    let a0 = 1.0 + k / q + k * k;
    Biquad {
        b0: ((vh + vb * k / q + k * k) / a0) as f32,
        b1: (2.0 * (k * k - vh) / a0) as f32,
        b2: ((vh - vb * k / q + k * k) / a0) as f32,
        a1: (2.0 * (k * k - 1.0) / a0) as f32,
        a2: ((1.0 - k / q + k * k) / a0) as f32,
        x1: 0.0,
        x2: 0.0,
        y1: 0.0,
        y2: 0.0,
    }
}

/// Stage 2 of the BS.1770-4 K-weighting pre-filter (high-pass).
fn k_stage2(sr: f32) -> Biquad {
    let q = 0.5003270373253953f64;
    let fc = 38.13547087613982f64;
    let k = (std::f64::consts::PI * fc / sr as f64).tan();
    let a0 = 1.0 + k / q + k * k;
    Biquad {
        b0: 1.0,
        b1: -2.0,
        b2: 1.0,
        a1: (2.0 * (k * k - 1.0) / a0) as f32,
        a2: ((1.0 - k / q + k * k) / a0) as f32,
        x1: 0.0,
        x2: 0.0,
        y1: 0.0,
        y2: 0.0,
    }
}

/// Mean-square power of one 100 ms window, L+R summed.
fn loudness_lufs(power: f64) -> f64 {
    if power <= 0.0 {
        f64::NEG_INFINITY
    } else {
        LUFS_OFFSET + 10.0 * power.log10()
    }
}
fn power_at_lufs(lkfs: f64) -> f64 {
    10.0f64.powf((lkfs - LUFS_OFFSET) / 10.0)
}

/// v231 (card t_8a204a76): capacity of the 100 ms window ring. Only the
/// tail still feeds anything — the newest 30 windows for short-term and
/// the ST series, the newest 4 for integrated's gating block — so the
/// powers live in a fixed ring and session memory stops growing. Older
/// powers survive only inside the accumulators below.
const WINDOW_RING: usize = 64;

/// v231: how many hours of gated short-term samples the LRA series
/// covers (100 ms hop ⇒ 3600 samples/hour). Beyond [`LRA_MAX_SAMPLES`]
/// the oldest ST samples fall out FIFO — the live-meter reading of
/// program LRA as "range over the last N hours"; sessions shorter than
/// the cap measure the whole session exactly.
const LRA_HISTORY_HOURS: usize = 6;
/// v231: LRA series capacity in 100 ms short-term samples.
const LRA_MAX_SAMPLES: usize = LRA_HISTORY_HOURS * 3600 * 10;

/// Streaming BS.1770-4 loudness meter fed with interleaved stereo audio.
///
/// Feed it every master-output sample (GUI thread); query momentary /
/// short-term / integrated / LRA at paint time. v231 storage model:
/// window powers sit in a fixed [`WINDOW_RING`] ring, and the
/// session-long history the two expensive queries need is maintained
/// incrementally when each window finishes — [`LufsMeter::blocks_sorted`]
/// for integrated (exact EBU R128 over the session since the last
/// reset) and [`LufsMeter::st_sorted`] for LRA (exact up to the
/// [`LRA_HISTORY_HOURS`] cap). Both queries then run allocation-free;
/// pre-v231 every 250 ms call rebuilt a session-length Vec (and `lra`
/// additionally sorted one) while `windows` grew ~80 B/s unbounded.
pub struct LufsMeter {
    s1: [Biquad; 2],
    s2: [Biquad; 2],
    /// Samples per 100 ms window at this rate.
    spd: usize,
    sum: f64,
    cnt: usize,
    /// Summed (L+R) mean-square power for the newest [`WINDOW_RING`]
    /// 100 ms windows; `wpos` is the next write slot, `filled` counts
    /// valid slots (min(session windows, cap)).
    ring: [f64; WINDOW_RING],
    wpos: usize,
    filled: usize,
    /// The −70 LUFS absolute gate in mean-square power (also the LRA
    /// floor — both specs use the same figure).
    abs_gate: f64,
    /// Powers of the 400 ms gating blocks that passed the absolute
    /// gate, kept ASCENDING so integrated()'s relative-gate boundary is
    /// a binary search. Silence grows nothing (8 B per audible hop).
    blocks_sorted: Vec<f64>,
    /// Running sum/count over blocks_sorted; additions happen in
    /// chronological order, so abs_sum/abs_n is bit-identical to the
    /// old per-call fold over the chronological list.
    abs_sum: f64,
    abs_n: usize,
    /// Gated EBU Tech 3342 short-term series, kept SORTED so lra()'s
    /// percentiles are O(1) index reads (no per-call sort), plus a
    /// chronological FIFO twin used to evict past `lra_cap`.
    st_sorted: Vec<f64>,
    st_fifo: VecDeque<f64>,
    /// LRA series capacity (constant LRA_MAX_SAMPLES in production;
    /// shrunk only by the with_lra_cap test seam).
    lra_cap: usize,
}

impl LufsMeter {
    pub fn new(sr: u32) -> Self {
        let sr = sr.max(1) as f32;
        Self {
            s1: [k_stage1(sr), k_stage1(sr)],
            s2: [k_stage2(sr), k_stage2(sr)],
            spd: ((sr as f64 * 0.1).round() as usize).max(1),
            sum: 0.0,
            cnt: 0,
            ring: [0.0; WINDOW_RING],
            wpos: 0,
            filled: 0,
            abs_gate: power_at_lufs(-70.0),
            blocks_sorted: Vec::new(),
            abs_sum: 0.0,
            abs_n: 0,
            st_sorted: Vec::new(),
            st_fifo: VecDeque::new(),
            lra_cap: LRA_MAX_SAMPLES,
        }
    }

    /// Feed an interleaved stereo block (may be any length).
    pub fn push_stereo(&mut self, data: &[f32]) {
        for pair in data.as_chunks::<2>().0 {
            let (l, r) = (pair[0], pair[1]);
            // Guard: plugins/feedback can hand the master non-finite values.
            let l = if l.is_finite() { l } else { 0.0 };
            let r = if r.is_finite() { r } else { 0.0 };
            let zl = self.s2[0].run(self.s1[0].run(l));
            let zr = self.s2[1].run(self.s1[1].run(r));
            self.sum += (zl * zl + zr * zr) as f64;
            self.cnt += 1;
            if self.cnt == self.spd {
                self.finish_window(self.sum / self.spd as f64);
                self.sum = 0.0;
                self.cnt = 0;
            }
        }
    }

    /// Fold one finished 100 ms window into every accumulator. This is
    /// where each derived quantity is computed EXACTLY once (pre-v231
    /// both the gating blocks and the ST series were rebuilt over the
    /// whole session on every query call).
    fn finish_window(&mut self, w: f64) {
        self.ring[self.wpos] = w;
        self.wpos = (self.wpos + 1) % WINDOW_RING;
        self.filled = (self.filled + 1).min(WINDOW_RING);
        // EBU R128 gating block ending at this window (400 ms wide,
        // 100 ms hop): only absolute-gate passers are stored, ascending,
        // so integrated()'s relative gate stays a binary search.
        if self.filled >= 4 {
            let b = self.ring_tail_sum(4) * 0.25;
            if b > self.abs_gate {
                let at = self.blocks_sorted.partition_point(|p| *p < b);
                self.blocks_sorted.insert(at, b);
                self.abs_sum += b;
                self.abs_n += 1;
            }
        }
        // EBU Tech 3342 short-term sample: mean of the newest 30
        // windows as a FRESH fold (an incremental add/subtract run
        // drifts over hours of floating bookkeeping). Sorted insert +
        // FIFO twin: percentiles become O(1), eviction O(log n).
        if self.filled >= 30 {
            let st = self.ring_tail_sum(30) / 30.0;
            if st > self.abs_gate {
                let at = self.st_sorted.partition_point(|p| *p < st);
                self.st_sorted.insert(at, st);
                self.st_fifo.push_back(st);
                if self.st_fifo.len() > self.lra_cap {
                    let old = self.st_fifo.pop_front().unwrap();
                    // The FIFO value was bit-identical when inserted, so
                    // the search always hits; among equal values any
                    // index is interchangeable for percentiles/sums.
                    if let Ok(i) = self.st_sorted.binary_search_by(|p| p.total_cmp(&old)) {
                        self.st_sorted.remove(i);
                    } else {
                        debug_assert!(false, "st_fifo/st_sorted desync");
                        self.st_sorted.pop();
                    }
                }
            }
        }
    }

    /// Sum of the newest `n` window powers, oldest→newest — the same
    /// fold order as the old Vec slice, so pinned values stay stable.
    fn ring_tail_sum(&self, n: usize) -> f64 {
        let start = self.wpos + WINDOW_RING - n;
        let mut s = 0.0;
        for k in 0..n {
            s += self.ring[(start + k) % WINDOW_RING];
        }
        s
    }

    fn windows_mean(&self, n: usize) -> Option<f64> {
        if self.filled < n || n == 0 {
            return None;
        }
        Some(self.ring_tail_sum(n) / n as f64)
    }

    /// Momentary loudness (400 ms window).
    pub fn momentary(&self) -> Option<f64> {
        self.windows_mean(4).map(loudness_lufs)
    }

    /// Short-term loudness (3 s window).
    pub fn short_term(&self) -> Option<f64> {
        self.windows_mean(30).map(loudness_lufs)
    }

    /// Number of finished 100 ms windows held (for tests/telemetry).
    /// Since v231 this saturates at [`WINDOW_RING`] — the ring is all
    /// the raw window history kept; the session-long I/LRA state lives
    /// in the accumulators.
    pub fn windows_done(&self) -> usize {
        self.filled
    }

    /// Integrated loudness: mean over 400 ms gating blocks (100 ms hop)
    /// passing the −70 LUFS absolute gate and the −10 LU relative gate.
    /// v231: the block powers arrive absolute-gated and sorted from
    /// [`Self::finish_window`]; the query is O(1) absolute mean + a
    /// binary search for the relative boundary + one allocation-free
    /// scan of the passing suffix. EBU R128 program semantics (whole
    /// session since the last reset) unchanged.
    pub fn integrated(&self) -> Option<f64> {
        if self.blocks_sorted.is_empty() {
            return None;
        }
        let abs_mean = self.abs_sum / self.abs_n as f64;
        let rel_gate = power_at_lufs(loudness_lufs(abs_mean) - 10.0);
        // Ascending list: the relative-passing set is the suffix that
        // sits strictly above rel_gate (same strictness as the old
        // `p > rel_gate` filter).
        let k = self.blocks_sorted.partition_point(|p| *p <= rel_gate);
        let rel_n = self.blocks_sorted.len() - k;
        if rel_n == 0 {
            return None;
        }
        let rel_sum: f64 = self.blocks_sorted[k..].iter().sum();
        Some(loudness_lufs(rel_sum / rel_n as f64))
    }

    /// Loudness range (EBU Tech 3342): P95 − P10 of the gated short-term
    /// series over the last `lra_cap` samples (whole session below the
    /// [`LRA_HISTORY_HOURS`] cap). Returns None until at least 31
    /// windows exist (1 s of ST history at 100 ms sampling). v231: the
    /// series is kept sorted incrementally, so this is two O(1)
    /// percentile reads — no per-call Vec, no per-call sort.
    pub fn lra(&self) -> Option<f64> {
        if self.filled < 31 || self.st_sorted.len() < 2 {
            return None;
        }
        let sts = &self.st_sorted;
        let pct = |q: f64| -> f64 {
            let f = q * (sts.len() - 1) as f64;
            let i = f as usize;
            if i + 1 < sts.len() {
                sts[i] + (f - i as f64) * (sts[i + 1] - sts[i])
            } else {
                sts[i]
            }
        };
        let (p10, p95) = (pct(0.10), pct(0.95));
        Some((loudness_lufs(p95) - loudness_lufs(p10)).max(0.0))
    }

    /// Zero the integrated/LRA history (Youlean-style I reset). The
    /// K-weighting state keeps running so the next window is seamless.
    /// v231 must also clear the accumulators — they, not the window
    /// ring, carry the session-long history now.
    pub fn reset_integrated(&mut self) {
        self.ring = [0.0; WINDOW_RING];
        self.wpos = 0;
        self.filled = 0;
        self.sum = 0.0;
        self.cnt = 0;
        self.blocks_sorted.clear();
        self.abs_sum = 0.0;
        self.abs_n = 0;
        self.st_sorted.clear();
        self.st_fifo.clear();
    }

    /// v231 test seam: shrink the LRA FIFO cap so eviction is exercised
    /// by a cheap pin (a full-cap pin would need 216 k windows ≈ hours
    /// of audio to pump). Production never calls this.
    #[cfg(test)]
    pub(crate) fn with_lra_cap(mut self, cap: usize) -> Self {
        self.lra_cap = cap.max(2);
        self
    }
}

/// v162 (card t_7b6ab154): the analyzer window length — single home for
/// "how deep is the analysis" (also read by the v131 rate-change pins).
/// 16384 samples ≈ 341 ms @ 48 kHz → bin spacing ≈ 2.93 Hz and 8192
/// usable bins (was 8192 / 5.86 Hz / 4096 before v162).
pub const FFT_WINDOW: usize = 16384;
/// v162: number of points in the equal-per-octave DISPLAY resample
/// (see [`Spectrum::resample_log`]). Chosen larger than any realistic
/// panel width (≈450 px in the wide master), so the point count no
/// longer depends on width and spacing is uniform at every frequency.
pub const DISPLAY_POINTS: usize = 1024;
/// v162: frequency span of the display grid (the range `paint_spectrum`
/// draws its log axis over; the resample grid matches it exactly).
pub const SPEC_F_MIN: f32 = 30.0;
/// v162: upper end of the display grid (see [`SPEC_F_MIN`]).
pub const SPEC_F_MAX: f32 = 20_000.0;
/// v185 (card t_07b9213f): width of the log-domain smoothing kernel applied
/// to the LINE projection, in OCTAVES. The display grid is equal-per-
/// octave, so a fixed octave width is a fixed cell radius at every
/// frequency — the classic RTA/analyzer smoothing practice. 1/12 octave
/// kills the per-cell max-hold spikes and the sub-bin nearest-bin plateaus
/// (the "spiky, square" LINE look) while leaving band shape — and, being a
/// zero-phase symmetric kernel, leaving temporal attack untouched.
pub const SMOOTH_OCTAVES: f32 = 1.0 / 12.0;

/// v274 (card t_eeed80df): THE ONE bar-width law, shared by the master
/// spectrum's POINTS painter and mirrored by the bundled plugin analysers
/// (script effects are standalone, so the parametric EQ carries a comment
/// cross-ref; the app-side pin `v274_eq_bars_mirror_width_law` keeps the
/// two in sync). Every bar gets this many pixels of PITCH; the bar itself
/// is `pitch - 1.0` wide with a 1 px gap — the parametric EQ's proven
/// visual language.
///
/// Rationale (measured 2026-12-05, recorded in the PR): the pre-v274
/// POINTS display tiled the 1024 equal-per-octave cells at
/// `width/1024` px each — 0.439 px at a 450 px panel, 0.879 px at 900 —
/// sub-pixel, so the trace never read as discrete bars (verified by
/// rasterizing the real mesh geometry). The user's target ("as thin as
/// the bar currently seen at 3 kHz") measures 1 lit cell ≈ 1 px bright
/// core; 1 px bars at 1 px gaps alias into a 50 %-duty comb at 1x, so
/// 2 px bar + 1 px gap is the thinnest rhythm that stays crisply
/// discrete. Bar COUNT follows the panel width (`N = width / pitch`) so
/// the WIDTH itself stays constant at every size — the inverse of the
/// EQ's old width-dependent pitch (gw/239).
pub const SPEC_BAR_PITCH_PX: f32 = 3.0;

/// v274: the bar geometry for a panel `width` px wide — THE one mapping
/// both the master painter and (mirrored) the plugin analysers use:
/// `n_bars = max(1, floor(width / SPEC_BAR_PITCH_PX))`, `pitch =
/// width / n_bars` (∈ [pitch_px, pitch_px·(1 + 1/n_bars))), so the bars
/// tile the panel EXACTLY and every bar is the same width.
pub fn spec_bar_geometry(width: f32) -> (usize, f32) {
    let n = ((width / SPEC_BAR_PITCH_PX).floor() as usize).max(1);
    (n, width / n as f32)
}

/// v274: display cell → bar index (cell CENTER in bar), in EXACT
/// integer math — `floor((2c+1)·n_bars / (2·n_cells))`. Contiguous,
/// monotone, every cell mapped; no float drift at grid boundaries.
pub fn spec_bar_of_cell(c: usize, n_cells: usize, n_bars: usize) -> usize {
    let n = (2 * c as i64 + 1) * n_bars as i64 / (2 * n_cells as i64);
    n as usize
}

/// v274: the FIRST display cell of bar `j` — the exact inverse of
/// [`spec_bar_of_cell`]: `ceil((2j·n_cells − n_bars) / (2·n_bars))`,
/// clamped to [0, n_cells]. `j == n_bars` returns `n_cells`. The
/// painter max-holds the cells `[first(j), first(j+1))` per bar.
pub fn spec_bar_first_cell(j: usize, n_cells: usize, n_bars: usize) -> usize {
    let nb = 2 * n_bars as i64;
    let a = 2 * j as i64 * n_cells as i64 - n_bars as i64;
    // exact integer ceil-division (a may be negative at j == 0)
    let q = if a >= 0 {
        (a + nb - 1) / nb
    } else {
        -((-a) / nb)
    };
    (q as usize).clamp(0, n_cells)
}

/// v276 (card t_b79d33a3): the ONE cursor→display-cell mapping for the
/// inspect readout. `x` is PANEL-RELATIVE (0..=width). The v162 cell
/// grid is uniform on screen (equal-per-octave
/// [`cell_lo`](Spectrum::cell_lo) cells are exactly `width / n_cells` px
/// each — the v162 R2 doc's own claim), so the exact inverse of the ln
/// frequency mapping is the uniform-cell inverse
/// `floor(x / width · n_cells)` — the ln terms
/// cancel, which is WHY this is still "the sibling's one mapping" and
/// not a second transform. Clamped to [0, n_cells−1]; NaN/negative x
/// lands on cell 0.
pub fn spec_cell_of_x(x: f32, width: f32, n_cells: usize) -> usize {
    if width <= 0.0 || n_cells == 0 {
        return 0;
    }
    let c = (x / width * n_cells as f32).floor();
    if c.is_nan() || c < 0.0 {
        return 0; // negative or NaN (the saturating cast would too)
    }
    (c as usize).min(n_cells - 1) // float→int cast saturates; clamp after
}

/// v276 (card t_b79d33a3): the frequency of display cell `i` — the
/// geometric center of its [`cell_lo`](Spectrum::cell_lo) band (the ONE
/// grid function). The inspect readout derives its frequency ONLY
/// through this + [`spec_cell_of_x`] (card law: no second transform).
pub fn spec_cell_freq(i: usize, n_cells: usize) -> f32 {
    let lo = Spectrum::cell_lo(SPEC_F_MIN, SPEC_F_MAX, i, n_cells);
    let hi = Spectrum::cell_lo(SPEC_F_MIN, SPEC_F_MAX, i + 1, n_cells);
    (lo * hi).sqrt()
}

/// Real-time spectrum analyzer: keeps the last `n` mono-summed samples,
/// applies Hann, and runs an in-place iterative radix-2 FFT on demand
/// (GUI thread, once per paint). Bin magnitudes are dBFS-referenced: a
/// full-scale sine at an exact bin reads 0 dB.
pub struct Spectrum {
    n: usize,
    /// Circular mono history (length n).
    circ: Vec<f32>,
    wpos: usize,
    filled: usize,
    hann: Vec<f32>,
    win_gain: f32,
    wcos: Vec<f32>,
    wsin: Vec<f32>,
    rev: Vec<u32>,
    re: Vec<f32>,
    im: Vec<f32>,
    /// v185 (card t_07b9213f): linear-power scratch for
    /// [`Spectrum::smooth_log`] (constructor-sized; keeps the smoothing
    /// warm path at ~3·DISPLAY_POINTS transcendental calls per vector
    /// instead of r·DISPLAY_POINTS).
    pwr_scratch: Vec<f32>,
    /// n/2 bin magnitudes in dB, and their decaying peak holds.
    pub db: Vec<f32>,
    pub peak_db: Vec<f32>,
    pub sr: f32,
}

impl Spectrum {
    pub fn new(sr: u32) -> Self {
        // v162 R1: depth 8192 → 16384 samples (≈341 ms @48 kHz, bin
        // spacing ≈2.93 Hz vs the old ≈5.86 Hz). Measured on this host
        // (citest profile, `v162_spectrum_bench_refresh_cost`, n=8192 vs
        // n=16384): refresh 135.6 → 291.1 µs per GUI frame (2.15× the
        // FFT work, 1.8 % of the 16.6 ms frame budget); the mono-mix
        // push stayed sub-microsecond per 480-frame block in both runs
        // (0.71 / 0.29 µs — run-to-run noise dominates at this scale).
        // BOTH run on the UI thread: the pump drains the MeterRing
        // there, while the RT thread only does `MeterRing::write` —
        // untouched by this change, so the audio-thread cost is
        // literally unchanged. No allocations after construction or in
        // push/resample (pinned by v162_rt_facing_code_never_allocates).
        let n = FFT_WINDOW;
        let hann: Vec<f32> = (0..n)
            .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (n - 1) as f32).cos())
            .collect();
        let win_gain = hann.iter().sum::<f32>();
        let log2n = n.trailing_zeros();
        let rev: Vec<u32> = (0..n as u32)
            .map(|i| i.reverse_bits() >> (32 - log2n))
            .collect();
        let (wcos, wsin): (Vec<f32>, Vec<f32>) = (0..n / 2)
            .map(|k| {
                let a = -2.0 * std::f32::consts::PI * k as f32 / n as f32;
                (a.cos(), a.sin())
            })
            .unzip();
        Self {
            n,
            circ: vec![0.0; n],
            wpos: 0,
            filled: 0,
            hann,
            win_gain,
            wcos,
            wsin,
            rev,
            re: vec![0.0; n],
            im: vec![0.0; n],
            pwr_scratch: Vec::with_capacity(DISPLAY_POINTS),
            db: vec![-240.0; n / 2],
            peak_db: vec![-240.0; n / 2],
            sr: sr.max(1) as f32,
        }
    }

    /// Feed interleaved stereo; keeps (L+R)/2 (the analyzer "mono"
    /// input) as the analyzer signal.
    pub fn push(&mut self, data: &[f32]) {
        for pair in data.as_chunks::<2>().0 {
            let m = (pair[0] + pair[1]) * 0.5;
            self.circ[self.wpos] = m;
            self.wpos = (self.wpos + 1) % self.n;
            self.filled = (self.filled + 1).min(self.n);
        }
    }

    /// Refresh the magnitude display from the current history. Peaks
    /// decay `decay_db` per call (once per UI frame).
    pub fn refresh(&mut self, decay_db: f32) {
        if self.filled < self.n {
            return;
        }
        let n = self.n;
        // Oldest sample sits at wpos (the buffer is full).
        for i in 0..n {
            let s = self.circ[(self.wpos + i) % n];
            self.re[i] = s * self.hann[i];
            self.im[i] = 0.0;
        }
        self.fft();
        let norm = 2.0 / self.win_gain;
        for i in 0..n / 2 {
            let (re, im) = (self.re[i], self.im[i]);
            let mag = (re * re + im * im).sqrt() * norm;
            let db = if mag > 0.0 {
                (20.0 * mag.max(1e-12).log10()).max(-240.0)
            } else {
                -240.0
            };
            self.db[i] = db;
            let held = (self.peak_db[i] - decay_db).max(-240.0);
            self.peak_db[i] = db.max(held);
        }
    }

    fn fft(&mut self) {
        let n = self.n;
        for i in 0..n {
            let j = self.rev[i] as usize;
            if j > i {
                self.re.swap(i, j);
                self.im.swap(i, j);
            }
        }
        let mut size = 2usize;
        while size <= n {
            let half = size / 2;
            let step = n / size;
            let mut g = 0usize;
            while g < n {
                for k in 0..half {
                    let (cre, cim) = (self.wcos[k * step], self.wsin[k * step]);
                    let a = g + k;
                    let b = a + half;
                    let tr = self.re[b] * cre - self.im[b] * cim;
                    let ti = self.re[b] * cim + self.im[b] * cre;
                    self.re[b] = self.re[a] - tr;
                    self.im[b] = self.im[a] - ti;
                    self.re[a] += tr;
                    self.im[a] += ti;
                }
                g += size;
            }
            size <<= 1;
        }
    }

    /// Bin frequency in Hz (bin 0 is skipped by the painter).
    pub fn bin_hz(&self, bin: usize) -> f32 {
        bin as f32 * self.sr / self.n as f32
    }
    pub fn n_bins(&self) -> usize {
        self.db.len()
    }

    /// v162 R2: start frequency of display cell `i` on the equal-per-
    /// octave grid of `n` cells spanning `f_min..f_max`. The grid splits
    /// ℓn-frequency into `n` EQUAL slices — cell i covers
    /// `[f_min·e^(Δ·i/n), f_min·e^(Δ·(i+1)/n))` with Δ = ℓn(f_max/f_min) —
    /// so consecutive cell starts have a constant frequency ratio and,
    /// because the painter maps frequency by ℓn onto x, every cell is
    /// exactly `width/n` pixels wide on screen. `i == n` returns `f_max`.
    pub fn cell_lo(f_min: f32, f_max: f32, i: usize, n: usize) -> f32 {
        if i >= n {
            return f_max;
        }
        f_min * ((f_max / f_min).ln() * i as f32 / n as f32).exp()
    }

    /// v162 R2/R4: project the full-resolution bins onto `n` equal-per-
    /// octave display points (`cell_lo` grid). This is a DISPLAY mapping
    /// only — the full-resolution `db`/`peak_db` stay the data of record
    /// and the mapping is recomputed from them every paint.
    ///
    /// Per cell: MAX-HOLD of every bin whose center falls inside the
    /// cell, so narrow peaks survive at any frequency (max preserves the
    /// loudest bin instead of averaging it away). Below ≈2 kHz a log
    /// cell is NARROWER than one FFT bin — cells that contain no bin
    /// center fall back to the value of the nearest bin, which keeps the
    /// low band gap-free at full bin accuracy.
    ///
    /// Allocation-free on the warm path: `out_db`/`out_pk` keep their
    /// capacity across frames (the painter reuses them).
    pub fn resample_log(
        &self,
        n: usize,
        f_min: f32,
        f_max: f32,
        out_db: &mut Vec<f32>,
        out_pk: &mut Vec<f32>,
    ) {
        out_db.clear();
        out_db.resize(n, -240.0);
        out_pk.clear();
        out_pk.resize(n, -240.0);
        let hz_per_bin = self.sr / self.n as f32;
        let n_bins = self.n_bins();
        for i in 0..n {
            let lo = Self::cell_lo(f_min, f_max, i, n);
            let hi = Self::cell_lo(f_min, f_max, i + 1, n);
            // Bin centers inside [lo, hi): b >= lo/hz_per_bin (ceil),
            // b < hi/hz_per_bin. Bin 0 (DC) is never displayed.
            let b0 = (lo / hz_per_bin).ceil() as usize;
            let b1 = ((hi / hz_per_bin).ceil() as usize).min(n_bins);
            let b0 = b0.max(1);
            if b0 < b1 {
                let mut d = f32::MIN;
                let mut p = f32::MIN;
                for b in b0..b1 {
                    if self.db[b] > d {
                        d = self.db[b];
                    }
                    if self.peak_db[b] > p {
                        p = self.peak_db[b];
                    }
                }
                out_db[i] = d;
                out_pk[i] = p;
            } else {
                // Sub-bin-width cell: nearest bin center wins.
                let center = (lo * hi).sqrt();
                let nb = ((center / hz_per_bin).round() as usize).clamp(1, n_bins - 1);
                out_db[i] = self.db[nb];
                out_pk[i] = self.peak_db[nb];
            }
        }
    }

    /// v185 (card t_07b9213f): the ONE smoothing kernel for the LINE-mode
    /// display projection. A symmetric triangular window of half-width
    /// `SMOOTH_OCTAVES` octaves (radius `r` cells, weight `r+1−|k|`,
    /// normalised by `(r+1)²`) applied as a weighted mean of POWER —
    /// `10^(db/10)` across cells, back with `10·log10` — the correct
    /// metering-practice statistic (what a hardware band filter or a
    /// power-spectral display smoother does). A dB-DOMAIN mean would be a
    /// rookie error: floor/leakage cells (~-90 dB next to a narrow peak)
    /// would arithmetically erase the peak. Power averaging keeps a
    /// constant field a fixed point, keeps `a >= b ⟹ smooth(a) >= smooth(b)`
    /// (so the smoothed peak-hold line can never cross under the smoothed
    /// trace), and preserves the dB floor (a silent field stays silent).
    /// Edges MIRRORED (a clamped edge would smear floor cells into the
    /// trace's ends). Zero-phase by symmetry: it sharpens nothing and
    /// delays nothing — a transient jumps on the very frame it arrives,
    /// which is the metering-practice requirement ("attack still
    /// visible"): temporal smearing / IIR one-poles across FRAMES would
    /// violate it. Allocation-free on the warm path (powers land in the
    /// constructor-sized `pwr_scratch`; `dst` keeps its capacity).
    pub fn smooth_log(&mut self, src: &[f32], dst: &mut Vec<f32>) {
        let n = src.len();
        dst.clear();
        dst.resize(n, -240.0);
        if n < 2 {
            dst.copy_from_slice(src);
            return;
        }
        self.pwr_scratch.clear();
        self.pwr_scratch.resize(n, 0.0);
        for (d, p) in src.iter().zip(self.pwr_scratch.iter_mut()) {
            *p = 10.0f32.powf(*d * 0.1);
        }
        // Cell radius from the octave width: the grid is equal-per-octave,
        // so cells/octave is constant across the span.
        let cells_per_octave = DISPLAY_POINTS as f32 / (SPEC_F_MAX / SPEC_F_MIN).ln();
        let r = ((cells_per_octave * SMOOTH_OCTAVES).round() as i64).clamp(1, 4096);
        let m = 2 * (n as i64 - 1); // mirror period for edge reflection
        let norm = 1.0f32 / ((r + 1) * (r + 1)) as f32; // Σ (r+1−|k|) = (r+1)²
        for i in 0..n as i64 {
            let mut acc = 0.0f32;
            let mut k = -r;
            while k <= r {
                let mut j = (i + k).rem_euclid(m);
                if j >= n as i64 {
                    j = m - j;
                }
                acc += (r + 1 - k.abs()) as f32 * self.pwr_scratch[j as usize];
                k += 1;
            }
            // acc >= weight(i)*p(i) > 0 for finite dB input; the floor of
            // -240 dB is 1e-24 — far above f32 underflow.
            dst[i as usize] = 10.0f32 * (acc * norm).max(1e-30).log10();
        }
    }
}

/// Lock-free single-producer / single-consumer ring of interleaved
/// stereo master samples: the RT thread writes every block after master
/// gain, the GUI drains it once per frame. Overflow drops NEW samples
/// (the RT thread never blocks, waits, or re-reads a mutex); at ~1.4 s
/// capacity a stalled UI only ever loses meter resolution.
///
/// Storage is one `AtomicU32` per sample (f32 bit patterns), so there is
/// no unsafe aliasing anywhere.
pub struct MeterRing {
    buf: Vec<AtomicU32>,
    /// Frame capacity (power of two); positions below count FRAMES.
    cap: usize,
    mask: usize,
    head: AtomicUsize,
    tail: AtomicUsize,
}

impl Default for MeterRing {
    fn default() -> Self {
        Self::new()
    }
}

impl MeterRing {
    pub fn new() -> Self {
        let cap = 1usize << 16; // frames (65536 ≈ 1.37 s @48 kHz)
        let mut buf = Vec::with_capacity(cap * 2);
        for _ in 0..cap * 2 {
            buf.push(AtomicU32::new(0.0f32.to_bits()));
        }
        Self {
            buf,
            cap,
            mask: cap - 1,
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }

    /// Producer (RT thread): write an interleaved stereo block. Returns
    /// the frame count actually stored (may drop the tail on overflow).
    pub fn write(&self, data: &[f32]) -> usize {
        let want = data.len() / 2;
        let h = self.head.load(Ordering::Relaxed);
        let t = self.tail.load(Ordering::Acquire);
        let n = want.min(self.cap - (h - t));
        for f in 0..n {
            let slot = (h + f) & self.mask;
            self.buf[slot * 2].store(data[f * 2].to_bits(), Ordering::Relaxed);
            self.buf[slot * 2 + 1].store(data[f * 2 + 1].to_bits(), Ordering::Relaxed);
        }
        self.head.store(h + n, Ordering::Release);
        n
    }

    /// Consumer (GUI thread): append up to `max_frames` interleaved
    /// frames to `out` (cleared first). Returns the frame count.
    pub fn drain(&self, out: &mut Vec<f32>, max_frames: usize) -> usize {
        let h = self.head.load(Ordering::Acquire);
        let mut t = self.tail.load(Ordering::Relaxed);
        let avail = h - t;
        let n = avail.min(max_frames).min(self.cap);
        out.clear();
        out.reserve(n * 2);
        for _ in 0..n {
            let slot = t & self.mask;
            out.push(f32::from_bits(self.buf[slot * 2].load(Ordering::Relaxed)));
            out.push(f32::from_bits(
                self.buf[slot * 2 + 1].load(Ordering::Relaxed),
            ));
            t += 1;
        }
        self.tail.store(t, Ordering::Release);
        n
    }

    pub fn frames_available(&self) -> usize {
        self.head.load(Ordering::Acquire) - self.tail.load(Ordering::Relaxed)
    }
}

/// GUI-side aggregate: one owner for the LUFS meter, spectrum and the
/// peak/hold/clip ballistics fed from the same drained samples.
pub struct MasterMeter {
    pub lufs: LufsMeter,
    pub spectrum: Spectrum,
    /// Instantaneous per-channel peak (amplitude, 0..~1) since last feed.
    pub l_peak: f32,
    pub r_peak: f32,
    /// Peak holds in dB (fast decay, meter-ballistics style).
    pub l_hold: f32,
    pub r_hold: f32,
    /// A sample reached full scale since the last clip reset.
    pub clip: bool,
    /// Total frames fed (telemetry / "meter alive" test).
    pub frames_fed: u64,
    /// v131: the rate this meter's windows were built for. LUFS block
    /// size, K-weighting and `bin_hz` all freeze at construction, so
    /// the UI compares this against the live backend rate and REPLACES
    /// the meter when they differ (live reconnect / hot-swap).
    pub sr: u32,
    /// v163 (card t_5cf0f288): the equal-per-octave DISPLAY projection
    /// (`Spectrum::resample_log` onto `DISPLAY_POINTS` cells), computed
    /// ONCE per UI frame by [`MasterMeter::refresh_display`] and read by
    /// BOTH spectrum trace modes — so the modes paint from one identical
    /// data source and the paint path allocates nothing (the old
    /// per-frame scratch vecs lived in `paint_spectrum` itself).
    /// Empty until the first refresh_display call.
    pub disp_db: Vec<f32>,
    /// v163: peak-hold companion of [`disp_db`](Self::disp_db).
    pub disp_pk: Vec<f32>,
    /// v185 (card t_07b9213f): LINE-mode projection — the log-domain
    /// smoothed copy of [`disp_db`](Self::disp_db) (see
    /// [`Spectrum::smooth_log`]). POINTS mode keeps painting the RAW
    /// `disp_db`/`disp_pk` (acceptance: POINTS unchanged); LINE paints
    /// these. Filled by the same single [`MasterMeter::refresh_display`]
    /// seam, empty before the first call.
    pub line_db: Vec<f32>,
    /// v185: smoothed peak-hold companion of [`line_db`](Self::line_db).
    pub line_pk: Vec<f32>,
    /// v276 (card t_b79d33a3): the PEAK-HOLD ("keep peaks") table — a
    /// persistent max-hold of [`disp_db`](Self::disp_db) with NO decay
    /// while the mode is on (the decaying `disp_pk`/`peak_db` caps stay
    /// the meter-ballistics layer; this is the diagnostic "what has the
    /// loudest energy been" layer). Filled by [`update_pk_hold`](Self::
    /// update_pk_hold) from the UI pump, beside `refresh_display`; EMPTY
    /// until the first call — the same cold-start contract as `disp_db`.
    pub pk_hold_db: Vec<f32>,
}

impl MasterMeter {
    pub fn new(sr: u32) -> Self {
        Self {
            lufs: LufsMeter::new(sr),
            spectrum: Spectrum::new(sr),
            l_peak: 0.0,
            r_peak: 0.0,
            l_hold: -120.0,
            r_hold: -120.0,
            clip: false,
            frames_fed: 0,
            sr,
            disp_db: Vec::new(),
            disp_pk: Vec::new(),
            line_db: Vec::new(),
            line_pk: Vec::new(),
            pk_hold_db: Vec::new(),
        }
    }

    /// v163: the UI pump's per-frame display update — refresh the bin
    /// magnitudes AND project them onto the equal-per-octave display
    /// grid that BOTH trace modes paint from. Allocation-free on the
    /// warm path (resample_log keeps the two vectors' capacities).
    /// v185 (card t_07b9213f): also fills the LINE-mode vectors —
    /// `line_db`/`line_pk` are the 1/12-octave smoothed copies (single
    /// kernel home [`Spectrum::smooth_log`]); the raw projection stays
    /// POINTS data. Still ONE seam, still warm-allocation-free.
    pub fn refresh_display(&mut self, decay_db: f32) {
        self.spectrum.refresh(decay_db);
        self.spectrum.resample_log(
            DISPLAY_POINTS,
            SPEC_F_MIN,
            SPEC_F_MAX,
            &mut self.disp_db,
            &mut self.disp_pk,
        );
        self.spectrum.smooth_log(&self.disp_db, &mut self.line_db);
        self.spectrum.smooth_log(&self.disp_pk, &mut self.line_pk);
    }

    /// v276 (card t_b79d33a3): the ONE writer of
    /// [`pk_hold_db`](Self::pk_hold_db). `on` = max-hold this frame's
    /// [`disp_db`](Self::disp_db) into the table and KEEP it (no decay —
    /// the "keep peaks" law: a transient stays visible until the user
    /// clears); `off` = clear to the floor. The table survives between
    /// calls on the warm path: capacity-keeping resizes only (the same
    /// discipline as [`Spectrum::smooth_log`]; region-pinned by
    /// v162_rt_facing_code_never_allocates).
    pub fn update_pk_hold(&mut self, on: bool) {
        let n = self.disp_db.len();
        if n == 0 {
            return;
        }
        if !on {
            self.pk_hold_db.clear();
            self.pk_hold_db.resize(n, -240.0);
            return;
        }
        if self.pk_hold_db.len() != n {
            self.pk_hold_db.clear();
            self.pk_hold_db.resize(n, -240.0);
        }
        for (h, &d) in self.pk_hold_db.iter_mut().zip(self.disp_db.iter()) {
            if d > *h {
                *h = d;
            }
        }
    }

    /// Feed a drained interleaved stereo chunk (any length): the FULL
    /// pump — peak/clip ballistics + LUFS accumulation + spectrum window
    /// push. v249 (card t_0ebc1af5): split out from [`feed_peak`] so the
    /// UI pump can run the cheap half while no surface reads LUFS or the
    /// spectrum (see `App::meter_live`).
    pub fn feed(&mut self, data: &[f32]) {
        self.feed_peak(data);
        self.lufs.push_stereo(data);
        self.spectrum.push(data);
    }

    /// v249: the cheap always-on half of [`feed`](Self::feed) — per-channel
    /// peaks, clip latch and frames telemetry only: no LUFS K-weighting,
    /// no spectrum copy.
    pub fn feed_peak(&mut self, data: &[f32]) {
        let (mut lp, mut rp) = (0.0f32, 0.0f32);
        let mut clip = false;
        for pair in data.as_chunks::<2>().0 {
            let (l, r) = (pair[0].abs(), pair[1].abs());
            if l > lp {
                lp = l;
            }
            if r > rp {
                rp = r;
            }
            if l >= 1.0 || r >= 1.0 {
                clip = true;
            }
        }
        // Peak display is a max over the CURRENT frame's ballistics: the
        // slow decay happens in `tick`, so a loud frame followed by a
        // quiet UI frame never blanks the meter.
        self.l_peak = self.l_peak.max(lp);
        self.r_peak = self.r_peak.max(rp);
        self.clip |= clip;
        self.frames_fed += (data.len() / 2) as u64;
    }

    /// Per UI frame: decay the instantaneous peaks and the holds.
    pub fn tick(&mut self) {
        // Ballistics order matters: the hold compares against THIS
        // frame's peak BEFORE the decay (otherwise a sustained signal
        // reads 2.5 dB low forever), then the instantaneous peak decays
        // for the next frame. Hold falls 0.35 dB/frame toward the floor.
        let ld = 20.0 * (self.l_peak.max(1e-9)).log10();
        let rd = 20.0 * (self.r_peak.max(1e-9)).log10();
        self.l_peak *= 0.75;
        self.r_peak *= 0.75;
        self.l_hold = if ld > self.l_hold {
            ld
        } else {
            (self.l_hold - 0.35).max(-120.0)
        };
        self.r_hold = if rd > self.r_hold {
            rd
        } else {
            (self.r_hold - 0.35).max(-120.0)
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_sine(out: &mut Vec<f32>, sr: u32, freq: f32, amp: f32, frames: usize) {
        out.clear();
        for i in 0..frames {
            let s = amp * (2.0 * std::f32::consts::PI * freq * i as f32 / sr as f32).sin();
            out.push(s);
            out.push(s);
        }
    }

    #[test]
    fn k_weight_stage1_matches_bs1770_spec_at_48k() {
        // ITU-R BS.1770-4 Table 1 (48 kHz) constants.
        let f = k_stage1(48_000.0);
        assert!((f.b0 - 1.535_124_9).abs() < 1e-6, "b0 {}", f.b0);
        assert!((f.b1 - (-2.691_696_2)).abs() < 1e-6, "b1 {}", f.b1);
        assert!((f.b2 - 1.198_392_9).abs() < 1e-6, "b2 {}", f.b2);
        assert!((f.a1 - (-1.690_659_3)).abs() < 1e-6, "a1 {}", f.a1);
        assert!((f.a2 - 0.732_480_76).abs() < 1e-6, "a2 {}", f.a2);
        let g = k_stage2(48_000.0);
        assert!((g.b0 - 1.0).abs() < 1e-6);
        assert!((g.b1 - (-2.0)).abs() < 1e-6);
        assert!((g.b2 - 1.0).abs() < 1e-6);
        assert!((g.a1 - (-1.990_047_5)).abs() < 1e-6, "hp a1 {}", g.a1);
        assert!((g.a2 - 0.990_072_25).abs() < 1e-6, "hp a2 {}", g.a2);
    }

    #[test]
    fn sine_reads_expected_lufs_all_windows() {
        // Canonical calibration: a stereo 1 kHz sine at amplitude 0.1
        // (−20 dBFS) reads −20.0 LUFS — the K-weighting gain at 1 kHz
        // (+0.69 dB) exactly cancels the BS.1770 −0.691 offset.
        let sr = 48_000;
        let mut m = LufsMeter::new(sr);
        let mut buf = Vec::new();
        write_sine(&mut buf, sr, 1000.0, 0.1, 3 * 48_000); // 3 s (S needs 30×100ms)
        m.push_stereo(&buf);
        let want = -20.0;
        let mty = m.momentary().expect("momentary");
        let st = m.short_term().expect("short-term");
        let integ = m.integrated().expect("integrated");
        assert!((mty - want).abs() < 0.05, "momentary {mty}");
        assert!((st - want).abs() < 0.05, "short-term {st}");
        assert!((integ - want).abs() < 0.05, "integrated {integ}");
    }

    #[test]
    fn integrated_gates_silence_and_needs_four_windows() {
        let sr = 48_000;
        let mut m = LufsMeter::new(sr);
        let mut buf = Vec::new();
        // 1 s loud, then 3 s of pure silence.
        write_sine(&mut buf, sr, 1000.0, 0.1, 48_000);
        m.push_stereo(&buf);
        let loud = m.integrated().expect("integrated while loud");
        let silence = vec![0.0f32; 3 * 48_000 * 2];
        m.push_stereo(&silence);
        let after = m.integrated().expect("integrated after silence");
        // Silence blocks fail the absolute gate: I only moves by the few
        // mixed loud/silent 400 ms gating blocks straddling the boundary
        // (standard behaviour — measured: −0.71 dB, not the −6.02 dB an
        // ungated mean would give).
        assert!(
            (loud - after).abs() < 0.9,
            "{loud} vs {after} after silence"
        );
        assert!(after > -21.0, "gated I drifted down to {after}");
        // A meter shorter than one 400 ms gating block reports nothing.
        let mut m2 = LufsMeter::new(sr);
        write_sine(&mut buf, sr, 1000.0, 0.1, 2_400); // 50 ms
        m2.push_stereo(&buf);
        assert_eq!(m2.windows_done(), 0);
        assert!(m2.integrated().is_none());
        assert!(m2.momentary().is_none());
    }

    #[test]
    fn momentary_short_term_window_sizes() {
        // Feed 10 s of loud sine; momentary answers from window 4, S
        // only from window 30.
        let sr = 48_000;
        let mut m = LufsMeter::new(sr);
        let mut buf = Vec::new();
        write_sine(&mut buf, sr, 1000.0, 0.1, 4 * 4_800); // exactly 4 windows
        m.push_stereo(&buf);
        assert_eq!(m.windows_done(), 4);
        assert!(m.momentary().is_some());
        assert!(m.short_term().is_none());
        write_sine(&mut buf, sr, 1000.0, 0.1, 26 * 4_800); // +26 = 30
        m.push_stereo(&buf);
        assert!(m.short_term().is_some());
    }

    #[test]
    fn lra_of_a_steady_tone_is_near_zero() {
        let sr = 48_000;
        let mut m = LufsMeter::new(sr);
        let mut buf = Vec::new();
        write_sine(&mut buf, sr, 1000.0, 0.1, 6 * 48_000);
        m.push_stereo(&buf);
        let lra = m.lra().expect("lra");
        assert!(lra < 0.5, "steady-tone LRA {lra}");
    }

    #[test]
    fn reset_integrated_loses_history_but_not_ballistics() {
        let sr = 48_000;
        let mut m = LufsMeter::new(sr);
        let mut buf = Vec::new();
        write_sine(&mut buf, sr, 1000.0, 0.1, 48_000);
        m.push_stereo(&buf);
        m.reset_integrated();
        assert!(m.integrated().is_none());
        assert_eq!(m.windows_done(), 0);
        // Still measuring: 0.5 s more re-fills momentary.
        write_sine(&mut buf, sr, 1000.0, 0.1, 24_000);
        m.push_stereo(&buf);
        let mty = m.momentary().expect("momentary after reset");
        assert!((mty + 20.0).abs() < 0.1, "post-reset momentary {mty}");
    }

    /// v162 (card t_7b6ab154): perf gate for the deepened analyzer.
    /// Prints the GUI-pump cost so the before/after numbers land in the
    /// `Spectrum::new` comment, and asserts generous ceilings so a future
    /// depth/algorithm drift is caught in the full tier, not in the
    /// user's panel. Slow tier: ~1-2 s. NOTE: push/refresh run on the
    /// UI-thread pump (ui.rs drains the MeterRing there); the RT thread
    /// only does `MeterRing::write`, which this change does not touch.
    #[test]
    #[ignore = "slow-tier: perf bench, prints measured us and gates the ceiling"]
    fn v162_spectrum_bench_refresh_cost() {
        use std::time::Instant;
        let sr = 48_000u32;
        let mut s = Spectrum::new(sr);
        let block = vec![0.5f32; 2 * 480]; // one JACK-sized RT block (stereo)
        // Prime the circular window so push measures hot on a full buffer.
        for _ in 0..s.n / 480 + 2 {
            s.push(&block);
        }
        const N: usize = 20_000;
        let t = Instant::now();
        for _ in 0..N {
            s.push(&block);
        }
        let push_us = t.elapsed().as_secs_f64() * 1e6 / N as f64;
        const R: usize = 3_000;
        let t = Instant::now();
        for _ in 0..R {
            s.refresh(2.5);
        }
        let refresh_us = t.elapsed().as_secs_f64() * 1e6 / R as f64;
        println!(
            "v162 bench: n={} push={push_us:.2} us/480-blk refresh={refresh_us:.1} us/frame",
            s.n
        );
        assert!(push_us < 20.0, "push {push_us:.2} us/block — budget risk");
        assert!(
            refresh_us < 4000.0,
            "refresh {refresh_us:.1} us/frame — budget risk"
        );
    }

    #[test]
    fn v162_spectrum_peaks_at_the_sine_bin() {
        // v162 retarget of `spectrum_peaks_at_the_sine_bin` (the v49
        // 8192-bin contract is retired): full 16384-sample window at
        // EXACTLY bin 1600 (4687.5 Hz), amplitude 0.1 (≈ −20 dB).
        // Hann-normalised coherent reading.
        let sr = 48_000;
        let mut s = Spectrum::new(sr);
        let mut buf = Vec::new();
        write_sine(&mut buf, sr, 4687.5, 0.1, FFT_WINDOW);
        s.push(&buf);
        s.refresh(0.0);
        let want_bin = (4687.5 * FFT_WINDOW as f32 / sr as f32).round() as usize; // 1600
        let (mut best, mut best_i) = (-999.0f32, 0usize);
        for i in 1..s.n_bins() {
            if s.db[i] > best {
                best = s.db[i];
                best_i = i;
            }
        }
        assert!(
            best_i.abs_diff(want_bin) <= 1,
            "peak bin {best_i} want {want_bin}"
        );
        assert!((best + 20.0).abs() < 1.0, "peak level {best} dB want ≈ -20");
        // Bins far from the tone (~8.8 kHz) sit 30+ dB down.
        assert!(s.db[3000] < best - 30.0);
    }

    #[test]
    fn v162_spectrum_resolution_is_16384_deep() {
        // v162 R1 pin (retarget of `spectrum_resolution_is_8192_deep`):
        // bin spacing ≈2.93 Hz @48 kHz (was 5.86) and 8192 displayable
        // bins (was 4096) — double the v49 depth again.
        let s = Spectrum::new(48_000);
        assert!(
            (s.bin_hz(1) - 48_000.0 / 16_384.0).abs() < 1e-3,
            "{}",
            s.bin_hz(1)
        );
        assert!(s.n_bins() >= 8192, "bins {}", s.n_bins());
    }

    #[test]
    fn v162_display_grid_is_uniform_log() {
        // v162 R2/R3: the display resample grid is monotone, covers
        // 30 Hz…20 kHz, and has a CONSTANT frequency ratio between
        // consecutive cell starts. The painter maps frequency by ln()
        // onto x, so a constant ratio IS constant pixel spacing — the
        // acceptance "spacing uniform across the sweep". The point count
        // is fixed by width-independent DISPLAY_POINTS = 1024 (the old
        // display had at most one point per pixel column, ~450).
        let n = DISPLAY_POINTS;
        assert!(n >= 1024, "display point count {n}");
        assert!(
            (Spectrum::cell_lo(SPEC_F_MIN, SPEC_F_MAX, 0, n) - SPEC_F_MIN).abs() < 1e-4,
            "grid floor"
        );
        assert!(
            (Spectrum::cell_lo(SPEC_F_MIN, SPEC_F_MAX, n, n) - SPEC_F_MAX).abs() < 1.0,
            "grid ceiling"
        );
        let mut prev = Spectrum::cell_lo(SPEC_F_MIN, SPEC_F_MAX, 0, n);
        let mut r0 = 0.0f32;
        for i in 1..=n {
            let lo = Spectrum::cell_lo(SPEC_F_MIN, SPEC_F_MAX, i, n);
            assert!(lo > prev, "monotone broken at cell {i}: {lo} <= {prev}");
            let r = lo / prev;
            if r0 == 0.0 {
                r0 = r;
            }
            assert!(
                (r / r0 - 1.0).abs() < 1e-3,
                "unequal spacing at cell {i}: ratio {r} vs first {r0}"
            );
            prev = lo;
        }
    }

    /// v274 (card t_eeed80df) AC1a: THE bar law — every bar the SAME
    /// pixel width at any panel size, bars tile the panel exactly, and
    /// the cell→bar mapping is exact-integer, contiguous, monotone and
    /// mutually inverse (no float drift at grid boundaries).
    #[test]
    fn v274_bar_geometry_equal_width() {
        use crate::meter::{
            spec_bar_first_cell, spec_bar_geometry, spec_bar_of_cell, DISPLAY_POINTS,
            SPEC_BAR_PITCH_PX,
        };
        for &w in &[150.0f32, 300.0, 450.0, 451.0, 900.0, 1440.0, 2000.0] {
            let (n, pitch) = spec_bar_geometry(w);
            assert!(n >= 1, "width {w}: at least one bar");
            assert_eq!(
                n,
                ((w / SPEC_BAR_PITCH_PX).floor() as usize).max(1),
                "width {w}: bar count law"
            );
            // THE equal-width law: one pitch tiles the panel exactly —
            // every bar is `pitch` px wide by construction.
            assert!(
                (pitch * n as f32 - w).abs() < 1e-3,
                "width {w}: bars must tile ({pitch} * {n} != {w})"
            );
            assert!(
                pitch >= SPEC_BAR_PITCH_PX - 1e-4,
                "width {w}: pitch {pitch} below the law"
            );
            let nb = n.min(DISPLAY_POINTS);
            // cell→bar mapping: monotone, in range, contiguous bars.
            let mut prev_bar = 0usize;
            for c in 0..DISPLAY_POINTS {
                let b = spec_bar_of_cell(c, DISPLAY_POINTS, nb);
                assert!(b < nb, "width {w}: cell {c} → bar {b} out of range");
                assert!(b >= prev_bar, "width {w}: mapping not monotone at {c}");
                prev_bar = b;
            }
            // inverse consistency: first cell of bar j maps back to bar
            // j (exact integer law — no tolerance needed), and the bar
            // ranges advance by at most one cell (near-equal content).
            let mut prev_first = 0usize;
            for j in 0..=nb {
                let c0 = spec_bar_first_cell(j, DISPLAY_POINTS, nb);
                assert!(c0 >= prev_first, "width {w}: bar ranges must advance");
                if j < nb {
                    assert!(c0 < DISPLAY_POINTS, "width {w}: bar {j} empty");
                    assert_eq!(
                        spec_bar_of_cell(c0, DISPLAY_POINTS, nb),
                        j,
                        "width {w}: first cell of bar {j} must map back to {j}"
                    );
                }
                if j > 0 {
                    let len = c0 - prev_first;
                    assert!(
                        len >= (DISPLAY_POINTS / nb) && len <= (DISPLAY_POINTS / nb + 1),
                        "width {w}: bar {j} holds {len} cells (near-equal split)"
                    );
                }
                prev_first = c0;
            }
            assert_eq!(prev_first, DISPLAY_POINTS, "width {w}: last bar ends at n_cells");
        }
    }

    #[test]
    fn v162_sines_land_in_their_log_cell() {
        // v162 R4: a sine at low / mid / high frequency makes the
        // RESAMPLED (displayed) trace peak inside the grid cell that
        // CONTAINS the sine — ±1 cell tolerance for Hann leakage and
        // the nearest-bin fallback below ~2 kHz. Display x is cell index
        // × slot width, so the cell index pins the painted x position.
        let sr = 48_000u32;
        let n = DISPLAY_POINTS;
        let ln_span = (SPEC_F_MAX / SPEC_F_MIN).ln();
        for freq in [100.0f32, 1_000.0, 8_000.0] {
            let mut s = Spectrum::new(sr);
            let mut buf = Vec::new();
            write_sine(&mut buf, sr, freq, 0.1, FFT_WINDOW);
            s.push(&buf);
            s.refresh(0.0);
            let mut db = Vec::new();
            let mut pk = Vec::new();
            s.resample_log(n, SPEC_F_MIN, SPEC_F_MAX, &mut db, &mut pk);
            let want = ((freq / SPEC_F_MIN).ln() / ln_span * n as f32) as usize;
            let vstar = db.iter().cloned().fold(f32::MIN, f32::max);
            // Low-band fallback duplicates one bin's value across several
            // adjacent cells, so the tone reads as a PLATEAU. Contract:
            // the plateau must CONTAIN the cell that contains the sine,
            // and stay narrow (fallback duplicates ~a few cells; a
            // mis-mapped smear would be broad).
            let plateau: Vec<usize> = db
                .iter()
                .enumerate()
                .filter(|(_, v)| **v > vstar - 0.01)
                .map(|(i, _)| i)
                .collect();
            let (lo_p, hi_p) = (*plateau.first().unwrap(), *plateau.last().unwrap());
            assert!(
                lo_p <= want && want <= hi_p,
                "freq {freq}: plateau [{lo_p},{hi_p}] misses containing cell {want}"
            );
            assert!(
                hi_p - lo_p <= 32,
                "freq {freq}: plateau [{lo_p},{hi_p}] too broad — smear"
            );
            assert!(
                (vstar + 20.0).abs() < 2.5,
                "freq {freq}: cell level {vstar} dB want ≈ -20"
            );
            // The containing cell's own frequency reads as the sine:
            // within one cell of grid quantisation (~0.6 % here) — an
            // order-off x position would be gross.
            let c = (Spectrum::cell_lo(SPEC_F_MIN, SPEC_F_MAX, want, n)
                * Spectrum::cell_lo(SPEC_F_MIN, SPEC_F_MAX, want + 1, n))
            .sqrt();
            assert!((c / freq - 1.0).abs() < 0.04, "freq {freq}: cell center {c}");
            // The peak's decaying-hold column rides along (paint cap).
            assert!(pk[want] >= vstar - 0.01, "freq {freq}: peak hold below level");
        }
    }

    #[test]
    fn v162_resample_has_no_empty_cells() {
        // v162 R2: broadband input lands a value in EVERY grid point —
        // the low band's sub-bin-width cells go through the nearest-bin
        // fallback instead of painting -240 holes.
        let sr = 48_000u32;
        let mut s = Spectrum::new(sr);
        let mut state: u32 = 0x1234_5678;
        let mut buf: Vec<f32> = Vec::with_capacity(FFT_WINDOW * 2);
        for _ in 0..FFT_WINDOW {
            state = state
                .wrapping_mul(1_664_525)
                .wrapping_add(1_013_904_223);
            let v = (state as f32 / u32::MAX as f32) * 0.6 - 0.3;
            buf.push(v);
            buf.push(v);
        }
        s.push(&buf);
        s.refresh(0.0);
        let mut db = Vec::new();
        let mut pk = Vec::new();
        s.resample_log(DISPLAY_POINTS, SPEC_F_MIN, SPEC_F_MAX, &mut db, &mut pk);
        assert_eq!(db.len(), DISPLAY_POINTS);
        let holes = db.iter().filter(|d| **d <= -239.0).count();
        assert_eq!(holes, 0, "empty display cells: {holes}");
        let quietest = db.iter().cloned().fold(f32::MAX, f32::min);
        assert!(quietest > -120.0, "quietest cell {quietest} dB — gap class");
        let loudest = db.iter().cloned().fold(f32::MIN, f32::max);
        assert!(loudest > -60.0, "noise never registered: loudest {loudest}");
    }

    #[test]
    fn v162_rt_facing_code_never_allocates() {
        // v162 R5 tripwire (source scan): the analyzer functions the UI
        // pump drives every frame stay allocation-free on the hot path —
        // `push` must contain no allocation idiom at all; `resample_log`
        // only the two warm-reuse `resize` calls (capacity survives
        // clear()). Sabotage-proof: plant `let _v = Vec::<f32>::new();`
        // in push -> RED; drop a resize -> RED.
        // v185 (card t_07b9213f) region retarget: smooth_log joined the
        // per-frame pump with the SAME discipline — its own bounded
        // region now also allows exactly the two warm-reuse resizes
        // (dst + power scratch) and nothing else.
        let src = include_str!("meter.rs");
        let grab = |a: &str, b: &str| -> String {
            let i = src.find(a).expect("anchor a");
            let j = i + src[i..].find(b).expect("anchor b");
            src[i..j].to_string()
        };
        let push = grab("pub fn push(&mut self, data: &[f32]) {", "    /// Refresh");
        for needle in ["vec![", "Vec::new", "to_vec", "resize", "collect"] {
            assert!(
                !push.contains(needle),
                "push must not allocate: found {needle}"
            );
        }
        let res = grab("pub fn resample_log(", "/// v185 (card t_07b9213f): the ONE smoothing");
        for needle in ["vec![", "Vec::new", "to_vec", "collect"] {
            assert!(!res.contains(needle), "resample allocates: {needle}");
        }
        assert_eq!(
            res.matches("resize").count(),
            2,
            "resample_log must keep exactly the two warm-reuse resizes"
        );
        let sm = grab("pub fn smooth_log(", "/// Lock-free");
        for needle in ["vec![", "Vec::new", "to_vec", "collect"] {
            assert!(!sm.contains(needle), "smooth_log allocates: {needle}");
        }
        assert_eq!(
            sm.matches("resize").count(),
            2,
            "smooth_log must keep exactly the two warm-reuse resizes"
        );
        // v276 (card t_b79d33a3): the peak-hold table update joined the
        // per-frame pump with the SAME discipline — the two
        // capacity-keeping resizes (off-clear + first-fill) and nothing
        // else; the max-hold scan is pure f32 compares.
        let pk = grab(
            "pub fn update_pk_hold(&mut self, on: bool) {",
            "    /// Feed a drained",
        );
        for needle in ["vec![", "Vec::new", "to_vec", "collect"] {
            assert!(!pk.contains(needle), "update_pk_hold allocates: {needle}");
        }
        assert_eq!(
            pk.matches("resize").count(),
            2,
            "update_pk_hold must keep exactly the two warm-reuse resizes"
        );
    }

    /// v276 (card t_b79d33a3): the ONE cursor<->cell mapping law —
    /// round-trip through the cell_lo grid (freq -> x -> cell -> freq
    /// within half a cell band AND within 1 % of the true frequency),
    /// the uniform-grid identity at every cell center, the edge clamps,
    /// and monotonicity. Both homes derive from `cell_lo` alone — the
    /// pin fails if a second transform ever creeps in (a linear-axis
    /// mapping misses the band containment at the low/mid/high anchors).
    #[test]
    fn v276_cell_mapping_roundtrip() {
        use crate::meter::{
            spec_cell_freq, spec_cell_of_x, DISPLAY_POINTS, FFT_WINDOW, SPEC_F_MAX, SPEC_F_MIN,
        };
        let n = DISPLAY_POINTS;
        let width = 450.0f32;
        let ln_span = (SPEC_F_MAX / SPEC_F_MIN).ln();
        // The painter's x_of (the decade grid lines) — the ln mapping the
        // bars/splines tile; the round-trip must agree with it.
        let x_want = |f: f32| width * (f / SPEC_F_MIN).ln() / ln_span;
        // Bin-exact 48 kHz tone (342 · 48000/16384) — computed, not a
        // long decimal literal (the clippy float-precision law).
        let f_mid = 342.0 * 48_000.0 / FFT_WINDOW as f32;
        for f in [100.0f32, f_mid, 10_000.0] {
            let cell = spec_cell_of_x(x_want(f), width, n);
            let back = spec_cell_freq(cell, n);
            let lo = Spectrum::cell_lo(SPEC_F_MIN, SPEC_F_MAX, cell, n);
            let hi = Spectrum::cell_lo(SPEC_F_MIN, SPEC_F_MAX, cell + 1, n);
            assert!(
                back > lo && back < hi,
                "cell {cell} center {back} outside its band [{lo}, {hi})"
            );
            assert!(
                (back - f).abs() / f < 0.01,
                "round-trip {f} Hz -> cell {cell} -> {back} Hz drifted >1%"
            );
        }
        // Uniform-grid identity at every cell CENTER (the law the
        // painter's spline grid and the overlay both ride).
        let sw = width / n as f32;
        for i in 0..n {
            assert_eq!(
                spec_cell_of_x((i as f32 + 0.5) * sw, width, n),
                i,
                "cell {i} center x"
            );
        }
        // Edge clamps + degenerate inputs.
        assert_eq!(spec_cell_of_x(-5.0, width, n), 0);
        assert_eq!(spec_cell_of_x(f32::NAN, width, n), 0);
        assert_eq!(spec_cell_of_x(width, width, n), n - 1);
        assert_eq!(spec_cell_of_x(width * 3.0, width, n), n - 1);
        assert_eq!(spec_cell_of_x(10.0, 0.0, n), 0);
        // Monotone across the sweep; the first cell starts at f_min.
        let mut prev = 0.0f32;
        for i in 0..n {
            let f = spec_cell_freq(i, n);
            assert!(f > prev, "cell freq not monotone at {i}");
            prev = f;
        }
        assert!((spec_cell_freq(0, n) - SPEC_F_MIN).abs() / SPEC_F_MIN < 0.01);
    }

    /// v276 (card t_b79d33a3): the peak-hold table law — a loud frame's
    /// reading is KEPT with no decay while the mode is on (the decaying
    /// `disp_pk` ballistics are the contrast), the warm path keeps its
    /// capacity (allocation-flat, the v162 discipline), and off/re-on
    /// clears to a fresh floor.
    #[test]
    fn v276_pk_hold_table_law() {
        let sr = 48_000;
        let mut mm = MasterMeter::new(sr);
        // One full window of a -6 dBFS bin-exact sine (342 · sr/FFT_WINDOW
        // — computed, not a long decimal literal: the clippy precision law).
        let f_tone = 342.0 * sr as f32 / FFT_WINDOW as f32;
        let mut buf: Vec<f32> = Vec::with_capacity(FFT_WINDOW * 2);
        for i in 0..FFT_WINDOW {
            let v = 0.5 * (2.0 * std::f32::consts::PI * f_tone * i as f32 / sr as f32).sin();
            buf.push(v);
            buf.push(v);
        }
        mm.feed(&buf);
        mm.refresh_display(0.0);
        assert_eq!(mm.pk_hold_db.len(), 0, "empty until the first update");
        mm.update_pk_hold(true);
        let loud = mm.pk_hold_db.iter().cloned().fold(f32::MIN, f32::max);
        assert!(loud < -3.0 && loud > -9.0, "sine cell held {loud} dB");
        let cap = mm.pk_hold_db.capacity();
        // Silence: disp_db falls, the hold table does NOT.
        let silent = vec![0.0f32; FFT_WINDOW * 2];
        mm.feed(&silent);
        mm.refresh_display(0.0);
        mm.update_pk_hold(true);
        let quiet = mm.disp_db.iter().cloned().fold(f32::MIN, f32::max);
        let held = mm.pk_hold_db.iter().cloned().fold(f32::MIN, f32::max);
        assert!(quiet < loud - 30.0, "silence dropped the trace to {quiet}");
        assert!(held > loud - 0.5, "the hold kept {held} vs {loud}");
        assert_eq!(mm.pk_hold_db.capacity(), cap, "warm path kept capacity");
        // Off clears to the floor.
        mm.update_pk_hold(false);
        assert!(
            mm.pk_hold_db.iter().all(|&d| d <= -239.0),
            "off cleared the table"
        );
        // Back on: a fresh hold of the current (silent) frame.
        mm.update_pk_hold(true);
        assert!(
            mm.pk_hold_db.iter().all(|&d| d <= -239.0),
            "re-on starts fresh"
        );
    }

    #[test]
    fn meter_ring_wrap_and_overflow_drop() {
        let r = MeterRing::new();
        let cap = r.cap;
        // Wrap: write just under capacity, drain, write again.
        let block = vec![0.5f32; (cap - 10) * 2];
        assert_eq!(r.write(&block), cap - 10);
        let mut out = Vec::new();
        assert_eq!(r.drain(&mut out, usize::MAX), cap - 10);
        assert_eq!(out.len(), (cap - 10) * 2);
        assert!((out[4] - 0.5).abs() < 1e-6);
        assert_eq!(r.write(&block), cap - 10);
        assert_eq!(r.drain(&mut out, 100), 100); // capped read works
        assert_eq!(r.drain(&mut out, usize::MAX), cap - 110);
        // Overflow: a full ring drops the excess and never blocks.
        let big = vec![1.0f32; (cap + 1000) * 2];
        assert_eq!(r.write(&big), cap);
        assert_eq!(r.frames_available(), cap);
        assert_eq!(r.write(&big), 0);
        let mut out = Vec::new();
        assert_eq!(r.drain(&mut out, usize::MAX), cap);
    }

    #[test]
    fn master_meter_feed_tracks_peak_clip_and_lufs() {
        let sr = 48_000;
        let mut m = MasterMeter::new(sr);
        let mut buf = Vec::new();
        write_sine(&mut buf, sr, 1000.0, 1.4, 48_000); // clipping-level loud
        m.feed(&buf);
        assert!(m.clip);
        assert!(m.l_peak > 1.3 && m.r_peak > 1.3);
        assert_eq!(m.frames_fed, 48_000);
        assert!(m.lufs.momentary().expect("m") > -1.5);
        // tick decays ballistics.
        let before = m.l_peak;
        m.tick();
        assert!(m.l_peak < before);
        assert!(m.l_hold > -1.0); // held value near 0 dB
    }

    #[test]
    fn live_path_ring_to_master_meter_reads_calibration() {
        // The exact UI wiring: RT writes interleaved blocks, the frame
        // loop drains and feeds. A 1 kHz sine at -20 dBFS must read
        // I = -20.0 LUFS through the ring (see the calibration pin).
        let sr = 48_000u32;
        let ring = MeterRing::new();
        let mut mm = MasterMeter::new(sr);
        let mut full = Vec::new();
        write_sine(&mut full, sr, 1000.0, 0.1, 3 * 48_000);
        let frames = full.len() / 2;
        let mut i = 0usize;
        while i < frames {
            let n = (frames - i).min(256); // RT callback size
            let blk = &full[i * 2..(i + n) * 2];
            assert_eq!(ring.write(blk), n, "ring keeps up with 256-frame blocks");
            // "UI frame": drain what's there, feed, tick.
            let mut buf = Vec::new();
            let got = ring.drain(&mut buf, 4_800);
            assert!(got > 0);
            mm.feed(&buf);
            mm.tick();
            i += n;
        }
        let integ = mm.lufs.integrated().expect("integrated after 3 s");
        assert!(
            (integ - (-20.0)).abs() < 0.1,
            "live path I = {integ} for -20 dBFS tone"
        );
        assert!(!mm.clip, "quiet tone must not clip");
        assert!((mm.l_hold - (-20.0)).abs() < 1.0, "hold {}", mm.l_hold);
        assert_eq!(mm.frames_fed, frames as u64);
        // Drained ring is empty again (UI never re-feeds stale audio).
        let mut buf = Vec::new();
        assert_eq!(ring.drain(&mut buf, 4_800), 0);
    }

    // ---- v185 (card t_07b9213f): LINE-mode projection smoothing -------
    //
    // "Recorded buffer" fixture: deterministic long-tone material (110 Hz
    // harmonic stack + 5 kHz + 12 kHz tones) with periodic broadband
    // transient hits and a low noise floor, fed at RT block size (480
    // frames) with a refresh EVERY block — the same pump shape the live UI
    // uses (ui.rs drains the MeterRing and calls refresh_display(2.5)).
    // Deterministic LCG noise (dsp-audio-probe convention), CI-portable
    // (no sample files, no HOME access).

    fn v185_lcg(s: &mut u32) -> f32 {
        *s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        ((*s >> 8) as f32 / 8_388_608.0) - 1.0
    }

    fn v185_pump_recorded_material(seconds: f32) -> MasterMeter {
        let sr = 48_000u32;
        let mut mm = MasterMeter::new(sr);
        let total = (seconds * sr as f32) as usize;
        let mut seed = 0xC0FFEEu32;
        let mut f0 = 0usize;
        while f0 < total {
            let n = 480usize.min(total - f0);
            let mut blk: Vec<f32> = Vec::with_capacity(n * 2);
            for i in 0..n {
                let t = (f0 + i) as f32 / sr as f32;
                let mut v = 0.0f32;
                for h in 1..=24 {
                    v += (2.0 * std::f32::consts::PI * 110.0 * h as f32 * t).sin() / h as f32;
                }
                v *= 0.14;
                v += 0.05 * (2.0 * std::f32::consts::PI * 5_000.0 * t).sin();
                v += 0.012 * (2.0 * std::f32::consts::PI * 12_000.0 * t).sin();
                if (f0 + i) % 4_800 < 120 {
                    v += 0.35 * v185_lcg(&mut seed);
                }
                v += 0.001 * v185_lcg(&mut seed);
                blk.push(v);
                blk.push(v);
            }
            mm.feed(&blk);
            mm.refresh_display(2.5);
            f0 += n;
        }
        mm
    }

    fn v185_adjacent_max(v: &[f32]) -> f32 {
        v.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0f32, f32::max)
    }

    fn v185_peak(v: &[f32]) -> (f32, usize) {
        let mut p = (f32::MIN, 0usize);
        for (i, &x) in v.iter().enumerate() {
            if x > p.0 {
                p = (x, i);
            }
        }
        p
    }

    /// R2: smoothness BEYOND v163's curvature pin, over recorded material
    /// (the long-tone + transient + noise fixture above, pumped at RT
    /// block rate). The complaint is SPIKINESS — slope reversals at the
    /// pixel scale — so the laws are: (a) max inter-point step on the
    /// LINE vector bounded and a clear fraction below the raw projection
    /// (which stays raw: the fixture reproduces the user complaint in
    /// data), (b) SIGN-REVERSAL COUNT (spike/teeth density, the metric
    /// the eye reads as "spiky, square") collapses, (c) peaks stay
    /// VISIBLE (the loudest band within a few dB of raw), (d) the
    /// smoothed peak-hold can never cross under the smoothed trace.
    #[test]
    fn v185_line_projection_smooth_on_recorded_material() {
        let mm = v185_pump_recorded_material(2.0);
        assert_eq!(mm.disp_db.len(), DISPLAY_POINTS);
        assert_eq!(mm.line_db.len(), DISPLAY_POINTS);
        let raw_dist = v185_adjacent_max(&mm.disp_db);
        let line_dist = v185_adjacent_max(&mm.line_db);
        // (a) The complaint, in data: raw max-hold projection IS spiky.
        assert!(raw_dist > 20.0, "raw projection must stay raw: {raw_dist}");
        // Bounded step + at least 1.5x better than raw (the worst
        // residual steps are GENUINE feature transitions - harmonic
        // skirts; the visual proof is the evidence render, and the
        // spike law (b) carries the real weight).
        assert!(line_dist <= 18.0, "LINE max inter-point step {line_dist} dB");
        assert!(raw_dist / line_dist > 1.5, "LINE must be smoother than raw: {line_dist} vs {raw_dist}");
        // (b) Spike count: sign reversals of >=3 dB steps. Measured on
        // this fixture: RAW 89, LINE 1 (1/12-octave power kernel).
        let revs = |v: &[f32], thr: f32| -> usize {
            (2..v.len())
                .filter(|&i| {
                    let d0 = v[i - 1] - v[i - 2];
                    let d1 = v[i] - v[i - 1];
                    d0.abs() > thr && d1.abs() > thr && d0.signum() != d1.signum()
                })
                .count()
        };
        let raw_rev = revs(&mm.disp_db, 3.0);
        let line_rev = revs(&mm.line_db, 3.0);
        assert!(raw_rev >= 40, "fixture must be visibly spiky raw: {raw_rev} reversals");
        assert!(line_rev <= 5, "LINE must be spike-free: {line_rev} reversals >=3dB");
        // (c) Attack/peaks still VISIBLE.
        let (rp, _) = v185_peak(&mm.disp_db);
        let (lp, _) = v185_peak(&mm.line_db);
        assert!(lp > rp - 8.0, "LINE peak {lp} vs raw peak {rp} — content erased?");
        // (d) Monotone kernel: smoothed peak-hold never crosses under
        // the smoothed trace.
        for (a, b) in mm.line_pk.iter().copied().zip(mm.line_db.iter().copied()) {
            assert!(a >= b - 0.01, "line_pk {a} crossed under line_db {b}");
        }
    }

    /// R3: the kernel is SPATIAL and STATELESS — zero temporal lag of
    /// its own. Silence stays silence (no kernel-generated lift); a
    /// broadband click, drifting from the Hann-tapered buffer edge to
    /// the window centre (the analyzer's pre-existing v39 display
    /// latency, unchanged by v185), lights the LINE trace within a
    /// bounded pump — and two refreshes over the SAME window contents
    /// must produce a BIT-IDENTICAL vector (an IIR/one-pole across
    /// frames would fail here, and would smear the attack).
    #[test]
    fn v185_line_instant_attack_no_temporal_lag() {
        let sr = 48_000u32;
        let mut mm = MasterMeter::new(sr);
        let mut silence: Vec<f32> = Vec::with_capacity(480 * 2 * 40);
        for _ in 0..480 * 40 {
            silence.push(0.0);
            silence.push(0.0);
        }
        for w in silence.chunks(480 * 2) {
            mm.feed(w);
            mm.refresh_display(2.5);
        }
        assert!(
            mm.line_db.iter().all(|&x| x < -150.0),
            "pure silence must ride the floor, got peak {:?}",
            v185_peak(&mm.line_db)
        );
        // One broadband click block (~5 ms of noise at 0.5 -> bin-level
        // ~-57 dBFS after the 120->16384-sample window dilution; the
        // law is the JUMP off the -240 floor, not the absolute level).
        let mut seed = 12345u32;
        let mut click: Vec<f32> = Vec::with_capacity(480 * 2);
        for i in 0..480 {
            let v = if i < 240 { 0.5 * v185_lcg(&mut seed) } else { 0.0 };
            click.push(v);
            click.push(v);
        }
        mm.feed(&click);
        mm.refresh_display(2.5);
        // Pump 10 more quiet blocks: the click reaches the Hann window's
        // flat centre region. The LINE trace must be AT the raw level
        // (within kernel spread) - no lag beyond the analyzer's own
        // window ramp, which predates v185.
        for w in silence.chunks(480 * 2).take(10) {
            mm.feed(w);
            mm.refresh_display(2.5);
        }
        let (lp, _) = v185_peak(&mm.line_db);
        let (rp, _) = v185_peak(&mm.disp_db);
        assert!(lp > -65.0, "click not visible after window ramp: {lp}");
        assert!(lp > rp - 20.0, "smoothed click peak {lp} vs raw {rp}");
        // STATELESS law: same window contents -> identical vector, bit
        // for bit (kills the cross-frame-smoother class for good).
        let prev = mm.line_db.clone();
        mm.refresh_display(0.0);
        assert_eq!(prev, mm.line_db, "kernel must be stateless across refreshes");
    }

    /// Kernel laws (single home `Spectrum::smooth_log`): a constant field
    /// is a fixed point; a lone spike smears SYMMETRICALLY and its centre
    /// keeps the full windowed power (a single-cell peak at weight 14/196
    /// is the theoretical dilution, not an erasure); the floor field
    /// stays at the floor (power averaging adds nothing from silence).
    #[test]
    fn v185_smooth_kernel_constant_field_and_symmetry() {
        let mut s = Spectrum::new(48_000);
        let mut out: Vec<f32> = Vec::new();
        let flat: Vec<f32> = vec![-63.5; DISPLAY_POINTS];
        s.smooth_log(&flat, &mut out);
        for &x in &out {
            assert!((x + 63.5).abs() < 1e-3, "constant field is a fixed point: {x}");
        }
        let floor: Vec<f32> = vec![-240.0; DISPLAY_POINTS];
        s.smooth_log(&floor, &mut out);
        for &x in &out {
            assert!((x + 240.0).abs() < 1e-2, "silence stays silence: {x}");
        }
        let mut spike = vec![-240.0f32; DISPLAY_POINTS];
        spike[512] = -10.0;
        s.smooth_log(&spike, &mut out);
        assert_eq!(out.len(), DISPLAY_POINTS);
        // Power-domain mean of a single weighted cell: the window sums
        // 14/196 of the spike's power -> exactly -10 + 10*log10(14/196).
        let centre = -10.0 + 10.0 * (14.0f32 / 196.0).log10();
        assert!((out[512] - centre).abs() < 0.05, "centre spread {centre} vs {}", out[512]);
        for k in 1..64 {
            let (a, b) = (out[512 - k], out[512 + k]);
            assert!((a - b).abs() < 1e-4, "asymmetric spread at k={k}: {a} vs {b}");
        }
        for k in [64usize, 200] {
            assert!(out[512 - k] < centre - 20.0, "tail at k={k} too high: {}", out[512 - k]);
        }
    }

    /// R4: POINTS data untouched — `disp_db`/`disp_pk` stay BIT-IDENTICAL
    /// to a direct `resample_log` projection of the same analyzer state
    /// (the LINE smoothing must never leak into the shared raw vectors).
    #[test]
    fn v185_disp_vectors_unchanged_by_smoothing() {
        let mm = v185_pump_recorded_material(1.0);
        let mut raw_db: Vec<f32> = Vec::new();
        let mut raw_pk: Vec<f32> = Vec::new();
        mm.spectrum.resample_log(DISPLAY_POINTS, SPEC_F_MIN, SPEC_F_MAX, &mut raw_db, &mut raw_pk);
        assert_eq!(raw_db, mm.disp_db, "disp_db must equal the direct projection");
        assert_eq!(raw_pk, mm.disp_pk, "disp_pk must equal the direct projection");
        // And it is measurably NOT the smoothed vector (POINTS keeps the
        // raw spiky look by contract).
        assert_ne!(raw_db, mm.line_db);
    }

    // ---- v231 (card t_8a204a76): bounded history + incremental I/LRA --
    //
    // The rewrite swaps the session-long `windows` Vec (and per-call
    // filter/collect/sort) for a fixed window ring + incrementally
    // maintained sorted accumulators. The pins below pin EQUIVALENCE
    // against the old algorithm, re-embedded verbatim as RefMeter —
    // if the incremental path ever drifts from EBU R128 semantics,
    // these go red with the exact numbers.

    /// The pre-v231 LufsMeter algorithm (whole-session Vec of window
    /// powers, filter+collect gating, per-call ST rebuild + sort),
    /// kept as the equivalence oracle. DO NOT "modernize" it.
    struct RefMeter {
        s1: [Biquad; 2],
        s2: [Biquad; 2],
        spd: usize,
        sum: f64,
        cnt: usize,
        windows: Vec<f64>,
    }
    impl RefMeter {
        fn new(sr: u32) -> Self {
            let sr = sr.max(1) as f32;
            Self {
                s1: [k_stage1(sr), k_stage1(sr)],
                s2: [k_stage2(sr), k_stage2(sr)],
                spd: ((sr as f64 * 0.1).round() as usize).max(1),
                sum: 0.0,
                cnt: 0,
                windows: Vec::new(),
            }
        }
        fn push_stereo(&mut self, data: &[f32]) {
            for pair in data.as_chunks::<2>().0 {
                let (l, r) = (pair[0], pair[1]);
                let l = if l.is_finite() { l } else { 0.0 };
                let r = if r.is_finite() { r } else { 0.0 };
                let zl = self.s2[0].run(self.s1[0].run(l));
                let zr = self.s2[1].run(self.s1[1].run(r));
                self.sum += (zl * zl + zr * zr) as f64;
                self.cnt += 1;
                if self.cnt == self.spd {
                    self.windows.push(self.sum / self.spd as f64);
                    self.sum = 0.0;
                    self.cnt = 0;
                }
            }
        }
        fn mean(&self, n: usize) -> Option<f64> {
            if self.windows.len() < n || n == 0 {
                return None;
            }
            let tail = &self.windows[self.windows.len() - n..];
            Some(tail.iter().sum::<f64>() / n as f64)
        }
        fn momentary(&self) -> Option<f64> {
            self.mean(4).map(loudness_lufs)
        }
        fn short_term(&self) -> Option<f64> {
            self.mean(30).map(loudness_lufs)
        }
        fn integrated(&self) -> Option<f64> {
            if self.windows.len() < 4 {
                return None;
            }
            let abs_gate = power_at_lufs(-70.0);
            let blocks: Vec<f64> = self
                .windows
                .windows(4)
                .map(|w| 0.25 * w.iter().sum::<f64>())
                .filter(|p| *p > abs_gate)
                .collect();
            if blocks.is_empty() {
                return None;
            }
            let abs_mean = blocks.iter().sum::<f64>() / blocks.len() as f64;
            let rel_gate = power_at_lufs(loudness_lufs(abs_mean) - 10.0);
            let (mut sum, mut n) = (0.0f64, 0usize);
            for p in blocks {
                if p > rel_gate {
                    sum += p;
                    n += 1;
                }
            }
            if n == 0 {
                return None;
            }
            Some(loudness_lufs(sum / n as f64))
        }
        fn lra(&self) -> Option<f64> {
            if self.windows.len() < 31 {
                return None;
            }
            let floor = power_at_lufs(-70.0);
            let mut sts: Vec<f64> = Vec::with_capacity(self.windows.len() - 29);
            let mut run: f64 = self.windows[..30].iter().sum();
            sts.push(run / 30.0);
            for i in 30..self.windows.len() {
                run += self.windows[i] - self.windows[i - 30];
                sts.push(run / 30.0);
            }
            sts.retain(|p| *p > floor);
            if sts.len() < 2 {
                return None;
            }
            sts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let pct = |q: f64| -> f64 {
                let f = q * (sts.len() - 1) as f64;
                let i = f as usize;
                if i + 1 < sts.len() {
                    sts[i] + (f - i as f64) * (sts[i + 1] - sts[i])
                } else {
                    sts[i]
                }
            };
            let (p10, p95) = (pct(0.10), pct(0.95));
            Some((loudness_lufs(p95) - loudness_lufs(p10)).max(0.0))
        }
        /// The gated ST series the old lra() builds (incremental run).
        fn st_series(&self) -> Vec<f64> {
            if self.windows.len() < 31 {
                return Vec::new();
            }
            let floor = power_at_lufs(-70.0);
            let mut sts: Vec<f64> = Vec::with_capacity(self.windows.len() - 29);
            let mut run: f64 = self.windows[..30].iter().sum();
            sts.push(run / 30.0);
            for i in 30..self.windows.len() {
                run += self.windows[i] - self.windows[i - 30];
                sts.push(run / 30.0);
            }
            sts.retain(|p| *p > floor);
            sts
        }
    }

    /// Percentile helper matching the spec's linear-interpolated form.
    fn v231_pct(sorted: &[f64], q: f64) -> f64 {
        let f = q * (sorted.len() - 1) as f64;
        let i = f as usize;
        if i + 1 < sorted.len() {
            sorted[i] + (f - i as f64) * (sorted[i + 1] - sorted[i])
        } else {
            sorted[i]
        }
    }

    #[test]
    fn v231_mixed_material_matches_r128_reference() {
        // R7 pin 1: 60 s of deterministic material — loud, quiet (above
        // the absolute gate but BELOW the relative gate, straddling both
        // boundaries), silence (gated away), fast alternation and LCG
        // noise — fed to the meter and the old-algorithm oracle segment
        // by segment; every query must agree at every checkpoint.
        let sr = 48_000u32;
        let seg: Vec<Vec<f32>> = {
            let mut v: Vec<Vec<f32>> = Vec::new();
            let mut buf = Vec::new();
            write_sine(&mut buf, sr, 1000.0, 0.1, 8 * 48_000); // −20
            v.push(buf.clone());
            write_sine(&mut buf, sr, 1000.0, 0.006_3, 6 * 48_000); // −44 (abs-pass, rel-fail)
            v.push(buf.clone());
            v.push(vec![0.0f32; 4 * 48_000 * 2]); // silence
            write_sine(&mut buf, sr, 1000.0, 0.126, 10 * 48_000); // −18
            v.push(buf.clone());
            v.push(vec![0.0f32; 5 * 48_000 * 2]); // silence
            // 12 s alternating 500 ms −20 / −38: drives LRA percentiles
            // into the interpolated middle.
            let mut alt = Vec::with_capacity(12 * 48_000 * 2);
            for blk in 0..24 {
                let amp = if blk % 2 == 0 { 0.1 } else { 0.0126 };
                write_sine(&mut buf, sr, 1000.0, amp, 24_000);
                alt.append(&mut buf.clone());
            }
            v.push(alt);
            // 12 s deterministic noise (v185 LCG convention).
            let mut noise = Vec::with_capacity(12 * 48_000 * 2);
            let mut seed = 0xC0FFEEu32;
            for _ in 0..12 * 48_000 {
                let n = v185_lcg(&mut seed) * 0.3;
                noise.push(n);
                noise.push(n);
            }
            v.push(noise);
            v
        };
        let mut m = LufsMeter::new(sr);
        let mut r = RefMeter::new(sr);
        let mut seen_lra = false;
        for (k, part) in seg.iter().enumerate() {
            r.push_stereo(part);
            m.push_stereo(part);
            // Momentary/short-term: identical chronological folds of
            // identical window values — expect bit-level agreement.
            for (a, b, what) in [
                (m.momentary(), r.momentary(), "momentary"),
                (m.short_term(), r.short_term(), "short-term"),
            ] {
                assert_eq!(a.is_some(), b.is_some(), "{what} presence, seg {k}");
                if let (Some(x), Some(y)) = (a, b) {
                    // x == y short-circuits equal ±inf (pure-silence
                    // segments read -inf on both sides; a subtraction
                    // would be NaN).
                    assert!(x == y || (x - y).abs() < 1e-9, "{what} {x} vs {y}, seg {k}");
                }
            }
            let (i_new, i_ref) = (m.integrated(), r.integrated());
            assert_eq!(i_new.is_some(), i_ref.is_some(), "integrated presence, seg {k}");
            if let (Some(x), Some(y)) = (i_new, i_ref) {
                assert!(x == y || (x - y).abs() < 1e-6, "integrated {x} vs {y}, seg {k}");
            }
            let (l_new, l_ref) = (m.lra(), r.lra());
            assert_eq!(l_new.is_some(), l_ref.is_some(), "lra presence, seg {k}");
            if let (Some(x), Some(y)) = (l_new, l_ref) {
                assert!(x == y || (x - y).abs() < 1e-6, "lra {x} vs {y}, seg {k}");
                seen_lra = true;
            }
        }
        // The material must actually exercise LRA (non-vacuous pin).
        assert!(seen_lra, "no segment produced an LRA reading");
        let lra = m.lra().expect("final lra");
        assert!(lra > 1.0, "varied material should show multi-LU range, got {lra}");
    }

    #[test]
    fn v231_silence_grows_no_accumulators() {
        // R7 pin 2: a long silent run — the OLD windows Vec grew 80 B/s
        // through pure silence; every v231 accumulator must stay EMPTY
        // and the ring must sit at its cap (fixed memory).
        let mut m = LufsMeter::new(48_000);
        let silence = vec![0.0f32; 48_000 * 2];
        for _ in 0..60 {
            m.push_stereo(&silence);
        }
        assert_eq!(m.windows_done(), WINDOW_RING, "ring saturates, never grows");
        assert!(m.blocks_sorted.is_empty() && m.abs_n == 0 && m.abs_sum == 0.0);
        assert!(m.st_sorted.is_empty() && m.st_fifo.is_empty());
        assert!(m.integrated().is_none());
        assert!(m.lra().is_none());
    }

    #[test]
    fn v231_lra_eviction_keeps_exact_capped_tail() {
        // R7 pin 3: with a test-shrunk LRA cap (500), a 1500-window
        // two-tone feed must (a) hold exactly the LAST cap gated ST
        // samples — LRA == reference percentiles of the reference
        // series' tail — (b) keep integrated over the WHOLE session
        // (blocks are never windowed) and (c) saturate the window ring.
        const CAP: usize = 500;
        let sr = 48_000u32;
        let mut m = LufsMeter::new(sr).with_lra_cap(CAP);
        let mut r = RefMeter::new(sr);
        let mut loud = Vec::new();
        write_sine(&mut loud, sr, 1000.0, 0.1, 4_800); // −20 dBFS
        let mut quiet = Vec::new();
        write_sine(&mut quiet, sr, 1000.0, 0.004, 4_800); // ≈ −48 dBFS
        // NON-STATIONARY by design (an early S5-class miss: steady
        // duty-cycled material has identical head/tail LRA, so a frozen
        // first-cap eviction window slips through): windows 0..750 all
        // loud (head LRA ≈ 0), then 60-window loud/quiet runs — longer
        // than the 30-window ST span, so tail ST samples actually reach
        // both plateaus (tail LRA ≈ 25 LU). Only a CORRECT sliding
        // window produces that; a wrong-end eviction returns ≈0.
        for i in 0..1500 {
            let is_loud = i < 750 || (i / 60) % 2 == 0;
            let blk = if is_loud { &loud } else { &quiet };
            m.push_stereo(blk);
            r.push_stereo(blk);
        }
        assert_eq!(m.windows_done(), WINDOW_RING, "ring bounded");
        assert_eq!(m.st_sorted.len(), CAP, "ST series capped");
        assert_eq!(m.st_fifo.len(), CAP);
        assert!(
            m.blocks_sorted.len() > CAP,
            "integrated blocks are whole-session (program semantics), got {}",
            m.blocks_sorted.len()
        );
        // Reference: old gated ST series, keep the last CAP, percentiles.
        let ref_sts = r.st_series();
        assert!(ref_sts.len() > CAP);
        let mut tail: Vec<f64> = ref_sts[ref_sts.len() - CAP..].to_vec();
        tail.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let want = (loudness_lufs(v231_pct(&tail, 0.95)) - loudness_lufs(v231_pct(&tail, 0.10))).max(0.0);
        assert!(want > 5.0, "tail material must swing multi-LU or this pin is vacuous: {want}");
        let got = m.lra().expect("capped lra");
        assert!((got - want).abs() < 1e-5, "evicted-window LRA {got} vs {want}");
        // Integrated still sees ALL 1500 windows (the old oracle does):
        let i_new = m.integrated().expect("capped integrated");
        let i_ref = r.integrated().expect("reference integrated");
        assert!((i_new - i_ref).abs() < 1e-6, "I after eviction {i_new} vs {i_ref}");
    }

    #[test]
    fn v231_reset_clears_every_accumulator() {
        // R7 pin 4: the ring no longer holds the session, so a reset
        // that only zeroed the old Vec would leak history through the
        // accumulators. Field-level assert, then re-accumulate clean.
        let sr = 48_000;
        let mut m = LufsMeter::new(sr);
        let mut buf = Vec::new();
        write_sine(&mut buf, sr, 1000.0, 0.1, 5 * 48_000); // 50 windows
        m.push_stereo(&buf);
        assert_eq!(m.windows_done(), 50);
        assert!(!m.blocks_sorted.is_empty(), "pre-reset blocks");
        assert_eq!(m.st_sorted.len(), 21, "pre-reset ST series (windows 30..50)");
        assert!(m.abs_n > 0 && m.abs_sum > 0.0);
        m.reset_integrated();
        assert!(m.blocks_sorted.is_empty(), "reset leaked gating blocks");
        assert!(m.st_sorted.is_empty() && m.st_fifo.is_empty(), "reset leaked ST series");
        assert_eq!(m.abs_n, 0);
        assert_eq!(m.abs_sum, 0.0);
        assert_eq!(m.windows_done(), 0);
        assert!(m.momentary().is_none() && m.short_term().is_none());
        assert!(m.integrated().is_none() && m.lra().is_none());
        // Post-reset re-accumulation is uncontaminated by old history.
        write_sine(&mut buf, sr, 1000.0, 0.1, 3 * 48_000);
        m.push_stereo(&buf);
        let i = m.integrated().expect("post-reset integrated");
        assert!((i + 20.0).abs() < 0.05, "post-reset I {i}");
    }

    /// v249 (card t_0ebc1af5): `feed_peak` is the always-on cheap half —
    /// it must scan peaks/clip and bump telemetry but touch neither the
    /// LUFS history nor the spectrum window; only the full `feed` may
    /// lift the projection.
    #[test]
    fn v249_feed_peak_scans_without_lufs_or_spectrum() {
        let mut m = MasterMeter::new(48_000);
        // A 1 kHz tone over MORE than the FFT window (16384 samples):
        // `Spectrum::refresh` no-ops until the circular window is FULL,
        // so a short burst would floor BOTH twins at -240 (and a DC block
        // lands below the display grid's first octave band — both dead
        // contrasts, found while writing this pin).
        const FRAMES: usize = 20_000;
        let mut buf: Vec<f32> = Vec::with_capacity(2 * FRAMES);
        for i in 0..FRAMES {
            let s = 0.5f32 * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 48_000.0).sin();
            buf.push(s);
            buf.push(s);
        }
        m.feed_peak(&buf);
        assert!(m.l_peak > 0.4, "peak scanned");
        assert_eq!(m.frames_fed, FRAMES as u64, "telemetry grows");
        assert!(m.lufs.integrated().is_none(), "no LUFS accumulation");
        assert!(
            m.disp_db.is_empty() && m.line_db.is_empty(),
            "feed_peak must not project"
        );
        // The spectrum window stays untouched: a full-feed twin with the
        // same samples projects strictly hotter.
        let mut m2 = MasterMeter::new(48_000);
        m2.feed(&buf);
        m2.refresh_display(0.0);
        m.refresh_display(0.0);
        let quiet = m.disp_db.iter().fold(f32::MIN, |a, &b| a.max(b));
        let loud = m2.disp_db.iter().fold(f32::MIN, |a, &b| a.max(b));
        assert!(
            loud > quiet + 1.0,
            "full feed must lift the spectrum projection (loud {loud} vs quiet {quiet})"
        );
    }
}
