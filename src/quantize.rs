//! Grid math and audio-editing helpers for the DAW workflow.
//!
//! The metronome (tempo, beats per measure, subdivision) defines the *one*
//! timeline grid every track shares: a beat is `60/bpm` seconds, a measure is
//! `metro_num` beats, and a grid line is `sub` evenly-spaced steps per beat
//! (1 = quarter note, 2 = eighth, 3 = triplet, 4 = sixteenth, ...). Two
//! independent grid levels use these helpers:
//!
//! - **Quantize** snaps a clip's *start position* to the nearest grid line at
//!   the chosen quantize subdivision (and records can snap automatically).
//! - **Snap** constrains where dragging or dropping a clip may place it, using
//!   the same subdivision list at its own level.
//!
//! Positions here are always *timeline samples* at the engine rate; nothing in
//! this module knows about JACK — it is pure math, unit-tested offline.

/// Samples per beat at `bpm` for an engine running at `sr`.
pub fn beat_samples(sr: u32, bpm: u32) -> f64 {
    60.0 * sr as f64 / bpm.max(1) as f64
}

/// v389 (custom snap fractions 1/4): a grid step may also be given as a
/// DENOMINATOR `n` = "1/n of a whole note" (4 beats of quarter notes), so
/// 1/16 = 4 steps per beat. The six built-in subdivisions map exactly:
/// steps-per-beat 1,2,3,4,6,8 = 1/4,1/8,1/12,1/16,1/24,1/32 (`n = 4*steps`).
pub const BEATS_PER_WHOLE: u32 = 4;
/// Largest accepted denominator (1/1024 of a whole note).
pub const MAX_DENOMINATOR: u32 = 1024;

/// Built-in steps-per-beat -> its whole-note denominator (`4 * steps`).
pub fn denom_of_steps(steps: u32) -> u32 {
    steps.max(1).saturating_mul(BEATS_PER_WHOLE)
}

/// v391 (custom snap fractions 2/4): the built-in steps-per-beat values —
/// the ONLY steps a saved selector may legally carry. `ui::SUBDIVISIONS`
/// must agree with this list (pinned); anything else stored in
/// `q_sub`/`snap_sub`/`auto_snap_sub` (hand-edited config) falls back at
/// resolve time ([`crate::config::resolve_snap_denom`]) — no consumer ever
/// sees a dangling selection.
pub const BUILTIN_STEPS: [u32; 6] = [1, 2, 3, 4, 6, 8];

/// v391: true when `steps` is one of the built-in rows.
pub fn is_builtin_steps(steps: u32) -> bool {
    BUILTIN_STEPS.contains(&steps)
}

/// Grid-unit length in samples for a `1/n` whole-note step. For the
/// built-ins (`n = 4 * steps`) this equals `beat / steps` bit-for-bit (`4x`
/// and `/4` are exact power-of-two scalings); `n = 0` is treated as 1.
pub fn unit_samples_denom(sr: u32, bpm: u32, n: u32) -> f64 {
    beat_samples(sr, bpm) * BEATS_PER_WHOLE as f64 / n.max(1) as f64
}

/// Piano-roll ticks of a `1/n` step at `ppq` ticks per beat, rounded to
/// the nearest tick and never below 1 (exact for the built-ins).
pub fn denom_ticks(ppq: u32, n: u32) -> u32 {
    let n = n.max(1) as u64;
    let whole = ppq as u64 * BEATS_PER_WHOLE as u64;
    (((whole + n / 2) / n).max(1)).min(u32::MAX as u64) as u32
}

/// v992 (card t_7d0940f3): the tick length of a `1/n` step as an EXACT
/// float — the grid-line pitch the roll's snap/draw path really uses
/// (`step_sec` seconds, converted through `tick_of`'s round). [`denom_ticks`]
/// rounds this to a whole tick for ADDITIVE consumers, which drifts off the
/// drawn lines for fractions that do not divide the whole note: 1/7's true
/// pitch is 1920/7 = 274.2857, seven additive 274-tick steps walk to 1918,
/// but the 7th grid line is round(7 * 1920/7) = 1920.
pub fn denom_step_f(ppq: u32, n: u32) -> f64 {
    ppq as f64 * BEATS_PER_WHOLE as f64 / n.max(1) as f64
}

/// v992: the tick position of grid line `k` — lines are `round(k * step_f)`,
/// the same set the roll's ruler paints and the drag snap lands on.
pub fn grid_line(k: i64, step_f: f64) -> i64 {
    (k as f64 * step_f).round() as i64
}

