//! v407 (card t_f9fc30c5, docs/TEMPO-MAP-DESIGN.md §§ 2-3): the TEMPO MAP —
//! an ordered list of whole-bar [`TempoSection`]s (bpm + time signature +
//! click subdivision) and the ONE pure conversion seam that turns timeline
//! samples into quarters / ticks / bar-beat read-outs and back, piecewise
//! across the sections.
//!
//! **Pure and additive.** Nothing in the engine or the UI reads this module
//! yet (the `tm-*` cards migrate the call sites). It is the model the rest
//! of the series is built on, so its one hard law is the design's D4: a
//! ONE-section map returns the exact bits of today's `quantize::beat_samples`
//! / `unit_samples_denom` / `snap_start` / `Pattern::spb` / bar-length
//! maths — pinned by a bpm × sample-rate sweep (`v407_tempo_single_*`).
//!
//! Units: the *quarter note* is the internal beat (`PPQ` ticks), `bpm` is
//! quarter-note BPM in every meter, a bar is `num × (4/den)` quarters, and a
//! section has no end (it runs to the next section's `start_bar`).

use serde::{Deserialize, Serialize};

pub mod metro;

/// Most sections a map may hold (bounded lookups + editor; the v391
/// `SNAP_CUSTOM_CAP` precedent).
pub const MAX_SECTIONS: usize = 64;

/// Ticks per quarter note, as f64 (the MIDI pattern timebase).
const PPQ_F: f64 = crate::midipat::PPQ as f64;

/// Legal time-signature denominators (beat = 1/den note).
const DENS: [u32; 5] = [1, 2, 4, 8, 16];

fn default_den() -> u32 {
    4
}
fn default_sub() -> u32 {
    1
}

/// v422 (docs/TEMPO-MAP-DESIGN.md D6/D7, § 6): how a clip reacts when it
/// passes through (or a map edit changes) tempo sections. Stored per clip
/// (`Clip.follow`) with one project default (`Project::follow_default`).
/// MODEL ONLY — nothing reads it yet; the engine cards (tm-toggle-midi/
/// -audio) give it behavior.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Follow {
    /// PRESERVE TIME: wall-clock footprint and content speed never change
    /// (today's behavior, the default and the legacy-file value).
    #[default]
    Time,
    /// PRESERVE RHYTHM: beat position and beat length are kept; footprint
    /// and content warp with the map.
    Rhythm,
}

impl Follow {
    /// Serde `skip_serializing_if` helper: `Time` is never written, so every
    /// pre-v422 file re-saves byte-identical.
    pub fn is_time(&self) -> bool {
        *self == Follow::Time
    }
}

/// One stepped tempo/meter section. Whole-bar aligned: it starts at the
/// downbeat of measure `start_bar` (0-based) and runs to the next section.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TempoSection {
    /// 0-based measure index this section starts on (section 0 == 0).
    pub start_bar: u32,
    /// Quarter-note BPM, 20..=300.
    pub bpm: u32,
    /// Beats per bar, 1..=16.
    pub num: u32,
    /// Beat unit: 1, 2, 4, 8 or 16 (`4` = today's quarter-note beat).
    #[serde(default = "default_den")]
    pub den: u32,
    /// Metronome click subdivision (clicks per beat), 1..=16.
    #[serde(default = "default_sub")]
    pub sub: u32,
}

impl TempoSection {
    /// Clamp every field into its legal range (`den` snaps to 4 when it is
    /// not a legal denominator). Idempotent.
    pub fn clamped(mut self) -> Self {
        self.bpm = self.bpm.clamp(20, 300);
        self.num = self.num.clamp(1, 16);
        if !DENS.contains(&self.den) {
            self.den = 4;
        }
        self.sub = self.sub.clamp(1, 16);
        self
    }

    /// Quarters per beat (`4/den`, a dyadic rational — exact in f64).
    fn beat_q(&self) -> f64 {
        4.0 / self.den as f64
    }

    /// Quarters per bar.
    fn bar_q(&self) -> f64 {
        self.num as f64 * self.beat_q()
    }
}

/// Why a section edit was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TempoEditError {
    /// Section 0 is pinned to bar 0 and cannot be removed or moved.
    FirstSection,
    /// A section already starts on that bar.
    BarTaken,
    /// The map holds [`MAX_SECTIONS`] sections already.
    Full,
    /// No such section index.
    NoSuchSection,
    /// A section may only move strictly between its neighbours.
    OutOfOrder,
}

impl std::fmt::Display for TempoEditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TempoEditError::FirstSection => write!(f, "the first section always starts at bar 1"),
            TempoEditError::BarTaken => write!(f, "a section already starts on that bar"),
            TempoEditError::Full => write!(f, "at most {MAX_SECTIONS} sections"),
            TempoEditError::NoSuchSection => write!(f, "no such section"),
            TempoEditError::OutOfOrder => write!(f, "a section stays between its neighbours"),
        }
    }
}

/// The editable map: 1..=[`MAX_SECTIONS`] sections, `start_bar` strictly
/// increasing, `sections[0].start_bar == 0`. Always valid after
/// [`TempoMap::from_sections`] / any edit fn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TempoMap {
    sections: Vec<TempoSection>,
}

impl TempoMap {
    /// A one-section map = today's single global tempo (`den` 4, bar 0).
    pub fn single(bpm: u32, num: u32, sub: u32) -> Self {
        TempoMap {
            sections: vec![TempoSection {
                start_bar: 0,
                bpm,
                num,
                den: 4,
                sub,
            }
            .clamped()],
        }
    }

    /// Repair-never-reject constructor (the `normalize` law the repo uses for
    /// automation nodes): clamp fields, sort by `start_bar`, drop duplicate
    /// bars (first wins), pin section 0 to bar 0, cap at [`MAX_SECTIONS`].
    /// An empty list yields `fallback` as the single section.
    pub fn from_sections(mut secs: Vec<TempoSection>, fallback: TempoSection) -> Self {
        secs.sort_by_key(|s| s.start_bar);
        secs.dedup_by_key(|s| s.start_bar);
        secs.truncate(MAX_SECTIONS);
        if secs.is_empty() {
            secs.push(fallback);
        }
        secs[0].start_bar = 0;
        for s in &mut secs {
            *s = s.clamped();
        }
        TempoMap { sections: secs }
    }

    pub fn sections(&self) -> &[TempoSection] {
        &self.sections
    }

    pub fn len(&self) -> usize {
        self.sections.len()
    }

