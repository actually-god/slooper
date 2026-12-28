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
    #[allow(dead_code)] // meter-pin ring readback only (v345: was pub)
    fn windows_done(&self) -> usize {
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

/// v278 (card t_bf67b2af): the CAPTURE buffer depth — the deepest analysis
/// band's window length (also the circular mono-buffer length; the v131
/// rate pins read it). Was 16384 (v162) under the single-linear-FFT law;
/// v278 replaced that law with a VARIABLE-RESOLUTION band bank (see
/// [`SpecBand`] / [`Spectrum::refresh`]), and v326 (card t_3538b47b)
/// capped the deep band at 32768: the deep band runs 32768 windows
/// (1.465 Hz bins @48 kHz, 2x the retired 2.93 Hz law's fineness) while
/// each higher band uses the smallest window that still resolves the
/// display grid inside it. 32768 samples ≈ 0.68 s @ 48 kHz for the
/// deepest band — the top bands stay at 10–40 ms windows (temporal
/// response tracks content, the log-domain property the single-FFT
/// designs cannot give). Measured capture cost recorded on
/// [`Spectrum::new`].
pub const FFT_WINDOW: usize = SPEC_WINDOW_CAP;
/// v278: the DEEP-band window cap. A band whose cell-matched window
/// (`sr / (f_lo · cell-width)`) exceeds this is capped — the residual
/// nearest-bin duplication lives below `cap_bin_spacing / cell_factor`
/// (≈230 Hz @48 kHz).
///
/// v326 (card t_3538b47b) LOWERED this 65536 -> 32768: the user's "lower
/// frequencies are polled slower than higher frequencies" report measured
/// the deep band's -3 dB burst rise at 0.83 s (50 frames @60 fps) against
/// 0.18-0.22 s for the highs — the 1.365 s window was the cause (v294
/// fixed the jitter half and documented this slowness as a physical
/// limit). Halving the cap halves the deep-band integration: rise
/// 0.83 -> 0.48 s, cold-start warm-up 1.35 -> 0.67 s, settled response
/// uniform (low:high ratio 2.6x at -3 dB, 1.2x at settle), and refresh
/// gets CHEAPER (one 32768 FFT replaces the merged 65536+32768 pair).
/// Rejected alternatives, all measured in the card's probe logs: cap
/// 16384 — uniform rise (1.5x) but the plateau floor climbs 115 -> 461 Hz
/// (41% of the display width becomes nearest-bin staircase: the retired
/// 16384 law's duplication region, where the user's old "grouped bars"
/// complaint lived), the 60/68 Hz two-tone dip margin erodes 73 -> 10 dB,
/// equal-cell pairs 95 -> 283, and v294's tau law breaks; a dual-window
/// deep band (fast-attack channel beside the long resolution window) —
/// the only design that wins BOTH axes, recorded as the follow-up
/// candidate if the user still perceives sluggishness. v278's rationale +
/// measured alternatives (single deeper FFT, unmerged per-octave bank,
/// 131072 taper) are recorded in the v278 PR.
pub const SPEC_WINDOW_CAP: usize = 32768;
/// v326 (card t_3538b47b): the jitter-cancellation EMA for bands whose
/// Hann-equivalent window (n/2 samples) already exceeds
/// [`SPEC_INTEGRATION_S`]. v294 gave such bands NOTHING (raw single-window
/// periodogram) — acceptable while the only over-target band was the
/// 65536 deep band (frame-to-frame jitter 0.26-0.35 dB). At the v326 cap
/// the raw deep-band jitter scales with the per-frame slide fraction
/// (hop/window): 0.52-0.97 dB/frame, spread 6.6x — breaking v294's
/// uniformity contract (mx < 1.0 dB/frame, spread < 5x; the lows would
/// visibly shimmer). The small power-domain EMA restores uniformity;
/// K = 0.08 s chosen from measured {0.08, 0.12, 0.16} (jitter mx
/// 0.41/0.32/0.25 dB, spread 2.8/2.2/1.7x, deep-band -3 dB rise 29/31/33
/// frames): the smallest K keeps the rise gain maximal and leaves the
/// strongest peak-hold silence residual for the v276 pin.
pub const SPEC_JITTER_TAU_S: f32 = 0.08;
/// v294 (card t_6975b887): the COMMON temporal-integration target, in
/// seconds. Every capture band is brought to (about) this equivalent
/// integration time: a band whose window is shorter than it gets a
/// power-domain exponential average on the AUDIO clock
/// ([`SpecBand::tau`]) that tops it up; a band whose window is already
/// longer gets the [`SPEC_JITTER_TAU_S`] jitter-cancellation EMA (v326 —
/// v294 gave it none, while the over-target band's raw jitter was still
/// inside the uniformity contract). Before v294 each band published its
/// raw single-window periodogram, so the 10 ms top bands drew an
/// independent chi-squared sample every 60 fps frame ("almost jittery")
/// while the 1.4 s deep band moved ~1 % per frame ("very sluggish").
pub const SPEC_INTEGRATION_S: f32 = 0.25;
/// v162: number of points in the equal-per-octave DISPLAY resample
/// (see [`Spectrum::resample_log`]). The point count does not depend on
/// width and spacing is uniform at every frequency. NOT larger than every
/// panel: above 3072 pt (4K / ultrawide) the POINTS bar count would
/// exceed it, so [`spec_bar_geometry`] (v510) caps the bars here and
/// widens their pitch instead.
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
/// `n_bars = clamp(floor(width / SPEC_BAR_PITCH_PX), 1, DISPLAY_POINTS)`,
/// `pitch = width / n_bars` (∈ [pitch_px, pitch_px·(1 + 1/n_bars)) up to
/// 3072 pt; `width / 1024` beyond — v510), so the bars tile the panel
/// EXACTLY, every bar is the same width and owns at least one cell.
pub fn spec_bar_geometry(width: f32) -> (usize, f32) {
    // v510 (card t_fe7afbbb): the bar count is CAPPED at the display grid.
    // Past `DISPLAY_POINTS * SPEC_BAR_PITCH_PX` = 3072 pt the uncapped law
    // yields more bars than cells, so `spec_bar_first_cell` returns EMPTY
    // bars and the painters (which clamped to npts) left the right 20-44 %
    // of a 4K/ultrawide panel unpainted. Capping HERE (the one geometry
    // home) widens the pitch to `width / DISPLAY_POINTS` instead: every
    // bar owns >= 1 cell, bars still tile the panel exactly and stay
    // equal-width; widths <= 3072 are identical to the v274 law.
    let n = ((width / SPEC_BAR_PITCH_PX).floor() as usize).clamp(1, DISPLAY_POINTS);
    (n, width / n as f32)
}

/// v274: display cell → bar index (cell CENTER in bar), in EXACT
/// integer math — `floor((2c+1)·n_bars / (2·n_cells))`. Contiguous,
/// monotone, every cell mapped; no float drift at grid boundaries.
#[cfg(test)] // v590: the painters only need the inverse (`spec_bar_first_cell`); this forward map is the pins' reference law
pub fn spec_bar_of_cell(c: usize, n_cells: usize, n_bars: usize) -> usize {
    let n = (2 * c as i64 + 1) * n_bars as i64 / (2 * n_cells as i64);
    n as usize
}

/// v274: the FIRST display cell of bar `j` — the exact inverse of
/// `spec_bar_of_cell` (test-only reference map): `ceil((2j·n_cells − n_bars) / (2·n_bars))`,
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

/// v278 (card t_bf67b2af): ONE variable-resolution analysis band. The
/// capture law is a BANK of these: octave bands spanning the display grid,
/// each with the smallest power-of-two window whose bin spacing resolves
/// the display cells inside it (bin spacing == the cell width at the band's
/// low edge — a cell-matched band has ≥1 independent bin per cell), capped
/// at [`SPEC_WINDOW_CAP`]; adjacent bands that end up with the SAME window
/// are MERGED (two same-size FFTs of the same signal compute the identical
/// bins — merging is lossless and measured ~2.2x cheaper than the unmerged
/// per-octave bank). This is the functional capture change the v274
/// display-only change could not deliver: more independent samples per
/// Hertz at low frequencies, per band — not one linear FFT resampled.
pub struct SpecBand {
    /// Window length (power of two).
    pub n: usize,
    /// Band edges in Hz: [f_lo, f_hi).
    pub f_lo: f32,
    pub f_hi: f32,
    /// Usable bin range [bin_lo, bin_hi) of this band's FFT (bin_lo >= 1:
    /// DC is never displayed; bin_hi <= n/2: bins past Nyquist don't exist).
    pub bin_lo: usize,
    pub bin_hi: usize,
    /// Bin spacing in Hz (sr / n) — frozen at construction (v131 rate law).
    pub bin_hz: f32,
    /// Bin magnitudes in dB for [bin_lo, bin_hi), and decaying peak holds.
    pub db: Vec<f32>,
    pub peak_db: Vec<f32>,
    /// v294: time-integrated bin POWER (linear, |X|^2 normalised) — the
    /// state the dB table is derived from.
    pwr: Vec<f32>,
    /// v294: integration time constant in seconds. A band whose window
    /// is shorter than [`SPEC_INTEGRATION_S`] is topped up to the common
    /// target; a band whose window already exceeds it gets the
    /// [`SPEC_JITTER_TAU_S`] jitter-cancellation EMA (v326 — pre-v326
    /// such bands carried 0 = the raw window).
    pub tau: f32,
    /// v294: `pwr` holds a first measurement (cold start adopts the
    /// first window outright instead of averaging from silence).
    primed: bool,
    hann: Vec<f32>,
    win_gain: f32,
    wcos: Vec<f32>,
    wsin: Vec<f32>,
    rev: Vec<u32>,
    re: Vec<f32>,
    im: Vec<f32>,
}

impl SpecBand {
    fn new(n: usize, f_lo: f32, f_hi: f32, sr: f32) -> Self {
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
        // Usable bin slice for this band's frequency range, clamped so the
        // slice is never empty and never past Nyquist at ANY rate (measured
        // 2026-12-14: Spectrum::new + 100 pushes + resample_log at 1 / 8 /
        // 40 / 61 / 62 / 100 / 4000 / 8000 / 22050 / 44100 / 96000 / 384000
        // Hz all construct and stay finite over 1024 cells; pinned by
        // v480_spectrum_survives_degenerate_rates).
        let bin_lo = ((f_lo * n as f32 / sr).ceil() as usize).clamp(1, n / 2 - 1);
        let bin_hi = ((f_hi * n as f32 / sr).floor() as usize + 1).clamp(bin_lo + 1, n / 2);
        let slice = bin_hi - bin_lo;
        // v326 integration law: under-target bands top up to the common
        // target (v294); over-target bands get the small jitter-
        // cancellation EMA — a raw single-window periodogram's frame-to-
        // frame jitter scales with the per-frame slide fraction
        // (hop/window), which at the 32768 cap would shimmer the lows
        // (see [`SPEC_JITTER_TAU_S`]).
        let window_eq = 0.5 * n as f32 / sr;
        let tau = if window_eq <= SPEC_INTEGRATION_S {
            SPEC_INTEGRATION_S - window_eq
        } else {
            SPEC_JITTER_TAU_S
        };
        Self {
            n,
            f_lo,
            f_hi,
            bin_lo,
            bin_hi,
            bin_hz: sr / n as f32,
            db: vec![-240.0; slice],
            peak_db: vec![-240.0; slice],
            pwr: vec![0.0; slice],
            // v326: computed above — top-up to the common target, or the
            // jitter-cancellation EMA for over-target windows.
            tau,
            primed: false,
            hann,
            win_gain,
            wcos,
            wsin,
            rev,
            re: vec![0.0; n],
            im: vec![0.0; n],
        }
    }

    /// In-place iterative radix-2 FFT over this band's re/im scratch —
    /// the v162 algorithm verbatim, now with per-band twiddles.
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
}

/// v278: build the capture band bank for sample rate `sr` — THE
/// variable-resolution law. Octave bands from [`SPEC_F_MIN`] to Nyquist;
/// each band's window = the smallest power of two whose bin spacing
/// resolves the display cells inside it (spacing == cell width at the
/// band's low edge), capped at [`SPEC_WINDOW_CAP`]; adjacent same-size
/// bands merge (identical FFT — lossless). At 48 kHz the v326 cap yields
/// 7 bands: [30,480)@32768 (the first four octaves merge at the cap) ·
/// [480,960)@16384 · [960,1920)@8192 · [1920,3840)@4096 ·
/// [3840,7680)@2048 · [7680,15360)@1024 · [15360,Nyq)@512. The size
/// sequence is non-increasing (cell-matched requirement halves per
/// octave), so same sizes are always adjacent and the merge is exact.
fn build_bands(sr: f32) -> Vec<SpecBand> {
    // Display-grid cell-width factor — the SAME grid the painter and the
    // resample ride (one home: `Spectrum::cell_lo`).
    let cell_factor = ((SPEC_F_MAX / SPEC_F_MIN).ln() / DISPLAY_POINTS as f32).exp() - 1.0;
    let nyq = sr / 2.0;
    let mut raw: Vec<(f32, f32, usize)> = Vec::new();
    let mut f_lo = SPEC_F_MIN;
    while f_lo < nyq {
        let f_hi = (f_lo * 2.0).min(nyq);
        // Cell-matched window for this band: spacing == cell width at f_lo.
        let want = (sr / (f_lo * cell_factor)).ceil() as usize;
        let n = want.next_power_of_two().clamp(4, SPEC_WINDOW_CAP);
        raw.push((f_lo, f_hi, n));
        f_lo *= 2.0;
    }
    if raw.is_empty() {
        // Degenerate rates (Nyquist <= SPEC_F_MIN, i.e. sr <= 60 Hz — no
        // real backend reports one, but it is constructible and pinned by
        // v480_spectrum_survives_degenerate_rates): one minimal band so the
        // bank is never empty.
        raw.push((SPEC_F_MIN, nyq.max(SPEC_F_MIN * 1.01), 4));
    }
    // Merge adjacent same-size bands (lossless: identical FFT of the
    // identical signal).
    let mut merged: Vec<(f32, f32, usize)> = Vec::new();
    for (lo, hi, n) in raw {
        if let Some(last) = merged.last_mut() {
            if last.2 == n {
                last.1 = hi;
                continue;
            }
        }
        merged.push((lo, hi, n));
    }
    merged.into_iter().map(|(lo, hi, n)| SpecBand::new(n, lo, hi, sr)).collect()
}

/// Real-time spectrum analyzer: keeps the last [`FFT_WINDOW`] mono-summed
/// samples in ONE circular buffer and analyzes them with the v278
/// VARIABLE-RESOLUTION band bank (see [`SpecBand`] / [`build_bands`]): each
/// band runs its own Hann + radix-2 FFT on the shared history, sized to
/// resolve the display grid inside its frequency range — a true log-domain
/// capture, not one linear FFT resampled for display. The FFTs run on the
/// GUI thread, once per paint (v249: only while a consumer painted); the
/// RT thread never touches this struct (it only `MeterRing::write`s). Bin
/// magnitudes are dBFS-referenced: a full-scale sine at an exact bin reads
/// 0 dB.
pub struct Spectrum {
    /// Capture buffer depth (== [`FFT_WINDOW`], the deepest band's window).
    n: usize,
    /// Circular mono history (length n).
    circ: Vec<f32>,
    wpos: usize,
    filled: usize,
    /// v278: the variable-resolution band bank (deepest band first).
    bands: Vec<SpecBand>,
    /// v185 (card t_07b9213f): linear-power scratch for
    /// [`Spectrum::smooth_log`] (constructor-sized; keeps the smoothing
    /// warm path at ~3·DISPLAY_POINTS transcendental calls per vector
    /// instead of r·DISPLAY_POINTS).
    pwr_scratch: Vec<f32>,
    /// v278: the smoothing kernel's weights (2r+1 entries, constant
    /// size — [`smooth_kernel_w`]), recomputed per call so the warm
    /// path stays allocation-free (capacity-keeping resize, the same
    /// discipline as `pwr_scratch`).
    kern_scratch: Vec<f32>,
    /// v294: frames pushed since the last [`Spectrum::refresh`] — the
    /// AUDIO clock the integration EMA advances on (a refresh that
    /// follows no new audio integrates nothing; a slow UI frame that
    /// follows a lot of audio integrates proportionally more).
    since_refresh: usize,
    pub sr: f32,
}

impl Spectrum {
    pub fn new(sr: u32) -> Self {
        // v162 R1 history: 8192 → 16384 samples (single linear-FFT law);
        // v278 (card t_bf67b2af) RETIRES that law for the variable-
        // resolution band bank above; v326 (card t_3538b47b) caps the
        // deep band at 32768 (the deep-band temporal-response fix): the
        // buffer grows to the deepest band's window (32768 ≈ 0.68 s @
        // 48 kHz) and the analysis splits into the merged band bank
        // ([30,480)@32768 · [480,960)@16384 · … · [15360,Nyq)@512).
        // Measured on this host (`v162_spectrum_bench_refresh_cost`,
        // citest, v326 interleave fix — push-less refresh loops measure
        // the v294 zero-dt skip path, not the bank): the merged bank
        // runs the production per-frame cost at ≈1082 us vs the ≈2354 us
        // of the 65536-cap bank — HALF the retired cost ceiling-wise and
        // 4.7x under the bench pin's unchanged 6000 us ceiling (6.5 % of
        // the 16.6 ms frame budget, and it only runs while the spectrum
        // surface is visible — v249 gating). BOTH threads' contracts are
        // untouched: the RT thread only does `MeterRing::write`;
        // push/refresh/resample stay allocation-free after construction
        // (pinned by v162_rt_facing_code_never_allocates, extended to
        // the band-refresh + cell-provenance regions in v278).
        let n = FFT_WINDOW;
        Self {
            n,
            circ: vec![0.0; n],
            wpos: 0,
            filled: 0,
            bands: build_bands(sr.max(1) as f32),
            pwr_scratch: Vec::with_capacity(DISPLAY_POINTS),
            kern_scratch: Vec::new(),
            since_refresh: 0,
            sr: sr.max(1) as f32,
        }
    }

    /// Feed interleaved stereo; keeps (L+R)/2 (the analyzer "mono"
    /// input) as the analyzer signal. v278: unchanged from v162 — the
    /// circular buffer simply holds the deepest band's window.
    pub fn push(&mut self, data: &[f32]) {
        for pair in data.as_chunks::<2>().0 {
            self.push_sample((pair[0] + pair[1]) * 0.5);
        }
    }

    /// Native instruments already provide mono; share the same window
    /// without expanding the tap to an interleaved stereo scratch buffer.
    pub(crate) fn push_mono(&mut self, data: &[f32]) {
        for &sample in data {
            self.push_sample(sample);
        }
    }

    #[inline]
    fn push_sample(&mut self, sample: f32) {
        self.circ[self.wpos] = sample;
        self.wpos = (self.wpos + 1) % self.n;
        self.filled = (self.filled + 1).min(self.n);
        self.since_refresh = self.since_refresh.saturating_add(1);
    }

    /// Refresh every band's dB / peak-hold tables from the shared
    /// history. Peaks decay `decay_db` per call (once per UI frame).
    /// v278: one pass per band of the bank (GUI thread, once per paint;
    /// the v249 pump gating means this only runs while the spectrum
    /// surface is visible). Each band gates on its OWN window being
    /// full — shallow bands light up within milliseconds while the deep
    /// band's 0.68 s buffer fills (progressive warm-up, no global gate).
    /// Allocation-free on the warm path (all scratch is constructor-
    /// sized; v162_rt_facing_code_never_allocates scans this region).
    pub fn refresh(&mut self, decay_db: f32) {
        let circ = &self.circ;
        let (wpos, depth, filled) = (self.wpos, self.n, self.filled);
        // v294: elapsed AUDIO time since the last refresh drives every
        // band's integration EMA (time, not frames).
        let dt = self.since_refresh as f32 / self.sr;
        self.since_refresh = 0;
        for band in self.bands.iter_mut() {
            if filled < band.n {
                continue; // this band's window is not full yet
            }
            if band.primed && dt <= 0.0 {
                continue; // no new audio since this band last measured
            }
            let alpha = if !band.primed || band.tau <= 0.0 {
                1.0
            } else {
                1.0 - (-dt / band.tau).exp()
            };
            let n = band.n;
            // The band's window = the MOST RECENT n samples: they end
            // just before wpos. Full buffer: wpos = oldest sample, so
            // the window starts at wpos - n; pre-full: wpos = filled,
            // so it starts at filled - n. One formula, no branch.
            let start = (wpos + depth - n) % depth;
            for i in 0..n {
                let s = circ[(start + i) % depth];
                band.re[i] = s * band.hann[i];
                band.im[i] = 0.0;
            }
            band.fft();
            let norm = 2.0 / band.win_gain;
            for i in band.bin_lo..band.bin_hi {
                let (re, im) = (band.re[i], band.im[i]);
                let mag = (re * re + im * im).sqrt() * norm;
                let li = i - band.bin_lo;
                // v294: power-domain integration (the metering-practice
                // statistic; a dB-domain mean would let floor bins erase
                // peaks). alpha == 1 reproduces the pre-v294 raw value.
                let p_new = mag * mag;
                let p = band.pwr[li] + alpha * (p_new - band.pwr[li]);
                band.pwr[li] = p;
                let db = if p > 0.0 {
                    (10.0 * p.max(1e-24).log10()).max(-240.0)
                } else {
                    -240.0
                };
                band.db[li] = db;
                let held = (band.peak_db[li] - decay_db).max(-240.0);
                band.peak_db[li] = db.max(held);
            }
            band.primed = true;
        }
    }

    /// v278: the capture band bank (deepest band first) — the data of
    /// record, replacing the retired single full-resolution `db` table.
    pub fn bands(&self) -> &[SpecBand] {
        &self.bands
    }

    /// v278: the band whose frequency range contains `f` (a frequency
    /// above the top band's edge clamps to the last band — the same
    /// clamp the retired single-table resample applied above Nyquist).
    pub fn band_of_freq(&self, f: f32) -> usize {
        self.bands
            .iter()
            .position(|b| f < b.f_hi)
            .unwrap_or(self.bands.len().saturating_sub(1))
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

    /// v278 (card t_bf67b2af): the ONE display-cell → capture-provenance
    /// mapping: the band that owns the cell (by its geometric center)
    /// plus the bin range [b0, b1) the cell draws from. Cell-matched
    /// bands contain ≥1 bin center per cell (b0 < b1 → max-hold); a cell
    /// narrower than its band's spacing (the capped deep-band floor,
    /// ≈230 Hz @48 kHz) or clipped at a band edge falls back to the
    /// NEAREST bin center, clamped inside the band's slice (bin_lo ≥ 1:
    /// DC is never displayed). `resample_log` and the v278 provenance
    /// pin both derive through this one home — the v276 "no second
    /// transform" law applied to the capture side. (v326: the capped
    /// deep-band floor is ≈230 Hz @48 kHz at the 32768 cap.)
    pub fn cell_bins(
        &self,
        cell: usize,
        n: usize,
        f_min: f32,
        f_max: f32,
    ) -> (usize, usize, usize) {
        let lo = Self::cell_lo(f_min, f_max, cell, n);
        let hi = Self::cell_lo(f_min, f_max, cell + 1, n);
        let center = (lo * hi).sqrt();
        let k = self.band_of_freq(center);
        let band = &self.bands[k];
        let sp = band.bin_hz;
        // Bin centers inside [lo, hi), clamped to the band's slice.
        let b0 = ((lo / sp).ceil() as usize).max(band.bin_lo);
        let b1 = ((hi / sp).ceil() as usize).min(band.bin_hi);
        if b0 < b1 {
            (k, b0, b1)
        } else {
            // Sub-bin cell: nearest bin center wins (the slice is never
            // empty, so bin_hi - 1 >= bin_lo always holds).
            let nb = ((center / sp).round() as usize).clamp(band.bin_lo, band.bin_hi - 1);
            (k, nb, nb + 1)
        }
    }

    /// v162 R2/R4 → v278: project the capture onto `n` equal-per-octave
    /// display points (`cell_lo` grid). This is still a DISPLAY mapping
    /// only — the per-band `db`/`peak_db` tables stay the data of record
    /// and the mapping is recomputed from them every paint. What v278
    /// changed is WHERE the cells read from: the VARIABLE-RESOLUTION
    /// band bank, through the one provenance mapping [`Spectrum::cell_bins`]
    /// — per cell, MAX-HOLD of every bin whose center falls inside the
    /// cell (narrow peaks survive at any frequency), with the nearest-bin
    /// fallback confined to the capped deep-band floor (≈230 Hz @48 kHz
    /// at the v326 32768 cap; ≈115 Hz at the retired 65536 cap, ≈451 Hz
    /// under the single-16384 law) and band-
    /// edge slivers. That is the functional capture change: cell-matched
    /// bands draw ≥1 independent bin per cell, so adjacent cells no
    /// longer copy the same bin.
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
        for i in 0..n {
            let (k, b0, b1) = self.cell_bins(i, n, f_min, f_max);
            let band = &self.bands[k];
            let mut d = f32::MIN;
            let mut p = f32::MIN;
            for b in b0..b1 {
                let li = b - band.bin_lo;
                if band.db[li] > d {
                    d = band.db[li];
                }
                if band.peak_db[li] > p {
                    p = band.peak_db[li];
                }
            }
            out_db[i] = d;
            out_pk[i] = p;
        }
    }

    /// v185 (card t_07b9213f) → v278 (card t_bf67b2af): the ONE
    /// smoothing kernel for the LINE-mode display projection. A
    /// Hann-tapered triangular window of half-width `SMOOTH_OCTAVES`
    /// octaves (radius `r` cells, weight [`smooth_kernel_w`], normalised
    /// by their sum) applied as a weighted mean of POWER —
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
    /// constructor-sized `pwr_scratch`, kernel weights in `kern_scratch`;
    /// `dst` keeps its capacity).
    ///
    /// v278 KERNEL CHANGE — why the taper: the retired triangular kernel
    /// (weight `r+1−|k|`, normalised `(r+1)²`) has a weight-1 edge tap.
    /// While the capture was one 16384-pt linear FFT, ~11 bins fell per
    /// display cell, so max-hold bridged spectral skirts and no raw
    /// cliff exceeded the 18 dB LINE contract. The v278 band bank sets
    /// bins ≈ cell width (that IS the resolution gain this card ordered),
    /// so raw skirts now carry genuine ~30 dB/cell cliffs — and a
    /// triangular edge tap passes such a cliff straight through when the
    /// window edge crosses it (measured: 30.6 dB step at the 5 kHz tone
    /// edge of the v185 fixture). A plain Hann taper cut that to 19.9 dB
    /// — still over; the SQUARED taper drives the edge tap to
    /// ~π⁴/(16(r+1)⁴) of the kernel mass (normalised ε 5.1e-3 → ~6e-6,
    /// an 800× reduction), bridging cliffs up to ~70 dB raw contrast —
    /// the v185 fixture measures 13.3 dB max step (vs 30.6 triangular).
    /// Same radius, same support, same symmetry, constant field still a
    /// fixed point.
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
        // v278: kernel weights + normalisation, single source of truth
        // ([`smooth_kernel_w`], shared with the v185 kernel pin). 2r+1
        // terms; the scratch keeps its capacity across calls, so the
        // warm path stays allocation-free.
        self.kern_scratch.clear();
        self.kern_scratch.resize((2 * r + 1) as usize, 0.0);
        let mut sw = 0.0f32;
        for (idx, k) in (-r..=r).enumerate() {
            let w = smooth_kernel_w(r, k);
            self.kern_scratch[idx] = w;
            sw += w;
        }
        let norm = 1.0 / sw;
        for i in 0..n as i64 {
            let mut acc = 0.0f32;
            for (idx, k) in (-r..=r).enumerate() {
                let mut j = (i + k).rem_euclid(m);
                if j >= n as i64 {
                    j = m - j;
                }
                acc += self.kern_scratch[idx] * self.pwr_scratch[j as usize];
            }
            // acc >= weight(i)*p(i) > 0 for finite dB input; the floor of
            // -240 dB is 1e-24 — far above f32 underflow.
            dst[i as usize] = 10.0f32 * (acc * norm).max(1e-30).log10();
        }
    }
}