/// v992: the first grid LINE strictly past `start` in the nudge direction
/// (`dir > 0` = later, `dir < 0` = earlier). An off-grid start moves to the
/// adjacent line — no line is skipped and no additive rounding accumulates.
/// `step_f` must be positive; for `step_f >= 1` the strictly-next line is
/// within two estimates of `k0` (a rounded line wanders at most 1/2 tick
/// from `k * step_f`), so the search is a bounded window, never a loop.
pub fn step_to_grid_line(start: i64, step_f: f64, dir: i32) -> i64 {
    debug_assert!(step_f.is_finite() && step_f > 0.0);
    let k0 = if dir >= 0 {
        (start as f64 / step_f).floor() as i64
    } else {
        (start as f64 / step_f).ceil() as i64
    };
    let dir_sign = if dir >= 0 { 1i64 } else { -1i64 };
    for dk in 0..=2i64 {
        let line = grid_line(k0 + dir_sign * dk, step_f);
        if (dir >= 0 && line > start) || (dir < 0 && line < start) {
            return line;
        }
    }
    // Degenerate step_f (< 1): keep the search total and bounded.
    grid_line(k0 + dir_sign * 3, step_f)
}

/// Why a typed denominator was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DenomError {
    /// Nothing (or only whitespace) typed.
    Empty,
    /// Not a plain positive integer (letters, sign, decimal point, ...).
    NotANumber,
    /// Zero has no step.
    Zero,
    /// Beyond [`MAX_DENOMINATOR`] (or too big to even parse).
    TooLarge,
}

impl std::fmt::Display for DenomError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DenomError::Empty => write!(f, "type a whole number"),
            DenomError::NotANumber => write!(f, "digits only (1/N, N a whole number)"),
            DenomError::Zero => write!(f, "N must be at least 1"),
            DenomError::TooLarge => write!(f, "N is at most {MAX_DENOMINATOR}"),
        }
    }
}

/// Parse the denominator text field: digits only, `1..=MAX_DENOMINATOR`.
/// Pure and total — never panics. The sample-rate side of the rule (step
/// must be >= 1 sample) is [`denominator_fits`].
pub fn parse_denominator(text: &str) -> Result<u32, DenomError> {
    let t = text.trim();
    if t.is_empty() {
        return Err(DenomError::Empty);
    }
    if !t.bytes().all(|b| b.is_ascii_digit()) {
        return Err(DenomError::NotANumber);
    }
    match t.parse::<u32>() {
        Ok(0) => Err(DenomError::Zero),
        Ok(n) if n <= MAX_DENOMINATOR => Ok(n),
        // Err = u32 overflow of an all-digit string.
        _ => Err(DenomError::TooLarge),
    }
}

/// True when a `1/n` step is at least one sample long at `sr`/`bpm`.
pub fn denominator_fits(sr: u32, bpm: u32, n: u32) -> bool {
    unit_samples_denom(sr, bpm, n) >= 1.0
}

/// Snap a timeline position to the nearest multiple of `unit`.
/// Non-finite or non-positive units pass the position through unchanged.
pub fn snap_start(pos: u64, unit: f64) -> u64 {
    if !unit.is_finite() || unit <= 0.0 {
        return pos;
    }
    ((pos as f64 / unit).round() * unit).max(0.0) as u64
}

/// Round `pos` up to the next multiple of `bar` (project-length padding).
pub fn round_up_to(pos: u64, bar: u64) -> u64 {
    if bar == 0 {
        pos
    } else {
        pos.div_ceil(bar).saturating_mul(bar)
    }
}

/// Level floor of the silence detector, in dB (everything below is silence).
pub const TRIM_FLOOR_DB: f32 = -60.0;