    /// Never true (a map always holds section 0); for the clippy `len` pair.
    pub fn is_empty(&self) -> bool {
        self.sections.is_empty()
    }

    /// v1380: one quarter-beat section, i.e. nothing the bpm / beat boxes
    /// cannot say: no compiled map, no saved `tempo` sections.
    pub fn is_plain(&self) -> bool {
        self.sections.len() == 1 && self.sections[0].den == 4
    }

    #[cfg(test)]
    /// Index of the section containing measure `bar` (0-based).
    pub fn index_at_bar(&self, bar: u32) -> usize {
        self.sections
            .partition_point(|s| s.start_bar <= bar)
            .saturating_sub(1)
    }

    /// Insert a section at `bar`, inheriting the previous section's values
    /// (the user then edits them). Returns its index.
    pub fn insert(&mut self, bar: u32) -> Result<usize, TempoEditError> {
        if bar == 0 {
            return Err(TempoEditError::FirstSection);
        }
        if self.sections.len() >= MAX_SECTIONS {
            return Err(TempoEditError::Full);
        }
        let at = self.sections.partition_point(|s| s.start_bar < bar);
        if self.sections.get(at).is_some_and(|s| s.start_bar == bar) {
            return Err(TempoEditError::BarTaken);
        }
        let mut inherit = self.sections[at - 1];
        inherit.start_bar = bar;
        self.sections.insert(at, inherit);
        Ok(at)
    }

    /// Set a section's tempo/meter (clamped). `start_bar` is untouched.
    pub fn set(
        &mut self,
        idx: usize,
        bpm: u32,
        num: u32,
        den: u32,
        sub: u32,
    ) -> Result<(), TempoEditError> {
        let s = self
            .sections
            .get_mut(idx)
            .ok_or(TempoEditError::NoSuchSection)?;
        *s = TempoSection {
            start_bar: s.start_bar,
            bpm,
            num,
            den,
            sub,
        }
        .clamped();
        Ok(())
    }

    /// Remove section `idx` (the previous section extends over its bars).
    pub fn remove(&mut self, idx: usize) -> Result<(), TempoEditError> {
        if idx == 0 {
            return Err(TempoEditError::FirstSection);
        }
        if idx >= self.sections.len() {
            return Err(TempoEditError::NoSuchSection);
        }
        self.sections.remove(idx);
        Ok(())
    }

    /// Move section `idx` to start on `bar`, strictly between its neighbours.
    pub fn move_start(&mut self, idx: usize, bar: u32) -> Result<(), TempoEditError> {
        if idx == 0 {
            return Err(TempoEditError::FirstSection);
        }
        if idx >= self.sections.len() {
            return Err(TempoEditError::NoSuchSection);
        }
        let lo = self.sections[idx - 1].start_bar;
        let hi = self.sections.get(idx + 1).map(|s| s.start_bar);
        if bar <= lo || hi.is_some_and(|h| bar >= h) {
            return Err(TempoEditError::OutOfOrder);
        }
        self.sections[idx].start_bar = bar;
        Ok(())
    }

    /// Compile for sample rate `sr` (call at publish/edit rate, never in RT).
    pub fn compile(&self, sr: u32) -> CompiledMap {
        let srf = sr as f64;
        let mut out: Vec<CSec> = Vec::with_capacity(self.sections.len());
        for (i, s) in self.sections.iter().enumerate() {
            // `spq_grid` = quantize::beat_samples (A1), `spq_tick` =
            // Pattern::spb (C1): the two legacy float orders, kept verbatim.
            let spq_grid = 60.0 * srf / s.bpm.max(1) as f64;
            let spq_tick = 60.0 / s.bpm.max(1) as f64 * srf;
            let (start_q, start_s_f) = match out.last() {
                None => (0.0, 0.0),
                Some(p) => {
                    let bars = (s.start_bar - self.sections[i - 1].start_bar) as f64;
                    let dq = bars * p.bar_q;
                    (p.start_q + dq, p.start_s_f + dq * p.spq_grid)
                }
            };
            let spb_beat = spq_grid * s.beat_q();
            out.push(CSec {
                bpm: s.bpm.max(1),
                start_bar: s.start_bar,
                start_q,
                start_s_f,
                start_s: start_s_f.round() as u64,
                spq_grid,
                spq_tick,
                beat_q: s.beat_q(),
                bar_q: s.bar_q(),
                bar_int: (spb_beat * s.num as f64).round().max(1.0) as u64,
                num: s.num,
                den: s.den,
                sub: s.sub,
            });
        }
        CompiledMap { sr, secs: out }
    }
}

/// One compiled section (all the numbers a lookup needs; no allocation).
#[derive(Clone, Copy, Debug, PartialEq)]
struct CSec {
    bpm: u32,
    start_bar: u32,
    /// Cumulative quarters at the section start (exact dyadic sum).
    start_q: f64,
    /// Exact (unrounded) start sample — drives the continuous q<->sample map.
    start_s_f: f64,
    /// `round(start_s_f)`: the integer sample the section's first bar edge
    /// sits on — drives section lookup by timeline position.
    start_s: u64,
    /// Samples per QUARTER, grid formula `60*sr/bpm` (== `beat_samples`).
    spq_grid: f64,
    /// Samples per quarter, tick formula `60/bpm*sr` (== `Pattern::spb`).
    spq_tick: f64,
    beat_q: f64,
    bar_q: f64,
    /// Integer bar length, the `bar_samples()` law (rounded, >= 1).
    bar_int: u64,
    num: u32,
    den: u32,
    sub: u32,
}

/// Position read-out: 0-based bar and beat, `frac` of the beat elapsed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarBeat {
    pub bar: u32,
    pub beat: u32,
    pub frac: f64,
    pub section: usize,
}

/// Which tier a grid line belongs to (the painter's brightness law:
/// bar > beat > snap).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridKind {
    Bar,
    Beat,
    Snap,
}

/// One vertical grid line: exact (unrounded) timeline sample, its tier, the
/// 0-based bar it belongs to and that bar's length in samples (the ruler
/// number gate reads it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridLine {
    pub s: f64,
    pub kind: GridKind,
    pub bar: u32,
    pub bar_span: f64,
}

/// v431: one piece of a PRESERVE RHYTHM audio warp — `in_len` source
/// samples play over `out_len` timeline samples (see
/// [`CompiledMap::warp_segments`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WarpSeg {
    pub in_len: u64,
    pub out_len: u64,
}

impl WarpSeg {
    /// Ratio ~1 (within a rounded sample): nothing to stretch.
    pub fn is_identity(&self) -> bool {
        self.in_len.abs_diff(self.out_len) <= 1
    }
}

