//! v422 (card t_efcbb651, docs/TEMPO-MAP-DESIGN.md D3-D5, § 8): the METRONOME
//! CLICK GRID over the tempo map — the one pure seam the RT click loop (and
//! the count-in card after it) asks "which click is this sample in, and what
//! tone is it?".
//!
//! Click identity is a monotone `i64` key. Legacy / single-section: the key
//! IS today's grid index (`floor(p / sub_len)`), so the audible result is
//! byte-for-byte the pre-map metronome. Multi-section map: key =
//! `section << 32 | j` where `j` counts clicks from the section's downbeat
//! (integer start sample), so clicks restart at every section boundary, the
//! bar restarts there too (accent = first beat of the section's bar), and a
//! click whose first audible sample would land on/after the boundary is
//! swallowed by the next section's downbeat click.
//!
//! RT-safe: `Copy`, no allocation, one binary search over <= 64 sections.

use super::CompiledMap;

/// Pure click-grid description (cheap to rebuild every audio block).
#[derive(Clone, Copy)]
pub struct MetroGrid<'a> {
    /// `Some` only for a multi-section map compiled at the engine rate.
    map: Option<&'a CompiledMap>,
    sr: u32,
    /// Legacy: the effective BPM. Multi: a tempo-automation override of the
    /// playing section's BPM (`None` = the section's own).
    bpm: Option<u32>,
    /// Legacy clicks-per-beat and beats-per-bar (the engine atomics).
    sub: u32,
    num: u32,
    /// v1380: quarters per legacy beat (`4/den` of a lone section).
    beat_q: f64,
}

/// v439 (card t_7474aac2): the COUNT-IN lead-in grid — `bars` bars of
/// beat-spaced clicks laid on the tempo/meter of the section the take starts
/// in. Pure + `Copy` like [`MetroGrid`]; the RT count-in state machine asks it
/// "which lead-in click is this sample in, and what tone is it?". Click `j`
/// (0-based, `bars * num` of them) first sounds at sample `ceil(j * beat)` of
/// the lead-in; the downbeat the take starts on is `len_samples()` (one
/// click past the last).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LeadIn {
    beat: f64,
    num: u32,
    bars: u32,
}

impl LeadIn {
    /// Inert placeholder (0 bars) - what an idle RT holds.
    pub const fn none() -> Self {
        LeadIn { beat: 1.0, num: 1, bars: 0 }
    }

    /// Clicks in the lead-in (beats per bar x bars).
    pub fn clicks(&self) -> u32 {
        self.num * self.bars
    }

    /// Lead-in length in samples (== the sample the take's downbeat sits on).
    pub fn len_samples(&self) -> u64 {
        (self.clicks() as f64 * self.beat).ceil() as u64
    }

    /// Key (0-based click index) of the click covering lead-in offset `off`;
    /// `-1` before the first click (negative offset = pre-roll). The key
    /// rises past the last emitted one exactly on `ceil(j * beat)`.
    pub fn key_at(&self, off: i64) -> i64 {
        if off < 0 {
            return -1;
        }
        let mut k = (off as f64 / self.beat) as i64;
        // Division rounding can land one click early/late — pin to the
        // exact `ceil(j * beat)` law.
        while ((k + 1) as f64 * self.beat).ceil() <= off as f64 {
            k += 1;
        }
        while k > 0 && (k as f64 * self.beat).ceil() > off as f64 {
            k -= 1;
        }
        k.min(self.clicks() as i64 - 1)
    }

    /// Tone of click `key`: bar downbeat (0) or beat (1) — no subdivisions in
    /// a count-in.
    pub fn tone(&self, key: i64) -> u8 {
        if key.rem_euclid(self.num.max(1) as i64) == 0 {
            0
        } else {
            1
        }
    }
}

/// The next click at or after a position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Click {
    /// Monotone grid key (see module docs).
    pub key: i64,
    /// First audible timeline sample of the click.
    pub sample: u64,
    /// 0 = bar downbeat, 1 = beat, 2 = subdivision.
    pub tone: u8,
}