/// dB -> linear amplitude.
pub(crate) fn db_to_amp(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// First and last non-silent sample window `[start, end)` over `thr`.
/// `None` when the buffer is pure silence.
pub(crate) fn trim_bounds(buf: &[f32], thr: f32) -> Option<(usize, usize)> {
    let mut start = None;
    let mut end = 0usize;
    for (i, &v) in buf.iter().enumerate() {
        if v.abs() >= thr {
            if start.is_none() {
                start = Some(i);
            }
            end = i + 1;
        }
    }
    start.map(|s| (s, end))
}

/// Clip the silence off the start and end of `buf`: the content between the
/// first and last sample over the [`TRIM_FLOOR_DB`] floor, with a ~5 ms edge
/// fade on both sides so the new boundaries can never click. `None` when the
/// input is pure silence (the caller keeps the original and says so).
pub fn trim_silence(buf: &[f32], sr: u32) -> Option<Vec<f32>> {
    let (s, e) = trim_bounds(buf, db_to_amp(TRIM_FLOOR_DB))?;
    let keep = e - s;
    let fade = ((sr as usize / 200).max(1)).min(keep / 2).max(1); // ~5 ms, never over half
    let mut out = buf[s..e].to_vec();
    for i in 0..fade.min(out.len()) {
        let w = i as f32 / fade as f32;
        out[i] *= w;
    }
    let n = out.len();
    for i in 0..fade.min(n) {
        let w = i as f32 / fade as f32;
        out[n - 1 - i] *= w;
    }
    Some(out)
}

/// Snap an asset's *content* to the quantize grid.
///
/// The leading silence is located, trimmed, and re-padded so the first
/// transient lands on the grid line the snap path uses — the line is `unit`
/// samples apart (a FRACTIONAL `unit` stays fractional, v1020: rounding it
/// to whole samples first walked every 1/N and every built-in at a non-round
/// BPM off the line `snap_start` snaps to), anchored at sample 0 = bar 1
/// beat 1 of the metronome grid, and the landing sample is the nearest one
/// to that line (≤ 0.5 samples off, like `snap_start`'s own grid); the total
/// length is then rounded up to a whole number of grid units so the clip ends
/// on a line too. Everything between stays bit-identical. `None` for pure
/// silence (the caller keeps the original and says so).
pub fn quantize_asset(buf: &[f32], sr: u32, unit: f64) -> Option<Vec<f32>> {
    let (s, e) = trim_bounds(buf, db_to_amp(TRIM_FLOOR_DB))?;
    // v1020: the f64 unit is the grid — keep it. (NaN -> 1.0 via max, as
    // before; sub-sample units clamp to 1, also as before.)
    let unit = unit.max(1.0);
    // Nearest grid line to the first transient (same law as `snap_start`,
    // rounded to the nearest sample instead of truncated).
    let new_start = ((s as f64 / unit).round() * unit).round() as usize;
    let content = e - s;
    // End on a grid line without cutting the tail: the smallest f64 line at
    // or past the content end, rounded to the nearest sample. The 1e-9
    // relative slack absorbs the division's ulp error so an end sitting
    // exactly ON a line stays on THAT line; the max() clamp keeps `len`
    // panic-proof (the copy below must never run short) for any input.
    let q = (new_start + content) as f64 / unit;
    let len = ((q - q * 1e-9).ceil() * unit).round() as usize;
    let len = len.max(new_start + content);
    let mut out = vec![0.0f32; len];
    out[new_start..new_start + content].copy_from_slice(&buf[s..e]);
    let _ = sr; // (kept for symmetry with trim_silence; grid is in samples)
    Some(out)
}

/// v201: the RECORD-time quantize law — same content re-grid as
/// [`quantize_asset`] (first transient to the nearest grid line), but the
/// take's TAIL IS NEVER TRIMMED: everything from the first transient to
/// the buffer's end — the live take's trailing silence included — is kept.
///
/// This exists so the committed clip honors what the live ghost painted:
/// the ghost previews the raw capture span (start = arm position, length
/// = captured frames), and a trailing-silence trim deletes seconds the
/// user just watched (the "committed clip is shorter than the preview"
/// report). The total is rounded UP to whole grid units, so both clip
/// edges agree with the ghost extent within one grid line — grow, never
/// silent-shrink. `None` for pure silence, like `quantize_asset`.
pub fn quantize_take(buf: &[f32], unit: f64) -> Option<Vec<f32>> {
    let (s, _e) = trim_bounds(buf, db_to_amp(TRIM_FLOOR_DB))?;
    // v1020: keep the FRACTIONAL unit (same law as quantize_asset).
    let unit = unit.max(1.0);
    // Same head law as quantize_asset: nearest grid line to the transient.
    let new_start = ((s as f64 / unit).round() * unit).round() as usize;
    let content = buf.len() - s; // the tail the user watched is content too
    // Same end law: f64 ceiling line, ulp slack, never-shrink clamp.
    let q = (new_start + content) as f64 / unit;
    let len = ((q - q * 1e-9).ceil() * unit).round() as usize;
    let len = len.max(new_start + content);
    let mut out = vec![0.0f32; len];
    out[new_start..new_start + content].copy_from_slice(&buf[s..]);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_math() {
        // 120 BPM @ 48 kHz: beat = 24000 samples; eighth = 12000.
        assert!((beat_samples(48_000, 120) - 24_000.0).abs() < 1e-9);
        assert!((unit_samples_denom(48_000, 120, 8) - 12_000.0).abs() < 1e-9);
        // Triplets divide evenly too.
        assert!((unit_samples_denom(48_000, 120, 12) * 3.0 - 24_000.0).abs() < 1e-9);
        // Guard against zero tempo / zero subdivision.
        assert!(beat_samples(48_000, 0).is_finite());
        assert!((unit_samples_denom(48_000, 120, denom_of_steps(0)) - 24_000.0).abs() < 1e-9);
    }

    #[test]
    fn v389_unit_samples_denom_matches_beat_math() {
        let (sr, bpm) = (48_000, 120);
        let beat = beat_samples(sr, bpm);
        for n in [5u32, 7, 16, 24] {
            assert_eq!(unit_samples_denom(sr, bpm, n), beat * 4.0 / n as f64, "1/{n}");
        }
        // Built-ins: table steps -> denominators, bit-identical units.
        for (steps, den) in [(1u32, 4u32), (2, 8), (3, 12), (4, 16), (6, 24), (8, 32)] {
            assert_eq!(denom_of_steps(steps), den);
            for (s, b) in [(48_000u32, 120u32), (44_100, 97), (96_000, 333), (22_050, 20)] {
                assert_eq!(
                    unit_samples_denom(s, b, den).to_bits(),
                    (beat_samples(s, b) / steps as f64).to_bits(),
                    "1/{den} @ {s}/{b}"
                );
            }
        }
        assert!(unit_samples_denom(48_000, 120, 0).is_finite());
    }

    #[test]
    fn v389_denom_ticks_exact_for_builtins_and_never_zero() {
        for (steps, den) in [(1u32, 4u32), (2, 8), (3, 12), (4, 16), (6, 24), (8, 32)] {
            assert_eq!(denom_ticks(480, den), 480 / steps, "1/{den}");
        }
        assert_eq!(denom_ticks(480, 7), 274); // 1920/7 = 274.28
        assert_eq!(denom_ticks(480, 5), 384);
        assert_eq!(denom_ticks(480, MAX_DENOMINATOR), 2); // 1.875 rounds up
        assert!(denom_ticks(480, 0) >= 1 && denom_ticks(1, u32::MAX) == 1);
    }

    #[test]
    fn v389_parse_denominator_total_and_strict() {
        assert_eq!(parse_denominator("16"), Ok(16));
        assert_eq!(parse_denominator("  7 "), Ok(7));
        assert_eq!(parse_denominator("007"), Ok(7));
        assert_eq!(parse_denominator("1"), Ok(1));
        assert_eq!(parse_denominator("1024"), Ok(1024));
        assert_eq!(parse_denominator(""), Err(DenomError::Empty));
        assert_eq!(parse_denominator("   "), Err(DenomError::Empty));
        assert_eq!(parse_denominator("0"), Err(DenomError::Zero));
        assert_eq!(parse_denominator("000"), Err(DenomError::Zero));
        for bad in ["abc", "-4", "+4", "2.5", "1/4", "4 4", "\u{663}", "1e3", "0x10"] {
            assert_eq!(parse_denominator(bad), Err(DenomError::NotANumber), "{bad:?}");
        }
        assert_eq!(parse_denominator("1025"), Err(DenomError::TooLarge));
        assert_eq!(parse_denominator("4294967296"), Err(DenomError::TooLarge));
        assert_eq!(
            parse_denominator("99999999999999999999999999"),
            Err(DenomError::TooLarge)
        );
        // Messages never empty (they feed the field's status text).
        for e in [DenomError::Empty, DenomError::NotANumber, DenomError::Zero, DenomError::TooLarge] {
            assert!(!e.to_string().is_empty());
        }
    }

    #[test]
    fn v389_denominator_fits_one_sample_rule() {
        assert!(denominator_fits(48_000, 120, MAX_DENOMINATOR));
        // 999 bpm @ 8 kHz: a 1/1024 note is 1.875 samples (fits); at 1 kHz it
        // is 0.23 samples, so only the coarser 1/16 still fits.
        assert!(denominator_fits(8_000, 999, MAX_DENOMINATOR)); // 1.875 samples
        assert!(!denominator_fits(1_000, 999, MAX_DENOMINATOR));
        assert!(denominator_fits(1_000, 999, 16));
    }

    #[test]
    fn snap_rounds_to_nearest_line() {
        let u = 12_000.0;
        assert_eq!(snap_start(0, u), 0);
        assert_eq!(snap_start(5_000, u), 0); // below half -> down
        assert_eq!(snap_start(6_000, u), 12_000); // half rounds up
        assert_eq!(snap_start(20_000, u), 24_000); // above half -> up
        assert_eq!(snap_start(36_001, u), 36_000);
        // Degenerate units pass through.
        assert_eq!(snap_start(123, 0.0), 123);
        assert_eq!(snap_start(123, f64::NAN), 123);
    }

    #[test]
    fn round_up_bars() {
        assert_eq!(round_up_to(0, 96_000), 0);
        assert_eq!(round_up_to(1, 96_000), 96_000);
        assert_eq!(round_up_to(96_000, 96_000), 96_000);
        assert_eq!(round_up_to(96_001, 96_000), 192_000);
        assert_eq!(round_up_to(42, 0), 42, "bar 0 passes through");
    }

    #[test]
    fn silence_trim_bounds() {
        let mut buf = vec![0.0f32; 1000];
        for v in buf.iter_mut().take(1000) {
            *v = 0.0;
        }
        assert_eq!(trim_bounds(&buf, 0.001), None, "pure silence");
        buf[200..500].fill(0.25);
        assert_eq!(trim_bounds(&buf, 0.001), Some((200, 500)));
    }

    #[test]
    fn silence_trim_cuts_edges_and_fades() {
        let sr = 48_000u32;
        let mut buf = vec![0.0f32; 48_000];
        for (i, v) in buf.iter_mut().enumerate().skip(9_600).take(38_400 - 9_600) {
            *v = ((i as f32) * 0.11).sin() * 0.5;
        }
        let out = trim_silence(&buf, sr).expect("content survives");
        // Content length ≈ the non-silent window; edges are faded to (near) zero.
        assert!(
            (out.len() as i64 - 28_800).abs() <= 8,
            "kept {} samples",
            out.len()
        );
        assert!(out[0].abs() < 1e-3, "head faded");
        assert!(out[out.len() - 1].abs() < 1e-3, "tail faded");
        // Pure silence yields None so the caller can keep the original.
        let silent = vec![0.0f32; 1000];
        assert!(trim_silence(&silent, sr).is_none());
    }

    /// v201: `quantize_take` head law — identical re-grid to
    /// `quantize_asset` (first transient to the nearest line), content
    /// between stays bit-identical, leading zeros replace the pre-roll.
    #[test]
    fn v201_quantize_take_head_regrids_like_asset() {
        let u = 100.0f64;
        let mut buf = vec![0.0f32; 1000];
        buf[340] = 0.5;
        for k in 1..600 {
            buf[340 + k] = 0.25;
        }
        let t = quantize_take(&buf, u).unwrap();
        // new_start = round(340/100)*100 = 300 (nearest line).
        assert_eq!(t[300], 0.5, "first transient lands on the grid line");
        assert!(t[..300].iter().all(|&v| v == 0.0), "pre-roll becomes zeros");
        let a = quantize_asset(&buf, 48_000, u).unwrap();
        assert_eq!(&t[..a.len()], &a[..], "same head law as quantize_asset");
    }

    /// v201: the tail law — everything to the buffer end survives; length
    /// grows to whole grid units, never shrinks below the capture minus
    /// one line; no transient-free buffer survives as `None`.
    #[test]
    fn v201_quantize_take_keeps_tail_grids_length() {
        let u = 100.0f64;
        let mut buf = vec![0.0f32; 1000];
        buf[340] = 0.5;
        buf[600] = 0.3;
        let t = quantize_take(&buf, u).unwrap();
        // content = 1000-340 = 660 kept; len = ceil(960/100)*100 = 1000.
        assert_eq!(t.len(), 1000);
        assert_eq!(t[560], 0.3, "last over-floor sample kept at its (shifted) slot");
        assert!(t[960..].iter().all(|&v| v == 0.0), "silent tail kept as zeros");
        // Rounding-up case: extend the buffer past a grid line at
        // new_start+content — the length GROWS to the next whole unit.
        buf.resize(1050, 0.0);
        let t2 = quantize_take(&buf, u).unwrap();
        assert_eq!(t2.len(), 1100, "length rounds UP to a whole unit — grow, never shrink");
        assert!(t2[959..1050].iter().all(|&v| v == 0.0), "the kept tail + pad stays silent");
        // Pure silence → None (caller keeps the original take).
        assert!(quantize_take(&vec![0.0f32; 500], u).is_none());
    }

    /// v345 (card t_096e194e) dead-pub-surface pin: `floor_start` is GONE —
    /// its doc claimed a snap-drag production use that never existed (prod
    /// snaps with snap_start + grab offset). Needles concat!-split
    /// (vacuity doctrine).
    #[test]
    fn v345_dead_surface_quantize() {
        let src = include_str!("quantize.rs");
        assert!(
            !src.contains(concat!("fn ", "floor_start(")),
            "floor_start retired (v345)"
        );
    }

    // ---- v401 (card t_e6b58301): docs/TEMPO-MAP-DESIGN.md stays true ----

    /// Parsed `file @@ needle @@ role` rows of the doc's § 13 anchors block.
    fn v401_anchor_rows() -> Vec<(String, String, String)> {
        let doc = include_str!("../docs/TEMPO-MAP-DESIGN.md");
        let body = doc
            .split("```anchors")
            .nth(1)
            .expect("§ 13 has an anchors block")
            .split("```")
            .next()
            .unwrap();
        body.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| {
                let p: Vec<&str> = l.split(" @@ ").collect();
                assert!(p.len() == 3, "malformed anchor row: {l}");
                (p[0].trim().to_string(), p[1].to_string(), p[2].to_string())
            })
            .collect()
    }

    /// Every anchor the design names still resolves in the tree (the
    /// migration cards retire anchors by editing § 13 in the same commit).
    /// Paths are built scan-form with single-component pushes (Windows
    /// mixed-separator law).
    #[test]
    fn v401_tempo_design_anchors_resolve() {
        let rows = v401_anchor_rows();
        assert!(rows.len() >= 60, "anchor table shrank: {}", rows.len());
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let mut missing = Vec::new();
        for (file, needle, _) in &rows {
            let mut p = root.clone();
            for comp in file.split('/') {
                p.push(comp);
            }
            let src = std::fs::read_to_string(&p).unwrap_or_default();
            if !src.contains(needle.as_str()) {
                missing.push(format!("{file} :: {needle}"));
            }
        }
        assert!(missing.is_empty(), "dangling anchors: {missing:#?}");
    }

    /// Every anchor id (A1..F8) is claimed by a migration card in § 10 or
    /// explicitly deferred there, and the demanded sections exist.
    #[test]
    fn v401_tempo_design_sections_and_ownership() {
        let doc = include_str!("../docs/TEMPO-MAP-DESIGN.md");
        for h in [
            "## 2. Data model",
            "## 3. The seam",
            "## 4. Call-site inventory",
            "## 5. Project JSON and back-compat",
            "## 6. PRESERVE RHYTHM vs PRESERVE TIME",
            "### 6.6 Per clip or project-wide? (READING CHECK",
            "## 7. Audio time-stretch need",
            "## 10. Series slicing",
            "## 12. Open questions",
        ] {
            assert!(doc.contains(h), "missing section: {h}");
        }
        let s10 = doc
            .split("## 10. Series slicing")
            .nth(1)
            .unwrap()
            .split("## 11.")
            .next()
            .unwrap();
        let unclaimed: Vec<String> = v401_anchor_rows()
            .iter()
            .filter_map(|(_, _, role)| role.split_whitespace().next().map(str::to_string))
            .filter(|id| {
                // whole-token match: `C1` must not be satisfied by `C10`.
                !s10.split(|c: char| !c.is_ascii_alphanumeric())
                    .any(|tok| tok == id)
            })
            .collect();
        assert!(unclaimed.is_empty(), "anchors no card owns: {unclaimed:?}");
    }

    /// The doc's numeric claim: the two legacy "samples per beat" formulas
    /// (`quantize::beat_samples` vs `Pattern::spb`) differ in the last ulp
    /// for 213 of 843 (sr, bpm) pairs, so the seam must keep BOTH.
    #[test]
    fn v401_tempo_design_two_spb_formulas_claim() {
        let (mut diff, mut total) = (0, 0);
        for sr in [44_100u32, 48_000, 96_000] {
            for bpm in 20u32..=300 {
                total += 1;
                let tick = 60.0 / bpm as f64 * sr as f64; // Pattern::spb's law
                if beat_samples(sr, bpm).to_bits() != tick.to_bits() {
                    diff += 1;
                }
            }
        }
        assert_eq!((diff, total), (213, 843), "update § 1.1 finding 2");
        let doc = include_str!("../docs/TEMPO-MAP-DESIGN.md");
        assert!(doc.contains("**213 of 843**"), "doc states the measured count");
    }

    /// v992 (card t_7d0940f3): the nudge grid-line walk never drifts —
    /// seven 1/7 steps land on the drawn lines and close the whole note
    /// (the old additive integer step walked to 1918, off every line).
    #[test]
    fn v992_grid_line_nudge_never_drifts_off_the_drawn_grid() {
        let step_f = denom_step_f(480, 7);
        assert!((step_f - 1920.0 / 7.0).abs() < 1e-9, "exact float pitch");
        let mut pos = 0i64;
        for k in 1..=7 {
            pos = step_to_grid_line(pos, step_f, 1);
            assert_eq!(pos, grid_line(k, step_f), "nudge {k} lands on line {k}");
        }
        assert_eq!(pos, 1920, "7 x 1/7 = a whole note, not 1918");
        for k in (0..7).rev() {
            pos = step_to_grid_line(pos, step_f, -1);
            assert_eq!(pos, grid_line(k, step_f), "back down to line {k}");
        }
        assert_eq!(pos, 0);
    }

    /// v992: off-grid starts heal to the ADJACENT line (no skipped line),
    /// built-ins stay exact, and left-of-zero targets stay negative (the
    /// caller clamps the group at tick 0).
    #[test]
    fn v992_grid_line_nudge_heals_off_grid_starts_without_skipping() {
        let step_f = denom_step_f(480, 7);
        // 480 sits between line 1 (274) and line 2 (549).
        assert_eq!(step_to_grid_line(480, step_f, 1), 549);
        assert_eq!(step_to_grid_line(480, step_f, -1), 274);
        // One tick past line 1: back nudges ONTO the line, right skips to 549.
        assert_eq!(step_to_grid_line(275, step_f, -1), 274);
        assert_eq!(step_to_grid_line(275, step_f, 1), 549);
        // Built-ins: integer line width, exact steps both ways.
        let s16 = denom_step_f(480, 16);
        assert_eq!(s16, 120.0);
        assert_eq!(step_to_grid_line(0, s16, 1), 120);
        assert_eq!(step_to_grid_line(120, s16, 1), 240);
        assert_eq!(step_to_grid_line(120, s16, -1), 0);
        // The smallest legal fraction (1/1024) still terminates the window.
        let smax = denom_step_f(480, 1024);
        assert!((smax - 1.875).abs() < 1e-9);
        assert_eq!(step_to_grid_line(0, smax, 1), 2); // round(1.875)
        assert_eq!(step_to_grid_line(10, smax, -1), 9); // round(5*1.875)=9
        // Left of zero: negative target (group clamp owns tick 0).
        assert_eq!(step_to_grid_line(0, step_f, -1), -274);
    }

    // ---- v1020 (card t_a5b3c280): the quantize re-grid keeps the FRACTIONAL
    // unit. The old law rounded the unit to whole samples first
    // (`unit.max(1.0).round() as usize`), so every fractional unit — all
    // custom 1/N (v389+), and most built-ins at a non-round BPM — drifted
    // off the grid line `snap_start` snaps to, the error growing with the
    // transient's distance from sample 0 (measured on the card: 20.9 samples
    // early @ 48k/120/1-7 s=1e6, 23.8 late @ 44.1k/97/1-12, 6.2 early @
    // 48k/133/1-24). The end padding drifted by the same accumulated amount.

    /// The exact f64 grid line `snap_start` snaps `pos` to — its internal
    /// law `((pos / unit).round() * unit)`, before the final integer cast.
    fn v1020_snap_line(pos: u64, unit: f64) -> f64 {
        (pos as f64 / unit).round() * unit
    }

    /// The PRE-v1020 head law: unit rounded to whole samples first. Kept as
    /// the pin's counterexample — the case set must stay one where the old
    /// law provably missed, or the pin could be weakened into vacuity.
    fn v1020_old_law_new_start(s: usize, unit: f64) -> usize {
        let u = unit.max(1.0).round() as usize;
        ((s as f64 / u as f64).round() as usize) * u
    }

    /// A take for the drift cases: `s` is the first over-floor sample
    /// (0.5), followed by 20_000 over-floor samples (0.25), so the trimmed
    /// content is exactly 20_001 samples for both re-grid laws.
    fn v1020_take_buf(s: usize) -> Vec<f32> {
        let mut buf = vec![0.0f32; s + 20_000];
        buf[s] = 0.5;
        for v in buf[s + 1..].iter_mut() {
            *v = 0.25;
        }
        buf
    }

    /// The smallest grid line at or past `end`, tolerating the on-grid fuzz
    /// of f64 division: when `end` sits exactly ON a line, a re-grid may
    /// legitimately land on either neighbour, so both are acceptable.
    fn v1020_ceil_line(end: usize, unit: f64) -> (f64, f64) {
        let k = (end as f64 / unit).ceil();
        (k as f64 * unit, (k - 1.0) * unit)
    }

    #[test]
    fn v1020_quantize_fractional_unit_lands_on_snap_start_line() {
        // The card's three measured drifts + the sketch's 1e5 case.
        let cases: [(u32, u32, u32, u64); 4] = [
            (48_000, 120, 7, 100_000),
            (48_000, 120, 7, 1_000_000),
            (44_100, 97, 12, 1_000_000),
            (48_000, 133, 24, 1_000_000),
        ];
        for (sr, bpm, n, s) in cases {
            let unit = unit_samples_denom(sr, bpm, n);
            assert!(
                unit.fract() > 0.0,
                "case {sr}/{bpm}/1-{n} must be fractional to be meaningful"
            );
            let line = v1020_snap_line(s, unit);
            // Counterexample: the old rounded-unit law missed THIS case by
            // more than half a sample (the pin reddens pre-fix by design).
            let old = v1020_old_law_new_start(s as usize, unit);
            assert!(
                (old as f64 - line).abs() > 0.5,
                "case {sr}/{bpm}/1-{n} s={s}: old law lands {old}, line {line} — case no longer proves the fix"
            );

            let buf = v1020_take_buf(s as usize);
            let content = 20_000usize; // 1 spike + 19_999 fillers over the floor

            // quantize_asset: head, end, never-shrink.
            let a = quantize_asset(&buf, sr, unit).expect("content survives");
            let ia = a.iter().position(|&v| v != 0.0).expect("transient present");
            let drift = (ia as f64 - line).abs();
            assert!(
                drift <= 0.5,
                "asset @ {sr}/{bpm}/1-{n} s={s}: transient at {ia}, snap line {line:.3}, drift {drift:.3} > 0.5"
            );
            let (hi, lo) = v1020_ceil_line(ia + content, unit);
            let len = a.len();
            assert!(len >= ia + content, "asset len {len} < content end — tail cut");
            assert!(
                (len as f64 - hi).abs() <= 0.5 || (len as f64 - lo).abs() <= 0.5,
                "asset @ {sr}/{bpm}/1-{n} s={s}: len {len} off the end grid line {hi:.3}/{lo:.3}"
            );

            // quantize_take: same head law, tail kept to the buffer end.
            let t = quantize_take(&buf, unit).expect("take survives");
            let it = t.iter().position(|&v| v != 0.0).expect("transient present");
            assert_eq!(it, ia, "take head must equal the asset head");
            let content_take = buf.len() - s as usize;
            let (hi2, lo2) = v1020_ceil_line(it + content_take, unit);
            let lent = t.len();
            assert!(
                lent >= it + content_take,
                "take len {lent} < content end — the watched tail was cut"
            );
            assert!(
                (lent as f64 - hi2).abs() <= 0.5 || (lent as f64 - lo2).abs() <= 0.5,
                "take @ {sr}/{bpm}/1-{n} s={s}: len {lent} off the end grid line {hi2:.3}/{lo2:.3}"
            );
            assert_eq!(
                t[it + content_take - 1], 0.25,
                "take tail: last over-floor sample kept at its slot"
            );
        }
    }

    #[test]
    fn v1020_quantize_integer_units_bit_identical() {
        // Where the old whole-sample law was already exact — the built-in
        // denominators @ 48k/120 (1/4..1/32), the card's 1/5 @ 120 (19200),
        // v201's u=100, degenerate 1..3 — the f64 rewrite must be
        // BYTE-identical. The reference below is the old integer law.
        fn old_law(buf: &[f32], unit: f64, take: bool) -> Vec<f32> {
            let (s, e) = trim_bounds(buf, db_to_amp(TRIM_FLOOR_DB)).expect("content");
            let u = unit.max(1.0).round() as usize;
            let new_start = ((s as f64 / u as f64).round() as usize) * u;
            let content = if take { buf.len() - s } else { e - s };
            let len = (new_start + content).div_ceil(u) * u;
            let mut out = vec![0.0f32; len];
            let src = if take { &buf[s..] } else { &buf[s..e] };
            out[new_start..new_start + content].copy_from_slice(src);
            out
        }
        let units = [
            24_000.0, // 1/4  @ 48k/120
            19_200.0, // 1/5  @ 48k/120 (card's second round case)
            12_000.0, // 1/8  @ 48k/120
            8_000.0,  // 1/12 @ 48k/120
            6_000.0,  // 1/16 @ 48k/120
            4_000.0,  // 1/24 @ 48k/120
            3_000.0,  // 1/32 @ 48k/120
            100.0,    // v201 fixture
            3.0,
            2.0,
            1.0, // degenerate small units
        ];
        let spots = [0usize, 1, 49, 50, 99, 100, 150, 2_999, 3_000, 12_001, 119_999];
        for u in units {
            for spot in spots {
                let mut buf = vec![0.0f32; spot + 5_000];
                buf[spot] = 0.5;
                for v in buf[spot + 1..].iter_mut() {
                    *v = 0.25;
                }
                let a = quantize_asset(&buf, 48_000, u).expect("content");
                assert_eq!(a, old_law(&buf, u, false), "asset u={u} spot={spot}");
                let t = quantize_take(&buf, u).expect("take");
                assert_eq!(t, old_law(&buf, u, true), "take u={u} spot={spot}");
            }
        }
    }
}
