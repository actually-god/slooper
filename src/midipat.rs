//! MIDI pattern assets.
//!
//! A *pattern* is a named bundle of musical events — notes (with per-note
//! pressure), control changes and channel pressure — stored in ticks
//! (pulses-per-quarter, PPQ) with an embedded tempo, so it is sample-rate
//! and frame-rate independent. Patterns are saved as Standard MIDI Files
//! (format 0) so they round-trip with any external editor; the clip
//! timeline still addresses them in samples via
//! [`Pattern::ticks_to_samples`].
//!
//! The clip model treats a pattern exactly like an audio asset: asset id →
//! pattern, clip `pos`/`cut`/`play_len` in samples. The engine bounces or
//! renders them live through the track's synth.

use std::path::Path;

/// Ticks per quarter note every pattern uses (SMF's universal default).
pub const PPQ: u16 = 480;
/// Longest note length the piano roll remembers (1024 whole notes), so a
/// hand-edited config cannot overflow a note's end.
pub const MAX_NOTE_TICKS: u32 = 1024 * 4 * PPQ as u32;

/// One note: start/length in ticks, MIDI pitch/velocity/channel, and a
/// per-note pressure byte (channel aftertouch captured while the note was
/// held; 0 = untouched).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
    pub ch: u8,
    pub note: u8,
    pub vel: u8,
    pub press: u8,
    pub start: u32,
    pub len: u32,
    /// v101 (pb-2): index into [`Pattern::note_bends`] — the in-roll
    /// pitch curve drawn ON this note (spec docs/SAMPLER-PITCH.md § 5).
    /// Field-owned handle (NOT positional): moves/clones with the note;
    /// `merged_with` must offset the other pattern's handles.
    pub bend: Option<u32>,
}

/// v308: what [`Pattern::resolve_same_pitch_overlaps`] changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OverlapFix {
    /// Earlier notes shortened to end where a later same-pitch note starts.
    pub trimmed: usize,
    /// Notes dropped because a newer one sits on the same (ch, pitch, start).
    pub removed: usize,
    /// Distinct pitches touched (ascending) — names the echo.
    pub pitches: Vec<u8>,
    /// Old index -> new index (`None` = removed); empty unless `removed > 0`.
    pub remap: Vec<Option<usize>>,
}

impl OverlapFix {
    pub fn any(&self) -> bool {
        self.trimmed + self.removed > 0
    }

    /// Status-echo clause, e.g. `trimmed 1 overlapping C3 note` /
    /// `trimmed 2 overlapping notes (C3, E3)`; empty when nothing changed.
    pub fn echo(&self) -> String {
        if !self.any() {
            return String::new();
        }
        let names: Vec<String> = self.pitches.iter().map(|p| crate::midi::note_name(*p)).collect();
        let (verb, k) = match (self.trimmed, self.removed) {
            (t, 0) => ("trimmed", t),
            (0, r) => ("replaced", r),
            (t, r) => ("trimmed/replaced", t + r),
        };
        if names.len() == 1 {
            format!("{verb} {k} overlapping {} note{}", names[0], if k == 1 { "" } else { "s" })
        } else {
            format!("{verb} {k} overlapping notes ({})", names.join(", "))
        }
    }
}

/// A timed controller change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cc {
    pub ch: u8,
    pub num: u8,
    pub val: u8,
    pub at: u32,
}

/// A timed channel-pressure (0xD) message.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Press {
    pub ch: u8,
    pub val: u8,
    pub at: u32,
}

/// A timed pitch-bend (0xE) message, v42/MPE. `val` is the raw 14-bit
/// unsigned value (0..=16383, center 8192) — exactly what the VST3 host
/// shim hands plugins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bend {
    pub ch: u8,
    pub val: u16,
    pub at: u32,
}

/// v52 R6: ONE editable pitch-bend segment — a glide from (t0,v0) to
/// (t1,v1), velocities in SEMITONES (x100 fixed point in the file),
/// `curve` −100..100 warps the value ramp: value = lerp(v0,v1,s'), where
/// s' = s + c·s(1−s), c = curve/100 (positive bulges EARLY — ease-out,
/// negative sags — ease-in; the warp is monotonic for |c| ≤ 1).
/// Segments are the EDITABLE source of truth; `Pattern::bake_bends`
/// samples them into the standard 14-bit `bends` lane the engine, the
/// VST shim and every external editor already understand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BendSeg {
    pub t0: u32,
    pub v0: f32,
    pub t1: u32,
    pub v1: f32,
    pub curve: f32,
}

/// Full-scale semitone span of a baked bend (standard receivers map the
/// 14-bit range to ±2 st; the raw value is scale-only, 12 st is our
/// editor's full deflection so glides of a whole octave reach full scale).
pub const BEND_FULL_ST: f32 = 12.0;

/// Bake one segment into raw 14-bit bends (dense: every `step` ticks).
pub fn bake_seg(seg: &BendSeg, step: u32, out: &mut Vec<Bend>) {
    let t1 = seg.t1.max(seg.t0 + 1);
    let steps = ((t1 - seg.t0) / step.max(1)).max(1);
    let c = (seg.curve / 100.0).clamp(-1.0, 1.0);
    for i in 0..=steps {
        let s = i as f32 / steps as f32;
        let sp = (s + c * s * (1.0 - s)).clamp(0.0, 1.0);
        let v = seg.v0 + (seg.v1 - seg.v0) * sp;
        let d = (v / BEND_FULL_ST * 8191.0).round().clamp(-8192.0, 8191.0) as i32;
        out.push(Bend {
            ch: 0,
            val: (8192 + d) as u16,
            at: seg.t0 + ((t1 - seg.t0) as f64 * s as f64).round() as u32,
        });
    }
}

/// Raw 14-bit value → semitones (editor space).
pub fn bend_to_st(val: u16) -> f32 {
    (val as f32 - 8192.0) / 8191.0 * BEND_FULL_ST
}

/// Semitones → raw 14-bit value.
pub fn st_to_bend(v: f32) -> u16 {
    let d = (v / BEND_FULL_ST * 8191.0).round().clamp(-8192.0, 8191.0) as i32;
    (8192 + d) as u16
}

/// v101 (pb-2, spec docs/SAMPLER-PITCH.md § 5): ONE in-roll pitch curve,
/// drawn ON a note — the table entry `Note::bend` indexes. Control points
/// `(t, cents)`: `t` is the fraction of the NOTE LENGTH (0..=1, so the
/// curve stretches with the note body), `cents` is the pitch offset from
/// the note's own row (±2400). Evaluated with monotone piecewise cubic
/// Hermite (PCHIP): 2 points degrade to EXACTLY the old linear sweep, and
/// strokes never overshoot their control values (vibrato-safe). Past the
/// last point the value HOLDS (808 slides stay put — no return-to-0).
///
/// v264 (card t_0dc36e26), mirroring the automation manager: each point
/// may carry a per-segment CURVATURE [`NBPt::c`] (the shape of the
/// segment ARRIVING at that point) so a roll curve point gets the same
/// TYPE (straight/settle/rush) + AMOUNT law as an automation node —
/// see [`crate::automation::Node::c`] for the amended v27 interaction
/// law, quoted verbatim for the roll at docs/SAMPLER-PITCH.md § 4.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct NoteBend {
    /// Control points, sorted by t, strictly increasing t (2..=16; the
    /// engine clamps, sorts and decimates on [`NoteBend::sanitize`]).
    pub pts: Vec<NBPt>,
}

/// One control point of a per-note pitch curve: note-fraction `t`,
/// pitch offset `cents`, and the OPTIONAL curvature `c` of the segment
/// arriving here (±[`NB_MAX_C`], same family as [`crate::automation::Node::c`]
/// up to ±1 and steeper beyond it).
/// `None` = "unshaped": while EVERY point is unshaped the curve evaluates
/// with the exact v105 PCHIP (bit-identical); once ANY point carries a c
/// the curve evaluates as per-segment warp interpolation
/// (`automation::warp_wide(c, s)` between the endpoint values — monotone,
/// never overshooting, and c = 0 reproduces the straight lerp).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NBPt {
    pub t: f32,
    pub cents: f32,
    pub c: Option<f32>,
}

impl NBPt {
    /// Unshaped point (the legacy `(t, cents)` tuple).
    pub fn plain(t: f32, cents: f32) -> Self {
        NBPt { t, cents, c: None }
    }
    /// Shaped point: `c` warps the segment arriving here.
    pub fn shaped(t: f32, cents: f32, c: f32) -> Self {
        NBPt { t, cents, c: Some(c) }
    }
}

impl From<(f32, f32)> for NBPt {
    fn from((t, cents): (f32, f32)) -> Self {
        NBPt::plain(t, cents)
    }
}

/// Most points a curve can hold: far more than strokes need, so a redrawn
/// part always has room.
pub const NB_MAX_PTS: usize = 1001;
/// Most points one freehand stroke is fitted with.
pub const NB_FIT_PTS: usize = 16;
/// Full deflection of a note curve in cents (spec range decision).
pub const NB_MAX_CENTS: f32 = 2400.0;
/// Two points closer than this in `t` could be stored at the same time: the
/// file keeps whole [`nb_step`]s. The rest is room for f32 rounding.
const NB_MIN_DT: f32 = 1.2e-6;
/// Width of the jump between the old pitch and the pen at a stroke's edge.
const NB_JOIN_DT: f32 = 1e-3;
/// Most cents a redraw may move the curve outside the stroke.
const NB_KEEP_EPS: f32 = 1.0;

/// A point's time as the file keeps it: in 1/1,000,000 of the note.
fn nb_step(t: f32) -> u32 {
    (t as f64 * 1e6).round() as u32
}
/// Widest curvature of a note-curve segment (±2 = near-instant).
pub const NB_MAX_C: f32 = 2.0;

impl NoteBend {
    /// Sanitize + wrap a control-point list (what the UI/API hands in).
    /// Accepts plain `(t, cents)` tuples — unshaped points, the v105 form.
    pub fn new(pts: impl IntoIterator<Item = impl Into<NBPt>>) -> Self {
        let mut nb = NoteBend { pts: pts.into_iter().map(Into::into).collect() };
        nb.sanitize();
        nb
    }

    /// True when any point carries a curvature (shaped evaluation mode).
    pub fn shaped(&self) -> bool {
        self.pts.iter().any(|p| p.c.is_some())
    }

    /// Clamp ranges, sort by t, drop duplicate/decreasing t (keeps the
    /// FIRST of a tie), decimate to [`NB_MAX_PTS`] keeping endpoints.
    pub fn sanitize(&mut self) {
        for p in self.pts.iter_mut() {
            p.t = p.t.clamp(0.0, 1.0);
            p.cents = p.cents.clamp(-NB_MAX_CENTS, NB_MAX_CENTS);
            p.c = p.c.map(|c| c.clamp(-NB_MAX_C, NB_MAX_C));
        }
        self.pts
            .sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
        self.pts.dedup_by(|a, b| nb_step(a.t) == nb_step(b.t));
        while self.pts.len() > NB_MAX_PTS {
            // Uniform-ish decimation: drop the middle point each pass.
            self.pts.remove(self.pts.len() / 2);
        }
    }

    /// Curve value in CENTS at note-fraction `t`. Unshaped curves (every
    /// `c = None` — the whole v105/v168 corpus): exact PCHIP, hold-first /
    /// hold-last outside the point span, empty = 0 = no bend. Shaped
    /// curves: per-segment warp interpolation between the endpoint values
    /// (`automation::warp_wide(c, s)` on the segment ARRIVING at each point;
    /// unshaped segments use the straight lerp). Both are monotone and
    /// never overshoot the control values.
    pub fn cents_at(&self, t: f32) -> f32 {
        self.cents_with(t, self.shaped())
    }

    /// [`Self::cents_at`] for a caller that evaluates many times and already
    /// asked whether the curve is [`Self::shaped`].
    pub fn cents_with(&self, t: f32, shaped: bool) -> f32 {
        let p = &self.pts;
        if shaped {
            return match p.len() {
                0 => 0.0,
                1 => p[0].cents,
                _ => {
                    if t <= p[0].t {
                        return p[0].cents;
                    }
                    let n = p.len();
                    if t >= p[n - 1].t {
                        return p[n - 1].cents;
                    }
                    let k = p[1..n - 1].partition_point(|q| q.t < t);
                    let h = p[k + 1].t - p[k].t;
                    let s = ((t - p[k].t) / h).clamp(0.0, 1.0);
                    let sp = match p[k + 1].c {
                        Some(c) => crate::automation::warp_wide(c, s),
                        None => s,
                    };
                    (p[k].cents + (p[k + 1].cents - p[k].cents) * sp)
                        .clamp(-NB_MAX_CENTS, NB_MAX_CENTS)
                }
            };
        }
        match p.len() {
            0 => 0.0,
            1 => p[0].cents,
            // 2 points == the legacy linear sweep, bit-for-bit the lerp.
            2 => {
                if t <= p[0].t {
                    return p[0].cents;
                }
                if t >= p[1].t {
                    return p[1].cents;
                }
                p[0].cents + (p[1].cents - p[0].cents) * ((t - p[0].t) / (p[1].t - p[0].t))
            }
            _ => {
                let n = p.len();
                if t <= p[0].t {
                    return p[0].cents;
                }
                if t >= p[n - 1].t {
                    return p[n - 1].cents;
                }
                // Segment k with p[k].t < t <= p[k+1].t.
                let k = p[1..n - 1].partition_point(|q| q.t < t);
                // Secant slope over [i, i+1].
                let d = |i: usize| (p[i + 1].cents - p[i].cents) / (p[i + 1].t - p[i].t);
                // Fritsch–Carlson monotone tangents: simple ends, interior
                // zero at sign changes else weighted harmonic mean of the
                // adjacent secants — guarantees no overshoot.
                let m = |i: usize| {
                    if i == 0 {
                        return d(0);
                    }
                    if i == n - 1 {
                        return d(n - 2);
                    }
                    let (before, after) = (d(i - 1), d(i));
                    if before * after <= 0.0 {
                        return 0.0;
                    }
                    let h0 = p[i].t - p[i - 1].t;
                    let h1 = p[i + 1].t - p[i].t;
                    let w1 = 2.0 * h1 + h0;
                    let w2 = h1 + 2.0 * h0;
                    (w1 + w2) / (w1 / before + w2 / after)
                };
                let h = p[k + 1].t - p[k].t;
                let s = (t - p[k].t) / h;
                let s2 = s * s;
                let s3 = s2 * s;
                ((2.0 * s3 - 3.0 * s2 + 1.0) * p[k].cents
                    + (s3 - 2.0 * s2 + s) * h * m(k)
                    + (-2.0 * s3 + 3.0 * s2) * p[k + 1].cents
                    + (s3 - s2) * h * m(k + 1))
                    .clamp(-NB_MAX_CENTS, NB_MAX_CENTS)
            }
        }
    }

    /// True when a curve would actually sound (≥1 usable point).
    pub fn active(&self) -> bool {
        !self.pts.is_empty()
    }

    /// Add one point ON the curve at `t`, at the pitch the curve has there,
    /// and return its index. The caller checks [`NB_MAX_PTS`] first. Existing
    /// points keep their time and pitch. The shape between them is nearly
    /// kept: a shaped segment splits into one exact half and one re-fitted
    /// half ([`part_curvature`]); a smooth curve gets new tangents.
    pub fn add_on_curve(&mut self, t: f32) -> usize {
        debug_assert!(self.pts.len() < NB_MAX_PTS);
        self.insert_on_curve(t)
    }

    fn insert_on_curve(&mut self, t: f32) -> usize {
        let at = self.pts.partition_point(|p| p.t < t);
        let mut new = NBPt::plain(t, self.cents_at(t));
        if at > 0 && at < self.pts.len() {
            if let Some(c) = self.pts[at].c {
                let s = (t - self.pts[at - 1].t) / (self.pts[at].t - self.pts[at - 1].t);
                new.c = Some(c);
                if c > 0.0 {
                    new.c = Some(part_curvature(c, 0.0, s));
                } else if c < 0.0 {
                    self.pts[at].c = Some(part_curvature(c, s, 1.0));
                }
            }
        }
        self.pts.insert(at, new);
        at
    }

    /// Replace just the span of a fitted roll stroke. Times are absolute note
    /// fractions, in either order; `c` belongs to the later point in time.
    /// Use an empty bend for an unbent note. `None` means leave it alone:
    /// never sanitize away points to make an edit fit.
    ///
    /// Nothing outside the stroke moves by more than [`NB_KEEP_EPS`]. An edge
    /// the file cannot place beside an old point, or that leaves too little
    /// of a steep segment to rebuild, moves INTO the stroke until it can.
    pub fn splice(&self, stroke: &[NBPt]) -> Option<Self> {
        if !(2..=NB_MAX_PTS).contains(&stroke.len()) || self.pts.len() > NB_MAX_PTS {
            return None;
        }
        let mut draw = stroke.to_vec();
        draw.sort_by(|a, b| a.t.total_cmp(&b.t));
        if !Self::storable(&draw) || !Self::storable(&self.pts) {
            return None;
        }
        let last = draw.len() - 1;
        if draw[0].t == 0.0 && draw[last].t == 1.0 {
            return Some(Self { pts: draw });
        }
        // An edge that sits on the old curve stays on it when it moves.
        let on = [0, last].map(|i| draw[i].cents == self.cents_at(draw[i].t));
        let edge = [draw[0].t, draw[last].t];
        let mut shift = [0.0f32; 2];
        loop {
            for (k, i) in [0, last].into_iter().enumerate() {
                let inward = if k == 0 { 1.0 } else { -1.0 };
                let mut t = edge[k] + inward * shift[k];
                if edge[k] > 0.0 && edge[k] < 1.0 {
                    // Twice: stepping off one point can meet the next.
                    for _ in 0..2 {
                        let near = self.pts.iter().map(|p| p.t).find(|p| *p != t && (p - t).abs() < NB_MIN_DT);
                        if let Some(p) = near {
                            t = if (p - t) * inward > 0.0 { p } else { p + inward * NB_MIN_DT };
                        }
                    }
                }
                draw[i].t = t;
                if on[k] {
                    draw[i].cents = self.cents_at(t);
                }
            }
            if !Self::storable(&draw) {
                return None;
            }
            match self.splice_at(&draw) {
                Ok(nb) => return Some(nb),
                Err(None) => return None,
                Err(Some(side)) => shift[side] = (shift[side] * 2.0).max(NB_MIN_DT),
            }
        }
    }