/// A [`TempoMap`] compiled for one sample rate: immutable, binary-searched
/// (<= 64 entries), allocation-free on every lookup (RT-safe to read).
#[derive(Clone, Debug, PartialEq)]
pub struct CompiledMap {
    sr: u32,
    secs: Vec<CSec>,
}

impl CompiledMap {
    pub fn sample_rate(&self) -> u32 {
        self.sr
    }

    pub fn len(&self) -> usize {
        self.secs.len()
    }

    /// Never true (a compiled map always holds section 0).
    pub fn is_empty(&self) -> bool {
        self.secs.is_empty()
    }

    // ---- section lookup ------------------------------------------------

    /// Section containing timeline sample `s` (a boundary sample belongs to
    /// the section that STARTS there).
    pub fn section_at_sample(&self, s: u64) -> usize {
        self.secs
            .partition_point(|c| c.start_s <= s)
            .saturating_sub(1)
    }

    #[cfg(test)]
    /// Section containing measure `bar` (0-based).
    pub fn section_at_bar(&self, bar: u32) -> usize {
        self.secs
            .partition_point(|c| c.start_bar <= bar)
            .saturating_sub(1)
    }

    /// `(first sample, end sample)` of section `k`; the end is the next
    /// section's first sample, `None` for the last (unbounded) section.
    pub fn section_bounds(&self, k: usize) -> (u64, Option<u64>) {
        let k = k.min(self.secs.len() - 1);
        (self.secs[k].start_s, self.secs.get(k + 1).map(|c| c.start_s))
    }

    // ---- grid lines (the painters' one source) --------------------------

    /// v422 (tm-grid-ui): the vertical grid lines of every section that
    /// intersects the sample window `[lo, hi]` — the ONE enumeration the
    /// main-grid painter reads. A section's lines restart at ITS downbeat
    /// (`start_s_f`), step by ITS beat length (`spq_grid * beat_q`) and
    /// group into bars of ITS numerator; nothing is emitted at or past the
    /// next section's downbeat (that line is the next section's bar line).
    /// `pps` = pixels per sample (zoom): beat/bar lines need > 3 px per
    /// beat (the legacy painter's gate), snap lines > 4 px per step.
    /// `snap_denom` = the snap grid as a 1/N whole-note denominator (`None`
    /// = no sub-beat tier). Snap steps that land on a beat line are skipped
    /// (the beat line owns that x). Lines come out snap-first so a caller
    /// painting in order leaves bar over beat over snap, section by section.
    pub fn grid_lines(&self, lo: f64, hi: f64, pps: f64, snap_denom: Option<u32>) -> Vec<GridLine> {
        let mut out = Vec::new();
        for (k, c) in self.secs.iter().enumerate() {
            let end = self.secs.get(k + 1).map_or(f64::INFINITY, |n| n.start_s_f);
            if end <= lo || c.start_s_f > hi {
                continue;
            }
            let spb = c.spq_grid * c.beat_q;
            if spb * pps <= 3.0 {
                continue;
            }
            let num = c.num.max(1) as u64;
            let bar_span = spb * num as f64;
            let w0 = lo.max(c.start_s_f);
            let w1 = hi.min(end);
            if let Some(d) = snap_denom {
                let unit = c.spq_grid * crate::quantize::BEATS_PER_WHOLE as f64 / d.max(1) as f64;
                if unit * pps > 4.0 {
                    let j0 = (((w0 - c.start_s_f) / unit) as u64).saturating_sub(1);
                    let j1 = (((w1 - c.start_s_f) / unit) as u64) + 2;
                    for j in j0..j1.min(j0 + 8192) {
                        let s = c.start_s_f + j as f64 * unit;
                        if s >= end - 1e-6 {
                            break;
                        }
                        let on_beat = s - c.start_s_f;
                        let nb = (on_beat / spb).round();
                        if (on_beat - nb * spb).abs() < 1e-6 * spb.max(1.0) {
                            continue;
                        }
                        let bar = c.start_bar + ((on_beat / bar_span).floor().max(0.0) as u32);
                        out.push(GridLine { s, kind: GridKind::Snap, bar, bar_span });
                    }
                }
            }
            let b0 = (((w0 - c.start_s_f) / spb) as u64).saturating_sub(1);
            let b1 = (((w1 - c.start_s_f) / spb) as u64) + 2;
            for b in b0..b1.min(b0 + 4096) {
                let s = c.start_s_f + b as f64 * spb;
                if s >= end - 1e-6 {
                    break;
                }
                let is_bar = b % num == 0;
                out.push(GridLine {
                    s,
                    kind: if is_bar { GridKind::Bar } else { GridKind::Beat },
                    bar: c.start_bar + (b / num) as u32,
                    bar_span,
                });
            }
        }
        out
    }

    // ---- sample <-> quarter <-> tick (float-beat law, continuous) -------

    /// Timeline sample -> absolute quarters from bar 0. Continuous and
    /// monotone across section boundaries.
    pub fn samples_to_q(&self, s: f64) -> f64 {
        let k = self
            .secs
            .partition_point(|c| c.start_s_f <= s)
            .saturating_sub(1);
        let c = &self.secs[k];
        c.start_q + (s - c.start_s_f) / c.spq_grid
    }

    /// Absolute quarters from bar 0 -> timeline sample (inverse of
    /// [`Self::samples_to_q`]). One section: `q * beat_samples(sr, bpm)`.
    pub(crate) fn q_to_samples(&self, q: f64) -> f64 {
        let k = self
            .secs
            .partition_point(|c| c.start_q <= q)
            .saturating_sub(1);
        let c = &self.secs[k];
        c.start_s_f + (q - c.start_q) * c.spq_grid
    }

    /// Timeline sample -> absolute MIDI ticks from bar 0 (`q * PPQ`).
    pub fn samples_to_ticks(&self, s: f64) -> f64 {
        self.samples_to_q(s) * PPQ_F
    }

    /// Absolute MIDI ticks from bar 0 -> timeline sample.
    pub fn ticks_to_samples(&self, ticks: f64) -> f64 {
        self.q_to_samples(ticks / PPQ_F)
    }