impl<'a> MetroGrid<'a> {
    /// Legacy grid: ONE tempo, `bpm`/`sub`/`num` straight from the engine
    /// atomics (what `Cmd::SetMetro` and the tempo curve write).
    pub fn legacy(sr: u32, bpm: u32, sub: u32, num: u32) -> Self {
        MetroGrid {
            map: None,
            sr,
            bpm: Some(bpm.clamp(20, 300)),
            sub: sub.clamp(1, 16),
            num: num.clamp(1, 16),
            beat_q: 1.0,
        }
    }

    /// Grid for the published map. No map, a one-section map, or one
    /// compiled for another sample rate degrade to [`Self::legacy`] with the
    /// atomics; a multi-section map takes sub/num/bpm per section.
    /// `auto_bpm` is the tempo-automation override (design Q6: it only
    /// substitutes the playing section's click spacing).
    pub fn new(
        map: Option<&'a CompiledMap>,
        sr: u32,
        atomic_bpm: u32,
        auto_bpm: Option<u32>,
        sub: u32,
        num: u32,
    ) -> Self {
        match map {
            Some(m) if m.len() > 1 && m.sample_rate() == sr => MetroGrid {
                map: Some(m),
                sr,
                bpm: auto_bpm.map(|b| b.clamp(20, 300)),
                sub: 1,
                num: 1,
                beat_q: 1.0,
            },
            _ => MetroGrid {
                beat_q: 4.0 / map.map_or(4, CompiledMap::lone_den) as f64,
                ..Self::legacy(sr, auto_bpm.unwrap_or(atomic_bpm), sub, num)
            },
        }
    }

    /// True when clicks follow a multi-section map.
    pub fn follows_map(&self) -> bool {
        self.map.is_some()
    }

    /// Samples between clicks of section `k` (map mode). The no-override
    /// expression is the section's `beat_samples * beat_q / sub`, which for
    /// a 4/4-style section equals the legacy `beat / sub`.
    fn sub_len_of(&self, m: &CompiledMap, k: usize) -> f64 {
        let c = &m.secs[k];
        let spq = match self.bpm {
            Some(b) => 60.0 * self.sr as f64 / b.max(1) as f64,
            None => c.spq_grid,
        };
        spq * c.beat_q / c.sub.max(1) as f64
    }

    /// Legacy spacing, kept as the verbatim pre-map expression.
    fn legacy_sub_len(&self) -> f64 {
        (60.0 * self.sr as f64 / self.bpm.unwrap_or(120).max(1) as f64) / self.sub as f64
            * self.beat_q
    }

    /// Grid key of the click that covers timeline position `p` (the latest
    /// click whose first sample is `<= p`). Click `key > last emitted key`
    /// fires exactly once, as `p` advances.
    pub fn key_at(&self, p: f64) -> i64 {
        match self.map {
            None => (p / self.legacy_sub_len()) as i64,
            Some(m) => {
                let k = m.section_at_sample(p.max(0.0) as u64);
                let off = (p - m.secs[k].start_s as f64).max(0.0);
                ((k as i64) << 32) | ((off / self.sub_len_of(m, k)) as i64 & 0xFFFF_FFFF)
            }
        }
    }

    /// Tone of click `key` (0 downbeat, 1 beat, 2 subdivision).
    pub fn tone(&self, key: i64) -> u8 {
        let (sub, num, j) = match self.map {
            None => (self.sub as i64, self.num as i64, key),
            Some(m) => {
                let k = ((key >> 32) as usize).min(m.secs.len() - 1);
                let c = &m.secs[k];
                (c.sub.max(1) as i64, c.num.max(1) as i64, key & 0xFFFF_FFFF)
            }
        };
        let beat = (j / sub) % num;
        if j % sub == 0 {
            if beat == 0 {
                0
            } else {
                1
            }
        } else {
            2
        }
    }

