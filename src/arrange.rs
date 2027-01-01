//! The track / child-lane / clip arrangement model.
//!
//! This is the project's musical content as a plain data tree:
//!
//! ```text
//! Arrangement ── 16 tracks
//!                 └── lane 0 (the track itself) ── clips…
//!                 └── lane 1.. (child tracks, stacked additively)
//! ```
//!
//! A [`Clip`] is a reference to an asset plus a timeline position in samples;
//! the clip's length is the asset's length (clips play once when the playhead
//! crosses them — the *project* loops, clips never tile).
//!
//! The GUI owns the single mutable copy (every drop, drag, placement and
//! delete happens here first) and pushes an `Arc<Arrangement>` snapshot into
//! the audio engine, which only ever reads it. All length-dependent helpers
//! take an `alen` closure (asset id → asset length in samples) so this module
//! stays decoupled from the asset store and is trivially unit-testable.

use std::borrow::Cow;

use crate::audio::MAX_LOOPS;
use crate::quantize::round_up_to;

/// v2960: how long a clip plays its source, as an exact fraction
/// `timeline samples : source samples` (`2/1` = twice as long). A fraction
/// and not a float, so a requested length is hit to the sample and a saved
/// project reloads the same value. Always reduced, never zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(from = "(u64, u64)", into = "(u64, u64)")]
pub struct Stretch {
    num: u64,
    den: u64,
}

impl Default for Stretch {
    fn default() -> Self {
        Stretch { num: 1, den: 1 }
    }
}

impl From<(u64, u64)> for Stretch {
    /// A zero in a damaged project file repairs to "not stretched".
    fn from((num, den): (u64, u64)) -> Self {
        Stretch::reduced(num as u128, den as u128)
    }
}

impl From<Stretch> for (u64, u64) {
    fn from(s: Stretch) -> Self {
        (s.num, s.den)
    }
}

impl Stretch {
    fn reduced(mut num: u128, mut den: u128) -> Self {
        if num == 0 || den == 0 {
            return Stretch::default();
        }
        let (mut a, mut b) = (num, den);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        (num, den) = (num / a, den / a);
        // Many stretches in a row can outgrow 64 bits: drop low bits of both.
        while num.max(den) > u64::MAX as u128 {
            (num, den) = ((num >> 1).max(1), (den >> 1).max(1));
        }
        Stretch { num: num as u64, den: den as u64 }
    }

    pub fn is_identity(&self) -> bool {
        self.num == self.den
    }

    /// Timeline samples that `src` source samples last (nearest).
    pub fn to_timeline(&self, src: u64) -> u64 {
        scale(src, self.num, self.den)
    }

    /// Source samples played in `t` timeline samples (nearest).
    pub fn to_source(&self, t: u64) -> u64 {
        scale(t, self.den, self.num)
    }

    /// v3130: the first source sample that plays at timeline sample `t` or
    /// later. Cutting here puts every event on exactly one side of `t`.
    pub fn first_source_at(&self, t: u64) -> u64 {
        if self.is_identity() {
            return t;
        }
        let (num, den) = (self.num as u128, self.den as u128);
        let x = (t as u128 * den).saturating_sub(den / 2).div_ceil(num);
        x.min(u64::MAX as u128) as u64
    }
}

/// `x * num / den`, rounded to nearest, saturating. `den` is never 0.
fn scale(x: u64, num: u64, den: u64) -> u64 {
    if num == den {
        return x;
    }
    let v = (x as u128 * num as u128 + den as u128 / 2) / den as u128;
    v.min(u64::MAX as u128) as u64
}

/// A placed instance of an asset: start position in timeline samples. The
/// asset id indexes the engine/GUI asset table.
///
/// Trimming is non-destructive: `cut` samples are skipped from the start of
/// the source, and `play_len` (when set) caps how much plays — the asset
/// itself is never touched, so either edge can be re-extended at any time.
/// Extending `play_len` past the source data plays silence beyond it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clip {
    pub asset: u32,
    pub pos: u64,
    /// v3060: this clip belongs to the base lane's line, but the base lane
    /// was busy and [`Arrangement::place_auto`] moved it to a child lane. It
    /// still crossfades with that line ([`Arrangement::auto_fades`]). False
    /// for a clip somebody put on a child lane: that is a layer.
    pub spill: bool,
    /// Source samples skipped at the start (left trim).
    pub cut: u64,
    /// v34 R14: silent samples PREPENDED at the clip start — dragging the
    /// LEFT edge past the beginning of the source does not stop at the
    /// source start: it pads with silence and delays the audio (mirrors how `play_len`
    /// past the source pads on the right). Always 0 for MIDI/automation
    /// clips, whose content has no left source edge.
    pub pre_pad: u64,
    /// Timeline length to play; `None` = as much of the source as remains
    /// after `cut`. Values past the source pad with silence.
    pub play_len: Option<u64>,
    /// Per-clip playback gain, LINEAR (1.0 = unity; the UI edits dB).
    /// Scales audio samples and MIDI note velocities alike.
    pub gain: f32,
    /// Fade-in length in timeline samples (linear 0 → gain).
    pub fade_in: u64,
    /// Fade-out length in timeline samples (linear gain → 0 at clip end).
    pub fade_out: u64,
    /// v58: palette index for the clip's color (`None` = follow the
    /// track default, then the kind default). The palette itself lives
    /// with the painters in `ui.rs` (`CLIP_PALETTE`); this is just its
    /// index so the model stays egui-free. Applies to all clip kinds —
    /// audio, MIDI and automation alike.
    pub color: Option<u8>,
    /// v422 (docs/TEMPO-MAP-DESIGN.md D7): tempo-section behavior —
    /// preserve time (default, today's) or preserve rhythm. The engine
    /// reads it: a tempo-map edit re-warps every `Rhythm` audio clip
    /// (`audio/mod.rs`, `set_tempo_map` / the v431 re-warp pass).
    pub follow: crate::tempo::Follow,
    /// v2960: time stretch of this placement only. `cut` counts SOURCE
    /// samples; `pre_pad`, `play_len` and the fades count timeline samples.
    /// Set it through [`Clip::stretch_left_to`] / [`Clip::stretch_right_to`].
    pub stretch: Stretch,
}