/// v278: the smoothing kernel's weight for offset `k` at radius `r` —
/// a triangular window with a SQUARED-Hann taper to ~0 at the support
/// edge (see [`Spectrum::smooth_log`]). Single source of truth: the
/// kernel body and the v185 kernel pin both evaluate this.
fn smooth_kernel_w(r: i64, k: i64) -> f32 {
    let t = 0.5 * (1.0 + (std::f32::consts::PI * k as f32 / (r + 1) as f32).cos());
    (r + 1 - k.abs()) as f32 * t * t
}

/// Lock-free single-producer / single-consumer ring of interleaved
/// stereo master samples: the RT thread writes every block after master
/// gain, the GUI drains it once per frame. Overflow drops NEW samples
/// (the RT thread never blocks, waits, or re-reads a mutex). Capacity is
/// ~1.4 s (65536 frames @48 kHz): a UI stall LONGER than that drops the
/// newest audio, which is then absent from LUFS and the spectrum. Pinned by
/// `meter_ring_wrap_and_overflow_drop`; the tier-paced pump keeps normal
/// frames far below it (the `v324_` pump pins assert zero ring drops).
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

    #[allow(dead_code)] // ui.rs meter-drain pin reads it cross-module (v345: was pub)
    pub(crate) fn frames_available(&self) -> usize {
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
    /// v324 (card t_edcb0e30): telemetry — how many times
    /// [`refresh_display`](Self::refresh_display) has run. The display
    /// seam is the ONLY writer of the projection tables, so this counter
    /// is the pump's cadence record: the tier-paced pump (ui.rs `logic`)
    /// advances it once per paint tier's worth of drained audio, and the
    /// `v324_` pins read it to prove the refresh is audio-clock-paced
    /// instead of frame-rate-paced.
    pub display_refreshes: u64,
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
            display_refreshes: 0,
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
        self.display_refreshes += 1; // v324: cadence telemetry (pins)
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

    // ---- v294 test helpers (permanent): PinkGen + band readback, shared by
    // the v294 / v326 jitter + rise pins below ----
    struct PinkGen(u64, [f32; 7]);
    impl PinkGen {
        fn new(seed: u64) -> Self { Self(seed, [0.0; 7]) }
        fn white(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((self.0 >> 33) as f32 / (1u64 << 31) as f32) * 2.0 - 1.0
        }
        fn next(&mut self) -> f32 {
            let w = self.white();
            let b = &mut self.1;
            b[0] = 0.99886 * b[0] + w * 0.0555179;
            b[1] = 0.99332 * b[1] + w * 0.0750759;
            b[2] = 0.96900 * b[2] + w * 0.153_852;
            b[3] = 0.86650 * b[3] + w * 0.3104856;
            b[4] = 0.55000 * b[4] + w * 0.5329522;
            b[5] = -0.7616 * b[5] - w * 0.0168980;
            let o = b[0] + b[1] + b[2] + b[3] + b[4] + b[5] + b[6] + w * 0.5362;
            b[6] = w * 0.115926;
            o * 0.11
        }
    }
    /// v294: mean of the raw display cells within +-3 of `f`'s cell.
    fn v294_band_db(db: &[f32], f: f32) -> f32 {
        let x = ((f / SPEC_F_MIN).ln() / (SPEC_F_MAX / SPEC_F_MIN).ln() * DISPLAY_POINTS as f32)
            as usize;
        let (a, b) = (x.saturating_sub(3), (x + 4).min(DISPLAY_POINTS));
        db[a..b].iter().sum::<f32>() / (b - a) as f32
    }

    /// v294 (card t_6975b887) PIN 1 — stationary pink noise at 60 fps:
    /// per-band frame-to-frame jitter (rms of the dB delta between
    /// consecutive frames) must be comparable from lows to highs. Pre-fix
    /// the raw 10 ms top-band periodograms jittered ~3.5 dB/frame against
    /// 0.26-0.35 dB in the deep bands (>10x spread); the audio-clock
    /// integration holds the spread under 5x with every band < 1 dB.
    #[test]
    fn v294_steady_pink_frame_jitter_uniform_across_bands() {
        let sr = 48_000u32;
        let hop = 800usize; // 60 fps
        let mut s = Spectrum::new(sr);
        let mut g = PinkGen::new(1);
        let (mut db, mut pk) = (Vec::new(), Vec::new());
        let centers = [60.0f32, 120.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
        let mut hist: Vec<Vec<f32>> = vec![Vec::new(); centers.len()];
        for fr in 0..(60 * 8) {
            let mut buf = Vec::with_capacity(hop * 2);
            for _ in 0..hop {
                let v = g.next();
                buf.push(v);
                buf.push(v);
            }
            s.push(&buf);
            s.refresh(0.0);
            if fr < 60 * 2 {
                continue; // deep band fills (0.68 s at the v326 cap) + EMA settles
            }
            s.resample_log(DISPLAY_POINTS, SPEC_F_MIN, SPEC_F_MAX, &mut db, &mut pk);
            for (ci, &f) in centers.iter().enumerate() {
                hist[ci].push(v294_band_db(&db, f));
            }
        }
        let rms: Vec<f32> = hist
            .iter()
            .map(|h| (h.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f32>() / (h.len() - 1) as f32).sqrt())
            .collect();
        let (mx, mn) = (
            rms.iter().cloned().fold(f32::MIN, f32::max),
            rms.iter().cloned().fold(f32::MAX, f32::min),
        );
        assert!(mx < 1.0, "a band jitters {mx:.2} dB/frame: {rms:?}");
        assert!(mx / mn < 5.0, "jitter spread {:.1}x lows-vs-highs: {rms:?}", mx / mn);
    }

    /// v294 PIN 2 — gated tone burst: highs may no longer snap in one
    /// frame (flicker) and lows may not lag far behind them. Rise = frames
    /// from gate-on until the cell is within 3 dB of its plateau.
    #[test]
    fn v294_gated_burst_low_and_high_respond_comparably() {
        let sr = 48_000u32;
        let hop = 800usize;
        let rise_of = |f: f32| -> usize {
            let mut s = Spectrum::new(sr);
            let mut g = PinkGen::new(7);
            let (mut db, mut pk) = (Vec::new(), Vec::new());
            let (g0, g1) = (120usize, 300usize);
            let (mut phase, mut traj) = (0.0f32, Vec::new());
            for fr in 0..g1 {
                let on = fr >= g0;
                let mut buf = Vec::with_capacity(hop * 2);
                for _ in 0..hop {
                    let v = if on {
                        phase += 2.0 * std::f32::consts::PI * f / sr as f32;
                        0.3 * phase.sin()
                    } else {
                        g.next() * 0.03
                    };
                    buf.push(v);
                    buf.push(v);
                }
                s.push(&buf);
                s.refresh(0.0);
                s.resample_log(DISPLAY_POINTS, SPEC_F_MIN, SPEC_F_MAX, &mut db, &mut pk);
                traj.push(v294_band_db(&db, f));
            }
            let pl: f32 = traj[g1 - 30..g1].iter().sum::<f32>() / 30.0;
            traj[g0..].iter().position(|&m| m >= pl - 3.0).expect("never rose") + 1
        };
        let (lo, hi) = (rise_of(120.0), rise_of(8000.0));
        assert!(hi >= 3, "8 kHz snaps in {hi} frame(s) — flicker");
        assert!(lo <= 30, "120 Hz takes {lo} frames — sluggish");
        assert!(
            lo as f32 / hi as f32 <= 8.0,
            "lows lag highs {lo}/{hi} frames — pre-fix spread was >= 20x"
        );
    }

    /// v294 PIN 3 — the integration rides the AUDIO clock, not the frame
    /// count: the same elapsed audio read through 400-sample and
    /// 1600-sample frames must land at the same level (a per-frame alpha
    /// would make a 144 Hz monitor integrate 2.4x slower than 60 Hz), and
    /// a refresh that follows no new audio integrates nothing.
    #[test]
    fn v294_integration_is_audio_clock_not_frame_count() {
        let sr = 48_000u32;
        let run = |hop: usize| -> f32 {
            let mut s = Spectrum::new(sr);
            let mut phase = 0.0f32;
            let (mut db, mut pk) = (Vec::new(), Vec::new());
            // 0.5 s of silence-ish noise floor so the band is primed...
            let quiet = vec![1e-5f32; 2 * 4_000];
            for _ in 0..(FFT_WINDOW / 4_000 + 2) {
                s.push(&quiet);
            }
            s.refresh(0.0);
            // ...then 0.1 s of an 8 kHz tone, refreshed every `hop`.
            for _ in 0..(4_800 / hop) {
                let mut buf = Vec::with_capacity(hop * 2);
                for _ in 0..hop {
                    phase += 2.0 * std::f32::consts::PI * 8000.0 / sr as f32;
                    let v = 0.3 * phase.sin();
                    buf.push(v);
                    buf.push(v);
                }
                s.push(&buf);
                s.refresh(0.0);
                s.refresh(0.0); // zero-dt refresh: must integrate nothing
            }
            s.resample_log(DISPLAY_POINTS, SPEC_F_MIN, SPEC_F_MAX, &mut db, &mut pk);
            // PEAK cell, not the dB-mean: a tone gated mid-window (small
            // hops) splatters broadband energy into the off-peak
            // neighbours, which a dB-domain mean would read as level.
            let x = ((8000.0f32 / SPEC_F_MIN).ln() / (SPEC_F_MAX / SPEC_F_MIN).ln()
                * DISPLAY_POINTS as f32) as usize;
            db[x - 6..x + 7].iter().cloned().fold(f32::MIN, f32::max)
        };
        let (a, b) = (run(400), run(1600));
        assert!((a - b).abs() < 1.0, "same audio time, different level: {a:.1} vs {b:.1} dB");
    }

    /// v294 PIN 4 — the band bank's integration law, v326-retargeted
    /// (card t_3538b47b): EVERY band integrates to at least the common
    /// target — a band whose window is shorter tops up to it (v294); a
    /// band whose window already exceeds it gets the SPEC_JITTER_TAU_S
    /// jitter-cancellation EMA (pre-v326 such bands published raw, tau
    /// 0 — the deepest band was exactly 0, which is why the old monotone
    /// tau clause held; retired in v326 because the deep band's jitter
    /// EMA is deliberately LARGER than the 480-960 top-up. Uniform
    /// jitter is the real contract and is pinned directly by v294 PIN 1).
    #[test]
    fn v294_band_tau_tops_short_windows_up_to_the_common_target() {
        let s = Spectrum::new(48_000);
        let b = s.bands();
        for band in b {
            let window_eq = 0.5 * band.n as f32 / 48_000.0;
            if window_eq > SPEC_INTEGRATION_S {
                assert!(
                    (band.tau - SPEC_JITTER_TAU_S).abs() < 1e-6,
                    "band [{}, {}) window {:.3}s > target: tau {} != jitter EMA {}",
                    band.f_lo,
                    band.f_hi,
                    window_eq,
                    band.tau,
                    SPEC_JITTER_TAU_S
                );
            } else {
                assert!(
                    (window_eq + band.tau - SPEC_INTEGRATION_S).abs() < 1e-4,
                    "band [{}, {}) does not integrate to the target",
                    band.f_lo,
                    band.f_hi
                );
            }
        }
        let top = b.last().unwrap();
        assert!(
            (top.tau + 0.5 * top.n as f32 / 48_000.0 - SPEC_INTEGRATION_S).abs() < 1e-4,
            "top band integrates to the common target"
        );
    }

    /// v326 (card t_3538b47b): the display cell containing `f` — FLOOR
    /// (the containing cell; round() can land one cell past a boundary,
    /// and a boundary cell's bins may miss the tone entirely — the probe
    /// lore in the card comment, 2026-12-10).
    fn v326_cell_of(f: f32) -> usize {
        let x = (f / SPEC_F_MIN).ln() / (SPEC_F_MAX / SPEC_F_MIN).ln() * DISPLAY_POINTS as f32;
        (x.floor() as usize).min(DISPLAY_POINTS - 1)
    }

    /// v326 PIN 1 — deep-band burst rise within 3x of the highs, and
    /// absolute -3 dB rise <= 34 frames (0.57 s @60 fps). Pre-v326 the
    /// 1.365 s deep window made -3 dB take ~50 frames (0.83 s) against
    /// ~11-13 for the highs — 4.5x, the user's "lows polled slower"
    /// report. The 32768 cap + jitter EMA measures 29 frames (2.6x).
    /// Readout = the SINGLE cell containing the tone (the POINTS-mode
    /// view a bar max-holds); PHASE = exact per-sample f64 — an f32
    /// phase accumulator drifts over seconds and collapses the tone's
    /// bins (probe lore; the production write_sine uses the same exact
    /// law). Gate at frame 60 (1 s prime > the 0.683 s deep fill);
    /// plateau = last 30 frames (2.5 s of tone = 3.7 windows).
    #[test]
    fn v326_deep_band_rise_within_factor_of_highs() {
        let sr = 48_000u32;
        let hop = 800usize;
        let (g0, total) = (60usize, 240usize);
        let rise_of = |f: f32| -> usize {
            let mut s = Spectrum::new(sr);
            let mut g = PinkGen::new(7);
            let (mut db, mut pk) = (Vec::new(), Vec::new());
            let (mut traj, mut sample) = (Vec::new(), 0u64);
            for fr in 0..total {
                let on = fr >= g0;
                let mut buf = Vec::with_capacity(hop * 2);
                for _ in 0..hop {
                    let v = if on {
                        let t = sample as f64 / sr as f64;
                        ((2.0 * std::f64::consts::PI * f as f64 * t).sin() * 0.3) as f32
                    } else {
                        g.next() * 0.03
                    };
                    sample += 1;
                    buf.push(v);
                    buf.push(v);
                }
                s.push(&buf);
                s.refresh(0.0);
                s.resample_log(DISPLAY_POINTS, SPEC_F_MIN, SPEC_F_MAX, &mut db, &mut pk);
                traj.push(db[v326_cell_of(f)]);
            }
            let pl: f32 = traj[total - 30..total].iter().sum::<f32>() / 30.0;
            traj[g0..]
                .iter()
                .position(|&m| m >= pl - 3.0)
                .expect("tone never rose")
                + 1
        };
        let (lo60, lo120, lo240, hi) =
            (rise_of(60.0), rise_of(120.0), rise_of(240.0), rise_of(8000.0));
        assert!(hi >= 3, "8 kHz snaps in {hi} frame(s) — flicker (v294 contract)");
        for (lo, f) in [(lo60, 60u32), (lo120, 120), (lo240, 240)] {
            assert!(
                lo <= 34,
                "{f} Hz rises in {lo} frames — deep band still sluggish (v326 bound 34)"
            );
            assert!(
                lo as f32 / hi as f32 <= 3.0,
                "lows lag highs {lo}/{hi} frames — over the v326 3x bound"
            );
        }
    }

    /// v326 PIN 2 — cold-start warm-up: a FRESH Spectrum fed the tone
    /// from sample 0 reaches within 3 dB of plateau in <= 50 frames
    /// (0.83 s) for the deep band — pre-v326 measured 81 frames (1.35 s
    /// of darkness: the "lows come in late" half of the user report) —
    /// and <= 6 frames for the highs (v249 cold-start contract; the top
    /// band's window fills inside one frame).
    #[test]
    fn v326_deep_band_warmup_bounded() {
        let sr = 48_000u32;
        let hop = 800usize;
        let warm_of = |f: f32| -> usize {
            let mut s = Spectrum::new(sr);
            let (mut db, mut pk) = (Vec::new(), Vec::new());
            let (mut traj, mut sample) = (Vec::new(), 0u64);
            for _ in 0..240 {
                let mut buf = Vec::with_capacity(hop * 2);
                for _ in 0..hop {
                    let t = sample as f64 / sr as f64;
                    let v = ((2.0 * std::f64::consts::PI * f as f64 * t).sin() * 0.3) as f32;
                    sample += 1;
                    buf.push(v);
                    buf.push(v);
                }
                s.push(&buf);
                s.refresh(0.0);
                s.resample_log(DISPLAY_POINTS, SPEC_F_MIN, SPEC_F_MAX, &mut db, &mut pk);
                traj.push(db[v326_cell_of(f)]);
            }
            let pl: f32 = traj[210..240].iter().sum::<f32>() / 30.0;
            traj.iter().position(|&m| m >= pl - 3.0).expect("never rose") + 1
        };
        let (lo, hi) = (warm_of(120.0), warm_of(8000.0));
        assert!(
            lo <= 50,
            "deep band dark {lo} frames ({:.2} s) — warm-up regression (v326 bound 50; pre-fix 81)",
            lo as f32 / 60.0
        );
        assert!(hi <= 6, "8 kHz warm-up {hi} frames — v249 cold-start contract");
    }

    /// v326 PIN 3 — the resolution floor the cap trade-off keeps (card
    /// acceptance: "low-frequency resolution loss quantified and within
    /// an acceptable bound"): (a) ZERO adjacent equal display cells at
    /// or above the ≈230 Hz floor (cell 322) — the v278 "grouped bars"
    /// signature — and (b) the 60/68 Hz two-tone dip margin >= 10 dB
    /// (measured 38 dB at the 32768 cap vs 73 at 65536; the v278 pin's
    /// 3 dB criterion keeps 12x margin). The deep band's bin width
    /// doubles (0.732 -> 1.465 Hz): below the floor cells copy the
    /// nearest bin in ~4-8-cell steps — 30-120 Hz content stays coarse
    /// but every two-tone guarantee holds (all tested spacings 8-35 Hz
    /// resolve at >= 38 dB margin).
    #[test]
    fn v326_resolution_floor_quantified() {
        let sr = 48_000u32;
        // (a) equal-pair census above the floor (LCG feed = the v278
        // provenance pin's protocol).
        let mut s = Spectrum::new(sr);
        let mut state: u32 = 0x1234_5678;
        let mut buf: Vec<f32> = Vec::with_capacity(FFT_WINDOW * 2);
        for _ in 0..FFT_WINDOW {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let v = (state as f32 / u32::MAX as f32) * 0.6 - 0.3;
            buf.push(v);
            buf.push(v);
        }
        s.push(&buf);
        s.refresh(0.0);
        let (mut db, mut pk) = (Vec::new(), Vec::new());
        s.resample_log(DISPLAY_POINTS, SPEC_F_MIN, SPEC_F_MAX, &mut db, &mut pk);
        const FLOOR_CELL: usize = 322; // 230 Hz @48 kHz, v326 cap
        let mut dup = 0usize;
        let mut first_dup = usize::MAX;
        for (j, w) in db[FLOOR_CELL..DISPLAY_POINTS - 1].windows(2).enumerate() {
            if w[0] == w[1] {
                dup += 1;
                if first_dup == usize::MAX {
                    first_dup = FLOOR_CELL + j;
                }
            }
        }
        assert_eq!(
            dup, 0,
            "{dup} adjacent-equal pairs above the v326 floor (first at cell {first_dup})"
        );
        // (b) 60/68 two-tone margin (the v278 pin's feed; measured here
        // as the dB margin — the resolution-guarantee quantity).
        let mut s2 = Spectrum::new(sr);
        let mut buf2: Vec<f32> = Vec::with_capacity(FFT_WINDOW * 2);
        for i in 0..FFT_WINDOW {
            let t = i as f32 / sr as f32;
            let v = 0.1 * (2.0 * std::f32::consts::PI * 60.0 * t).sin()
                + 0.1 * (2.0 * std::f32::consts::PI * 68.0 * t).sin();
            buf2.push(v);
            buf2.push(v);
        }
        s2.push(&buf2);
        s2.refresh(0.0);
        let (mut db2, mut pk2) = (Vec::new(), Vec::new());
        s2.resample_log(DISPLAY_POINTS, SPEC_F_MIN, SPEC_F_MAX, &mut db2, &mut pk2);
        let (c_lo, c_hi) = (v326_cell_of(60.0), v326_cell_of(68.0));
        let win = 4usize;
        let peak = |r: std::ops::Range<usize>| {
            db2[r.start..r.end.min(DISPLAY_POINTS)]
                .iter()
                .cloned()
                .fold(f32::MIN, f32::max)
        };
        let p_lo = peak(c_lo.saturating_sub(win)..c_lo + win);
        let p_hi = peak(c_hi.saturating_sub(win)..c_hi + win);
        let dip = db2[(c_lo + 1)..c_hi].iter().cloned().fold(f32::MAX, f32::min);
        let margin = (p_lo - dip).min(p_hi - dip);
        assert!(
            margin >= 10.0,
            "60/68 Hz two-tone margin {margin:.1} dB < 10 — resolution floor eroded"
        );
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
        // Re-measured 2026-12-14 (citest, this host): push 0.46 us/block,
        // refresh 1035.8 us/frame — the `Spectrum::new` ~1082 us figure holds
        // within run noise.
        // v326 (card t_3538b47b): the refresh loop INTERLEAVES a push —
        // since v294 a refresh that follows no new audio skips every
        // primed band (dt <= 0 gate), so a push-less loop measured the
        // ~0.4 us skip path and the 2354 us figure in this comment was
        // frozen at the v278-era full-work cost (the tripwire went
        // vacuous under v294 — found while re-measuring for the cap
        // change). Interleaved, each refresh sees one RT block of new
        // audio: this is the production per-frame cost (push + the real
        // band bank + EMA), which is what the ceiling must guard.
        const R: usize = 3_000;
        let t = Instant::now();
        for _ in 0..R {
            s.push(&block);
            s.refresh(2.5);
        }
        let refresh_us = t.elapsed().as_secs_f64() * 1e6 / R as f64;
        println!(
            "v162 bench: n={} push={push_us:.2} us/480-blk refresh={refresh_us:.1} us/frame",
            s.n
        );
        assert!(push_us < 20.0, "push {push_us:.2} us/block — budget risk");
        // v278 (card t_bf67b2af) ceiling recalibration: the retired
        // single-16384 law measured 291 us/frame here; the variable-
        // resolution band bank measured 2354 us/frame on this host at
        // the 65536 cap (v278-era, full work every call). v326 lowers
        // the cap to 32768: the merged deep bank is ONE 32768 FFT
        // instead of 65536+32768, so the real per-frame cost DROPS
        // (measured in the println above; the ceiling stays UNCHANGED
        // at 6000 us — now guarding the true cost again after the v326
        // interleave fix, with headroom for any runner). At 6000 us the
        // tripwire reds on any >=5.5x regression against the v326 cost
        // and stays under half the frame budget. (Debug-profile runs
        // measure ~10x this — this pin is slow-tier and only ever runs
        // under the citest profile via scripts/test-full.sh.)
        assert!(
            refresh_us < 6000.0,
            "refresh {refresh_us:.1} us/frame — budget risk"
        );
    }

    #[test]
    fn v162_spectrum_peaks_at_the_sine_bin() {
        // v162 retarget → v278: the sine lands in the (3840,7680) band,
        // whose 2048 window makes 4687.5 Hz EXACTLY bin 200
        // (4687.5 = 200 · 48000/2048) — amplitude 0.1 (≈ −20 dB),
        // Hann-normalised coherent reading. The scan covers the band's
        // bin SLICE (the v278 per-band table replaced the single full
        // 8192-bin `db`).
        let sr = 48_000;
        let mut s = Spectrum::new(sr);
        let mut buf = Vec::new();
        write_sine(&mut buf, sr, 4687.5, 0.1, FFT_WINDOW);
        s.push(&buf);
        s.refresh(0.0);
        let k = s.band_of_freq(4687.5);
        let band = &s.bands()[k];
        assert_eq!((band.f_lo, band.f_hi, band.n), (3840.0, 7680.0, 2048));
        let want_bin = (4687.5 * band.n as f32 / sr as f32).round() as usize; // 200
        let (mut best, mut best_i) = (-999.0f32, 0usize);
        for i in band.bin_lo..band.bin_hi {
            if band.db[i - band.bin_lo] > best {
                best = band.db[i - band.bin_lo];
                best_i = i;
            }
        }
        assert!(
            best_i.abs_diff(want_bin) <= 1,
            "peak bin {best_i} want {want_bin}"
        );
        assert!((best + 20.0).abs() < 1.0, "peak level {best} dB want ≈ -20");
        // A bin far from the tone within the SAME band (~7 kHz, bin 299)
        // sits 30+ dB down.
        assert!(band.db[299 - band.bin_lo] < best - 30.0);
    }

    /// v278 (card t_bf67b2af): THE capture law — the variable-resolution
    /// band bank (retarget of `v162_spectrum_resolution_is_16384_deep`,
    /// which pinned the retired single-16384 linear-FFT law). v326 (card
    /// t_3538b47b) lowers the deep-band cap 65536 -> 32768 (deep-band
    /// temporal response): at 48 kHz the merged bank is exactly
    /// [30,480)@32768 (the first four octaves merge at the cap) ·
    /// [480,960)@16384 · [960,1920)@8192 · [1920,3840)@4096 ·
    /// [3840,7680)@2048 · [7680,15360)@1024 · [15360,24k)@512. The deep
    /// band's spacing is 2x the retired law's (1.465 vs 2.93 Hz) and
    /// every band except the capped deep band is CELL-MATCHED: bin
    /// spacing ≤ the display cell width at its low edge → ≥1 independent
    /// bin per display cell (no nearest-bin duplication above the deep
    /// band's ≈230 Hz floor; the v326 trade-off — measured in the card's
    /// probe logs: 60/68 Hz two-tone margin 38 dB, equal-cell pairs all
    /// below the floor).
    #[test]
    fn v278_capture_is_variable_resolution_bank() {
        let s = Spectrum::new(48_000);
        let bands = s.bands();
        let want: [(f32, f32, usize); 7] = [
            (30.0, 480.0, 32768),
            (480.0, 960.0, 16384),
            (960.0, 1920.0, 8192),
            (1920.0, 3840.0, 4096),
            (3840.0, 7680.0, 2048),
            (7680.0, 15360.0, 1024),
            (15360.0, 24000.0, 512),
        ];
        assert_eq!(
            bands.len(),
            want.len(),
            "merged bank layout: {:?}",
            bands.iter().map(|b| (b.f_lo, b.f_hi, b.n)).collect::<Vec<_>>()
        );
        for (b, &(lo, hi, n)) in bands.iter().zip(want.iter()) {
            assert_eq!(b.n, n, "band [{}, {}) window", b.f_lo, b.f_hi);
            assert!(
                (b.f_lo - lo).abs() < 0.01 && (b.f_hi - hi).abs() < 0.01,
                "band edges {}-{}",
                b.f_lo,
                b.f_hi
            );
            assert!(
                (b.bin_hz - 48_000.0 / n as f32).abs() < 1e-3,
                "band [{}, {}) spacing {}",
                b.f_lo,
                b.f_hi,
                b.bin_hz
            );
        }
        // Cell-match law: spacing <= cell width at the band's low edge for
        // every band except the capped deep band (bands[0]).
        let cell_factor = ((SPEC_F_MAX / SPEC_F_MIN).ln() / DISPLAY_POINTS as f32).exp() - 1.0;
        for b in &bands[1..] {
            assert!(
                b.bin_hz <= b.f_lo * cell_factor + 1e-4,
                "band [{}, {})@{} not cell-matched: spacing {} > cell width at {:.1} Hz",
                b.f_lo,
                b.f_hi,
                b.n,
                b.bin_hz,
                b.f_lo * cell_factor
            );
        }
        // The capped deep band's duplication floor: cells narrower than
        // its spacing live below spacing/cell_factor ≈ 230 Hz at the v326
        // 32768 cap (≈115 Hz at the retired 65536 cap, ≈451 Hz under the
        // single-16384 law — the measured trade-off is in the v326 card).
        let floor_hz = bands[0].bin_hz / cell_factor;
        assert!(
            (floor_hz - 229.96).abs() < 0.5,
            "deep-band floor {floor_hz} Hz"
        );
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
    fn v510_bar_geometry_every_bar_owns_a_cell_at_any_width() {
        use crate::meter::{spec_bar_first_cell, spec_bar_geometry, DISPLAY_POINTS};
        for &w in &[3071.0f32, 3072.0, 3100.0, 3840.0, 5485.0, 7680.0] {
            let (n, pitch) = spec_bar_geometry(w);
            assert!((1..=DISPLAY_POINTS).contains(&n), "width {w}: {n} bars vs 1024 cells");
            assert!((pitch * n as f32 - w).abs() < 1e-2, "width {w}: bars must tile");
            for j in 0..n {
                let c0 = spec_bar_first_cell(j, DISPLAY_POINTS, n);
                let c1 = spec_bar_first_cell(j + 1, DISPLAY_POINTS, n);
                assert!(c0 < c1, "width {w}: bar {j} empty");
            }
        }
        // v274 law kept for widths <= 3072
        assert_eq!(spec_bar_geometry(1440.0).0, 480);
        assert_eq!(spec_bar_geometry(3072.0), (1024, 3.0));
    }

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
        // v162 R4 → v278 retarget: a sine at low / mid / high frequency
        // makes the RESAMPLED (displayed) trace peak within ±1 cell of
        // the grid cell that CONTAINS the sine — the pin's documented
        // tolerance (Hann leakage + the band bank's nearest-bin fallback
        // at band edges). Display x is cell index × slot width, so the
        // cell index pins the painted x position. Under the retired
        // single-16384 law the containing cell happened to BE the argmax;
        // under the v278 bank the neighbour can read fractionally
        // brighter when the containing cell's bin sits fractionally
        // farther from the tone — an x-MAPPING error would still land
        // far outside ±1 cell, so the failure class stays caught.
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
            let (vstar, argmax) = db.iter().enumerate().fold(
                (f32::MIN, 0usize),
                |(bv, bi), (i, &v)| if v > bv { (v, i) } else { (bv, bi) },
            );
            assert!(
                argmax.abs_diff(want) <= 1,
                "freq {freq}: argmax cell {argmax} vs containing cell {want}"
            );
            // Smear detector: the 3 dB neighbourhood of vstar stays
            // narrow (a mis-mapped smear would be broad; Hann skirts
            // fall ≥12 dB within one cell of a pure tone).
            let plateau: Vec<usize> = db
                .iter()
                .enumerate()
                .filter(|(_, v)| **v > vstar - 3.0)
                .map(|(i, _)| i)
                .collect();
            let (lo_p, hi_p) = (*plateau.first().unwrap(), *plateau.last().unwrap());
            assert!(
                hi_p - lo_p <= 32,
                "freq {freq}: plateau [{lo_p},{hi_p}] too broad — smear"
            );
            // Level: worst-case Hann scalloping (−1.42 dB at half a bin)
            // plus the max-hold/nearest-bin spread stays inside ±3 dB —
            // a normalization or mapping-level error would be gross.
            assert!(
                (vstar + 20.0).abs() < 3.0,
                "freq {freq}: cell level {vstar} dB want ≈ -20"
            );
            // The containing cell's own frequency reads as the sine:
            // within one cell of grid quantisation (~0.6 % here) — an
            // order-off x position would be gross.
            let c = (Spectrum::cell_lo(SPEC_F_MIN, SPEC_F_MAX, want, n)
                * Spectrum::cell_lo(SPEC_F_MIN, SPEC_F_MAX, want + 1, n))
            .sqrt();
            assert!((c / freq - 1.0).abs() < 0.04, "freq {freq}: cell center {c}");
            // The peak's decaying-hold column rides along (paint cap):
            // the brightest cell's hold equals its level (refresh(0.0) =
            // no decay), and the containing cell's hold rides within the
            // same 3 dB band.
            assert!(
                pk[argmax] >= vstar - 0.01,
                "freq {freq}: peak hold below level"
            );
            assert!(
                pk[want] >= vstar - 3.0,
                "freq {freq}: containing-cell hold lagging"
            );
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

    /// v278 (card t_bf67b2af) ACCEPTANCE pin 1, v326-retargeted (card
    /// t_3538b47b): two closely-spaced LOW-band sines resolve as two
    /// distinct display peaks — each ≥10 dB above the dip between them —
    /// fed through the REAL capture chain (push → refresh → resample_log).
    /// 60 + 68 Hz sits in the resolve window of the deep band at the v326
    /// 32768 cap (Hann main lobe ≈5.9 Hz at 1.465 Hz bins < the 8 Hz
    /// spacing; measured dip margin 38 dB) but would sit INSIDE the merge
    /// width of the retired single-16384 law (main lobe ≈11.7 Hz): under
    /// that law the pair merged into one smeared blob (dip within 10 dB of
    /// the peaks → RED), the user's "grouped bars" complaint in its purest
    /// form. v326 position tolerance ±2 → ±4 cells: the cap doubles the
    /// bin width, so a tone near a cell boundary splits across two cells'
    /// bins and the first-max peak can sit ~1 bin (≈3 cells at 68 Hz)
    /// from the tone's nominal cell — measured 3. The dip/level/bar
    /// assertions (the actual grouped-bars guards) are unchanged.
    #[test]
    fn v278_two_close_low_sines_resolve_distinct() {
        let sr = 48_000u32;
        let (f_lo_tone, f_hi_tone, amp) = (60.0f32, 68.0f32, 0.1f32);
        let mut s = Spectrum::new(sr);
        let mut buf = Vec::with_capacity(FFT_WINDOW * 2);
        for i in 0..FFT_WINDOW {
            let t = i as f32 / sr as f32;
            let v = amp * (2.0 * std::f32::consts::PI * f_lo_tone * t).sin()
                + amp * (2.0 * std::f32::consts::PI * f_hi_tone * t).sin();
            buf.push(v);
            buf.push(v);
        }
        s.push(&buf);
        s.refresh(0.0);
        let mut db = Vec::new();
        let mut pk = Vec::new();
        s.resample_log(DISPLAY_POINTS, SPEC_F_MIN, SPEC_F_MAX, &mut db, &mut pk);
        // Cell index of a frequency on the display grid (inverse cell_lo).
        let cell_of = |f: f32| -> usize {
            let x = (f / SPEC_F_MIN).ln() / (SPEC_F_MAX / SPEC_F_MIN).ln()
                * DISPLAY_POINTS as f32;
            (x.round() as usize).min(DISPLAY_POINTS - 1)
        };
        let c_lo = cell_of(f_lo_tone); // ≈109
        let c_hi = cell_of(f_hi_tone); // ≈129
        assert!(c_hi > c_lo, "tone cells {c_lo}/{c_hi}");
        let win = 4usize;
        let peak_in = |a: usize, b: usize| -> (f32, usize) {
            let mut best = f32::MIN;
            let mut bi = a;
            for (k, &v) in db[a..b.min(DISPLAY_POINTS)].iter().enumerate() {
                if v > best {
                    best = v;
                    bi = a + k; // ABSOLUTE cell index — enumerate is slice-relative
                }
            }
            (best, bi)
        };
        let (p_lo, i_lo) = peak_in(c_lo.saturating_sub(win), c_lo + win);
        let (p_hi, i_hi) = peak_in(c_hi.saturating_sub(win), c_hi + win);
        assert!(
            i_lo.abs_diff(c_lo) <= 4,
            "{f_lo_tone} Hz peak at cell {i_lo}, want ≈{c_lo}"
        );
        assert!(
            i_hi.abs_diff(c_hi) <= 4,
            "{f_hi_tone} Hz peak at cell {i_hi}, want ≈{c_hi}"
        );
        // Levels: −20 dBFS tones; the worst Hann scalloping (−1.42 dB at
        // half a bin) plus the cell max-hold keeps both inside ±2.5 dB.
        assert!((p_lo + 20.0).abs() < 2.5, "{f_lo_tone} Hz level {p_lo}");
        assert!((p_hi + 20.0).abs() < 2.5, "{f_hi_tone} Hz level {p_hi}");
        // The dip BETWEEN the two peaks sits ≥10 dB below each peak — the
        // tones are distinct bars, not one merged blob. (v326 measured
        // 38 dB at the 32768 cap, 73 dB at 65536.)
        let (first, second) = if i_lo < i_hi { (i_lo, i_hi) } else { (i_hi, i_lo) };
        let mut dip = f32::MAX;
        for &v in &db[(first + 1)..second] {
            dip = dip.min(v);
        }
        assert!(
            dip <= p_lo - 10.0 && dip <= p_hi - 10.0,
            "tones merged: dip {dip} vs peaks {p_lo}/{p_hi}"
        );
        // Bar level (v274 law, the user-visible surface): the painter
        // tiles the panel with SPEC_BAR_PITCH_PX bars and each bar
        // max-holds its cells — the two tones must land in DIFFERENT
        // bars. Under the retired single-16384 law both tones sat in
        // the nearest-bin duplication region (cells with no bin centre
        // copied ONE bin), so adjacent bars showed the same value —
        // the "grouped bars" symptom this card exists to kill.
        let (n_bars, _pitch) = spec_bar_geometry(1100.0);
        let b_lo = spec_bar_of_cell(i_lo, DISPLAY_POINTS, n_bars);
        let b_hi = spec_bar_of_cell(i_hi, DISPLAY_POINTS, n_bars);
        assert_ne!(b_lo, b_hi, "tones share bar {b_lo} — grouped");
    }

    /// v278 (card t_bf67b2af) ACCEPTANCE pin 2 — the provenance census,
    /// v326-retargeted (card t_3538b47b): above the capped deep band's
    /// ≈230 Hz floor (cell 322 @48 kHz at the 32768 cap; cell 212/≈115 Hz
    /// at the retired 65536 cap) every display cell draws its own bins
    /// through the band bank, so (a) ≥90 % of cells are max-hold cells
    /// (b0 < b1 — genuine multi-bin data, not the nearest-bin fallback)
    /// and (b) NO two adjacent cells read exactly equal values. The v326
    /// cap moves the floor up (1.465 Hz spacing): cells 212..321 are now
    /// nearest-bin BY DESIGN — the census starts above them. Measured:
    /// zero equal pairs above cell 322; the 184 pairs the full-display
    /// census finds all live below the floor. Under the retired
    /// single-16384 law the duplication region reached ≈451 Hz (cell
    /// ≈427). Broadband LCG noise makes coincidental equality between
    /// different bin sets impossible.
    #[test]
    fn v278_cell_provenance_no_duplication() {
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
        // (a) max-hold fraction above the deep-band floor.
        let floor_cell = 322usize; // 230 Hz on the 1024-cell grid @48 kHz (v326 cap)
        let mut maxhold = 0usize;
        let mut scanned = 0usize;
        for i in floor_cell..DISPLAY_POINTS {
            let (_, b0, b1) = s.cell_bins(i, DISPLAY_POINTS, SPEC_F_MIN, SPEC_F_MAX);
            scanned += 1;
            if b0 < b1 {
                maxhold += 1;
            }
        }
        let frac = maxhold as f32 / scanned as f32;
        assert!(
            frac >= 0.90,
            "cell-matched region: only {maxhold}/{scanned} cells max-hold ({:.1} %)",
            frac * 100.0
        );
        // (b) no exact-equal adjacent cells (nearest-bin duplication).
        let mut dup_pairs = 0usize;
        let mut first_dup = usize::MAX;
        for (j, w) in db[floor_cell..DISPLAY_POINTS - 1].windows(2).enumerate() {
            if w[0] == w[1] {
                dup_pairs += 1;
                if first_dup == usize::MAX {
                    first_dup = floor_cell + j;
                }
            }
        }
        assert_eq!(
            dup_pairs, 0,
            "{dup_pairs} adjacent-cell equal pairs (first at cell {first_dup}) — \
             nearest-bin duplication above the deep-band floor"
        );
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
        // v278 (card t_bf67b2af): the band-refresh + cell-provenance
        // regions joined the scan — every band FFT, dB conversion and
        // per-cell max-hold is pure f32 math on constructor-sized
        // scratch (the deep-band capture is a COST story, measured by
        // v162_spectrum_bench_refresh_cost, not an allocation story).
        let rf = grab(
            "pub fn refresh(&mut self, decay_db: f32) {",
            "    /// v278: the capture band bank",
        );
        for needle in ["vec![", "Vec::new", "to_vec", "resize", "collect"] {
            assert!(!rf.contains(needle), "refresh allocates: {needle}");
        }
        let cb = grab("pub fn cell_bins(", "    /// v162 R2/R4");
        for needle in ["vec![", "Vec::new", "to_vec", "resize", "collect"] {
            assert!(!cb.contains(needle), "cell_bins allocates: {needle}");
        }
        let res = grab("pub fn resample_log(", "pub fn smooth_log(&mut self");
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
        // v278: THREE warm-reuse resizes now — dst + power scratch +
        // the kernel-weight scratch (constant size, capacity-keeping).
        assert_eq!(
            sm.matches("resize").count(),
            3,
            "smooth_log must keep exactly the three warm-reuse resizes"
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
        // One full window of a -6 dBFS bin-exact sine (171 · sr/FFT_WINDOW
        // — computed, not a long decimal literal: the clippy precision
        // law). v326: the multiplier tracks the deep band's BIN INDEX
        // (342/65536 == 171/32768 — the same ratio), so the tone stays
        // bin-exact inside the merged deep band at either cap (250.3 Hz
        // at the 32768 cap). That band is the one whose silence residual
        // the fresh-hold check below measures.
        let f_tone = 171.0 * sr as f32 / FFT_WINDOW as f32;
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
        // Back on: a fresh hold of the current (silent) frame. v294:
        // the EMA integration leaves a real residual after ONE silent
        // window, so the "fresh" check compares against the loud frame
        // instead of the floor — a hold that kept the old peak would sit
        // at `loud`, not far under it. v326 retarget: EVERY band now
        // integrates (the deep band's raw publish is retired with the
        // jitter EMA), so the loud band's residual after one silent
        // window is ~37 dB down (SPEC_JITTER_TAU_S 0.08 s vs the 0.683 s
        // window: 1-exp(-0.683/0.08) = 0.9998) instead of v294's ~80 dB
        // — the bound moves loud-60 -> loud-30 and still discriminates
        // fresh (loud-37) from held (loud) by 30 dB.
        mm.update_pk_hold(true);
        assert!(
            mm.pk_hold_db.iter().all(|&d| d < loud - 30.0),
            "re-on starts fresh from the current frame ({loud} loud)"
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
        // w(0)/Σw of the spike's power -> exactly -10 + 10*log10(w(0)/Σw).
        // v278 retarget: the kernel is Hann-tapered now (single source of
        // truth `smooth_kernel_w`) — the centre weight w(0) = r+1 is
        // unchanged from the triangular law, but the normalisation is Σw
        // over the tapered support instead of the closed form (r+1)²; the
        // edge taps carry ~π²/(4(r+1)⁴) instead of 1/(r+1)², which is
        // what bridges raw skirt cliffs at the window edge.
        let cells_per_octave = DISPLAY_POINTS as f32 / (SPEC_F_MAX / SPEC_F_MIN).ln();
        let r = ((cells_per_octave * SMOOTH_OCTAVES).round() as i64).clamp(1, 4096);
        let sw: f32 = (-r..=r).map(|k| smooth_kernel_w(r, k)).sum();
        let centre = -10.0 + 10.0 * (smooth_kernel_w(r, 0) / sw).log10();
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
        // A 1 kHz tone over MORE than the shallowest analysis window
        // (v278: the tone lives in the (960,1920)@8192 band of the
        // variable-resolution bank — 20 000 frames covers it with
        // margin; the retired law needed 16 384). `Spectrum::refresh`
        // skips a band until ITS window is full, so a short burst would
        // floor BOTH twins at -240 (and a DC block lands below the
        // display grid's first octave band — both dead contrasts, found
        // while writing this pin).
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

    /// v345 (card t_096e194e) dead-pub-surface pin: `windows_done` is a
    /// test-facing ring counter (private); `frames_available` is
    /// pub(crate) — the ui.rs meter-drain pin reads it cross-module, but it
    /// is not public API. Needles concat!-split (vacuity doctrine).
    #[test]
    fn v345_dead_surface_meter() {
        let src = include_str!("meter.rs");
        assert!(
            !src.contains(concat!("pub fn ", "windows_done(")),
            "windows_done must stay private (v345)"
        );
        assert!(src.contains(concat!("fn ", "windows_done(&self")));
        assert!(
            !src.contains(concat!("pub fn ", "frames_available(")),
            "frames_available must never be plain pub (v345)"
        );
        assert!(src.contains(concat!("pub(crate) fn ", "frames_available(")));
    }

    /// v590 (card t_97933ecc) dead-surface pin: `spec_bar_of_cell` has
    /// zero production callers (the painters use `spec_bar_first_cell`),
    /// so it is `#[cfg(test)]` — it must not creep back into the shipped
    /// public surface. Needles concat!-split (vacuity doctrine).
    #[test]
    fn v590_spec_bar_of_cell_is_test_only() {
        let src = include_str!("meter.rs");
        let at = src.find(concat!("pub fn ", "spec_bar_of_cell(")).expect("def present");
        let attr_line = src[..at].lines().last().unwrap_or("");
        let prev = src[..at].trim_end().lines().last().unwrap_or("");
        assert!(
            prev.trim_start().starts_with(concat!("#[cfg(", "test)]")) || attr_line.contains(concat!("cfg(", "test)")),
            "spec_bar_of_cell must stay test-gated (v590): {prev}"
        );
    }

    /// v480 (card t_c8ce0bf0, kit/meter comment sweep): the "defensive for
    /// degenerate rates" comments in `SpecBand::new` / the band-bank builder
    /// were an unmeasured dismissal. Measured: the analyzer constructs,
    /// ingests and projects at every rate from 1 Hz to 384 kHz — no panic,
    /// 1024 finite display cells. This pin is the proof the comments cite.
    #[test]
    fn v480_spectrum_survives_degenerate_rates() {
        for sr in [1u32, 8, 40, 61, 62, 100, 4_000, 8_000, 22_050, 44_100, 96_000, 384_000] {
            let mut s = Spectrum::new(sr);
            let blk = vec![0.25f32; 2 * 480];
            for _ in 0..100 {
                s.push(&blk);
                s.refresh(0.0);
            }
            let (mut db, mut pk) = (Vec::new(), Vec::new());
            s.resample_log(DISPLAY_POINTS, SPEC_F_MIN, SPEC_F_MAX, &mut db, &mut pk);
            assert_eq!(db.len(), DISPLAY_POINTS, "sr {sr}: display cell count");
            assert!(db.iter().all(|x| x.is_finite()), "sr {sr}: non-finite dB cell");
            assert!(pk.iter().all(|x| x.is_finite()), "sr {sr}: non-finite peak cell");
        }
    }
}