    /// In range, in order, and no two at the same time in the file.
    fn storable(pts: &[NBPt]) -> bool {
        pts.iter().all(|p| (0.0..=1.0).contains(&p.t) && p.cents.abs() <= NB_MAX_CENTS
            && p.c.is_none_or(|c| c.abs() <= NB_MAX_C))
            && pts.windows(2).all(|w| nb_step(w[0].t) < nb_step(w[1].t))
    }

    /// [`Self::splice`] with the edges as given, in time order. `Err` holds
    /// the side (0 = start, 1 = end) where the old curve could not be kept,
    /// or `None` when the stroke itself does not fit.
    fn splice_at(&self, stroke: &[NBPt]) -> Result<Self, Option<usize>> {
        let mut draw = stroke.to_vec();
        let last = draw.len() - 1;
        let (lo, hi) = (draw[0].t, draw[last].t);

        // The old pitch owns each interior cut. If the pencil starts or
        // ends at a different pitch, put the short join INSIDE the edit.
        let mut pts = Vec::with_capacity(self.pts.len() + draw.len() + 2);
        pts.extend(self.pts.iter().copied().take_while(|p| p.t < lo));
        if lo > 0.0 {
            let left = self.pts.iter().find(|p| p.t == lo).copied()
                .unwrap_or_else(|| NBPt::plain(lo, self.cents_at(lo)));
            if left.cents != draw[0].cents {
                pts.push(left);
                draw[0] = NBPt::plain(lo + NB_JOIN_DT, draw[0].cents);
            } else {
                draw[0] = left;
            }
        }
        let right = self.cents_at(hi);
        let join = hi < 1.0 && right != draw[last].cents;
        if join {
            draw[last].t -= NB_JOIN_DT;
        }
        pts.extend(draw);
        if join {
            pts.push(NBPt::plain(hi, right));
        }
        pts.extend(self.pts.iter().copied().filter(|p| p.t > hi));
        if pts.len() > NB_MAX_PTS || !Self::storable(&pts) {
            return Err(None);
        }
        let mut edited = Self { pts };
        // On a flat note the join would turn a two-point straight glide
        // into a three-point PCHIP and pull it away from the pencil.
        if stroke.len() == 2 && edited.pts.len() > 2 && !edited.shaped() {
            edited.pts[1].c = Some(0.0);
        }
        edited.keep_straight(self);
        edited.fit_outside(self, lo, hi).map_err(Some)?;
        Ok(edited)
    }

    // PCHIP depends on neighbours and one shaped point switches the entire
    // bend to warp interpolation. Check each retained span separately so a
    // narrow peak cannot disappear between samples of a note-wide grid.
    // `Err` is the side of the stroke where the curve could not be kept.
    fn fit_outside(&mut self, old: &Self, lo: f32, hi: f32) -> Result<(), usize> {
        let (shaped, old_shaped) = (self.shaped(), old.shaped());
        let mut i = 1;
        while i < self.pts.len() {
            let (a, b) = (self.pts[i - 1], self.pts[i]);
            if b.t <= lo || a.t >= hi {
                let at = |u: f32| a.t + (b.t - a.t) * u;
                // Cluster probes at both ends: warp_wide can concentrate
                // almost the entire transition in the first or last 1%.
                let error = |nb: &Self| (1..=64).flat_map(|k| {
                    let u = 0.5 * (k as f32 / 64.0).powi(2);
                    [at(u), at(1.0 - u)]
                }).map(|t| (t, (nb.cents_with(t, shaped) - old.cents_with(t, old_shaped)).abs()))
                    .max_by(|x, y| x.1.total_cmp(&y.1)).unwrap();
                let mut worst = error(self);
                // A better curvature costs no point.
                if worst.1 > 0.1 * NB_KEEP_EPS && shaped && a.cents != b.cents {
                    // Match a truncated warp at half its pitch change, not
                    // half its duration (already flat for steep curves).
                    let span = old.pts.windows(2).find(|w| w[0].t <= a.t && b.t <= w[1].t);
                    self.pts[i].c = Some(match span {
                        Some([p, q]) if old_shaped => {
                            let u = |t| (t - p.t) / (q.t - p.t);
                            part_curvature(q.c.unwrap_or_default(), u(a.t), u(b.t))
                        }
                        _ => {
                            let mid = (old.cents_at(at(0.5)) - a.cents) / (b.cents - a.cents);
                            // Rounded to the 1/1000 step the file stores.
                            (crate::automation::curvature_through(mid) * 1000.0).round() / 1000.0
                        }
                    });
                    let refit = error(self);
                    if refit.1 < worst.1 {
                        worst = refit;
                    } else {
                        self.pts[i].c = b.c;
                    }
                }
                // Leave a margin for what lies between the probes.
                if worst.1 > 0.95 * NB_KEEP_EPS {
                    if self.pts.len() == NB_MAX_PTS || b.t - a.t < 2.0 * NB_MIN_DT {
                        return Err((a.t >= hi) as usize);
                    }
                    // Bisect shaped spans: their largest residual may hug
                    // one end, which would make many tiny slivers.
                    let t = if shaped { at(0.5) } else { worst.0 };
                    let t = t.clamp(a.t + NB_MIN_DT, b.t - NB_MIN_DT);
                    self.pts.insert(i, NBPt::plain(t, old.cents_at(t)));
                    // A new PCHIP tangent can also change the preceding span.
                    i = i.saturating_sub(1).max(1);
                    continue;
                }
            }
            i += 1;
        }
        Ok(())
    }

    /// Cut the curve at `t` (inside 0..1) for a note cut in two there. Each
    /// half is its own part of the curve, stretched to 0..=1. A straight part
    /// is exact; a curved one gets extra points where it would be more than
    /// 4 cents off.
    pub fn split_at(&self, t: f32) -> [NoteBend; 2] {
        let mut all = self.clone();
        let cut = all.insert_on_curve(t);
        let end = all.pts.len() - 1;
        let mut left = all.pts[..=cut].to_vec();
        for p in &mut left {
            p.t /= t;
        }
        let mut right = all.pts[cut..].to_vec();
        for p in &mut right {
            p.t = (p.t - t) / (1.0 - t);
        }
        // Outside its points the curve holds, so a cut there adds no point.
        // Neither does a cut the file could not tell from the point next to
        // it: that point moves onto the cut.
        if cut > 0 && cut == end {
            left.pop();
        } else if cut > 0 && 1.0 - left[cut - 1].t < NB_MIN_DT {
            left.pop();
            left[cut - 1].t = 1.0;
        }
        if cut == 0 && end > 0 {
            right.remove(0);
        } else if cut < end && right[1].t < NB_MIN_DT {
            right.remove(0);
            right[0].t = 0.0;
        }
        right[0].c = None;
        let half = |pts: Vec<NBPt>, want: &dyn Fn(f32) -> f32| {
            let mut nb = NoteBend { pts };
            if nb.pts.len() == 1 {
                // The roll draws and edits curves of two points or more.
                let cents = nb.pts[0].cents;
                nb.pts = vec![NBPt::plain(0.0, cents), NBPt::plain(1.0, cents)];
            }
            nb.keep_straight(self);
            nb.refine(want);
            nb
        };
        [half(left, &|u| self.cents_at(u * t)), half(right, &|u| self.cents_at(t + u * (1.0 - t)))]
    }

    /// The same curve on a note that got longer: `k` = old length / new
    /// length. It keeps its timing, then holds its last value. Points closer
    /// than the file can store give way to the later one.
    pub fn squeezed(&self, k: f32) -> NoteBend {
        let mut pts: Vec<NBPt> = Vec::with_capacity(self.pts.len());
        for p in &self.pts {
            let mut p = NBPt { t: p.t * k, ..*p };
            if pts.len() > 1 && p.t - pts[pts.len() - 1].t < NB_MIN_DT {
                pts.pop();
            }
            if let Some(q) = pts.last() {
                p.t = p.t.max(q.t + NB_MIN_DT);
            }
            pts.push(p);
        }
        let mut nb = NoteBend { pts };
        nb.keep_straight(self);
        nb
    }

    /// One shaped point makes every other segment straight instead of smooth.
    /// Keep it so in a part of `whole` that lost its shaped points.
    fn keep_straight(&mut self, whole: &NoteBend) {
        if whole.shaped() && !self.shaped() && self.pts.len() > 2 {
            self.pts[1].c = Some(0.0);
        }
    }

    /// Add points until the curve is within 4 cents of `want`.
    fn refine(&mut self, want: &dyn Fn(f32) -> f32) {
        while self.pts.len() < NB_MAX_PTS {
            let worst = (1..200)
                .map(|i| i as f32 / 200.0)
                .filter(|t| self.pts.iter().all(|p| (p.t - t).abs() > NB_MIN_DT))
                .map(|t| (t, (self.cents_at(t) - want(t)).abs()))
                .max_by(|a, b| a.1.total_cmp(&b.1));
            let Some((t, _)) = worst.filter(|w| w.1 > 4.0) else { return };
            let i = self.insert_on_curve(t);
            self.pts[i].cents = want(t);
        }
    }

    /// v167 (pbc-1, card t_879a77ef): exact |cents| bound of the curve.
    /// PCHIP is monotone and never overshoots its control values, so the
    /// bound is simply the largest |point| — the engine uses it to size the
    /// plugin bend range (RPN0) a curve needs, with zero evaluation.
    pub fn max_cents_abs(&self) -> f32 {
        self.pts.iter().fold(0.0f32, |a, p| a.max(p.cents.abs()))
    }
}

/// Curvature that makes a whole segment follow the part `a..b` of a segment
/// curved by `c`. Matched where that part is halfway through its change, and
/// evaluated through [`NoteBend::cents_at`] so it uses the playback law.
/// Rounded to the 1/1000 step the file stores.
fn part_curvature(c: f32, a: f32, b: f32) -> f32 {
    let law = |c: f32, s: f32| {
        NoteBend { pts: vec![NBPt::plain(0.0, 0.0), NBPt::shaped(1.0, 1.0, c)] }.cents_at(s)
    };
    // The value in lo..hi where `below` stops holding.
    let bisect = |mut lo: f32, mut hi: f32, below: &dyn Fn(f32) -> bool| {
        for _ in 0..32 {
            let mid = 0.5 * (lo + hi);
            if below(mid) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    };
    let half = 0.5 * (law(c, a) + law(c, b));
    let u = (bisect(a, b, &|s| law(c, s) < half) - a) / (b - a);
    // A part is never more curved than the whole, so scale `c` by 0..1.
    let k = bisect(0.0, 1.0, &|m| (law(m * c, u) < 0.5) == (c > 0.0));
    (k * c * 1000.0).round() / 1000.0
}

/// A timed polyphonic aftertouch (0xA) message, v42/MPE: pressure for ONE
/// held note while other voices on the same channel stay unaffected — the
/// core per-voice expression message of MPE performance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Poly {
    pub ch: u8,
    pub note: u8,
    pub val: u8,
    pub at: u32,
}

/// A musical pattern in ticks. `bpm` is the embedded tempo (BPM × 1); the
/// UI always shows/edits it through the project tempo when recording.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Pattern {
    pub bpm: u16,
    /// Pattern length in ticks (drives clip span; ≥ one bar).
    pub len_ticks: u32,
    pub notes: Vec<Note>,
    pub ccs: Vec<Cc>,
    pub press: Vec<Press>,
    /// v42/MPE lanes: 14-bit bends and per-note aftertouch. Round-trip
    /// through the SMF file like every other lane. `bends` holds ONLY
    /// recorded or imported wheel messages, never something slooper baked.
    pub bends: Vec<Bend>,
    pub polys: Vec<Poly>,
    /// v52 R6: editable pitch-bend glides (the SOURCE; `glide_bends` is
    /// their baked playback form).
    /// v101 (pb-2): after load-time migration [`migrate_bend_segs`] these
    /// hold ONLY segments one note curve cannot carry (glides drawn into
    /// gaps, chains); the rest live on their note as [`Pattern::note_bends`].
    pub bend_segs: Vec<BendSeg>,
    /// The baked form of `bend_segs`, rebuilt by [`Pattern::bake_bends`].
    pub glide_bends: Vec<Bend>,
    /// MIDI channel the glides play on: 0, or the channel of the recorded
    /// wheel they were made from ([`Pattern::wheel_to_glides`]).
    pub glide_ch: u8,
    /// v101 (pb-2): in-roll per-note pitch curves (spec § 5). Table is
    /// INDEXED BY `Note::bend`; an entry left unowned by a note removal
    /// never sounds or exports (bake/export/save all iterate NOTES, pin
    /// `v449_unowned_note_bend_entry_is_inert_and_compacts`). The roll's
    /// delete sites compact immediately ([`Pattern::compact_note_bends`]);
    /// the toolbar CLEAR does not, so the residue lingers in RAM only
    /// until the next delete/overlap-fix/save-load.
    pub note_bends: Vec<NoteBend>,
}

impl Pattern {
    pub fn new(bpm: u16) -> Self {
        Pattern {
            bpm: bpm.max(1),
            len_ticks: 4 * PPQ as u32,
            notes: Vec::new(),
            ccs: Vec::new(),
            press: Vec::new(),
            bends: Vec::new(),
            polys: Vec::new(),
            bend_segs: Vec::new(),
            glide_bends: Vec::new(),
            glide_ch: 0,
            note_bends: Vec::new(),
        }
    }

    /// v42: additive merge — every note / CC / press / bend / poly event of
    /// BOTH patterns lands in the result (nothing is replaced); the merged
    /// length is the longer pattern's, and the tempo stays `self`'s.
    pub fn merged_with(&self, other: &Pattern) -> Pattern {
        let mut out = self.clone();
        let self_notes = out.notes.len();
        // v101 (pb-2): the curve table is INDEXED BY Note::bend — two
        // patterns cannot share one table without offsetting. Append
        // other's curves and shift the APPENDED notes' handles by the
        // pre-extend base (the asset-ids-are-indices trap, spec § 5).
        let base = out.note_bends.len() as u32;
        out.note_bends.extend(other.note_bends.iter().cloned());
        out.notes.extend(other.notes.iter().copied());
        if base > 0 {
            for n in out.notes[self_notes..].iter_mut() {
                if let Some(i) = n.bend {
                    n.bend = Some(i + base);
                }
            }
        }
        out.ccs.extend(other.ccs.iter().copied());
        out.press.extend(other.press.iter().copied());
        out.bends.extend(other.bends.iter().copied());
        out.polys.extend(other.polys.iter().copied());
        if out.bend_segs.is_empty() {
            out.glide_ch = other.glide_ch;
        }
        out.bend_segs.extend(other.bend_segs.iter().copied());
        out.notes.sort_by_key(|n| (n.start, n.note));
        out.ccs.sort_by_key(|c| (c.at, c.num));
        out.press.sort_by_key(|p| (p.at, p.ch));
        out.bends.sort_by_key(|b| (b.at, b.ch));
        out.polys.sort_by_key(|p| (p.at, p.note));
        out.bend_segs.sort_by_key(|s| s.t0);
        out.bake_bends();
        out.len_ticks = out.len_ticks.max(other.len_ticks);
        out
    }

    /// v101: any note carries a usable in-roll pitch curve?
    pub fn has_note_bends(&self) -> bool {
        self.notes.iter().any(|n| {
            matches!(n.bend, Some(i) if self.note_bends.get(i as usize).is_some_and(|nb| nb.active()))
        })
    }

    /// v101 (pb-2, spec § 6): one-time load migration — every legacy
    /// glide-lane [`BendSeg`] whose body a note CONTAINS (1-tick
    /// tolerance) becomes that note's [`NoteBend`]; the legacy `curve`
    /// warp contributes one extra midpoint so 3 pts reproduce the warped
    /// shape; values beyond the note end CLAMP (per-note curves have no
    /// empty-time — documented edge). ORPHAN segs (no owning note, glides
    /// into gaps) stay in `bend_segs` untouched — the legacy strip keeps
    /// them and they keep sounding. So do glides one curve cannot hold:
    /// several on one note, or a chain of them (a recorded wheel that
    /// v0.25.0 turned into glides). NEVER touches the baked lane.
    /// Idempotent: run again after a migration it is a no-op.
    pub fn migrate_bend_segs(&mut self) {
        if self.bend_segs.is_empty() {
            return;
        }
        // Owner = LAST note (max start) whose body contains t0.
        let owner = |seg: &BendSeg| {
            self.notes
                .iter()
                .enumerate()
                .filter(|(_, n)| (n.start as i64 - 1..=(n.start + n.len) as i64 + 1).contains(&(seg.t0 as i64)))
                .max_by_key(|(_, n)| n.start)
                .map(|(i, _)| i)
        };
        let owners: Vec<Option<usize>> = self.bend_segs.iter().map(owner).collect();
        let mut per_note = vec![0usize; self.notes.len()];
        for &oi in owners.iter().flatten() {
            per_note[oi] += 1;
        }
        // Where glides start and end: (tick, cents).
        let key = |t: u32, v: f32| (t, (v * 100.0).round() as i32);
        type Points = std::collections::HashSet<(u32, i32)>;
        let starts: Points = self.bend_segs.iter().map(|g| key(g.t0, g.v0)).collect();
        let ends: Points = self.bend_segs.iter().map(|g| key(g.t1, g.v1)).collect();
        let mut keep: Vec<BendSeg> = Vec::new();
        let mut owned = 0usize;
        for (seg, oi) in self.bend_segs.iter().copied().zip(owners) {
            let Some(oi) = oi else {
                keep.push(seg); // orphan — legacy strip territory
                continue;
            };
            let chained =
                ends.contains(&key(seg.t0, seg.v0)) || starts.contains(&key(seg.t1, seg.v1));
            if per_note[oi] > 1 || chained {
                keep.push(seg);
                continue;
            }
            let on = self.notes[oi];
            if self.notes[oi].bend.is_some() {
                // The note already has a curve, which plays instead of the
                // glide for as long as the note lasts.
                keep.push(seg);
                continue;
            }
            let len = on.len.max(1) as f64;
            let end = (on.start + on.len) as f64;
            let t1c = (seg.t1 as f64).min(end); // CLAMP at note end (spec)
            let span = (seg.t1 - seg.t0).max(1) as f64;
            let c = (seg.curve / 100.0).clamp(-1.0, 1.0);
            let val_at = |t: f64| -> f32 {
                // f32 math EXACTLY like bake_seg (bit-identity of the
                // migrated re-bake against the legacy lane).
                let s = (((t - seg.t0 as f64) / span) as f32).clamp(0.0, 1.0);
                let sp = (s + c * s * (1.0 - s)).clamp(0.0, 1.0);
                seg.v0 + (seg.v1 - seg.v0) * sp
            };
            let norm = |t: f64| -> f32 {
                ((t - on.start as f64) / len).clamp(0.0, 1.0) as f32
            };
            let mut pts = vec![
                (norm(seg.t0 as f64), seg.v0 * 100.0),
                (norm(t1c), val_at(t1c) * 100.0),
            ];
            if c.abs() >= 0.005 {
                // Warp midpoint: at the UNWARPED middle tick, warped value.
                let mid = seg.t0 as f64 + span * 0.5;
                if mid > seg.t0 as f64 && mid < t1c {
                    pts.insert(1, (norm(mid), val_at(mid) * 100.0));
                }
            }
            let nb = NoteBend::new(pts);
            if nb.pts.len() < 2 {
                keep.push(seg); // degenerate overlap — leave legacy intact
                continue;
            }
            self.note_bends.push(nb);
            self.notes[oi].bend = Some((self.note_bends.len() - 1) as u32);
            owned += 1;
        }
        if owned > 0 {
            self.bend_segs = keep;
        }
    }

