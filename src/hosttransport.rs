//! v520 (card t_d2de8ad2): the engine transport as HOSTED plugins see it.
//!
//! Before v520 nothing pushed slooper's tempo / time signature / playing
//! state into a hosted plugin: VST2 `getTime` answered null, the VST3
//! runner kept `AudioConfig` 120 BPM 4/4, CLAP got `transport = NULL` — so
//! every tempo-synced LFO, delay and arpeggiator ran at 120 BPM whatever
//! the project said. [`HostTransport`] is the ONE plain-data snapshot every
//! backend renders from; `StageEntry::set_transport` hands it over once per
//! engine call and each backend advances it to the start of every internal
//! `VST_BLOCK` ([`HostTransport::at_rel`]).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Plugins are processed in fixed internal blocks of this many frames.
const BLOCK: i64 = crate::vsthost::VST_BLOCK as i64;

/// The engine transport snapshot. `pos_*` describe the FIRST sample of the
/// call it rides; see [`HostTransport::at_rel`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HostTransport {
    pub playing: bool,
    /// Tempo of the playing tempo-map section (BPM).
    pub bpm: f64,
    /// Time signature (`num` / `den`, den one of 1, 2, 4, 8, 16).
    pub num: u32,
    pub den: u32,
    pub sample_rate: f64,
    /// Timeline sample of the call's first input sample.
    pub pos_samples: i64,
    /// Continuous quarter-note position of that sample.
    pub pos_q: f64,
    /// Quarter-note position of the start of the current bar.
    pub bar_start_q: f64,
    /// 0-based bar counter (bar at timeline 0 = 0).
    pub bar_number: i32,
}

impl HostTransport {
    /// A transport every backend can use: finite positive tempo + rate and
    /// a legal signature. `set_transport` ignores anything else (the
    /// pre-first-block idle snapshot carries bpm 0).
    pub fn valid(&self) -> bool {
        self.bpm.is_finite()
            && self.bpm > 0.0
            && self.sample_rate.is_finite()
            && self.sample_rate > 0.0
            && self.num >= 1
            && matches!(self.den, 1 | 2 | 4 | 8 | 16)
            && self.pos_q.is_finite()
    }

    /// Pre-first-block placeholder (bpm 0 = [`Self::valid`] false, so it is
    /// never pushed into a plugin).
    pub fn idle() -> HostTransport {
        HostTransport {
            playing: false,
            bpm: 0.0,
            num: 4,
            den: 4,
            sample_rate: 0.0,
            pos_samples: 0,
            pos_q: 0.0,
            bar_start_q: 0.0,
            bar_number: 0,
        }
    }

    /// The LIVE block transport (`Proc::refresh_sync`): tempo / position
    /// from the scripted-FX snapshot `s` (so automation tempo rides along),
    /// the exact signature and bar edge from the tempo map when there is
    /// one (`metro_num`/4 otherwise — the legacy single-tempo law).
    pub fn live(
        s: &crate::fx::SyncInfoV1,
        map: Option<&crate::tempo::CompiledMap>,
        metro_num: u32,
    ) -> HostTransport {
        let mut t = Self::from_sync(s);
        match map {
            Some(m) if s.pos_samples >= 0 && m.len() > 1 => {
                let at = s.pos_samples as u64;
                let (num, den, _) = m.meter_of(m.section_at_sample(at));
                let bb = m.bar_beat(at);
                t.num = num.max(1);
                t.den = den;
                t.bar_number = bb.bar.min(i32::MAX as u32) as i32;
                t.bar_start_q = t.pos_q - (bb.beat as f64 + bb.frac) * 4.0 / den.max(1) as f64;
            }
            _ => {
                let num = metro_num.max(1);
                t.num = num;
                t.den = map.map_or(4, crate::tempo::CompiledMap::lone_den);
                let bar_q = num as f64 * 4.0 / t.den as f64;
                let bars = (t.pos_q / bar_q).floor();
                t.bar_start_q = bars * bar_q;
                t.bar_number = bars as i32;
            }
        }
        t
    }

    /// Bar length in quarter notes.
    pub fn bar_len_q(&self) -> f64 {
        self.num as f64 * 4.0 / self.den as f64
    }

    /// The transport `rel` samples after the call start (negative = the
    /// ring still carries earlier samples). A STOPPED transport is parked,
    /// so its position never advances; a playing one moves at this
    /// snapshot's tempo (a tempo-map boundary inside one call is resolved
    /// by the next call's push).
    pub fn at_rel(&self, rel: i64) -> HostTransport {
        let mut t = *self;
        if !self.playing || rel == 0 {
            return t;
        }
        t.pos_samples = self.pos_samples.saturating_add(rel);
        t.pos_q = self.pos_q + rel as f64 * self.bpm / (60.0 * self.sample_rate);
        let bar = self.bar_len_q();
        let adv = ((t.pos_q - self.bar_start_q) / bar).floor();
        if adv != 0.0 && adv.is_finite() {
            t.bar_start_q = self.bar_start_q + adv * bar;
            t.bar_number = self.bar_number.saturating_add(adv as i32);
        }
        t
    }