    /// Bar/beat read-out (replaces `pos_label`'s maths). The bar counter
    /// continues across sections (`start_bar` + bars into the section) and
    /// the beat restarts at every section's downbeat.
    pub fn bar_beat(&self, s: u64) -> BarBeat {
        let k = self.section_at_sample(s);
        let c = &self.secs[k];
        let spb_beat = c.spq_grid * c.beat_q;
        // The integer start can sit up to 0.5 sample before the exact one.
        let local = ((s as f64 - c.start_s_f) / spb_beat).max(0.0);
        let num = c.num as f64;
        let bars_in = (local / num).floor();
        let in_bar = local % num;
        BarBeat {
            bar: c.start_bar.saturating_add(bars_in as u32),
            beat: in_bar.floor() as u32,
            frac: in_bar - in_bar.floor(),
            section: k,
        }
    }

    /// v1340: the first sample [`Self::bar_beat`] reads as 0-based `bar`
    /// (the inverse of the read-out, on the ruler's exact bar line).
    pub fn bar_start(&self, bar: u32) -> u64 {
        let k = self
            .secs
            .partition_point(|c| c.start_bar <= bar)
            .saturating_sub(1);
        let c = &self.secs[k];
        let bar_len = c.num as f64 * c.beat_q * c.spq_grid;
        let s = (c.start_s_f + bar.saturating_sub(c.start_bar) as f64 * bar_len).ceil() as u64;
        // Float error can leave `ceil` a hair short of the line.
        s + u64::from(self.bar_beat(s).bar < bar)
    }

    // ---- integer-bar law ------------------------------------------------

    #[cfg(test)]
    /// Bar length (samples) in the section containing `s` — the
    /// `App::bar_samples()` law (rounded to an integer, >= 1).
    pub fn bar_len_at(&self, s: u64) -> u64 {
        self.secs[self.section_at_sample(s)].bar_int
    }

    /// Sample of bar edge `j` (0 = the section's downbeat) of section `k`,
    /// clamped to the section end so edges never pass the next downbeat.
    pub fn bar_edge(&self, k: usize, j: u64) -> u64 {
        let k = k.min(self.secs.len() - 1);
        let c = &self.secs[k];
        let e = c.start_s.saturating_add(j.saturating_mul(c.bar_int));
        match self.secs.get(k + 1) {
            Some(n) => e.min(n.start_s),
            None => e,
        }
    }

    #[cfg(test)]
    /// First bar edge at or after `s` (== `s` when it sits on one). Across a
    /// section end it is the next section's downbeat.
    pub fn bar_edge_at_or_after(&self, s: u64) -> u64 {
        let k = self.section_at_sample(s);
        let c = &self.secs[k];
        let j = (s - c.start_s).div_ceil(c.bar_int);
        self.bar_edge(k, j)
    }

    #[cfg(test)]
    /// Round `s` up to a bar edge (project-length padding; one section =
    /// `quantize::round_up_to(s, bar_samples)`).
    pub fn round_up_to_bar(&self, s: u64) -> u64 {
        self.bar_edge_at_or_after(s)
    }

    // ---- grid units -----------------------------------------------------

    /// Grid step of `1/denom` of a whole note at `s` (== `unit_samples_denom`
    /// for one section; independent of the section's `den`).
    pub(crate) fn unit_at(&self, s: u64, denom: u32) -> f64 {
        let c = &self.secs[self.section_at_sample(s)];
        c.spq_grid * crate::quantize::BEATS_PER_WHOLE as f64 / denom.max(1) as f64
    }

    #[cfg(test)]
    /// True when a `1/denom` step is at least one sample long at `s`.
    pub fn denominator_fits_at(&self, s: u64, denom: u32) -> bool {
        self.unit_at(s, denom) >= 1.0
    }

    /// Snap `s` to the nearest `1/denom` grid line of ITS section (grid lines
    /// restart at each section's downbeat), never past the section end.
    /// One section = `quantize::snap_start(s, unit_samples_denom(..))`.
    pub fn snap(&self, s: u64, denom: u32) -> u64 {
        let k = self.section_at_sample(s);
        let c = &self.secs[k];
        let unit = self.unit_at(s, denom);
        let snapped = c.start_s + crate::quantize::snap_start(s - c.start_s, unit);
        match self.secs.get(k + 1) {
            Some(n) => snapped.min(n.start_s),
            None => snapped,
        }
    }

    // ---- tick domain: relative walk (PRESERVE RHYTHM MIDI) -------------

    /// Sample at which a note `ticks` into a clip that starts at `clip_pos`
    /// sounds, WALKING the ticks through the sections (design § 6.2): ticks
    /// convert at the current section's `spq_tick`; when the span would pass
    /// the section end only the ticks that fit are consumed and the rest
    /// continue at the next section's tempo. A clip that never crosses a
    /// boundary is `clip_pos + round(spq_tick * t / PPQ)` — bit-identical to
    /// `Pattern::ticks_to_samples` when the pattern tempo is the section's.
    pub fn walk_ticks(&self, clip_pos: u64, ticks: u32) -> u64 {
        let mut k = self.section_at_sample(clip_pos);
        let mut cur = clip_pos;
        let mut rem = ticks as f64;
        loop {
            let c = &self.secs[k];
            let span = c.spq_tick * rem / PPQ_F;
            let Some(n) = self.secs.get(k + 1) else {
                return cur + span.round() as u64;
            };
            let avail = n.start_s.saturating_sub(cur);
            if span.round() as u64 <= avail {
                return cur + span.round() as u64;
            }
            // Consume the ticks that fit, hop to the next downbeat.
            rem -= avail as f64 * PPQ_F / c.spq_tick;
            cur = n.start_s;
            k += 1;
            if rem <= 0.0 {
                return cur;
            }
        }
    }

    /// Length in samples of `len_ticks` of content starting at `clip_pos`
    /// ([`Self::walk_ticks`] minus the start).
    pub fn walk_len(&self, clip_pos: u64, len_ticks: u32) -> u64 {
        self.walk_ticks(clip_pos, len_ticks) - clip_pos
    }

    /// v420 (design § 8): the `SyncInfoV1` triple at timeline sample `s` —
    /// `(bpm of the playing section, bar length in quarters, continuous
    /// quarter position)`. ABI unchanged: for den = 4 the fields mean what
    /// they always did.
    pub fn sync_at(&self, s: u64) -> (f64, f64, f64) {
        let c = &self.secs[self.section_at_sample(s)];
        (c.bpm as f64, c.bar_q, self.samples_to_q(s as f64))
    }

    /// v431 (tm-toggle-audio, design § 6.2/§ 7): bpm of the section that
    /// contains timeline sample `s`.
    pub fn bpm_at(&self, s: u64) -> u32 {
        self.secs[self.section_at_sample(s)].bpm
    }