    /// v101: drop curve entries no live note owns, remapping the
    /// remaining handles (compaction; shared handles stay shared).
    pub fn compact_note_bends(&mut self) {
        let mut map = vec![u32::MAX; self.note_bends.len()];
        let mut live: Vec<NoteBend> = Vec::new();
        for n in &mut self.notes {
            let Some(i) = n.bend else { continue };
            let i = i as usize;
            if i >= self.note_bends.len() || self.note_bends[i].pts.is_empty() {
                n.bend = None;
                continue;
            }
            if map[i] == u32::MAX {
                map[i] = live.len() as u32;
                live.push(self.note_bends[i].clone());
            }
            n.bend = Some(map[i]);
        }
        self.note_bends = live;
    }

    /// v167 (pbc-1, card t_879a77ef): merged (start, end) TICK windows of
    /// notes owning an active pitch curve, sorted and disjoint. Playback
    /// staging SKIPS [`Pattern::lane_bends`] events inside these
    /// windows — the CURVE is the carrier then (evaluated per sample by the
    /// audio layer, full ±2400¢ range); the lane copy stays the export and
    /// legacy-editor shape only.
    pub fn curve_regions(&self) -> Vec<(u32, u32)> {
        let mut r: Vec<(u32, u32)> = self
            .notes
            .iter()
            .filter(|n| {
                n.bend
                    .is_some_and(|i| self.note_bends.get(i as usize).is_some_and(|nb| nb.active()))
            })
            .map(|n| (n.start, n.start.saturating_add(n.len.max(1))))
            .collect();
        r.sort();
        let mut out: Vec<(u32, u32)> = Vec::with_capacity(r.len());
        for (a, b) in r {
            match out.last_mut() {
                Some(l) if a <= l.1 => l.1 = l.1.max(b),
                _ => out.push((a, b)),
            }
        }
        out
    }

    /// v167: is tick `at` inside an owned-curve window? `regions` must come
    /// from [`Pattern::curve_regions`] (sorted, disjoint) — binary search.
    pub fn in_curve_region(regions: &[(u32, u32)], at: u32) -> bool {
        let i = regions.partition_point(|&(a, _)| a <= at);
        match i.checked_sub(1) {
            Some(j) => regions[j].0 <= at && at < regions[j].1,
            None => false,
        }
    }

    /// v167: semitone bend range the widest curve on this pattern NEEDS
    /// (RPN0 demand for hosted feeds; 0 = no curve). The bound is exact:
    /// PCHIP never overshoots control points (see [`NoteBend::max_cents_abs`]).
    pub fn curve_demand_st(&self) -> u8 {
        let mut mx = 0.0f32;
        for n in self.notes.iter() {
            if let Some(i) = n.bend {
                if let Some(nb) = self.note_bends.get(i as usize) {
                    mx = mx.max(nb.max_cents_abs());
                }
            }
        }
        if mx < 1.0 {
            0
        } else {
            (mx * 0.01).ceil().clamp(1.0, 24.0) as u8
        }
    }

    /// Every wheel message playback sends: the recorded wheel, then the
    /// baked glides. RT-safe.
    pub fn lane_bends(&self) -> impl Iterator<Item = &Bend> {
        self.bends.iter().chain(&self.glide_bends)
    }

    /// v52 R6: rebuild the baked `glide_bends` lane from the editable
    /// segments. Call after ANY seg edit. Never touches the recorded wheel.
    /// v101 (pb-2): per-note [`NoteBend`] curves joined this lane.
    /// v167 (pbc-1, card t_879a77ef) RETARGETED: the AUDIBLE lane carries
    /// the LEGACY shape only (orphan segments). Owned note curves play as
    /// sample-accurate kind-7 sidecar events evaluated on the audio thread — a ±12 st 14-bit
    /// lane could never carry ±2400¢ anyway. The SMF-export shape lives
    /// in [`Pattern::bake_bends_for_export`]. v105's empty-source lane
    /// clear survives: no segments -> the rebuilt lane is empty.
    pub fn bake_bends(&mut self) {
        let mut out = Vec::new();
        for seg in self.bend_segs.iter() {
            bake_seg(seg, 8, &mut out);
        }
        for b in &mut out {
            b.ch = self.glide_ch;
        }
        out.sort_by_key(|b| b.at);
        self.glide_bends = out;
    }

    /// v167 (pbc-1): the SMF-EXPORT bend shape = the stored lane (legacy
    /// segments + hand-imported bends) UNION owned curves baked at the
    /// OLD ±12 st roll law, dense 8 ticks, last-onset-wins between curves,
    /// nothing returning to 0 after a note ends. MIDI wire physics: 0xE0
    /// is ±12 st full scale, so curve points beyond clamp on EXPORT —
    /// documented lossy interop; playback never sees this shape (it
    /// evaluates the raw curve). Stored lane entries are seeded with an
    /// unbeatable onset, so recorded and imported bends survive every export.
    pub fn bake_bends_for_export(&self) -> Vec<Bend> {
        if !self.has_note_bends() {
            return self.lane_bends().copied().collect();
        }
        // (tick, channel) -> (onset of the winning source, raw 14-bit value).
        // Curves share channel 0; stored messages keep their own.
        type Lane = std::collections::BTreeMap<(u32, u8), (u32, u16)>;
        let mut lane = Lane::new();
        for b in self.lane_bends() {
            lane.insert((b.at, b.ch), (u32::MAX, b.val)); // unbeatable: seed wins ties
        }
        let put = |lane: &mut Lane, at: u32, onset: u32, val: u16| {
            match lane.get(&(at, 0)) {
                Some(&(o, _)) if o > onset => {} // earlier onset never trumps later
                _ => {
                    lane.insert((at, 0), (onset, val));
                }
            }
        };
        // Note curves in onset order (later onsets overwrite on conflict).
        let mut items: Vec<(u32, usize, u32, u32)> = Vec::new(); // (onset, curve idx, note start, note len)
        for n in self.notes.iter() {
            if let Some(i) = n.bend {
                if self.note_bends.get(i as usize).is_some_and(|nb| nb.active()) {
                    items.push((n.start, i as usize, n.start, n.len));
                }
            }
        }
        items.sort();
        // v214 (card t_924382a8): per-note law mirrors playback — the lane
        // hands the channel BACK to center at each curve note's end tick,
        // suppressed while ANOTHER curve note strictly contains that tick
        // (channel-agnostic here: the export lane is itself single-channel,
        // every entry flattened to ch 0). The put law already keeps stored
        // lane entries (seed onset u32::MAX) and later onsets on top, so
        // explicit hand-imported bends and overlapping curves still win.
        let owned: Vec<(u32, u32)> = items
            .iter()
            .map(|&(_, _, ns, nl)| (ns, ns + nl.max(1)))
            .collect();
        for (_, ci, ns, nl) in items {
            let nb = &self.note_bends[ci];
            let len = nl.max(1) as f32;
            let ts = nb.pts[0].t;
            let te = nb.pts[nb.pts.len() - 1].t;
            let t0 = (ns as f32 + ts * len).round() as u32;
            let t1 = ((ns as f32 + te * len).round() as u32).max(t0 + 1);
            // Past |c| = 1 a segment can change within a few ticks: bake
            // those curves on every tick so the lane keeps the shape.
            let steep = nb.pts.iter().any(|p| p.c.is_some_and(|c| c.abs() > 1.0));
            let steps = ((t1 - t0) / if steep { 1 } else { 8 }).max(1);
            for i in 0..=steps {
                let s = i as f32 / steps as f32;
                let at = t0 + ((t1 - t0) as f64 * s as f64).round() as u32;
                let tn = ((at as f32 - ns as f32) / len).clamp(0.0, 1.0);
                // pts are CENTS; the lane speaks semitones.
                put(&mut lane, at, ns, st_to_bend(nb.cents_at(tn) * 0.01));
            }
            let r_end = ns + nl.max(1);
            // A steep rush into the note end arrives inside the last tick,
            // and the hand-back below takes the end tick itself.
            if te >= 1.0 && nb.pts.last().and_then(|p| p.c).is_some_and(|c| c < -1.0) {
                put(&mut lane, r_end - 1, ns, st_to_bend(nb.cents_at(1.0) * 0.01));
            }
            if nb.cents_at(1.0) != 0.0 && !owned.iter().any(|&(s, e)| s < r_end && r_end < e)
            {
                put(&mut lane, r_end, ns, st_to_bend(0.0));
            }
        }
        lane.into_iter()
            .map(|((at, ch), (_, val))| Bend { ch, val, at })
            .collect()
    }

    /// Straight glides through a run of wheel messages, sorted by time.
    pub fn glides_through(bends: &[Bend]) -> Vec<BendSeg> {
        bends
            .windows(2)
            .filter(|w| w[0].at < w[1].at)
            .map(|w| BendSeg {
                t0: w[0].at,
                v0: bend_to_st(w[0].val),
                t1: w[1].at,
                v1: bend_to_st(w[1].val),
                curve: 0.0,
            })
            .collect()
    }

    /// Are the glides exactly the line through the wheel messages (at the
    /// file's 1/100 st)? A drawn glide of 16 ticks or more has more messages
    /// than that. A single shorter one could be either, so it stays a glide.
    fn glides_trace_wheel(&self) -> bool {
        let key = |g: &BendSeg| (g.t0, (g.v0 * 100.0).round() as i32, g.t1, (g.v1 * 100.0).round() as i32);
        (self.bend_segs.len() > 1 || self.bend_segs.iter().any(|g| g.t1.saturating_sub(g.t0) >= 16))
            && self.bend_segs.iter().all(|g| g.curve == 0.0)
            && Pattern::glides_through(&self.bends).iter().map(key).eq(self.bend_segs.iter().map(key))
    }