    /// Derive from a scripted-FX sync snapshot (what the offline passes
    /// carry). `SyncInfoV1` has no denominator, so the signature is
    /// recovered from the bar length in quarters (6/8 reads as 3/4 — same
    /// bar length, same tempo-sync behaviour). The live path builds the
    /// exact signature from the tempo map instead.
    pub fn from_sync(s: &crate::fx::SyncInfoV1) -> HostTransport {
        let bar_q = s.beats_per_bar.max(1.0);
        let (num, den) = [4u32, 8, 16]
            .iter()
            .find_map(|&d| {
                let n = bar_q * d as f64 / 4.0;
                ((n - n.round()).abs() < 1e-6 && n.round() >= 1.0).then(|| (n.round() as u32, d))
            })
            .unwrap_or((4, 4));
        let bars = (s.pos_beats / bar_q).floor();
        HostTransport {
            playing: s.playing != 0,
            bpm: s.bpm,
            num,
            den,
            sample_rate: s.sample_rate,
            pos_samples: s.pos_samples,
            pos_q: s.pos_beats,
            bar_start_q: bars * bar_q,
            bar_number: bars as i32,
        }
    }
}

// ------------------------------------------------------------------ VST2 ---

/// VST2 `audioMasterGetTime` source. The host callback runs on the plugin's
/// own thread inside `process`, behind the loader's `Mutex<StubHost>`, so
/// the snapshot rides plain atomics (never a second lock on the RT path).
/// `set` stays false until the engine pushes a transport — a plugin that
/// asks before that gets the historic "no time info" null.
#[derive(Default)]
pub(crate) struct V2Time {
    set: AtomicBool,
    bpm: AtomicU64,
    rate: AtomicU64,
    pos_q: AtomicU64,
    bar_q: AtomicU64,
    pos_samples: AtomicU64,
    sig: AtomicU64,
    playing: AtomicBool,
}

impl V2Time {
    pub(crate) fn store(&self, t: &HostTransport) {
        let r = Ordering::Relaxed;
        self.bpm.store(t.bpm.to_bits(), r);
        self.rate.store(t.sample_rate.to_bits(), r);
        self.pos_q.store(t.pos_q.to_bits(), r);
        self.bar_q.store(t.bar_start_q.to_bits(), r);
        self.pos_samples.store(t.pos_samples as u64, r);
        self.sig.store(t.num as u64 | ((t.den as u64) << 32), r);
        self.playing.store(t.playing, r);
        self.set.store(true, Ordering::Release);
    }

    /// The `VstTimeInfo` the plugin reads, or None before the first push.
    pub(crate) fn read(&self) -> Option<vst2::api::TimeInfo> {
        if !self.set.load(Ordering::Acquire) {
            return None;
        }
        let r = Ordering::Relaxed;
        let sig = self.sig.load(r);
        let t = HostTransport {
            playing: self.playing.load(r),
            bpm: f64::from_bits(self.bpm.load(r)),
            num: (sig & 0xFFFF_FFFF) as u32,
            den: (sig >> 32) as u32,
            sample_rate: f64::from_bits(self.rate.load(r)),
            pos_samples: self.pos_samples.load(r) as i64,
            pos_q: f64::from_bits(self.pos_q.load(r)),
            bar_start_q: f64::from_bits(self.bar_q.load(r)),
            bar_number: 0,
        };
        Some(v2_time_info(&t))
    }
}

/// Pure `HostTransport` -> VST2 `VstTimeInfo` mapping.
pub(crate) fn v2_time_info(t: &HostTransport) -> vst2::api::TimeInfo {
    use vst2::api::TimeInfoFlags as F;
    let mut flags = F::PPQ_POS_VALID | F::TEMPO_VALID | F::BARS_VALID | F::TIME_SIG_VALID;
    if t.playing {
        flags |= F::TRANSPORT_PLAYING;
    }
    vst2::api::TimeInfo {
        sample_pos: t.pos_samples as f64,
        sample_rate: t.sample_rate,
        ppq_pos: t.pos_q,
        tempo: t.bpm,
        bar_start_pos: t.bar_start_q,
        time_sig_numerator: t.num as i32,
        time_sig_denominator: t.den as i32,
        flags: flags.bits(),
        ..Default::default()
    }
}

// ------------------------------------------------------------------ VST3 ---

/// What the VST3 runner has been told so far (None = never). The runner's
/// own `ProcessContext` advances a playing transport by itself, so steady
/// playback pushes NOTHING — only a changed tempo / signature / playing
/// flag, or a position that no longer matches where the plugin's own clock
/// would be (seek, loop wrap, tempo-map boundary), costs a ring slot.
#[derive(Clone, Copy, Default)]
pub(crate) struct V3Sent {
    bpm: Option<f64>,
    sig: Option<(u32, u32)>,
    playing: Option<bool>,
    /// Where the plugin's own clock lands after the block just run.
    next: Option<(i64, f64)>,
}