    /// The first click whose first audible sample is at or after `p`
    /// (design name `next_click_at_or_after`). Across a section end that is the
    /// next section's downbeat. The count-in card reuses this to lay its
    /// lead-in grid.
    pub(crate) fn next_click(&self, p: f64) -> Click {
        match self.map {
            None => {
                let sl = self.legacy_sub_len();
                let key = (p / sl).ceil() as i64;
                Click { key, sample: (key as f64 * sl).ceil().max(0.0) as u64, tone: self.tone(key) }
            }
            Some(m) => {
                let k = m.section_at_sample(p.max(0.0) as u64);
                let c = &m.secs[k];
                let sl = self.sub_len_of(m, k);
                let off = (p - c.start_s as f64).max(0.0);
                let j = (off / sl).ceil() as i64;
                let s = (c.start_s as f64 + j as f64 * sl).ceil();
                match m.secs.get(k + 1) {
                    Some(n) if s >= n.start_s as f64 => {
                        let key = (k as i64 + 1) << 32;
                        Click { key, sample: n.start_s, tone: self.tone(key) }
                    }
                    _ => {
                        let key = ((k as i64) << 32) | j;
                        Click { key, sample: s as u64, tone: self.tone(key) }
                    }
                }
            }
        }
    }

    /// v439: the lead-in for a take starting at `p`, built straight from the
    /// published map + engine atomics (the one constructor the RT count-in
    /// start needs; no tempo-automation override applies at a transport edge).
    pub fn lead_in_for(
        map: Option<&'a CompiledMap>,
        sr: u32,
        atomic_bpm: u32,
        sub: u32,
        num: u32,
        p: u64,
        bars: u32,
    ) -> LeadIn {
        Self::new(map, sr, atomic_bpm, None, sub, num).lead_in(p, bars)
    }

    /// v439: the count-in lead-in for a take starting at timeline sample
    /// `p` — `bars` bars of beat clicks on the playing section's tempo and
    /// meter (legacy: the engine atomics; map: section k at `p`; a tempo
    /// automation override substitutes the spacing like the live click).
    pub(crate) fn lead_in(&self, p: u64, bars: u32) -> LeadIn {
        let (beat, num) = match self.map {
            None => (
                60.0 * self.sr as f64 / self.bpm.unwrap_or(120).max(1) as f64 * self.beat_q,
                self.num,
            ),
            Some(m) => {
                let k = m.section_at_sample(p);
                let c = &m.secs[k];
                let spq = match self.bpm {
                    Some(b) => 60.0 * self.sr as f64 / b.max(1) as f64,
                    None => c.spq_grid,
                };
                (spq * c.beat_q, c.num.max(1))
            }
        };
        LeadIn { beat: beat.max(1.0), num: num.max(1), bars }
    }