    /// v431: how PRESERVE RHYTHM warps an audio clip. `src_len` source
    /// samples recorded at `native_bpm` start at timeline sample `start`;
    /// their BEAT length is the invariant, so each tempo section the clip
    /// passes through maps `in_len` source samples onto `out_len` timeline
    /// samples (`out/in = native_bpm / section bpm`). Cumulative lengths
    /// are rounded, so the segments sum EXACTLY to `src_len` and to the
    /// rounded total wall-clock length. A clip that stays in sections of
    /// its native tempo comes out as ratio-1 segments (callers skip the
    /// bake). Pure, allocation only for the returned vec.
    pub fn warp_segments(&self, start: u64, src_len: u64, native_bpm: u32) -> Vec<WarpSeg> {
        let mut out = Vec::new();
        if src_len == 0 {
            return out;
        }
        let spq_n = 60.0 * self.sr as f64 / native_bpm.max(1) as f64;
        let q0 = self.samples_to_q(start as f64);
        let s0 = self.q_to_samples(q0);
        let q_end = q0 + src_len as f64 / spq_n;
        let mut k = self
            .secs
            .partition_point(|c| c.start_q <= q0)
            .saturating_sub(1);
        let (mut cum_in, mut cum_out) = (0u64, 0u64);
        loop {
            let seg_end_q = match self.secs.get(k + 1) {
                Some(n) if n.start_q < q_end => n.start_q,
                _ => q_end,
            };
            let last = seg_end_q >= q_end;
            let end_in = if last {
                src_len
            } else {
                (((seg_end_q - q0) * spq_n).round() as u64).min(src_len)
            };
            let end_out = (self.q_to_samples(seg_end_q) - s0).round().max(0.0) as u64;
            if end_in > cum_in || end_out > cum_out {
                out.push(WarpSeg {
                    in_len: end_in.saturating_sub(cum_in),
                    out_len: end_out.saturating_sub(cum_out),
                });
                cum_in = end_in.max(cum_in);
                cum_out = end_out.max(cum_out);
            }
            if last {
                break;
            }
            k += 1;
        }
        out
    }

    /// v1380: the beat unit the engine's one-tempo paths add to their bpm /
    /// beats atomics: a lone section's denominator (4 for a multi-section
    /// map, whose paths read [`Self::meter_of`]).
    pub fn lone_den(&self) -> u32 {
        match self.secs.as_slice() {
            [only] => only.den,
            _ => 4,
        }
    }

    /// `(num, den, sub)` of section `k` (what a click/accent grid needs).
    pub fn meter_of(&self, k: usize) -> (u32, u32, u32) {
        let c = &self.secs[k.min(self.secs.len() - 1)];
        (c.num, c.den, c.sub)
    }
}

/// v420 (card t_a5702a9a, design § 6.2/§ 8): the engine's tick->sample
/// context for MIDI clip staging. `legacy()` (no map, or a map with ONE
/// section) is byte-for-byte today's `Pattern::ticks_to_samples` at the
/// pattern's own authored bpm (PRESERVE TIME). A multi-section map WALKS
/// the clip's ticks from its start through the sections (relative-walk
/// law): notes compress/stretch with the grid across a tempo change and the
/// clip's wall-clock length follows. `Copy`, allocation-free (RT-safe).
///
/// Cut handling: `Clip.cut` is samples of pattern time; the walk starts at
/// `cl.pos` with the cut converted to ticks at the pattern's own bpm, and
/// `at` / `len_of` / `alen` count PATTERN samples (cut included).
/// v3130: [`Self::place`] and [`Self::place_note`] turn those into timeline
/// samples. They alone apply the clip's trim, position and stretch, so every
/// reader of a MIDI clip agrees on them.
/// v429: the per-clip Time/Rhythm toggle gates this — only `Rhythm` clips
/// walk the map; `Time` clips (default) stay on the legacy path.
#[derive(Clone, Copy)]
pub struct TickCtx<'a> {
    map: Option<&'a CompiledMap>,
}

impl<'a> TickCtx<'a> {
    /// The pre-tempo-map behavior (pattern bpm only).
    pub const fn legacy() -> Self {
        TickCtx { map: None }
    }

    /// Context for a published map at the engine sample rate `sr`: a
    /// missing map, a one-section map, or a map compiled for another rate
    /// all degrade to [`Self::legacy`].
    pub fn new(map: Option<&'a CompiledMap>, sr: u32) -> Self {
        match map {
            Some(m) if m.len() > 1 && m.sample_rate() == sr => TickCtx { map: Some(m) },
            _ => TickCtx { map: None },
        }
    }

    /// True when ticks are walked through a multi-section map.
    pub fn follows_map(&self) -> bool {
        self.map.is_some()
    }