impl V3Sent {
    /// Push what changed through `ctl`; a field whose push failed (ring
    /// full) stays stale so the NEXT block retries it.
    pub(crate) fn push(&mut self, ctl: &mut vst3_host::realtime::RtControl, t: &HostTransport) {
        if self.bpm != Some(t.bpm) && ctl.set_tempo(t.bpm) {
            self.bpm = Some(t.bpm);
        }
        if self.sig != Some((t.num, t.den)) && ctl.set_time_signature(t.num as i32, t.den as i32) {
            self.sig = Some((t.num, t.den));
        }
        if self.playing != Some(t.playing) && ctl.set_playing(t.playing) {
            self.playing = Some(t.playing);
        }
        let moved = match self.next {
            None => true,
            Some((ns, nq)) => ns != t.pos_samples || (nq - t.pos_q).abs() > 1e-4,
        };
        let in_sync = !moved
            || ctl.set_transport_position(vst3_host::plugin::TransportPosition {
                samples: t.pos_samples,
                quarter_notes: t.pos_q,
            });
        if in_sync {
            self.next = Some(if t.playing {
                (
                    t.pos_samples + BLOCK,
                    t.pos_q + BLOCK as f64 * t.bpm / (60.0 * t.sample_rate),
                )
            } else {
                (t.pos_samples, t.pos_q)
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tp(playing: bool) -> HostTransport {
        HostTransport {
            playing,
            bpm: 90.0,
            num: 3,
            den: 4,
            sample_rate: 48_000.0,
            pos_samples: 0,
            pos_q: 0.0,
            bar_start_q: 0.0,
            bar_number: 0,
        }
    }

    /// v520: the pure advance law — a playing transport moves at the
    /// pushed tempo and rolls the bar counter at the section's bar length;
    /// a stopped one is parked.
    #[test]
    fn v520_host_transport_advances_only_while_playing() {
        let t = tp(true);
        // 90 BPM @ 48k = 32000 samples / quarter; 4 quarters in = bar 1 (3/4).
        let a = t.at_rel(4 * 32_000);
        assert!((a.pos_q - 4.0).abs() < 1e-9, "pos_q {}", a.pos_q);
        assert_eq!(a.bar_number, 1);
        assert!((a.bar_start_q - 3.0).abs() < 1e-9);
        assert_eq!(a.pos_samples, 128_000);
        let s = tp(false).at_rel(4 * 32_000);
        assert_eq!((s.pos_samples, s.pos_q, s.bar_number), (0, 0.0, 0), "stopped = parked");
        assert!(t.valid());
        let mut bad = tp(true);
        bad.bpm = 0.0;
        assert!(!bad.valid(), "idle snapshot (bpm 0) is not pushed");
    }

    /// v520: the sync-snapshot bridge recovers the signature from the bar
    /// length and keeps tempo / position / playing.
    #[test]
    fn v520_from_sync_recovers_signature_and_tempo() {
        let s = crate::fx::SyncInfoV1::block_at(64_000, true, 90.0, 3.0, 48_000.0, 6.0);
        let h = HostTransport::from_sync(&s);
        assert_eq!((h.num, h.den, h.bpm), (3, 4, 90.0));
        assert!(h.playing);
        assert_eq!(h.bar_number, 2);
        assert!((h.bar_start_q - 6.0).abs() < 1e-9);
        let s8 = crate::fx::SyncInfoV1::block(0, false, 120.0, 3.5, 48_000.0);
        let h8 = HostTransport::from_sync(&s8);
        assert_eq!((h8.num, h8.den), (7, 8), "3.5 quarters = 7/8");
        assert!(!h8.playing);
    }

    /// v520: VST2 time-info mapping carries tempo, signature, ppq, playing.
    #[test]
    fn v520_v2_time_info_maps_transport() {
        use vst2::api::TimeInfoFlags as F;
        let ti = v2_time_info(&tp(true));
        let f = F::from_bits_truncate(ti.flags);
        assert!(f.contains(F::TEMPO_VALID | F::PPQ_POS_VALID | F::TIME_SIG_VALID | F::BARS_VALID));
        assert!(f.contains(F::TRANSPORT_PLAYING));
        assert_eq!((ti.tempo, ti.time_sig_numerator, ti.time_sig_denominator), (90.0, 3, 4));
        let st = v2_time_info(&tp(false));
        assert!(!F::from_bits_truncate(st.flags).contains(F::TRANSPORT_PLAYING));
        let cell = V2Time::default();
        assert!(cell.read().is_none(), "no push yet = historic null");
        cell.store(&tp(true));
        let back = cell.read().expect("after push");
        assert_eq!((back.tempo, back.time_sig_numerator), (90.0, 3));
    }
}