impl Clip {
    /// New untrimmed clip.
    pub fn new(asset: u32, pos: u64) -> Self {
        Clip {
            asset,
            pos,
            spill: false,
            cut: 0,
            pre_pad: 0,
            play_len: None,
            gain: 1.0,
            fade_in: 0,
            fade_out: 0,
            color: None,
            follow: crate::tempo::Follow::Time,
            stretch: Stretch::default(),
        }
    }
    /// SOURCE samples left after `cut` (not stretched; see [`Clip::data_len`]).
    pub fn avail(&self, alen: u64) -> u64 {
        alen.saturating_sub(self.cut)
    }
    /// v2960: timeline length of everything left after `cut`.
    pub fn data_len(&self, alen: u64) -> u64 {
        self.stretch.to_timeline(self.avail(alen))
    }
    /// v34 R14: timeline sample where the SOURCE audio starts (after any
    /// left pad).
    pub fn data_start(&self) -> u64 {
        self.pos.saturating_add(self.pre_pad)
    }
    /// Timeline length of this clip (silence pads on either side
    /// included: `pre_pad` left, silence tail when `play_len` exceeds
    /// the source).
    pub fn span(&self, alen: u64) -> u64 {
        self.pre_pad.saturating_add(self.play_len.unwrap_or_else(|| self.data_len(alen))).max(1)
    }
    /// End on the timeline.
    pub fn end(&self, alen: u64) -> u64 {
        self.pos.saturating_add(self.span(alen))
    }
    /// Timeline sample where the SOURCE data ends (silence beyond this).
    pub fn data_end(&self, alen: u64) -> u64 {
        self.data_start().saturating_add(self.data_len(alen))
    }
    /// v3130: how long a note of this clip can still sound. A clip that ends
    /// early does not cut its notes: their note-offs come after its end.
    pub fn ring_end(&self, alen: u64) -> u64 {
        self.end(alen).max(self.data_end(alen))
    }
    /// v2960: where a mixer that reads one source sample per timeline sample
    /// has to stop. On an unstretched clip this is where its data ends; on a
    /// stretched one it keeps the read inside the source.
    pub fn read_end(&self, alen: u64) -> u64 {
        self.data_start().saturating_add(self.playable_len(alen).min(self.avail(alen)))
    }
    /// v2960: stretch so the clip starts at `start`; its end stays put.
    pub fn stretch_left_to(&self, start: u64, alen: u64) -> Clip {
        let end = self.end(alen);
        let cl = self.stretch_span(end.saturating_sub(start), alen);
        Clip { pos: end - cl.span(alen), ..cl }
    }
    /// v2960: stretch so the clip ends at `end`; its start stays put.
    pub fn stretch_right_to(&self, end: u64, alen: u64) -> Clip {
        self.stretch_span(end.saturating_sub(self.pos), alen)
    }
    /// The same content over exactly `span` timeline samples (at least 1).
    /// Silence and fades scale along; the source window does not move.
    fn stretch_span(&self, span: u64, alen: u64) -> Clip {
        let (old, span) = (self.span(alen), span.max(1));
        if span == old {
            return *self;
        }
        let part = |x: u64| scale(x, span, old);
        let play = self.play_len.unwrap_or_else(|| self.avail(alen));
        // Rounding may not squeeze the content out of a very short clip.
        let pre_pad = part(self.pre_pad).min(span - u64::from(play > 0));
        let new_play = span - pre_pad;
        let stretch = match self.play_len {
            // An open tail ends where the source does: this ratio lands there.
            None => Stretch::reduced(new_play as u128, play as u128),
            Some(_) => {
                let (n, d) = if play > 0 { (new_play, play) } else { (span, old) };
                let Stretch { num, den } = self.stretch;
                // `num / den * n / d`, cross-reduced so the products fit.
                let (a, b) = (Stretch::reduced(num as u128, d as u128), Stretch::reduced(n as u128, den as u128));
                Stretch::reduced(a.num as u128 * b.num as u128, a.den as u128 * b.den as u128)
            }
        };
        Clip {
            pre_pad,
            play_len: self.play_len.map(|_| new_play),
            fade_in: part(self.fade_in),
            fade_out: part(self.fade_out),
            stretch,
            ..*self
        }
    }
    /// Split at absolute timeline sample `at` (strictly inside the clip's
    /// span) into the left/right halves. `None` when `at` is not a valid
    /// cut point. Works identically for audio and MIDI clips: the right
    /// half keeps playing the same asset from the matching source offset.
    /// Each fade stays on the half where it lived: `fade_in` on the LEFT
    /// half, `fade_out` on the RIGHT half; the new cut edge gets NO fade
    /// (a fade is never re-anchored to a fragment edge it did not live
    /// on — that would move it silently). A cut inside the left pad
    /// leaves the silent stub fade-free. Pinned by
    /// `v640_split_keeps_each_fade_on_its_own_half`.
    pub fn split_at(&self, at: u64, alen: u64) -> Option<(Clip, Clip)> {
        if at <= self.pos || at >= self.end(alen) {
            return None;
        }
        let a0 = self.data_start();
        if at <= a0 {
            // The cut falls inside the left pad: ALL the audio belongs to
            // the RIGHT half (a split in silence keeps the content in one
            // piece); the left half is the trimmed-down silence stub.
            let left = Clip {
                pre_pad: at - self.pos,
                play_len: Some(0),
                gain: 1.0,
                fade_in: 0,
                fade_out: 0,
                ..*self
            };
            let right = Clip {
                pos: at,
                pre_pad: self.pre_pad - (at - self.pos),
                fade_in: 0,
                ..*self
            };
            return Some((left, right));
        }
        let d = at - a0; // consumed timeline samples of audio
        let rest = self.end(alen) - at;
        let left = Clip {
            play_len: Some(d),
            fade_out: 0,
            ..*self
        };
        let mut right = Clip {
            pos: at,
            pre_pad: 0,
            cut: self.cut + self.stretch.first_source_at(d),
            // `None` source tail stays open; a bounded tail shrinks.
            play_len: self.play_len.map(|l| l - d),
            fade_in: 0,
            ..*self
        };
        // v2960: a cut between two source samples can move an open, stretched
        // tail by a few samples. Bound it, so the clip still ends where it did.
        if right.span(alen) != rest {
            right.play_len = Some(rest);
        }
        Some((left, right))
    }
    /// Source-backed timeline samples after both trims, stretch included.
    /// Neither silence pad nor the timeline's minimum one-sample footprint
    /// extends a fade. A 1:1 read stops at [`Clip::read_end`].
    pub fn playable_len(&self, alen: u64) -> u64 {
        self.data_len(alen).min(self.play_len.unwrap_or(u64::MAX))
    }

    /// Linear fades at absolute timeline sample `s`. Overlaps multiply,
    /// just like the two fades in the sample editor.
    pub fn fade_at(&self, s: u64, alen: u64) -> f32 {
        let fade = self.fades(alen);
        if s < fade.start || s >= fade.end { 0.0 } else { fade.at(s) }
    }

    /// Resolve the ramps once per clip, outside the audio sample loop.
    pub(crate) fn fades(&self, alen: u64) -> ClipFades {
        let start = self.data_start();
        let end = start.saturating_add(self.playable_len(alen));
        let fi = self.fade_in.min(end - start);
        let fo = self.fade_out.min(end - start);
        ClipFades {
            start, end,
            in_end: start + fi,
            out_start: end - fo,
            in_step: if fi > 0 { 1.0 / fi as f32 } else { 0.0 },
            out_step: if fo > 0 { 1.0 / fo as f32 } else { 0.0 },
        }
    }
}

pub(crate) struct ClipFades {
    pub start: u64,
    pub end: u64,
    in_end: u64,
    out_start: u64,
    in_step: f32,
    out_step: f32,
}

impl ClipFades {
    /// Gain within the playable window `[start, end)`.
    #[inline]
    pub fn at(&self, s: u64) -> f32 {
        let mut gain = 1.0;
        if s < self.in_end {
            gain = (s - self.start) as f32 * self.in_step;
        }
        if s >= self.out_start {
            gain *= (self.end - s) as f32 * self.out_step;
        }
        gain
    }
}

/// One lane: a horizontal strip of clips. Lane 0 is the track itself; lanes
/// 1.. are the track's child tracks. Overlapping clips — within a lane or
/// across lanes — always sum additively.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lane {
    pub clips: Vec<Clip>,
}

impl Lane {
    /// True when any clip in this lane overlaps `[pos, pos + len.max(1))`.
    /// Existing clips' spans resolve through `alen` (asset id → asset
    /// samples): a probe landing on a LONGER clip's tail is an overlap,
    /// and a probe starting past a SHORTER clip's end is not (v112 —
    /// the right edge used to come from the probe's own `len`, which
    /// made asymmetric-length overlaps invisible in both directions).
    pub fn occupied(&self, pos: u64, len: u64, alen: &dyn Fn(u32) -> u64) -> bool {
        let end = pos.saturating_add(len.max(1));
        self.clips
            .iter()
            .any(|c| pos < c.end(alen(c.asset)) && c.pos < end)
    }
}

/// A track: the base lane plus any number of child lanes, index 0 = base.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub lanes: Vec<Lane>,
    /// v1282: the user's name for this track; `None` shows the number.
    /// It lives here so it travels with the track and with undo. Write it
    /// through [`Arrangement::set_track_name`], read it through
    /// [`Arrangement::track_label`].
    pub name: Option<String>,
    /// v2940: the track is marked read-only. Off for every new track. It is
    /// stored here, like the name, so it travels with the track and with
    /// undo. This is only the saved setting: it blocks no edit by itself.
    pub read_only: bool,
}

/// v1282: which spelling of a track's label a surface has room for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelForm {
    /// The whole name, or "Track 3".
    Full,
    /// The name cut to a few characters, or "T3".
    Compact,
    /// The whole name, or "T3".
    Tag,
    /// The whole name, or "track 3" (mid-sentence).
    Prose,
    /// Inside a status or hover sentence: the given prefix plus the number
    /// ("track 3"), or the name cut so the rest of the sentence survives.
    Phrase(&'static str),
}

/// Longest stored track name, in characters.
const TRACK_NAME_MAX: usize = 64;
/// Longest compact label, in characters (the cut's ellipsis included).
const TRACK_TAG_MAX: usize = 8;
/// Longest name inside a sentence, in characters (ellipsis included).
const TRACK_PHRASE_MAX: usize = 24;

impl Default for Track {
    fn default() -> Self {
        Track {
            lanes: vec![Lane::default()],
            name: None,
            read_only: false,
        }
    }
}

impl Track {
    /// Add a child lane; returns its index (always >= 1).
    pub fn add_lane(&mut self) -> usize {
        self.lanes.push(Lane::default());
        self.lanes.len() - 1
    }

    /// Remove a child lane. Lane 0 (the track itself) can never be removed.
    pub fn remove_lane(&mut self, k: usize) -> bool {
        if k == 0 || k >= self.lanes.len() {
            return false;
        }
        self.lanes.remove(k);
        true
    }
}