    /// v429 (tm-toggle-midi): the map this CLIP walks. Only a `Rhythm` clip
    /// follows the map; a `Time` clip (the default and every legacy clip)
    /// keeps the pattern's own authored bpm — today's code path, byte for
    /// byte, whatever the map says.
    fn map_for(&self, cl: &crate::arrange::Clip) -> Option<&'a CompiledMap> {
        match cl.follow {
            Follow::Rhythm => self.map,
            Follow::Time => None,
        }
    }

    fn cut_ticks(pat: &crate::midipat::Pattern, cl: &crate::arrange::Clip, sr: u32) -> u32 {
        if cl.cut == 0 {
            0
        } else {
            pat.samples_to_ticks(cl.cut, sr)
        }
    }

    /// Pattern-relative sample of tick `ticks` for clip `cl`; `0` for
    /// ticks before the clip's cut ([`Self::place`] drops those).
    fn at(
        &self,
        pat: &crate::midipat::Pattern,
        cl: &crate::arrange::Clip,
        ticks: u32,
        sr: u32,
    ) -> u64 {
        let Some(m) = self.map_for(cl) else {
            return pat.ticks_to_samples(ticks, sr);
        };
        let ct = Self::cut_ticks(pat, cl, sr);
        if ticks < ct {
            return 0;
        }
        cl.cut + m.walk_len(cl.pos, ticks - ct)
    }

    /// Wall-clock length of a note `len` ticks long starting at tick
    /// `start` (a note straddling a section boundary spans both tempos).
    fn len_of(
        &self,
        pat: &crate::midipat::Pattern,
        cl: &crate::arrange::Clip,
        start: u32,
        len: u32,
        sr: u32,
    ) -> u64 {
        let Some(m) = self.map_for(cl) else {
            return pat.ticks_to_samples(len, sr);
        };
        let ct = Self::cut_ticks(pat, cl, sr);
        let a = m.walk_ticks(cl.pos, start.saturating_sub(ct));
        let b = m.walk_ticks(cl.pos, start.saturating_add(len).saturating_sub(ct));
        b - a
    }

    /// v3130: timeline sample where clip `cl` plays tick `ticks`. `None` when
    /// it is trimmed away or not before the clip's end. `span` is the clip's
    /// [`crate::arrange::Clip::span`].
    pub fn place(
        &self,
        pat: &crate::midipat::Pattern,
        cl: &crate::arrange::Clip,
        ticks: u32,
        span: u64,
        sr: u32,
    ) -> Option<u64> {
        let src = self.at(pat, cl, ticks, sr).checked_sub(cl.cut)?;
        let off = cl.stretch.to_timeline(src);
        (off < span).then(|| cl.pos.saturating_add(off))
    }

    /// v3130: [`Self::place`] for a note: where it starts on the timeline and
    /// how long it lasts there (at least one sample). Notes that touch in the
    /// pattern still touch in a stretched clip.
    pub fn place_note(
        &self,
        pat: &crate::midipat::Pattern,
        cl: &crate::arrange::Clip,
        note: &crate::midipat::Note,
        span: u64,
        sr: u32,
    ) -> Option<(u64, u64)> {
        let on = self.place(pat, cl, note.start, span, sr)?;
        let len = self.len_of(pat, cl, note.start, note.len, sr);
        let src_end = self.at(pat, cl, note.start, sr) - cl.cut + len;
        let end = cl.pos.saturating_add(cl.stretch.to_timeline(src_end));
        Some((on, end.saturating_sub(on).max(1)))
    }

    /// Pattern-relative end sample of the whole pattern for clip `cl`
    /// (the `avail` the clip span/fade law is built on).
    pub fn alen(&self, pat: &crate::midipat::Pattern, cl: &crate::arrange::Clip, sr: u32) -> u64 {
        let Some(m) = self.map_for(cl) else {
            return pat.len_samples(sr);
        };
        let ct = Self::cut_ticks(pat, cl, sr);
        if pat.len_ticks <= ct {
            return pat.len_samples(sr);
        }
        cl.cut + m.walk_len(cl.pos, pat.len_ticks - ct)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::midipat::Pattern;
    use crate::quantize;

    const RATES: [u32; 3] = [44_100, 48_000, 96_000];

    fn three() -> TempoMap {
        // 4/4 @ 120 x 4 bars | 3/4 @ 90 x 2 bars | 6/8 @ 150 onward.
        let mut m = TempoMap::single(120, 4, 3);
        let b = m.insert(4).unwrap();
        m.set(b, 90, 3, 4, 3).unwrap();
        let c = m.insert(6).unwrap();
        m.set(c, 150, 6, 8, 2).unwrap();
        m
    }

    /// D4: one section == today's maths, bit for bit (bpm 20..=300 x sr x sub).
    #[test]
    fn v407_tempo_single_section_is_bit_identical_to_legacy() {
        for &sr in &RATES {
            for bpm in 20..=300u32 {
                for &num in &[1u32, 3, 4, 7, 16] {
                    let m = TempoMap::single(bpm, num, 4).compile(sr);
                    let spb = quantize::beat_samples(sr, bpm);
                    // q <-> sample (float-beat law == beat_samples).
                    for &q in &[0.0f64, 1.0, 3.5, 17.25, 1000.0] {
                        assert_eq!(m.q_to_samples(q).to_bits(), (q * spb).to_bits());
                    }
                    for &s in &[0u64, 1, 12_345, 987_654] {
                        assert_eq!(m.samples_to_q(s as f64).to_bits(), (s as f64 / spb).to_bits());
                    }
                    // integer bar law (B3) + round-up (B11).
                    let bar = (spb * num as f64).round().max(1.0) as u64;
                    for &s in &[0u64, 1, bar - 1, bar, bar + 1, 7 * bar + 3, 987_654] {
                        assert_eq!(m.bar_len_at(s), bar);
                        assert_eq!(m.round_up_to_bar(s), quantize::round_up_to(s, bar));
                    }
                    // grid units (A3/A2) + fits (A4) + snap (A5).
                    for &n in &[1u32, 4, 8, 12, 16, 24, 32, 7, 1024] {
                        let u = quantize::unit_samples_denom(sr, bpm, n);
                        assert_eq!(m.unit_at(5, n).to_bits(), u.to_bits());
                        assert_eq!(m.denominator_fits_at(5, n), quantize::denominator_fits(sr, bpm, n));
                        for &s in &[0u64, 17, 12_345, 987_654] {
                            assert_eq!(m.snap(s, n), quantize::snap_start(s, u));
                        }
                    }
                    for &steps in &[1u32, 2, 3, 4, 6, 8] {
                        assert_eq!(
                            m.unit_at(0, quantize::denom_of_steps(steps)).to_bits(),
                            quantize::unit_samples_denom(sr, bpm, quantize::denom_of_steps(steps)).to_bits()
                        );
                    }
                    // tick domain (C1/C2): walk == Pattern::ticks_to_samples.
                    let mut pat = Pattern::new(bpm as u16);
                    pat.bpm = bpm as u16;
                    for &t in &[0u32, 1, 479, 480, 1920, 77_777] {
                        assert_eq!(m.walk_ticks(0, t), pat.ticks_to_samples(t, sr));
                        let pos = 54_321u64;
                        assert_eq!(m.walk_ticks(pos, t), pos + pat.ticks_to_samples(t, sr));
                    }
                }
            }
        }
    }

    /// pos_label's maths (B9) is reproduced by `bar_beat` for one section.
    #[test]
    fn v407_tempo_single_section_bar_beat_matches_pos_label() {
        for &sr in &RATES {
            for &(bpm, num) in &[(120u32, 4u32), (97, 7), (300, 3), (20, 16), (133, 1)] {
                let m = TempoMap::single(bpm, num, 1).compile(sr);
                let beats = quantize::beat_samples(sr, bpm);
                for s in (0..2_000_000u64).step_by(7919) {
                    let total = s as f64 / beats;
                    let numf = num as f64;
                    let want_bar = (total / numf).floor() as u32;
                    let want_beat = (total % numf).floor() as u32;
                    let bb = m.bar_beat(s);
                    assert_eq!((bb.bar, bb.beat, bb.section), (want_bar, want_beat, 0));
                    assert!((0.0..1.0).contains(&bb.frac));
                }
            }
        }
    }

    /// Three sections, different bpm/num/den: piecewise round trips.
    #[test]
    fn v407_tempo_three_sections_round_trip_and_monotone() {
        for &sr in &RATES {
            let c = three().compile(sr);
            assert_eq!(c.len(), 3);
            let mut prev_q = f64::NEG_INFINITY;
            let mut s = 0.0f64;
            let end = c.q_to_samples(60.0);
            while s < end {
                let q = c.samples_to_q(s);
                assert!(q > prev_q || s == 0.0, "monotone at {s}");
                prev_q = q;
                let back = c.q_to_samples(q);
                assert!((back - s).abs() < 1e-6, "sample round trip {s} -> {q} -> {back}");
                // ticks wrap the same map.
                let t = c.samples_to_ticks(s);
                assert!((c.ticks_to_samples(t) - s).abs() < 1e-6);
                s += 4_097.3;
            }
            // q round trip from the other side.
            let mut q = 0.0f64;
            while q < 60.0 {
                let s = c.q_to_samples(q);
                assert!((c.samples_to_q(s) - q).abs() < 1e-9, "q round trip {q}");
                q += 0.37;
            }
        }
    }

    /// Edge cases AT the boundaries: the downbeat belongs to the new section,
    /// q is continuous, the bar counter runs on, the beat restarts.
    #[test]
    fn v407_tempo_boundaries_belong_to_the_new_section() {
        let sr = 48_000u32;
        let c = three().compile(sr);
        // Section 1 starts after 4 bars of 4/4 @ 120 = 8 s exactly.
        let b1 = (4.0 * 4.0 * quantize::beat_samples(sr, 120)).round() as u64;
        assert_eq!(c.section_bounds(0), (0, Some(b1)));
        assert_eq!(c.section_at_sample(b1 - 1), 0);
        assert_eq!(c.section_at_sample(b1), 1);
        assert_eq!(c.section_at_bar(3), 0);
        assert_eq!(c.section_at_bar(4), 1);
        assert_eq!(c.section_at_bar(5), 1);
        assert_eq!(c.section_at_bar(6), 2);
        assert_eq!(c.section_at_bar(9999), 2);
        // Section 1 = 2 bars of 3/4 @ 90 = 6 quarters at 60*48000/90 each.
        let (s2, e2) = c.section_bounds(2);
        assert_eq!(e2, None);
        let want_s2 = (4.0 * 4.0 * quantize::beat_samples(sr, 120)
            + 6.0 * quantize::beat_samples(sr, 90))
        .round() as u64;
        assert_eq!(s2, want_s2);
        // Bar/beat: last beat of section 0, first beat of 1, bar counter runs.
        let last = c.bar_beat(b1 - 1);
        assert_eq!((last.bar, last.beat), (3, 3));
        let first = c.bar_beat(b1);
        assert_eq!((first.bar, first.beat, first.section), (4, 0, 1));
        assert!(first.frac < 1e-3);
        let sec2 = c.bar_beat(s2);
        assert_eq!((sec2.bar, sec2.beat, sec2.section), (6, 0, 2));
        // Continuity of q across the boundary (no jump, no gap).
        let q_before = c.samples_to_q(c.q_to_samples(16.0) - 1e-6);
        assert!((q_before - 16.0).abs() < 1e-6);
        assert_eq!(c.samples_to_q(b1 as f64).round(), 16.0);
        // 6/8 section: bar = 6 eighths = 3 quarters.
        assert!((c.samples_to_q(c.q_to_samples(25.0 + 3.0)) - 28.0).abs() < 1e-9);
        // Bar edges never pass the next downbeat; edge-at-or-after crosses it.
        assert_eq!(c.bar_edge(0, 4), b1);
        assert_eq!(c.bar_edge(0, 99), b1);
        assert_eq!(c.bar_edge_at_or_after(b1), b1);
        assert_eq!(c.bar_edge_at_or_after(b1 - 1), b1);
        assert_eq!(c.round_up_to_bar(0), 0);
        assert_eq!(c.bar_len_at(0), (4.0 * quantize::beat_samples(sr, 120)).round() as u64);
        assert_eq!(c.bar_len_at(b1), (3.0 * quantize::beat_samples(sr, 90)).round() as u64);
        assert_eq!(
            c.bar_len_at(s2),
            (3.0 * quantize::beat_samples(sr, 150)).round() as u64,
            "6/8 bar = 3 quarters at 150"
        );
    }

    /// Snap restarts at each downbeat and never leaks past the section end.
    #[test]
    fn v407_tempo_snap_is_section_local() {
        let sr = 44_100u32;
        let c = three().compile(sr);
        let (b1, _) = c.section_bounds(1);
        // Just before the boundary, snapping to 1/1 (a whole note = one 4/4
        // bar) rounds UP, but the section end clamps it to the downbeat.
        assert_eq!(c.snap(b1 - 1, 1), b1);
        // Inside section 1 the grid starts AT the boundary, not at 0.
        let u1 = c.unit_at(b1, 16);
        assert_eq!(c.snap(b1 + 3, 16), b1);
        let near = b1 + (u1 * 2.0).round() as u64 + 2;
        assert_eq!(c.snap(near, 16), b1 + (u1 * 2.0).round() as u64);
        // A unit is per section: 90 bpm unit > 150 bpm unit.
        let (b2, _) = c.section_bounds(2);
        assert!(c.unit_at(b1, 16) > c.unit_at(b2, 16));
        assert!(c.denominator_fits_at(b2, 16));
    }

    /// The grid is anchored at the section's OWN downbeat: with a boundary
    /// that is NOT a whole multiple of the new section's unit (1 bar of 4/4
    /// @120 then @100: 88200 / 6615 = 13.33 units), snapping must land on
    /// `boundary + i*unit`, not on a multiple of the unit from sample 0.
    #[test]
    fn v407_tempo_snap_anchors_at_unaligned_downbeat() {
        let sr = 44_100u32;
        let mut m = TempoMap::single(120, 4, 1);
        let i = m.insert(1).unwrap();
        m.set(i, 100, 4, 4, 1).unwrap();
        let c = m.compile(sr);
        let (b1, _) = c.section_bounds(1);
        let u = c.unit_at(b1, 16);
        assert!((b1 as f64 / u).fract().abs() > 0.1, "boundary must be unaligned");
        let want = b1 + (u * 3.0).round() as u64;
        assert_eq!(c.snap(want + 2, 16), want);
        assert_eq!(c.snap(b1 + 1, 16), b1);
        assert_ne!(
            quantize::snap_start(want + 2, u),
            want,
            "a from-zero grid would miss the section-local line"
        );
    }

    /// Relative walk: a clip crossing a boundary changes tempo mid-clip; one
    /// that never crosses matches the legacy conversion.
    #[test]
    fn v407_tempo_walk_crosses_sections() {
        let sr = 48_000u32;
        let c = three().compile(sr);
        let (b1, _) = c.section_bounds(1);
        // Inside section 0 (120 bpm): same as the legacy spb.
        let pat = Pattern::new(120);
        assert_eq!(c.walk_ticks(0, 1920), pat.ticks_to_samples(1920, sr));
        // Start 1 quarter (480 ticks) before the boundary, walk 3 quarters:
        // 1 quarter at 120 bpm, then 2 quarters at 90 bpm.
        let pos = b1 - (quantize::beat_samples(sr, 120).round() as u64);
        let end = c.walk_ticks(pos, 3 * 480);
        let want = pos as f64 + (b1 - pos) as f64 + 2.0 * (60.0 / 90.0 * sr as f64);
        assert!((end as f64 - want).abs() <= 1.5, "end {end} want {want}");
        assert_eq!(c.walk_len(pos, 3 * 480), end - pos);
        // Zero ticks = the start; ticks that exactly fit end on the boundary.
        assert_eq!(c.walk_ticks(pos, 0), pos);
        let fit = c.walk_ticks(pos, 480);
        assert!(fit.abs_diff(b1) <= 1);
        // A walk is monotone in ticks.
        let mut last = 0;
        for t in (0..20_000u32).step_by(333) {
            let w = c.walk_ticks(pos, t);
            assert!(w >= last);
            last = w;
        }
    }

    /// Later sections never move an earlier boundary (compile is idempotent
    /// and prefix-stable).
    #[test]
    fn v407_tempo_compile_is_prefix_stable_and_idempotent() {
        let sr = 44_100u32;
        let a = three();
        assert_eq!(a.compile(sr), a.compile(sr));
        let mut b = a.clone();
        b.set(2, 200, 5, 4, 1).unwrap();
        b.insert(40).unwrap();
        let (ca, cb) = (a.compile(sr), b.compile(sr));
        for k in 0..2 {
            assert_eq!(ca.section_bounds(k).0, cb.section_bounds(k).0);
            assert_eq!(ca.section_bounds(k).1, cb.section_bounds(k).1);
        }
        assert_eq!(ca.section_bounds(2).0, cb.section_bounds(2).0);
    }

    /// Edit fns: inherit, refuse, repair.
    #[test]
    fn v407_tempo_edit_ops_and_repair() {
        let mut m = TempoMap::single(100, 5, 2);
        assert_eq!(m.insert(0), Err(TempoEditError::FirstSection));
        let i = m.insert(8).unwrap();
        assert_eq!(m.sections()[i], TempoSection { start_bar: 8, bpm: 100, num: 5, den: 4, sub: 2 });
        assert_eq!(m.insert(8), Err(TempoEditError::BarTaken));
        let j = m.insert(4).unwrap();
        assert_eq!((i, j), (1, 1), "later insert shifts the index");
        assert_eq!(m.sections().iter().map(|s| s.start_bar).collect::<Vec<_>>(), [0, 4, 8]);
        assert_eq!(m.move_start(1, 8), Err(TempoEditError::OutOfOrder));
        assert_eq!(m.move_start(1, 0), Err(TempoEditError::OutOfOrder));
        m.move_start(1, 7).unwrap();
        assert_eq!(m.move_start(0, 3), Err(TempoEditError::FirstSection));
        assert_eq!(m.remove(0), Err(TempoEditError::FirstSection));
        assert_eq!(m.remove(9), Err(TempoEditError::NoSuchSection));
        m.set(1, 9999, 99, 3, 99).unwrap();
        assert_eq!(m.sections()[1], TempoSection { start_bar: 7, bpm: 300, num: 16, den: 4, sub: 16 });
        m.remove(1).unwrap();
        assert_eq!(m.len(), 2);
        // Cap.
        let mut full = TempoMap::single(120, 4, 1);
        for b in 1..MAX_SECTIONS as u32 {
            full.insert(b).unwrap();
        }
        assert_eq!(full.insert(500), Err(TempoEditError::Full));
        // Repair: unsorted, duplicate bars, section 0 off bar 0, out of range.
        let bad = vec![
            TempoSection { start_bar: 9, bpm: 5, num: 0, den: 3, sub: 0 },
            TempoSection { start_bar: 2, bpm: 90, num: 3, den: 8, sub: 2 },
            TempoSection { start_bar: 2, bpm: 77, num: 3, den: 8, sub: 2 },
        ];
        let fb = TempoSection { start_bar: 0, bpm: 120, num: 4, den: 4, sub: 1 };
        let r = TempoMap::from_sections(bad, fb);
        assert_eq!(r.sections()[0].start_bar, 0, "section 0 pinned to bar 0");
        assert_eq!(r.sections()[0].bpm, 90);
        assert_eq!(r.sections()[1], TempoSection { start_bar: 9, bpm: 20, num: 1, den: 4, sub: 1 });
        assert_eq!(r.len(), 2);
        assert_eq!(TempoMap::from_sections(vec![], fb).sections(), &[fb]);
        assert_eq!(r.index_at_bar(8), 0);
        assert_eq!(r.index_at_bar(9), 1);
    }

    /// v700: the lookup/round-up/fit helpers kept only as the single-section
    /// bit-identity oracle (design 3.3 table) have ZERO production callers;
    /// they stay compiled for tests only, so a new prod caller fails to
    /// build instead of silently reviving a second grid-math path.
    #[test]
    fn v700_tempo_oracle_helpers_are_test_only() {
        let src = include_str!("tempo.rs");
        let cut = src.find(concat!("\n#[cfg(", "test)]\nmod tests")).expect("tests mod");
        let prod: Vec<&str> = src[..cut].lines().collect();
        for name in [
            "index_at_bar",
            "section_at_bar",
            "bar_len_at",
            "bar_edge_at_or_after",
            "round_up_to_bar",
            "denominator_fits_at",
        ] {
            let needle = format!("fn {name}(");
            let i = prod
                .iter()
                .position(|l| l.contains(&needle))
                .unwrap_or_else(|| panic!("{name} def present"));
            let mut j = i;
            while prod[j - 1].trim_start().starts_with("///") {
                j -= 1;
            }
            assert_eq!(
                prod[j - 1].trim(),
                concat!("#[cfg(", "test)]"),
                "{name} must stay cfg(test)-gated (zero prod callers)"
            );
        }
    }
}