    /// What the roll's glide strip shows: the glides or, without any, the
    /// recorded wheel drawn as glides. Drawing it changes nothing; only
    /// [`Pattern::wheel_to_glides`] does. Empty for a wheel on several
    /// channels (MPE), which one line cannot show.
    pub fn strip_segs(&self) -> std::borrow::Cow<'_, [BendSeg]> {
        if !self.bend_segs.is_empty() {
            return (&self.bend_segs[..]).into();
        }
        if self.bends.windows(2).any(|w| w[0].ch != w[1].ch) {
            return Vec::new().into();
        }
        let mut wheel = self.bends.clone();
        wheel.sort_by_key(|b| b.at);
        Pattern::glides_through(&wheel).into()
    }

    /// The user edits the recorded wheel in the strip: it becomes glides,
    /// with the same indices [`Pattern::strip_segs`] showed.
    pub fn wheel_to_glides(&mut self) {
        if !self.bend_segs.is_empty() {
            return;
        }
        let segs = self.strip_segs().into_owned();
        if segs.is_empty() {
            return;
        }
        self.glide_ch = self.bends[0].ch;
        self.bend_segs = segs;
        self.bends.clear();
        self.bake_bends();
    }

    /// True when nothing sounds.
    pub fn is_empty(&self) -> bool {
        self.notes.is_empty()
            && self.ccs.is_empty()
            && self.press.is_empty()
            && self.bends.is_empty()
            && self.polys.is_empty()
            && self.bend_segs.is_empty()
    }

    /// Samples per tick at `bpm` and `rate` (f64 to survive long patterns).
    pub fn spb(&self, rate: u32) -> f64 {
        60.0 / self.bpm.max(1) as f64 * rate as f64
    }

    pub fn ticks_to_samples(&self, ticks: u32, rate: u32) -> u64 {
        (self.spb(rate) * ticks as f64 / PPQ as f64).round() as u64
    }

    pub fn samples_to_ticks(&self, samples: u64, rate: u32) -> u32 {
        (samples as f64 * PPQ as f64 / self.spb(rate)).round() as u32
    }

    /// Clip length of the whole pattern, in samples.
    pub fn len_samples(&self, rate: u32) -> u64 {
        self.ticks_to_samples(self.len_ticks, rate)
    }

    /// Round the length up to the next whole bar (4/4 at PPQ) and drop
    /// events beyond it.
    pub fn quantize_grid(&mut self, step_ticks: u32, snap: bool) {
        let step = step_ticks.max(1);
        if snap {
            // v303: NEAREST grid line (ties up), like the audio
            // quantizer's `.round()` — the old `div_euclid` floored, so a
            // note played late was pulled a whole step EARLY. Lengths snap
            // to the nearest multiple, never below one step. u64 math: no
            // overflow for any u32 tick.
            let nearest = |x: u32| -> u32 {
                ((2 * x as u64 + step as u64) / (2 * step as u64) * step as u64) as u32
            };
            self.snap_grid_notes(step, nearest);
        }
        self.round_grid_length();
    }

    /// Snap to rounded fractional grid lines, rather than multiples of a
    /// rounded step. Choose by distance to the stored ticks, ties later.
    pub(crate) fn quantize_fractional_grid(&mut self, step: f64) {
        use crate::quantize::grid_line;

        debug_assert!(step.is_finite() && step >= 1.0);
        if step.fract() == 0.0 {
            self.quantize_grid(step as u32, true);
            return;
        }
        let nearest = |x: u32| {
            let k = (f64::from(x) / step).floor() as i64;
            let x = i64::from(x);
            let lo = grid_line(k, step);
            let hi = grid_line(k + 1, step);
            let line = if x - lo < hi - x { lo } else { hi };
            line.min(i64::from(u32::MAX)) as u32
        };
        self.snap_grid_notes(grid_line(1, step) as u32, nearest);
        self.round_grid_length();
    }

    fn snap_grid_notes(&mut self, min_len: u32, nearest: impl Fn(u32) -> u32) {
        for n in &mut self.notes {
            n.start = nearest(n.start);
            n.len = nearest(n.len).max(min_len);
        }
    }

    fn round_grid_length(&mut self) {
        let end = self
            .notes
            .iter()
            .map(|n| n.start + n.len)
            .chain(self.ccs.iter().map(|c| c.at))
            .chain(self.press.iter().map(|p| p.at))
            .max()
            .unwrap_or(0);
        let bar = 4 * PPQ as u32;
        self.len_ticks = end.div_euclid(bar).max(1) * bar + (end % bar != 0) as u32 * bar;
        self.len_ticks = self.len_ticks.max(bar);
    }

    /// Sort by tick (stable order inside a tick is insertion order).
    pub fn sort(&mut self) {
        self.notes.sort_by_key(|n| (n.start, n.note));
        self.ccs.sort_by_key(|c| c.at);
        self.press.sort_by_key(|p| p.at);
    }

    /// v308 (card t_a953b980): the ONE same-pitch overlap rule. A `.mid`
    /// round trip cannot hold two overlapping notes of the same (channel,
    /// pitch) — `load_mid` ends a held voice at the next note-on of that
    /// pitch — so RAM must never hold them either, or the song that was
    /// edited plays differently from the song that reloads. Rule (the
    /// exact image of `load_mid`): the note that starts LATER wins; the
    /// earlier one is trimmed to end where the later begins; two notes on
    /// the SAME start collapse to the newest (highest index). Note ORDER
    /// is preserved (selection indices stay valid); `remap` (old index ->
    /// new index, `None` = removed) is filled only when a note was removed.
    /// Idempotent; a pattern without overlaps is returned untouched.
    pub fn resolve_same_pitch_overlaps(&mut self) -> OverlapFix {
        self.resolve_same_pitch_overlaps_pref(&[])
    }

    /// Same rule; on an equal-start tie the notes listed in `newest`
    /// (indices into `notes` — the just-pasted / just-dragged ones) beat the
    /// resident note instead of the plain highest-index order.
    pub fn resolve_same_pitch_overlaps_pref(&mut self, newest: &[usize]) -> OverlapFix {
        let mut fix = OverlapFix::default();
        let n = self.notes.len();
        if n < 2 {
            return fix;
        }
        // Group indices by (ch, pitch), ordered by (start, index).
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by_key(|&i| (self.notes[i].ch, self.notes[i].note, self.notes[i].start, newest.contains(&i), i));
        let mut drop = vec![false; n];
        let mut pitches: Vec<u8> = Vec::new();
        let mut g = 0;
        while g < n {
            let key = (self.notes[order[g]].ch, self.notes[order[g]].note);
            let mut e = g;
            while e < n && (self.notes[order[e]].ch, self.notes[order[e]].note) == key {
                e += 1;
            }
            // Equal-start twins: keep the newest (last in order).
            let grp = &order[g..e];
            let mut live: Vec<usize> = Vec::with_capacity(grp.len());
            for (k, &i) in grp.iter().enumerate() {
                let twin = grp.get(k + 1).is_some_and(|&j| self.notes[j].start == self.notes[i].start);
                if twin {
                    drop[i] = true;
                    fix.removed += 1;
                    if !pitches.contains(&key.1) {
                        pitches.push(key.1);
                    }
                } else {
                    live.push(i);
                }
            }
            for w in live.windows(2) {
                let (a, b) = (w[0], w[1]);
                let (sa, ea, sb) = (self.notes[a].start, self.notes[a].start.saturating_add(self.notes[a].len.max(1)), self.notes[b].start);
                if ea > sb {
                    self.notes[a].len = sb - sa;
                    fix.trimmed += 1;
                    if !pitches.contains(&key.1) {
                        pitches.push(key.1);
                    }
                }
            }
            g = e;
        }
        if fix.removed > 0 {
            let mut remap = vec![None; n];
            let mut next = 0usize;
            for (i, d) in drop.iter().enumerate() {
                if !*d {
                    remap[i] = Some(next);
                    next += 1;
                }
            }
            let mut i = 0;
            self.notes.retain(|_| {
                let keep = !drop[i];
                i += 1;
                keep
            });
            fix.remap = remap;
            self.compact_note_bends();
        }
        pitches.sort_unstable();
        fix.pitches = pitches;
        fix
    }

    // ------------------------------------------------------------------
    // Standard MIDI File (format 0) I/O
    // ------------------------------------------------------------------

    /// Write a format-0 SMF: tempo meta, notes, CCs, channel pressure,
    /// plus a private text meta carrying the pattern length (SMF has no
    /// length concept of its own; without it a re-load would trim a
    /// deliberate tail of silence).
    pub fn save_mid(&self, path: &Path) -> Result<(), String> {
        let mut tr: Vec<u8> = Vec::new();
        // Tempo: microseconds per quarter note.
        let us = (60_000_000u32 / self.bpm.max(1) as u32)
            .max(1)
            .to_be_bytes();
        tr.extend_from_slice(&vlq(0));
        // SMF tempo = 3 big-endian bytes (drop the top byte, keep [1..4]).
        tr.extend_from_slice(&[0xFF, 0x51, 0x03, us[1], us[2], us[3]]);
        // Private length meta.
        let txt = format!("slooper-len {}", self.len_ticks);
        tr.extend_from_slice(&vlq(0));
        tr.push(0xFF);
        tr.push(0x01);
        tr.extend_from_slice(&vlq(txt.len() as u32));
        tr.extend_from_slice(txt.as_bytes());
        // v52 R6: private bend-segment meta — the EDITABLE curve layer
        // (the baked 0xE events below stay the portable playback form).
        if !self.bend_segs.is_empty() {
            let mut s = String::from("slooper-bnd");
            for g in &self.bend_segs {
                s.push_str(&format!(
                    " {}:{}:{}:{}:{}",
                    g.t0,
                    (g.v0 * 100.0).round() as i32,
                    g.t1,
                    (g.v1 * 100.0).round() as i32,
                    g.curve.round() as i32,
                ));
            }
            // Not five fields, so v0.25 and older skip it.
            if self.glide_ch != 0 {
                s.push_str(&format!(" ch:{}", self.glide_ch & 0xF));
            }
            tr.extend_from_slice(&vlq(0));
            tr.push(0xFF);
            tr.push(0x01);
            tr.extend_from_slice(&vlq(s.len() as u32));
            tr.extend_from_slice(s.as_bytes());
        }
        // The recorded wheel, message by message (<ch>:<val>:<tick>), when
        // the 0xE events below also carry baked glides or curves; written
        // even when empty, so the loader never has to guess. Without those
        // the 0xE events ARE the recorded wheel.
        if !self.bend_segs.is_empty() || self.has_note_bends() {
            let mut s = String::from("slooper-whl");
            for b in &self.bends {
                s.push_str(&format!(" {}:{}:{}", b.ch & 0xF, b.val & 0x3FFF, b.at));
            }
            tr.extend_from_slice(&vlq(0));
            tr.push(0xFF);
            tr.push(0x01);
            tr.extend_from_slice(&vlq(s.len() as u32));
            tr.extend_from_slice(s.as_bytes());
        }
        // v101 (pb-2): private note-curve meta — in-roll pitch curves.
        // One whitespace-separated entry per OWNING note:
        //   <ch>:<pitch>:<start>:<t>x1000:<cents>x100(@...)*
        // t in 1/1000 note-length units, cents in 1/100 cent (exact
        // round-trip at UI-representable resolutions). Entries unowned
        // in RAM simply never get written → the table self-compacts.
        // v3010: a time between those steps also goes to its own record,
        // which older readers ignore: <entry>:<pt-i>,<t>x1000000 with the
        // entries counted in the order of the npb record.
        {
            let mut s = String::new();
            let mut fine = String::new();
            let mut entry = 0;
            for n in &self.notes {
                let Some(i) = n.bend else { continue };
                let Some(nb) = self.note_bends.get(i as usize) else { continue };
                if !nb.active() {
                    continue;
                }
                if !s.is_empty() {
                    s.push(' ');
                }
                s.push_str(&format!(
                    "{}:{}:{}:",
                    n.ch & 0xF,
                    n.note & 0x7F,
                    n.start
                ));
                for (k, p) in nb.pts.iter().enumerate() {
                    if k > 0 {
                        s.push('@');
                    }
                    s.push_str(&format!(
                        "{}:{}",
                        (p.t * 1000.0).round() as u32,
                        (p.cents * 100.0).round() as i32
                    ));
                    if !nb_step(p.t).is_multiple_of(1000) {
                        fine.push_str(&format!(" {entry}:{k},{}", nb_step(p.t)));
                    }
                }
                entry += 1;
            }
            for (name, s) in [("slooper-npb ", s), ("slooper-nbt", fine)] {
                if s.is_empty() {
                    continue;
                }
                let s = format!("{name}{s}");
                tr.extend_from_slice(&vlq(0));
                tr.push(0xFF);
                tr.push(0x01);
                tr.extend_from_slice(&vlq(s.len() as u32));
                tr.extend_from_slice(s.as_bytes());
            }
        }
        // v264 (card t_0dc36e26): per-point CURVATURE add-on meta — its
        // OWN text record so readers before v264 ignore it wholesale
        // (their curves load unshaped, exactly the pre-v264 audio). One
        // entry per shaped point: <ch>:<pitch>:<start>:<pt-i>,<c>x1000
        // — c in 1/1000 curvature units, ±NB_MAX_C.
        {
            let mut s = String::new();
            for n in &self.notes {
                let Some(i) = n.bend else { continue };
                let Some(nb) = self.note_bends.get(i as usize) else { continue };
                if !nb.active() {
                    continue;
                }
                for (k, p) in nb.pts.iter().enumerate() {
                    let Some(c) = p.c else { continue };
                    if !s.is_empty() {
                        s.push(' ');
                    }
                    s.push_str(&format!(
                        "{}:{}:{}:{},{}",
                        n.ch & 0xF,
                        n.note & 0x7F,
                        n.start,
                        k,
                        (c * 1000.0).round() as i32
                    ));
                }
            }
            if !s.is_empty() {
                let s = format!("slooper-npbc {s}");
                tr.extend_from_slice(&vlq(0));
                tr.push(0xFF);
                tr.push(0x01);
                tr.extend_from_slice(&vlq(s.len() as u32));
                tr.extend_from_slice(s.as_bytes());
            }
        }

        // Flatten to (tick, event-bytes) and diff-sort.
        let mut ev: Vec<(u32, Vec<u8>)> = Vec::new();
        for n in &self.notes {
            ev.push((
                n.start,
                vec![0x90 | n.ch & 0xF, n.note & 0x7F, n.vel.clamp(1, 127)],
            ));
            ev.push((
                (n.start + n.len.max(1)).min(u32::MAX - 1),
                vec![0x80 | n.ch & 0xF, n.note & 0x7F, n.vel / 2],
            ));
        }
        for c in &self.ccs {
            ev.push((c.at, vec![0xB0 | c.ch & 0xF, c.num & 0x7F, c.val & 0x7F]));
        }
        for p in &self.press {
            ev.push((p.at, vec![0xD0 | p.ch & 0xF, p.val & 0x7F]));
        }
        // v42/MPE lanes: 0xE carries LSB then MSB (7-bit halves), 0xA is
        // (note, pressure) — standard SMF voice encodings.
        // v167 (pbc-1): the EXPORT law, not the audible lane — owned
        // curves join here baked at the old ±12 st roll law (lossy
        // interop; playback evaluates the raw curve as kind-7 events).
        let export_bends = self.bake_bends_for_export();
        for b in &export_bends {
            ev.push((
                b.at,
                vec![
                    0xE0 | b.ch & 0xF,
                    (b.val & 0x7F) as u8,
                    ((b.val >> 7) & 0x7F) as u8,
                ],
            ));
        }
        for p in &self.polys {
            ev.push((p.at, vec![0xA0 | p.ch & 0xF, p.note & 0x7F, p.val & 0x7F]));
        }
        // Wheel messages on one tick keep their order: the last one holds.
        ev.sort_by_key(|(t, b)| (*t, b[0] >> 4, if b[0] >> 4 == 0xE { 0 } else { b[1] }));
        let mut last = 0u32;
        for (t, b) in ev {
            let t = t.max(last);
            tr.extend_from_slice(&vlq(t - last));
            tr.extend_from_slice(&b);
            last = t;
        }
        tr.extend_from_slice(&vlq(0));
        tr.extend_from_slice(&[0xFF, 0x2F, 0x00]);

        let mut out: Vec<u8> = Vec::new();
        out.extend_from_slice(b"MThd");
        out.extend_from_slice(&6u32.to_be_bytes());
        out.extend_from_slice(&[0, 0, 0, 1]); // format 0, 1 track
        out.extend_from_slice(&PPQ.to_be_bytes());
        out.extend_from_slice(b"MTrk");
        out.extend_from_slice(&(tr.len() as u32).to_be_bytes());
        out.extend_from_slice(&tr);
        std::fs::write(path, out).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Parse a format-0/1 SMF. Notes are matched on→off (a retrigger of the
    /// same pitch ends the previous voice). Tempo comes from the first set
    /// tempo meta (default 120). Channel pressure landing inside a held
    /// note also stamps that note's pressure byte. Text meta
    /// `slooper-len <ticks>` restores a saved length.
    pub fn load_mid(path: &Path) -> Result<Pattern, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let b = bytes.as_slice();
        if b.len() < 14 || &b[0..4] != b"MThd" {
            return Err("not a SMF file (missing MThd)".into());
        }
        let ntrk = u16::from_be_bytes([b[10], b[11]]) as usize;
        let mut pat = Pattern::new(120);
        // v101: slooper-npb parses before notes exist — park links here,
        // resolve after the track loop once every note has its final
        // (ch, pitch, start) key.
        let mut nb_links: Vec<(u8, u8, u32, u32)> = Vec::new();
        // v264 (card t_0dc36e26): deferred (ch,pitch,start,pt_i,curvature).
        let mut nb_shapes: Vec<(u8, u8, u32, usize, f32)> = Vec::new();
        // v3010: finer point times (curve, point, t), applied with the links.
        let mut nb_times: Vec<(usize, usize, f32)> = Vec::new();
        // The recorded wheel, when the file keeps it apart (`slooper-whl`).
        let mut wheel: Option<Vec<Bend>> = None;
        let mut pos = 14usize;
        for tk in 0..ntrk {
            if pos + 8 > b.len() || &b[pos..pos + 4] != b"MTrk" {
                if tk == 0 {
                    return Err("missing MTrk chunk".into());
                }
                break;
            }
            let len = u32::from_be_bytes([b[pos + 4], b[pos + 5], b[pos + 6], b[pos + 7]]) as usize;
            let mut p = pos + 8;
            let end = (p + len).min(b.len());
            let mut tick = 0u32;
            let mut running = 0u8;
            // note → index of currently-held voice
            let mut held: std::collections::HashMap<(u8, u8), usize> = Default::default();
            while p < end {
                let (dt, np) = match read_vlq(b, p) {
                    Some(v) => v,
                    None => break,
                };
                p = np;
                tick = tick.wrapping_add(dt);
                if p >= end {
                    break;
                }
                let mut st = b[p];
                if st < 0x80 {
                    st = running; // running status
                } else {
                    p += 1;
                }
                if p >= end {
                    // Truncated chunk: status with no room for its payload.
                    break;
                }
                if st == 0xFF {
                    // Meta: type + length + data.
                    let mt = b[p];
                    p += 1;
                    let (ml, np) = read_vlq(b, p).ok_or("truncated meta")?;
                    p = np;
                    let data = &b[p.min(end)..(p + ml as usize).min(end)];
                    p += ml as usize;
                    match mt {
                        0x51 if data.len() == 3 => {
                            let us = u32::from_be_bytes([0, data[0], data[1], data[2]]);
                            pat.bpm = (60_000_000 / us.max(1)).clamp(1, u16::MAX as u32) as u16;
                        }
                        0x01 => {
                            let txt = String::from_utf8_lossy(data).into_owned();
                            if let Some(rest) = txt.strip_prefix("slooper-len ") {
                                if let Ok(v) = rest.trim().parse::<u32>() {
                                    pat.len_ticks = v;
                                }
                            } else if let Some(rest) = txt.strip_prefix("slooper-bnd") {
                                // v52 R6: editable bend segments.
                                for g in rest.split_whitespace() {
                                    let f: Vec<&str> = g.split(':').collect();
                                    if let ["ch", ch] = f[..] {
                                        pat.glide_ch = ch.parse::<u8>().unwrap_or(0) & 0xF;
                                    }
                                    if f.len() == 5 {
                                        if let (Ok(t0), Ok(v0), Ok(t1), Ok(v1), Ok(cv)) = (
                                            f[0].parse::<u32>(),
                                            f[1].parse::<i32>(),
                                            f[2].parse::<u32>(),
                                            f[3].parse::<i32>(),
                                            f[4].parse::<i32>(),
                                        ) {
                                            pat.bend_segs.push(BendSeg {
                                                t0,
                                                v0: v0 as f32 / 100.0,
                                                t1,
                                                v1: v1 as f32 / 100.0,
                                                curve: cv as f32,
                                            });
                                        }
                                    }
                                }
                            } else if let Some(rest) = txt.strip_prefix("slooper-whl") {
                                let lane = wheel.get_or_insert_default();
                                for g in rest.split_whitespace() {
                                    let mut f = g.split(':').map(str::parse::<u32>);
                                    if let (Some(Ok(ch)), Some(Ok(val)), Some(Ok(at))) =
                                        (f.next(), f.next(), f.next())
                                    {
                                        lane.push(Bend {
                                            ch: (ch & 0xF) as u8,
                                            val: (val & 0x3FFF) as u16,
                                            at,
                                        });
                                    }
                                }
                            } else if let Some(rest) = txt.strip_prefix("slooper-npbc") {
                                // v264 (card t_0dc36e26): deferred per-point
                                // curvatures — <ch>:<pitch>:<start>:<pt-i>,<c>x1000;
                                // applied AFTER the npb links below. Tested
                                // BEFORE `slooper-npb` — that prefix would
                                // otherwise swallow it.
                                for g in rest.split_whitespace() {
                                    let f: Vec<&str> = g.splitn(4, ':').collect();
                                    if f.len() != 4 {
                                        continue;
                                    }
                                    let (Ok(ch), Ok(pitch), Ok(start)) = (
                                        f[0].parse::<u8>(),
                                        f[1].parse::<u8>(),
                                        f[2].parse::<u32>(),
                                    ) else {
                                        continue;
                                    };
                                    let mut pv = f[3].split(',');
                                    let (pi, cv) = match (pv.next(), pv.next()) {
                                        (Some(a), Some(b)) => {
                                            match (a.parse::<usize>(), b.parse::<i32>()) {
                                                (Ok(pi), Ok(cv)) => (pi, cv),
                                                _ => continue,
                                            }
                                        }
                                        _ => continue,
                                    };
                                    nb_shapes.push((
                                        ch & 0xF,
                                        pitch & 0x7F,
                                        start,
                                        pi,
                                        cv as f32 / 1000.0,
                                    ));
                                }
                            } else if let Some(rest) = txt.strip_prefix("slooper-nbt") {
                                for g in rest.split_whitespace() {
                                    let Some((e, p)) = g.split_once(':') else { continue };
                                    let Some((pi, t)) = p.split_once(',') else { continue };
                                    if let (Ok(e), Ok(pi), Ok(t)) = (e.parse(), pi.parse(), t.parse::<u32>()) {
                                        nb_times.push((e, pi, (t as f64 / 1e6) as f32));
                                    }
                                }
                            } else if let Some(rest) = txt.strip_prefix("slooper-npb") {
                                // v101 (pb-2): in-roll per-note pitch curves.
                                for g in rest.split_whitespace() {
                                    let f: Vec<&str> = g.splitn(4, ':').collect();
                                    if f.len() != 4 {
                                        continue;
                                    }
                                    let (Ok(ch), Ok(pitch), Ok(start)) = (
                                        f[0].parse::<u8>(),
                                        f[1].parse::<u8>(),
                                        f[2].parse::<u32>(),
                                    ) else {
                                        continue;
                                    };
                                    let mut pts = Vec::new();
                                    for q in f[3].split('@') {
                                        let t: Vec<&str> = q.split(':').collect();
                                        if t.len() != 2 {
                                            continue;
                                        }
                                        if let (Ok(tt), Ok(cc)) =
                                            (t[0].parse::<u32>(), t[1].parse::<i32>())
                                        {
                                            pts.push(NBPt::plain(tt as f32 / 1000.0, cc as f32 / 100.0));
                                        }
                                    }
                                    // Sanitized once the finer times are in.
                                    let nb = NoteBend { pts };
                                    if !nb.active() {
                                        continue;
                                    }
                                    pat.note_bends.push(nb);
                                    nb_links.push((
                                        ch & 0xF,
                                        pitch & 0x7F,
                                        start,
                                        (pat.note_bends.len() - 1) as u32,
                                    ));
                                }
                            }
                        }
                        0x2F => break, // end of track
                        _ => {}
                    }
                    continue;
                }
                if st == 0xF0 || st == 0xF7 {
                    // SysEx: skip payload.
                    let (ml, np) = read_vlq(b, p).ok_or("truncated sysex")?;
                    p = np + ml as usize;
                    continue;
                }
                let hi = st & 0xF0;
                let ch = st & 0x0F;
                match hi {
                    0x90 | 0x80 => {
                        if p + 2 > end {
                            break;
                        }
                        let (note, vel) = (b[p] & 0x7F, b[p + 1]);
                        p += 2;
                        if hi == 0x90 && vel > 0 {
                            running = st;
                            if let Some(prev) = held.remove(&(ch, note)) {
                                pat.notes[prev].len = tick - pat.notes[prev].start;
                            }
                            pat.notes.push(Note {
                                ch,
                                note,
                                vel,
                                press: 0,
                                start: tick,
                                len: 1,
                            bend: None,});
                            held.insert((ch, note), pat.notes.len() - 1);
                        } else if let Some(prev) = held.remove(&(ch, note)) {
                            running = st;
                            pat.notes[prev].len = (tick - pat.notes[prev].start).max(1);
                        }
                    }
                    0xB0 => {
                        if p + 2 > end {
                            break;
                        }
                        pat.ccs.push(Cc {
                            ch,
                            num: b[p],
                            val: b[p + 1],
                            at: tick,
                        });
                        p += 2;
                        running = st;
                    }
                    0xD0 => {
                        if p >= end {
                            break;
                        }
                        pat.press.push(Press {
                            ch,
                            val: b[p],
                            at: tick,
                        });
                        p += 1;
                        running = st;
                    }
                    0xC0 => {
                        // Program change: one data byte.
                        if p + 1 > end {
                            break;
                        }
                        p += 1;
                        running = st;
                    }
                    0xE0 => {
                        // Pitch bend: TWO data bytes (LSB, MSB). Consuming
                        // one desynced the stream — every event after the
                        // first bend in a file parsed as garbage.
                        // v42/MPE: captured into the bend lane (14-bit).
                        if p + 2 > end {
                            break;
                        }
                        pat.bends.push(Bend {
                            ch,
                            val: ((b[p + 1] as u16) << 7) | (b[p] as u16),
                            at: tick,
                        });
                        p += 2;
                        running = st;
                    }
                    0xA0 => {
                        // Poly aftertouch: two data bytes. v42/MPE: kept as
                        // a per-note pressure lane.
                        if p + 2 > end {
                            break;
                        }
                        pat.polys.push(Poly {
                            ch,
                            note: b[p] & 0x7F,
                            val: b[p + 1] & 0x7F,
                            at: tick,
                        });
                        p += 2;
                        running = st;
                    }
                    0xF0 => {
                        // System common/realtime: nothing here belongs to
                        // the pattern model; skip the right number of
                        // payload bytes so the stream stays aligned.
                        let extra: usize = match st {
                            0xF2 => 2,
                            0xF3 => 1,
                            _ => 0,
                        };
                        if p + extra > end {
                            break;
                        }
                        p += extra;
                    }
                    _ => break,
                }
            }
            // Any note still held at end-of-track rings to the pattern end.
            for idx in held.values() {
                let n = &mut pat.notes[*idx];
                n.len = pat.len_ticks.saturating_sub(n.start).max(1);
            }
            pos = end;
        }
        // Stamp each note with the LAST channel pressure at/under its start
        // (that is the pressure the finger was holding it with).
        for n in &mut pat.notes {
            if let Some(p) = pat
                .press
                .iter()
                .rev()
                .find(|p| p.ch == n.ch && p.at <= n.start)
            {
                n.press = p.val;
            }
        }
        // v3010: finer times before sanitizing, or points less than 1/1000
        // apart would count as one. Each only refines the time it has.
        for (e, pi, t) in nb_times {
            if let Some(p) = pat.note_bends.get_mut(e).and_then(|nb| nb.pts.get_mut(pi)) {
                if (p.t - t).abs() < 0.51e-3 {
                    p.t = t;
                }
            }
        }
        pat.note_bends.iter_mut().for_each(NoteBend::sanitize);
        // v101 (pb-2): attach parsed curves to their owning notes by the
        // exact (ch, pitch, start) key (the meta is written per OWNING
        // note, so the key is the author identity; first match wins).
        for (ch, pitch, start, idx) in nb_links.iter().copied() {
            if let Some(n) = pat
                .notes
                .iter_mut()
                .find(|n| n.ch == ch && n.note == pitch && n.start == start && n.bend.is_none())
            {
                n.bend = Some(idx);
            }
        }
        // v264 (card t_0dc36e26): apply the deferred per-point CURVATUREs
        // (slooper-npbc). The file's baked 0xE lane already SOUNDS them
        // (save bakes after shaping); this informs the EDITOR so the
        // strip re-reads the saved types. Same author key as the links;
        // a shape for a point that sanitize dropped simply lands nowhere.
        for &(ch, pitch, start, pi, c) in nb_shapes.iter() {
            for &(lch, lpitch, lstart, lidx) in nb_links.iter() {
                if lch == ch && lpitch == pitch && lstart == start {
                    if let Some(nb) = pat.note_bends.get_mut(lidx as usize) {
                        if let Some(p) = nb.pts.get_mut(pi) {
                            p.c = Some(c.clamp(-NB_MAX_C, NB_MAX_C));
                        }
                    }
                }
            }
        }
        // The 0xE events of a file with glides or curves are (also) their
        // baked form, which must not come back as a recorded wheel.
        if let Some(w) = wheel {
            pat.bends = w;
        } else if pat.glides_trace_wheel() {
            // v0.25 and older turned a recorded wheel into glides on load.
            // Nobody edited these, so the messages are still the original.
            pat.bend_segs.clear();
        } else if !pat.bend_segs.is_empty() {
            pat.bends.clear();
        } else {
            // Curves without a wheel record: slooper baked only inside the
            // curve notes, plus one message on their end tick (center, or
            // the curve's last value up to v0.24). Files older than the
            // record may hold a real wheel around those.
            let regs = pat.curve_regions();
            let mut ends: Vec<(u32, u16)> = Vec::new();
            for n in &pat.notes {
                if let Some(nb) = n.bend.and_then(|i| pat.note_bends.get(i as usize)) {
                    let end = n.start.saturating_add(n.len.max(1));
                    ends.extend([(end, st_to_bend(0.0)), (end, st_to_bend(nb.cents_at(1.0) * 0.01))]);
                }
            }
            pat.bends.retain(|b| {
                !ends.contains(&(b.at, b.val)) && !Pattern::in_curve_region(&regs, b.at)
            });
        }
        // v101 (pb-2, spec § 6): glides on a note migrate ONCE into its
        // curve (orphans stay); the rest are baked for playback.
        pat.migrate_bend_segs();
        pat.bake_bends();
        pat.sort();
        if pat.len_ticks == 0
            || pat.len_ticks < pat.notes.iter().map(|n| n.start + n.len).max().unwrap_or(0)
        {
            pat.quantize_grid(1, false);
        }
        Ok(pat)
    }
}