// ---- v219 (CLIP-XF): same-lane overlap detection -------------------------
// The crossfade LAW lives in `xfcurve::weights`; these helpers only find
// WHERE it applies: pairs of clips in ONE lane whose DATA-BACKED timeline
// spans overlap. The span mirrors the live path's window math EXACTLY
// (`collect_clips`: window `[data_start, min(data_end, end))`), so a
// sample the engine actually plays is crossfaded iff it lies in a pair's
// `[s, e)` — and MIDI/dangling clips (empty audio asset) never pair.
// `i < j` is LANE WALK ORDER (clips' Vec order): the EARLIER row fades
// OUT (its weight is `w_lo`), the later fades IN (`w_hi`). Ties in `pos`
// keep that deterministic order — the later row still wins the tail.

/// The data-backed timeline span of one clip against its asset length:
/// `[data_start, read_end(alen))`. `alen == 0` (MIDI /
/// dangling audio id) yields `None` — such clips contribute nothing here.
fn data_span(cl: &Clip, alen: u64) -> Option<(u64, u64)> {
    if alen == 0 {
        return None;
    }
    let s = cl.data_start();
    let e = cl.read_end(alen);
    if e > s {
        Some((s, e))
    } else {
        None
    }
}

/// Overlap pairs of ONE lane, indexed by position in `lane.clips`:
/// `(i, j, s, e)` with `i < j` and `[s, e)` = the shared data-backed
/// span. Strict overlap only — clips that merely touch (`s == e`) do
/// NOT pair (adjacent placement stays bit-identical to plain playback).
pub fn lane_xf_pairs(lane: &Lane, alen: &dyn Fn(u32) -> u64) -> Vec<(usize, usize, u64, u64)> {
    let keys: Vec<u32> = vec![0; lane.clips.len()];
    clips_xf_pairs(&lane.clips, &keys, alen)
}

/// The same law for an ARBITRARY clip list plus a lane key per clip:
/// pairs only form within one key (selection renders carry the real
/// lane id so a cross-lane selection is never crossfaded together).
pub fn clips_xf_pairs(
    clips: &[Clip],
    lane_key: &[u32],
    alen: &dyn Fn(u32) -> u64,
) -> Vec<(usize, usize, u64, u64)> {
    let mut out = Vec::new();
    let spans: Vec<Option<(u64, u64)>> =
        clips.iter().map(|c| data_span(c, alen(c.asset))).collect();
    for i in 0..spans.len() {
        for j in (i + 1)..spans.len() {
            if lane_key.get(i) != lane_key.get(j) {
                continue;
            }
            if let (Some((s0, e0)), Some((s1, e1))) = (spans[i], spans[j]) {
                let (s, e) = (s0.max(s1), e0.min(e1));
                if s < e {
                    out.push((i, j, s, e));
                }
            }
        }
    }
    out
}

/// v3060: the automatic fades of one clip, as absolute timeline ranges
/// `[start, end)`; outside them the automatic gain is 1. They are derived,
/// never stored. A value the user set (`Clip::fade_in` / `fade_out`) stays as
/// it is and replaces the automatic fades on that side of that clip.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AutoFades {
    pub fade_in: Option<(u64, u64)>,
    /// In start order. More than one when shorter clips lie inside this one:
    /// it makes room for each and is back at full level where that one ends.
    pub fade_out: Vec<(u64, u64)>,
}

/// v229 (OPT-R2): one row of the live pair table as the RT holds it:
/// `(track, serial_a, serial_b, s, e)` — `[s, e)` is the shared span,
/// the earlier serial fades out (`w_lo`), the later fades in (`w_hi`).
pub type XfPair = (u8, u32, u32, u64, u64);

impl Arrangement {
    /// v229 (OPT-R2): the WHOLE project's pair table, pre-built for the
    /// RT snapshot — one output Vec, per lane a position-sorted sweep
    /// with early exit (skip MIDI/dangling rows, `break` past the last
    /// possible overlap) instead of the naive all-pairs walk. Output is
    /// EXACTLY the flat map of `track_xf_serial_pairs` over all tracks,
    /// pair order included (lane pairs are re-sorted by serial), so the
    /// first-`MAX_XF_R` truncation in `collect_clips` sees the identical
    /// sequence. Build it OFF the RT thread (v219 rebuild-in-process
    /// starved blocks on dense-lane clip drags).
    pub fn xf_pair_table(&self, alen: &dyn Fn(u32) -> u64) -> Vec<XfPair> {
        let mut out: Vec<XfPair> = Vec::new();
        // Reused per lane (the builder runs at user-edit rate, but a
        // drag fires it at frame rate — amortize the bookkeeping).
        let mut spans: Vec<(u64, u64, u32)> = Vec::new();
        let mut lane_pairs: Vec<(u32, u32, u64, u64)> = Vec::new();
        for t in 0..MAX_LOOPS {
            let Some(tr) = self.tracks.get(t) else { continue };
            let mut serial = 0u32;
            for lane in &tr.lanes {
                spans.clear();
                for cl in &lane.clips {
                    // Serial counts EVERY clip (the `track_xf_serial_pairs`
                    // walk law); only data-backed rows join the sweep.
                    if let Some((s, e)) = data_span(cl, alen(cl.asset)) {
                        spans.push((s, e, serial));
                    }
                    serial += 1;
                }
                // Sort by start (serial tie-break = deterministic): the
                // inner sweep stops at the first clip starting past the
                // current end — no overlap exists beyond it.
                spans.sort_by(|a, b| a.0.cmp(&b.0).then(a.2.cmp(&b.2)));
                lane_pairs.clear();
                for i in 0..spans.len() {
                    for j in (i + 1)..spans.len() {
                        if spans[j].0 >= spans[i].1 {
                            break;
                        }
                        // Sorted starts ⇒ the shared span starts at j's
                        // start; normalize serials to walk order (the
                        // earlier clip fades out).
                        let (a, b) = if spans[i].2 < spans[j].2 {
                            (spans[i].2, spans[j].2)
                        } else {
                            (spans[j].2, spans[i].2)
                        };
                        lane_pairs.push((a, b, spans[j].0, spans[i].1.min(spans[j].1)));
                    }
                }
                // Restore walk order (lexicographic by serial) so the
                // flat table equals the pinned per-track scan's output.
                lane_pairs.sort_unstable();
                out.extend(lane_pairs.drain(..).map(|(a, b, s, e)| (t as u8, a, b, s, e)));
            }
        }
        out
    }

    /// v3060: the automatic crossfades of track `t`, as `fades[lane][clip]`.
    /// Where a clip takes over from the one before it, the earlier fades out
    /// and the later fades in over exactly the samples they share.
    ///
    /// Clips form one line when they sit in the same lane; a `spill` clip
    /// counts as lane 0. Lines are layers and never fade each other. Each clip
    /// pairs with the clip before it that sounds longest. `alen` must give 0
    /// for anything but audio (`Asset::samples`, not `timeline_len`).
    pub fn auto_fades(&self, t: usize, alen: &dyn Fn(u32) -> u64) -> Vec<Vec<AutoFades>> {
        let Some(tr) = self.tracks.get(t) else { return Vec::new() };
        let mut out: Vec<Vec<AutoFades>> =
            tr.lanes.iter().map(|l| vec![AutoFades::default(); l.clips.len()]).collect();
        // (line, start, longest first, lane, clip, end)
        let mut spans = Vec::new();
        for (k, lane) in tr.lanes.iter().enumerate() {
            for (c, cl) in lane.clips.iter().enumerate() {
                if let Some((s, e)) = data_span(cl, alen(cl.asset)) {
                    let line = if cl.spill { 0 } else { k };
                    spans.push((line, s, std::cmp::Reverse(e), k, c));
                }
            }
        }
        spans.sort_unstable();
        // The clip that currently carries the line: (line, end, lane, clip).
        let mut cur: Option<(usize, u64, usize, usize)> = None;
        for (line, s, std::cmp::Reverse(e), k, c) in spans {
            if let Some((_, end, ck, cc)) = cur.filter(|x| x.0 == line) {
                let shared = (s, e.min(end));
                if s < end {
                    // A manual fade overrides its own side only.
                    if tr.lanes[ck].clips[cc].fade_out == 0 {
                        out[ck][cc].fade_out.push(shared);
                    }
                    if tr.lanes[k].clips[c].fade_in == 0 {
                        out[k][c].fade_in = Some(shared);
                    }
                }
                if e <= end {
                    continue; // wholly inside: the longer clip carries on
                }
            }
            cur = Some((line, e, k, c));
        }
        out
    }