    /// Anchor for (re)starting at `p` — the key one click BEHIND the next
    /// click at/after `p`, so the very first block fires the click sitting on
    /// the playhead and nothing before it (transport start, backward seek,
    /// loop wrap).
    pub fn anchor_before(&self, p: f64) -> i64 {
        self.next_click(p).key - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tempo::TempoMap;

    const SR: u32 = 48_000;

    /// Reference click list straight from the model's section data (an
    /// INDEPENDENT derivation: per section, `ceil(start + j * 60*sr/bpm *
    /// beat_q / sub)` while that stays before the section end), plus tones.
    fn expected(map: &TempoMap, c: &CompiledMap, until: u64) -> Vec<(u64, u8)> {
        let mut out = Vec::new();
        for (k, s) in map.sections().iter().enumerate() {
            let (start, end) = c.section_bounds(k);
            let beat = 60.0 * SR as f64 / s.bpm as f64 * (4.0 / s.den as f64);
            let sl = beat / s.sub as f64;
            let mut j = 0u64;
            loop {
                let at = (start as f64 + j as f64 * sl).ceil() as u64;
                if end.is_some_and(|e| at >= e) || at >= until {
                    break;
                }
                let b = (j / s.sub as u64) % s.num as u64;
                let tone = if j.is_multiple_of(s.sub as u64) {
                    if b == 0 {
                        0
                    } else {
                        1
                    }
                } else {
                    2
                };
                out.push((at, tone));
                j += 1;
            }
        }
        out
    }

    /// Offline click scan exactly as the RT loop runs it: one sample at a
    /// time, fire when the key rises past the last emitted one.
    fn scan(g: &MetroGrid, from: u64, until: u64) -> Vec<(u64, u8)> {
        let mut idx = g.anchor_before(from as f64);
        let mut out = Vec::new();
        for p in from..until {
            let key = g.key_at(p as f64);
            if key > idx {
                idx = key;
                out.push((p, g.tone(key)));
            }
        }
        out
    }

    fn two() -> TempoMap {
        // 4/4 @ 120 x2 bars | 3/4 @ 90 onward; 2 clicks per beat.
        let mut m = TempoMap::single(120, 4, 2);
        let b = m.insert(2).unwrap();
        m.set(b, 90, 3, 4, 2).unwrap();
        m
    }

    #[test]
    fn v422_metro_clicks_follow_tempo_and_meter_change() {
        let tm = two();
        let c = tm.compile(SR);
        let g = MetroGrid::new(Some(&c), SR, 120, None, 2, 4);
        assert!(g.follows_map());
        let until = c.bar_edge(1, 3) + 10; // 3 bars of the 3/4 section
        let want = expected(&tm, &c, until);
        let got = scan(&g, 0, until);
        assert_eq!(got, want, "click positions + tones == model grid");
        // Shape check against the model's bar edges: accents (tone 0) sit on
        // bar edges (within the rounding the integer-bar law allows), 4/4
        // bars hold 8 clicks, 3/4 bars 6.
        let acc: Vec<u64> = got.iter().filter(|x| x.1 == 0).map(|x| x.0).collect();
        assert_eq!(acc.len(), 2 + 3 + 1, "bars 0,1 then 3 bars of 3/4 (bar edge at end excluded)");
        for (i, a) in acc.iter().take(2).enumerate() {
            assert!(a.abs_diff(c.bar_edge(0, i as u64)) <= 1);
        }
        for (i, a) in acc.iter().skip(2).take(3).enumerate() {
            assert!(a.abs_diff(c.bar_edge(1, i as u64)) <= 1);
        }
        let first3: Vec<u8> = got.iter().skip(16).take(6).map(|x| x.1).collect();
        assert_eq!(first3, vec![0, 2, 1, 2, 1, 2], "3/4 bar: accent then beats/subs");
        assert_eq!(got[16].0, c.section_bounds(1).0, "downbeat click ON the boundary");
    }

    #[test]
    fn v422_metro_seek_anchor_and_next_click() {
        let tm = two();
        let c = tm.compile(SR);
        let g = MetroGrid::new(Some(&c), SR, 120, None, 2, 4);
        let all = expected(&tm, &c, c.section_bounds(1).0 + 200_000);
        // Starting anywhere re-fires exactly the clicks at/after the start.
        for &from in &[0u64, 1, 12_000, 47_999, c.section_bounds(1).0 - 3, c.section_bounds(1).0, c.section_bounds(1).0 + 7] {
            let until = c.section_bounds(1).0 + 150_000;
            let got = scan(&g, from, until);
            let want: Vec<_> = all.iter().copied().filter(|x| x.0 >= from && x.0 < until).collect();
            assert_eq!(got, want, "from {from}");
            let n = g.next_click(from as f64);
            assert_eq!(Some(&(n.sample, n.tone)), want.first(), "next_click from {from}");
        }
        // A click swallowed by the boundary: last click of section 0 is
        // followed directly by the new downbeat.
        let b = c.section_bounds(1).0;
        let n = g.next_click((b - 1) as f64 + 0.25);
        assert_eq!((n.sample, n.tone), (b, 0));
        // two() lays a section-0 click EXACTLY on the boundary: it must be
        // owned by the new section (key = section 1, click 0), not section 0.
        let n = g.next_click(b as f64 - 0.5);
        assert_eq!((n.key, n.sample), (1i64 << 32, b), "boundary click belongs to the new section");
    }

    #[test]
    fn v422_metro_single_section_is_legacy_bit_identical() {
        for &(bpm, sub, num) in &[(120u32, 1u32, 4u32), (97, 3, 7), (20, 16, 1), (300, 2, 16)] {
            let single = TempoMap::single(bpm, num, sub).compile(SR);
            let none = MetroGrid::new(None, SR, bpm, None, sub, num);
            let one = MetroGrid::new(Some(&single), SR, bpm, None, sub, num);
            assert!(!none.follows_map() && !one.follows_map());
            let sl = (60.0 * SR as f64 / bpm as f64) / sub as f64;
            for &p in &[0.0f64, 0.4, 1.0, 999.5, 123_456.75, 5_000_000.0] {
                let legacy = (p / sl) as i64;
                assert_eq!(none.key_at(p), legacy);
                assert_eq!(one.key_at(p), legacy);
                assert_eq!(one.anchor_before(p), (p / sl).ceil() as i64 - 1);
                let beat = (legacy / sub as i64) % num as i64;
                let k = legacy % sub as i64;
                let tone = if k == 0 { if beat == 0 { 0 } else { 1 } } else { 2 };
                assert_eq!(none.tone(legacy), tone);
            }
        }
        // The tempo-automation override replaces the atomic exactly like
        // the pre-map `auto.tempo.or(atomic)`.
        let a = MetroGrid::new(None, SR, 120, Some(90), 2, 4);
        let b = MetroGrid::legacy(SR, 90, 2, 4);
        assert_eq!(a.key_at(70_000.0), b.key_at(70_000.0));
    }

    #[test]
    fn v422_metro_auto_tempo_overrides_playing_section_spacing_only() {
        let tm = two();
        let c = tm.compile(SR);
        let g = MetroGrid::new(Some(&c), SR, 120, Some(60), 2, 4);
        let got = scan(&g, 0, c.section_bounds(1).0);
        // 60 bpm: one click every 0.5 s = 24000 samples, still restarting
        // at the (unchanged) boundary.
        assert_eq!(got[1].0, 24_000);
        assert_eq!(g.next_click(c.section_bounds(1).0 as f64).sample, c.section_bounds(1).0);
    }

    #[test]
    fn v422_metro_den8_pulses_every_eighth() {
        // 6/8 @ 120 quarter-bpm: beat = eighth = 0.5 quarter.
        let mut tm = TempoMap::single(120, 4, 1);
        let b = tm.insert(1).unwrap();
        tm.set(b, 120, 6, 8, 1).unwrap();
        let c = tm.compile(SR);
        let g = MetroGrid::new(Some(&c), SR, 120, None, 1, 4);
        let want = expected(&tm, &c, c.bar_edge(1, 2));
        assert_eq!(scan(&g, 0, c.bar_edge(1, 2)), want);
        let s1 = c.section_bounds(1).0;
        let n = g.next_click(s1 as f64 + 1.0);
        assert_eq!(n.sample, s1 + 12_000, "eighth at 120 bpm = 12000 samples");
    }

    /// Active (non-comment) source lines of the engine file.
    fn engine_active() -> String {
        include_str!("../audio/mod.rs")
            .lines()
            .filter(|l| {
                let t = l.trim_start();
                !t.starts_with("//")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The RT click loop asks the grid seam for the anchor, key and tone;
    /// the legacy `sub_len` / idx-modulo maths is gone from it.
    #[test]
    fn v422_metro_rt_loop_uses_the_grid_seam() {
        let src = engine_active();
        for needle in [
            concat!("metro_grid", ".key_at(p)"),
            concat!("metro_grid", ".tone(idx)"),
            concat!("self.metro_idx = metro_grid", ".anchor_before(self.pos as f64)"),
            concat!("self.metro_idx = metro_grid", ".anchor_before(pos_now as f64)"),
            concat!("MetroGrid", "::new("),
        ] {
            assert_eq!(src.matches(needle).count(), 1, "unique active call site: {needle}");
        }
        assert!(!src.contains(concat!("let sub_", "len =")), "legacy sub_len maths retired");
    }

    /// Publishing a map reaches the engine (the RT swaps it on `tempo_gen`).
    #[test]
    fn v422_metro_engine_publishes_the_map() {
        let e = crate::audio::Engine::new();
        assert!(e.tempo_map().is_none());
        let g0 = e.tempo_gen();
        let c = std::sync::Arc::new(two().compile(SR));
        e.set_tempo_map(Some(c.clone()));
        assert_eq!(e.tempo_gen(), g0 + 1);
        assert_eq!(e.tempo_map().as_deref(), Some(&*c));
    }
}