fn vlq(mut v: u32) -> Vec<u8> {
    let mut out = vec![(v & 0x7F) as u8];
    v >>= 7;
    while v > 0 {
        out.push(((v & 0x7F) as u8) | 0x80);
        v >>= 7;
    }
    out.reverse();
    out
}

fn read_vlq(b: &[u8], mut p: usize) -> Option<(u32, usize)> {
    let mut v = 0u32;
    loop {
        let x = *b.get(p)?;
        v = (v << 7) | (x & 0x7F) as u32;
        p += 1;
        if x & 0x80 == 0 {
            return Some((v, p));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// v42: merged_with layers BOTH patterns additively — every event
    /// survives, lanes stay sorted, the longer length wins.
    #[test]
    fn v42_merged_with_layers_every_lane() {
        let mut a = Pattern::new(120);
        a.notes.push(Note {
            ch: 0,
            note: 60,
            vel: 90,
            press: 0,
            start: 0,
            len: 96,
        bend: None,});
        a.bends.push(Bend {
            ch: 0,
            val: 8192,
            at: 10,
        });
        let mut b = Pattern::new(120);
        b.len_ticks = 8 * 4 * PPQ as u32;
        b.notes.push(Note {
            ch: 1,
            note: 64,
            vel: 70,
            press: 0,
            start: 24,
            len: 48,
        bend: None,});
        b.polys.push(Poly {
            ch: 0,
            note: 60,
            val: 33,
            at: 5,
        });
        let m = a.merged_with(&b);
        assert_eq!(m.notes.len(), 2, "both notes keep sounding");
        assert_eq!(m.notes[0].note, 60);
        assert_eq!(m.notes[1].note, 64);
        assert_eq!(m.bends.len(), 1);
        assert_eq!(m.polys.len(), 1);
        assert_eq!(m.len_ticks, b.len_ticks, "the longer pattern sets length");
    }

    #[test]
    fn pattern_roundtrips_through_smf() {
        let mut p = Pattern::new(96);
        p.notes.push(Note {
            ch: 0,
            note: 60,
            vel: 100,
            press: 40,
            start: 0,
            len: 240,
        bend: None,});
        p.notes.push(Note {
            ch: 1,
            note: 67,
            vel: 80,
            press: 0,
            start: 240,
            len: 240,
        bend: None,});
        p.ccs.push(Cc {
            ch: 0,
            num: 7,
            val: 90,
            at: 120,
        });
        p.press.push(Press {
            ch: 1,
            val: 40,
            at: 200,
        });
        p.len_ticks = 960;
        let dir = std::env::temp_dir().join("sp-midipat-rt");
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("pat.mid");
        p.save_mid(&f).unwrap();
        let q = Pattern::load_mid(&f).unwrap();
        assert_eq!(q.bpm, 96);
        assert_eq!(q.len_ticks, 960);
        assert_eq!(q.notes.len(), 2);
        let n0 = q.notes.iter().find(|n| n.note == 60).unwrap();
        assert_eq!((n0.vel, n0.start, n0.len), (100, 0, 240));
        // Channel pressure (ch 1 @ 200) stamps the note held on that channel.
        let n1 = q.notes.iter().find(|n| n.note == 67).unwrap();
        assert_eq!(n1.press, 40, "channel pressure stamped onto the held note");
        assert!(q.ccs.iter().any(|c| c.num == 7 && c.val == 90));
    }

    #[test]
    fn tick_sample_conversion_tracks_tempo() {
        let p = Pattern::new(120);
        // One quarter note at 120 BPM = 0.5 s = 24000 samples @48k.
        assert_eq!(p.ticks_to_samples(PPQ as u32, 48_000), 24_000);
        assert_eq!(p.samples_to_ticks(24_000, 48_000), PPQ as u32);
    }

    /// v303: quantize snaps to the NEAREST line (ties up), lengths to the
    /// nearest multiple (>= one step) — values on BOTH sides of the midpoint.
    #[test]
    fn v303_quantize_grid_snaps_to_nearest_not_floor() {
        let step = PPQ as u32 / 4; // 16th grid
        assert_eq!(step, 120);
        // (start, len) -> (start', len')
        let cases = [
            (110, 100, 120, 120),
            (59, 70, 0, 120),
            (61, 70, 120, 120),
            (60, 179, 120, 120), // tie start rounds UP; len 179 < 180 -> 1 step
            (180, 180, 240, 240), // tie len rounds up too
            (959, 959, 960, 960),
            (0, 0, 0, 120), // zero length never below one step
            (1920, 100, 1920, 120), // ends inside bar 2
        ];
        let mut p = Pattern::new(120);
        for &(s, l, _, _) in &cases {
            p.notes.push(Note { ch: 0, note: 60, vel: 90, press: 0, start: s, len: l, bend: None });
        }
        p.quantize_grid(step, true);
        for (n, &(s, l, es, el)) in p.notes.iter().zip(cases.iter()) {
            assert_eq!((n.start, n.len), (es, el), "start {s} len {l}");
        }
        // The pattern grows to whole 4/4 bars: 2040 ticks -> two bars.
        assert_eq!(p.len_ticks, 2 * 4 * PPQ as u32);
        // snap=false leaves notes alone
        let mut q = Pattern::new(120);
        q.notes.push(Note { ch: 0, note: 60, vel: 90, press: 0, start: 110, len: 100, bend: None });
        q.quantize_grid(step, false);
        assert_eq!((q.notes[0].start, q.notes[0].len), (110, 100));
    }

    #[test]
    fn v994_fractional_grid_preserves_pattern_bar_roundup() {
        let mut pat = Pattern::new(120);
        pat.notes.push(Note {
            ch: 0, note: 60, vel: 100, press: 0, start: 1645, len: 275, bend: None,
        });
        // The snapped tail is exactly one bar; rounding uses the snapped notes.
        pat.quantize_fractional_grid(crate::quantize::denom_step_f(PPQ.into(), 7));
        assert_eq!((pat.notes[0].start, pat.notes[0].len), (1646, 274));
        assert_eq!(pat.len_ticks, 1920);

        pat.notes[0].len = 548;
        pat.quantize_fractional_grid(crate::quantize::denom_step_f(PPQ.into(), 7));
        assert_eq!(pat.notes[0].len, 549);
        assert_eq!(pat.len_ticks, 3840);
    }

    #[test]
    fn smf_pitch_bend_and_syscommon_keep_the_stream_aligned() {
        // Track: C-3 on; PITCH BEND (2 bytes, LSB/MSB); C#3 on via
        // RUNNING status / off; poly-aftertouch; a system-realtime byte.
        let mut trk: Vec<u8> = Vec::new();
        trk.extend_from_slice(&[0x00, 0x90, 60, 100]); // C-3 on
        trk.extend_from_slice(&[0x00, 0xE0, 0x40, 0x20]); // pitch bend (2 bytes!)
                                                          // explicit note-on at 16 (a mis-sized pitch-bend skip would
                                                          // consume THIS status byte), then running-status note-off
        trk.extend_from_slice(&[0x10, 0x90, 61, 100]);
        trk.extend_from_slice(&[0x00, 61, 0x00]);
        trk.extend_from_slice(&[0x00, 0xA0, 60, 50]); // poly aftertouch (2 bytes)
        trk.extend_from_slice(&[0x00, 0xFA]); // timing clock (realtime, 0 bytes)
        trk.extend_from_slice(&[0x00, 0xFF, 0x2F, 0x00]); // end of track
        let mut b: Vec<u8> = Vec::new();
        b.extend_from_slice(b"MThd");
        b.extend_from_slice(&6u32.to_be_bytes());
        b.extend_from_slice(&[0, 0, 0, 1, 0x01, 0xE0]); // fmt 0, 1 track, 480 PPQ
        b.extend_from_slice(b"MTrk");
        b.extend_from_slice(&(trk.len() as u32).to_be_bytes());
        b.extend_from_slice(&trk);
        let dir = std::env::temp_dir().join("sp-smfalign.mid");
        std::fs::write(&dir, &b).unwrap();
        let pat = Pattern::load_mid(&dir).expect("parse");
        let notes: Vec<(u8, u32, u32)> =
            pat.notes.iter().map(|n| (n.note, n.start, n.len)).collect();
        assert_eq!(
            notes,
            vec![(60, 0, 4 * PPQ as u32), (61, 16, 1)],
            "pitch bend must consume exactly its two payload bytes \
             (one-byte consumption desynced every following event)"
        );
        // v42/MPE: the bend and poly-AT messages in this file are kept.
        assert_eq!(
            pat.bends,
            vec![Bend {
                ch: 0,
                val: 0x20 << 7 | 0x40,
                at: 0
            }],
            "pitch bend captured into the bend lane (14-bit)"
        );
        assert_eq!(
            pat.polys,
            vec![Poly {
                ch: 0,
                note: 60,
                val: 50,
                at: 0x10
            }],
            "poly aftertouch captured into the poly lane"
        );
    }

    /// v42/MPE: both new lanes must survive a save/load round trip.
    #[test]
    fn v42_mpe_lanes_roundtrip_through_smf() {
        let mut p = Pattern::new(120);
        p.bends.push(Bend {
            ch: 3,
            val: 8392,
            at: 100,
        });
        p.bends.push(Bend {
            ch: 3,
            val: 0,
            at: 200,
        });
        p.polys.push(Poly {
            ch: 5,
            note: 64,
            val: 77,
            at: 150,
        });
        let f = std::env::temp_dir().join(format!("sp-mpe-rt-{}.mid", std::process::id()));
        p.save_mid(&f).unwrap();
        let q = Pattern::load_mid(&f).unwrap();
        assert_eq!(q.bends, p.bends, "bend lane round trip");
        assert_eq!(q.polys, p.polys, "poly lane round trip");
        std::fs::remove_file(&f).ok();
    }

    #[test]
    fn v52_bend_seg_bake_curve_and_linearity() {
        // A straight (curve 0) glide bakes its midpoint exactly; a +100
        // curve bulges EARLY (ease-out), a -100 curve SAGS (ease-in),
        // and the bake is monotonic (no wiggle) at full curvature.
        let mut pat = Pattern::new(120);
        pat.bend_segs.push(BendSeg {
            t0: 0,
            v0: 0.0,
            t1: 480,
            v1: 6.0,
            curve: 0.0,
        });
        pat.bake_bends();
        assert!(!pat.glide_bends.is_empty());
        assert_eq!(pat.glide_bends.first().unwrap().val, st_to_bend(0.0));
        assert_eq!(pat.glide_bends.last().unwrap().val, st_to_bend(6.0));
        let at = |p: &Pattern, t: u32| {
            p.glide_bends
                .iter()
                .min_by_key(|b| (b.at as i64 - t as i64).abs())
                .unwrap()
                .val
        };
        assert!((bend_to_st(at(&pat, 240)) - 3.0).abs() < 0.1, "linear mid");
        let mut early = pat.clone();
        early.bend_segs[0].curve = 100.0;
        early.bake_bends();
        assert!(
            bend_to_st(at(&early, 120)) > 2.0,
            "curve +100 must bulge early, got {:.2} st",
            bend_to_st(at(&early, 120))
        );
        let mut late = pat.clone();
        late.bend_segs[0].curve = -100.0;
        late.bake_bends();
        assert!(
            bend_to_st(at(&late, 120)) < 1.2,
            "curve -100 must sag, got {:.2} st",
            bend_to_st(at(&late, 120))
        );
        for w in early.glide_bends.windows(2) {
            assert!(w[1].val >= w[0].val, "bake must stay monotonic");
        }
    }

    #[test]
    fn v52_bend_segs_roundtrip_through_mid() {
        // v101 CONTRACT CHANGE (spec § 6): an OWNED segment now MIGRATES
        // to its note's pitch-curve on load — the file format is
        // unchanged (slooper-bnd still written for un-migrated/legacy
        // readers, the baked 0xE lane carries the sound for everyone).
        // Orphan segs (no containing note) keep the OLD contract: the
        // editable layer survives verbatim and re-bakes equal.
        let mut p = Pattern::new(120);
        p.notes.push(Note {
            ch: 0,
            note: 60,
            vel: 100,
            press: 0,
            start: 0,
            len: 240,
        bend: None,});
        p.bend_segs.push(BendSeg {
            t0: 300,
            v0: 0.0,
            t1: 400,
            v1: -3.5,
            curve: 65.0,
        });
        p.bake_bends();
        let f = std::env::temp_dir().join(format!("sp-v52bnd-{}.mid", std::process::id()));
        p.save_mid(&f).unwrap();
        let q = Pattern::load_mid(&f).unwrap();
        assert_eq!(q.bend_segs.len(), 1, "orphan editable layer survives the file");
        let g = &q.bend_segs[0];
        assert_eq!((g.t0, g.t1), (300, 400));
        assert!(g.v0.abs() < 0.011 && (g.v1 + 3.5).abs() < 0.011);
        assert!((g.curve - 65.0).abs() < 0.51);
        // The meta is authoritative: the playback lane re-bakes equal.
        assert_eq!(q.glide_bends.len(), p.glide_bends.len(), "rebaked lane matches");
        // And a seg that LIVES INSIDE a note now arrives as a curve.
        let mut p2 = Pattern::new(120);
        p2.notes.push(Note {
            ch: 0,
            note: 60,
            vel: 100,
            press: 0,
            start: 0,
            len: 240,
            bend: None,
        });
        p2.bend_segs.push(BendSeg {
            t0: 20,
            v0: 0.0,
            t1: 200,
            v1: -2.0,
            curve: 0.0,
        });
        let f2 = std::env::temp_dir().join(format!("sp-v52bnd2-{}.mid", std::process::id()));
        p2.save_mid(&f2).unwrap();
        let q2 = Pattern::load_mid(&f2).unwrap();
        std::fs::remove_file(&f).ok();
        std::fs::remove_file(&f2).ok();
        assert!(q2.bend_segs.is_empty(), "owned seg migrated away");
        assert!(q2.notes[0].bend.is_some(), "…into the owning note's curve");
        // v167 (pbc-1) CONTRACT CHANGE: owned curves LEFT the audible
        // lane — the curve itself is the playback carrier (sample-accurate
        // kind-7 events); old-app/foreign readers still receive the baked
        // 0xE lane through the EXPORT bake (file shape unchanged there).
        assert!(q2.lane_bends().next().is_none(), "v167: audible lane excludes owned curves");
        assert!(
            crate::audio::pattern_curve_events(&q2, 48_000)
                .iter()
                .any(|e| e.1 == crate::audio::KIND_CURVE),
            "curve carrier survives the file"
        );
        assert!(!q2.bake_bends_for_export().is_empty(), "export bake keeps the old shape");
    }

    #[test]
    fn v52_bend_import_raw_bends_show_as_polyline_segs() {
        // A foreign file's raw 0xE events (no slooper-bnd meta) stay a
        // wheel lane; the strip shows them as straight glides (v1860).
        let mut p = Pattern::new(120);
        p.notes.push(Note {
            ch: 0,
            note: 60,
            vel: 90,
            press: 0,
            start: 0,
            len: 480,
        bend: None,});
        p.bends.push(Bend {
            ch: 0,
            val: st_to_bend(2.0),
            at: 96,
        });
        p.bends.push(Bend {
            ch: 0,
            val: st_to_bend(-1.0),
            at: 192,
        });
        let f = std::env::temp_dir().join(format!("sp-v52bndi-{}.mid", std::process::id()));
        p.save_mid(&f).unwrap();
        let q = Pattern::load_mid(&f).unwrap();
        assert_eq!(q.bends.len(), 2, "raw bends untouched");
        assert!(q.bend_segs.is_empty(), "a wheel is not a glide until edited");
        assert_eq!(q.strip_segs().len(), 1, "shown as one polyline seg");
        let g = q.strip_segs()[0];
        assert_eq!((g.t0, g.t1), (96, 192));
        assert!((bend_to_st(st_to_bend(2.0)) - g.v0).abs() < 0.01);
        assert!((g.v1 + 1.0).abs() < 0.011);
        assert_eq!(g.curve, 0.0);
        std::fs::remove_file(&f).ok();
    }

    // ------------------------------------------------------------------
    // v101 (pb-2): per-note pitch curves — model, PCHIP, derived bake,
    // migration, remap, SMF round-trip. Spec: docs/SAMPLER-PITCH.md §5-6.
    // Every pin is sabotage-verified: the assertion FAILS when the
    // behavior under test is broken (both polarities where meaningful).
    // ------------------------------------------------------------------

    #[test]
    fn v101_pchip_two_points_are_exactly_linear_and_hold() {
        let c = NoteBend::new(vec![(0.0, 0.0), (1.0, 1200.0)]);
        // Exact lerp everywhere between, hold-first/hold-last outside.
        for i in 0..=10 {
            let t = i as f32 / 10.0;
            assert!((c.cents_at(t) - t * 1200.0).abs() < 1e-3, "t {t}");
        }
        assert_eq!(c.cents_at(-0.5), 0.0, "hold first");
        assert_eq!(c.cents_at(3.0), 1200.0, "hold last — 808 slides stay put");
    }

    #[test]
    fn v101_pchip_never_overshoots_its_control_values() {
        // Vibrato-ish zig-zag: every segment is monotone, so a curve
        // that overshoots between points is the classic Catmull-Rom bug.
        let c = NoteBend::new(vec![
            (0.0, 0.0),
            (0.2, 500.0),
            (0.4, -500.0),
            (0.6, 1200.0),
            (0.8, -1200.0),
            (1.0, 0.0),
        ]);
        // Piecewise bounds: between control points the value must stay
        // within that segment's [min(y), max(y)].
        let mut i = 0;
        while i + 1 < c.pts.len() {
            let (a, b) = (c.pts[i], c.pts[i + 1]);
            let lo = a.cents.min(b.cents);
            let hi = a.cents.max(b.cents);
            for k in 0..=40 {
                let t = a.t + (b.t - a.t) * k as f32 / 40.0;
                let v = c.cents_at(t);
                assert!(
                    v >= lo - 1e-3 && v <= hi + 1e-3,
                    "overshoot at t {t}: {v} outside [{lo},{hi}]"
                );
            }
            i += 1;
        }
        // Control points are hit EXACTLY (a curve must render as drawn).
        for p in &c.pts {
            assert!((c.cents_at(p.t) - p.cents).abs() < 1e-3);
        }
    }

    #[test]
    fn v101_sanitize_clamps_sorts_dedupes_and_caps() {
        // Unsorted, out-of-range, duplicated t, over-cap count.
        let mut pts = vec![(0.5, 9999.0), (0.0, 0.0), (0.5, -50.0)];
        for i in 1..40 {
            pts.push((i as f32 / 60.0, 10.0));
        }
        pts.extend((0..1100).map(|i| (i as f32 / 1100.0, 5.0)));
        let c = NoteBend::new(pts);
        assert!(c.pts.len() <= NB_MAX_PTS, "cap enforced");
        for w in c.pts.windows(2) {
            assert!(w[0].t < w[1].t, "strictly increasing t: {:?}", c.pts);
        }
        for p in &c.pts {
            assert!(p.t >= 0.0 && p.t <= 1.0, "t clamped");
            assert!(p.cents >= -NB_MAX_CENTS && p.cents <= NB_MAX_CENTS, "cents clamped");
        }
        // Empty curve = no bend, no panic.
        assert_eq!(NoteBend::default().cents_at(0.5), 0.0);
    }

    #[test]
    fn v101_curve_bakes_dense_on_the_lane_and_holds_last() {
        // A -12 st -> +12 st slide over a 480-tick note: dense 8-tick
        // grid, first sample -full-scale, LAST IN-SPAN sample +full-scale
        // (hold-last while the note sounds).
        // v167 (pbc-1) RETARGETED: this is the EXPORT law now — the
        // audible lane never carries owned curves (they play as
        // sample-accurate kind-7 events; see v167_curve_* pins).
        // v214 (card t_924382a8) RETARGETED again: bends are PER-NOTE —
        // the lane's FINAL entry (at the note-end tick) hands the channel
        // back to center; the sweep itself still never returns inside the
        // note.
        let mut p = Pattern::new(120);
        let mut n = Note {
            ch: 0,
            note: 36,
            vel: 100,
            press: 0,
            start: 0,
            len: 480,
            bend: None,
        };
        p.note_bends.push(NoteBend::new(vec![(0.0, -1200.0), (1.0, 1200.0)]));
        n.bend = Some(0);
        p.notes.push(n);
        // A plain note starting where the curve ends must not lose the
        // hand-back (it would inherit the curve's end value).
        p.notes.push(Note { note: 40, start: 480, bend: None, ..n });
        p.bake_bends();
        assert!(p.lane_bends().next().is_none(), "v167: the audible lane EXCLUDES owned curves");
        assert_eq!(p.curve_regions(), vec![(0, 480)], "the curve owns its note window");
        let lane = p.bake_bends_for_export();
        assert!(!lane.is_empty(), "curve must populate the EXPORT lane");
        assert_eq!(lane.first().unwrap().at, 0);
        assert_eq!(lane.first().unwrap().val, st_to_bend(-12.0), "starts at -full");
        assert_eq!(lane.last().unwrap().at, 480);
        assert_eq!(
            lane.last().unwrap().val,
            st_to_bend(0.0),
            "v214: the end tick hands the channel back to center"
        );
        let top = lane.iter().rfind(|b| b.at < 480).unwrap();
        assert_eq!(
            (top.at, top.val),
            (472, st_to_bend(11.6)),
            "last in-span sample rides just under +full (11.6 st at tick 472)"
        );
        let mid = lane.iter().find(|b| b.at == 240).unwrap();
        assert_eq!(mid.val, st_to_bend(0.0), "midpoint crosses zero");
        assert_eq!(lane.len(), 61, "dense 8-tick grid, same density as bake_seg");
        // Monotonic across the span — no wobble (only the v214 end
        // hand-back may step down, and only at the note-end tick).
        for w in lane.windows(2).filter(|w| w[1].at < 480) {
            assert!(w[0].val < w[1].val, "monotonic sweep, ticks {}->{}", w[0].at, w[1].at);
            assert_eq!(w[1].at - w[0].at, 8);
        }
    }

    #[test]
    fn v101_overlapping_curves_last_onset_wins() {
        // Note A (onset 0) sweeps DOWN, note B (onset 128) sweeps UP.
        // Where both cover a tick, the LATER onset (B) owns the lane.
        let mut p = Pattern::new(120);
        p.note_bends.push(NoteBend::new(vec![(0.0, -1200.0), (1.0, -1200.0)]));
        p.note_bends.push(NoteBend::new(vec![(0.0, 1200.0), (1.0, 1200.0)]));
        p.notes.push(Note {
            ch: 0,
            note: 60,
            vel: 100,
            press: 0,
            start: 0,
            len: 480,
            bend: Some(0),
        });
        p.notes.push(Note {
            ch: 0,
            note: 64,
            vel: 100,
            press: 0,
            start: 128,
            len: 480,
            bend: Some(1),
        });
        p.bake_bends();
        // v167 (pbc-1): last-onset-wins is the EXPORT law now (playback
        // delivers each note's own curve as kind-7 events).
        let lane = p.bake_bends_for_export();
        // In the overlap (ticks 128..480) the lane must sit at B's +full.
        for b in lane.iter().filter(|b| b.at >= 136 && b.at <= 472) {
            assert_eq!(b.val, st_to_bend(12.0), "tick {}: last-onset B must own", b.at);
        }
        // Before B's onset A owns it (sabotage polarity: would also be
        // true if the merge dropped everything — pin both sides).
        let a_own = lane.iter().find(|b| b.at == 64).unwrap();
        assert_eq!(a_own.val, st_to_bend(-12.0), "A owns pre-B territory");
    }

    #[test]
    fn v101_migrate_moves_owned_segs_and_keeps_orphans_lane_untouched() {
        // note 0..240 owns seg 20..220; orphan seg 300..400 sits in a gap.
        let mut p = Pattern::new(120);
        p.notes.push(Note {
            ch: 0,
            note: 60,
            vel: 100,
            press: 0,
            start: 0,
            len: 240,
            bend: None,
        });
        p.bend_segs.push(BendSeg {
            t0: 20,
            v0: 0.0,
            t1: 220,
            v1: 5.0,
            curve: 0.0,
        });
        p.bend_segs.push(BendSeg {
            t0: 300,
            v0: -2.0,
            t1: 400,
            v1: 0.0,
            curve: 0.0,
        });
        // A second note carries a WARPED owned seg (curve +100): the
        // legacy warp must land as an extra midpoint (2->3 pts).
        p.notes.push(Note {
            ch: 0,
            note: 65,
            vel: 100,
            press: 0,
            start: 480,
            len: 240,
            bend: None,
        });
        p.bend_segs.push(BendSeg {
            t0: 500,
            v0: 0.0,
            t1: 700,
            v1: 10.0,
            curve: 100.0,
        });
        p.bake_bends();
        let lane_before = p.glide_bends.clone();
        p.migrate_bend_segs();
        assert_eq!(p.glide_bends, lane_before, "migration NEVER touches the audio lane");
        assert_eq!(p.bend_segs.len(), 1, "orphan seg survives in the legacy strip");
        assert_eq!(p.bend_segs[0].t0, 300);
        assert!(p.notes[0].bend.is_some(), "owning note gained the curve");
        let c = &p.note_bends[p.notes[0].bend.unwrap() as usize];
        assert_eq!(c.pts.len(), 2, "curve-0 seg -> linear 2-pt curve");
        assert!((c.pts[0].t - 20.0 / 240.0).abs() < 1e-4);
        assert!((c.pts[0].cents - 0.0).abs() < 0.5);
        assert!((c.pts[1].t - 220.0 / 240.0).abs() < 1e-4);
        assert!((c.pts[1].cents - 500.0).abs() < 0.5, "cents = st x100");
        // Warped owned seg -> 3 pts carrying the warp's extra midpoint.
        assert!(p.notes[1].bend.is_some(), "warped seg migrated too");
        let cw = &p.note_bends[p.notes[1].bend.unwrap() as usize];
        assert_eq!(cw.pts.len(), 3, "curve-100 warp adds a midpoint");
        assert!((cw.pts[1].t - 0.5).abs() < 1e-4, "midpoint at mid tick");
        assert!((cw.pts[1].cents - 750.0).abs() < 1.0, "warped value at midpoint (s=.5 -> sp=.75)");
        // The WARP really bulges: linear would sit at 500 cents there.
        assert!((cw.cents_at(0.5) - 500.0).abs() > 50.0, "warp shape survives, not flattened");
        // Idempotent: second run is a no-op (no owner-less segs match).
        let (segs2, curves2) = (p.bend_segs.clone(), p.note_bends.clone());
        p.migrate_bend_segs();
        assert_eq!(p.bend_segs, segs2);
        assert_eq!(p.note_bends, curves2);
    }

    #[test]
    fn v101_note_bends_roundtrip_through_mid() {
        // Curves survive save → load: pts exact at file resolution, the
        // (ch,pitch,start) link re-attaches, and the re-baked lane is
        // STABLE across the reload (idempotent bake).
        let mut p = Pattern::new(120);
        p.note_bends.push(NoteBend::new(vec![
            (0.0, 0.0),
            (0.25, -300.0),
            (0.75, 600.0),
            (1.0, 1200.0),
        ]));
        p.notes.push(Note {
            ch: 1,
            note: 55,
            vel: 90,
            press: 0,
            start: 96,
            len: 320,
            bend: Some(0),
        });
        p.notes.push(Note {
            ch: 1,
            note: 57,
            vel: 90,
            press: 0,
            start: 480,
            len: 96,
            bend: None,
        });
        p.bake_bends();
        // v167 (pbc-1): the audible lane is empty (owned curves excluded);
        // what crosses the .mid wire is the EXPORT bake.
        assert!(p.lane_bends().next().is_none(), "v167: lane excludes owned curves");
        let before = p.bake_bends_for_export();
        assert!(!before.is_empty());
        let f = std::env::temp_dir().join(format!("sp-v101rt-{}.mid", std::process::id()));
        p.save_mid(&f).unwrap();
        let q = Pattern::load_mid(&f).unwrap();
        std::fs::remove_file(&f).ok();
        assert_eq!(q.note_bends.len(), 1, "one curve survives");
        let c = &q.note_bends[0];
        let orig = &p.note_bends[0];
        assert_eq!(c.pts.len(), orig.pts.len());
        for (a, b) in c.pts.iter().zip(orig.pts.iter()) {
            assert!((a.t - b.t).abs() <= 0.0005, "t resolution 1/1000");
            assert!((a.cents - b.cents).abs() <= 0.011, "cents resolution 1/100");
        }
        let n55 = q.notes.iter().find(|n| n.note == 55).unwrap();
        let n57 = q.notes.iter().find(|n| n.note == 57).unwrap();
        assert_eq!(n55.bend, Some(0), "curve re-linked to its author note");
        assert_eq!(n57.bend, None, "plain note stays plain");
        assert!(q.bend_segs.is_empty(), "native curve file is NOT a foreign import (no polyline bloat)");
        assert!(q.lane_bends().next().is_none(), "the baked curve does not come back as a wheel");
        assert_eq!(q.bake_bends_for_export(), before, "the export is stable across the round trip");
        // And the meta is INVISIBLE to bend-less patterns (back-compat).
        let mut r = Pattern::new(120);
        r.notes.push(Note {
            ch: 0,
            note: 48,
            vel: 80,
            press: 0,
            start: 0,
            len: 120,
            bend: None,
        });
        let f2 = std::env::temp_dir().join(format!("sp-v101pl-{}.mid", std::process::id()));
        r.save_mid(&f2).unwrap();
        let raw = std::fs::read(&f2).unwrap();
        std::fs::remove_file(&f2).ok();
        assert!(
            !raw.windows(11).any(|w| w == b"slooper-npb"),
            "no curve meta written for curve-less patterns"
        );
    }

    #[test]
    fn v101_merge_offsets_curve_handles() {
        // The asset-ids-are-indices trap: merging must shift other's
        // handles by self's table length, else curves cross-wire.
        let mut a = Pattern::new(120);
        a.note_bends.push(NoteBend::new(vec![(0.0, -600.0), (1.0, -600.0)]));
        a.notes.push(Note {
            ch: 0,
            note: 60,
            vel: 90,
            press: 0,
            start: 0,
            len: 240,
            bend: Some(0),
        });
        let mut b = Pattern::new(120);
        b.note_bends.push(NoteBend::new(vec![(0.0, 600.0), (1.0, 600.0)]));
        b.notes.push(Note {
            ch: 0,
            note: 64,
            vel: 90,
            press: 0,
            start: 0,
            len: 240,
            bend: Some(0),
        });
        let mut m = a.merged_with(&b);
        assert_eq!(m.note_bends.len(), 2, "both tables merged");
        let n60 = m.notes.iter().find(|n| n.note == 60).unwrap();
        let n64 = m.notes.iter().find(|n| n.note == 64).unwrap();
        assert_eq!(n60.bend, Some(0));
        assert_eq!(n64.bend, Some(1), "other's handle was OFFSET, not copied");
        assert!((m.note_bends[n64.bend.unwrap() as usize].cents_at(0.5) - 600.0).abs() < 0.5,
            "handle resolves to ITS OWN curve (cross-wire sabotage check)");
        m.bake_bends();
        // v167 (pbc-1): the audible lane stays EMPTY (owned curves play as
        // kind-7 events); last-onset-wins survives as the EXPORT law.
        assert!(m.lane_bends().next().is_none(), "v167: lane excludes owned curves");
        // Last-onset-wins on total overlap: equal onsets, sorted-stable
        // later entry (n64) takes the lane — just prove BOTH curves'
        // values appear and the export lane is sound.
        let lane = m.bake_bends_for_export();
        assert!(!lane.is_empty());
    }

    #[test]
    fn v101_remove_note_and_compact_close_the_handle() {
        // Deleting the bent note must (a) leave its curve OUT of the
        // audible lane, (b) let compaction drop the entry and leave the
        // OTHER note's handle pointing at ITS curve.
        let mut p = Pattern::new(120);
        p.note_bends.push(NoteBend::new(vec![(0.0, -600.0), (1.0, -600.0)]));
        p.note_bends.push(NoteBend::new(vec![(0.0, 900.0), (1.0, 900.0)]));
        p.notes.push(Note {
            ch: 0,
            note: 60,
            vel: 90,
            press: 0,
            start: 0,
            len: 240,
            bend: Some(0),
        });
        p.notes.push(Note {
            ch: 0,
            note: 64,
            vel: 90,
            press: 0,
            start: 480,
            len: 240,
            bend: Some(1),
        });
        p.bake_bends();
        // v167 (pbc-1): lane-vs-export as above — the deletion story must
        // hold in the EXPORT shape (the audible lane is empty throughout).
        let lane_both = p.bake_bends_for_export().len();
        // Remove the first note (what the UI delete sites do).
        p.notes.remove(0);
        if p.has_note_bends() {
            p.bake_bends();
        }
        p.compact_note_bends();
        assert_eq!(p.note_bends.len(), 1, "orphaned entry compacted away");
        assert_eq!(p.notes[0].bend, Some(0), "survivor's handle REMAPPED");
        assert!(
            (p.note_bends[0].cents_at(0.5) - 900.0).abs() < 0.5,
            "remapped handle still resolves to the SURVIVOR'S curve"
        );
        p.bake_bends();
        assert!(p.lane_bends().next().is_none(), "v167: audible lane excluded curves all along");
        // Export lost the -600 region entirely: every export sample is the
        // +900 st level now (sabotage: forgetting the delete leaves -600
        // tails).
        let lane = p.bake_bends_for_export();
        assert!(lane.len() < lane_both, "export lane shrank with the deleted curve");
        // v214 (card t_924382a8): the survivor's sweep runs to its note-end
        // tick 720, where the lane hands the channel back to center.
        for b in lane.iter().filter(|b| b.at >= 480 && b.at < 720) {
            assert_eq!(b.val, st_to_bend(9.0), "post-survival lane is pure survivor");
        }
        let last = lane.last().unwrap();
        assert_eq!((last.at, last.val), (720, st_to_bend(0.0)), "v214 end re-set at the survivor's end tick");
        assert!(
            !lane.iter().take_while(|b| b.at < 480).any(|b| (b.val as i32 - st_to_bend(-6.0) as i32).abs() < 4),
            "deleted note's curve fully GONE from the export lane"
        );
    }

    // ---- v167 (card t_879a77ef): curve-carrier migration & export laws ----

    /// Migration (pb-2 law) under the v167 carrier: a legacy OWNED segment
    /// becomes the note's curve with cents == old lane values x100
    /// BIT-EXACT, the curve (not the lane) owns playback, and the SMF
    /// export bake reproduces the old bake_seg bit-identically. The 12-EDO
    /// default tune is v164-owned and untouched here.
    #[test]
    fn v167_curve_migration_pitch() {
        for (v1, cents, demand) in [(6.0f32, 600.0f32, 6), (-3.5, -350.0, 4)] {
            let seg = BendSeg { t0: 0, t1: 480, v0: 0.0, v1, curve: 0.0 };
            let mut p = Pattern::new(120);
            p.notes.push(Note {
                ch: 0,
                note: 60,
                vel: 100,
                press: 0,
                start: 0,
                len: 480,
                bend: None,
            });
            p.bend_segs.push(seg);
            p.bake_bends(); // the old lane, which the re-bake below must clear
            p.migrate_bend_segs();
            let i = p.notes[0].bend.expect("owned seg became a curve");
            let nb = &p.note_bends[i as usize];
            assert_eq!(nb.pts.len(), 2);
            assert_eq!(nb.pts[0], NBPt::plain(0.0, 0.0));
            assert_eq!(nb.pts[1], NBPt::plain(1.0, cents), "curve cents == old seg x100, bit-exact");
            // v167: the curve is the carrier.
            assert_eq!(p.curve_regions(), vec![(0, 480)], "curve owns its note window");
            assert_eq!(p.curve_demand_st(), demand, "RPN0 demand == widest curve (st)");
            p.bake_bends();
            assert!(p.lane_bends().next().is_none(), "migrated owned curves left the audible lane");
            let ev = crate::audio::pattern_curve_events(&p, 48_000);
            assert!(!ev.is_empty() && ev.iter().all(|e| e.1 == crate::audio::KIND_CURVE));
            // SMF consumers get the OLD shape, bit-identically — with ONE
            // v214 addition: the exported lane hands the channel back to
            // CENTER at the curve note's end tick (the lane's final entry).
            let mut legacy = Vec::new();
            bake_seg(&seg, 8, &mut legacy);
            legacy.sort_by_key(|b| b.at);
            assert_eq!(legacy.len(), 61);
            legacy.last_mut().unwrap().val = st_to_bend(0.0);
            assert_eq!(
                p.bake_bends_for_export(),
                legacy,
                "migrated curve's export bake == old bake_seg (v214: +center hand-back at end)"
            );
        }
    }

    /// A drawn curve (on the milli-t / hundredth-cent storage grid)
    /// survives save/load bit-exactly, and its sample-accurate carrier
    /// stream + note window are identical after the round trip.
    #[test]
    fn v167_curve_roundtrip_bitexact() {
        let mut p = Pattern::new(120);
        p.notes.push(Note {
            ch: 1,
            note: 63,
            vel: 90,
            press: 0,
            start: 24,
            len: 360,
            bend: Some(0),
        });
        p.note_bends.push(NoteBend::new(vec![
            (0.0, -37.5),
            (0.25, 91.25),
            (0.5, -1234.5),
            (0.75, 2399.75),
            (1.0, 0.0),
        ]));
        p.len_ticks = 960;
        let f = std::env::temp_dir().join(format!("sp-v167rt-{}.mid", std::process::id()));
        p.save_mid(&f).unwrap();
        let q = Pattern::load_mid(&f).unwrap();
        std::fs::remove_file(&f).ok();
        let qi = q.notes[0].bend.expect("curve survives save/load");
        assert_eq!(
            q.note_bends[qi as usize].pts,
            p.note_bends[0].pts,
            "curve points bit-exact across the round trip"
        );
        assert_eq!(q.curve_regions(), vec![(24, 384)], "carrier window round-trips");
        assert_eq!(
            crate::audio::pattern_curve_events(&q, 48_000),
            crate::audio::pattern_curve_events(&p, 48_000),
            "sample-accurate carrier stream identical after round trip"
        );
    }

    /// SMF export is DOCUMENTED LOSSY INTEROP: a +-24 st curve clamps at
    /// the wire's +-12 st full scale on export, while the playback carrier
    /// reads the RAW curve (unclamped). The audible lane stays empty.
    #[test]
    fn v167_export_lane_bakes_curves() {
        let mut p = Pattern::new(120);
        p.notes.push(Note {
            ch: 0,
            note: 60,
            vel: 100,
            press: 0,
            start: 0,
            len: 480,
            bend: Some(0),
        });
        p.note_bends.push(NoteBend::new(vec![(0.0, -2400.0), (1.0, 2400.0)]));
        p.bake_bends();
        assert!(p.lane_bends().next().is_none(), "audible lane untouched by the export law");
        let lane = p.bake_bends_for_export();
        assert!(!lane.is_empty(), "curve must populate the export lane");
        // Hard wire clamp: beyond full scale the bake lands on the raw
        // extremes themselves (0 = full down, 16383 = full up) — reached
        // at the LAST in-span sample; v214's center hand-back terminates
        // the lane AT the note-end tick (480) after the extremes.
        assert_eq!(lane.first().unwrap().val, 0, "starts clamped at the wire floor");
        assert_eq!(
            lane.iter().rfind(|b| b.at < 480).unwrap().val,
            16383,
            "wire top reached at the last in-span sample"
        );
        let last = lane.last().unwrap();
        assert_eq!((last.at, last.val), (480, st_to_bend(0.0)), "v214 end re-set");
        // No mid-span excursion past the extremes either: the crossing
        // through 0 st must be a real mid-wire sample, not an artifact.
        let mid = lane.iter().find(|b| b.val >= 8000 && b.val <= 8500).expect("mid-wire sample");
        assert!(mid.at > 0 && mid.at < 480, "sweep crosses center inside the note span");
        // Playback: UNCLAMPED to +-24 st — the whole point of the carrier.
        let ev = crate::audio::pattern_curve_events(&p, 48_000);
        assert!(!ev.is_empty());
        let mx = ev.iter().map(|e| crate::audio::curve_st(e.3, e.4).abs()).fold(0f32, f32::max);
        assert!(mx > 23.9, "playback reaches +-24 st unclamped: {mx}");
    }

    // ---- v214 (card t_924382a8): bends are PER-NOTE — export law mirrors ----
    //
    // The playback carrier re-centers the channel at each curve note's END
    // (suppressed while a same-channel curve note owns that tick); the
    // export lane must AGREE, else a re-import or a DAW playback keeps the
    // leak the user reported.

    #[test]
    fn v214_export_reset_suppressed_under_overlap() {
        // A ends INSIDE B's span and B owns its own curve there: A must not
        // stab the single lane back to center mid-B (same law as playback;
        // the export lane is itself single-channel, so overlap is judged
        // across channels).
        let mut p = Pattern::new(120);
        p.notes.push(Note {
            ch: 0,
            note: 60,
            vel: 100,
            press: 0,
            start: 0,
            len: 480,
            bend: Some(0),
        });
        p.notes.push(Note {
            ch: 0,
            note: 64,
            vel: 100,
            press: 0,
            start: 240,
            len: 960,
            bend: Some(1),
        });
        p.note_bends.push(NoteBend::new(vec![(0.0, 0.0), (1.0, 600.0)]));
        p.note_bends.push(NoteBend::new(vec![(0.0, 300.0), (1.0, 300.0)]));
        let lane = p.bake_bends_for_export();
        assert!(
            !lane.iter().any(|b| b.at == 480 && b.val == st_to_bend(0.0)),
            "A's reset must be suppressed inside B's curve: {:?}",
            lane.iter().filter(|b| (440..520).contains(&b.at)).collect::<Vec<_>>()
        );
        // B ends free: its own re-set lands at its end tick (1200).
        let last = lane.last().expect("non-empty export lane");
        assert_eq!(last.at, 1200);
        assert_eq!(last.val, st_to_bend(0.0), "B recenters at its own end");
    }

    /// Hardware/controller flows survive: orphan segments + hand-imported
    /// lane bends keep the PRE-v167 lane law verbatim, and with no curves
    /// the export bake is the identity (lane == export), demand/regions
    /// inert. (The queue-side roll law is pinned by v103_bend_rescale_law.)
    #[test]
    fn v167_wheel_lane_untouched() {
        let mut p = Pattern::new(120);
        p.bend_segs.push(BendSeg { t0: 100, t1: 580, v0: -2.0, v1: 3.0, curve: 40.0 });
        p.bake_bends();
        let mut direct = Vec::new();
        bake_seg(&p.bend_segs[0], 8, &mut direct);
        direct.sort_by_key(|b| b.at);
        assert_eq!(p.glide_bends, direct, "legacy lane law byte-identical");
        assert!(p.curve_regions().is_empty(), "no notes, no regions");
        assert_eq!(p.curve_demand_st(), 0, "no curve, no RPN0 demand");
        assert_eq!(p.bake_bends_for_export(), p.glide_bends, "curve-free: export lane == audible lane");
    }

    /// v265 (card t_0dc36e26): per-point curvature — the all-unshaped path
    /// stays the EXACT v105 PCHIP, a shaped segment interpolates through
    /// the shared `automation::warp` (wiring asserted against the one
    /// function; the c=0 preset reproduces the straight line), sanitize
    /// clamps c, and the |cents| bound holds in both modes.
    #[test]
    fn v265_nb_cents_at_pchip_exact_and_warp_wired() {
        use crate::automation::warp;
        let unshaped = NoteBend::new(vec![(0.0f32, -1200.0f32), (0.5, 0.0), (1.0, 1200.0)]);
        assert!(!unshaped.shaped(), "plain tuples = unshaped (v105 corpus)");
        // Equally-spaced symmetric PCHIP runs straight through:
        assert!(
            (unshaped.cents_at(0.25) + 600.0).abs() < 1e-3,
            "PCHIP straight: {}",
            unshaped.cents_at(0.25)
        );
        let nb = NoteBend {
            pts: vec![
                NBPt::plain(0.0, -1200.0),
                NBPt::shaped(0.5, 0.0, 0.75),
                NBPt::plain(1.0, 1200.0),
            ],
        };
        assert!(nb.shaped());
        let want = -1200.0 + 1200.0 * warp(0.75, 0.5);
        let got = nb.cents_at(0.25);
        assert!(
            (got - want).abs() < 1e-3,
            "shaped segment must interpolate via automation::warp: got {got} want {want}"
        );
        assert!((got + 600.0).abs() > 50.0, "shape must move the midpoint off the straight");
        // The straight PRESET (c=0) reproduces the unshaped straight:
        let straight = NoteBend {
            pts: vec![
                NBPt::plain(0.0, -1200.0),
                NBPt::shaped(0.5, 0.0, 0.0),
                NBPt::plain(1.0, 1200.0),
            ],
        };
        assert!((straight.cents_at(0.25) + 600.0).abs() < 1e-3, "c=0 == straight");
        // Hold-last survives shaping; bound stays exact (both modes):
        assert!((nb.cents_at(2.0) - 1200.0).abs() < 1e-6);
        assert!((nb.max_cents_abs() - 1200.0).abs() < 1e-6);
        assert!((unshaped.max_cents_abs() - 1200.0).abs() < 1e-6);
        // sanitize clamps the amount range:
        let mut wild = NoteBend {
            pts: vec![NBPt::shaped(0.0, 0.0, 0.0), NBPt::shaped(1.0, 500.0, 5.0)],
        };
        wild.sanitize();
        assert_eq!(wild.pts[1].c, Some(2.0), "c clamped to +-NB_MAX_C");
    }

    #[test]
    fn v2890_splice_keeps_both_sides_of_a_nonlinear_bend() {
        let stroke = [NBPt::plain(0.35, 120.0), NBPt::shaped(0.5, -600.0, 0.75), NBPt::plain(0.72, 50.0)];
        let mut reverse = stroke;
        reverse.reverse();
        for old in [
            NoteBend::new([(0.0, 0.0), (0.25, 300.0), (0.5, -100.0), (0.85, 250.0), (1.0, 0.0)]),
            NoteBend::new([NBPt::plain(0.0, 0.0), NBPt::shaped(0.5, 800.0, 0.75), NBPt::shaped(1.0, -100.0, -0.5)]),
            NoteBend::default(),
        ] {
            let new = old.splice(&stroke).expect("room to splice");
            assert_eq!(old.splice(&reverse).unwrap(), new);
            assert_eq!(new.cents_at(0.5), -600.0);
            assert!(new.cents_at(0.425) < -400.0, "keep the arriving curvature");
            for i in 0..=10000 {
                let t = i as f32 / 10000.0;
                if !(0.35..=0.72).contains(&t) {
                    let d = (old.cents_at(t) - new.cents_at(t)).abs();
                    assert!(d <= 4.0, "{t}: {d} cents off; {new:?}");
                }
            }
        }
    }

    #[test]
    fn v2890_splice_reuses_only_the_covered_slots() {
        let sixteen = NoteBend::new((0..16).map(|i| {
            NBPt::shaped(i as f32 / 16.0, if i % 2 == 0 { 0.0 } else { 300.0 }, 0.5)
        }));
        let mut stroke = sixteen.pts[6..=8].to_vec();
        stroke[1].cents = -200.0;
        let mut want = sixteen.clone();
        want.pts[7].cents = -200.0;
        assert_eq!(sixteen.splice(&stroke), Some(want.clone()));
        // v3010: one more point than it covers is simply added.
        stroke.insert(1, NBPt::plain(0.4, 500.0));
        want.pts.insert(7, stroke[1]);
        assert_eq!(sixteen.splice(&stroke), Some(want));
        // A full curve: a stroke still fits.
        let full = NoteBend::new((0..NB_MAX_PTS).map(|i| (i as f32 / 1000.0, (i % 2) as f32)));
        assert_eq!(full.pts.len(), NB_MAX_PTS);
        let stroke = [full.pts[400], NBPt::plain(0.45, 300.0), full.pts[500]];
        assert!(full.splice(&stroke).is_some_and(|nb| nb.pts.len() < NB_MAX_PTS));
    }

    #[test]
    fn v2890_splice_rejects_colliding_and_invalid_points() {
        let old = NoteBend::new([(0.0, 0.0), (0.3, 200.0), (1.0, 0.0)]);
        for start in [0.4999999, 0.5, f32::NAN, -0.1] {
            assert_eq!(old.splice(&[NBPt::plain(start, 300.0), NBPt::plain(0.5, 200.0)]), None);
        }
    }

    #[test]
    fn v2890_splice_checks_the_steep_end_of_a_warp() {
        // At c=2 nearly all the motion is before 1/64 of the span.
        let old = NoteBend::new([NBPt::plain(0.0, 0.0), NBPt::shaped(1.0, 1000.0, NB_MAX_C)]);
        let stroke = [NBPt::plain(0.3, 100.0), NBPt::plain(0.6, 0.0)];
        let new = old.splice(&stroke).expect("room to refit the leading edge");
        for i in 0..=3000 {
            let t = i as f32 / 10000.0;
            assert!((old.cents_at(t) - new.cents_at(t)).abs() <= 4.0, "at {t}: {new:?}");
        }
    }

    #[test]
    fn v2890_splice_plain_stroke_keeps_smooth_tails_under_pressure() {
        let old = NoteBend::new([(0.0, 0.0), (0.3, 700.0), (0.6, -300.0), (1.0, 200.0)]);
        let stroke = [NBPt::plain(0.4, 80.0), NBPt::plain(0.7, 600.0)];
        let new = old.splice(&stroke).expect("a simple glide fits");
        for i in 0..=10000 {
            let t = i as f32 / 10000.0;
            if !(0.4..=0.7).contains(&t) {
                assert!((old.cents_at(t) - new.cents_at(t)).abs() <= 4.0, "at {t}: {new:?}");
            }
        }
        assert!((new.cents_at(0.55) - 340.0).abs() < 1.0, "straight simple stroke: {new:?}");
    }

    #[test]
    fn v2890_splice_straight_glide_is_local_on_a_flat_note() {
        let flat = NoteBend::default();
        let start = NBPt::plain(0.25, 0.0);
        let end = NBPt::plain(0.75, 500.0);
        let new = flat.splice(&[end, start]).unwrap();
        assert_eq!(new.cents_at(0.1), 0.0);
        assert!((new.cents_at(0.5) - 250.0).abs() < 2.0, "straight glide: {new:?}");
        assert_eq!(new.cents_at(0.8), 0.0);
    }

    /// v3010: points under 1/1000 of the note apart survive the file, each
    /// with its own curvature, and only they need the finer times.
    #[test]
    fn v3010_close_points_roundtrip_through_mid() {
        let mut p = Pattern::new(120);
        for (note, pts) in [
            (60, vec![NBPt::plain(0.0, 0.0), NBPt::plain(0.25, 50.0), NBPt::plain(1.0, 0.0)]),
            (62, vec![
                NBPt::plain(0.0, 0.0), NBPt::plain(0.5001, 100.0), NBPt::shaped(0.500102, 900.0, 0.5),
                NBPt::shaped(0.5004, -300.0, -1.5), NBPt::plain(1.0, 0.0),
            ]),
        ] {
            p.note_bends.push(NoteBend::new(pts));
            let bend = Some(p.note_bends.len() as u32 - 1);
            p.notes.push(Note { ch: 0, note, vel: 100, press: 0, start: 0, len: PPQ as u32 * 4, bend });
        }
        let f = std::env::temp_dir().join(format!("sp-v3010-close-{}.mid", std::process::id()));
        p.save_mid(&f).unwrap();
        let (q, raw) = (Pattern::load_mid(&f).unwrap(), std::fs::read(&f).unwrap());
        std::fs::remove_file(&f).ok();
        for (a, b) in p.note_bends.iter().zip(&q.note_bends) {
            assert_eq!(a.pts.len(), b.pts.len(), "{b:?}");
            for (x, y) in a.pts.iter().zip(&b.pts) {
                assert!((nb_step(x.t), x.cents, x.c) == (nb_step(y.t), y.cents, y.c), "{x:?} {y:?}");
            }
        }
        let has = |w: &[u8]| raw.windows(w.len()).any(|x| x == w);
        assert!(has(b"slooper-nbt 1:1,500100 1:2,500102 1:3,500400"), "only the times that need it");
    }

    /// v1690 (card t_3da04092): a point added on the curve sits on it, leaves
    /// the other points alone and keeps the shape on both sides of it.
    #[test]
    fn v1690_split_keeps_the_shape() {
        let max_diff = |a: &NoteBend, b: &NoteBend| {
            (0..=1000)
                .map(|i| i as f32 / 1000.0)
                .map(|t| (a.cents_at(t) - b.cents_at(t)).abs())
                .fold(0.0f32, f32::max)
        };
        for c in [-NB_MAX_C, -1.5, -1.0, -0.75, -0.3, 0.0, 0.3, 0.75, 1.0, 1.5, NB_MAX_C] {
            for t in [0.1f32, 0.35, 0.5, 0.65, 0.9] {
                let old = NoteBend {
                    pts: vec![NBPt::plain(0.0, -200.0), NBPt::shaped(1.0, 800.0, c)],
                };
                let mut new = old.clone();
                assert_eq!(new.add_on_curve(t), 1);
                assert_eq!(new.pts.len(), 3);
                assert_eq!((new.pts[1].t, new.pts[1].cents), (t, old.cents_at(t)));
                assert_eq!((new.pts[0].t, new.pts[0].cents), (0.0, -200.0));
                assert_eq!((new.pts[2].t, new.pts[2].cents), (1.0, 800.0));
                // Under 5% of the 1000 cent change (3% up to c = 1). One
                // curvature cannot fit a part exactly; the old one would be
                // up to 200 cents off (700 past c = 1).
                let d = max_diff(&old, &new);
                assert!(d < if c.abs() > 1.0 { 50.0 } else { 30.0 }, "c {c} split at {t}: {d} cents off");
            }
        }
        // An unshaped line stays unshaped, and stays the same line.
        let old = NoteBend::new([(0.0, 0.0), (1.0, 300.0)]);
        let mut new = old.clone();
        new.add_on_curve(0.4);
        assert!(!new.shaped());
        assert!(max_diff(&old, &new) < 0.01);
        // A smooth curve bends slightly around the new point, because its
        // tangents follow the points: under 5% of this 1000 cent swing.
        let old = NoteBend::new([(0.0, 0.0), (0.3, 700.0), (0.6, -300.0), (1.0, 200.0)]);
        for i in 1..100 {
            let mut new = old.clone();
            new.add_on_curve(i as f32 / 100.0 + 0.002);
            let d = max_diff(&old, &new);
            assert!(d < 50.0, "smooth split {i}: {d} cents off");
        }
    }

    /// v1810 (card t_4a9e8844): cutting a note keeps each half's own part of
    /// its curve, with points the file can tell apart.
    #[test]
    fn v1810_split_curve_halves_match_the_whole() {
        let mut curves = vec![
            NoteBend::new([(0.0, 0.0), (1.0, 300.0)]),
            NoteBend::new([(0.0, 0.0), (0.3, 700.0), (0.6, -300.0), (1.0, 200.0)]),
            NoteBend::new([(0.2, 100.0), (0.7, 500.0)]),
            NoteBend::new([(0.5, 250.0)]),
            // Straight segments, then a curved one.
            NoteBend::new([NBPt::plain(0.0, 0.0), NBPt::plain(0.3, 600.0), NBPt::plain(0.5, 0.0), NBPt::shaped(1.0, 900.0, 0.75)]),
            // A full table.
            NoteBend::new((0..16).map(|i| (i as f32 / 15.0, if i % 2 == 0 { 0.0 } else { 120.0 }))),
        ];
        for c in [-NB_MAX_C, -1.0, -0.3, 0.0, 0.3, 1.0, NB_MAX_C] {
            curves.push(NoteBend::new([NBPt::plain(0.0, -200.0), NBPt::shaped(1.0, 800.0, c)]));
        }
        for (k, whole) in curves.iter().enumerate() {
            for cut in [0.1f32, 0.2, 0.2996, 0.3, 0.5, 0.65, 0.7003, 0.9] {
                for (half, (a, b)) in whole.split_at(cut).iter().zip([(0.0, cut), (cut, 1.0)]) {
                    let n = half.pts.len();
                    assert!((2..=NB_MAX_PTS).contains(&n), "curve {k} at {cut}: {half:?}");
                    assert!(half.pts.windows(2).all(|w| nb_step(w[1].t) > nb_step(w[0].t)), "curve {k} at {cut}: {half:?}");
                    for i in 1..100 {
                        let u = i as f32 / 100.0;
                        let d = (half.cents_at(u) - whole.cents_at(a + u * (b - a))).abs();
                        assert!(d < 4.5, "curve {k} at {cut}, {a}..{b}: {d} cents off at {u}: {half:?}");
                    }
                }
            }
        }
    }

    /// v1810: a joined note's curve keeps its timing, then holds, and no two
    /// points land on one storage step.
    #[test]
    fn v1810_squeezed_curve_keeps_its_timing_then_holds() {
        let old = NoteBend::new([(0.0, 0.0), (0.3, 700.0), (0.6, -300.0), (1.0, 200.0)]);
        let new = old.squeezed(0.25);
        assert_eq!(new.pts.len(), 4);
        for i in 0..=100 {
            let t = i as f32 / 100.0;
            assert!((new.cents_at(t * 0.25) - old.cents_at(t)).abs() < 0.01);
            assert_eq!(new.cents_at(0.25 + 0.75 * t), 200.0);
        }
        let wide = NoteBend::new((0..16).map(|i| NBPt::shaped(i as f32 / 15.0, i as f32 * 10.0, 0.5)));
        for k in [0.01, 0.0005] {
            let nb = wide.squeezed(k);
            assert!(nb.pts.len() >= 2 && nb.pts.windows(2).all(|w| nb_step(w[1].t) > nb_step(w[0].t)), "{k}: {nb:?}");
            assert_eq!((nb.pts[0].cents, nb.pts.last().unwrap().cents), (0.0, 150.0), "{k}: both ends stay");
        }
    }

    /// v265 (card t_0dc36e26): shapes persist through the ADDITIVE
    /// `slooper-npbc` meta — round-trip exact, unshaped curves write no
    /// extra record (older builds see byte-unchanged files), and the
    /// audible export lane of a shaped curve actually SOUNDS the shape
    /// (differs from the same curve unshaped).
    #[test]
    fn v265_nb_wire_shapes_roundtrip_and_additivity() {
        let mk = |shape: Option<f32>| {
            let mut p = Pattern::new(120);
            p.note_bends.push(NoteBend {
                pts: vec![
                    NBPt::plain(0.0, 0.0),
                    match shape {
                        Some(c) => NBPt::shaped(0.5, -300.0, c),
                        None => NBPt::plain(0.5, -300.0),
                    },
                    NBPt::plain(1.0, 600.0),
                ],
            });
            p.notes.push(Note {
                ch: 0,
                note: 60,
                vel: 100,
                press: 0,
                start: 0,
                len: 240,
                bend: Some(0),
            });
            p
        };
        let tmp = std::env::temp_dir();
        let f = tmp.join(format!("sp-v265rt-{}.mid", std::process::id()));
        // Unshaped file carries NO extra meta (old-reader byte law):
        let p0 = mk(None);
        p0.save_mid(&f).unwrap();
        let bytes0 = std::fs::read(&f).unwrap();
        assert!(
            !bytes0.windows(b"slooper-npbc".len()).any(|w| w == b"slooper-npbc"),
            "unshaped curve must write no npbc record"
        );
        // Shaped file round-trips the shapes:
        let p1 = mk(Some(0.75));
        let lane_shaped = p1.bake_bends_for_export();
        p1.save_mid(&f).unwrap();
        let bytes1 = std::fs::read(&f).unwrap();
        assert!(
            bytes1.windows(b"slooper-npbc".len()).any(|w| w == b"slooper-npbc"),
            "shaped curve must write the npbc record"
        );
        let q = Pattern::load_mid(&f).unwrap();
        std::fs::remove_file(&f).ok();
        let qi = q.notes[0].bend.expect("curve re-linked");
        let qnb = &q.note_bends[qi as usize];
        assert_eq!(qnb.pts.len(), 3);
        assert_eq!(qnb.pts[1].c, Some(0.75), "shape exact at 1/1000 wire resolution");
        assert!(qnb.pts[0].c.is_none() && qnb.pts[2].c.is_none(), "unshaped stay None");
        assert!((qnb.cents_at(0.25) - mk(Some(0.75)).note_bends[0].cents_at(0.25)).abs() < 0.02);
        // Absolute shape fact (the equality above reads BOTH sides with
        // the same evaluator and cannot catch a warp-off fallback): a
        // c=+0.75 segment LEADS linear at its midpoint — warp(0.75,0.5)
        // = 0.823, so 0.25 of the note must already sit below -220 cents
        // (linear would say -150). A shape-less fallback reddens here.
        assert!(
            qnb.cents_at(0.25) < -220.0,
            "shaped segment must lead linear mid-segment, got {}",
            qnb.cents_at(0.25)
        );
        // The EXPORT lane sounds the shape (it differs from unshaped):
        let lane_plain = mk(None).bake_bends_for_export();
        assert_ne!(lane_shaped, lane_plain, "shape must reach the audible bake");
    }

    /// v449 (card t_33832842): the claim on `Pattern::note_bends` - an entry
    /// left unowned by a note removal is INERT (not baked, not exported,
    /// not written) and compaction only reclaims the slot.
    #[test]
    fn v449_unowned_note_bend_entry_is_inert_and_compacts() {
        let mut raw = Pattern::new(120);
        raw.note_bends.push(NoteBend::new(vec![(0.0, -600.0), (1.0, -600.0)]));
        raw.note_bends.push(NoteBend::new(vec![(0.0, 900.0), (1.0, 900.0)]));
        for (i, start) in [0u32, 480].into_iter().enumerate() {
            raw.notes.push(Note {
                ch: 0,
                note: 60 + i as u8 * 4,
                vel: 90,
                press: 0,
                start,
                len: 240,
                bend: Some(i as u32),
            });
        }
        raw.notes.remove(0); // a bare removal / the toolbar CLEAR leaves the entry behind
        assert_eq!(raw.note_bends.len(), 2, "residue is still in the table");
        let mut compacted = raw.clone();
        compacted.compact_note_bends();
        assert_eq!(compacted.note_bends.len(), 1, "compaction reclaims the slot");
        compacted.bake_bends();
        raw.bake_bends();
        assert_eq!(raw.bends, compacted.bends, "audible lane identical with residue");
        assert_eq!(
            raw.bake_bends_for_export(),
            compacted.bake_bends_for_export(),
            "export lane identical with residue"
        );
        let pid = std::process::id();
        let fa = std::env::temp_dir().join(format!("sp-v449a-{pid}.mid"));
        let fb = std::env::temp_dir().join(format!("sp-v449b-{pid}.mid"));
        raw.save_mid(&fa).unwrap();
        compacted.save_mid(&fb).unwrap();
        let (ba, bb) = (std::fs::read(&fa).unwrap(), std::fs::read(&fb).unwrap());
        std::fs::remove_file(&fa).ok();
        std::fs::remove_file(&fb).ok();
        assert_eq!(ba, bb, "an unowned entry never reaches the file");
    }

    /// v345 (card t_096e194e) dead-pub-surface pin: `cents_to_freq_mult` is
    /// GONE — the production bend path converts cents to SEMITONES
    /// (roll-space), never to a frequency multiplier. Needles concat!-split
    /// (vacuity doctrine).
    #[test]
    fn v345_dead_surface_midipat() {
        let src = include_str!("midipat.rs");
        assert!(
            !src.contains(concat!("fn ", "cents_to_freq_mult(")),
            "cents_to_freq_mult retired (v345)"
        );
    }
}