    /// v219: overlap pairs of one track across ALL its lanes, keyed by
    /// clip SERIAL — the walk order `for lane in lanes { for cl in
    /// lane.clips }` with serial counting EVERY clip (audio, MIDI,
    /// dangling alike). The live table and `collect_clips` share that
    /// exact walk, so serials match entries with no side channel. Clips
    /// in DIFFERENT lanes never pair (cross-lane stacking stays
    /// additively stacked — the documented lane law). v229: the live
    /// table now builds through `xf_pair_table` (off-thread); this scan
    /// stays the pinned detection law the sweep twins against.
    pub fn track_xf_serial_pairs(
        &self,
        t: usize,
        alen: &dyn Fn(u32) -> u64,
    ) -> Vec<(u32, u32, u64, u64)> {
        let mut out = Vec::new();
        let Some(tr) = self.tracks.get(t) else { return out };
        let mut serial = 0u32;
        for lane in &tr.lanes {
            let mut spans: Vec<(Option<(u64, u64)>, u32)> = Vec::with_capacity(lane.clips.len());
            for cl in &lane.clips {
                spans.push((data_span(cl, alen(cl.asset)), serial));
                serial += 1;
            }
            for i in 0..spans.len() {
                for j in (i + 1)..spans.len() {
                    if let (Some((s0, e0)), Some((s1, e1))) = (spans[i].0, spans[j].0) {
                        let (s, e) = (s0.max(s1), e0.min(e1));
                        if s < e {
                            out.push((spans[i].1, spans[j].1, s, e));
                        }
                    }
                }
            }
        }
        out
    }
}

/// The whole project's musical content: exactly `MAX_LOOPS` tracks.
#[derive(Clone, Debug, PartialEq)]
pub struct Arrangement {
    pub tracks: Vec<Track>,
}

impl Default for Arrangement {
    fn default() -> Self {
        Self::new()
    }
}

impl Arrangement {
    pub fn new() -> Self {
        Arrangement {
            tracks: (0..MAX_LOOPS).map(|_| Track::default()).collect(),
        }
    }

    /// Remove every clip and child lane from a track (back to one empty
    /// lane). The track keeps its name and its read-only flag.
    pub fn clear_track(&mut self, t: usize) {
        self.tracks[t].lanes = Track::default().lanes;
    }

    /// Name track `t`. Control characters and outer blanks are dropped and
    /// the length is capped; a blank result restores the default label.
    pub fn set_track_name(&mut self, t: usize, raw: &str) {
        let Some(track) = self.tracks.get_mut(t) else {
            return;
        };
        let clean: String = raw.chars().filter(|c| !c.is_control()).collect();
        let capped: String = clean.trim().chars().take(TRACK_NAME_MAX).collect();
        let name = capped.trim_end();
        track.name = (!name.is_empty()).then(|| name.to_string());
    }

    /// THE track label: every surface that names a track reads it here.
    /// `t` is the 0-based track index.
    pub fn track_label(&self, t: usize, form: LabelForm) -> Cow<'_, str> {
        let Some(name) = self.tracks.get(t).and_then(|tr| tr.name.as_deref()) else {
            return Cow::Owned(match form {
                LabelForm::Full => format!("Track {}", t + 1),
                LabelForm::Compact | LabelForm::Tag => format!("T{}", t + 1),
                LabelForm::Prose => format!("track {}", t + 1),
                LabelForm::Phrase(prefix) => format!("{prefix}{}", t + 1),
            });
        };
        let max = match form {
            LabelForm::Full | LabelForm::Tag | LabelForm::Prose => return Cow::Borrowed(name),
            LabelForm::Compact => TRACK_TAG_MAX,
            LabelForm::Phrase(_) => TRACK_PHRASE_MAX,
        };
        if name.chars().count() <= max {
            return Cow::Borrowed(name);
        }
        let head: String = name.chars().take(max - 1).collect();
        Cow::Owned(format!("{}\u{2026}", head.trim_end()))
    }

    /// A track list in one sentence: "tracks 1, 3" while none of them is
    /// named, otherwise their labels, "Bass, track 3".
    pub fn tracks_phrase(&self, ts: &[usize]) -> String {
        let named = ts.iter().any(|&t| self.tracks.get(t).is_some_and(|tr| tr.name.is_some()));
        let (head, form) = if named {
            ("", LabelForm::Phrase("track "))
        } else {
            ("tracks ", LabelForm::Phrase(""))
        };
        let list: Vec<_> = ts.iter().map(|&t| self.track_label(t, form)).collect();
        format!("{head}{}", list.join(", "))
    }

    pub fn add_lane(&mut self, t: usize) -> usize {
        self.tracks[t].add_lane()
    }

    pub fn remove_lane(&mut self, t: usize, k: usize) -> bool {
        self.tracks[t].remove_lane(k)
    }

    /// Highest clip end across every track (`pos + clip span`).
    pub fn max_end(&self, alen: &dyn Fn(u32) -> u64) -> u64 {
        self.tracks
            .iter()
            .flat_map(|t| t.lanes.iter())
            .flat_map(|l| l.clips.iter())
            .map(|c| c.end(alen(c.asset)))
            .max()
            .unwrap_or(0)
    }

    /// Project length in samples: the end of the last clip rounded up to a
    /// whole measure, never shorter than one measure (so the metronome grid
    /// and an empty project still transport).
    pub fn total_len(&self, alen: &dyn Fn(u32) -> u64, bar: u64) -> u64 {
        round_up_to(self.max_end(alen), bar).max(bar.max(1))
    }

    /// Insert `clip` into `(t, lane)` unconditionally (manual drops may
    /// overlap freely — everything stacks additively).
    pub fn insert(&mut self, t: usize, lane: usize, mut clip: Clip) {
        clip.spill &= lane != 0;
        if let Some(tr) = self.tracks.get_mut(t) {
            while tr.lanes.len() <= lane {
                tr.add_lane();
            }
            tr.lanes[lane].clips.push(clip);
        }
    }

    /// Place a freshly recorded/derived take: lane 0 first; if the new clip
    /// would land on top of existing content there, the first child lane
    /// free at that span is used, and if every child overlaps, a new child
    /// lane is created. `len` is the new clip's timeline span (asset
    /// length, or trim-adjusted); `alen` resolves the EXISTING clips'
    /// spans (asset id → asset samples) so both sides overlap-test
    /// against their true extents. Returns the lane the clip ended up in.
    /// v3060: pass `cl.spill = true` when the clip is meant for the base
    /// lane's line; the mark stays only if it had to go to a child lane.
    pub fn place_auto(
        &mut self,
        t: usize,
        mut cl: Clip,
        len: u64,
        alen: &dyn Fn(u32) -> u64,
    ) -> usize {
        let tr = &mut self.tracks[t];
        let pos = cl.pos;
        let pick = if !tr.lanes[0].occupied(pos, len, alen) {
            0
        } else {
            match tr
                .lanes
                .iter()
                .enumerate()
                .skip(1)
                .find(|(_, l)| !l.occupied(pos, len, alen))
            {
                Some((k, _)) => k,
                None => tr.add_lane(),
            }
        };
        cl.spill &= pick != 0;
        tr.lanes[pick].clips.push(cl);
        pick
    }

    pub fn remove_clip(&mut self, t: usize, lane: usize, c: usize) -> Option<Clip> {
        self.tracks
            .get_mut(t)
            .and_then(|tr| tr.lanes.get_mut(lane))
            .filter(|l| c < l.clips.len())
            .map(|l| l.clips.remove(c))
    }

    pub fn move_clip(&mut self, t: usize, lane: usize, c: usize, pos: u64) {
        if let Some(cl) = self
            .tracks
            .get_mut(t)
            .and_then(|tr| tr.lanes.get_mut(lane))
            .and_then(|l| l.clips.get_mut(c))
        {
            cl.pos = pos;
        }
    }

    /// Move clip `(t, from, c)` to the end of lane `to` of the same track
    /// (vertical drag between a track's lanes). Returns its new index.
    /// Picking a lane makes the clip part of that lane (v3060 `spill` ends).
    pub fn move_clip_lane(&mut self, t: usize, from: usize, to: usize, c: usize) -> Option<usize> {
        if from == to {
            return Some(c);
        }
        let cl = Clip { spill: false, ..self.remove_clip(t, from, c)? };
        let tr = self.tracks.get_mut(t)?;
        while tr.lanes.len() <= to {
            tr.add_lane();
        }
        tr.lanes[to].clips.push(cl);
        Some(tr.lanes[to].clips.len() - 1)
    }

    /// v34 R17: move clip `(t, lane, c)` to another track with an EXPLICIT
    /// destination lane (`None` = keep the lane slot; the v29
    /// keep-lane-slot `move_clip_track` wrapper was dead code by v145's
    /// group-drag rework and retired in v176). The pointer decides
    /// the lane while dragging, and the right-click menu lists every
    /// parent/child lane — the user picks where the clip lands, not the
    /// collision logic.
    pub fn move_clip_to(
        &mut self,
        t: usize,
        lane: usize,
        c: usize,
        to_t: usize,
        to_lane: Option<usize>,
    ) -> Option<(usize, usize)> {
        if to_t == t {
            let to = to_lane.unwrap_or(lane);
            return self.move_clip_lane(t, lane, to, c).map(|ci| (to, ci));
        }
        let mut cl = self.remove_clip(t, lane, c)?;
        cl.spill &= to_lane.is_none(); // a picked lane is meant (v3060)
        let tr = self.tracks.get_mut(to_t)?;
        let to = to_lane.unwrap_or(lane);
        while tr.lanes.len() <= to {
            tr.add_lane();
        }
        tr.lanes[to].clips.push(cl);
        Some((to, tr.lanes[to].clips.len() - 1))
    }

    /// Every `(track, lane, clip)` index placing this asset.
    #[allow(dead_code)] // the arrangement-query pin reads it (v345: was pub)
    fn clips_of(&self, asset: u32) -> Vec<(usize, usize, usize)> {
        let mut out = Vec::new();
        for (t, tr) in self.tracks.iter().enumerate() {
            for (l, lane) in tr.lanes.iter().enumerate() {
                for (c, cl) in lane.clips.iter().enumerate() {
                    if cl.asset == asset {
                        out.push((t, l, c));
                    }
                }
            }
        }
        out
    }

    /// Drop every placement of `asset` (asset deleted from the rack); returns
    /// how many clips were removed.
    pub fn remove_asset(&mut self, asset: u32) -> usize {
        let mut n = 0;
        for tr in self.tracks.iter_mut() {
            for lane in tr.lanes.iter_mut() {
                let before = lane.clips.len();
                lane.clips.retain(|c| c.asset != asset);
                n += before - lane.clips.len();
            }
        }
        n
    }

    /// True when any lane of any track holds a clip.
    pub fn is_empty(&self) -> bool {
        self.tracks
            .iter()
            .all(|t| t.lanes.iter().all(|l| l.clips.is_empty()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every test asset is 1000 samples long.
    fn alen(_asset: u32) -> u64 {
        1000
    }

    /// v640 (card t_a481f729): the `split_at` doc used to say "fades stay
    /// whole on the LEFT half", which the code never did — fade_in stays
    /// left, fade_out goes right, the cut edge gets none.
    #[test]
    fn v640_split_keeps_each_fade_on_its_own_half() {
        let alen = 5000;
        let c = Clip {
            fade_in: 100,
            fade_out: 200,
            ..Clip::new(3, 1000)
        };
        let (l, r) = c.split_at(3000, alen).unwrap();
        assert_eq!((l.fade_in, l.fade_out), (100, 0), "left keeps the fade-in only");
        assert_eq!((r.fade_in, r.fade_out), (0, 200), "right keeps the fade-out only");
        // Cut inside the left pad: the silent stub carries no fade, the
        // right half keeps the fade-out.
        let p = Clip {
            pre_pad: 800,
            fade_in: 100,
            fade_out: 200,
            ..Clip::new(3, 1000)
        };
        let (l, r) = p.split_at(1300, alen).unwrap();
        assert_eq!((l.fade_in, l.fade_out), (0, 0), "silent stub is fade-free");
        assert_eq!((r.fade_in, r.fade_out), (0, 200), "right keeps the fade-out");
    }

    /// Whatever the trims, pads and earlier stretches: the dragged edge lands
    /// on the requested sample, the other one and the source window stay put.
    #[test]
    fn v2960_stretch_hits_the_requested_edge_and_keeps_the_other() {
        let mut seed = 7u64;
        let mut rnd = move |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) % n
        };
        for i in 0..20_000 {
            let alen = 1 + rnd(200_000);
            let cut = rnd(alen);
            let c = Clip {
                cut,
                pre_pad: if rnd(2) == 0 { 0 } else { rnd(5_000) },
                // Bounded tails are trimmed or extended past the source.
                play_len: (rnd(2) == 0).then(|| 1 + rnd(alen * 2)),
                fade_in: rnd(500),
                ..Clip::new(3, 1_000_000 + rnd(1_000_000))
            };
            let c = if rnd(2) == 0 { c } else { c.stretch_right_to(c.pos + 1 + rnd(400_000), alen) };
            let want = 1 + rnd(900_000);
            let right = c.stretch_right_to(c.pos + want, alen);
            assert_eq!((right.pos, right.end(alen)), (c.pos, c.pos + want), "{i}: right edge of {c:?}");
            let left = c.stretch_left_to(c.end(alen) - want, alen);
            assert_eq!((left.pos, left.end(alen)), (c.end(alen) - want, c.end(alen)), "{i}: left edge of {c:?}");
            for s in [right, left] {
                assert_eq!((s.asset, s.cut, s.gain), (c.asset, c.cut, c.gain), "{i}: {s:?}");
                assert_eq!(s.play_len.is_none(), c.play_len.is_none(), "{i}: an open tail stays open");
                // A 1:1 reader may never run past the source.
                assert!(s.cut + (s.read_end(alen).max(s.data_start()) - s.data_start()) <= alen, "{i}: {s:?}");
            }
        }
    }

    /// Pad, content and fades keep their proportions, the ratio is the one
    /// asked for, and going back restores the clip.
    #[test]
    fn v2960_stretch_is_proportional_and_reversible() {
        let alen = 10_000;
        let c = Clip { pre_pad: 1_000, cut: 4_000, fade_in: 100, fade_out: 200, ..Clip::new(3, 5_000) };
        let d = c.stretch_right_to(c.pos + 14_000, alen);
        assert_eq!((d.pre_pad, d.fade_in, d.fade_out, d.stretch), (2_000, 200, 400, Stretch::from((2, 1))));
        assert_eq!((d.data_start(), d.data_end(alen)), (7_000, 19_000));
        assert_eq!(d.stretch_right_to(c.end(alen), alen), c);
        let t = Clip { play_len: Some(3_000), ..c };
        let h = t.stretch_left_to(t.pos + 2_000, alen);
        assert_eq!((h.pre_pad, h.play_len, h.stretch), (500, Some(1_500), Stretch::from((1, 2))));
        assert_eq!(h.stretch.to_source(1_500), 3_000, "the same source samples play");
        assert_eq!(h.stretch_left_to(t.pos, alen), t);
        // No change of length, past the other edge, and a clip of one sample.
        assert_eq!(t.stretch_left_to(t.pos, alen), t);
        assert_eq!(t.stretch_left_to(u64::MAX, alen).span(alen), 1);
        assert_eq!(t.stretch_right_to(0, alen).span(alen), 1);
    }

    /// The ramps cover the stretched content, not the length of the source.
    #[test]
    fn v2960_fades_scale_with_the_stretch() {
        let alen = 4_000;
        let c = Clip { fade_in: 1_000, fade_out: 1_000, ..Clip::new(3, 500) };
        for (span, n) in [(8_000, 2_000), (2_000, 500)] {
            let s = c.stretch_right_to(500 + span, alen);
            let at = |o: u64| s.fade_at(500 + o, alen);
            assert_eq!((at(0), at(n / 2), at(n), at(span - n)), (0.0, 0.5, 1.0, 1.0), "{s:?}");
            assert_eq!((at(span - n / 2), at(span)), (0.5, 0.0), "{s:?}");
            assert_eq!(s.read_end(alen), 500 + span.min(alen));
        }
    }

    /// Splitting a stretched clip leaves no gap, keeps the ratio and resumes
    /// at the matching source sample.
    #[test]
    fn v2960_split_of_a_stretched_clip_is_seamless() {
        let alen = 10_000;
        for play_len in [None, Some(7_000)] {
            for want in [3_333, 17_777, 30_000] {
                let c = Clip { play_len, ..Clip::new(3, 500) }.stretch_right_to(500 + want, alen);
                for at in [501, 1_234, 500 + want / 2, 499 + want] {
                    let (l, r) = c.split_at(at, alen).unwrap();
                    assert_eq!((l.pos, l.end(alen), r.pos, r.end(alen)), (c.pos, at, at, c.end(alen)));
                    assert_eq!((l.stretch, r.stretch), (c.stretch, c.stretch));
                    let d = at - c.pos;
                    assert_eq!(r.cut, c.stretch.first_source_at(d));
                    assert!(c.stretch.to_timeline(r.cut) >= d && c.stretch.to_timeline(r.cut - 1) < d);
                }
            }
        }
    }

    #[test]
    fn v34_split_with_left_pad() {
        // 5000-sample asset; clip starts at 1000 with a 800-sample pad.
        let c = Clip {
            pre_pad: 800,
            ..Clip::new(3, 1000)
        };
        let alen = 5000;
        assert_eq!((c.data_start(), c.end(alen)), (1800, 6800));
        // Split INSIDE the pad: the stub is pure silence, the right half
        // keeps every sample of audio and the remaining pad.
        let (l, r) = c.split_at(1300, alen).unwrap();
        assert_eq!((l.pre_pad, l.play_len, l.end(alen)), (300, Some(0), 1300));
        assert_eq!((r.pos, r.pre_pad, r.cut, r.end(alen)), (1300, 500, 0, 6800));
        // Split in the AUDIO: pad stays left, right continues the source.
        let (l, r) = c.split_at(3000, alen).unwrap();
        assert_eq!(
            (l.pre_pad, l.play_len, l.end(alen)),
            (800, Some(1200), 3000)
        );
        assert_eq!(
            (r.pos, r.pre_pad, r.cut, r.end(alen)),
            (3000, 0, 1200, 6800)
        );
        // Re-joined, the right half still ends where the source ends.
        assert_eq!(r.end(alen), 1800 + 5000 - 1200 + 1200);
    }

    #[test]
    fn fresh_arrangement() {
        let a = Arrangement::new();
        assert_eq!(a.tracks.len(), MAX_LOOPS);
        assert!(a
            .tracks
            .iter()
            .all(|t| t.lanes.len() == 1 && t.lanes[0].clips.is_empty()));
        assert!(a.is_empty());
    }

    fn io(fade_in: Option<(u64, u64)>, fade_out: &[(u64, u64)]) -> AutoFades {
        AutoFades { fade_in, fade_out: fade_out.to_vec() }
    }

    /// v3060: three clips in a row. Each shared stretch fades out on the
    /// earlier and in on the later clip, over exactly those samples, and
    /// every move, trim or removal is seen by the next call.
    #[test]
    fn v3060_consecutive_overlaps_pair_and_follow_edits() {
        let mut a = Arrangement::new();
        // Lane order is not time order.
        for pos in [900, 0, 1_600] {
            a.insert(0, 0, Clip::new(0, pos));
        }
        let want = [
            io(Some((900, 1_000)), &[(1_600, 1_900)]),
            io(None, &[(900, 1_000)]),
            io(Some((1_600, 1_900)), &[]),
        ];
        assert_eq!(a.auto_fades(0, &alen)[0], want);

        a.move_clip(0, 0, 0, 750);
        assert_eq!(a.auto_fades(0, &alen)[0][1], io(None, &[(750, 1_000)]), "moved");
        a.tracks[0].lanes[0].clips[1].play_len = Some(800);
        let want = io(Some((750, 800)), &[(1_600, 1_750)]);
        assert_eq!(a.auto_fades(0, &alen)[0][0], want, "tail trimmed");
        let c = &mut a.tracks[0].lanes[0].clips[0];
        (c.pos, c.cut) = (780, 30);
        assert_eq!(a.auto_fades(0, &alen)[0][0].fade_in, Some((780, 800)), "head trimmed");
        a.move_clip(0, 0, 0, 800);
        assert_eq!(a.auto_fades(0, &alen)[0][1], io(None, &[]), "touching is not overlapping");
        a.move_clip(0, 0, 0, 700);
        assert_eq!(a.auto_fades(0, &alen)[0][1], io(None, &[(700, 800)]));
        a.remove_clip(0, 0, 0);
        assert_eq!(a.auto_fades(0, &alen)[0], [io(None, &[]), io(None, &[])], "neighbour removed");
    }

    /// v3060: a manual fade is kept and replaces the automatic one on its own
    /// side; the other clip of the pair, and the same clip's other edge,
    /// still fade automatically. Clearing it brings the automatic one back.
    #[test]
    fn v3060_manual_fade_overrides_one_side() {
        let mut a = Arrangement::new();
        for pos in [0, 900, 1_600] {
            a.insert(0, 0, Clip::new(0, pos));
        }
        let auto = a.auto_fades(0, &alen);
        a.tracks[0].lanes[0].clips[0].fade_out = 9;
        let before = a.clone();
        let f = a.auto_fades(0, &alen);
        assert_eq!(a, before, "the stored value is unchanged");
        assert_eq!(f[0][0], io(None, &[]), "manual fade-out wins");
        assert_eq!(f[0][1..], auto[0][1..], "the later clip still fades in");

        let c = &mut a.tracks[0].lanes[0].clips;
        (c[0].fade_out, c[1].fade_in) = (0, 7);
        let f = a.auto_fades(0, &alen);
        assert_eq!(f[0][0], io(None, &[(900, 1_000)]), "the earlier clip still fades out");
        assert_eq!(f[0][1], io(None, &[(1_600, 1_900)]), "only the fade-in is manual");
        assert_eq!(a.tracks[0].lanes[0].clips[1].fade_in, 7);

        a.tracks[0].lanes[0].clips[1].fade_in = 0;
        assert_eq!(a.auto_fades(0, &alen), auto);
    }

    /// v3060: silence pads are not part of an overlap, and only audio fades.
    #[test]
    fn v3060_only_audible_audio_overlaps() {
        let mut a = Arrangement::new();
        a.insert(0, 0, Clip { play_len: Some(5_000), ..Clip::new(0, 0) }); // silent from 1000 on
        a.insert(0, 0, Clip { pre_pad: 400, ..Clip::new(0, 500) }); // sounds from 900 on
        assert_eq!(a.auto_fades(0, &alen)[0][1].fade_in, Some((900, 1_000)));
        a.insert(1, 0, Clip::new(0, 0));
        a.insert(1, 0, Clip::new(7, 500)); // MIDI or automation: no samples
        let audio_only = |id: u32| if id == 7 { 0 } else { 1_000 };
        assert_eq!(a.auto_fades(1, &audio_only)[0], [io(None, &[]), io(None, &[])]);
        assert!(a.auto_fades(usize::MAX, &alen).is_empty());
    }

    /// v3060: a clip moved aside by `place_auto` still pairs with the base
    /// lane. A child lane somebody chose and other tracks do not.
    #[test]
    fn v3060_spilled_clips_pair_and_layers_do_not() {
        let none = io(None, &[]);
        let spill = |pos| Clip { spill: true, ..Clip::new(0, pos) };
        let mut a = Arrangement::new();
        assert_eq!(a.place_auto(0, spill(0), 1_000, &alen), 0);
        assert!(!a.tracks[0].lanes[0].clips[0].spill, "the base lane needs no mark");
        assert_eq!(a.place_auto(0, spill(700), 1_000, &alen), 1);
        assert_eq!(a.place_auto(0, spill(1_500), 1_000, &alen), 0);
        a.insert(0, 2, Clip::new(0, 600)); // a layer under all three
        a.insert(1, 0, Clip::new(0, 500)); // another track
        let f = a.auto_fades(0, &alen);
        assert_eq!(f[0], [io(None, &[(700, 1_000)]), io(Some((1_500, 1_700)), &[])]);
        assert_eq!(f[1], [io(Some((700, 1_000)), &[(1_500, 1_700)])]);
        assert_eq!((&f[2][0], &a.auto_fades(1, &alen)[0][0]), (&none, &none));

        // Picking a lane, even the same slot on another track, makes a layer.
        let mut b = a.clone();
        assert_eq!(b.move_clip_lane(0, 1, 2, 0), Some(1));
        assert!(!b.tracks[0].lanes[2].clips[1].spill);
        assert_eq!(b.auto_fades(0, &alen)[0][0], none);
        let mut b = a.clone();
        b.move_clip_to(0, 1, 0, 1, Some(1));
        assert!(!b.tracks[1].lanes[1].clips[0].spill);
        // Without a choice the clip stays in the line, on the new track.
        a.move_clip_to(0, 1, 0, 1, None);
        assert_eq!(a.auto_fades(1, &alen)[1][0].fade_in, Some((700, 1_500)));
    }

    /// v3060: clips inside a longer one pair with it over their whole length,
    /// and the longer one still pairs with the clip after it. The same clip on
    /// a lane somebody chose stays a layer.
    #[test]
    fn v3060_contained_clips_pair_unless_they_are_layers() {
        let short = |pos, spill| Clip { spill, play_len: Some(100), ..Clip::new(0, pos) };
        let mut a = Arrangement::new();
        a.insert(0, 0, Clip::new(0, 0));
        assert_eq!(a.place_auto(0, short(300, true), 100, &alen), 1);
        assert_eq!(a.place_auto(0, short(600, true), 100, &alen), 1);
        a.insert(0, 0, Clip::new(0, 950));
        let f = a.auto_fades(0, &alen);
        assert_eq!(f[0][0], io(None, &[(300, 400), (600, 700), (950, 1_000)]));
        assert_eq!(f[1], [io(Some((300, 400)), &[]), io(Some((600, 700)), &[])]);
        assert_eq!(f[0][1], io(Some((950, 1_000)), &[]));

        a.tracks[0].lanes[1].clips = vec![short(300, false)];
        let f = a.auto_fades(0, &alen);
        assert_eq!((&f[0][0], &f[1][0]), (&io(None, &[(950, 1_000)]), &io(None, &[])), "a layer");

        // The same span twice: the base lane's clip is the earlier one.
        let mut b = Arrangement::new();
        b.insert(0, 0, Clip::new(0, 0));
        b.place_auto(0, Clip { spill: true, ..Clip::new(0, 0) }, 1_000, &alen);
        let f = b.auto_fades(0, &alen);
        assert_eq!((&f[0][0], &f[1][0]), (&io(None, &[(0, 1_000)]), &io(Some((0, 1_000)), &[])));
    }

    #[test]
    fn place_auto_prefers_base_then_children_then_new() {
        let mut a = Arrangement::new();
        // Empty track -> lane 0.
        assert_eq!(a.place_auto(3, Clip::new(0, 5_000), 1000, &alen), 0);
        // Overlap on lane 0 -> first child lane.
        assert_eq!(a.place_auto(3, Clip::new(1, 5_500), 1000, &alen), 1);
        // Overlap on lanes 0 and 1 -> a new child is created.
        assert_eq!(a.place_auto(3, Clip::new(2, 5_200), 1000, &alen), 2);
        assert_eq!(a.tracks[3].lanes.len(), 3);
        // A span clear of everything goes back to lane 0.
        assert_eq!(a.place_auto(3, Clip::new(3, 20_000), 1000, &alen), 0);
        // Child lanes stack additively, never replace: every placement lives.
        let total: usize = a.tracks[3].lanes.iter().map(|l| l.clips.len()).sum();
        assert_eq!(total, 4);
    }

    #[test]
    fn occupied_boundary_touch_is_not_overlap() {
        let mut a = Arrangement::new();
        a.place_auto(0, Clip::new(0, 0), 1000, &alen);
        // Clip at exactly `len` after the first touches but does not overlap.
        assert_eq!(a.place_auto(0, Clip::new(1, 1000), 1000, &alen), 0);
        // One sample early forces a child lane.
        assert_eq!(a.place_auto(0, Clip::new(2, 999), 1000, &alen), 1);
    }

    // ---- v112 (t_e25e805f): occupied must consult EXISTING clips' spans ----
    // Asset table for these pins: asset 0 is 8000 samples, everything else 1000.
    fn alen_v112(asset: u32) -> u64 {
        if asset == 0 {
            8_000
        } else {
            1_000
        }
    }

    #[test]
    fn v112_place_auto_dodge_longer_existing_clip() {
        // AC1/AC3: lane 0 holds asset 0, a clip spanning [0, 8000).
        let mut a = Arrangement::new();
        a.insert(5, 0, Clip::new(0, 0));
        let lane = &a.tracks[5].lanes[0];
        // Direct predicate: a probe deep inside the long clip's tail IS
        // occupied even though the probe itself is short...
        assert!(
            lane.occupied(4_000, 1_000, &alen_v112),
            "short probe inside a long clip's tail must count as occupied"
        );
        // ...while a probe that only TOUCHES the long clip's real end
        // is not (boundary rule holds at the TRUE edge, not pos+len).
        assert!(!lane.occupied(8_000, 1_000, &alen_v112));
        // place_auto honors both: child lane inside, lane 0 on touch.
        assert_eq!(a.place_auto(5, Clip::new(1, 4_000), 1_000, &alen_v112), 1);
        assert_eq!(a.place_auto(5, Clip::new(2, 8_000), 1_000, &alen_v112), 0);
    }

    #[test]
    fn v112_place_auto_short_existing_allows_longer_incoming() {
        // AC2/AC3/AC4: a short 1000-sample clip occupies [500, 1500).
        let mut a = Arrangement::new();
        a.insert(6, 0, Clip::new(1, 500));
        let lane = &a.tracks[6].lanes[0];
        // The old predicate over-reported: `pos < c.pos + probe_len` let
        // this short clip shadow the whole probe span.
        assert!(
            !lane.occupied(1_500, 8_000, &alen_v112),
            "probe starting at the short clip's true end overlaps nothing"
        );
        // AC4 no over-correction: a longer probe that genuinely covers the
        // short clip still counts as occupied.
        assert!(lane.occupied(1_000, 8_000, &alen_v112));
        // place_auto mirrors both verdicts (lane is re-read above, not
        // held across these mutable calls).
        assert_eq!(a.place_auto(6, Clip::new(0, 1_500), 8_000, &alen_v112), 0);
        assert_eq!(a.place_auto(6, Clip::new(0, 1_000), 8_000, &alen_v112), 1);
    }

    #[test]
    fn lane_removal_keeps_base() {
        let mut a = Arrangement::new();
        a.place_auto(1, Clip::new(0, 0), 1000, &alen); // empty track: lands on lane 0...
        a.place_auto(1, Clip::new(0, 500), 1000, &alen); // ...the overlapping take opens lane 1
        assert_eq!(a.tracks[1].lanes.len(), 2);
        assert!(!a.remove_lane(1, 0), "lane 0 can never be removed");
        assert!(a.remove_lane(1, 1));
        assert!(!a.remove_lane(1, 1), "no such lane");
        assert_eq!(a.tracks[1].lanes.len(), 1);
    }

    #[test]
    fn lengths_and_cleanup() {
        let mut a = Arrangement::new();
        // Empty project: one bar minimum.
        assert_eq!(a.total_len(&alen, 4_800), 4_800);
        // Clip ending off the grid rounds up to the next bar.
        a.insert(2, 0, Clip::new(7, 4_900));
        assert_eq!(a.max_end(&alen), 5_900);
        assert_eq!(a.total_len(&alen, 4_800), 9_600);
        // Clips-of / remove-asset round trip.
        a.place_auto(2, Clip::new(7, 0), 1000, &alen); // same asset, overlap -> child lane
        assert_eq!(a.clips_of(7).len(), 2);
        assert_eq!(a.remove_asset(7), 2);
        assert!(a.is_empty());
        assert_eq!(a.total_len(&alen, 4_800), 4_800);
    }

    #[test]
    fn clear_track_drops_children() {
        let mut a = Arrangement::new();
        a.place_auto(4, Clip::new(0, 0), 1000, &alen);
        a.place_auto(4, Clip::new(1, 0), 1000, &alen); // child
        a.clear_track(4);
        assert_eq!(a.tracks[4].lanes.len(), 1);
        assert!(a.tracks[4].lanes[0].clips.is_empty());
    }

    #[test]
    fn remove_clip_targets_one_placement_only() {
        let mut a = Arrangement::default();
        a.insert(2, 0, Clip::new(7, 0));
        a.insert(2, 0, Clip::new(8, 48_000));
        a.insert(2, 1, Clip::new(9, 0));
        let gone = a.remove_clip(2, 0, 0).expect("clip at index 0");
        assert_eq!(gone.asset, 7);
        // The other lane is untouched, and the sibling clip shifts to 0.
        assert_eq!(a.tracks[2].lanes[1].clips.len(), 1);
        assert_eq!(a.tracks[2].lanes[0].clips.len(), 1);
        assert_eq!(a.tracks[2].lanes[0].clips[0].asset, 8);
        // Out-of-range indexes remove nothing.
        assert!(a.remove_clip(2, 0, 5).is_none());
        assert!(a.remove_clip(9, 0, 0).is_none());
        assert!(a.remove_clip(2, 4, 0).is_none());
    }

    #[test]
    fn v09_split_at_playhead_seamless() {
        // A 1000-sample clip cut 100, split at 400: halves tile exactly,
        // the right half continues the source at the matching offset, and
        // play_len/None propagate.
        let cl = Clip {
            asset: 3,
            pos: 1000,
            spill: false,
            cut: 100,
            pre_pad: 0,
            play_len: Some(1000),
            ..Clip::new(3, 1000)
        };
        let alen = 5000;
        let (l, r) = cl.split_at(1400, alen).expect("inside");
        assert_eq!((l.pos, l.cut, l.play_len), (1000, 100, Some(400)));
        assert_eq!((r.pos, r.cut, r.play_len), (1400, 500, Some(600)));
        assert_eq!(l.end(alen) + r.span(alen), cl.end(alen)); // tile exactly
        assert_eq!(l.span(alen) + r.span(alen), cl.span(alen));
        // play_len None -> right None too (rest of source).
        let cl2 = Clip {
            asset: 0,
            pos: 0,
            spill: false,
            cut: 0,
            pre_pad: 0,
            play_len: None,
            ..Clip::new(0, 0)
        };
        let (_, r2) = cl2.split_at(200, 5000).unwrap();
        assert_eq!(r2.play_len, None);
        assert_eq!(r2.cut, 200);
        // Edges are not splits; gain rides along.
        assert!(cl.split_at(1000, alen).is_none());
        assert!(cl.split_at(2000, alen).is_none());
        let mut g = cl;
        g.gain = 0.5;
        let (l, _) = g.split_at(1200, alen).unwrap();
        assert_eq!(l.gain, 0.5);
    }

    #[test]
    fn v09_clip_fade_ramp_is_linear() {
        let alen = 10_000;
        let cl = Clip {
            asset: 0,
            pos: 1000,
            spill: false,
            cut: 0,
            pre_pad: 0,
            play_len: Some(1000),
            gain: 1.0,
            fade_in: 100,
            fade_out: 200,
            color: None,
            follow: crate::tempo::Follow::Time,
            stretch: Stretch::default(),
        };
        assert_eq!(cl.fade_at(999, alen), 0.0); // outside the clip
        assert_eq!(cl.fade_at(1000, alen), 0.0); // fade-in starts silent
        assert!((cl.fade_at(1050, alen) - 0.5).abs() < 1e-6); // linear mid
        assert_eq!(cl.fade_at(1100, alen), 1.0); // after the ramp: unity
        assert!((cl.fade_at(1900, alen) - 0.5).abs() < 1e-6); // fade-out mid
        assert!((cl.fade_at(1999, alen) - 0.005).abs() < 1e-6); // ~0 at end
        // Both oversized fades cover the playable span independently.
        let big = Clip {
            fade_in: 9999,
            fade_out: 9999,
            ..cl
        };
        assert!((big.fade_at(1500, alen) - 0.25).abs() < 1e-6);
        assert!((big.fade_at(1250, alen) - 0.1875).abs() < 1e-6);
        assert!((big.fade_at(1750, alen) - 0.1875).abs() < 1e-6);
        // No fades: unity everywhere inside.
        let flat = Clip {
            fade_in: 0,
            fade_out: 0,
            ..cl
        };
        assert_eq!(flat.fade_at(1000, alen), 1.0);
        assert_eq!(flat.fade_at(1999, alen), 1.0);
    }

    #[test]
    fn v219_lane_pairs_span_order_and_guards() {
        // v219 (CLIP-XF): pair detection law. Two overlapping audio clips
        // in ONE lane pair with the EXACT shared data span and walk-order
        // (i < j); a non-overlapping third stays out.
        let alen = |id: u32| -> u64 { if id < 2 { 2000 } else { 0 } };
        let mut lane = Lane::default();
        lane.clips.push(Clip::new(0, 0)); // data [0,2000)
        lane.clips.push(Clip::new(1, 1000)); // data [1000,3000)
        lane.clips.push(Clip::new(1, 5000)); // data [5000,7000) — disjoint
        assert_eq!(
            lane_xf_pairs(&lane, &alen),
            vec![(0, 1, 1000, 2000)],
            "pair = walk order, strict data-span intersection, disjoint excluded"
        );
        // Touching placement (s == e) is NOT an overlap: adjacent clips
        // stay bit-identical plain playback (no crossfade of silence).
        let mut touch = Lane::default();
        touch.clips.push(Clip::new(0, 0));
        touch.clips.push(Clip::new(1, 2000));
        assert!(lane_xf_pairs(&touch, &alen).is_empty(), "adjacent placement never crossfades");
        // Dangling / MIDI-backed clips (alen == 0 on the AUDIO table) never
        // pair — the same guard the live window skip uses.
        let mut mid = Lane::default();
        mid.clips.push(Clip::new(0, 0));
        mid.clips.push(Clip::new(9, 500));
        assert_eq!(lane_xf_pairs(&mid, &alen), vec![]);
        // Fully trimmed clip (cut at/past the source end) has no data span:
        let mut stub = Lane::default();
        stub.clips.push(Clip::new(0, 0));
        stub.clips.push(Clip { cut: 2000, ..Clip::new(1, 500) });
        assert_eq!(lane_xf_pairs(&stub, &alen), vec![], "zero-data clip has no span to pair");
        // Triple overlap = three pairwise pairs (the product law for N-way
        // overlaps is documented at the mix site; detection stays pairwise).
        let mut tri = Lane::default();
        tri.clips.push(Clip::new(0, 0)); // [0,2000)
        tri.clips.push(Clip::new(1, 500)); // [500,2500)
        tri.clips.push(Clip::new(1, 1000)); // [1000,3000)
        assert_eq!(
            lane_xf_pairs(&tri, &alen),
            vec![(0, 1, 500, 2000), (0, 2, 1000, 2000), (1, 2, 1000, 2500)]
        );
    }

    #[test]
    fn v219_serial_pairs_lane_isolation_and_walk_parity() {
        // Serial keying counts EVERY clip in the walk `lanes × clips`
        // (MIDI/dangling consume a serial too — collect_clips walks the
        // same way, so entry serials match with no side channel), and
        // clips in DIFFERENT lanes never pair.
        let alen = |id: u32| -> u64 { if id < 4 { 1000 } else { 0 } };
        let mut arr = Arrangement::new();
        arr.insert(3, 0, Clip::new(0, 0)); // serial 0: [0,1000)
        arr.insert(3, 0, Clip::new(1, 500)); // serial 1: [500,1500)
        arr.insert(3, 1, Clip::new(2, 0)); // serial 2: same span as 0, OTHER lane
        arr.insert(3, 1, Clip::new(3, 500)); // serial 3
        assert_eq!(
            arr.track_xf_serial_pairs(3, &alen),
            vec![(0, 1, 500, 1000), (2, 3, 500, 1000)],
            "within-lane pairs only; serials count across lanes"
        );
        let mut b = Arrangement::new();
        b.insert(5, 0, Clip::new(9, 0)); // serial 0, alen 0 (MIDI/dangling)
        b.insert(5, 0, Clip::new(0, 100)); // serial 1: [100,1100)
        b.insert(5, 0, Clip::new(1, 500)); // serial 2: [500,1500)
        assert_eq!(
            b.track_xf_serial_pairs(5, &alen),
            vec![(1, 2, 500, 1100)],
            "serials survive a skipped MIDI row (1,2 not 0,1)"
        );
    }

    #[test]
    fn v229_dense_pair_table_twin() {
        // v229 (OPT-R2): the position-sorted sweep builder is
        // pair-for-pair AND ORDER-equal to the pinned per-track scan
        // across randomized content — dense and sparse lanes, child
        // lanes, MIDI/dangling serial holes, left trims past the
        // source, play_len padding, touching placements, and one
        // 300-clip dense lane (the drag-starvation fixture class).
        // Order equality matters: `collect_clips` keeps only the
        // first MAX_XF_R pairs per clip, in table order.
        let mut st = 0x5EED_2290_1201_1129u64;
        let mut rnd = move || {
            st ^= st << 13;
            st ^= st >> 7;
            st ^= st << 17;
            st
        };
        let lens: [u64; 6] = [0, 1, 300, 1000, 5000, 100_000];
        let alen = |id: u32| -> u64 { lens[(id as usize) % lens.len()] };
        for trial in 0..40u32 {
            let mut arr = Arrangement::new();
            let ntracks = 1 + (rnd() % 16) as usize;
            for t in 0..ntracks {
                for _ in 1..(rnd() % 3) {
                    arr.add_lane(t);
                }
                let nlane = arr.tracks[t].lanes.len();
                for lane in 0..nlane {
                    let nclips = if trial == 0 && t == 0 && lane == 0 {
                        300 // dense-lane class: 44k all-pair tests the old way
                    } else {
                        (rnd() % 14) as usize
                    };
                    for _ in 0..nclips {
                        let mut cl = Clip::new((rnd() % 8) as u32, rnd() % 6000);
                        if rnd() % 4 == 0 {
                            cl.cut = rnd() % 7000; // may zero the span
                        }
                        if rnd() % 5 == 0 {
                            cl.play_len = Some(rnd() % 8000);
                        }
                        arr.insert(t, lane, cl);
                    }
                }
            }
            let want: Vec<XfPair> = (0..MAX_LOOPS)
                .flat_map(|t| {
                    arr.track_xf_serial_pairs(t, &alen)
                        .into_iter()
                        .map(move |(a, b, s, e)| (t as u8, a, b, s, e))
                })
                .collect();
            let got = arr.xf_pair_table(&alen);
            assert_eq!(got, want, "trial {trial}: sweep diverged from the pinned scan");
            // Sanity: a table exists at all (the randomizer does place
            // overlaps — a silently-empty twin would prove nothing).
            if trial == 0 {
                assert!(got.len() > 50, "fixture lost its overlaps? {} pairs", got.len());
            }
        }
    }

    /// v345 (card t_096e194e) dead-pub-surface pin: `clips_of` stays
    /// private — one arrangement-query pin reads it; nothing in production
    /// does. Needles concat!-split (vacuity doctrine).
    #[test]
    fn v345_dead_surface_arrange() {
        let src = include_str!("arrange.rs");
        assert!(
            !src.contains(concat!("pub fn ", "clips_of(")),
            "clips_of must stay private (v345)"
        );
        assert!(src.contains(concat!("fn ", "clips_of(&self")));
    }
}
