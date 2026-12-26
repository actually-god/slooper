//! Audio engine + manager-thread core for slooper (DAW engine).
//!
//! Backend-neutral since WINDOWS-PORT W5: the OS device shims live in
//! `audio/jack.rs` (Linux, primary) and `audio/wasapi.rs` (Windows);
//! the block-level contract they implement is in `src/backend.rs`, the
//! manager-level one on [`manager_loop`] / [`ManagerBackend`].
//! Everything below — `Cmd`/`Evt`, `Backend`, `Engine`,
//! `Proc::process_block` — is shared by both.
//!
//! A dedicated non-realtime "audio manager" thread owns the `jack::Client`.
//! The GUI talks to it over an mpsc command channel and receives state
//! updates (port lists, MIDI events, finished takes, status) on a second
//! channel.
//!
//! Port layout: the client registers a fixed pool of input/output slots
//! (`in0..`, `out0..`) plus a MIDI input once at startup, and stays
//! activated for its whole lifetime. Applying a selection only connects /
//! disconnects external ports to/from the pool — it never deactivates the
//! client. (Deactivating is unsafe here: the jack crate's `deactivate` only
//! clears the thread-init/process callbacks, leaving notification callbacks
//! registered against handler memory that is then freed — a use-after-free
//! on PipeWire-JACK.) The realtime process handler reads two atomic
//! "connected" masks and mixes only enabled slots, so no locking or stale
//! port state ever enters the audio path.
//!
//! Playback model: ONE global transport clock drives the whole project. The
//! musical content is an [`Arrangement`] (tracks → lanes → clips) plus an
//! asset table, both shared as immutable Arc snapshots the GUI swaps in with
//! [`Cmd::SetProject`]; the realtime path walks the timeline and sums every
//! clip the playhead crosses. There are no per-track clocks and no overdub —
//! recording captures raw input into a take buffer and hands the finished
//! take back to the GUI (as an asset + clip placement) when stopped.

use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;

// OS backends (WINDOWS-PORT W5): WASAPI compiles only on Windows. W12f:
// the jack shim compiles on BOTH — Windows may drive it natively (jack-sys
// dlopens libjack at RUNTIME, so a jack-less Windows never loads it; the
// choice happens in `run_backend`, Linux behavior is byte-identical).
// `pub` so Settings ▸ AUDIO BACKEND can ask `jack::dll::found()`.
pub mod jack;
/// v186 (MIX-RT-1): pure track-routing graph core (docs/MIXER-ROUTING.md).
pub mod routing;
/// v1670: notes one track's plugin generates, played by another track.
pub mod note_route;
#[cfg(windows)]
mod wasapi;
// W12a: pure lost-stream recovery tables (pinned on every OS). WASAPI
// reads the WASAPI half; since v118 the JACK backend reads the JACK half
// on Linux, so the module itself compiles everywhere (the OS-only items
// carry their own cfg inside).
mod rt_recovery;
mod synth_output;

use crate::arrange::Arrangement;

/// Fixed pool of mix slots; `Apply` maps the selected ports onto slots 0..n-1.
pub const MAX_SLOTS: usize = 16;

/// 1/sqrt(2) — the equal-power centre gain and the mono-downmix scale.
const F1S2: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// Equal-power pan gains `(left, right)` for a position in [0, 1]
/// (0 = hard left, 0.5 = centre, 1 = hard right). At centre both are
/// 1/sqrt(2), so the mono downmix `(l + r)/sqrt(2)` of a centred source
/// is exactly the source — a single (or L+R-routed) output reproduces the
/// old mono mix unchanged at the default pan.
pub fn pan_gains(p: f32) -> (f32, f32) {
    let th = p.clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2;
    (th.cos(), th.sin())
}

/// Audition voice list: (voice id, asset id, samples). Starts are additive,
/// so the list is the whole audition state the RT thread mixes.
pub type PreviewVoices = Arc<Vec<(u64, u32, Arc<[f32]>)>>;

/// Number of simultaneous tracks.
/// Track capacity (v0.10: 16 → 128). Fixed-size RT arrays scale with this;
/// the per-sample mix path iterates a compact ACTIVE-track list so an empty
/// 128-track project costs the same CPU as a 16-track one did before.
pub const MAX_LOOPS: usize = 128;

/// v117 (t_7609b30f): structural bound of sidechain edges one block can
/// carry — the send matrix lets every track tap every track
/// (MAX_LOOPS targets x MAX_LOOPS sources). NOT a truncation cap: the
/// RT edge table is sized to EXACTLY this, so no append can ever be
/// refused. (The pre-v117 table was fixed at 256 and silently DROPPED
/// every edge past it — un-counted, un-noticed, while 16k are legal.)
pub const MAX_SC_EDGES: usize = MAX_LOOPS * MAX_LOOPS;

/// Preview voice id for auditions that belong to no rack asset (piano-roll
/// note taps, edit echoes). Stopping by this id never touches asset previews.
pub const PREVIEW_TRANSIENT: u32 = u32::MAX;
/// Per-track recording capacity: ~60 s @ 48 kHz (~30 s @ 96 kHz).
pub const LOOP_CAP: u32 = 2_880_000;

/// v456: the ONLY bound on playhead placement — a numeric sanity ceiling,
/// NOT a project-relative cap (the old v35 `proj_len + SEEK_SLACK` clamp is
/// gone: the playhead may be parked anywhere, empty project included).
/// 2^40 samples ≈ 265 days @ 48 kHz — far beyond any session, yet small
/// enough that every `pos + block` / `pos + slack` sum stays far from u64
/// overflow and the f64 pos→pixel/seconds math stays exact.
pub const SEEK_MAX: u64 = 1 << 40;

// Per-track recording states (AtomicU8 in the engine).
pub const TR_IDLE: u8 = 0;
pub const TR_REC: u8 = 1;

/// MIDI value at which the per-track gain slider sits at unity (0 dB): below
/// it cuts toward -inf, above it boosts toward [`GAIN_MAX_DB`].
pub const GAIN_UNITY_MIDI: u8 = 80;
/// Maximum boost of the per-track gain slider (MIDI 127), in dB.
pub const GAIN_MAX_DB: f32 = 12.0;
/// Linear amplitude of [`GAIN_MAX_DB`] (10^(12/20)).
const GAIN_MAX_LIN: f32 = 1.584_893_2;

/// Seek sentinel in the engine's seek slot: "no seek pending".
pub const NO_SEEK: u64 = u64::MAX;

/// Per-track gain trim: MIDI 0..=127 → linear amplitude (0 = silence / -inf,
/// [`GAIN_UNITY_MIDI`] = unity / 0 dB, 127 = +12 dB).
#[inline]
pub fn gain_amp(v: u8) -> f32 {
    if v <= GAIN_UNITY_MIDI {
        v as f32 / GAIN_UNITY_MIDI as f32
    } else {
        1.0 + (v - GAIN_UNITY_MIDI) as f32 / (127 - GAIN_UNITY_MIDI) as f32 * (GAIN_MAX_LIN - 1.0)
    }
}

/// A remote audio port the user can select (full name is `client:port`).
#[derive(Clone, Debug, PartialEq)]
pub struct PortInfo {
    pub name: String,
    pub client: String,
}

/// One slot of a track's chain: either a scripted effect or a hosted VST
/// plugin. Both kinds live in the *same* ordered chain, so a plugin can sit
/// anywhere in the effects order (the classic mixer-slot model).
#[derive(Clone)]
pub enum FxKind {
    /// Bundled/JS-compiled effect script.
    Scripted {
        inst: Arc<crate::fx::Instance>,
        desc: crate::fx::EffectDesc,
    },
    /// In-process hosted plugin (VST2/VST3/CLAP), loaded by `vsthost`
    /// (CLAP's backend is `claphost`, delivered behind the same
    /// `StageEntry` surface).
    Vst(Arc<dyn crate::vsthost::StageEntry>),
}

/// A chain slot; see [`FxKind`].
#[derive(Clone)]
pub struct FxSlot {
    pub kind: FxKind,
    /// v80 (TS-005): per-slot MUTE. A bypassed slot stays INSTALLED
    /// (its instance/bridge keeps state and its editor still opens) but
    /// the RT and offline passes skip it, so audio passes through —
    /// the same semantic the RT already applies to a dead/parked plugin.
    /// It rides the whole-chain republish like every other slot edit.
    pub bypass: bool,
    /// v189 (MIX-SC-1): per-consumer sidechain source mask — bit k set
    /// means "track k keys THIS slot" (independent of mixer routing,
    /// docs/MIXER-ROUTING.md § 9). 0 = NO per-slot feed: the slot consumes
    /// the track-level sidechain row exactly like pre-v189 (bit-exact).
    /// Non-zero = EXCLUSIVE: the track-level send mask contributes nothing
    /// to this slot. The tap law (post sender gain/pan, mute/fader-proof),
    /// the v97 receive level and the v99 send gain/pan apply to a slot row
    /// exactly like the track row (docs/SIDECHAIN.md § per-consumer).
    /// Rides the whole-chain republish like `bypass`; persisted as
    /// `sc_srcs` on the chain row. The self bit is cleared by every setter.
    pub sc_srcs: u128,
}

impl FxSlot {
    pub fn scripted(inst: Arc<crate::fx::Instance>, desc: crate::fx::EffectDesc) -> Self {
        Self {
            kind: FxKind::Scripted { inst, desc },
            bypass: false,
            sc_srcs: 0,
        }
    }
    pub fn vst(entry: Arc<dyn crate::vsthost::StageEntry>) -> Self {
        Self {
            kind: FxKind::Vst(entry),
            bypass: false,
            sc_srcs: 0,
        }
    }
    /// v80: builder for a slot born muted (chain rebuild from rows).
    pub fn with_bypass(mut self, bypass: bool) -> Self {
        self.bypass = bypass;
        self
    }
    /// v189: builder carrying a per-consumer sidechain source mask
    /// (chain rebuild from rows; the App seam owns normalization).
    pub fn with_sc_srcs(mut self, sc_srcs: u128) -> Self {
        self.sc_srcs = sc_srcs;
        self
    }
    pub fn is_vst(&self) -> bool {
        matches!(self.kind, FxKind::Vst(_))
    }
    /// Chain-list label (window titles, chips).
    pub fn label(&self) -> String {
        match &self.kind {
            FxKind::Scripted { desc, .. } => desc.name.clone(),
            FxKind::Vst(e) => e.name().to_string(),
        }
    }
}

/// A track's live effect chain (GUI order = audio order). Replaced whole
/// when the GUI edits it; the RT thread only reads slots, and slider moves
/// ride on the instance's atomics — no chain rebuild, no locks per sample.
#[derive(Clone, Default)]
pub struct TrackFx {
    pub slots: Arc<Vec<FxSlot>>,
}

impl TrackFx {
    pub fn slots(&self) -> &[FxSlot] {
        &self.slots
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// v710 (card t_473f1089): total REPORTED plugin latency of this chain
    /// in samples — every non-bypassed hosted-plugin slot's
    /// `StageEntry::latency_samples` summed (scripts report 0; a bypassed
    /// slot is skipped exactly as the passes skip it; a dead plugin is a
    /// dry passthrough and adds none).
    pub fn latency_samples(&self) -> u64 {
        self.slots
            .iter()
            .filter(|s| !s.bypass)
            .map(|s| match &s.kind {
                FxKind::Vst(e) if !e.is_dead() => e.latency_samples() as u64,
                _ => 0,
            })
            .sum()
    }

    /// True when any slot hosts a plugin: the track's chain must run
    /// block-wise (plugins consume whole buffers), not per sample.
    pub fn has_vst(&self) -> bool {
        self.slots.iter().any(|s| s.is_vst())
    }
}

/// A track's sound source for MIDI clips. Hosted plugins are first-class
/// synthesizers (VSTi), not just effects, so the synth table holds both
/// kinds; every consumer (RT render, offline render, sliders, panic) goes
/// through this enum.
pub enum SynthHandle {
    Script(Arc<crate::synth::Instance>),
    Vst(Arc<dyn crate::vsthost::StageEntry>),
}

impl SynthHandle {
    /// v42: true when the hosted plugin behind this handle threw a C++
    /// exception (dead bridge) and is parked/bypassed.
    pub fn is_dead(&self) -> bool {
        match self {
            SynthHandle::Vst(e) => e.is_dead(),
            SynthHandle::Script(_) => false,
        }
    }
    /// Silence every ringing voice (transport seek/stop).
    pub fn all_off(&self) {
        match self {
            SynthHandle::Script(i) => i.all_off(),
            // A plugin's already-produced samples live in its staging
            // ring: drop them FIRST, then stop the notes — the all-notes-
            // off messages ride in `pending_midi`, and flushing after
            // would drop them too, leaving plugin voices ringing forever.
            SynthHandle::Vst(e) => {
                e.flush();
                e.all_notes_off();
            }
        }
    }
}

/// Raw MIDI message copied out of the realtime thread.
#[derive(Debug)]
pub struct RawMidiMsg {
    pub bytes: Vec<u8>,
}

/// The realtime mirror of "this message is CONTROL TRAFFIC": every bound
/// action binding (Settings ▸ MIDI) and every project value binding. The
/// rule the MIDI recorder has always used — bound messages drive the app,
/// they are never recorded — now also gates the LIVE synth feed (v32):
/// a bound NOTE/CC fires its binding but does not make noise.
///
/// Encodings (kept tiny so the RT thread scans them cache-cheaply):
/// * `exact` — one bound switch: (type 0=NOTE 1=CC 2=PC, channel, d1).
/// * `axes`  — one continuous (knob) binding: it owns the WHOLE type +
///   channel axis, exactly like the binding matcher, so a controller whose
///   CC numbers drift mid-sweep still owns its messages.
#[derive(Clone, Default, Debug)]
pub struct BoundSet {
    pub exact: Vec<u32>,
    pub axes: Vec<u16>,
}

/// Pack an exact binding identity: `(ty << 16) | (ch << 8) | d1`.
pub fn bind_key(ty: u8, ch: u8, d1: u8) -> u32 {
    ((ty as u32) << 16) | ((ch as u32) << 8) | d1 as u32
}

/// Pack an axis identity: `(ty << 8) | ch`.
pub fn axis_key(ty: u8, ch: u8) -> u16 {
    ((ty as u16) << 8) | ch as u16
}

impl BoundSet {
    /// True when a LIVE message is claimed by a binding. `kind` uses the
    /// pattern-event encoding (0 note-off, 1 CC, 2 chan-press, 3 note-on).
    /// NOTE-OFF is never claimed: its note-on went through the same
    /// decision, and dropping the matching key-up is the classic stuck-note
    /// generator when a binding changes while a key is held.
    pub fn claims(&self, kind: u8, ch: u8, d1: u8) -> bool {
        match kind {
            3 => self.exact.contains(&bind_key(0, ch, d1)) || self.axes.contains(&axis_key(0, ch)),
            1 => self.exact.contains(&bind_key(1, ch, d1)) || self.axes.contains(&axis_key(1, ch)),
            _ => false,
        }
    }
}

/// Parse the LIVE-feed subset of a channel voice message into the pattern
/// event encoding (0 note-off, 1 CC, 2 chan-press, 3 note-on) as
/// `(kind, ch, d1, d2)`. Program change, pitch bend, poly aftertouch and
/// system messages return `None` — the synth event vocabulary has no kind
/// for them (v100/card t_52aa65b1: pitch bend reaches ABI v2 scripts via
/// `Instance::bend`; per-note aftertouch still has no callback).
/// Allocation-free: safe on the realtime thread.
pub fn live_event_kind(bytes: &[u8]) -> Option<(u8, u8, u8, u8)> {
    let b0 = *bytes.first()?;
    // Channel-voice status bytes only (0x80..0xF0); drop system messages
    // (0xF0..=0xFF) and non-status bytes (<0x80, invalid without running
    // status, which JACK's reader already resolves).
    if !(0x80..0xF0).contains(&b0) {
        return None;
    }
    let ch = b0 & 0x0F;
    match b0 >> 4 {
        0x9 => {
            let n = *bytes.get(1)?;
            let v = bytes.get(2).copied().unwrap_or(0);
            if v == 0 {
                Some((0, ch, n, 0))
            } else {
                Some((3, ch, n, v))
            }
        }
        0x8 => Some((0, ch, *bytes.get(1)?, 0)),
        0xB => Some((1, ch, *bytes.get(1)?, *bytes.get(2)?)),
        0xD => Some((2, ch, 0, *bytes.get(1)?)),
        // v42/MPE: per-note aftertouch and (per-channel) pitch bend. The
        // MPE engine toggle gates these two at the port; classic setups
        // never see them, expressive controllers always send them.
        0xA => Some((4, ch, *bytes.get(1)?, *bytes.get(2)?)),
        0xE => Some((5, ch, *bytes.get(1)?, *bytes.get(2)?)),
        _ => None,
    }
}

/// One staged live MIDI message: `(offset, kind, ch, d1, d2, tracks)`, where
/// bit t of `tracks` means track t's instrument plays it.
type LiveEv = (usize, u8, u8, u8, u8, u128);

/// v1313: the tracks each held key, pedal and wheel was delivered to, so its
/// release reaches the SAME instruments after the selection or the MIDI arming
/// has changed (a note-off sent elsewhere is a hung note).
struct LiveRoutes {
    /// Tracks holding each `[channel][note]`.
    key: [[u128; 128]; 16],
    /// Tracks each `[channel]` control was moved away from rest on: sustain,
    /// sostenuto, pitch wheel, channel pressure.
    ctl: [[u128; 4]; 16],
    dirty: bool,
}

impl LiveRoutes {
    fn new() -> Box<Self> {
        Box::new(Self {
            key: [[0; 128]; 16],
            ctl: [[0; 4]; 16],
            dirty: false,
        })
    }

    fn clear(&mut self) {
        if self.dirty {
            self.key = [[0; 128]; 16];
            self.ctl = [[0; 4]; 16];
            self.dirty = false;
        }
    }

    /// The tracks one message plays. `now` is the current live target set
    /// (selected + MIDI-rec armed); `held` counts the keys down per track.
    fn route(
        &mut self,
        (kind, ch, d1, d2): (u8, u8, u8, u8),
        now: u128,
        held: &mut [i32; MAX_LOOPS],
    ) -> u128 {
        let (c, n) = (usize::from(ch & 0x0F), usize::from(d1 & 0x7F));
        self.dirty = true;
        let (slot, engaged) = match kind {
            3 => {
                let mut new = now & !self.key[c][n];
                while new != 0 {
                    held[new.trailing_zeros() as usize] += 1;
                    new &= new - 1;
                }
                self.key[c][n] |= now;
                return now;
            }
            0 => {
                let down = core::mem::take(&mut self.key[c][n]);
                let mut m = down;
                while m != 0 {
                    let t = m.trailing_zeros() as usize;
                    held[t] = (held[t] - 1).max(0);
                    m &= m - 1;
                }
                return if down == 0 { now } else { down };
            }
            // Poly aftertouch belongs to the key it presses.
            4 => {
                let down = self.key[c][n];
                return if down == 0 { now } else { down };
            }
            1 if d1 == 64 => (0, d2 >= 64),
            1 if d1 == 66 => (1, d2 >= 64),
            5 => (2, (d1, d2) != (0, 64)),
            2 => (3, d2 > 0),
            _ => return now,
        };
        if engaged {
            self.ctl[c][slot] |= now;
            now
        } else {
            now | core::mem::take(&mut self.ctl[c][slot])
        }
    }
}

/// A selected output port paired with its stereo routing: bit 0 = left
/// bus, bit 1 = right bus (3 = mono downmix, the default).
pub type OutSel = (String, u8);

/// Immutable asset snapshot: sample buffers indexed by asset id, swapped in
/// as one Arc whenever the rack changes. Clip lengths are the asset lengths.
pub type AssetTable = Vec<Arc<[f32]>>;

/// v219 (CLIP-XF): one track's clip-overlap crossfade setting, published
/// by the GUI (the arrangement never carries it). `id` is the `xfcurve`
/// transport id (0..=5 built-ins, 255 = Custom node curve); `nodes` is
/// the RESOLVED node table for id 255 (the GUI resolves the named preset
/// at publish — a dangling name publishes empty, and the § 4 degradation
/// law evaluates linear, never a panic, never silence). The DEFAULT is
/// id 1 = `Sine` = equal power: same-lane clip overlaps crossfade out of
/// the box (card t_9fa8e8ad AC1).
#[derive(Clone)]
pub struct ClipXfCfg {
    pub id: u8,
    pub nodes: Arc<[crate::xfcurve::XfNode]>,
}

impl Default for ClipXfCfg {
    fn default() -> Self {
        Self { id: crate::xfcurve::XfCurve::Sine.id(), nodes: Arc::new([]) }
    }
}

/// One MIDI-ish event as the RT queues and audition voices carry it:
/// `(sample_offset, status_hi, channel, note, velocity)`.
pub type MidiEv = (u64, u8, u8, u8, u8);

/// Commands from the GUI to the audio manager thread.
/// Scratchpad for one control-rate automation pass (v0.11 R5). `None`
/// means "no clip sounds on this track for this target" — the manual
/// control keeps its value. Plugin-parameter targets do not appear here:
/// they are written straight onto the live instances.
#[derive(Clone, Copy)]
pub struct AutoOut {
    vol: [Option<f32>; MAX_LOOPS],
    gain: [Option<f32>; MAX_LOOPS],
    pan: [Option<f32>; MAX_LOOPS],
    muted: [bool; MAX_LOOPS],
    master_vol: Option<f32>,
    tempo: Option<u32>,
}

impl AutoOut {
    fn new() -> AutoOut {
        AutoOut {
            vol: core::array::from_fn(|_| None),
            gain: core::array::from_fn(|_| None),
            pan: core::array::from_fn(|_| None),
            muted: [false; MAX_LOOPS],
            master_vol: None,
            tempo: None,
        }
    }
}

impl Default for AutoOut {
    fn default() -> AutoOut {
        AutoOut::new()
    }
}

pub enum Cmd {
    /// Re-enumerate remote audio ports and send them back.
    Refresh,
    /// v298 (IGRAPH-1): the inter-instance routing-graph window opened
    /// (true) or closed (false). While open, the JACK manager reads the
    /// graph at most once per second and pushes [`Evt::Graph`]
    /// (docs/INTER-INSTANCE.md § 8); closed = zero graph reads (Law 8.1).
    SetGraphWatch(bool),
    /// v298: read the graph NOW (the window's Refresh button). No-op
    /// while the window is closed.
    GraphRead,
    /// Connect the selected external ports to mix slots 0..n-1 (disconnecting
    /// whatever was there before). Empty lists stop all audio; MIDI monitoring
    /// keeps running. Selections beyond `MAX_SLOTS` are ignored (with an error).
    /// Each output carries its stereo routing as bits: 1 = left bus,
    /// 2 = right bus, 3 = mono downmix `(L + R)/sqrt2` (the default, and the
    /// bit-exact old mono behaviour for centred mixes). A port routed to both
    /// gets the downmix, never two conflicting writes.
    Apply {
        ins: Vec<String>,
        outs: Vec<OutSel>,
    },
    /// Start/stop a raw input capture on track `i`. Stopping sends the take
    /// back as [`Evt::Take`] (armed at the playhead position it started in);
    /// the GUI turns it into an asset + clip. Takes never touch the engine's
    /// playback state.
    ToggleRecord {
        i: usize,
    },
    /// v1305: start or stop takes on several tracks at once. SET semantics:
    /// a stop never re-arms a take that already ended on its own (a preview
    /// take ends with the transport), and all stopped takes end on the same
    /// block.
    SetRecord {
        tracks: Vec<usize>,
        on: bool,
    },
    /// Set / toggle a track's play/stop: while the transport runs, a *stopped*
    /// track contributes nothing (its clips stay on the timeline untouched).
    SetTrackOn {
        i: usize,
        on: bool,
    },
    ToggleTrackOn {
        i: usize,
    },
    /// v215: set / toggle a track's SOLO. Additive multi-solo: while any
    /// track is soloed, only soloed tracks reach the master mix; solo
    /// never gates the sidechain tap, the chain drive or recording.
    SetTrackSolo {
        i: usize,
        on: bool,
    },
    ToggleTrackSolo {
        i: usize,
    },
    /// Start the global transport from the current playhead position.
    PlayAll,
    /// Stop the global transport; the playhead holds its position.
    StopAll,
    /// Move the playhead (samples). Scrubbing sends these continuously.
    Seek {
        pos: u64,
    },
    /// Timeline loop toggle: wrap the playhead at the loop region's end vs.
    /// roll on past the project end until STOP (v474).
    SetLoop(bool),
    /// The active loop region in samples: wrap from `start` to `end`. The
    /// GUI computes `end` from the loop mode (area handles, current-longest
    /// track content, or whole-song end) on every edit; `end = 0` means
    /// Master switch for live input monitoring (Settings checkbox, default
    /// on). Off mutes the live pass-through of the selected track's chain
    /// only — levels, recording, playback and the meter keep working.
    SetMonitor(bool),
    /// "wrap at the project end". Only consulted while [`Cmd::SetLoop`] is
    /// on — with the loop off the transport rolls on past the project end
    /// until STOP (v474).
    SetLoopRegion {
        start: u64,
        end: u64,
    },
    /// Replace the engine's project snapshot (assets + arrangement + total
    /// length). The RT handler picks the new Arcs up on the next cycle.
    SetProject {
        assets: Arc<AssetTable>,
        arr: Arc<Arrangement>,
        len: u64,
    },
    /// Replace the MIDI pattern table (indexed in parallel with `assets`).
    SetMidiAssets(Arc<Vec<Option<Arc<crate::midipat::Pattern>>>>),
    /// v0.11 R5: automation asset table (parallel to assets).
    SetAutoAssets(Arc<Vec<Option<Arc<crate::automation::Automation>>>>),
    /// Bind/unbind one track's synthesizer (scripted synth or VSTi).
    SetTrackSynth {
        i: usize,
        synth: Option<Arc<SynthHandle>>,
    },
    /// Set the fallback synth (bundled piano) used by tracks with no
    /// explicit binding.
    SetDefaultSynth(Option<Arc<SynthHandle>>),
    /// Write a track's rendered contribution (all its lanes, engine-rate
    /// mixdown of the current project) to `path` in format `fmt`. Runs on
    /// the manager thread; a Notice/Error event reports the outcome.
    ExportTrack {
        i: usize,
        path: std::path::PathBuf,
        fmt: crate::audio_io::ExportFormat,
    },
    /// Render and write the whole project (every sounding track, all lanes,
    /// mixer trims, pans and effects) to `path`.
    ExportProject {
        path: std::path::PathBuf,
        fmt: crate::audio_io::ExportFormat,
    },
    /// Render and write ONLY the listed clips — `(track, lane, clip index)`
    /// into the current arrangement snapshot — time-aligned so the first
    /// clip starts at sample 0. Selected tracks need not be sounding.
    ExportSelection {
        path: std::path::PathBuf,
        fmt: crate::audio_io::ExportFormat,
        items: Vec<(usize, usize, usize)>,
    },
    /// The GUI replaced track `i`'s effect chain (order = audio order). The
    /// slots hold refcounted effect instances created on the GUI thread; the
    /// audio thread picks the new table up on the next cycle without locking.
    SetTrackEffects {
        i: usize,
        chain: TrackFx,
    },
    /// v272 (card t_caf1b643): the GUI replaced the MASTER channel's
    /// effect chain (docs/MIXER-ROUTING.md § 13). Same lifecycle law as
    /// `SetTrackEffects`: slots hold refcounted instances created on the
    /// GUI thread; the audio thread picks the new table up on the next
    /// cycle. `set_master_fx` bumps the engine's shared `fx_gen`, so the
    /// RT refresh guard picks up the master table together with the
    /// track table.
    SetMasterEffects {
        chain: TrackFx,
    },
    /// Select track `i` (0-based) ALONE. Input monitoring follows the
    /// selection: each member's gain, volume, effect chain and pan shape
    /// the live pass-through. The GUI publishes a multi-selection through
    /// [`Engine::set_selection`].
    SetSelected(usize),
    /// Latency compensation: every fresh take discards its first `ms`
    /// milliseconds of input, trimming the silence gap between pressing the
    /// record button and that button click reaching the mic. Monitoring and
    /// the output mix are never delayed. Clamped to 0..=1000 ms.
    SetLatency {
        ms: f32,
    },
    /// Metronome: on/off, tempo in BPM, click subdivision in clicks per beat
    /// (1 = quarter, 2 = eighth, 3 = triplet, 4 = sixteenth, ...), and beats
    /// per measure (the time-signature numerator; beat 1 of every measure
    /// gets the downbeat tone). Three distinct tones: downbeat, quarter note
    /// and subdivision. Clicks land on the *project timeline grid*: while the
    /// transport runs they tick at the transport tempo, and scrubbing the
    /// playhead ticks the grid under it. With the transport stopped the
    /// click free-runs from the playhead position — it never drives the
    /// playhead itself. Never recorded into a take.
    SetMetro {
        on: bool,
        bpm: u32,
        sub: u32,
        num: u32,
    },
    /// Audition a sample at the master output (asset-preview click). The
    /// buffer plays once from its start through the output mix only (never
    /// recorded, never loops). v40: a new preview REPLACES whatever was
    /// playing — the old v0.10 additive stacking turned rack browsing into
    /// a wall of up to 12 overlapping voices. `id` tags the source asset
    /// so a rack row re-click can stop just its own voice.
    PreviewPlay {
        id: u32,
        samples: Arc<[f32]>,
    },
    /// Stop audition voices. `None` stops everything (transport stop);
    /// `Some(id)` stops only the voices started from that asset (the rack
    /// row toggle).
    PreviewStop {
        id: Option<u32>,
    },
    /// W9 (Windows): open exactly these MIDI input devices (labels as
    /// reported by `Evt::MidiInputs`), closing anything else slooper had
    /// open. On Linux this is a deliberate no-op — JACK MIDI auto-connects
    /// every remote port (`jack::rescan_midi_sources`) and there is nothing
    /// to select.
    SetMidiInputs(Vec<String>),
    /// W12g (WINDOWS-PORT): hot-swap the live manager thread's backend
    /// (Settings ▸ AUDIO BACKEND) with no app restart. The running session
    /// tears down and `run_backend` re-dispatches the other host API over
    /// the SAME channel/engine/meter handles — the project, synths and
    /// transport survive the swap; only the device layer is rebuilt. The
    /// Linux manager never sees this command (the picker is Windows-only
    /// paint and `Backend::switch_backend` is inert there).
    SwitchBackend(BackendKind),
    Quit,
}

/// How a `manager_loop` run ended (W12g). Linux ignores the verdict (its
/// dispatch thread exits when `jack::run` returns, exactly as before);
/// the Windows switch loop uses it to park or re-dispatch the other
/// backend over the same channel and engine.
#[derive(Debug, PartialEq, Eq)]
pub enum ManagerExit {
    /// `Cmd::Quit`, channel loss, or the null-audio test path: the
    /// manager thread is done, full stop.
    Quit,
    /// The backend honestly reported itself unusable (Evt::Unavailable
    /// already sent — missing DLL/server/COM). The Windows loop PARKS on
    /// a device-less [`NullSession`] so a later switch (or a jack
    /// install + re-pick) needs no app restart.
    Unavailable,
    /// `Cmd::SwitchBackend` arrived: tear down, re-dispatch the payload.
    Switch(BackendKind),
}

/// Events from the audio manager thread to the GUI.
#[derive(Debug)]
pub enum Evt {
    /// No JACK/PipeWire-JACK server available.
    Unavailable(String),
    Ready {
        client_name: String,
        sample_rate: u32,
    },
    Ports {
        ins: Vec<PortInfo>,
        outs: Vec<PortInfo>,
    },
    /// v322 (card t_f69fcfb4): the ALSA cards whose profile is `off` (and
    /// therefore hidden from the pickers by `crate::ports`), each with the
    /// profile the Enable action would switch it to. Linux-only: the WASAPI
    /// backend never sends it, so Windows paints nothing new.
    IoHealth(Vec<crate::ports::DisabledCard>),
    /// v298 (IGRAPH-1): the inter-instance routing-graph snapshot
    /// (docs/INTER-INSTANCE.md § 6). Pushed while the graph window is
    /// open; the GUI mirrors it into `App::igraph` (Law 6.5).
    Graph(crate::igraph::GraphSnapshot),
    Applied {
        ins: usize,
        outs: usize,
    },
    /// Transport state changed (sent by the manager on PlayAll / StopAll;
    /// the GUI mirrors the flag. v474: only STOP ends a run — the engine
    /// never halts the transport at the project end anymore).
    Transport {
        on: bool,
    },
    /// A recording take finished: `at` is the playhead position when
    /// recording started, `data` the captured mono samples. The GUI stores
    /// it as an asset and places a clip; the engine keeps nothing.
    /// v42: `preview` marks a "p" take — captured from the track bus while
    /// the transport played; stored under a "preview" asset name.
    Take {
        track: usize,
        at: u64,
        data: Arc<[f32]>,
        preview: bool,
        /// v172: the input port name this take was captured from (Some for
        /// the per-device fan-out path; None = summed legacy path, no
        /// device ticked, or preview/loop take). Drives the asset name
        /// `[project]-[device]-Track N`.
        device: Option<String>,
    },
    /// v169: live partial-take publish. While a take is rolling, the
    /// manager's idle tick ships the frames captured since the last event
    /// (`frames` = delta starting at cumulative index `len` of this pass;
    /// `at` = playhead where THIS pass armed). The GUI grows a ghost clip
    /// at `at`; the final [`Evt::Take`] replaces it. A changed `at` means a
    /// new pass (loop record) — the ghost restarts.
    TakeProgress {
        track: usize,
        at: u64,
        frames: Arc<[f32]>,
    },
    /// v169: a take vanished without producing a clip (empty stop, or the
    /// capacity claim found it empty). The GUI drops any live ghost for
    /// `track` so nothing stale keeps painting.
    TakeDiscarded {
        track: usize,
    },
    /// A remote MIDI source ports currently wired into `slooper:midi_in`
    /// (auto-connected; refreshed on port/client registration events).
    Midi(RawMidiMsg),
    MidiSources(Vec<String>),
    /// W9 (Windows): the selectable WinMM MIDI input devices (deduplicated
    /// labels — this exact list is what `Cmd::SetMidiInputs` accepts back).
    /// Never sent on Linux; the JACK path reports `Evt::MidiSources`.
    MidiInputs(Vec<String>),
    /// A non-error status message worth showing in the top bar (e.g. a
    /// finished export).
    Notice(String),
    /// v1294: a top-bar message about one track. It reads `lead`, then the
    /// track's label (the GUI owns the names), then `rest`.
    TrackNotice {
        lead: &'static str,
        track: usize,
        rest: String,
    },
    Xrun,
    Error(String),
}

/// v251 (card t_4b9031f2): the event sender with a wake. Wraps the bounded
/// channel the backend threads hand events through, and pings
/// [`crate::wake`] on every SUCCESSFUL hand-off, so the UI drains promptly
/// on a 1 s safety-net heartbeat instead of a permanent 10 Hz one
/// (`ui::App::logic`). A `try_send` onto a full queue is exactly the case
/// where the UI is behind — no event lands, so no wake is added (the drop
/// still counts on `midi_drops`). All send sites keep their plain
/// `tx.send(evt)` / `tx.try_send(evt)` shape.
#[derive(Clone)]
pub struct EvtTx(std::sync::mpsc::SyncSender<Evt>);

impl EvtTx {
    pub fn send(&self, evt: Evt) -> Result<(), std::sync::mpsc::SendError<Evt>> {
        let r = self.0.send(evt);
        if r.is_ok() {
            crate::wake::ping();
        }
        r
    }
    pub fn try_send(&self, evt: Evt) -> Result<(), std::sync::mpsc::TrySendError<Evt>> {
        let r = self.0.try_send(evt);
        if r.is_ok() {
            crate::wake::ping();
        }
        r
    }
}

/// Spawn point of the manager thread — picks the live OS backend
/// (WINDOWS-PORT W5). Everything past this call is backend-side.
#[cfg(not(windows))]
#[allow(clippy::too_many_arguments)] // backend wiring context, passed whole (W5 seam)
fn run_backend(
    cmd_rx: Receiver<Cmd>,
    evt_tx: EvtTx,
    gain: Arc<AtomicU32>,
    peak: Arc<AtomicU32>,
    meter: Arc<crate::meter::MeterRing>,
    xruns: Arc<AtomicU64>,
    midi_drops: Arc<AtomicU64>,
    rt: Arc<RtStats>,
    engine: Arc<Engine>,
) {
    // W12g: the verdict is Linux-inert — the Linux manager is never sent
    // `SwitchBackend`, and the thread exits exactly when `jack::run`
    // returns, byte-for-byte the pre-W12g lifecycle.
    let _ = jack::run(
        &cmd_rx, &evt_tx, gain, peak, meter, xruns, midi_drops, rt, engine,
    );
}

/// Which host audio API the manager thread drives (W12f). Windows-only
/// choice in effect, but the resolution is pure and OS-neutral so Linux
/// pins can prove the matrix.
#[derive(PartialEq, Eq, Debug, Clone, Copy)]
pub enum BackendKind {
    Wasapi,
    Jack,
}

/// Resolve the backend from `SLOOPER_AUDIO_BACKEND` (env wins — harnesses
/// and bug reports pin it), else the config value, else auto. "auto" (and
/// any unrecognized word) picks native JACK iff its DLL was discovered;
/// an EXPLICIT "jack" survives a missing DLL — `jack::run` then reports
/// honestly via `Evt::Unavailable` instead of silently switching back.
pub fn resolve_backend(env: Option<&str>, cfg_val: &str, jack_found: bool) -> BackendKind {
    let word = env
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(cfg_val)
        .trim()
        .to_ascii_lowercase();
    match word.as_str() {
        "jack" => BackendKind::Jack,
        "wasapi" => BackendKind::Wasapi,
        _ if jack_found => BackendKind::Jack,
        _ => BackendKind::Wasapi,
    }
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)] // twin of the unix spawn point above
fn run_backend(
    cmd_rx: Receiver<Cmd>,
    evt_tx: EvtTx,
    gain: Arc<AtomicU32>,
    peak: Arc<AtomicU32>,
    meter: Arc<crate::meter::MeterRing>,
    xruns: Arc<AtomicU64>,
    midi_drops: Arc<AtomicU64>,
    rt: Arc<RtStats>,
    engine: Arc<Engine>,
) {
    // W12f: Settings ▸ AUDIO BACKEND decides; auto = JACK iff discovery
    // validated libjack64.dll, else WASAPI (the pre-W12f shipped behavior).
    // `dll::found` probes once (OnceLock) — the same probe the settings
    // selector reads, and the probe never touches jack-sys FUNCTIONS, so
    // a Windows box without jack never dlopens anything.
    let mut kind = resolve_backend(
        std::env::var("SLOOPER_AUDIO_BACKEND").ok().as_deref(),
        &crate::config::Config::load().win_audio_backend,
        jack::dll::found().is_some(),
    );
    eprintln!("[slooper] audio backend: {:?}", kind);
    // W12g: hot-swap loop. `Cmd::SwitchBackend` (from Settings) tears the
    // live session down and re-dispatches the other host API over the
    // SAME cmd_rx/evt_tx/engine/meter handles — project, synths and
    // transport survive; only the device layer is rebuilt. `Unavailable`
    // parks on a device-less NullSession (the honest report was already
    // sent by the backend) so installing jack or switching back needs no
    // restart. `Cmd::Quit`/channel loss leaves exactly like the pre-W12g
    // one-shot dispatch.
    loop {
        let exit = match kind {
            BackendKind::Jack => jack::run(
                &cmd_rx,
                &evt_tx,
                gain.clone(),
                peak.clone(),
                meter.clone(),
                xruns.clone(),
                midi_drops.clone(),
                rt.clone(),
                engine.clone(),
            ),
            BackendKind::Wasapi => wasapi::run(
                &cmd_rx,
                &evt_tx,
                gain.clone(),
                peak.clone(),
                meter.clone(),
                xruns.clone(),
                midi_drops.clone(),
                rt.clone(),
                engine.clone(),
            ),
        };
        match exit {
            ManagerExit::Quit => return,
            ManagerExit::Switch(next) => {
                kind = next;
                let word = match kind {
                    BackendKind::Wasapi => "wasapi",
                    BackendKind::Jack => "jack",
                };
                eprintln!("[slooper] audio backend switched: {word}");
                let _ = evt_tx.try_send(Evt::Notice(format!("audio backend: {word} — live")));
            }
            ManagerExit::Unavailable => {
                // Parked: keep the GUI served (commands/takes/engine) with
                // no device until Switch or Quit. The park never yields
                // Unavailable, so the match below can never spin here.
                let sr = {
                    let s = engine.sample_rate();
                    if s == 0 {
                        48_000
                    } else {
                        s
                    }
                };
                match manager_loop(&cmd_rx, &evt_tx, &engine, sr, &mut NullSession) {
                    ManagerExit::Switch(next) => kind = next,
                    ManagerExit::Quit => return,
                    ManagerExit::Unavailable => return,
                }
            }
        }
    }
}

/// What `manager_loop` asks of the live backend device (WINDOWS-PORT W5).
/// The loop body is OS-neutral; these four methods are the entire per-OS
/// surface. Implementations: `jack::JackSession`, `wasapi::WasapiSession`.
trait ManagerBackend {
    /// Re-publish the selectable port/device list (`Cmd::Refresh`).
    fn refresh(&mut self, tx: &EvtTx);
    /// Map the GUI-selected patch onto slots / devices (`Cmd::Apply`).
    fn apply(&mut self, ins: &[String], outs: &[(String, u8)], tx: &EvtTx);
    /// Periodic tick (~250 ms idle): hot-plug scans etc.
    fn idle(&mut self, tx: &EvtTx);
    /// Tear the live device down after the loop exits (Quit/Disconnect).
    fn teardown(&mut self);
    /// W9: open exactly these WinMM MIDI devices. The JACK backend never
    /// overrides this — auto-connected JACK MIDI is the Linux contract.
    fn set_midi_inputs(&mut self, _sel: &[String], _tx: &EvtTx) {}
    /// v172: the port name currently mapped onto each input slot
    /// (slot-major, `None` = slot unused). The manager labels the
    /// per-device take fan-out with these; the parked session honestly
    /// reports nothing (takes then carry no device segment).
    fn input_names(&self) -> Vec<Option<String>> {
        Vec::new()
    }
    /// v216: True when an input port name addresses THIS session's own
    /// output surface. A plain 'aud' recording captures external device
    /// inputs only — capturing slooper's own mix is what the 'prev'
    /// (preview) source is for, and that path is an engine-internal
    /// track-bus tap, never a JACK self-wire. JackSession keys this to the
    /// LIVE client name so another slooper instance ("slooper-1:out0")
    /// stays a legitimate external input. Default false: backends with no
    /// self-port surface (WASAPI endpoints, the parked session) honestly
    /// have nothing that qualifies.
    fn is_self_output(&self, _name: &str) -> bool {
        false
    }
    /// v298 (IGRAPH-1): the routing-graph window opened (true) or closed
    /// (false). The JACK backend starts/stops its ≤1 Hz graph reads here
    /// (docs/INTER-INSTANCE.md § 8); backends without a server graph keep
    /// the no-op (WASAPI's degraded view is IGRAPH-3's).
    fn set_graph_watch(&mut self, _on: bool, _tx: &EvtTx) {}
    /// v298: read the graph now (the window's Refresh button); no-op
    /// while unwatched (Law 8.1: closed window = zero reads).
    fn graph_read(&mut self, _tx: &EvtTx) {}
}

/// v216: True when a full port name (`client:port` in any of JACK's
/// separator flavors: `:` PipeWire/default, `.` `/` `-` jackd `-p`) names an
/// OUTPUT port of `client` itself — i.e. slooper's own master surface
/// (`out0..out{MAX_SLOTS-1}`, the pool `apply_layout` registers). The
/// separator-boundary check keeps sibling clients and the renamed second
/// instance honest: `slooper-1:out0` (another slooper) and `sloppertv:out0`
/// (a name-sharing client) must NOT classify as self.
pub(crate) fn is_self_output_port(client: &str, full: &str) -> bool {
    let Some(rest) = full.strip_prefix(client) else {
        return false;
    };
    let mut chars = rest.chars();
    match chars.next() {
        Some(':') | Some('.') | Some('-') | Some('/') => {}
        _ => return false,
    }
    let Some(port) = rest.get(1..) else {
        return false;
    };
    let Some(idx) = port.strip_prefix("out") else {
        return false;
    };
    !idx.is_empty()
        && idx.bytes().all(|b| b.is_ascii_digit())
        && idx.parse::<usize>().ok().is_some_and(|n| n < MAX_SLOTS)
}

/// Device-less [`ManagerBackend`] for the W12g PARKED state: the chosen
/// backend honestly reported itself unavailable, so the Windows switch
/// loop keeps serving the GUI (commands, takes, engine dispatch) without
/// any device until a `Cmd::SwitchBackend` or `Cmd::Quit` arrives. Every
/// method is a no-op on purpose — parked slooper touches no hardware.
#[allow(dead_code)] // W12g: entered on Windows, exercised by pins on both OSes
struct NullSession;
impl ManagerBackend for NullSession {
    fn refresh(&mut self, _tx: &EvtTx) {}
    fn apply(&mut self, _ins: &[String], _outs: &[OutSel], _tx: &EvtTx) {}
    fn idle(&mut self, _tx: &EvtTx) {}
    fn teardown(&mut self) {}
}

/// v306 (card t_e6a5b12f): live RT block timing counters — the DSP/RT
/// load seam behind the MCP `backend.stats` tool. Written ONCE per SERVED
/// block by the OS shims (jack `JackProc::process`, WASAPI
/// `RtCfg::render_cycle`) with four relaxed atomic ops — no allocation, no
/// locks, RT-safe on both OSes; read on the frame thread by the tool
/// handler. `blocks == 0` means the backend never served a block (null
/// audio / parked / not up yet), so every timing figure is honestly 0.
#[derive(Default)]
pub struct RtStats {
    /// Wall time (ns) of the most recent served block callback.
    pub last_ns: AtomicU64,
    /// Peak served-block wall time (ns) since start.
    pub peak_ns: AtomicU64,
    /// Served blocks since start (the liveness counter).
    pub blocks: AtomicU64,
    /// Frames of the most recent served block (the quantum).
    pub last_frames: AtomicU64,
}

impl RtStats {
    /// Record one served block: `ns` = callback wall time, `frames` = the
    /// block's frame count. Relaxed stores/max — the reader wants "latest",
    /// not a coherent snapshot across the four counters.
    #[inline]
    pub fn note_block(&self, ns: u64, frames: u64) {
        self.last_ns.store(ns, Ordering::Relaxed);
        self.peak_ns.fetch_max(ns, Ordering::Relaxed);
        self.blocks.fetch_add(1, Ordering::Relaxed);
        self.last_frames.store(frames, Ordering::Relaxed);
    }

    /// (last, peak) block load as PERCENT of the quantum budget — the most
    /// recent `last_frames` at `sample_rate`. (0.0, 0.0) until a block has
    /// been served or the rate is unknown; may exceed 100 (that IS the
    /// overload an xrun follows).
    #[inline]
    pub fn load_pct(&self, sample_rate: u32) -> (f64, f64) {
        let frames = self.last_frames.load(Ordering::Relaxed);
        if frames == 0 || sample_rate == 0 {
            return (0.0, 0.0);
        }
        let budget_ns = frames as f64 / sample_rate as f64 * 1e9;
        (
            self.last_ns.load(Ordering::Relaxed) as f64 / budget_ns * 100.0,
            self.peak_ns.load(Ordering::Relaxed) as f64 / budget_ns * 100.0,
        )
    }
}

/// Handle kept by the GUI.
pub struct Backend {
    pub cmd_tx: Sender<Cmd>,
    pub evt_rx: Receiver<Evt>,
    /// Master output level (f32 as raw bits) — written by GUI, read in RT thread.
    pub gain: Arc<AtomicU32>,
    /// Peak of the mixed output during the last cycle (f32 bits).
    pub peak: Arc<AtomicU32>,
    /// v39: post-master-gain stereo samples for the MASTER OUT meter panel
    /// (lock-free SPSC ring; RT writes, the GUI drains once per frame).
    pub meter: Arc<crate::meter::MeterRing>,
    /// Total xruns since start.
    pub xruns: Arc<AtomicU64>,
    /// MIDI events dropped because the GUI event queue was full.
    pub midi_drops: Arc<AtomicU64>,
    /// v306: live RT block timing (last/peak served-block wall time, served
    /// block count, quantum) — written by the OS shims, read by MCP
    /// `backend.stats`.
    pub rt: Arc<RtStats>,
    /// Shared engine (GUI reads atomics for transport display).
    pub engine: Arc<Engine>,
    /// v63: count of `Cmd::SetProject` pushes (the engine-table refresh
    /// seam). Edit paths that change asset/arrangement data must bump the
    /// engine table — this makes "did the GUI actually push?" observable
    /// to headless pins (under SLOOPER_NULL_AUDIO the manager thread is
    /// gone, so `engine.assets()` can never show the command landing).
    pub set_project_pushes: Arc<AtomicU64>,
    /// v680: count of transport-toggle commands (`Cmd::PlayAll` / `Cmd::StopAll`)
    /// sent through `cmd` — the headless-observable half of a transport key
    /// (under SLOOPER_NULL_AUDIO the manager thread is gone, so
    /// `engine.transport_on()` never moves and cannot prove a Space fired).
    pub transport_cmds: Arc<AtomicU64>,
    /// v1305: the `Cmd::SetRecord`s sent through `cmd`, so headless pins can
    /// replay them through the real manager loop.
    #[cfg(test)]
    pub(crate) record_cmds: std::sync::Mutex<Vec<(Vec<usize>, bool)>>,
    /// v251: a live clone of the backend's event sender (its events go
    /// nowhere new — same channel) so tests/CI can hand off a probe event
    /// through the real ping seam.
    pub evt_wake: EvtTx,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Backend {
    /// Spawn the audio manager thread and try to open a JACK client with NO_START.
    pub fn start() -> Backend {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        // Bounded: the realtime thread uses try_send and drops events if the GUI lags.
        let (evt_raw, evt_rx) = mpsc::sync_channel::<Evt>(256);
        // v251: every successful hand-off on this sender wakes the frame
        // loop (see `EvtTx`), which is what lets the idle repaint heartbeat
        // slow to a 1 s safety net.
        let evt_tx = EvtTx(evt_raw.clone());
        let evt_wake = EvtTx(evt_raw);
        let gain = Arc::new(AtomicU32::new(1.0f32.to_bits()));
        let peak = Arc::new(AtomicU32::new(0));
        let meter = Arc::new(crate::meter::MeterRing::new());
        let xruns = Arc::new(AtomicU64::new(0));
        let midi_drops = Arc::new(AtomicU64::new(0));
        let rt = Arc::new(RtStats::default());
        let set_project_pushes = Arc::new(AtomicU64::new(0));
        let transport_cmds = Arc::new(AtomicU64::new(0));
        let engine = Engine::new();
        let (t_gain, t_peak, t_meter, t_xruns, t_midi_drops, t_rt, t_engine) = (
            gain.clone(),
            peak.clone(),
            meter.clone(),
            xruns.clone(),
            midi_drops.clone(),
            rt.clone(),
            engine.clone(),
        );

        let thread = std::thread::Builder::new()
            .name("slooper-audio".into())
            .spawn(move || {
                run_backend(
                    cmd_rx,
                    evt_tx,
                    t_gain,
                    t_peak,
                    t_meter,
                    t_xruns,
                    t_midi_drops,
                    t_rt,
                    t_engine,
                );
            })
            .expect("failed to spawn audio thread");

        Backend {
            cmd_tx,
            evt_rx,
            gain,
            peak,
            meter,
            xruns,
            midi_drops,
            rt,
            engine,
            set_project_pushes,
            transport_cmds,
            #[cfg(test)]
            record_cmds: Default::default(),
            evt_wake,
            thread: Some(thread),
        }
    }

    /// Send a command, ignoring send errors (thread already gone).
    pub fn cmd(&self, c: Cmd) {
        // v63: the SetProject push seam is observable even with no manager
        // thread (headless tests) — see `set_project_pushes`.
        if matches!(c, Cmd::SetProject { .. }) {
            self.set_project_pushes.fetch_add(1, Ordering::Relaxed);
        }
        if matches!(c, Cmd::PlayAll | Cmd::StopAll) {
            self.transport_cmds.fetch_add(1, Ordering::Relaxed);
        }
        #[cfg(test)]
        if let Cmd::SetRecord { tracks, on } = &c {
            self.record_cmds.lock().unwrap().push((tracks.clone(), *on));
        }
        let _ = self.cmd_tx.send(c);
    }

    /// W12g: apply a Settings ▸ AUDIO BACKEND change to the LIVE manager
    /// thread — no restart. Resolution mirrors the startup dispatch
    /// exactly (env override > explicit choice > auto+discovery) so the
    /// selector can never "apply" something `run_backend` wouldn't pick
    /// on a fresh launch. Linux is fully inert: the picker never paints
    /// there, and even a stray call sends nothing.
    pub fn switch_backend(&self, cfg_val: &str) {
        if cfg!(windows) {
            let kind = resolve_backend(
                std::env::var("SLOOPER_AUDIO_BACKEND").ok().as_deref(),
                cfg_val,
                jack::dll::found().is_some(),
            );
            self.cmd(Cmd::SwitchBackend(kind));
        } else {
            let _ = cfg_val;
        }
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        // Ask the audio thread to exit and wait for it. Joining (bounded) keeps
        // JACK client teardown off the process-exit path, where it would race
        // PipeWire's event loop and abort.
        self.cmd(Cmd::Quit);
        if let Some(handle) = self.thread.take() {
            let (done_tx, done_rx) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = handle.join();
                let _ = done_tx.send(());
            });
            // The thread exits on Quit; bound the wait so a stuck thread can't
            // hang shutdown forever.
            let _ = done_rx.recv_timeout(std::time::Duration::from_secs(2));
        }
    }
}

/// The transport engine: recording buffers, atomic transport/mixer state,
/// and immutable Arc snapshots of the project (assets + arrangement), shared
/// between the manager thread (commands, take extraction, renders) and the
/// realtime handler (timeline mixing, capture).
///
/// Concurrency discipline:
/// - The audio thread is the only writer of take lengths while recording
///   (`fetch_add` discipline as before) and of the published playhead.
/// - Project snapshots are swapped wholesale as Arcs (try_lock in RT, never
///   blocks); a swap can never tear a clip mid-sample.
/// - The manager mutates nothing the RT path reads except atomics and the
///   quiesced take buffers (stop → one 20 ms sleep → read).
pub struct Engine {
    /// Per-track raw capture buffers (one take in flight per track).
    rec_bufs: [*mut f32; MAX_LOOPS],
    /// v34 R11: the last control-rate automation pass, published for the
    /// GUI (vol/gain/pan in AMPLITUDE space, pan in -1..1, mute as 0/1;
    /// NAN = "no automation driving this"). The mixer paints its faders
    /// from these while a target is automated, so the controls visibly
    /// move with the curve instead of lying still.
    pub auto_disp: [[AtomicU32; MAX_LOOPS]; 3],
    rec_len: [AtomicU32; MAX_LOOPS],
    rec_state: [AtomicU8; MAX_LOOPS],
    /// Playhead position (samples) when the current take started — reported
    /// back with the finished take so the GUI places the clip there.
    rec_at: [AtomicU64; MAX_LOOPS],
    /// v42 "p": preview-take arming — a take armed with this flag captures
    /// the TRACK BUS (post-FX, post-trim, mono fold: exactly what the track
    /// contributes to the master) instead of the raw input, and follows the
    /// transport: capture runs only while the transport plays, and the take
    /// commits itself when the transport stops. Armed via
    /// `set_rec_preview`, snapshotted by `start_rec`, cleared by `copy_take`
    /// (which reports it to the manager so the asset is named "preview").
    rec_preview: [AtomicBool; MAX_LOOPS],
    rec_pv_active: [AtomicBool; MAX_LOOPS],
    /// v42 loop record: armed for the next take / live for the current one.
    rec_loop: [AtomicBool; MAX_LOOPS],
    rec_loop_active: [AtomicBool; MAX_LOOPS],
    /// Latency compensation in samples (0 = off): every fresh take discards
    /// its first `latency` input samples (armed in `start_rec`, consumed in
    /// `rec_sample`) so the click of pressing the record button — caught a
    /// few ms late by the mic — becomes the take's FIRST sample instead of
    /// landing a few ms into it. Monitoring and the output mix are never
    /// delayed.
    latency: AtomicU32,
    /// Per-track count of leading input samples still to discard for the
    /// current take; armed from `latency` by `start_rec`.
    rec_skip: [AtomicU32; MAX_LOOPS],
    /// Bitmask of tracks whose take the RT handler auto-stopped at buffer
    /// capacity. The manager polls + clears it (it owns the event channel)
    /// and ships those takes to the GUI like any other finished take.
    take_pending: [AtomicU64; 2],

    // ---- v172 per-device take fan-out --------------------------------------
    //
    // A plain audio take (NOT a preview take, which captures the track bus,
    // and NOT a loop take, whose per-pass commits ride the per-track buffer)
    // records ONE clip per ticked input slot instead of the summed mix. The
    // RT captures each connected slot into its own buffer under ONE shared
    // cursor `dev_len`; every fan take on any track shares the run (they all
    // record the same interface anyway), each remembering its own start
    // offset `fan_start[t]` (+ the latency-compensation skip). Writers: RT
    // only (cursor, slot buffers, run snapshot); the manager reads them
    // quiesced like `rec_len`. Buffers are published by `ensure_dev_bufs`
    // on the MANAGER before arming — the RT never allocates.
    /// Per-slot fan capture buffers (null until `ensure_dev_bufs` ran;
    /// leaked like `rec_bufs`, never freed).
    dev_bufs: [AtomicPtr<f32>; MAX_SLOTS],
    /// Shared capture cursor (samples written this run; frozen when the
    /// last fan take ends, reset at the next run start).
    dev_len: AtomicU32,
    /// Cursor value where track i's take started (already includes the
    /// latency skip). Written by the RT at the arm transition.
    fan_start: [AtomicU32; MAX_LOOPS],
    /// 1 = track i's current take is a fan take. The RT sets it at the arm
    /// transition (and clears it for a preview/loop arm); the manager reads
    /// it after the stop to decide which copy path ships the take.
    fan_live: [AtomicBool; MAX_LOOPS],
    /// Connected input slots snapshotted when the run started (bit s =
    /// slot s captured; 0 = nothing ticked: slot 0 still advances on the
    /// summed dry input so a no-device take stays ONE sane silent clip).
    fan_mask: AtomicU64,

    // ---- global transport ------------------------------------------------
    /// 1 = running (timeline advances), 0 = stopped (playhead holds).
    transport_on: AtomicU8,
    /// 1 = wrap the playhead at the loop region, 0 = roll on past the
    /// project end until STOP (v474).
    loop_tl: AtomicU8,
    /// Loop region (samples): wrap from `loop_start` back to it at
    /// `loop_end`; `loop_end = 0` means "the project end". Set by the GUI
    /// from the loop mode (`Cmd::SetLoopRegion`).
    loop_start: AtomicU64,
    loop_end: AtomicU64,
    /// Playhead position in timeline samples (published by RT, seeks written
    /// by the manager through `seek`).
    pos: AtomicU64,
    /// v42/MPE: when set, pitch-bend (0xEx) and polyphonic aftertouch
    /// (0xAx) from the input port reach track instruments (and pattern
    /// playback feeds them too). Off = the classic behavior where those
    /// messages never left the recorder.
    mpe: AtomicBool,
    /// v37 R5: any recorder is armed (audio take / MIDI take / write
    /// automation) — the transport must NOT wrap its loop while a take
    /// runs. Truncating the take at the content length is
    /// what made "record one measure, get one measure" and cut automation
    /// takes short; the recorded window is the take, not the arrangement.
    recording: AtomicBool,
    /// Pending seek target; `NO_SEEK` when none. The RT handler swaps this at
    /// block start, which makes seeks race-free against RT position writes.
    seek: AtomicU64,
    /// Total project length in samples (>= 1 bar; the GUI guarantees it).
    proj_len: AtomicU64,

    // ---- mixer -----------------------------------------------------------
    /// Per-track play/stop flag (mirror — the GUI is the source of truth;
    /// MIDI/keybinds fire through the GUI too).
    track_on: [AtomicU8; MAX_LOOPS],
    /// v215 (card t_0a148554): per-track SOLO flag. Additive multi-solo:
    /// while `solo_n > 0`, only soloed tracks reach the master mix (the
    /// union); `solo_n == 0` disables the filter entirely. Solo gates the
    /// MIX OUTPUT only — never the v95 sidechain tap, the chain drive,
    /// recording, or clip windows ("solo = mute everything except the
    /// soloed set"; mute still wins over solo).
    solo: [AtomicU8; MAX_LOOPS],
    /// v402 (card t_baf9fa60): per-track WHOLE-CHAIN enable (1 = the
    /// track's mixer chain processes, 0 = the chain is bypassed as a
    /// unit). Distinct from the per-slot `FxSlot::bypass`: the chain and
    /// its plugin state stay installed (no reset); the RT crossfades
    /// wet<->dry across one block and, once fully off, stops driving the
    /// chain. Offline renders mirror it (`OfflineRender::chains_effective`).
    chain_on: [AtomicU8; MAX_LOOPS],
    /// Count of currently-soloed tracks (RT reads it once per block:
    /// 0 = the solo filter is off, so the per-track loads are skipped).
    solo_n: AtomicU64,
    /// Per-track playback volume (linear amplitude as f32 bits; 1.0 = 0 dB).
    /// Applied to each clip's playback contribution only — recorded takes
    /// always stay at raw input level.
    vol: [AtomicU32; MAX_LOOPS],
    /// Per-track gain trim (linear amplitude as f32 bits; 1.0 = 0 dB).
    trk_gain: [AtomicU32; MAX_LOOPS],
    /// v32 R5: sidechain SEND mask (bit k = source track, u128 across
    /// `MAX_LOOPS` split into an atomic lo/hi pair — there is no AtomicU128).
    /// The self-bit is always cleared: a track never keys itself.
    sc_send_lo: [AtomicU64; MAX_LOOPS],
    sc_send_hi: [AtomicU64; MAX_LOOPS],
    /// v97 (sc-4): receive-side level per sidechain route, target-major
    /// index `t * MAX_LOOPS + s` (f32 bits): scales source `s`'s tap into
    /// target `t`'s SC row. Default 1.0 — every pre-v97 project is
    /// bit-identical (docs/SIDECHAIN.md).
    sc_recv: [AtomicU32; MAX_LOOPS * MAX_LOOPS],
    // v260 (SC-LISTEN): the v99 per-SENDER `sc_out_gain`/`sc_out_pan`
    // atomic pair was REMOVED with the sender-side model (docs/SIDECHAIN.md
    // § LISTEN-ONLY model); the tap is the pure v95 law.
    /// v189 (MIX-SC-1): union of EVERY per-slot sidechain source mask
    /// (all tracks, all chain slots) — maintained by chain publishes
    /// (`set_track_fx` / `set_sc_slot_src`, off-RT) so `sc_src_mask()`
    /// keeps muted SLOT sources rendering with one pair of atomic loads.
    sc_slot_union_lo: AtomicU64,
    sc_slot_union_hi: AtomicU64,
    /// Per-track stereo pan position as f32 in [0, 1] (0 = hard left,
    /// 0.5 = centre). Equal-power split between the L and R mix buses.
    pan: [AtomicU32; MAX_LOOPS],
    /// v186 (MIX-RT-1, docs/MIXER-ROUTING.md): per-track DESTINATION SET.
    /// v253 (§ 4.1): the node's MONO contribution — accumulated material ×
    /// ramped trim, PRE its own chain and pan, plus whatever the node
    /// received — fans out, unity, into the CHAIN INPUT of MASTER and/or
    /// any subset of the other tracks (the FL track-as-bus model; the
    /// destination's chain processes it; the {MASTER}-only fold point is
    /// unchanged and stays bit-exact). Mask bit d = route to track d (same
    /// lo/hi u64-pair precedent as `sc_send`; the self-bit is always
    /// cleared at the setter). MASTER rides its own byte (default 1 —
    /// every untouched track mixes straight to master, bit-exact).
    /// Disjoint from the SC tables: a route write never touches an SC
    /// atomic and vice versa (§ 9 decoupling law).
    route_lo: [AtomicU64; MAX_LOOPS],
    route_hi: [AtomicU64; MAX_LOOPS],
    route_master: [AtomicU8; MAX_LOOPS],
    /// Bumped by every route write; the RT re-materializes the graph tables
    /// only on a change (block-constant law).
    route_gen: AtomicU64,
    /// v1670: track that plays the notes track `i`'s plugin generates
    /// (`note_route::NONE` = nobody). Never loops: see `set_note_dest`.
    note_dest: [AtomicU8; MAX_LOOPS],
    /// GUI-selected track (0-based). Live input monitoring rides this
    /// track's gain x volume, effect chain and pan (see `Proc::process`).
    selected: AtomicU8,
    /// v1306: the WHOLE track selection (bit t = track t), low and high
    /// words. Live input monitoring rides every member; `selected` stays
    /// the one active track.
    selection: [AtomicU64; 2],
    /// Live input monitoring master switch (Settings checkbox; default on).
    /// Off mutes the pass-through only — levels, recording and playback
    /// are untouched. The RT mix gates on this atomic INLINE in
    /// `Proc::process` (the per-track monitor gain targets 0); `monitor_amp`
    /// below is the test-facing mirror of that rule, not the gate itself.
    monitor_on: AtomicBool,
    /// v32: live MIDI input feeds the synthesizers (Settings checkbox;
    /// default on). Off means incoming MIDI drives bindings, the recorder
    /// and the monitor ONLY — no live keyboard sound.
    midi_live: AtomicBool,
    /// v32: tracks armed for MIDI pattern recording. Live notes must sound
    /// on these too (the player must hear the take they are laying down),
    /// in addition to the selected track. Set from the UI thread as arming
    /// flips; read per-block on the RT thread.
    midi_rec_arm: [AtomicBool; MAX_LOOPS],
    /// v32: live mirror of the bound-message set (see [`BoundSet`]); the RT
    /// thread refreshes an Arc clone when the generation moves (try_lock —
    /// never blocks), same pattern as the other project snapshots.
    midi_bound: std::sync::Mutex<Arc<BoundSet>>,
    midi_bound_gen: AtomicU64,
    /// Per-track live effect chains. The manager thread swaps the whole
    /// table on `SetTrackEffects`; the RT handler refreshes a cached Arc
    /// clone when `fx_gen` changes (try_lock — never blocks).
    fx: std::sync::Mutex<Arc<[TrackFx; MAX_LOOPS]>>,
    fx_gen: AtomicU64,
    /// v272 (card t_caf1b643): the MASTER channel's own chain — a
    /// DEDICATED owner, not a 129th track slot (docs/MIXER-ROUTING.md
    /// § 13): the master sum (every track routed to MASTER, post-FX)
    /// passes through this chain before the master fader and the ports.
    /// SCRIPT slots only in v272 — plugin hosting on the master bus is a
    /// documented follow-up (the project loader skips plugin rows in
    /// `master_chain` with an honest echo; no UI path builds one). Same
    /// refresh discipline as `fx`: the RT caches it when `fx_gen` moves
    /// (try_lock — never blocks); `set_master_fx` bumps the SAME gen.
    master_fx: std::sync::Mutex<TrackFx>,

    // ---- project snapshots -----------------------------------------------
    assets: std::sync::Mutex<Arc<AssetTable>>,
    assets_gen: AtomicU64,
    arr: std::sync::Mutex<Arc<Arrangement>>,
    arr_gen: AtomicU64,
    /// v229 (OPT-R2): pre-built clip-xf PAIR table (`Engine::set_project`
    /// derives it off the RT thread; the RT only Arc-clones on a gen
    /// bump). The v219 in-callback rebuild was O(clips²)+allocs at clip
    /// drag rate — see `Proc`'s refresh guard for the consistency law.
    xf_table: std::sync::Mutex<Arc<[crate::arrange::XfPair]>>,
    xf_table_gen: AtomicU64,
    // ---- v219 (CLIP-XF): per-track clip-overlap crossfade --------------
    /// Per-track curve table (parallel to tracks) + gen; the RT swaps the
    /// Arc on a gen bump (the v46 refresh discipline). Setters are
    /// GUI-rate only (pick from the track-head menu / project load).
    clip_xf: std::sync::Mutex<Arc<Vec<ClipXfCfg>>>,
    clip_xf_gen: AtomicU64,
    // ---- MIDI snapshots ---------------------------------------------------
    /// MIDI pattern table, indexed in parallel with `assets` (audio slots
    /// hold `None`); pushed together with the project by the GUI.
    midi: std::sync::Mutex<Arc<Vec<Option<Arc<crate::midipat::Pattern>>>>>,
    midi_gen: AtomicU64,
    /// v420 (tm-engine-timeline): the published compiled tempo map. `None`
    /// (or one section) = legacy single-tempo maths everywhere; the RT
    /// snapshots it on a gen change with `try_lock` (the `midi` precedent).
    tempo: std::sync::Mutex<Option<Arc<crate::tempo::CompiledMap>>>,
    tempo_gen: AtomicU64,
    /// v431 (tm-toggle-audio): the project as the GUI pushed it, BEFORE the
    /// PRESERVE RHYTHM warp is derived. `set_project` and `set_tempo_map`
    /// both re-derive from this, so a map edit re-warps without a GUI push.
    src_proj: std::sync::Mutex<Option<SrcProject>>,
    /// v431: small FIFO of baked warps (keyed by the source Arc identity +
    /// window + segments), so a clip drag inside one section never re-bakes.
    bake_cache: std::sync::Mutex<Vec<BakeEntry>>,
    /// v0.11 R5: automation asset table (parallel to `assets`) + gen.
    auto: std::sync::Mutex<Arc<Vec<Option<Arc<crate::automation::Automation>>>>>,
    auto_gen: AtomicU64,
    /// v115: sticky — a well-formed `fx:`/`synth:` automation target was
    /// unreachable while its clip played (chain layout drift: the row is
    /// gone, the curve still fires). RT only ever does a cheap `store(true)`
    /// in the per-block pass (xruns precedent); the GUI mirrors it as a
    /// status badge + one-shot status line, and clears it once a scan finds
    /// every target landing again.
    auto_miss: Arc<AtomicBool>,
    /// Per-track synth bindings (scripted or VSTi) + the fallback instance
    /// (bundled piano) used by unbound tracks.
    synths: std::sync::Mutex<Arc<[Option<Arc<SynthHandle>>; MAX_LOOPS]>>,
    synths_gen: AtomicU64,
    /// v46: per-track mono/poly synth mode. The copy table IS the flag:
    /// an empty row = monophonic (every child lane merges into the track's
    /// one synth, the historic behaviour); a non-empty row = polyphonic —
    /// child lane `li` renders through copy `li` (lanes past the row share
    /// copy 0), and the copies' outputs sum before the SAME track chain.
    /// Spawned on the UI thread (`spawn_synth_copy`), published gen-swap.
    poly_voices: std::sync::Mutex<PolyTable>,
    poly_gen: AtomicU64,
    track_poly: [AtomicU8; MAX_LOOPS],
    default_synth: std::sync::Mutex<Option<Arc<SynthHandle>>>,
    /// Chain reaper: a chain swap displaces VST slots; the displaced entries
    /// are *held* in `vst_held` instead of dropping where the swap happened.
    /// The UI drains held entries once the audio chain cache has caught up
    /// (`vst_gen` == `vst_refreshed`). Their destructors run on the vst2-gui
    /// thread wherever that drop happens (`vsthost::Teardown`).
    vsts_gen: AtomicU64,
    vst_refreshed: AtomicU64,
    vst_held: std::sync::Mutex<Vec<Arc<dyn crate::vsthost::StageEntry>>>,
    /// Jack rate, published once at connect (drives tick math + samplers).
    sample_rate: AtomicU32,
    synth_output: synth_output::SynthOutput,
    /// v1279: the drum window's tap on the asset-preview voice.
    preview_output: synth_output::SynthOutput,

    // ---- metronome ---------------------------------------------------------
    /// Metronome: 0 = off, 1 = on; tempo (BPM); clicks per beat; beats per
    /// measure (time-signature numerator, default 4).
    /// v439 (count-in): bars of lead-in requested for the NEXT transport
    /// start (0 = none). Written by the GUI's recorder-arm seam
    /// (`request_count_in`), consumed (swapped to 0) by the RT on the
    /// transport's rising edge.
    count_in_req: AtomicU32,
    /// v439: lead-in samples still to play (0 = not counting in). RT-written
    /// every block; the GUI reads it to gate MIDI/automation capture.
    count_in_left: AtomicU64,
    metro_on: AtomicU8,
    metro_bpm: AtomicU32,
    metro_sub: AtomicU32,
    metro_num: AtomicU32,

    // ---- asset preview -----------------------------------------------------
    /// Audition voice pool (v40: SINGLE voice — each voice is
    /// (voice id, asset id, buffer); a new start REPLACES whatever was
    /// playing, see `play_preview`). The old v0.10 additive pool turned
    /// rack browsing into a wall of up to 12 stacked, never-retired
    /// voices; previews now always mean "audition THIS, stop everything
    /// else", capped at min(preview_secs, sample length) by the UI.
    preview_voices: std::sync::Mutex<PreviewVoices>,
    preview_vid: AtomicU64,
    preview_gen: AtomicU64,
    /// 1 = a preview is playing (RT clears it when the buffer runs out).
    preview_on: AtomicU8,
    /// v40: set by the RT thread when the pool drains naturally (the voice
    /// ran out of samples). The UI retires the dead pool on the next frame
    /// (`take_preview_drained`) so stale Arc buffers stop pinning memory
    /// and a freshly built RT handler can never reseed a dead voice at
    /// cursor 0 (the "preview plays forever / replays on its own" report).
    preview_drained: AtomicBool,
    /// Samples consumed by the YOUNGEST preview voice, republished per RT
    /// block — the piano-roll playhead follows its own preview (transport
    /// does not move while auditioning, so reading `pos` left the bar
    /// permanently static, the v10.2 report).
    preview_pos: AtomicU64,
    /// v258 (card t_a21b9228): bumped once per RT block whose master peak
    /// clears the -70 dBFS activity floor. Counter MOVEMENT tells the
    /// paint tier "audio is observable right now" (the master meter is
    /// live) without the GUI ever reading audio buffers; silence costs a
    /// single compare per block. Consumed by the v251 heartbeat decision
    /// in `ui::App::logic`.
    audio_activity: AtomicU64,
    /// v38 R1: piano-roll AUDITION voice pool (see `play_audition`). Each
    /// voice stages `(relative sample, kind, ch, d1, d2)` events through a
    /// track's LIVE synth + chain — the offline `bounce_track_preview`
    /// path re-instantiated the plugin per click (lag, lost clicks, and
    /// the leaked-instance churn behind "the roll kills the app after a
    /// while"). Interactive auditions NEVER instantiate plugins anymore.
    aud_voices: std::sync::Mutex<Arc<Vec<AudVoiceReq>>>,
    aud_vid: AtomicU64,
    /// v1630: voices up to this vid are released (see `release_audition`).
    aud_rel: AtomicU64,
    /// v1630: highest voice vid the RT has played for [`AUD_MIN_MS`].
    aud_ripe: AtomicU64,
    aud_gen: AtomicU64,
    /// true while a voice pool exists / held notes ring (RT clears when
    /// drained; UI sets on every play_audition).
    aud_on: AtomicBool,
    /// Samples consumed by the YOUNGEST audition voice (roll playhead).
    aud_pos: AtomicU64,
    /// v40: RT set-on-drain flag for the audition pool (mirrors
    /// `preview_drained`); the UI retires the engine-side pool when it
    /// takes this, same one-frame-later contract.
    aud_drained: AtomicBool,
}

/// v46: pseudo-track id of the DEFAULT (no track picked) roll audition
/// route. Its voice renders through a dedicated headless instance in the RT
/// and mixes dead-centre into the master, exactly like asset previews —
/// the audition never touches any real track's mixer, synth or bus.
pub const AUD_PV: usize = usize::MAX;

/// v38 R1: one requested audition voice. `ev` MUST be sorted by
/// (sample, kind) — kind order puts offs (0) before ons (3) at equal
/// samples — the RT advance loop relies on it.
/// v46: `inst` = the HEADLESS SYNTH COPY this voice renders through.
/// Script synths and the default route carry a private copy. v1520:
/// hosted plugins carry `None` and play the track's LIVE instance, the only
/// one holding the loaded preset; their release sends note-offs for exactly
/// what the voice still holds.
#[derive(Clone)]
pub struct AudVoiceReq {
    pub vid: u64,
    pub track: usize,
    pub ev: std::sync::Arc<[MidiEv]>,
    pub inst: Option<Arc<SynthHandle>>,
}

/// v1630: shortest time a clicked key sounds. A click can be shorter than
/// one audio block, so ending it on the UI's clock can end it unheard.
const AUD_MIN_MS: u64 = 100;

/// v1630: a held key, i.e. note-ons at sample 0 and nothing after them.
fn aud_held_key(req: &AudVoiceReq) -> bool {
    req.ev.iter().all(|e| e.0 == 0 && e.1 == 3)
}

/// Held (staged-but-not-yet-off) note count of a voice at cursor `cur`.
/// Used on voice replacement/purge so a dying audition never leaves a
/// synth ringing. Sorted-`ev` assumption as in `AudVoiceReq`.
pub fn aud_pending(ev: &[(u64, u8, u8, u8, u8)], cur: u64) -> i32 {
    let mut p = 0i32;
    for &(off, kind, ..) in ev.iter() {
        if off >= cur {
            break;
        }
        match kind {
            3 => p += 1,
            0 => p -= 1,
            _ => {}
        }
    }
    p.max(0)
}

/// v1520: what a live-instance audition voice leaves engaged at cursor
/// `cur`: unreleased notes (bit = note, per channel) and channel masks of
/// moved bend / pressure and pedals left down.
#[derive(Default, Debug, PartialEq)]
pub(crate) struct AudLeft {
    pub notes: [u128; 16],
    pub bend: u16,
    pub pressure: u16,
    pub sustain: u16,
    pub sostenuto: u16,
}

pub(crate) fn aud_leftovers(ev: &[(u64, u8, u8, u8, u8)], cur: u64) -> AudLeft {
    let mut left = AudLeft::default();
    let set = |m: &mut u16, bit: u16, on: bool| *m = if on { *m | bit } else { *m & !bit };
    for &(off, kind, ch, d1, d2) in ev.iter() {
        if off >= cur {
            break;
        }
        let c = (ch & 0x0F) as usize;
        let bit = 1u16 << c;
        match kind {
            3 => left.notes[c] |= 1u128 << (d1 & 0x7F),
            0 => left.notes[c] &= !(1u128 << (d1 & 0x7F)),
            1 if d1 == 64 => set(&mut left.sustain, bit, d2 >= 64),
            1 if d1 == 66 => set(&mut left.sostenuto, bit, d2 >= 64),
            2 => set(&mut left.pressure, bit, d2 > 0),
            5 => set(&mut left.bend, bit, (d1, d2) != (0, 64)),
            KIND_CURVE => left.bend |= bit,
            _ => {}
        }
    }
    left
}

/// v1520: queue the events that return the live instance of track `t` to
/// rest after an audition voice. Only what the voice itself moved: the
/// instance is shared with the clips and the keyboard, so no all-off.
/// RT never grows `q`: events past its preallocated capacity are dropped.
fn aud_queue_release(q: &mut Vec<(usize, AudRow)>, t: usize, left: &AudLeft) {
    let mut push = |kind: u8, ch: usize, d1: u8, d2: u8| {
        if q.len() < q.capacity() {
            q.push((t, (0, kind, ch as u8, d1, d2)));
        }
    };
    for (c, &held) in left.notes.iter().enumerate() {
        let mut m = held;
        while m != 0 {
            push(0, c, m.trailing_zeros() as u8, 0);
            m &= m - 1;
        }
        let bit = 1u16 << c;
        if left.sustain & bit != 0 {
            push(1, c, 64, 0);
        }
        if left.sostenuto & bit != 0 {
            push(1, c, 66, 0);
        }
        if left.pressure & bit != 0 {
            push(2, c, 0, 0);
        }
        if left.bend & bit != 0 {
            push(5, c, 0, 64);
        }
    }
}

/// v295 (card t_26d68e96): may the RT drop this audition voice from its
/// live list after staging a block? Only when every event is staged AND no
/// staged note-on is still unreleased at cursor `cur`. A held note (the
/// roll's press-and-hold audition: one note-on, no note-off) keeps its
/// voice listed until it LEAVES the pool, so the generation handler can
/// all-off its pitch when a stop+play swap replaces it (twin of the inline
/// RT call — `Proc` cannot be built in unit tests).
pub fn aud_voice_retired(all_staged: bool, ev: &[(u64, u8, u8, u8, u8)], cur: u64) -> bool {
    all_staged && aud_pending(ev, cur) <= 0
}

impl Engine {
    pub fn new() -> Arc<Self> {
        let mut rec_bufs = [std::ptr::null_mut::<f32>(); MAX_LOOPS];
        for buf in rec_bufs.iter_mut() {
            let mut v = vec![0f32; LOOP_CAP as usize];
            *buf = v.as_mut_ptr();
            std::mem::forget(v); // ownership transfers to the engine
        }
        Arc::new(Self {
            rec_bufs,
            auto_disp: core::array::from_fn(|_| {
                core::array::from_fn(|_| AtomicU32::new(f32::NAN.to_bits()))
            }),
            rec_len: core::array::from_fn(|_| AtomicU32::new(0)),
            rec_state: core::array::from_fn(|_| AtomicU8::new(TR_IDLE)),
            rec_at: core::array::from_fn(|_| AtomicU64::new(0)),
            rec_preview: core::array::from_fn(|_| AtomicBool::new(false)),
            rec_pv_active: core::array::from_fn(|_| AtomicBool::new(false)),
            rec_loop: core::array::from_fn(|_| AtomicBool::new(false)),
            rec_loop_active: core::array::from_fn(|_| AtomicBool::new(false)),
            latency: AtomicU32::new(0),
            rec_skip: core::array::from_fn(|_| AtomicU32::new(0)),
            take_pending: [AtomicU64::new(0), AtomicU64::new(0)],
            dev_bufs: core::array::from_fn(|_| AtomicPtr::new(std::ptr::null_mut())),
            dev_len: AtomicU32::new(0),
            fan_start: core::array::from_fn(|_| AtomicU32::new(0)),
            fan_live: core::array::from_fn(|_| AtomicBool::new(false)),
            fan_mask: AtomicU64::new(0),
            transport_on: AtomicU8::new(0),
            loop_tl: AtomicU8::new(1),
            loop_start: AtomicU64::new(0),
            loop_end: AtomicU64::new(0),
            pos: AtomicU64::new(0),
            recording: AtomicBool::new(false),
            mpe: AtomicBool::new(false),
            seek: AtomicU64::new(NO_SEEK),
            // Empty project: an idle timeline as long as a take buffer, so
            // an empty project never presents a 1-sample loop grid. The GUI
            // replaces this with the real length via
            // Cmd::SetProject on every edit.
            proj_len: AtomicU64::new(LOOP_CAP as u64),
            track_on: core::array::from_fn(|_| AtomicU8::new(1)),
            solo: core::array::from_fn(|_| AtomicU8::new(0)),
            chain_on: core::array::from_fn(|_| AtomicU8::new(1)),
            solo_n: AtomicU64::new(0),
            poly_voices: std::sync::Mutex::new(Arc::new(Vec::new())),
            poly_gen: AtomicU64::new(0),
            track_poly: core::array::from_fn(|_| AtomicU8::new(0)),
            vol: core::array::from_fn(|_| AtomicU32::new(1.0f32.to_bits())),
            trk_gain: core::array::from_fn(|_| AtomicU32::new(1.0f32.to_bits())),
            sc_send_lo: core::array::from_fn(|_| AtomicU64::new(0)),
            sc_send_hi: core::array::from_fn(|_| AtomicU64::new(0)),
            sc_recv: core::array::from_fn(|_| AtomicU32::new(1.0f32.to_bits())),
            sc_slot_union_lo: AtomicU64::new(0),
            sc_slot_union_hi: AtomicU64::new(0),
            pan: core::array::from_fn(|_| AtomicU32::new(0.5f32.to_bits())),
            route_lo: core::array::from_fn(|_| AtomicU64::new(0)),
            route_hi: core::array::from_fn(|_| AtomicU64::new(0)),
            // Default destination set = {MASTER}: exactly today's behavior.
            route_master: core::array::from_fn(|_| AtomicU8::new(1)),
            route_gen: AtomicU64::new(0),
            note_dest: core::array::from_fn(|_| AtomicU8::new(note_route::NONE)),
            selected: AtomicU8::new(0),
            selection: [AtomicU64::new(1), AtomicU64::new(0)],
            monitor_on: AtomicBool::new(true),
            midi_live: AtomicBool::new(true),
            midi_rec_arm: core::array::from_fn(|_| AtomicBool::new(false)),
            midi_bound: std::sync::Mutex::new(Arc::new(BoundSet::default())),
            midi_bound_gen: AtomicU64::new(0),
            fx: std::sync::Mutex::new(Arc::new(core::array::from_fn(|_| TrackFx::default()))),
            fx_gen: AtomicU64::new(0),
            master_fx: std::sync::Mutex::new(TrackFx::default()),
            assets: std::sync::Mutex::new(Arc::new(Vec::new())),
            assets_gen: AtomicU64::new(0),
            arr: std::sync::Mutex::new(Arc::new(Arrangement::new())),
            arr_gen: AtomicU64::new(0),
            xf_table: std::sync::Mutex::new(Arc::new([])),
            xf_table_gen: AtomicU64::new(0),
            clip_xf: std::sync::Mutex::new(Arc::new(
                (0..MAX_LOOPS).map(|_| ClipXfCfg::default()).collect(),
            )),
            clip_xf_gen: AtomicU64::new(0),
            midi: std::sync::Mutex::new(Arc::new(Vec::new())),
            midi_gen: AtomicU64::new(0),
            tempo: std::sync::Mutex::new(None),
            tempo_gen: AtomicU64::new(0),
            src_proj: std::sync::Mutex::new(None),
            bake_cache: std::sync::Mutex::new(Vec::new()),
            auto: std::sync::Mutex::new(Arc::new(Vec::new())),
            auto_gen: AtomicU64::new(0),
            auto_miss: Arc::new(AtomicBool::new(false)),
            synths: std::sync::Mutex::new(Arc::new(core::array::from_fn(|_| None))),
            synths_gen: AtomicU64::new(0),
            default_synth: std::sync::Mutex::new(None),
            vsts_gen: AtomicU64::new(0),
            vst_refreshed: AtomicU64::new(0),
            vst_held: std::sync::Mutex::new(Vec::new()),
            sample_rate: AtomicU32::new(0),
            synth_output: synth_output::SynthOutput::new(),
            preview_output: synth_output::SynthOutput::new(),
            count_in_req: AtomicU32::new(0),
            count_in_left: AtomicU64::new(0),
            metro_on: AtomicU8::new(0),
            metro_bpm: AtomicU32::new(120),
            metro_sub: AtomicU32::new(1),
            metro_num: AtomicU32::new(4),
            preview_voices: std::sync::Mutex::new(Arc::new(Vec::new())),
            preview_vid: AtomicU64::new(0),
            preview_gen: AtomicU64::new(0),
            preview_on: AtomicU8::new(0),
            preview_drained: AtomicBool::new(false),
            preview_pos: AtomicU64::new(0),
            audio_activity: AtomicU64::new(0),
            aud_voices: std::sync::Mutex::new(Arc::new(Vec::new())),
            aud_vid: AtomicU64::new(0),
            aud_rel: AtomicU64::new(0),
            aud_ripe: AtomicU64::new(0),
            aud_gen: AtomicU64::new(0),
            aud_on: AtomicBool::new(false),
            aud_pos: AtomicU64::new(0),
            aud_drained: AtomicBool::new(false),
        })
    }

    // ---- take capture (audio thread writes, manager reads while quiesced) --

    /// Capture one dry-mixed sample into track i while recording. Returns
    /// true once the buffer is full (caller should auto-stop the take). The
    /// length counter never exceeds LOOP_CAP: the check happens before
    /// advancing, so a take that hits capacity mid-frame can't overshoot.
    #[inline]
    pub fn rec_sample(&self, i: usize, v: f32) -> bool {
        // Latency compensation: a fresh take discards its first `latency`
        // input samples (armed in `start_rec`) so the click of the button
        // that started recording — heard a few ms late through the mic —
        // becomes the take's FIRST sample instead of landing ms into it.
        let skip = self.rec_skip[i].load(Ordering::Relaxed);
        if skip > 0 {
            self.rec_skip[i].store(skip - 1, Ordering::Relaxed);
            return false;
        }
        let off = self.rec_len[i].load(Ordering::Relaxed) as u64;
        if off < LOOP_CAP as u64 {
            self.rec_write(i, off as u32, v);
            self.rec_len[i].store((off + 1) as u32, Ordering::Relaxed);
            false
        } else {
            true
        }
    }

    #[inline]
    pub fn rec_write(&self, i: usize, off: u32, v: f32) {
        unsafe { self.rec_bufs[i].add(off as usize).write(v) };
    }

    #[cfg(test)] // v585: latency-take pin readback only (was allow(dead_code))
    #[inline]
    fn rec_read(&self, i: usize, off: u32) -> f32 {
        unsafe { *self.rec_bufs[i].add(off as usize) }
    }

    pub fn rec_state_of(&self, i: usize) -> u8 {
        self.rec_state[i].load(Ordering::Relaxed)
    }

    /// RT: this track hit buffer capacity — flag the take for the manager
    /// to pick up and ship to the GUI.
    #[inline]
    pub fn mark_take_pending(&self, i: usize) {
        self.take_pending[i / 64].fetch_or(1u64 << (i % 64), Ordering::SeqCst);
    }

    /// v172 fix: CLEAR the capacity-pending bit. The v0.10 128-track
    /// widening replaced toggle_record's hand-written
    /// `fetch_and(!(1 << i))` with `mark_take_pending` — the bit direction
    /// inverted, so every user-stopped take got flagged pending again and
    /// the manager's next idle claim shipped the SAME take a second time
    /// (the "recording always makes 2 clips" report, card t_627ee9f3).
    #[inline]
    pub fn clear_take_pending(&self, i: usize) {
        self.take_pending[i / 64].fetch_and(!(1u64 << (i % 64)), Ordering::SeqCst);
    }

    /// Manager: claim every flagged take (returns a bitmask; bit `i` =
    /// track `i` has a capacity-stopped take ready to copy).
    pub fn claim_takes(&self) -> u128 {
        // Two swaps are individually atomic; a bit set between them is simply
        // claimed by the following claim (no lost updates, claim order
        // irrelevant for the take queue).
        let lo = self.take_pending[0].swap(0, Ordering::SeqCst) as u128;
        let hi = self.take_pending[1].swap(0, Ordering::SeqCst) as u128;
        lo | (hi << 64)
    }

    pub fn rec_len_of(&self, i: usize) -> u32 {
        self.rec_len[i].load(Ordering::Relaxed)
    }

    /// Playhead position when track `i`'s current take started.
    pub fn rec_at(&self, i: usize) -> u64 {
        self.rec_at[i].load(Ordering::Relaxed)
    }

    /// v42 "p": arm/disarm preview mode for the NEXT take on track i.
    pub fn set_rec_preview(&self, i: usize, on: bool) {
        if let Some(a) = self.rec_preview.get(i) {
            a.store(on, Ordering::Relaxed);
        }
    }

    /// v42: true while the running take on track i is a preview take
    /// (track-bus source, transport-following).
    pub fn rec_is_preview(&self, i: usize) -> bool {
        self.rec_pv_active
            .get(i)
            .is_some_and(|a| a.load(Ordering::Relaxed))
    }

    /// v42 loop record: arm the NEXT take (and keep the live one flagged)
    /// as a LOOP take: the timeline wrap commits each pass as a take of its
    /// own and RT restarts capture ~50 ms after the wrap, so every pass
    /// stacks as a child clip — additive by playback.
    pub fn set_rec_loop(&self, i: usize, on: bool) {
        if let Some(a) = self.rec_loop.get(i) {
            a.store(on, Ordering::Relaxed);
        }
        if !on {
            self.stop_rec_loop(i);
        }
    }

    /// v42: armed (not yet snapshotted) preview / loop flags — headless
    /// pins read these (v585: no production reader); the RT reads only the
    /// snapshots.
    #[cfg(test)] // v585: in-crate pins only (zero production callers)
    pub fn rec_preview_armed(&self, i: usize) -> bool {
        self.rec_preview
            .get(i)
            .is_some_and(|a| a.load(Ordering::Relaxed))
    }

    #[cfg(test)] // v585: in-crate pins only (zero production callers)
    pub fn rec_loop_armed(&self, i: usize) -> bool {
        self.rec_loop
            .get(i)
            .is_some_and(|a| a.load(Ordering::Relaxed))
    }

    pub fn rec_is_loop(&self, i: usize) -> bool {
        self.rec_loop_active
            .get(i)
            .is_some_and(|a| a.load(Ordering::Relaxed))
    }

    /// End the loop for good (user STOP, take cap, transport stop): clears
    /// armed AND live flags. Pass commits keep both set.
    pub fn stop_rec_loop(&self, i: usize) {
        if let Some(a) = self.rec_loop.get(i) {
            a.store(false, Ordering::Relaxed);
        }
        if let Some(a) = self.rec_loop_active.get(i) {
            a.store(false, Ordering::Relaxed);
        }
    }

    /// v42: the loop pass hand-off must not re-arm the input latency skip
    /// (only the very first take start follows a button press).
    pub fn clear_rec_skip(&self, i: usize) {
        self.rec_skip[i].store(0, Ordering::Relaxed);
    }

    /// Zero the take buffer, arm the latency-compensation skip, remember the
    /// playhead, and start capturing on track i.
    pub fn start_rec(&self, i: usize) {
        self.rec_state[i].store(TR_IDLE, Ordering::Relaxed);
        let buf = unsafe { std::slice::from_raw_parts_mut(self.rec_bufs[i], LOOP_CAP as usize) };
        buf.fill(0.0f32);
        self.rec_len[i].store(0, Ordering::Relaxed);
        // v42: snapshot the preview arming (flipping the checkbox mid-take
        // must never retarget a running take).
        self.rec_pv_active[i].store(
            self.rec_preview[i].load(Ordering::Relaxed),
            Ordering::Relaxed,
        );
        // v42: the loop arming ORs with a live loop flag so a mid-loop
        // restart keeps the take flagged without re-arming anything.
        let la = self.rec_loop[i].load(Ordering::Relaxed)
            || self.rec_loop_active[i].load(Ordering::Relaxed);
        self.rec_loop_active[i].store(la, Ordering::Relaxed);
        // Snapshot the compensation at arm time: changing latency mid-take
        // must never retroactively shift a recording in progress.
        self.rec_skip[i].store(self.latency.load(Ordering::Relaxed), Ordering::Relaxed);
        self.rec_at[i].store(self.pos.load(Ordering::Relaxed), Ordering::Relaxed);
        self.rec_state[i].store(TR_REC, Ordering::Relaxed);
    }

    /// Stop capturing on track i (state first, so RT releases the buffer)
    /// and clone the take's content. The caller must let one or two audio
    /// cycles elapse between the stop and this read (same discipline the old
    /// clear/quantize used); `ship_take` on the manager wraps that.
    pub fn copy_take(&self, i: usize) -> (u64, Arc<[f32]>, bool) {
        self.rec_state[i].store(TR_IDLE, Ordering::Relaxed);
        let n = self.rec_len[i].load(Ordering::Relaxed) as usize;
        let data = unsafe { std::slice::from_raw_parts(self.rec_bufs[i], n) };
        let preview = self.rec_pv_active[i].load(Ordering::Relaxed);
        self.rec_preview[i].store(false, Ordering::Relaxed);
        self.rec_pv_active[i].store(false, Ordering::Relaxed);
        (
            self.rec_at[i].load(Ordering::Relaxed),
            Arc::from(data),
            preview,
        )
    }

    /// v169: manager-thread copy of the take frames `[from, len)` currently
    /// captured on track `i` (the take keeps rolling — unlike `copy_take`
    /// this never touches state). Same quiesce discipline as `copy_take`'s
    /// caller: only indices below `len` are read, and the RT cursor only
    /// ever advances, so frames below the (post-sleep) snapshot of `len`
    /// were committed before this read.
    pub fn copy_take_delta(&self, i: usize, from: usize) -> Arc<[f32]> {
        let n = (self.rec_len[i].load(Ordering::Relaxed) as usize).min(LOOP_CAP as usize);
        let from = from.min(n);
        let data = unsafe { std::slice::from_raw_parts(self.rec_bufs[i].add(from), n - from) };
        Arc::from(data)
    }

    // ---- v172 per-device fan capture (manager-side API) --------------------

    /// v172: allocate the fan capture buffers. Called by the MANAGER at the
    /// record arm (never on the RT thread — this allocates). Idempotent;
    /// the pointer publish is a Release store the RT sees with Acquire
    /// before any fresh arm can write through it.
    pub fn ensure_dev_bufs(&self) {
        for slot in self.dev_bufs.iter() {
            if slot.load(Ordering::Relaxed).is_null() {
                let mut v = vec![0f32; LOOP_CAP as usize];
                let p = v.as_mut_ptr();
                std::mem::forget(v); // ownership transfers to the engine
                slot.store(p, Ordering::Release);
            }
        }
    }

    /// RT: write one sample into slot `s` at the shared cursor offset.
    /// A null slot buffer (arm raced the alloc — never after
    /// `ensure_dev_bufs`) silently skips the write.
    #[inline]
    pub fn dev_write(&self, s: usize, off: u32, v: f32) {
        let p = self.dev_bufs[s].load(Ordering::Relaxed);
        if !p.is_null() {
            unsafe { p.add(off as usize).write(v) };
        }
    }

    pub fn dev_len_of(&self) -> u32 {
        self.dev_len.load(Ordering::Relaxed).min(LOOP_CAP)
    }
    pub fn fan_live_of(&self, i: usize) -> bool {
        self.fan_live[i].load(Ordering::Relaxed)
    }
    pub fn fan_start_of(&self, i: usize) -> u32 {
        self.fan_start[i].load(Ordering::Relaxed)
    }
    pub fn fan_mask_of(&self) -> u64 {
        self.fan_mask.load(Ordering::Relaxed)
    }
    /// Frames captured so far for track i's fan take (0 before the run
    /// passes its start offset).
    pub fn fan_frames_of(&self, i: usize) -> u32 {
        self.dev_len_of().saturating_sub(self.fan_start_of(i) as usize as u32)
    }

    /// v172: manager-thread copy of track i's fan take frames for slot
    /// `slot`, from this take's start to the committed cursor. Quiesce
    /// follows `copy_take`: the caller stopped this take and slept past a
    /// block; frames below the snapshot cursor were committed before the
    /// read even while another fan take keeps the run rolling (RT writes
    /// at the cursor only).
    pub fn copy_dev_take(&self, i: usize, slot: usize) -> Arc<[f32]> {
        self.copy_dev_take_delta(i, slot, 0)
    }

    /// v172: partial variant for the live-ghost pump — skip `base` frames
    /// past the take start (never touches state).
    pub fn copy_dev_take_delta(&self, i: usize, slot: usize, base: usize) -> Arc<[f32]> {
        let start = (self.fan_start_of(i) as usize + base).min(self.dev_len_of() as usize);
        let end = self.dev_len_of() as usize;
        if slot >= MAX_SLOTS || end <= start {
            return Arc::from(Vec::new());
        }
        let p = self.dev_bufs[slot].load(Ordering::Acquire);
        if p.is_null() {
            return Arc::from(Vec::new());
        }
        unsafe { Arc::from(std::slice::from_raw_parts(p.add(start), end - start)) }
    }

    // ---- global transport ---------------------------------------------------

    pub fn transport_on(&self) -> bool {
        self.transport_on.load(Ordering::Relaxed) != 0
    }

    pub fn set_transport(&self, on: bool) {
        // v439: a stop drops a never-consumed lead-in request (no RT ran
        // between arm and stop - a stale request must not gate MIDI capture).
        if !on {
            self.count_in_req.store(0, Ordering::Relaxed);
        }
        self.transport_on.store(on as u8, Ordering::Relaxed);
    }

    /// v439: ask for `bars` bars of metronome lead-in on the NEXT transport
    /// start (only {1,2,4} count; 0 / anything else = none). The RT consumes
    /// the request on the transport's rising edge: the playhead and every
    /// recorder hold for the lead-in, then the take begins on the exact
    /// downbeat sample. Call BEFORE the transport flag goes on — the fence
    /// pairs with the RT's (see `Proc::cin_begin`) so an RT that saw the
    /// transport on also sees this request.
    pub fn request_count_in(&self, bars: u32) {
        self.count_in_req
            .store(crate::config::sanitize_count_in(bars), Ordering::Relaxed);
        std::sync::atomic::fence(Ordering::SeqCst);
    }

    /// v439: the pending (not yet consumed) lead-in request, in bars.
    pub fn count_in_request(&self) -> u32 {
        self.count_in_req.load(Ordering::Relaxed)
    }

    /// v439: lead-in samples still to play (0 = not counting in).
    pub fn count_in_remaining(&self) -> u64 {
        self.count_in_left.load(Ordering::Relaxed)
    }

    /// v439: true while the count-in lead-in is playing — the playhead is
    /// held and no recorder captures; GUI-side MIDI/automation capture must
    /// wait for the downbeat too.
    pub fn counting_in(&self) -> bool {
        self.count_in_remaining() != 0 || self.count_in_request() != 0
    }

    /// v37 R5: mirror of "some recorder is armed" (UI publishes whenever
    /// any take/MIDI/automation recorder arms or disarms). While set, the
    /// RT transport never wraps its loop — the take window is whatever
    /// the user records.
    pub fn set_recording(&self, on: bool) {
        self.recording.store(on, Ordering::Relaxed);
    }

    pub fn recording(&self) -> bool {
        self.recording.load(Ordering::Relaxed)
    }

    /// v42/MPE: publish the Settings menu's "MPE support" switch.
    pub fn set_mpe(&self, on: bool) {
        self.mpe.store(on, Ordering::Relaxed);
    }

    pub fn mpe(&self) -> bool {
        self.mpe.load(Ordering::Relaxed)
    }

    /// v37 test seam: publish a playhead position exactly the way RT does
    /// (NULL_AUDIO never starts the RT thread, so headless pins need the
    /// same single atomic write the RT publish performs).
    #[cfg(test)]
    pub fn force_pos(&self, p: u64) {
        self.pos.store(p, Ordering::Relaxed);
    }

    pub fn loop_tl(&self) -> bool {
        self.loop_tl.load(Ordering::Relaxed) != 0
    }
    pub fn set_loop_region(&self, start: u64, end: u64) {
        self.loop_start.store(start, Ordering::Relaxed);
        self.loop_end.store(end, Ordering::Relaxed);
    }
    pub fn loop_region(&self) -> (u64, u64) {
        (
            self.loop_start.load(Ordering::Relaxed),
            self.loop_end.load(Ordering::Relaxed),
        )
    }

    /// v1306: publish the track selection. `active` is always a member, so
    /// an empty `set` means just the active track.
    pub fn set_selection(&self, active: usize, set: u128) {
        let active = active.min(MAX_LOOPS - 1);
        let set = set | (1u128 << active);
        self.selection[0].store(set as u64, Ordering::Relaxed);
        self.selection[1].store((set >> 64) as u64, Ordering::Relaxed);
        self.selected.store(active as u8, Ordering::Relaxed);
    }
    /// v1306: every selected track, bit t = track t.
    pub fn selection_mask(&self) -> u128 {
        u128::from(self.selection[0].load(Ordering::Relaxed))
            | (u128::from(self.selection[1].load(Ordering::Relaxed)) << 64)
    }
    /// Live input monitoring master switch (Settings checkbox).
    pub fn set_monitor_on(&self, on: bool) {
        self.monitor_on.store(on, Ordering::Relaxed);
    }
    pub fn monitor_on(&self) -> bool {
        self.monitor_on.load(Ordering::Relaxed)
    }
    /// v32: live MIDI → synth feed (Settings checkbox).
    pub fn set_midi_live(&self, on: bool) {
        self.midi_live.store(on, Ordering::Relaxed);
    }
    pub fn midi_live(&self) -> bool {
        self.midi_live.load(Ordering::Relaxed)
    }
    /// v32: MIDI-rec arming mirror (UI keeps this authoritative; the RT
    /// thread adds armed tracks to the live-feed target set).
    pub fn set_midi_rec_arm(&self, t: usize, on: bool) {
        if let Some(a) = self.midi_rec_arm.get(t) {
            a.store(on, Ordering::Relaxed);
        }
    }
    pub fn midi_rec_arm(&self, t: usize) -> bool {
        self.midi_rec_arm
            .get(t)
            .map(|a| a.load(Ordering::Relaxed))
            .unwrap_or(false)
    }
    /// v32: publish a fresh bound-message snapshot (bindings/learn/reset/
    /// project load). The RT thread sees it on the next block via the gen.
    pub fn set_midi_bound(&self, bs: BoundSet) {
        if let Ok(mut b) = self.midi_bound.lock() {
            *b = Arc::new(bs);
        }
        self.midi_bound_gen.fetch_add(1, Ordering::Relaxed);
    }
    pub fn midi_bound(&self) -> Arc<BoundSet> {
        self.midi_bound
            .lock()
            .map(|b| b.clone())
            .unwrap_or_else(|_| Arc::new(BoundSet::default()))
    }
    pub fn midi_bound_gen(&self) -> u64 {
        self.midi_bound_gen.load(Ordering::Relaxed)
    }
    /// The pass-through gain actually applied to live input: the selected
    /// track's amp when monitoring is on, hard zero when off. The RT mix
    /// gates through the same atomic — pinned by
    /// `monitoring_toggle_gates_live_input`.
    #[cfg(test)] // v585: observation API of that pin only (was allow(dead_code))
    fn monitor_amp(&self, sel_amp: f32) -> f32 {
        if self.monitor_on.load(Ordering::Relaxed) {
            sel_amp
        } else {
            0.0
        }
    }

    pub fn set_loop_tl(&self, on: bool) {
        self.loop_tl.store(on as u8, Ordering::Relaxed);
    }

    /// Current playhead position (samples).
    pub fn pos(&self) -> u64 {
        self.pos.load(Ordering::Relaxed)
    }

    /// Request a playhead move. RT swaps `seek` at block start, so this is
    /// safe while the transport runs (scrubbing). v456: the playhead is
    /// placeable ANYWHERE (empty project or not) — bounded only by the
    /// [`SEEK_MAX`] sanity ceiling, never by the project end — so the user
    /// can park it in the tail grid, paste clips there, and arm recording
    /// beyond the last measure. v474: playing from there rolls on until
    /// STOP — nothing clamps or parks the playhead.
    pub fn seek_to(&self, p: u64) {
        let p = p.min(SEEK_MAX);
        self.pos.store(p, Ordering::Relaxed);
        self.seek.store(p, Ordering::Relaxed);
    }

    pub fn take_seek(&self) -> Option<u64> {
        match self.seek.swap(NO_SEEK, Ordering::Relaxed) {
            NO_SEEK => None,
            p => Some(p),
        }
    }

    pub fn proj_len(&self) -> u64 {
        self.proj_len.load(Ordering::Relaxed)
    }

    // ---- mixer --------------------------------------------------------------
    /// v35 R1: automation drives REAL controls. While a curve owns its
    /// target, the value also lands on the manual control itself (the
    /// engine atomic every fallback / mirror / export reads): pausing
    /// holds it, seeking outside the clip keeps it, and the user grabs
    /// the control FROM the automated value. (Master out is stored by the
    /// caller — the atomic lives on the Backend.) Called once per RT block
    /// after the control-rate pass — RT-safe (atomic stores only).
    pub fn apply_auto_real(&self, auto: &AutoOut) {
        for t in 0..MAX_LOOPS {
            if let Some(v) = auto.vol[t] {
                self.vol[t].store(v.max(0.0).to_bits(), Ordering::Relaxed);
            }
            if let Some(g) = auto.gain[t] {
                self.trk_gain[t].store(g.max(0.0).to_bits(), Ordering::Relaxed);
            }
            if let Some(pn) = auto.pan[t] {
                self.pan[t].store(pn.to_bits(), Ordering::Relaxed);
            }
        }
        if let Some(tb) = auto.tempo {
            self.metro_bpm.store(tb, Ordering::Relaxed);
        }
    }

    /// v34 R11: last automation-driven vol/gain/pan for a track, in
    /// amplitude space (pan in -1..1). NAN = manual control — the mixer
    /// faders display these so they animate with automation.
    /// v35 R1: live metro tempo (the real control automation drives).
    pub fn metro_bpm_now(&self) -> u32 {
        self.metro_bpm.load(Ordering::Relaxed)
    }

    pub fn auto_live(&self, i: usize) -> [f32; 3] {
        core::array::from_fn(|k| f32::from_bits(self.auto_disp[k][i].load(Ordering::Relaxed)))
    }

    pub fn track_on(&self, i: usize) -> bool {
        self.track_on[i].load(Ordering::Relaxed) != 0
    }

    pub fn set_track_on(&self, i: usize, on: bool) {
        self.track_on[i].store(on as u8, Ordering::Relaxed);
    }

    /// v215: is track `i` soloed?
    pub fn track_solo(&self, i: usize) -> bool {
        self.solo[i].load(Ordering::Relaxed) != 0
    }

    /// v402: is track `i`'s whole mixer chain enabled? (default true;
    /// out-of-range reads as enabled.)
    pub fn chain_enabled(&self, i: usize) -> bool {
        self.chain_on.get(i).is_none_or(|a| a.load(Ordering::Relaxed) != 0)
    }

    /// v402: enable / bypass track `i`'s WHOLE chain (off-RT setter; the
    /// RT picks it up next block and ramps). Out-of-range is ignored.
    pub fn set_chain_enabled(&self, i: usize, on: bool) {
        if let Some(a) = self.chain_on.get(i) {
            a.store(on as u8, Ordering::Relaxed);
        }
    }

    /// v215: does ANY track carry a solo right now? (`false` = the solo
    /// filter is off; every track passes.)
    pub fn solo_active(&self) -> bool {
        self.solo_n.load(Ordering::Relaxed) > 0
    }

    /// v215: set track `i`'s solo flag (off-RT setter — GUI thread and the
    /// manager's command handler only; keeps `solo_n` exact).
    pub fn set_track_solo(&self, i: usize, on: bool) {
        let i = i.min(MAX_LOOPS - 1);
        let prev = self.solo[i].swap(on as u8, Ordering::Relaxed);
        match (prev != 0, on) {
            (false, true) => {
                self.solo_n.fetch_add(1, Ordering::Relaxed);
            }
            (true, false) => {
                self.solo_n.fetch_sub(1, Ordering::Relaxed);
            }
            _ => {}
        }
    }

    /// Latency compensation in samples (0 = off). Each fresh take discards
    /// this many leading input samples.
    pub fn latency_samples(&self) -> u32 {
        self.latency.load(Ordering::Relaxed)
    }

    /// Per-track playback volume (linear amplitude; 1.0 = 0 dB).
    pub fn loop_vol(&self, i: usize) -> f32 {
        f32::from_bits(self.vol[i].load(Ordering::Relaxed))
    }

    /// Set track `i`'s playback volume (linear amplitude; 0 = silence).
    pub fn set_loop_vol(&self, i: usize, amp: f32) {
        self.vol[i].store(amp.max(0.0).to_bits(), Ordering::Relaxed);
    }

    /// Per-track gain trim (linear amplitude; 1.0 = 0 dB).
    pub fn loop_gain(&self, i: usize) -> f32 {
        f32::from_bits(self.trk_gain[i].load(Ordering::Relaxed))
    }

    /// Set track `i`'s gain trim (linear amplitude; 0 = silence).
    pub fn set_loop_gain(&self, i: usize, amp: f32) {
        self.trk_gain[i].store(amp.max(0.0).to_bits(), Ordering::Relaxed);
    }

    /// v32 R5: which tracks key track `i`'s chain (bit k = source track).
    pub fn sc_send(&self, i: usize) -> u128 {
        (self.sc_send_hi[i].load(Ordering::Relaxed) as u128) << 64
            | self.sc_send_lo[i].load(Ordering::Relaxed) as u128
    }

    /// Route `mask` as track `i`'s sidechain sources. The self-bit is
    /// cleared on the way in — self-keying is always off (would be
    /// feeding a track's own output back into its own detector).
    pub fn set_sc_send(&self, i: usize, mask: u128) {
        let m = mask & !(1u128 << i);
        self.sc_send_lo[i].store(m as u64, Ordering::Relaxed);
        self.sc_send_hi[i].store((m >> 64) as u64, Ordering::Relaxed);
    }

    /// v97 (sc-4): receive-side level of one (target, source) sidechain
    /// route — this send's contribution to the target's summed SC row.
    /// Unity (1.0) is the default and mirrors the pre-v97 always-unity sum.
    pub fn sc_recv_gain(&self, t: usize, s: usize) -> f32 {
        f32::from_bits(self.sc_recv[t * MAX_LOOPS + s].load(Ordering::Relaxed))
    }

    /// v97 (sc-4): set a route's receive level (clamped to >= 0; applies
    /// from the next audio block, like every SC setter).
    pub fn set_sc_recv_gain(&self, t: usize, s: usize, g: f32) {
        self.sc_recv[t * MAX_LOOPS + s].store(g.max(0.0).to_bits(), Ordering::Relaxed);
    }

    // v260 (SC-LISTEN): the v99 per-SENDER send gain/pan seam
    // (`sc_send_gain`/`set_sc_send_gain`/`sc_send_pan`/`set_sc_send_pan`)
    // is REMOVED — the user ruling of 2026-12-03 retires every
    // sender-side surface (docs/SIDECHAIN.md § LISTEN-ONLY model).
    // Key-level shaping lives on the consumer side only (v97 receive).

    /// v189 (MIX-SC-1): per-consumer sidechain source mask of chain slot
    /// `k` on track `t` (0 = the slot consumes the track-level feed).
    /// Out-of-range track/slot reads 0.
    #[cfg(test)] // v585: pin readback (the UI reads its own rows; zero production callers)
    pub fn sc_slot_src(&self, t: usize, k: usize) -> u128 {
        let tbl = self.fx.lock().unwrap();
        tbl.get(t)
            .and_then(|c| c.slots().get(k))
            .map_or(0, |s| s.sc_srcs)
    }

    /// v189 (MIX-SC-1): set the per-consumer sidechain source mask of
    /// chain slot `k` on track `t` — that slot's detector listens to
    /// EXACTLY the tracks in `m` (never the track-level send mask;
    /// docs/SIDECHAIN.md § per-consumer). The self bit is cleared on the
    /// way in (the `set_sc_send` law). The edit rides the whole-chain
    /// republish (v80 bypass law): the RT chain cache picks it up via
    /// `fx_gen`, and the published slot-source union behind
    /// [`Self::sc_src_mask`] is recomputed. Returns false (no edit) when
    /// (t, k) does not address an installed slot.
    pub fn set_sc_slot_src(&self, t: usize, k: usize, m: u128) -> bool {
        let m = m & !(1u128 << t);
        let mut tbl = self.fx.lock().unwrap();
        let Some(chain) = tbl.get(t) else { return false };
        if k >= chain.slots().len() {
            return false;
        }
        let mut slots: Vec<FxSlot> = chain.slots().to_vec();
        slots[k].sc_srcs = m;
        let edited = TrackFx {
            slots: Arc::new(slots),
        };
        let fresh = core::array::from_fn(|j| {
            if j == t {
                edited.clone()
            } else {
                tbl[j].clone()
            }
        });
        *tbl = Arc::new(fresh);
        drop(tbl);
        self.recompute_sc_slot_union();
        self.fx_gen.fetch_add(1, Ordering::Relaxed);
        true
    }

    /// v189: rebuild the published union of every slot's sidechain source
    /// mask (manager thread; takes the fx lock itself). Called by every
    /// chain publish: `set_track_fx` and `set_sc_slot_src`.
    fn recompute_sc_slot_union(&self) {
        let tbl = self.fx.lock().unwrap();
        let mut u = 0u128;
        for chain in tbl.iter() {
            for s in chain.slots() {
                u |= s.sc_srcs;
            }
        }
        drop(tbl);
        self.sc_slot_union_lo.store(u as u64, Ordering::Relaxed);
        self.sc_slot_union_hi
            .store((u >> 64) as u64, Ordering::Relaxed);
    }

    /// v189: true when track `t`'s chain receives ANY sidechain key —
    /// a track-level send OR some slot's own source list. The mixer
    /// `(SC)` tag must read through this (docs/MIXER-ROUTING.md § 9:
    /// the tag reads ONLY the SC tables, never routing).
    #[cfg(test)] // v585: pin readback (the mixer (SC) tag reads app.sc_send + its rows)
    pub fn sc_has_incoming(&self, t: usize) -> bool {
        if self.sc_send(t) != 0 {
            return true;
        }
        let tbl = self.fx.lock().unwrap();
        tbl.get(t)
            .is_some_and(|c| c.slots().iter().any(|s| s.sc_srcs != 0))
    }

    // ---- v186 (MIX-RT-1): track destination sets --------------------------
    // docs/MIXER-ROUTING.md is the law. Runtime form = track-destination
    // u128 mask (bit d = route to track d) + a MASTER byte; the u8 wire
    // encoding (255 = MASTER, 128..=254 reserved) converts in
    // `routing::{row_to_mask, mask_to_row}`. These atomics are DISJOINT from
    // the SC tables — no route write touches an SC atomic (§ 9).

    /// v186: track `i`'s track-destination mask (bit d = route to track d).
    /// MASTER is NOT a bit here — see `track_route_master` (§ 5: MAX_LOOPS
    /// consumes the whole u128, so master rides its own word).
    pub fn track_route(&self, i: usize) -> u128 {
        (self.route_hi[i].load(Ordering::Relaxed) as u128) << 64
            | self.route_lo[i].load(Ordering::Relaxed) as u128
    }

    /// v186: is track `i` routed to the master out? (default true; a
    /// master-off track with an empty mask is "nowhere" — legal since
    /// the v254 § 7 amendment.)
    pub fn track_route_master(&self, i: usize) -> bool {
        self.route_master[i].load(Ordering::Relaxed) != 0
    }

    /// v186: set track `i`'s destination set — applies from the next audio
    /// block (like every engine control setter; the RT re-materializes on
    /// the `route_gen` bump). Laws enforced HERE so no caller can store an
    /// illegal set: the self bit is cleared (a track never routes to itself
    /// — `set_sc_send` precedent). v254 (§ 7 amendment): the never-empty
    /// normalization is GONE — `mask == 0, master == false` stores as-is
    /// and means nowhere (the channel is inaudible; its SC sends stay a
    /// separate graph, docs/SIDECHAIN.md).
    pub fn set_track_route(&self, i: usize, mask: u128, master: bool) {
        let m = mask & !(1u128 << i);
        self.route_lo[i].store(m as u64, Ordering::Relaxed);
        self.route_hi[i].store((m >> 64) as u64, Ordering::Relaxed);
        self.route_master[i].store(master as u8, Ordering::Relaxed);
        self.route_gen.fetch_add(1, Ordering::Relaxed);
    }

    /// v1670: the track that plays the notes track `i`'s plugin generates.
    pub fn note_dest(&self, i: usize) -> Option<usize> {
        let d = self.note_dest.get(i)?.load(Ordering::Relaxed);
        (d != note_route::NONE).then_some(d as usize)
    }

    /// v1670: choose that track; `None` turns the route off. Refuses (false,
    /// nothing changed) an unknown track and a route that would feed notes
    /// back to their source. Applies from the next audio block.
    pub fn set_note_dest(&self, i: usize, dst: Option<usize>) -> bool {
        let ok = i < MAX_LOOPS
            && dst.is_none_or(|d| d < MAX_LOOPS && !note_route::closes_loop(|t| self.note_dest(t), i, d));
        if ok {
            self.note_dest[i].store(dst.map_or(note_route::NONE, |d| d as u8), Ordering::Relaxed);
        }
        ok
    }

    /// v186: true while EVERY track routes to {MASTER} only — today's
    /// untouched (bit-exact) mix path. Cheap scan, used by pins only (v585:
    /// no production caller); the RT derives the same verdict from its own
    /// snapshot.
    #[cfg(test)]
    pub fn routes_all_master(&self) -> bool {
        (0..MAX_LOOPS).all(|t| self.track_route(t) == 0 && self.track_route_master(t))
    }

    // v260 (SC-LISTEN): `sc_out_scale` (v99 sender gain x send-pan fold)
    // is REMOVED with the sender-side model — the tap scale is the plain
    // v95 law at both the live `sc_fold` and the export mirror.

    /// v95 (sc-3): union of every target's send mask = the set of tracks
    /// that key SOME chain this block. Read once per RT block; gates the
    /// mute/vol-independent tap (a muted SOURCE still collects clips and
    /// keys its targets — docs/SIDECHAIN.md).
    pub fn sc_src_mask(&self) -> u128 {
        let track = (0..MAX_LOOPS).fold(0u128, |m, t| m | self.sc_send(t));
        // v189 (MIX-SC-1): the v95 muted-source-still-keys gate must also
        // keep a per-slot consumer's muted sources rendering — the union
        // is maintained off-RT by the chain publishes (`set_track_fx`,
        // `set_sc_slot_src`), so this stays one pair of atomic loads.
        let slot = ((self.sc_slot_union_hi.load(Ordering::Relaxed) as u128) << 64)
            | self.sc_slot_union_lo.load(Ordering::Relaxed) as u128;
        track | slot
    }

    /// Per-track pan position ([0, 1]; 0.5 = centre).
    pub fn loop_pan(&self, i: usize) -> f32 {
        f32::from_bits(self.pan[i].load(Ordering::Relaxed))
    }

    /// Set track `i`'s pan position, clamped to [0, 1].
    pub fn set_loop_pan(&self, i: usize, p: f32) {
        self.pan[i].store(p.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    /// Replace track `i`'s live effect chain (manager thread). Any VST slot
    /// displaced by the swap is held until the audio thread has let go of it
    /// (see [`Self::drain_vst_held`]).
    pub fn set_track_fx(&self, i: usize, chain: TrackFx) {
        let mut t = self.fx.lock().unwrap();
        if let Some(old) = t.get(i) {
            let mut displaced = false;
            for s in old.slots() {
                if let FxKind::Vst(e) = &s.kind {
                    self.vst_held.lock().unwrap().push(e.clone());
                    displaced = true;
                }
            }
            if displaced {
                // Arms `drain_vst_held`: releasable only once the RT chain
                // cache has picked up this swap and stamped `vst_refreshed`.
                self.vsts_gen.fetch_add(1, Ordering::Relaxed);
            }
        }
        let fresh = core::array::from_fn(|k| if k == i { chain.clone() } else { t[k].clone() });
        *t = Arc::new(fresh);
        drop(t);
        // v189: every chain publish follows the slot-source union (the
        // swapped chain may carry per-consumer SC masks).
        self.recompute_sc_slot_union();
        self.fx_gen.fetch_add(1, Ordering::Relaxed);
    }

    /// Current effect-chain table (GUI snapshots; the RT handler picks it up
    /// when `fx_gen` moves — see `Proc::process`).
    pub fn fx_table(&self) -> Arc<[TrackFx; MAX_LOOPS]> {
        self.fx.lock().unwrap().clone()
    }

    pub fn fx_gen(&self) -> u64 {
        self.fx_gen.load(Ordering::Relaxed)
    }

    /// v272 (card t_caf1b643): replace the MASTER channel's chain
    /// (manager thread; the master strip's chain window is the only
    /// writer). Bumps the SAME `fx_gen` as the track table — one RT
    /// refresh guard picks up both. v272 law: the master chain carries
    /// SCRIPT slots only; no publish path builds a plugin slot (the
    /// project loader skips plugin rows in `master_chain` with an echo).
    pub fn set_master_fx(&self, chain: TrackFx) {
        *self.master_fx.lock().unwrap() = chain;
        self.fx_gen.fetch_add(1, Ordering::Relaxed);
    }

    /// v272: current master chain (GUI snapshots; the RT handler picks it
    /// up when `fx_gen` moves — same guard as `fx_table`).
    pub fn master_fx_table(&self) -> TrackFx {
        self.master_fx.lock().unwrap().clone()
    }

    // ---- project snapshots ----------------------------------------------------

    /// Replace the engine's project snapshot (any thread; RT refreshes when
    /// either generation moves).
    pub fn set_project(&self, assets: Arc<AssetTable>, arr: Arc<Arrangement>, len: u64) {
        *self.src_proj.lock().unwrap() = Some((assets.clone(), arr.clone(), len));
        self.publish_project(assets, arr, len);
    }

    /// v431: derive the PRESERVE RHYTHM warp (identity when no clip needs
    /// one - the same Arcs come back, so the default path is byte-for-byte
    /// today's) and publish the result.
    fn publish_project(&self, assets: Arc<AssetTable>, arr: Arc<Arrangement>, len: u64) {
        let (assets, arr, len) = derive_rhythm(
            &self.bake_cache, self.tempo_map().as_deref(), self.sample_rate(), assets, arr, len,
        );
        // v229 (OPT-R2): the clip-xf pair table is derived HERE (manager
        // thread — this runs from `manager_loop`, never in the RT
        // callback): the O(clips²) sweep + Vecs stay off the RT thread
        // even when clip drags push a project every frame. Publish
        // ORDER assets → arr → table (gen bumps last-of-each): the RT
        // refresh guard only swaps the table while its arr/assets
        // snapshots match the engine's CURRENT gens, so a mid-publish
        // reader never pairs a new table with stale snapshots.
        let table: Arc<[crate::arrange::XfPair]> = Arc::from(arr.xf_pair_table(
            &|id: u32| -> u64 {
                assets.get(id as usize).map(|d| d.len() as u64).unwrap_or(0)
            },
        ));
        *self.assets.lock().unwrap() = assets;
        self.assets_gen.fetch_add(1, Ordering::Relaxed);
        *self.arr.lock().unwrap() = arr;
        self.arr_gen.fetch_add(1, Ordering::Relaxed);
        *self.xf_table.lock().unwrap() = table;
        self.xf_table_gen.fetch_add(1, Ordering::Relaxed);
        self.proj_len.store(len.max(1), Ordering::Relaxed);
        // v456: a project shrink (clip delete/trim) does NOT drag the
        // playhead back — it stays where the user put it (the old v37 R5
        // "clamp unless recording" rule is retired with the end cap).
        // Samplers read the rack through the host table; refresh it with
        // every project push (assets can change under the same gen).
        crate::synth::set_host_assets(self.assets(), self.sample_rate.load(Ordering::Relaxed));
    }

    /// Replace the MIDI pattern table (parallel to `assets`).
    pub fn set_midi_assets(&self, midi: Arc<Vec<Option<Arc<crate::midipat::Pattern>>>>) {
        *self.midi.lock().unwrap() = midi;
        self.midi_gen.fetch_add(1, Ordering::Relaxed);
    }

    /// v219 (CLIP-XF): publish track `t`'s overlap-crossfade setting
    /// (xfcurve transport id + resolved Custom node table; pass an empty
    /// table for built-ins or a dangling preset name — `weights` then
    /// degrades to linear per the § 4 law). GUI-thread rate only.
    pub fn set_clip_xf(&self, t: usize, id: u8, nodes: Arc<[crate::xfcurve::XfNode]>) {
        // v234 (OPT-R2): finiteness is validated ONCE here — THE only
        // writer of the table both mix twins read (RT Proc snapshot +
        // offline renders) — instead of per sample inside `eval_custom`.
        // A non-finite table publishes EMPTY, the existing § 4
        // degradation signal, so the audible law (Custom + garbage →
        // linear) is bit-for-bit what the old per-call scan produced.
        // Valid tables (incl. the empty built-in arm) pass untouched.
        let nodes: Arc<[crate::xfcurve::XfNode]> =
            if crate::xfcurve::table_ok(&nodes) { nodes } else { Arc::new([]) };
        let mut v: Vec<ClipXfCfg> = (**self.clip_xf.lock().unwrap()).clone();
        if let Some(slot) = v.get_mut(t) {
            *slot = ClipXfCfg { id, nodes };
        }
        *self.clip_xf.lock().unwrap() = Arc::new(v);
        self.clip_xf_gen.fetch_add(1, Ordering::Relaxed);
    }

    /// Whole per-track clip-xf table (RT-snapshot shape; pins use it too).
    pub fn clip_xf_cfg(&self) -> Arc<Vec<ClipXfCfg>> {
        self.clip_xf.lock().unwrap().clone()
    }

    /// Readback for pins (v585: the UI keeps its own copy): track `t`'s
    /// (id, nodes) — default when the table is somehow shorter than
    /// MAX_LOOPS.
    #[cfg(test)]
    pub fn clip_xf_at(&self, t: usize) -> ClipXfCfg {
        self.clip_xf_cfg().get(t).cloned().unwrap_or_default()
    }

    pub fn clip_xf_gen(&self) -> u64 {
        self.clip_xf_gen.load(Ordering::Relaxed)
    }
    pub fn midi(&self) -> Arc<Vec<Option<Arc<crate::midipat::Pattern>>>> {
        self.midi.lock().unwrap().clone()
    }
    /// v420: publish the compiled tempo map (compile it for THIS engine's
    /// sample rate; a rate mismatch degrades to the legacy maths). GUI-rate
    /// only. `None` clears it.
    pub fn set_tempo_map(&self, map: Option<Arc<crate::tempo::CompiledMap>>) {
        *self.tempo.lock().unwrap() = map;
        self.tempo_gen.fetch_add(1, Ordering::Relaxed);
        // v431: a map edit re-warps every PRESERVE RHYTHM audio clip.
        let src = self.src_proj.lock().unwrap().clone();
        if let Some((a, r, l)) = src {
            if r.tracks
                .iter()
                .flat_map(|t| t.lanes.iter())
                .flat_map(|l| l.clips.iter())
                .any(|c| !c.follow.is_time())
            {
                self.publish_project(a, r, l);
            }
        }
    }

    pub fn tempo_map(&self) -> Option<Arc<crate::tempo::CompiledMap>> {
        self.tempo.lock().unwrap().clone()
    }
    pub fn tempo_gen(&self) -> u64 {
        self.tempo_gen.load(Ordering::Relaxed)
    }
    pub fn midi_gen(&self) -> u64 {
        self.midi_gen.load(Ordering::Relaxed)
    }

    /// v0.11 R5: replace the automation asset table (parallel to `assets`).
    pub fn set_auto_assets(&self, auto: Arc<Vec<Option<Arc<crate::automation::Automation>>>>) {
        *self.auto.lock().unwrap() = auto;
        self.auto_gen.fetch_add(1, Ordering::Relaxed);
    }
    pub fn auto_assets(&self) -> Arc<Vec<Option<Arc<crate::automation::Automation>>>> {
        self.auto.lock().unwrap().clone()
    }
    pub fn auto_gen(&self) -> u64 {
        self.auto_gen.load(Ordering::Relaxed)
    }

    /// v115: cheap handle for the RT block (it only ever `store(true)`).
    pub fn auto_miss_flag(&self) -> Arc<AtomicBool> {
        self.auto_miss.clone()
    }
    /// v115: is a dead automation target on record?
    pub fn auto_miss(&self) -> bool {
        self.auto_miss.load(Ordering::Relaxed)
    }
    /// v115: GUI calls this once a scan confirms every automation target
    /// lands again (a later RT miss re-arms the flag on its own).
    pub fn clear_auto_miss(&self) {
        self.auto_miss.store(false, Ordering::Relaxed)
    }

    /// Bind/unbind one track's synthesizer (unbound tracks fall back to the
    /// default synth — the bundled piano).
    pub fn set_track_synth(&self, i: usize, synth: Option<Arc<SynthHandle>>) {
        if let Ok(mut g) = self.synths.try_lock() {
            let mut next = g.clone();
            if let Some(slot) = Arc::make_mut(&mut next).get_mut(i) {
                *slot = synth;
            }
            *g = next;
            self.synths_gen.fetch_add(1, Ordering::Relaxed);
        }
    }
    pub fn synths(&self) -> Arc<[Option<Arc<SynthHandle>>; MAX_LOOPS]> {
        self.synths.lock().unwrap().clone()
    }
    pub fn synths_gen(&self) -> u64 {
        self.synths_gen.load(Ordering::Relaxed)
    }

    /// v46: publish track `i`'s POLY copy row (spawned UI-side; see
    /// [`spawn_synth_copy`]). `on` false (or an empty row) restores the
    /// monophonic merge. The write is `try_lock` like every other table:
    /// the RT thread snapshots it on the gen bump and never blocks.
    pub fn set_track_poly(&self, i: usize, on: bool, voices: PolyRow) {
        if i >= MAX_LOOPS {
            return;
        }
        let row = if on { voices } else { Vec::new() };
        if let Ok(mut g) = self.poly_voices.try_lock() {
            let mut next = g.clone();
            let v = Arc::make_mut(&mut next);
            while v.len() < MAX_LOOPS {
                v.push(Vec::new());
            }
            v[i] = row;
            *g = next;
        }
        self.track_poly[i].store(on as u8, Ordering::Relaxed);
        self.poly_gen.fetch_add(1, Ordering::Relaxed);
    }
    pub fn poly_on(&self, i: usize) -> bool {
        self.track_poly
            .get(i)
            .map(|a| a.load(Ordering::Relaxed) != 0)
            .unwrap_or(false)
    }
    pub fn poly_voices(&self) -> PolyTable {
        self.poly_voices.lock().unwrap().clone()
    }
    pub fn poly_gen(&self) -> u64 {
        self.poly_gen.load(Ordering::Relaxed)
    }
    pub fn set_default_synth(&self, synth: Option<Arc<SynthHandle>>) {
        *self.default_synth.lock().unwrap() = synth;
        // The RT handler snapshots `default_synth` inside its `synths_gen`
        // refresh — without a bump here it would keep rendering with a
        // stale (or missing) fallback until some track binding changed.
        self.synths_gen.fetch_add(1, Ordering::Relaxed);
    }
    pub fn default_synth(&self) -> Option<Arc<SynthHandle>> {
        self.default_synth.lock().unwrap().clone()
    }

    pub fn vst_gen(&self) -> u64 {
        self.vsts_gen.load(Ordering::Relaxed)
    }

    /// Hand chain-displaced plugin entries back to the UI thread — but only
    /// once the audio chain cache has caught up with every swap, so the final
    /// reference of each plugin dies on the caller's (UI) thread rather than
    /// mid-swap on the audio thread.
    pub fn drain_vst_held(&self) -> Vec<Arc<dyn crate::vsthost::StageEntry>> {
        if self.vst_gen() == self.vst_refreshed.load(Ordering::Relaxed) {
            core::mem::take(&mut *self.vst_held.lock().unwrap())
        } else {
            Vec::new()
        }
    }

    /// The synth a track actually renders through (binding, else default).
    fn synth_for(&self, t: usize) -> Option<Arc<SynthHandle>> {
        self.synths()
            .get(t)
            .cloned()
            .flatten()
            .or_else(|| self.default_synth())
    }

    pub fn set_sample_rate(&self, sr: u32) {
        self.sample_rate.store(sr, Ordering::Relaxed);
        let assets = self.assets();
        crate::synth::set_host_assets(assets, sr);
    }
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate.load(Ordering::Relaxed)
    }

    /// Subscribe the native instrument window to one track, or disarm on close.
    /// Call from the GUI thread only, alongside `drain_synth_output`.
    pub fn set_synth_output_track(&self, track: Option<usize>) {
        self.synth_output.select(track);
    }

    #[cfg(test)]
    pub(crate) fn synth_output_track(&self) -> Option<usize> {
        self.synth_output.target().map(|(_, track)| track)
    }

    /// Drain up to `max_frames` mono pre-mix instrument frames on the GUI
    /// thread. Clears `out`; an inactive or different track returns 0 frames.
    pub fn drain_synth_output(&self, track: usize, out: &mut Vec<f32>, max_frames: usize) -> usize {
        self.synth_output.drain(track, out, max_frames)
    }

    pub fn assets(&self) -> Arc<AssetTable> {
        self.assets.lock().unwrap().clone()
    }

    pub fn assets_gen(&self) -> u64 {
        self.assets_gen.load(Ordering::Relaxed)
    }

    pub fn arrangement(&self) -> Arc<Arrangement> {
        self.arr.lock().unwrap().clone()
    }

    pub fn arr_gen(&self) -> u64 {
        self.arr_gen.load(Ordering::Relaxed)
    }

    /// v229: live clip-xf pair table (RT snapshot shape; pins read it too).
    pub fn xf_table(&self) -> Arc<[crate::arrange::XfPair]> {
        self.xf_table.lock().unwrap().clone()
    }

    pub fn xf_table_gen(&self) -> u64 {
        self.xf_table_gen.load(Ordering::Relaxed)
    }

    // ---- metronome --------------------------------------------------------------

    /// Metronome state: (on, bpm, clicks per beat, beats per measure).
    pub fn metro(&self) -> (bool, u32, u32, u32) {
        (
            self.metro_on.load(Ordering::Relaxed) != 0,
            self.metro_bpm.load(Ordering::Relaxed),
            self.metro_sub.load(Ordering::Relaxed),
            self.metro_num.load(Ordering::Relaxed),
        )
    }

    // ---- asset preview -----------------------------------------------------------

    /// v1279: open or close the tap on the preview voice (drum hits and
    /// sample auditions), mono, before the pan law and the master bus.
    /// Call from the GUI thread only, alongside `drain_preview_output`.
    pub fn set_preview_output(&self, on: bool) {
        self.preview_output.select(on.then_some(0));
    }

    #[cfg(test)]
    pub(crate) fn preview_output_on(&self) -> bool {
        self.preview_output.target().is_some()
    }

    /// Copy up to `max_frames` preview samples; 0 while the tap is closed.
    pub fn drain_preview_output(&self, out: &mut Vec<f32>, max_frames: usize) -> usize {
        self.preview_output.drain(0, out, max_frames)
    }

    /// Start a SINGLE preview voice (v40): a new audition REPLACES
    /// whatever was playing — the v0.10 additive pool stacked up to 12
    /// never-retired voices (rack browsing became a wall of overlapping
    /// audio, and dead voices pinned their sample buffers until
    /// eviction). `id` still tags the source asset so a rack row re-click
    /// can stop just its own voice.
    pub fn play_preview(&self, id: u32, samples: Arc<[f32]>) {
        let vid = self.preview_vid.fetch_add(1, Ordering::Relaxed) + 1;
        *self.preview_voices.lock().unwrap() = Arc::new(vec![(vid, id, samples)]);
        self.preview_gen.fetch_add(1, Ordering::SeqCst);
        self.preview_on.store(1, Ordering::Relaxed);
        // A fresh start arms a fresh drain cycle: never inherit the flag
        // from the voice this one replaced.
        self.preview_drained.store(false, Ordering::Relaxed);
    }

    /// Stop every audition voice (transport stop / global stop).
    pub fn stop_preview(&self) {
        *self.preview_voices.lock().unwrap() = Arc::new(Vec::new());
        self.preview_gen.fetch_add(1, Ordering::SeqCst);
        self.preview_on.store(0, Ordering::Relaxed);
    }

    /// Stop only the voices started from asset `id` (rack row toggle): a
    /// re-click silences that clip's audition while previews of other
    /// assets keep playing (v0.10 parallel preview).
    pub fn stop_preview_id(&self, id: u32) {
        let mut v = (**self.preview_voices.lock().unwrap()).clone();
        v.retain(|(_, vid, _)| *vid != id);
        let empty = v.is_empty();
        *self.preview_voices.lock().unwrap() = Arc::new(v);
        self.preview_gen.fetch_add(1, Ordering::SeqCst);
        if empty {
            self.preview_on.store(0, Ordering::Relaxed);
        }
    }

    /// Snapshot of the voice list for the RT handler (cheap Arc clone).
    pub fn preview_snapshot(&self) -> PreviewVoices {
        self.preview_voices.lock().unwrap().clone()
    }

    pub fn preview_active(&self) -> bool {
        self.preview_on.load(Ordering::Relaxed) != 0
    }

    /// Samples elapsed in the youngest preview voice (only meaningful
    /// while `preview_active()`).
    pub fn preview_pos(&self) -> u64 {
        self.preview_pos.load(Ordering::Relaxed)
    }

    pub fn preview_gen(&self) -> u64 {
        self.preview_gen.load(Ordering::Relaxed)
    }

    /// v40: consume the RT drain flag for the preview pool exactly once
    /// (true = the RT thread just heard the voice run out of samples;
    /// `Proc::process` sets it).
    pub fn take_preview_drained(&self) -> bool {
        self.preview_drained.swap(false, Ordering::Relaxed)
    }

    /// v40: is the preview voice pool empty? (UI retire guard.)
    pub fn preview_pool_empty(&self) -> bool {
        self.preview_voices.lock().unwrap().is_empty()
    }

    /// v40: consume the RT drain flag for the audition pool exactly once.
    pub fn take_aud_drained(&self) -> bool {
        self.aud_drained.swap(false, Ordering::Relaxed)
    }

    /// v40: is the audition voice pool empty? (UI retire guard.)
    pub fn aud_pool_empty(&self) -> bool {
        self.aud_voices.lock().unwrap().is_empty()
    }

    #[cfg(test)]
    /// Test hook: mirror the exact state an RT-thread drain leaves —
    /// run-flags cleared, retire flags armed (see `Proc::process`).
    pub fn debug_mark_auditions_drained(&self) {
        self.preview_on.store(0, Ordering::Relaxed);
        self.preview_drained.store(true, Ordering::Relaxed);
        self.aud_on.store(false, Ordering::Relaxed);
        self.aud_drained.store(true, Ordering::Relaxed);
    }

    // ---- v38 R1 roll audition voices --------------------------------------

    /// Stage `ev` (sorted `(sample, kind, ch, d1, d2)` events relative to
    /// NOW) as an audition voice. v46: `inst` = the HEADLESS synth copy the
    /// voice renders through (see [`AudVoiceReq`]) — the track's live synth
    /// and its MIDI state are untouched, and on `track == AUD_PV` the audio
    /// mixes dead-centre into the master instead of a track bus. `inst:
    /// None` renders through track `t`'s LIVE synth + chain (v1520: every
    /// hosted-plugin preview). A single-event stream with NO
    /// note-off is a HELD note: it sustains until `release_audition` or
    /// `stop_audition` (that is how press-and-hold works). Works with the transport stopped and
    /// while the track's play flag is off.
    pub fn play_audition(&self, track: usize, ev: Arc<[MidiEv]>, inst: Option<Arc<SynthHandle>>) {
        // One voice per routed track, and every track can be routed.
        const MAX_AUD_VOICES: usize = MAX_LOOPS;
        if ev.is_empty() {
            return;
        }
        let mut v = (**self.aud_voices.lock().unwrap()).clone();
        // v1630: a new start cuts what is left of a released key.
        let released = self.aud_rel.load(Ordering::SeqCst);
        v.retain(|r| r.vid > released);
        if v.len() >= MAX_AUD_VOICES {
            v.remove(0);
        }
        let vid = self.aud_vid.fetch_add(1, Ordering::Relaxed) + 1;
        v.push(AudVoiceReq {
            vid,
            track,
            ev,
            inst,
        });
        *self.aud_voices.lock().unwrap() = Arc::new(v);
        self.aud_pos.store(0, Ordering::Relaxed);
        // v40: a fresh start never inherits a drained-idle flag from the
        // pool generation this start extends.
        self.aud_drained.store(false, Ordering::Relaxed);
        self.aud_gen.fetch_add(1, Ordering::SeqCst);
        self.aud_on.store(true, Ordering::Relaxed);
    }

    /// Purge every audition voice. On the generation bump the RT thread
    /// all-`off`s private copies and releases, note by note, what a voice
    /// still holds on a live instance.
    pub fn stop_audition(&self) {
        *self.aud_voices.lock().unwrap() = Arc::new(Vec::new());
        self.aud_pos.store(0, Ordering::Relaxed);
        self.aud_gen.fetch_add(1, Ordering::SeqCst);
        self.aud_on.store(false, Ordering::Relaxed);
    }

    /// v1630: the key is up. A voice the RT has already played for
    /// [`AUD_MIN_MS`] ends now, as in `stop_audition`. A shorter click instead
    /// gets one note-off at that mark and rings out; the RT counts the time,
    /// so neither a slow UI nor a closed window can lose or stretch the note.
    /// The audition reads as inactive from here on.
    pub fn release_audition(&self) {
        let ripe = self.aud_ripe.load(Ordering::SeqCst);
        if self.aud_voices.lock().unwrap().iter().all(|r| r.vid <= ripe) {
            return self.stop_audition();
        }
        {
            let mut pool = self.aud_voices.lock().unwrap();
            if !pool.iter().all(aud_held_key) {
                let held = pool.iter().filter(|r| aud_held_key(r)).cloned().collect();
                *pool = Arc::new(held);
                self.aud_gen.fetch_add(1, Ordering::SeqCst);
            }
        }
        // Idle first: the RT must not report this pool drained, or the UI
        // would retire it and cut the tail.
        self.aud_on.store(false, Ordering::Relaxed);
        self.aud_rel
            .store(self.aud_vid.load(Ordering::Relaxed), Ordering::SeqCst);
    }

    pub fn audition_active(&self) -> bool {
        self.aud_on.load(Ordering::Relaxed)
    }

    pub fn audition_pos(&self) -> u64 {
        self.aud_pos.load(Ordering::Relaxed)
    }

    /// v258 (card t_a21b9228): movement of this counter = "audio passed
    /// the master activity floor recently" — the paint-tier wake source
    /// for monitoring / external playback / jamming without transport.
    pub fn audio_activity(&self) -> u64 {
        self.audio_activity.load(Ordering::Relaxed)
    }

    /// Simulate one audible block (the RT tick path; test seam).
    #[cfg(test)] // v585: pins only (zero production callers)
    pub fn bump_audio_activity(&self) {
        self.audio_activity.fetch_add(1, Ordering::Relaxed);
    }

    pub fn aud_gen(&self) -> u64 {
        self.aud_gen.load(Ordering::Relaxed)
    }

    pub fn audition_snapshot(&self) -> Arc<Vec<AudVoiceReq>> {
        self.aud_voices.lock().unwrap().clone()
    }

    // ---- offline rendering --------------------------------------------------------

    /// Render the current project to mono f32 samples at the project length:
    /// every clip of every *sounding* track (stopped tracks contribute
    /// nothing — the export is what the mix plays). v48 EXPORT IDENTITY: a
    /// track's contribution is built exactly like the live bus — the clip
    /// sum (per-clip gain x fade, track vol x gain trim) feeds ONE
    /// continuous pass of the track's effect chain, which is then panned
    /// into the mono downmix. Delay/reverb tails therefore ring through
    /// gaps and past the last clip exactly as in the preview, and chain
    /// state carries across clips (the historical per-clip, phase-0 pass
    /// cut tails at clip ends and reset state — exports did not match
    /// what the user hears). Every slot runs on a fresh private instance,
    /// so an export never advances the live chain. `None` when the project
    /// holds no clips.
    pub fn render_project(&self) -> Option<Vec<f32>> {
        self.offline_render(self.published_offline_project()).render_project()
    }

    /// Render one track's contribution (all lanes; the track's play/stop
    /// flag is ignored when a track export is explicitly requested).
    pub fn render_track(&self, t: usize) -> Option<Vec<f32>> {
        self.offline_render(self.published_offline_project()).render_track(t)
    }

    #[cfg(test)]
    fn render_tracks(&self, only: Option<usize>, len: usize) -> Option<Vec<f32>> {
        let mut project = self.published_offline_project();
        project.len = len as u64;
        self.offline_render(project).render_tracks(only)
    }

    /// Render staged MIDI events through a track's instrument AND its full
    /// mixer chain — the piano roll's "preview through this track" voice,
    /// so auditioning hears the same synth + effects the clip will play
    /// through. Mono; the gain law mirrors the live order (track gain into
    /// the chain; fader/pan belong to the mix, not the audition).
    pub fn bounce_track_preview(
        &self,
        t: usize,
        ev: &mut [(u64, u8, u8, u8, u8)],
        len: usize,
    ) -> Option<Vec<f32>> {
        let h = self.synth_for(t)?;
        let sr = self.sample_rate().max(1);
        let n = len.max(1);
        let mut buf = vec![0.0f32; n];
        render_midi_any(&h, ev, 0, n, &mut buf, sr, &offline_host_tp(self, sr, 0));
        let tamp = self.loop_vol(t) * self.loop_gain(t);
        if (tamp - 1.0).abs() > f32::EPSILON {
            for x in buf.iter_mut() {
                *x *= tamp;
            }
        }
        let chain = self.fx.lock().unwrap()[t].clone();
        run_chain_over(&chain, sr, &mut buf, &offline_sync(self, sr, 0), &[], &[]);
        Some(buf)
    }

    /// Render ONLY the listed clips from the engine's current project.
    pub fn render_selection(&self, items: &[(usize, usize, usize)]) -> Option<(u64, Vec<f32>)> {
        self.offline_render(self.published_offline_project()).render_selection(items)
    }

    fn published_offline_project(&self) -> OfflineProject {
        OfflineProject {
            assets: self.assets(),
            arr: self.arrangement(),
            len: self.proj_len(),
            midi: self.midi(),
            tempo: self.tempo_map(),
            rate: self.sample_rate(),
            bpm: self.metro_bpm.load(Ordering::Relaxed),
            beats: self.metro_num.load(Ordering::Relaxed),
            sampler_edits: None,
        }
    }

    /// Snapshot the published mixer configuration separately from the project.
    /// For UI export the latter comes directly from the UI, not the live
    /// manager's queue. DSP instances are still spawned privately on render.
    pub(crate) fn offline_render(&self, project: OfflineProject) -> OfflineRender {
        OfflineRender {
            project,
            chains: self.fx.lock().unwrap().clone(),
            master_fx: self.master_fx_table(),
            clip_xf: self.clip_xf_cfg(),
            tracks: std::array::from_fn(|t| OfflineTrack {
                on: self.track_on(t),
                solo: self.track_solo(t),
                chain_on: self.chain_enabled(t),
                vol: self.loop_vol(t),
                gain: self.loop_gain(t),
                pan: self.loop_pan(t),
                route: self.track_route(t),
                master: self.track_route_master(t),
                sc_send: self.sc_send(t),
                poly_on: self.poly_on(t),
                note_dest: self.note_dest(t),
            }),
            sc_recv: self.sc_recv.iter().map(|a| f32::from_bits(a.load(Ordering::Relaxed))).collect(),
            synths: self.synths(),
            default_synth: self.default_synth(),
            poly_voices: self.poly_voices(),
        }
    }
}

/// Timeline inputs owned by an offline job. Audio and MIDI payloads are
/// immutable Arcs; the arrangement is cloned from the UI at invocation.
pub(crate) struct OfflineProject {
    pub assets: Arc<AssetTable>,
    pub arr: Arc<Arrangement>,
    pub len: u64,
    pub midi: Arc<Vec<Option<Arc<crate::midipat::Pattern>>>>,
    pub tempo: Option<Arc<crate::tempo::CompiledMap>>,
    pub rate: u32,
    pub bpm: u32,
    pub beats: u32,
    pub sampler_edits: Option<crate::synth::SamplerAssetEdits>,
}

struct OfflineTrack {
    on: bool,
    solo: bool,
    chain_on: bool,
    vol: f32,
    gain: f32,
    pan: f32,
    route: u128,
    master: bool,
    sc_send: u128,
    poly_on: bool,
    note_dest: Option<usize>,
}

/// An export never holds the live engine: later manager publishes cannot
/// change the inputs, even between stems of one job.
pub(crate) struct OfflineRender {
    project: OfflineProject,
    chains: Arc<[TrackFx; MAX_LOOPS]>,
    master_fx: TrackFx,
    clip_xf: Arc<Vec<ClipXfCfg>>,
    tracks: [OfflineTrack; MAX_LOOPS],
    sc_recv: Vec<f32>,
    synths: Arc<[Option<Arc<SynthHandle>>; MAX_LOOPS]>,
    default_synth: Option<Arc<SynthHandle>>,
    poly_voices: PolyTable,
}

impl OfflineRender {
    /// Bake any preserve-rhythm audio from the captured tempo map on the
    /// worker, without republishing the result or redoing it for each stem.
    pub(crate) fn prepare(mut self) -> Self {
        let p = &mut self.project;
        (p.assets, p.arr, p.len) = derive_rhythm(
            &std::sync::Mutex::default(), p.tempo.as_deref(), p.rate,
            p.assets.clone(), p.arr.clone(), p.len,
        );
        self
    }

    pub(crate) fn sample_rate(&self) -> u32 {
        self.project.rate.max(1)
    }

    pub(crate) fn render_project(&self) -> Option<Vec<f32>> {
        self.with_sampler_rack(|| self.render_tracks(None))
    }

    pub(crate) fn render_track(&self, t: usize) -> Option<Vec<f32>> {
        self.with_sampler_rack(|| self.render_tracks(Some(t)))
    }

    fn with_sampler_rack<R>(&self, f: impl FnOnce() -> R) -> R {
        if let Some(edits) = &self.project.sampler_edits {
            crate::synth::with_offline_rack(self.project.assets.clone(), self.sample_rate(), edits.clone(), f)
        } else {
            f()
        }
    }

    fn synth_for(&self, t: usize) -> Option<Arc<SynthHandle>> {
        self.synths[t].clone().or_else(|| self.default_synth.clone())
    }

    fn chains_effective(&self) -> [TrackFx; MAX_LOOPS] {
        std::array::from_fn(|t| {
            if self.tracks[t].chain_on { self.chains[t].clone() } else { TrackFx::default() }
        })
    }

    fn sync(&self, pos: i64) -> crate::fx::SyncInfoV1 {
        render_sync(self.project.tempo.as_deref(), self.sample_rate(), self.project.bpm, self.project.beats, pos)
    }

    fn host_transport(&self, pos: i64) -> crate::vsthost::HostTransport {
        let p = &self.project;
        render_host_transport(p.tempo.as_deref(), self.sample_rate(), p.bpm, p.beats, pos)
    }

    fn is_poly(&self, t: usize) -> bool {
        self.tracks[t].poly_on && self.poly_voices.get(t).is_some_and(|r| !r.is_empty())
    }

    /// v1670: the notes other tracks' plugins send to track `t` over
    /// `[from, from + len)`, the live rules run offline: each source plays
    /// `own` (its clips' events) plus what it receives itself, on a private
    /// copy. `selection` leaves out sources with nothing to play. `memo` =
    /// one render's finished tracks; the setter keeps routes loop-free.
    fn routed_notes(
        &self,
        t: usize,
        (from, len): (u64, usize),
        selection: bool,
        own: &dyn Fn(usize) -> Vec<MidiEv>,
        memo: &NoteMemo,
    ) -> Arc<Vec<MidiEv>> {
        if let Some(done) = memo.borrow().get(&t) {
            return done.clone();
        }
        let mut notes = Vec::new();
        for (s, src) in self.tracks.iter().enumerate() {
            if src.note_dest != Some(t) || self.is_poly(s) || !(src.on || selection) {
                continue;
            }
            let Some(h) = self.synth_for(s) else { continue };
            let SynthHandle::Vst(e) = &*h else { continue };
            if !e.emits_notes() || e.is_dead() {
                continue;
            }
            let mut ev = own(s);
            ev.extend_from_slice(&self.routed_notes(s, (from, len), selection, own, memo));
            if selection && ev.is_empty() {
                continue;
            }
            let Some(copy) = spawn_entry_private(&**e, self.sample_rate()) else { continue };
            let mut unheard = vec![0.0f32; len];
            let tp = self.host_transport(from as i64);
            render_midi_vst_notes(&*copy, &ev, from, len, &mut unheard, &tp, &mut |at, got| {
                notes.extend(got.iter().map(|&(o, k, c, d1, d2)| (from + (at + o) as u64, k, c, d1, d2)));
            });
        }
        let notes = Arc::new(notes);
        memo.borrow_mut().insert(t, notes.clone());
        notes
    }

    fn render_tracks(&self, only: Option<usize>) -> Option<Vec<f32>> {
        let len = self.project.len as usize;
        let arr = &self.project.arr;
        let assets = &self.project.assets;
        let midi = &self.project.midi;
        if only.is_none() && arr.is_empty() && self.tracks.iter().all(|t| t.note_dest.is_none()) {
            return None;
        }
        let sr = self.sample_rate();
        let tmap = &self.project.tempo;
        let tc = crate::tempo::TickCtx::new(tmap.as_deref(), sr);
        let chains = &self.chains;
        let mut out = vec![0.0f32; len.max(1)];
        let mut any = false;

        // v32 R5 / v95 sidechain mirror: the live bus taps every ROUTED
        // source's dry sum scaled by GAIN x PAN-FOLD only — never the
        // volume fader, never the mute (play flag or automation): muting
        // the sender silences its audio but keeps the key, exactly like
        // the live tap (docs/SIDECHAIN.md). Offline the taps are
        // sample-aligned (the live one-block detector lag cannot be
        // reproduced without knowing the RT block size and is not part of
        // what the user hears "as mixed"). A track without a chain of its
        // own can still be a source, so source buses are computed
        // regardless of the export scope.
        let mut send = [0u128; MAX_LOOPS];
        let mut sc_any = false;
        for (tg, s) in send.iter_mut().enumerate() {
            *s = self.tracks[tg].sc_send;
            sc_any |= *s != 0;
        }
        // v189 (MIX-SC-1): per-consumer (per-slot) feeds join the mirror
        // gate — the export sees exactly the chain table the live bus
        // reads (export-speakers-agreement law). The slot-source union
        // extends the TAP hold set exactly like a track-level source:
        // mute/fader never touch a key, per-chain or per-slot.
        let mut sc_slot_union = 0u128;
        for chain in chains.iter() {
            for s in chain.slots() {
                sc_slot_union |= s.sc_srcs;
            }
        }
        sc_any |= sc_slot_union != 0;
        // v402: whole-chain bypass — the export runs a chain-off track
        // through NO chain (the union above still holds its sc taps, like
        // the live published union).
        let chains = self.chains_effective();
        // v186 (MIX-RT-1) export mirror (export-speakers-agreement law):
        // the SAME routing graph the speakers hear must shape the export —
        // mono law: OWN material carries the track's pan-fold (pdown),
        // forwarded contributions arrive unity (they already carry their
        // sender's fold), and a muted node drops its WHOLE sum (cascade).
        // An all-master project keeps the pre-v186 loop byte-for-byte.
        let mut rt_mask = [0u128; MAX_LOOPS];
        let mut rt_master = [true; MAX_LOOPS];
        let mut r_fast = true;
        for t in 0..MAX_LOOPS {
            rt_mask[t] = self.tracks[t].route;
            rt_master[t] = self.tracks[t].master;
            if rt_mask[t] != 0 || !rt_master[t] {
                r_fast = false;
            }
        }
        let rt_g = if r_fast {
            routing::RouteGraph::default()
        } else {
            routing::RouteGraph::build(&rt_mask, &rt_master, &mut Vec::new())
        };
        // Reuse cache for TARGET mix buses (unchanged post-trim law).
        let mut dry_hold: Vec<Option<Vec<f32>>> = if sc_any {
            vec![None; MAX_LOOPS]
        } else {
            Vec::new()
        };
        // v95: held TAP buses (gain x pan-fold, mute/fader-independent).
        let mut tap_hold: Vec<Option<Vec<f32>>> = if sc_any {
            vec![None; MAX_LOOPS]
        } else {
            Vec::new()
        };

        // The track's DRY bus: all lanes' clips summed — exactly the
        // signal the live chain is fed before its trim (`None` = nothing
        // placed). `scale` is folded in per call site: volume x gain for
        // the mix bus, gain x pan-fold for the sidechain tap.
        let clip_events = |t: usize| -> Vec<MidiEv> {
            let mut ev = Vec::new();
            for cl in arr.tracks[t].lanes.iter().flat_map(|l| &l.clips) {
                if let Some(Some(pat)) = midi.get(cl.asset as usize) {
                    stage_midi_events(pat, cl, sr, tc, &mut ev);
                }
            }
            ev
        };
        let memo = NoteMemo::default();
        let track_dry_s = |t: usize, scale: f32| -> Option<Vec<f32>> {
            let has_audio = arr.tracks[t].lanes.iter().any(|l| {
                l.clips
                    .iter()
                    .any(|c| matches!(assets.get(c.asset as usize), Some(d) if !d.is_empty()))
            });
            let routed = self.routed_notes(t, (0, len.max(1)), false, &clip_events, &memo);
            let has_midi = self.synth_for(t).is_some()
                && (!routed.is_empty() || arr.tracks[t].lanes.iter().any(|l| {
                    l.clips
                        .iter()
                        .any(|c| matches!(midi.get(c.asset as usize), Some(Some(_))))
                }));
            if !has_audio && !has_midi {
                return None;
            }
            let mut trk = vec![0.0f32; len.max(1)];
            // MIDI clips first: the whole track's patterns through one
            // fresh synth, summed dry before the chain pass below.
            if has_midi {
                let h = self.synth_for(t).expect("checked above");
                let mut buf = vec![0.0f32; len.max(1)];
                // v46: POLY mode exports like the mix sounds: every child
                // lane renders through its own copy (holes merge into copy
                // 0 like the live path), sums to one track row.
                let poly_row = self.poly_voices.get(t).cloned().unwrap_or_default();
                if self.tracks[t].poly_on && !poly_row.is_empty() {
                    let n_cp = poly_row.len().min(32);
                    for (li, lane) in arr.tracks[t].lanes.iter().enumerate() {
                        let ci = li.min(n_cp - 1);
                        let hh = match poly_row.get(ci).cloned().flatten() {
                            Some(x) => x,
                            None if ci == 0 => h.clone(),
                            None => continue,
                        };
                        let mut lev: Vec<(u64, u8, u8, u8, u8)> = Vec::new();
                        for cl in &lane.clips {
                            if let Some(Some(pat)) = midi.get(cl.asset as usize) {
                                stage_midi_events(pat, cl, sr, tc, &mut lev);
                            }
                        }
                        if li == 0 {
                            lev.extend_from_slice(&routed); // copy 0, like live
                        }
                        if lev.is_empty() {
                            continue;
                        }
                        let mut lbuf = vec![0.0f32; len.max(1)];
                        render_midi_any(&hh, &mut lev, 0, len.max(1), &mut lbuf, sr, &self.host_transport(0));
                        for (k, x) in lbuf.into_iter().enumerate() {
                            buf[k] += x;
                        }
                    }
                } else {
                    let mut ev = clip_events(t);
                    ev.extend_from_slice(&routed);
                    render_midi_any(&h, &mut ev, 0, len.max(1), &mut buf, sr, &self.host_transport(0));
                }
                for (k, x) in buf.into_iter().enumerate() {
                    trk[k] += x * scale;
                }
            }
            // Audio clips: the clip is pinned at `pos` and the source
            // starts at `cut` (identical to the live callback); `play_len`
            // past the source contributes silence (nothing summed).
            // v219 (CLIP-XF): same-lane overlap pairs, SAME law as the
            // live callback — the earlier clip of a pair takes w_lo over
            // the shared span, the later w_hi (weights = the ONE
            // xfcurve law; outside any window the multiply is skipped and
            // the arithmetic is the historical expression bit-for-bit).
            let (xcv, x_nodes) = {
                let cfg = &self.clip_xf;
                let c = cfg.get(t).cloned().unwrap_or_default();
                (crate::xfcurve::XfCurve::from_id(c.id), c.nodes)
            };
            for lane in &arr.tracks[t].lanes {
                let pairs = crate::arrange::lane_xf_pairs(lane, &|id| {
                    assets.get(id as usize).map(|d| d.len() as u64).unwrap_or(0)
                });
                for (cj, cl) in lane.clips.iter().enumerate() {
                    let data = match assets.get(cl.asset as usize) {
                        Some(d) if !d.is_empty() => d,
                        _ => continue, // empty (MIDI) or dangling asset
                    };
                    let alen = data.len() as u64;
                    let dstart = cl.data_start() as usize;
                    let dend = cl
                        .data_end(alen)
                        .min(cl.end(alen))
                        .min(len as u64)
                        .max(cl.data_start());
                    // v34 R10: past the playable source is SILENCE — the
                    // live path indexes with `rem_euclid(alen)`, and an
                    // export must never read `data[alen]` (the "export
                    // starts at a random point" report).
                    let dend = dend.max(dstart as u64) as usize;
                    for k in dstart..dend {
                        let s = data[(cl.cut + (k as u64 - cl.data_start())) as usize];
                        let mut v = s * scale * cl.gain * cl.fade_at(k as u64, alen);
                        let ks = k as u64;
                        if !pairs.is_empty() {
                            v *= pair_xf_gain(&pairs, cj, xcv, &x_nodes, ks);
                        }
                        trk[k] += v;
                    }
                }
            }
            Some(trk)
        };
        let track_dry = |t: usize| -> Option<Vec<f32>> {
            track_dry_s(t, self.tracks[t].vol * self.tracks[t].gain)
        };

        // Target tracks: the export scope (an explicit track export
        // ignores that track's play/stop flag; a project export mirrors
        // the live mute state).
        // v215: the live SOLO state is part of the mix a PROJECT render
        // mirrors (solo law: what the speakers hear is what the file
        // holds — same law as the mute mirror below). An EXPLICIT
        // per-track render (only=Some) ignores solo exactly like the
        // play/stop flag: stem exports always come out complete.
        let solo_filter = self.tracks.iter().any(|t| t.solo);
        let mut targets: Vec<usize> = Vec::new();
        for t in 0..MAX_LOOPS {
            if let Some(w) = only {
                if t != w {
                    continue;
                }
            } else if !self.tracks[t].on {
                continue; // exports mirror the live mix
            } else if solo_filter && !self.tracks[t].solo {
                continue; // v215: exports mirror the live solo state too
            }
            targets.push(t);
        }
        if sc_any {
            // v95: hold the TAP bus of EVERY routed source — play flag and
            // fader irrelevant (the key survives both). Scale = the track's
            // gain x its mono pan-fold, the exact mirror of the live
            // sc_fold. Sources OUTSIDE the export scope are tapped too
            // (they only ever feed another track's chain, like the live bus).
            let src_mask = send.iter().fold(sc_slot_union, |m, s| m | *s);
            for (src, slot) in tap_hold.iter_mut().enumerate() {
                if (src_mask >> src) & 1 != 0 {
                    let (pgl, pgr) = pan_gains(self.tracks[src].pan);
                    // v260 (SC-LISTEN): the v99 sender send gain/pan fold is
                    // retired — the tap is the pure v95 law, mirrored exactly
                    // by the live sc_fold below.
                    let scale = self.tracks[src].gain * (pgl + pgr) * F1S2;
                    *slot = track_dry_s(src, scale);
                }
            }
            // Mix-bus reuse cache for target tracks (unchanged post-trim).
            for (src, slot) in dry_hold.iter_mut().enumerate() {
                if (src_mask >> src) & 1 != 0 && (self.tracks[src].on || Some(src) == only) {
                    *slot = track_dry(src);
                }
            }
        }
        // Sum the source taps into each target's sidechain row BEFORE the
        // target loop consumes (moves out) any held dry bus.
        let mut sc_rows: Vec<Option<Vec<f32>>> = if sc_any {
            vec![None; MAX_LOOPS]
        } else {
            Vec::new()
        };
        let mut is_rt_node = [false; MAX_LOOPS];
        if !r_fast {
            for ki in 0..rt_g.n_topo {
                is_rt_node[rt_g.topo[ki] as usize] = true;
            }
        }
        if sc_any {
            // v186: in routing mode every routing NODE needs its SC row too
            // (its chain runs in the mirror exactly like the live bus);
            // an all-master project keeps the exact target-only iteration.
            for t in 0..MAX_LOOPS {
                if send[t] != 0 && (targets.binary_search(&t).is_ok() || is_rt_node[t]) {
                    let mut row = vec![0.0f32; len.max(1)];
                    for (src, d) in tap_hold.iter().enumerate() {
                        if (send[t] >> src) & 1 != 0 {
                            if let Some(d) = d {
                                // v97 (sc-4): per-(target, source) receive
                                // level scales this send's contribution to
                                // the row (unity = pre-v97 sum bit-exact).
                                let g = self.sc_recv[t * MAX_LOOPS + src];
                                for (r, x) in row.iter_mut().zip(d.iter()) {
                                    *r += *x * g;
                                }
                            }
                        }
                    }
                    sc_rows[t] = Some(row);
                }
            }
        }
        // v189 (MIX-SC-1): per-consumer rows for slots that carry their
        // OWN source mask — tap -> v97 receive level -> sum, the exact
        // mirror of the track rows built above (tap_hold already covers
        // slot sources via the published union). Empty-mask slots push an
        // empty row and consume the track-level row instead.
        let slot_sc_rows = |t: usize| -> Vec<Vec<f32>> {
            let mut rows: Vec<Vec<f32>> = Vec::new();
            for s in chains[t].slots() {
                if s.sc_srcs == 0 {
                    rows.push(Vec::new());
                    continue;
                }
                let mut row = vec![0.0f32; len.max(1)];
                for (src, d) in tap_hold.iter().enumerate() {
                    if (s.sc_srcs >> src) & 1 != 0 {
                        if let Some(d) = d {
                            let g = self.sc_recv[t * MAX_LOOPS + src];
                            for (r, x) in row.iter_mut().zip(d.iter()) {
                                *r += *x * g;
                            }
                        }
                    }
                }
                rows.push(row);
            }
            rows
        };
        #[allow(clippy::collapsible_else_if)]
        if r_fast {
        for t in targets {
            let (pgl, pgr) = pan_gains(self.tracks[t].pan);
            let pdown = (pgl + pgr) * F1S2;
            let trk = match dry_hold.get_mut(t).and_then(|o| o.take()) {
                Some(b) => b,
                None => match track_dry(t) {
                    Some(b) => b,
                    None => continue,
                },
            };
            // This target's sidechain row (empty = no send routed — the
            // documented sc = 0.0 rule for scripts).
            let sc_vec: Vec<f32> = if sc_any {
                sc_rows[t].take().unwrap_or_default()
            } else {
                Vec::new()
            };
            // One fresh full-chain pass over the whole span (fresh private
            // copies: the live chain is never advanced by an export).
            any |= chain_fold_into(
                &chains[t],
                sr,
                trk,
                &self.sync(0),
                &sc_vec,
                &slot_sc_rows(t),
                pdown,
                &mut out,
            );
        }
        } else {
            // ---- v186 (MIX-RT-1) routing mirror, v253 pre-chain law ------
            // Topological contribution sum, the live law's mono face:
            // own arrives post-trim, received arrives UNITY (each sender's
            // trim was baked at its own tap — § 4.2, and the sender's PAN
            // never rides the edge, § 4.1); each node's chain runs over the
            // SUM, its pan-fold applies once on the master path, and
            // forwarding happens pre-chain (§ 4.3). The mute cascade drops
            // an inaudible node's whole sum, and master receives only
            // contributions of tracks routed to it that are in export
            // scope. Single-track export (only=Some(w)) = exactly what w
            // adds to the mix: its chain over own + everything routed in.
            let aud = |t: usize| -> bool {
                if only == Some(t) {
                    true
                } else {
                    // v215: solo joins the mute cascade — an un-soloed
                    // node forwards nothing (§ 4.3 cascade law).
                    self.tracks[t].on && (!solo_filter || self.tracks[t].solo)
                }
            };
            let mut rt_acc: Vec<Option<Vec<f32>>> = vec![None; MAX_LOOPS];
            for ki in 0..rt_g.n_topo {
                let t = rt_g.topo[ki] as usize;
                if !aud(t) {
                    continue; // § 4.3 cascade: a dead node propagates nothing
                }
                let pdown = {
                    let (pgl, pgr) = pan_gains(self.tracks[t].pan);
                    (pgl + pgr) * F1S2
                };
                let mut c: Vec<f32> = dry_hold
                    .get_mut(t)
                    .and_then(|o| o.take())
                    .unwrap_or_else(|| track_dry(t).unwrap_or_default());
                // v253 (§ 4.1): own×trim and RECEIVED meet pre-chain, exactly
                // like the live `own×av + rt_in` chain input. The forward
                // tap is taken BEFORE the node's own chain (mono unity copy,
                // § 4.3 forwarding), the master fold after it (§ 4.1) —
                // so the chain runs only on the folding path.
                if let Some(a) = rt_acc[t].take() {
                    if c.is_empty() {
                        c = a;
                    } else {
                        for (r, x) in c.iter_mut().zip(a.iter()) {
                            *r += *x;
                        }
                    }
                }
                if c.is_empty() {
                    continue;
                }
                if rt_mask[t] != 0 {
                    let mut m = rt_mask[t];
                    while m != 0 {
                        let d = m.trailing_zeros() as usize;
                        m &= m - 1;
                        match &mut rt_acc[d] {
                            Some(a) => {
                                if a.len() < c.len() {
                                    a.resize(c.len(), 0.0);
                                }
                                for (r, x) in a.iter_mut().zip(c.iter()) {
                                    *r += *x;
                                }
                            }
                            None => rt_acc[d] = Some(c.clone()),
                        }
                    }
                }
                let in_scope = only.is_none() || only == Some(t);
                if rt_master[t] && in_scope {
                    let sc_vec: Vec<f32> = if sc_any {
                        sc_rows[t].take().unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    // `c` is non-empty here (empty-continue above), so the
                    // fold always reports contribution.
                    any |= chain_fold_into(
                        &chains[t],
                        sr,
                        c,
                        &self.sync(0),
                        &sc_vec,
                        &slot_sc_rows(t),
                        pdown,
                        &mut out,
                    );
                }
            }
            // Master-only tracks (never touched by a route): the historical
            // streaming pass, unchanged math, for everything OUTSIDE the
            // routing graph's involved set.
            for t in targets {
                // v254 (§ 7): the streaming fallback is for MASTER-routed
                // tracks only. A nowhere node (mask 0, master OFF) has no
                // edges, so the graph never marks it topo-involved —
                // without the second leg below it would take the
                // historical master-only path and LEAK material into an
                // export the speakers cannot hear (nowhere is silent on
                // every path, full and single-track/stem alike).
                if is_rt_node[t] || !rt_master[t] {
                    continue;
                }
                let (pgl, pgr) = pan_gains(self.tracks[t].pan);
                let pdown = (pgl + pgr) * F1S2;
                let trk = match dry_hold.get_mut(t).and_then(|o| o.take()) {
                    Some(b) => b,
                    None => match track_dry(t) {
                        Some(b) => b,
                        None => continue,
                    },
                };
                let sc_vec: Vec<f32> = if sc_any {
                    sc_rows[t].take().unwrap_or_default()
                } else {
                    Vec::new()
                };
                any |= chain_fold_into(
                    &chains[t],
                    sr,
                    trk,
                    &self.sync(0),
                    &sc_vec,
                    &slot_sc_rows(t),
                    pdown,
                    &mut out,
                );
            }
        }
        // v272 (card t_caf1b643): the master channel processes the FULL
        // export sum (export-speakers-agreement law): the master chain
        // runs over the folded mix with the SAME offline chain law as the
        // track passes above (mono fold — a v3 stereo slot keeps its LEFT
        // output, the documented law). Stems and selection exports stay
        // per-track/clip contributions: the master bus is not part of a
        // stem (docs/MIXER-ROUTING.md § 13.3). An empty master chain
        // skips the stage — the default export stays bit-exact (§ 13.4).
        if any && only.is_none() {
            let mch = &self.master_fx;
            if !mch.is_empty() {
                run_chain_over(mch, sr, &mut out, &self.sync(0), &[], &[]);
            }
        }
        if any {
            Some(out)
        } else {
            None
        }
    }

    /// Render ONLY the listed clips (`(track, lane, clip index)` into the
    /// current snapshot), time-aligned so the earliest clip starts at
    /// sample 0 — the export counterpart of multi-clip selection. Track
    /// play/stop flags are ignored (an explicit selection always sounds).
    /// Returns the timeline position the selection started at plus the
    /// rendered mono mix, or `None` when no listed clip resolves to content.
    pub(crate) fn render_selection(&self, items: &[(usize, usize, usize)]) -> Option<(u64, Vec<f32>)> {
        self.with_sampler_rack(|| self.render_selected_clips(items))
    }

    fn render_selected_clips(&self, items: &[(usize, usize, usize)]) -> Option<(u64, Vec<f32>)> {
        let arr = &self.project.arr;
        let assets = &self.project.assets;
        let midi = &self.project.midi;
        let sr = self.sample_rate();
        let tmap = &self.project.tempo;
        let tc = crate::tempo::TickCtx::new(tmap.as_deref(), sr);
        let clips: Vec<(usize, u32, crate::arrange::Clip)> = items
            .iter()
            .filter_map(|(t, k, c)| {
                let cl = arr.tracks.get(*t)?.lanes.get(*k)?.clips.get(*c).copied()?;
                if assets.get(cl.asset as usize).is_some() {
                    // v219: keep the LANE id — overlap pairing (below) is
                    // same-lane only, a cross-lane selection must never
                    // crossfade.
                    Some((*t, *k as u32, cl))
                } else {
                    None
                }
            })
            .collect();
        let alen = |c: &crate::arrange::Clip| -> u64 {
            match midi.get(c.asset as usize) {
                Some(Some(pat)) => tc.alen(pat, c, sr),
                _ => assets
                    .get(c.asset as usize)
                    .map(|d| d.len() as u64)
                    .unwrap_or(0),
            }
        };
        let from = clips.iter().map(|(_, _, c)| c.pos).min()?;
        let to = clips.iter().map(|(_, _, c)| c.end(alen(c))).max()?;
        if to <= from {
            return None;
        }
        let len = (to - from) as usize;
        let mut out = vec![0.0f32; len];
        let chains = self.chains_effective();
        // v48 EXPORT IDENTITY applies inside the window too: per track all
        // selected clips sum dry (gain x fade x trim) and ONE fresh
        // full-chain pass runs over the whole selection window — tails flow
        // across clips and ring to the window end (state from before the
        // window is, by definition, not part of a range render; sidechain
        // sends feed the aligned dry taps of the SELECTED clips only).
        let mut bytrk: Vec<(usize, Vec<(u32, crate::arrange::Clip)>)> = Vec::new();
        for (t, ln, cl) in &clips {
            match bytrk.iter_mut().find(|(k, _)| *k == *t) {
                Some(e) => e.1.push((*ln, *cl)),
                None => bytrk.push((*t, vec![(*ln, *cl)])),
            }
        }
        // v1670: selected clips on a routed plugin's track are heard through
        // the instrument it feeds, selected or not.
        let clip_events = |t: usize| -> Vec<MidiEv> {
            let mut ev = Vec::new();
            for (_, _, cl) in clips.iter().filter(|c| c.0 == t) {
                if let Some(Some(pat)) = midi.get(cl.asset as usize) {
                    stage_midi_events(pat, cl, sr, tc, &mut ev);
                }
            }
            ev
        };
        let memo = NoteMemo::default();
        let routed = |t: usize| self.routed_notes(t, (from, len), true, &clip_events, &memo);
        for t in 0..MAX_LOOPS {
            if bytrk.iter().all(|(k, _)| *k != t) && !routed(t).is_empty() {
                bytrk.push((t, Vec::new()));
            }
        }
        for (t, tclips) in bytrk {
            let tamp = self.tracks[t].vol * self.tracks[t].gain;
            let (pgl, pgr) = pan_gains(self.tracks[t].pan);
            let pdown = (pgl + pgr) * F1S2;
            let mut trk = vec![0.0f32; len];
            // MIDI clips through one fresh synth copy (window-aligned).
            let mut ev: Vec<(u64, u8, u8, u8, u8)> = routed(t).to_vec();
            let mut has_midi = !ev.is_empty();
            for (_, cl) in &tclips {
                if let Some(Some(pat)) = midi.get(cl.asset as usize) {
                    has_midi = true;
                    stage_midi_events(pat, cl, sr, tc, &mut ev);
                }
            }
            if has_midi {
                if let Some(h) = self.synth_for(t) {
                    let mut buf = vec![0.0f32; len];
                    render_midi_any(&h, &mut ev, from, len, &mut buf, sr, &self.host_transport(from as i64));
                    for (k, x) in buf.into_iter().enumerate() {
                        trk[k] += x * tamp;
                    }
                }
            }
            // Audio clips: same clip-pinned-at-pos mapping as live playback
            // and render_tracks; the selection window slices the output.
            // v219 (CLIP-XF): same-lane pairs over the SELECTED clips
            // (lane-keyed — a cross-lane selection never crossfades; the
            // law is the live callback's, weights included).
            let sel_clips: Vec<crate::arrange::Clip> =
                tclips.iter().map(|&(_, c)| c).collect();
            let sel_keys: Vec<u32> = tclips.iter().map(|&(l, _)| l).collect();
            let pairs = crate::arrange::clips_xf_pairs(
                &sel_clips,
                &sel_keys,
                &|id| assets.get(id as usize).map(|d| d.len() as u64).unwrap_or(0),
            );
            let (xcv, x_nodes) = {
                let cfg = &self.clip_xf;
                let c = cfg.get(t).cloned().unwrap_or_default();
                (crate::xfcurve::XfCurve::from_id(c.id), c.nodes)
            };
            for (cj, &(_, cl)) in tclips.iter().enumerate() {
                let data = match assets.get(cl.asset as usize) {
                    Some(d) if !d.is_empty() => d,
                    _ => continue,
                };
                let alen_u = data.len() as u64;
                let dstart = cl.data_start() as usize;
                let dend = cl.data_end(alen_u).min(cl.end(alen_u)) as usize;
                for k in dstart..dend {
                    let o = k - from as usize;
                    if o >= len {
                        break;
                    }
                    let s = data[(cl.cut + (k as u64 - cl.data_start())) as usize];
                    let mut v = s * tamp * cl.gain * cl.fade_at(k as u64, alen_u);
                    let ks = k as u64;
                    if !pairs.is_empty() {
                        v *= pair_xf_gain(&pairs, cj, xcv, &x_nodes, ks);
                    }
                    trk[o] += v;
                }
            }
            chain_fold_into(
                &chains[t],
                sr,
                trk,
                &self.sync(from as i64),
                &[],
                &[],
                pdown,
                &mut out,
            );
        }
        Some((from, out))
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        use std::alloc::{dealloc, Layout};
        let layout = Layout::array::<f32>(LOOP_CAP as usize).expect("valid layout");
        for p in self.rec_bufs.iter() {
            unsafe { dealloc(*p as *mut u8, layout) };
        }
        // v172: the fan buffers are allocated lazily — free only what
        // `ensure_dev_bufs` ever published (dealloc of null is UB).
        for p in self.dev_bufs.iter() {
            let p = p.load(Ordering::Relaxed);
            if !p.is_null() {
                unsafe { dealloc(p as *mut u8, layout) };
            }
        }
    }
}

// The raw pointers are only ever dereferenced from the audio thread (take
// sample writes) or the manager thread while the take is quiesced; the Arc
// keeps the engine alive for as long as either thread exists.
unsafe impl Send for Engine {}
unsafe impl Sync for Engine {}

/// v199: silence floor for shipping takes. A take (or single fan slot)
/// whose peak never reaches this ≈ −100 dBFS level captured NOTHING:
/// connected-but-unused input ports hand us exact digital zero (JACK idle
/// ports read 0.0 and the RT fan path fills null in_bufs with 0.0), and
/// interface idle hiss sits far below the floor — while real signal, even
/// whisper-quiet line-level material, is orders of magnitude above it.
/// Shipping such a buffer placed a blank clip on the arrangement (the
/// "one take became N clips across child lanes" report: N connected
/// ports, ONE carrying signal, place_auto stacking the overlap).
/// NaN counts as signal — never silently drop corrupted data.
const SILENT_TAKE_FLOOR: f32 = 1e-5;

/// True when `data` holds at least one sample of actual captured signal
/// (see `SILENT_TAKE_FLOOR`). Early-exits on the first live sample, so a
/// real take costs O(1); only fully silent buffers pay the full scan.
fn take_captured(data: &[f32]) -> bool {
    data.iter().any(|&x| x.is_nan() || x.abs() >= SILENT_TAKE_FLOOR)
}

/// v172: Ship track `i`'s stopped take to the GUI. A plain-audio take was
/// captured per device (the fan table): ship ONE `Evt::Take` per captured
/// slot, each carrying that slot's frames and its port name so the GUI
/// names the clip `[project]-[device]-Track N`. v199: a slot that
/// captured no signal (peak below `SILENT_TAKE_FLOOR`) ships NOTHING —
/// a connected-but-unused port must not add a blank clip — and an all-
/// silent run discards like an empty stop (echo + ghost-kill). Every
/// other take kind (preview = per-track bus audio, loop = per-pass summed
/// commits) ships the single per-track buffer, likewise dropped when it
/// is silent. The caller must have stopped the RT writes for this track
/// and slept past a block (quiesce) before the buffer reads.
fn ship_take(engine: &Engine, i: usize, session: &dyn ManagerBackend, tx: &EvtTx) {
    if engine.rec_state_of(i) == TR_REC {
        engine.rec_state[i].store(TR_IDLE, Ordering::Relaxed);
        // Let the RT thread quiesce first (a block already in flight may
        // still land a capacity mark), THEN drop any capacity-stop flag so
        // the manager poll doesn't ship the same take twice (v172: the old
        // code SET the flag here — see `clear_take_pending`).
        std::thread::sleep(std::time::Duration::from_millis(20));
        engine.clear_take_pending(i);
    }
    if engine.fan_live_of(i) {
        let at = engine.rec_at(i);
        if engine.fan_frames_of(i) == 0 {
            let _ = tx.try_send(Evt::TrackNotice {
                lead: "",
                track: i,
                rest: ": empty take discarded".into(),
            });
            // v169: any live ghost for this track must vanish with it.
            let _ = tx.try_send(Evt::TakeDiscarded { track: i });
            return;
        }
        let mask = engine.fan_mask_of();
        let names = session.input_names();
        let mut slots: Vec<usize> = (0..MAX_SLOTS).filter(|s| mask >> s & 1 != 0).collect();
        if slots.is_empty() {
            // Nothing was ticked when the take armed: the run still advanced
            // slot 0 on the summed input. v199: that summed buffer is silent
            // unless something actually played in — a silent one now discards
            // (see SILENT_TAKE_FLOOR) instead of placing a blank clip.
            slots.push(0);
        }
        let mut shipped = false;
        for s in slots {
            let data = engine.copy_dev_take(i, s);
            if data.is_empty() {
                continue;
            }
            let device = if mask != 0 {
                names.get(s).cloned().flatten()
            } else {
                None
            };
            // v216: slooper's OWN output port never ships. A roster can
            // still contain one (a patch persisted before the apply-seam
            // block below), and this is the OS-neutral hard gate every
            // backend's fan passes through: an 'aud' take captures
            // external device inputs only; hearing/capturing slooper's
            // mix is what the 'prev' source's engine-internal tap is for.
            if let Some(dev) = device.as_deref().filter(|d| session.is_self_output(d)) {
                let _ = tx.try_send(Evt::TrackNotice {
                    lead: "",
                    track: i,
                    rest: format!(": own output {dev} not recorded — use the 'prev' source for preview takes"),
                });
                continue;
            }
            // v199: a connected-but-unused port hands over a full-length
            // buffer of exact zeros (the RT fills null in_bufs with 0.0 and
            // JACK idle ports read 0.0). It captured NOTHING: echo it by
            // name, ship no clip — this is exactly what piled silent clips
            // into child lanes and displaced the real take from lane 0.
            if !take_captured(&data) {
                if let Some(dev) = &device {
                    let _ = tx.try_send(Evt::TrackNotice {
                        lead: "",
                        track: i,
                        rest: format!(": {dev} captured nothing — silent take discarded"),
                    });
                }
                continue;
            }
            shipped = true;
            let _ = tx.send(Evt::Take {
                track: i,
                at,
                data,
                preview: false,
                device,
            });
        }
        if !shipped {
            // Every slot silent: discard like an empty stop so the live
            // ghost dies instead of lingering with no clip behind it.
            let _ = tx.try_send(Evt::TrackNotice {
                lead: "",
                track: i,
                rest: ": empty take discarded".into(),
            });
            let _ = tx.try_send(Evt::TakeDiscarded { track: i });
        }
        return;
    }
    let (at, data, preview) = engine.copy_take(i);
    if data.is_empty() || !take_captured(&data) {
        let _ = tx.try_send(Evt::TrackNotice {
            lead: "",
            track: i,
            rest: ": empty take discarded".into(),
        });
        // v169: any live ghost for this track must vanish with it.
        let _ = tx.try_send(Evt::TakeDiscarded { track: i });
    } else {
        let _ = tx.send(Evt::Take {
            track: i,
            at,
            data,
            preview,
            device: None,
        });
    }
}

/// v439: an offset VIEW of a block's buffers - the post-downbeat sub-block
/// of a count-in boundary block reads/writes the same slot buffers `off`
/// frames in, so the take starts on the exact downbeat sample.
struct CinIo<'a> {
    io: &'a dyn crate::backend::BlockIo,
    off: usize,
}

impl crate::backend::BlockIo for CinIo<'_> {
    fn in_buf(&self, slot: usize) -> *const f32 {
        let p = self.io.in_buf(slot);
        if p.is_null() {
            p
        } else {
            unsafe { p.add(self.off) }
        }
    }
    fn out_buf(&self, slot: usize) -> *mut f32 {
        let p = self.io.out_buf(slot);
        if p.is_null() {
            p
        } else {
            unsafe { p.add(self.off) }
        }
    }
}

/// Manager-side record toggle: start a fresh capture, or stop the take and
/// hand it to the GUI. Stopping always leaves the engine ready for the next
/// take; empty stops (button mashing) are silently dropped.
fn toggle_record(
    engine: &Engine,
    i: usize,
    session: &dyn ManagerBackend,
    tx: &EvtTx,
) {
    if engine.rec_state_of(i) == TR_REC {
        ship_take(engine, i, session, tx);
    } else {
        // v172: publish the fan capture buffers BEFORE arming (allocation
        // lives here, on the manager thread; the RT only ever writes
        // through already-published pointers).
        engine.ensure_dev_bufs();
        engine.start_rec(i);
    }
}

/// v1305: [`Cmd::SetRecord`]. Every stopped take goes idle BEFORE the one
/// quiesce sleep: stopping them one `ship_take` at a time would let the later
/// ones keep capturing.
fn set_record(
    engine: &Engine,
    tracks: &[usize],
    on: bool,
    session: &dyn ManagerBackend,
    tx: &EvtTx,
) {
    let pick: Vec<usize> = tracks
        .iter()
        .copied()
        .filter(|&i| i < MAX_LOOPS && (engine.rec_state_of(i) == TR_REC) != on)
        .collect();
    if on {
        for i in pick {
            toggle_record(engine, i, session, tx);
        }
        return;
    }
    if pick.is_empty() {
        return;
    }
    for &i in &pick {
        engine.rec_state[i].store(TR_IDLE, Ordering::Relaxed);
    }
    // Quiesce, then drop any capacity flag (the `ship_take` order).
    std::thread::sleep(std::time::Duration::from_millis(20));
    for i in pick {
        engine.clear_take_pending(i);
        ship_take(engine, i, session, tx);
    }
}

/// v169: partial-take pump. Called from the manager's idle tick while takes
/// roll: for every recording track it ships the frames captured since the
/// last event as [`Evt::TakeProgress`]. `sent` remembers, per track, the
/// arming position and how many frames of THIS pass already went out; a
/// re-armed pass (loop record — `at` differs) restarts the stream from 0.
/// Quiesce follows `copy_take`'s discipline: snapshot the cursor, sleep past
/// a block, re-read, then copy below the (older) committed watermark — the
/// RT cursor only ever advances, so those frames cannot be mid-write.
fn pump_live_takes(engine: &Engine, tx: &EvtTx, sent: &mut [(u64, u64); MAX_LOOPS]) {
    for (t, st) in sent.iter_mut().enumerate() {
        if engine.rec_state_of(t) != TR_REC {
            *st = (0, 0);
            continue;
        }
        let at = engine.rec_at(t);
        let (pass_at, pass_len) = *st;
        let base = if pass_at == at { pass_len } else { 0 };
        // v172: a rolling fan take stores frames in the device table, not
        // the per-track buffer — the ghost follows the primary (lowest
        // ticked) slot, i.e. the first device of the user's selection.
        if engine.fan_live_of(t) {
            let have = engine.fan_frames_of(t) as u64;
            if have <= base {
                *st = (at, base.min(have));
                continue;
            }
            std::thread::sleep(std::time::Duration::from_millis(6));
            let mask = engine.fan_mask_of();
            let slot = if mask != 0 {
                mask.trailing_zeros() as usize
            } else {
                0
            };
            let frames = engine.copy_dev_take_delta(t, slot, base as usize);
            if !frames.is_empty() {
                *st = (at, base + frames.len() as u64);
                let _ = tx.try_send(Evt::TakeProgress {
                    track: t,
                    at,
                    frames,
                });
            }
            continue;
        }
        let len = engine.rec_len_of(t) as u64;
        if len <= base {
            *st = (at, base.min(len));
            continue;
        }
        std::thread::sleep(std::time::Duration::from_millis(6));
        let frames = engine.copy_take_delta(t, base as usize);
        if !frames.is_empty() {
            *st = (at, base + frames.len() as u64);
            let _ = tx.try_send(Evt::TakeProgress {
                track: t,
                at,
                frames,
            });
        }
    }
}

/// Backend-neutral manager-thread contract (WINDOWS-PORT W5): drains the
/// GUI command queue, dispatches engine state, claims finished takes,
/// serves exports, and polls the backend's idle tick. THE loop body is
/// identical for every OS — anything device-specific lives behind
/// [`ManagerBackend`], never in a copy of this loop. Exits on
/// `Cmd::Quit`/channel loss (`ManagerExit::Quit`) or `Cmd::SwitchBackend`
/// (`ManagerExit::Switch`, W12g); the caller then runs backend teardown
/// and, on Windows only, acts on the verdict.
fn manager_loop(
    cmd_rx: &Receiver<Cmd>,
    evt_tx: &EvtTx,
    engine: &Arc<Engine>,
    sample_rate: u32,
    session: &mut dyn ManagerBackend,
) -> ManagerExit {
    // v169: per-track (arming pos, frames already shipped) for the
    // partial-take pump; lives across idle ticks.
    let mut live_sent = [(0u64, 0u64); MAX_LOOPS];
    loop {
        // While a take rolls, tick faster so the live ghost stays ≤ ~150 ms
        // behind real time; the idle MIDI-source re-derive pays no extra
        // tax in practice (its session.idle is a port-list diff).
        let any_rec = (0..MAX_LOOPS).any(|t| engine.rec_state_of(t) == TR_REC);
        let tick = if any_rec {
            std::time::Duration::from_millis(120)
        } else {
            std::time::Duration::from_millis(250)
        };
        match cmd_rx.recv_timeout(tick) {
            Ok(Cmd::Refresh) => session.refresh(evt_tx),
            Ok(Cmd::SetGraphWatch(on)) => session.set_graph_watch(on, evt_tx),
            Ok(Cmd::GraphRead) => session.graph_read(evt_tx),
            Ok(Cmd::SetMidiInputs(sel)) => session.set_midi_inputs(&sel, evt_tx),
            Ok(Cmd::Apply { ins, outs }) => {
                session.apply(&ins, &outs, evt_tx);
            }
            // W12g: the Windows switch loop re-dispatches on this verdict;
            // on Linux nobody ever sends it (the picker is Windows-only).
            Ok(Cmd::SwitchBackend(kind)) => {
                return ManagerExit::Switch(kind);
            }
            Ok(Cmd::ToggleRecord { i }) => {
                toggle_record(engine, i.min(MAX_LOOPS - 1), &*session, evt_tx);
            }
            Ok(Cmd::SetRecord { tracks, on }) => {
                set_record(engine, &tracks, on, &*session, evt_tx);
            }
            Ok(Cmd::SetTrackOn { i, on }) => {
                engine.set_track_on(i.min(MAX_LOOPS - 1), on);
            }
            Ok(Cmd::ToggleTrackOn { i }) => {
                let i = i.min(MAX_LOOPS - 1);
                let on = !engine.track_on(i);
                engine.set_track_on(i, on);
            }
            Ok(Cmd::SetTrackSolo { i, on }) => {
                engine.set_track_solo(i.min(MAX_LOOPS - 1), on);
            }
            Ok(Cmd::ToggleTrackSolo { i }) => {
                let i = i.min(MAX_LOOPS - 1);
                let on = !engine.track_solo(i);
                engine.set_track_solo(i, on);
            }
            Ok(Cmd::PlayAll) => {
                // v474: play starts exactly where the playhead is — a
                // parked-past-the-end playhead no longer jumps to 0.
                // v0.10: starting the transport clears pending auditions.
                // A leftover rack preview kept playing OVER the real
                // playback — the "something else is processing my audio"
                // double-voice. Auditions belong to browsing, not mixing.
                engine.stop_preview();
                // v38 R1: roll auditions follow the same rule —
                // audition + real playback would double the voice.
                engine.stop_audition();
                engine.set_transport(true);
                let _ = evt_tx.try_send(Evt::Transport { on: true });
            }
            Ok(Cmd::StopAll) => {
                engine.stop_preview();
                engine.stop_audition();
                engine.set_transport(false);
                let _ = evt_tx.try_send(Evt::Transport { on: false });
            }
            Ok(Cmd::Seek { pos }) => engine.seek_to(pos),
            Ok(Cmd::SetLoop(on)) => engine.set_loop_tl(on),
            Ok(Cmd::SetMonitor(on)) => engine.set_monitor_on(on),
            Ok(Cmd::SetLoopRegion { start, end }) => engine.set_loop_region(start, end),
            Ok(Cmd::SetProject { assets, arr, len }) => {
                engine.set_project(assets, arr, len);
            }
            Ok(Cmd::SetMidiAssets(midi)) => engine.set_midi_assets(midi),
            Ok(Cmd::SetAutoAssets(auto)) => engine.set_auto_assets(auto),
            Ok(Cmd::SetTrackSynth { i, synth }) => {
                engine.set_track_synth(i.min(MAX_LOOPS - 1), synth)
            }
            Ok(Cmd::SetDefaultSynth(s)) => engine.set_default_synth(s),
            Ok(Cmd::ExportTrack { i, path, fmt }) => {
                let i = i.min(MAX_LOOPS - 1);
                match engine.render_track(i) {
                    Some(samples) => {
                        match crate::audio_io::export(&path, sample_rate, &samples, fmt) {
                            Ok(()) => {
                                let _ = evt_tx.send(Evt::TrackNotice {
                                    lead: "exported ",
                                    track: i,
                                    rest: format!(" ({} samples) → {}", samples.len(), path.display()),
                                });
                            }
                            Err(e) => {
                                let _ = evt_tx.send(Evt::Error(format!("export: {e}")));
                            }
                        }
                    }
                    None => {
                        let _ = evt_tx.send(Evt::TrackNotice {
                            lead: "export: ",
                            track: i,
                            rest: " has no placed clips".into(),
                        });
                    }
                }
            }
            Ok(Cmd::ExportProject { path, fmt }) => match engine.render_project() {
                Some(samples) => match crate::audio_io::export(&path, sample_rate, &samples, fmt) {
                    Ok(()) => {
                        let _ = evt_tx.send(Evt::Notice(format!(
                            "exported project ({} samples) → {}",
                            samples.len(),
                            path.display()
                        )));
                    }
                    Err(e) => {
                        let _ = evt_tx.send(Evt::Error(format!("export: {e}")));
                    }
                },
                None => {
                    let _ = evt_tx.send(Evt::Error("export: no clips placed in any track".into()));
                }
            },
            Ok(Cmd::ExportSelection { path, fmt, items }) => {
                match engine.render_selection(&items) {
                    Some((_from, samples)) => {
                        match crate::audio_io::export(&path, sample_rate, &samples, fmt) {
                            Ok(()) => {
                                let _ = evt_tx.send(Evt::Notice(format!(
                                    "exported selection of {} clip(s) ({} samples) → {}",
                                    items.len(),
                                    samples.len(),
                                    path.display()
                                )));
                            }
                            Err(e) => {
                                let _ = evt_tx.send(Evt::Error(format!("export: {e}")));
                            }
                        }
                    }
                    None => {
                        let _ = evt_tx.send(Evt::Error(
                            "export: nothing to export (empty selection?)".into(),
                        ));
                    }
                }
            }
            Ok(Cmd::SetTrackEffects { i, chain }) => {
                engine.set_track_fx(i.min(MAX_LOOPS - 1), chain);
            }
            Ok(Cmd::SetMasterEffects { chain }) => {
                engine.set_master_fx(chain);
            }
            Ok(Cmd::SetSelected(i)) => engine.set_selection(i, 0),
            Ok(Cmd::SetLatency { ms }) => {
                let ms = ms.clamp(0.0, 1000.0);
                engine.latency.store(
                    (ms * sample_rate as f32 / 1000.0).round() as u32,
                    Ordering::Relaxed,
                );
            }
            Ok(Cmd::SetMetro { on, bpm, sub, num }) => {
                engine.metro_on.store(on as u8, Ordering::Relaxed);
                engine
                    .metro_bpm
                    .store(bpm.clamp(20, 300), Ordering::Relaxed);
                engine.metro_sub.store(sub.clamp(1, 16), Ordering::Relaxed);
                engine.metro_num.store(num.clamp(1, 16), Ordering::Relaxed);
            }
            Ok(Cmd::PreviewPlay { id, samples }) => engine.play_preview(id, samples),
            Ok(Cmd::PreviewStop { id: None }) => engine.stop_preview(),
            Ok(Cmd::PreviewStop { id: Some(id) }) => engine.stop_preview_id(id),
            Ok(Cmd::Quit) => break,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                // Takes the RT handler auto-stopped at buffer capacity never
                // saw a stop command, so they wait in the engine until the
                // manager claims them here.
                let mut pend = engine.claim_takes();
                while pend != 0 {
                    let i = pend.trailing_zeros() as usize;
                    pend &= !(1u128 << i);
                    std::thread::sleep(std::time::Duration::from_millis(25));
                    // v172: same fan/legacy branch as the stop path.
                    ship_take(engine, i, &*session, evt_tx);
                }
                // v169: live partial takes — grows the ghost clips in the
                // arrangement while the takes roll (after claims, so a
                // loop-pass commit replaces before the next pass grows).
                pump_live_takes(engine, evt_tx, &mut live_sent);
                // No command pending: re-derive the MIDI source set. This is
                // what makes bindings work when a device (re)appears on a new
                // port name — e.g. hardware that gets a fresh ALSA/JACK port
                // number on every connect instead of a fixed one.
                session.idle(evt_tx);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    // Reached only from the two breaks above: the Quit-class exits.
    ManagerExit::Quit
}

/// Clamp a loop-region request to the live project: `ls` never past the
/// end, and a degenerate `le` (at/behind `ls`, past the end, or 0 = "whole
/// song") falls back to the project end. Pure so it is unit-testable.
fn clamp_loop_region(ls: u64, le: u64, proj_len: u64) -> (u64, u64) {
    let ls = ls.min(proj_len.saturating_sub(1));
    let le = if le <= ls || le > proj_len {
        proj_len
    } else {
        le
    };
    (ls, le)
}

/// Region wrap: `Some(ls)` when `pos` reached the region end (bounce back
/// to the start), `None` to keep rolling. Pure so it is unit-testable.
fn wrap_pos(pos: u64, ls: u64, le: u64) -> Option<u64> {
    (pos >= le).then_some(ls)
}

/// One block's worth of live clips: a raw pointer to the asset data offset to
/// the window start, and the window `[i0, i1)` of block-relative sample
/// indices the clip covers. Rebuilt per block (cheap — tens of clips); the
/// sample loop then does zero arithmetic per clip beyond `ptr.add(i - i0)`.
struct ClipEntry {
    track: u8,
    ptr: *const f32,
    i0: usize,
    i1: usize,
    /// Per-clip gain (linear) and a piecewise fade envelope evaluated at
    /// ABSOLUTE timeline samples. No fade: `fi_end = 0` and
    /// `fo_start = u64::MAX` so both window tests miss for every sample.
    gain: f32,
    pos: u64,
    fi_end: u64,
    fi_step: f32,
    fo_start: u64,
    fo_end: u64,
    fo_step: f32,
    /// v219 (CLIP-XF): inline overlap ramps (resolved from the pair table
    /// at collect time via the clip's walk-order serial) — for sample `s`
    /// in `[xf_s[r], xf_e[r])` multiply by w_lo (this clip is the EARLIER
    /// of the pair) or w_hi (`xf_hi[r]`: the LATER). Outside every window
    /// the multiply is skipped entirely ⇒ non-overlap samples run the
    /// exact historical expression (bit-identical). More than `MAX_XF_R`
    /// pairs on one clip keeps the first `MAX_XF_R` (documented degradation
    /// for a pathologic clip pile — a real lane never reaches this density).
    xf_s: [u64; MAX_XF_R],
    xf_e: [u64; MAX_XF_R],
    xf_span: [f32; MAX_XF_R],
    xf_hi: [bool; MAX_XF_R],
    xf_n: u8,
    /// v790 (live look-ahead PDC): timeline position of output sample `i`
    /// minus `p0 + i` — the fades / overlap ramps evaluate at the SOURCE
    /// timeline, which a latent track reads `lead` samples ahead (and,
    /// across a loop wrap, from the loop start). 0 for every dry track =
    /// the historic expression bit-for-bit.
    shift: i64,
}

/// v219: inline overlap-ramp slots per clip entry (see `ClipEntry`).
const MAX_XF_R: usize = 4;

/// v219: the ONE offline overlap-gain law — multiply `clip j`'s sample by
/// the pair weights of every window covering sample `ks` (earlier clip of
/// a pair takes w_lo, later w_hi; `weights` owns the curve + § 4 custom
/// degradation). `1.0` when no window covers — and callers keep an
/// `is_empty` guard so a pair-free render stays bit-identical arithmetic.
/// Shared by the project/track render AND the selection render (one law,
/// one pin surface); the live RT callback carries the same law as inline
/// arrays on the clip entry (`clip_xf_gain`).
#[inline]
fn pair_xf_gain(
    pairs: &[(usize, usize, u64, u64)],
    cj: usize,
    cv: crate::xfcurve::XfCurve,
    nodes: &[crate::xfcurve::XfNode],
    ks: u64,
) -> f32 {
    let mut g = 1.0f32;
    for &(a, b, x0, x1) in pairs.iter() {
        if (a == cj || b == cj) && ks >= x0 && ks < x1 {
            let (lo, hi) =
                crate::xfcurve::weights(cv, nodes, (ks - x0) as f32 / (x1 - x0) as f32);
            g *= if a == cj { lo } else { hi };
        }
    }
    g
}

/// v219: the live-callback twin of `pair_xf_gain` over the per-entry
/// inline ramp arrays (allocation-free; RT hot loop). Product of every
/// window's weight at `s`; the caller's `xf_n != 0` guard keeps the
/// pair-free path bit-identical.
#[inline]
fn clip_xf_gain(cfg: &ClipXfCfg, e: &ClipEntry, s: u64) -> f32 {
    let cv = crate::xfcurve::XfCurve::from_id(cfg.id);
    let mut g = 1.0f32;
    for r in 0..e.xf_n as usize {
        if s >= e.xf_s[r] && s < e.xf_e[r] {
            let (lo, hi) = crate::xfcurve::weights(
                cv,
                &cfg.nodes,
                (s - e.xf_s[r]) as f32 / e.xf_span[r],
            );
            g *= if e.xf_hi[r] { hi } else { lo };
        }
    }
    g
}

unsafe impl Send for ClipEntry {}

/// Stage one MIDI pattern clip's events into a shared list, keyed by
/// ABSOLUTE timeline sample (kind: 0=note-off 1=CC 2=pressure 3=note-on).
/// Shared by the offline renders; the RT path stages per block inline.
/// Pass a render chunk through a track's private VST copy (offline export);
/// a no-op when the track has no insert. Fresh per render PASS (v48: one
/// continuous chain pass per track over the whole render span; the live
/// chain is never advanced).
fn vst_chunk(e: Option<&dyn crate::vsthost::StageEntry>, chunk: &mut [f32], sc: &[f32]) {
    if let Some(e) = e {
        let lat = e.latency_samples() as usize;
        // v710: bounded slices — the entry's input ring holds 64 Ki samples
        // and ONE longer call silently drops the OLDEST input (a 300k-sample
        // render came back ~235k samples early: every export longer than
        // ~1.4 s through a hosted plugin was misaligned). VST_BLOCK
        // multiples keep the plugin's internal block grid unchanged.
        const SLICE: usize = crate::vsthost::VST_BLOCK * 16;
        // v710 (card t_473f1089): plugin-delay compensation for the OFFLINE
        // passes. A plugin reporting `lat` samples of latency emits
        // input[k] at output[k + lat]: feed `lat` extra zeros after the
        // span and DISCARD the first `lat` output samples, so the rendered
        // span stays sample-aligned with the dry path (the live
        // monitor/playback path only reports the figure). lat == 0 is the
        // historic pass bit-for-bit. The side-chain feed keeps the SAME
        // absolute window as the input slice (short feed = silence tail).
        let n = chunk.len();
        let mut src = Vec::with_capacity(n + lat);
        src.extend_from_slice(chunk);
        src.resize(n + lat, 0.0);
        let mut out = vec![0.0f32; n + lat];
        let mut at = 0usize;
        while at < src.len() {
            let end = (at + SLICE).min(src.len());
            let scs: &[f32] = if at < sc.len() { &sc[at..end.min(sc.len())] } else { &[] };
            e.process_with_sc(&src[at..end], scs, &mut out[at..end]);
            at = end;
        }
        chunk.copy_from_slice(&out[lat..lat + n]);
    }
}

/// v1670: routed notes per receiving track, worked out once per render.
type NoteMemo = std::cell::RefCell<std::collections::HashMap<usize, Arc<Vec<MidiEv>>>>;

/// Reopen a *private* copy of a loaded plugin for offline rendering: same
/// path/kind, current slider values, and for VST3 the last known state (a
/// sequencer's pattern is in no parameter). The live entry is never touched (the
/// audio thread owns it), so exports and the running mix cannot interfere.
fn spawn_entry_private(
    e: &dyn crate::vsthost::StageEntry,
    sr: u32,
) -> Option<Arc<dyn crate::vsthost::StageEntry>> {
    let (path, kind) = e.spec().clone();
    let params: Vec<f32> = (0..e.params().len()).map(|k| e.params().get(k)).collect();
    let state = (kind == crate::vsthost::VstKind::V3).then(|| e.chunk()).flatten();
    let patch = state.map(|chunk| crate::vsthost::VstPatch { chunk, ..Default::default() });
    crate::vsthost::open_pid(&path, kind, e.plugin_id(), sr.max(1), Some(&params), patch.as_ref())
        .ok()
        .map(|l| {
            // v103: a private copy plays with the parent's bend currency;
            // the fresh copy re-arms, so it re-announces RPN0 to its own
            // instance on its first block.
            l.entry.set_bend_range(e.bend_range());
            l.entry
        })
}

/// v46: an EXACT headless copy of a track's configured synth — scripts
/// clone through `spawn_fresh` (same script, current slider values), VSTi
/// reload the same plugin at its current parameter values. This is what
/// roll auditions and POLY child-lane synths render through. NEVER call it
/// on the realtime thread: the VST branch loads a plugin (under the
/// process-wide loader lock).
/// v46: a track's poly voice row and the published whole-table snapshot.
pub type PolyRow = Vec<Option<Arc<SynthHandle>>>;
/// The gen-swapped poly table: one [`PolyRow`] per track.
pub type PolyTable = std::sync::Arc<Vec<PolyRow>>;

pub fn spawn_synth_copy(h: &SynthHandle, sr: u32) -> Option<Arc<SynthHandle>> {
    match h {
        SynthHandle::Script(i) => i.spawn_fresh().map(|n| Arc::new(SynthHandle::Script(n))),
        SynthHandle::Vst(e) => spawn_entry_private(&**e, sr).map(|n| Arc::new(SynthHandle::Vst(n))),
    }
}

/// Tier-6: sync snapshot for an offline chain pass — a render pass counts
/// as "transport running"; `pos0` is where `buf[0]` sits on the timeline
/// (per-clip passes are fed the clip's own start, whole-project renders 0).
/// Scripts self-advance between pushes, so one push covers the whole pass.
fn offline_sync(engine: &Engine, sr: u32, pos0: i64) -> crate::fx::SyncInfoV1 {
    render_sync(engine.tempo_map().as_deref(), sr, engine.metro_bpm.load(Ordering::Relaxed), engine.metro_num.load(Ordering::Relaxed), pos0)
}

fn render_sync(map: Option<&crate::tempo::CompiledMap>, sr: u32, bpm: u32, beats: u32, pos0: i64) -> crate::fx::SyncInfoV1 {
    if let Some(m) = map.filter(|m| m.len() > 1 && m.sample_rate() == sr) {
        let (mb, bq, pq) = m.sync_at(pos0.max(0) as u64);
        return crate::fx::SyncInfoV1::block_at(pos0, true, mb, bq, sr.max(1) as f64, pq);
    }
    let den = map.map_or(4, crate::tempo::CompiledMap::lone_den);
    crate::fx::SyncInfoV1::block(
        pos0,
        true,
        bpm as f64,
        beats.max(1) as f64 * 4.0 / den as f64,
        sr.max(1) as f64,
    )
}

/// v520 (card t_d2de8ad2): the hosted-plugin transport for an offline pass
/// whose first sample sits at timeline `pos0` — [`offline_sync`] widened
/// with the exact signature / bar edge from the tempo map (same map gate).
fn offline_host_tp(engine: &Engine, sr: u32, pos0: i64) -> crate::vsthost::HostTransport {
    render_host_transport(
        engine.tempo_map().as_deref(), sr,
        engine.metro_bpm.load(Ordering::Relaxed), engine.metro_num.load(Ordering::Relaxed), pos0,
    )
}

fn render_host_transport(
    map: Option<&crate::tempo::CompiledMap>, sr: u32, bpm: u32, beats: u32, pos: i64,
) -> crate::vsthost::HostTransport {
    let map = map.filter(|m| m.sample_rate() == sr);
    crate::vsthost::HostTransport::live(&render_sync(map, sr, bpm, beats, pos), map, beats)
}

/// Run the whole chain (scripted + plugins, in order) over a full render
/// buffer using fresh private copies. Plugin slots consume the buffer
/// block-wise; scripted slots run sample-wise like the live path, fed the
/// (mid, mid) pair and the sidechain row `sc` (empty = no send routed).
/// v48: ONE pass over the whole render span is the export-identity rule —
/// the same chain the live bus runs continuously.
/// v361 (REF-FIND t_af6231d4): SINGLE SOURCE for the export-leg tail every
/// offline bounce shares — one fresh full-chain pass over the span, then
/// the pan-fold `out[k] += s * pdown` (v186/v253 routing laws: the chain
/// runs on the folding path only, pan applies once on the master path).
/// Returns whether the track contributed (`trk` non-empty) so callers
/// keep their `any` accounting.
#[allow(clippy::too_many_arguments)]
fn chain_fold_into(
    chain: &TrackFx,
    sr: u32,
    mut trk: Vec<f32>,
    sync: &crate::fx::SyncInfoV1,
    sc: &[f32],
    slot_sc: &[Vec<f32>],
    pdown: f32,
    out: &mut [f32],
) -> bool {
    run_chain_over(chain, sr, &mut trk, sync, sc, slot_sc);
    for (o, s) in out.iter_mut().zip(trk.iter()) {
        *o += *s * pdown;
    }
    !trk.is_empty()
}

fn run_chain_over(
    chain: &TrackFx,
    sr: u32,
    buf: &mut [f32],
    sync: &crate::fx::SyncInfoV1,
    sc: &[f32],
    // v189 (MIX-SC-1): per-consumer rows, aligned to the slot index.
    // A slot carrying its OWN source mask consumes `slot_sc[k]` EXCLUSIVELY
    // (docs/SIDECHAIN.md § per-consumer); an empty-mask slot keeps the
    // track-level `sc` (bit-exact default law). An empty slice (no rows
    // published — preview/selection passes) feeds a masked slot sc = 0.0,
    // the documented silent-feed rule.
    slot_sc: &[Vec<f32>],
) {
    for (k, slot) in chain.slots().iter().enumerate() {
        // v80: export identity — a muted slot is skipped offline exactly
        // as the live bus skips it (the render must mirror the mix).
        if slot.bypass {
            continue;
        }
        match &slot.kind {
            FxKind::Scripted { inst, desc } => {
                if let Some(f) = inst.spawn_fresh(desc) {
                    // Tier-6: fresh private copy gets the pass's sync
                    // origin before its first sample (no-op for v1..v3).
                    f.push_sync(sync);
                    // Tier-3: offline renders are mono — a v3 stereo slot
                    // is fed (mid, mid) and keeps its LEFT output (the
                    // documented fold, see effect_api.rs ABI v3). v48: the
                    // single dispatch mirrors the live one (`call_sample_st`
                    // + the routed sc sample), so mono scripts see the
                    // exact same mid — `(x + x) * 0.5 == x` bit-identically
                    // — and v2 sidechain scripts duck like the live mix.
                    // v189: exclusive per-slot row when the slot owns its
                    // feed; the track row otherwise (empty masked row = 0).
                    let sc_k: &[f32] = if slot.sc_srcs != 0 {
                        slot_sc.get(k).map_or(&[], |v| v.as_slice())
                    } else {
                        sc
                    };
                    // v239 OPT-R2 (sweep finding #5): a fresh private
                    // copy's sliders are FROZEN for the whole pass —
                    // single owner, no rides mid-render — so the 32-param
                    // read happens ONCE per slot here, not once per
                    // sample. Same values feed every call: bit-identical
                    // pass, ~10-20 ns/sample cheaper per scripted slot.
                    let frozen = f.frozen_params();
                    for (i, x) in buf.iter_mut().enumerate() {
                        *x = unsafe {
                            f.process_private_st_sc_frozen(
                                *x,
                                *x,
                                *sc_k.get(i).unwrap_or(&0.0),
                                &frozen,
                            )
                        }
                        .0;
                    }
                }
            }
            FxKind::Vst(e) => {
                if let Some(pv) = spawn_entry_private(&**e, sr) {
                    // v261: exports mirror the live SC law — the private
                    // copy receives this slot's row on its SC bus.
                    let scol: &[f32] = if slot.sc_srcs != 0 {
                        slot_sc.get(k).map_or(&[][..], |r| r.as_slice())
                    } else {
                        sc
                    };
                    // v520: the offline pass's transport (tempo map at the
                    // pass origin, "playing") reaches the private copy.
                    pv.set_transport(&crate::vsthost::HostTransport::from_sync(sync));
                    vst_chunk(Some(pv.as_ref()), buf, scol);
                }
            }
        }
    }
}

/// Render staged MIDI events through either synth kind. VSTi timing is
/// sample-exact inside the plugin's internal blocks (v33; the live path
/// shares `process_with_midi`).
fn render_midi_any(
    h: &SynthHandle,
    ev: &mut [(u64, u8, u8, u8, u8)],
    from: u64,
    len: usize,
    out: &mut [f32],
    sr: u32,
    tp: &crate::vsthost::HostTransport,
) {
    match h {
        SynthHandle::Script(inst) => {
            if let Some(fresh) = inst.spawn_fresh() {
                render_midi_events(&fresh, ev, from, len, out);
            }
        }
        SynthHandle::Vst(e) => {
            if let Some(pv) = spawn_entry_private(&**e, sr) {
                render_midi_vst_aligned(&*pv, ev, from, len, out, tp);
            }
        }
    }
}

/// v710 (card t_473f1089): latency-compensated VSTi bounce. A VSTi reporting
/// `lat` samples sounds each note-on `lat` samples late; the offline bounce
/// renders `lat` extra samples and discards the first `lat`, so notes land
/// on the grid. `lat == 0` is `render_midi_vst` bit-for-bit.
fn render_midi_vst_aligned(
    e: &dyn crate::vsthost::StageEntry,
    ev: &[(u64, u8, u8, u8, u8)],
    from: u64,
    len: usize,
    out: &mut [f32],
    tp: &crate::vsthost::HostTransport,
) {
    let lat = e.latency_samples() as usize;
    if lat == 0 {
        render_midi_vst(e, ev, from, len, out, tp);
        return;
    }
    let n = out.len();
    let mut tmp = vec![0.0f32; n + lat];
    render_midi_vst(e, ev, from, len, &mut tmp, tp);
    out.copy_from_slice(&tmp[lat..lat + n]);
}

fn render_midi_vst(
    e: &dyn crate::vsthost::StageEntry,
    ev: &[(u64, u8, u8, u8, u8)],
    from: u64,
    len: usize,
    out: &mut [f32],
    tp: &crate::vsthost::HostTransport,
) {
    render_midi_vst_notes(e, ev, from, len, out, tp, &mut |_, _| {});
}

/// [`render_midi_vst`] that also hands over the notes the plugin generates,
/// per chunk: `(chunk start in out, notes)`.
fn render_midi_vst_notes(
    e: &dyn crate::vsthost::StageEntry,
    ev: &[(u64, u8, u8, u8, u8)],
    from: u64,
    len: usize,
    out: &mut [f32],
    tp: &crate::vsthost::HostTransport,
    notes: &mut dyn FnMut(usize, &[crate::vsthost::NoteEv]),
) {
    let mut got = Vec::with_capacity(note_route::NOTES_PER_BLOCK);
    let mut ev: Vec<(usize, u8, u8, u8, u8)> = ev
        .iter()
        .filter(|(at, ..)| *at >= from && *at - from < len as u64)
        .map(|(at, k, c, d1, d2)| ((*at - from) as usize, *k, *c, *d1, *d2))
        .collect();
    ev.sort_unstable();
    ev.dedup();
    let sil = vec![0.0f32; crate::vsthost::VST_BLOCK];
    // v33: render in internal-block chunks, each fed through
    // `process_with_midi` with the chunk's events at their exact sample
    // offsets. (The old split-feed queued everything at delta 0, and its
    // kind matcher had NO case 2 — pattern channel pressure fell into the
    // note_on arm and fired ghost notes at key 0 in every export that
    // used expression.)
    let mut evq: Vec<(usize, [u8; 3])> = Vec::new();
    // v164: this offline bounce feeds a plugin too — it gets its OWN EDO
    // residual currency (a bounce never shares state with the live feeds).
    let mut res = EdoRes::default();
    let mut i = 0usize;
    let mut done = 0usize;
    while done < out.len() {
        let n = (out.len() - done).min(crate::vsthost::VST_BLOCK);
        evq.clear();
        while i < ev.len() && ev[i].0 < done + n {
            if ev[i].0 >= done {
                let (off, kind, ch, d1, d2) = ev[i];
                // v158 (card t_6be29eaa): single-source mapper shared with
                // every live path. The legacy 4-arm matcher this replaces
                // had no arms for kinds 4/5 (per-note AT, 14-bit bend):
                // the same ghost-note class the v33 lore above describes
                // for kind 2 — a bend bounced as a note-on at key=LSB.
                // v164: stage_edo wraps the mapper (EDO residual + key
                // remap, byte-identical at the default 12-EDO tuning).
                stage_edo(&mut evq, off - done, kind, ch, d1, d2, &mut res, e.tune_mode());
            }
            i += 1;
        }
        // v520: offline transport — the pass origin advanced to this chunk.
        e.set_transport(&tp.at_rel(done as i64));
        e.process_with_midi(&sil[..n], &mut out[done..done + n], &evq);
        got.clear();
        e.take_notes(n, &mut got);
        notes(done, &got);
        done += n;
    }
    e.all_notes_off();
}

fn stage_midi_events(
    pat: &crate::midipat::Pattern,
    cl: &crate::arrange::Clip,
    sr: u32,
    tc: crate::tempo::TickCtx,
    ev: &mut Vec<(u64, u8, u8, u8, u8)>,
) {
    let avail = tc.alen(pat, cl, sr);
    let span = cl.span(avail);
    let base = cl.pos.saturating_sub(cl.cut);
    for note in pat.notes.iter() {
        let s0 = tc.at(pat, cl, note.start, sr);
        if s0 < cl.cut || s0 - cl.cut >= span {
            continue;
        }
        let on = base + s0;
        let vel = (note.vel as f32 * cl.gain * cl.fade_at(on, avail))
            .clamp(0.0, 127.0)
            .round() as u8;
        if vel == 0 {
            continue;
        }
        ev.push((on, 3, note.ch, note.note, vel));
        let len_s = tc.len_of(pat, cl, note.start, note.len, sr).max(1);
        ev.push((on + len_s, 0, note.ch, note.note, 0));
    }
    for m in pat.ccs.iter() {
        let s = tc.at(pat, cl, m.at, sr);
        if s < cl.cut || s - cl.cut >= span {
            continue;
        }
        ev.push((base + s, 1, m.ch, m.num, m.val));
    }
    for m in pat.press.iter() {
        let s = tc.at(pat, cl, m.at, sr);
        if s < cl.cut || s - cl.cut >= span {
            continue;
        }
        ev.push((base + s, 2, m.ch, 0, m.val));
    }
    // v42/MPE lanes: bends (kind 5, 14-bit split) and per-note AT (kind 4).
    // v167 (pbc-1): events inside an owned note curve's tick window are
    // SKIPPED — the drawn curve is the carrier there (materialized below as
    // sample-accurate kind-7 events, full ±2400¢). The baked lane keeps
    // carrying orphan segments and hand-imported bends, and `bake_bends`
    // still writes it as the SMF-export/legacy shape.
    let regs = pat.curve_regions();
    for m in pat.bends.iter() {
        if crate::midipat::Pattern::in_curve_region(&regs, m.at) {
            continue;
        }
        let s = tc.at(pat, cl, m.at, sr);
        if s < cl.cut || s - cl.cut >= span {
            continue;
        }
        ev.push((
            base + s,
            5,
            m.ch,
            (m.val & 0x7F) as u8,
            ((m.val >> 7) & 0x7F) as u8,
        ));
    }
    if pat.has_note_bends() {
        materialize_curves(pat, cl, sr, cl.pos, cl.pos + span, tc, |s, ch, lo, hi| {
            ev.push((s, KIND_CURVE, ch, lo, hi))
        });
    }
    for m in pat.polys.iter() {
        let s = tc.at(pat, cl, m.at, sr);
        if s < cl.cut || s - cl.cut >= span {
            continue;
        }
        ev.push((base + s, 4, m.ch, m.note, m.val));
    }
}

/// v150 (card t_3911ce56): SINGLE SOURCE for dispatching one staged
/// `(offset, kind, ch, d1, d2)` event onto a scripted instrument. Five RT
/// drains used to carry this match in lockstep — it lives HERE only now.
/// Callers sort the tuple first, so note-offs (kind 0) precede note-ons
/// (kind 3) at one sample (a retrigger never kills its own note).
/// v42/MPE: kind 4 = per-note aftertouch — d1 = note, d2 = pressure
/// 0..=127 (midipat::Poly law): v104 (card t_0ab25d9a) armed HOSTED
/// plugins with 0xA0; v106 (card t_a4df161f) routes it to scripted synths
/// via Instance::poly_at — ABI v3 scripts get the raw byte, v1/v2 scripts
/// no-op inside the call (the historic clean drop). Kind 5 = 14-bit bend
/// (d1 = LSB, d2 = MSB). RT-safe: no alloc, no lock, no IO.
#[inline]
fn apply_script_event(inst: &crate::synth::Instance, kind: u8, ch: u8, d1: u8, d2: u8) {
    match kind {
        0 => inst.note_off(ch, d1),
        1 => inst.cc(ch, d1, d2),
        2 => inst.press(ch, d2),
        4 => inst.poly_at(ch, d1, d2),
        5 => inst.bend(
            ch,
            crate::midipat::bend_to_st(((d2 as u16) << 7) | (d1 as u16)),
        ),
        // v167 (pbc-1): kind 7 = drawn per-note pitch curve materialized at
        // sample resolution; the i16 deci-cent payload decodes to an
        // UNCLAMPED f32 semitone offset (the whole point: the curve is the
        // carrier, MIDI's ±12 st roll law and the track bend range never
        // touch the scripted path).
        7 => inst.bend(ch, curve_st(d1, d2)),
        _ => inst.note_on(ch, d1, d2),
    }
}

/// v167 (pbc-1, card t_879a77ef): kind 7 = CONTINUOUS CURVE BEND. A
/// per-note [`crate::midipat::NoteBend`] drawn by the user, materialized
/// at SAMPLE resolution into the shared event stream. Payload: d1/d2 =
/// i16 DECI-SEMITONES little-endian (0.001 st steps — quantization 100×
/// below audibility; ±32.767 st span covers the full ±24 st curve bound).
/// This is NOT the kind-5 roll-space currency: plugin feeds decode the
/// payload at the queue choke point, auto-widen the RPN0 bend range to
/// carry it, and push plugin-currency bytes verbatim (see `midi3_raw`
/// kind-7 — the d2 bit-7 direct-currency marker); lane events inside a
/// curve's tick window are skipped at staging (the baked lane stays the
/// SMF-export/legacy shape). Live wheel, orphan segments and
/// hand-imported bends keep the kind-5 law untouched.
pub(crate) const KIND_CURVE: u8 = 7;

/// Encode one curve bend (semitones) as a kind-7 event. RT-safe.
#[inline]
pub(crate) fn curve_ev(off: u64, ch: u8, st: f32) -> (u64, u8, u8, u8, u8) {
    let c10 = (st * 1000.0).round().clamp(-32768.0, 32767.0) as i16;
    let u = c10 as u16;
    (off, KIND_CURVE, ch, (u & 0xFF) as u8, ((u >> 8) as u8))
}

/// Decode a kind-7 payload to semitones. RT-safe.
#[inline]
pub(crate) fn curve_st(d1: u8, d2: u8) -> f32 {
    ((d1 as u16 | ((d2 as u16) << 8)) as i16) as f32 * 0.001
}

/// v167 (pbc-1): the HOSTED wire form of a curve bend — the 3-byte form
/// every hosted queue choke point accepts and re-pushes as real 14-bit
/// pitch bend. Thin wrapper over the `midi3_raw` kind-7 arm (the SOLE
/// 0xE0 curve constructor — v150 byte-map doctrine; do not hand-build
/// 0xE0 bytes elsewhere). The internal tuple carries full decicents, but
/// the pitch-bend wire has only a 14-bit pair, so the wire quantizes to
/// QUARTER DECICENTS (0.004 st = 0.4 ¢ steps — 10x below the ~5 ¢ JND,
/// while the scripted path keeps full 0.001 st). Payload: standard MIDI
/// 14-bit pair, OFFSET-BINARY (8192 = 0 st, range +-8191x0.004 =
/// +-32.76 st — covers the +-24 st curve bound). Marker: byte-2 bit 7 —
/// legacy roll writers always mask d2 to 7 bits, so it can only
/// originate in the kind-7 arm. RT-safe.
#[inline]
pub(crate) fn curve_wire(ch: u8, st: f32) -> [u8; 3] {
    let ev = curve_ev(0, ch, st);
    midi3_raw(7, ch, ev.3, ev.4)
}

/// Decode [`curve_wire`]'s payload to semitones (0.004 st quantum).
/// Callers must first check `msg[2] & 0x80 != 0`. RT-safe.
#[inline]
pub(crate) fn curve_wire_st(msg: [u8; 3]) -> f32 {
    let raw = (((msg[2] & 0x7F) as u16) << 7 | (msg[1] & 0x7F) as u16) as i16;
    (raw - 8192) as f32 * 0.004
}

/// v167: materialize every active curve of `pat` that overlaps the ABSOLUTE
/// sample window [w0, w1) into kind-7 events via [`note_curve_events`] —
/// the single per-note generator shared by both staging passes, the roll
/// preview and the pins. The note trim law mirrors note staging
/// (`s0 < cut || s0 - cut >= span` skips). RT-safe given a non-allocating
/// `push` (scratch Vec / ev buffer behind it).
fn materialize_curves<F: FnMut(u64, u8, u8, u8)>(
    pat: &crate::midipat::Pattern,
    cl: &crate::arrange::Clip,
    sr: u32,
    w0: u64,
    w1: u64,
    tc: crate::tempo::TickCtx,
    mut push: F,
) {
    let avail = tc.alen(pat, cl, sr);
    let span = cl.span(avail);
    let base = cl.pos.saturating_sub(cl.cut);
    // v214: notes this pass actually renders (same trim law as below), so
    // the per-note reset is suppressed only by OWNERS that exist here.
    let mut owned: Vec<(u8, u64, u64)> = Vec::new();
    for note in pat.notes.iter() {
        let Some(i) = note.bend else { continue };
        let Some(nb) = pat.note_bends.get(i as usize) else { continue };
        if !nb.active() {
            continue;
        }
        let s0 = tc.at(pat, cl, note.start, sr);
        if s0 < cl.cut || s0 - cl.cut >= span {
            continue;
        }
        let len_s = tc.len_of(pat, cl, note.start, note.len, sr).max(1);
        owned.push((note.ch, base + s0, base + s0 + len_s));
    }
    for note in pat.notes.iter() {
        let Some(i) = note.bend else { continue };
        let Some(nb) = pat.note_bends.get(i as usize) else { continue };
        if !nb.active() {
            continue;
        }
        let s0 = tc.at(pat, cl, note.start, sr);
        if s0 < cl.cut || s0 - cl.cut >= span {
            continue; // same trim law as the note staging above
        }
        let on = base + s0;
        let len_s = tc.len_of(pat, cl, note.start, note.len, sr).max(1);
        let allow = !curve_owner_at(&owned, note.ch, on + len_s);
        note_curve_events(nb, note.ch, on, len_s, w0, w1, allow, &mut push);
    }
}

/// v167 (pbc-1): emit ONE note's [`crate::midipat::NoteBend`] as kind-7
/// events across the ABSOLUTE sample window [w0, w1) ∩ [on, on+len_s).
/// One event per sample the value MOVES on (≥0.001 st): constant segments
/// emit exactly once (the instrument holds), fast ramps emit EVERY sample
/// — that density IS the "as fast as they want" acceptance (no 8-tick
/// bake staircase anymore); the note-end value HOLDS *within the note*
/// (v101 law: an 808 slide stays put while it sounds).
/// v214 (card t_924382a8) PER-NOTE law: channel bend LATCHES, so once the
/// note's life ends the channel must not keep the value — when `allow_
/// end_reset` and the window contains the note-end sample
/// (`w0 <= r < w1`, r = on+len_s) and the curve's end value is not center,
/// emit ONE 0.0 event at r. `allow_end_reset` is the ownership knob the
/// callers compute: FALSE while another same-channel curve note strictly
/// contains r — that note owns the channel there (a constant curve emits
/// once, so a stomped value would be permanent). Notes STARTING at r do
/// not suppress: the tuple sort puts this reset (kind-7 payload 0x0000,
/// the lexicographic minimum) before any other kind-7 payload at r.
/// Sample-accurate by construction: the consumer sees the PCHIP value at
/// each event's exact sample. `push` gets
/// (absolute sample, ch, lo-byte, hi-byte). RT-safe.
#[allow(clippy::too_many_arguments)]
pub(crate) fn note_curve_events<F: FnMut(u64, u8, u8, u8)>(
    nb: &crate::midipat::NoteBend,
    ch: u8,
    on: u64,
    len_s: u64,
    w0: u64,
    w1: u64,
    allow_end_reset: bool,
    mut push: F,
) {
    let r = on + len_s;
    let a = on.max(w0);
    let b = r.min(w1);
    if a < b {
        let mut prev = f32::NAN;
        for s in a..b {
            let t = ((s - on) as f32 / len_s as f32).clamp(0.0, 1.0);
            let st = nb.cents_at(t) * 0.01;
            if !prev.is_nan() && (st - prev).abs() < 1e-4 {
                continue;
            }
            let e = curve_ev(s, ch, st);
            push(e.0, e.2, e.3, e.4);
            prev = st;
        }
    }
    // v214: hand the latch back. Exactly one zero event at the note-end
    // sample iff the window covers r (RT block boundaries: the block whose
    // window STARTS at r emits it — the loop above self-skips there).
    if allow_end_reset && w0 <= r && r < w1 && nb.cents_at(1.0) != 0.0 {
        let e = curve_ev(r, ch, 0.0);
        push(e.0, e.2, e.3, e.4);
    }
}

/// v214: does another active-curve note OWN sample `r` (strict containment,
/// same channel)? `owned` = (ch, start_sample, end_sample) of every
/// active-curve note the staging pass renders. A note's own entry never
/// qualifies (r == its end is not < end), so callers pass the full list.
fn curve_owner_at(owned: &[(u8, u64, u64)], ch: u8, r: u64) -> bool {
    owned.iter().any(|&(c, s, e)| c == ch && s < r && r < e)
}

/// v167: whole-pattern curve events in PATTERN time (clip at position 0,
/// no trim) — the shape the roll audition/preview and the pins consume.
pub(crate) fn pattern_curve_events(
    pat: &crate::midipat::Pattern,
    sr: u32,
) -> Vec<(u64, u8, u8, u8, u8)> {
    let mut out = Vec::new();
    // v214: ownership list for the per-note end reset (see materialize_curves).
    let owned: Vec<(u8, u64, u64)> = pat
        .notes
        .iter()
        .filter_map(|n| {
            let i = n.bend?;
            pat.note_bends.get(i as usize).filter(|nb| nb.active())?;
            let on = pat.ticks_to_samples(n.start, sr);
            let len_s = pat.ticks_to_samples(n.len.max(1), sr).max(1);
            Some((n.ch, on, on + len_s))
        })
        .collect();
    for note in pat.notes.iter() {
        let Some(i) = note.bend else { continue };
        let Some(nb) = pat.note_bends.get(i as usize) else { continue };
        if !nb.active() {
            continue;
        }
        let on = pat.ticks_to_samples(note.start, sr);
        let len_s = pat.ticks_to_samples(note.len.max(1), sr).max(1);
        let allow = !curve_owner_at(&owned, note.ch, on + len_s);
        note_curve_events(nb, note.ch, on, len_s, 0, u64::MAX, allow, |s, ch, lo, hi| {
            out.push((s, KIND_CURVE, ch, lo, hi))
        });
    }
    out
}

/// v150: SINGLE SOURCE for the scripted-instrument scan/dispatch loop the
/// offline bounces and every RT MIDI pass share. `ev` must be sorted
/// `(offset, kind, ch, d1, d2)` events, offsets relative to `out`'s start.
/// Audio renders between event offsets (and after the last event) via
/// `process_into`; all events at one raw offset dispatch in tuple order,
/// so callers get off-before-on for free. Events at or past `out.len()`
/// still dispatch (in order) but contribute no gap audio — and the loop
/// always consumes them (old per-site forms could spin on such an event;
/// unreachable for today's callers, which all pre-clamp).
/// Live/audition callers prime via `prime_drive_script` (v361) before the
/// first event when staging matters (sampler asset sync). RT-safe: no alloc, no lock, no IO.
fn drive_script_events(
    inst: &crate::synth::Instance,
    ev: &[(usize, u8, u8, u8, u8)],
    p: &[f32; crate::synth::MAX_PARAMS],
    out: &mut [f32],
) {
    let lim = out.len();
    let mut cur = 0usize;
    let mut i = 0usize;
    while i < ev.len() {
        let raw = ev[i].0;
        let off = raw.min(lim);
        if off > cur {
            // SAFETY: single-threaded here; one instance, one call.
            unsafe { inst.process_into(&mut out[cur..off], p) };
            cur = off;
        }
        while i < ev.len() && ev[i].0 == raw {
            let (_, kind, ch, d1, d2) = ev[i];
            apply_script_event(inst, kind, ch, d1, d2);
            i += 1;
        }
    }
    if cur < lim {
        unsafe { inst.process_into(&mut out[cur..], p) };
    }
}

/// v361 (REF-FIND t_af6231d4): SINGLE SOURCE for the "prime, then drive"
/// pair every scripted-instrument render leg shares (live MIDI pass, poly
/// pass, per-track audition, default-slot audition). `prime` = the block
/// carries events: a zero-length `process_into` BEFORE the first event
/// lets a sampler sync its asset buffer + root param (a note staged at
/// sample 0 would otherwise find an empty buffer and vanish — the
/// "sampler needs a synth re-selection" bug). One call, no audio, exact
/// params. RT-safe: no alloc, no lock, no IO.
#[inline]
fn prime_drive_script(
    inst: &crate::synth::Instance,
    ev: &[(usize, u8, u8, u8, u8)],
    p: &[f32; crate::synth::MAX_PARAMS],
    prime: bool,
    out: &mut [f32],
) {
    if prime {
        // SAFETY: single-threaded here; one instance, one call.
        unsafe { inst.process_into(&mut [], p) };
    }
    drive_script_events(inst, ev, p, out);
}

/// v361: scripted-instrument arm that ADDS its block into a shared track
/// row (live MIDI pass + poly pass). `scratch` is the caller's reusable
/// mono block — cleared + resized to `block_n` here (capacity persists, so
/// no steady-state allocation). `row.len() >= block_n` (caller-seeded).
#[inline]
fn render_script_arm(
    inst: &crate::synth::Instance,
    ev: &[(usize, u8, u8, u8, u8)],
    p: &[f32; crate::synth::MAX_PARAMS],
    prime: bool,
    scratch: &mut Vec<f32>,
    block_n: usize,
    row: &mut [f32],
) {
    scratch.clear();
    scratch.resize(block_n, 0.0);
    prime_drive_script(inst, ev, p, prime, &mut scratch[..block_n]);
    for (r, m) in row[..block_n].iter_mut().zip(scratch[..block_n].iter()) {
        *r += *m;
    }
}

/// v150: SINGLE SOURCE for staging one `(kind, ch, d1, d2)` event as the
/// 3-byte raw MIDI message `process_with_midi` consumes. v42/MPE: kind 4
/// (per-note aftertouch) and kind 5 (14-bit bend: d1 = LSB, d2 = MSB)
/// ride straight into the entry's raw-message queue. Note-on velocity is
/// clamped to >= 1 (a 0-vel on must never hang a note). RT-safe.
/// v158 (card t_6be29eaa): the offline bounce (`render_midi_vst`) stages
/// through HERE too — its legacy 4-arm matcher dropped kinds 4/5 into
/// the note-on arm (ghost notes on every export using bend/AT); live and
/// offline bytes can no longer drift.
#[inline]
pub(crate) fn midi3_raw(kind: u8, ch: u8, d1: u8, d2: u8) -> [u8; 3] {
    match kind {
        0 => [0x80 | ch & 0x0F, d1 & 0x7F, 0],
        1 => [0xB0 | ch & 0x0F, d1 & 0x7F, d2 & 0x7F],
        2 => [0xD0 | ch & 0x0F, d2 & 0x7F, 0],
        4 => [0xA0 | ch & 0x0F, d1 & 0x7F, d2 & 0x7F],
        5 => [0xE0 | ch & 0x0F, d1 & 0x7F, d2 & 0x7F],
        // v167 (pbc-1): kind 7 (drawn-curve bend) rides the pitch-bend
        // wire in OFFSET-BINARY 14-bit currency (quantum 0.004 st = 0.4 ¢,
        // +-8191 units = +-32.76 st covers the +-24 st curve bound;
        // 8192 = 0 st) with byte-2 bit-7 as the DIRECT-CURRENCY marker:
        // the queue choke points decode the semitones, AUTO-WIDEN the RPN0
        // range and push the plugin-currency 14-bit value verbatim — never
        // the roll-law rescale (which physically walls at +-12 st). Legacy
        // roll writers always mask d2 to 7 bits, so bit 7 can only ever
        // originate here. THIS arm is the sole 0xE0 curve constructor
        // (v150 byte-map doctrine); `curve_wire` wraps it.
        // v400 (card t_fa75827a): per-note TUNING carrier for hosted
        // plugins that take an exact per-note pitch (CLAP note-expression
        // TUNING). Status 0xF5 (an undefined system-common byte: no host
        // path, VST or CLAP, ever receives it from any other writer);
        // d1/d2 = the 14-bit offset-binary `tune_raw` value (lsb, msb).
        // `claphost::fill_events` turns it into a NOTE_EXPRESSION event
        // for the note-on queued right behind it. Only `stage_edo`
        // constructs it, only for entries reporting `per_note_tuning`.
        8 => [0xF5, d1 & 0x7F, d2 & 0x7F],
        7 => {
            let q = (curve_st(d1, d2) * 250.0).round().clamp(-8191.0, 8191.0) as i16;
            let raw = (q + 8192) as u16;
            [0xE0 | ch & 0x0F, (raw & 0x7F) as u8, (((raw >> 7) & 0x7F) as u8) | 0x80]
        }
        _ => [0x90 | ch & 0x0F, d1 & 0x7F, d2.clamp(1, 127)],
    }
}

/// v400: 14-bit offset-binary encoding of a per-note tuning offset in
/// SEMITONES for the [`midi3_raw`] kind-8 carrier (8192 = 0 st, +-1 st
/// full scale: 0.0122 cent per step, far finer than the +-0.5 st
/// residual the EDO pass ever needs). RT-safe.
#[inline]
pub(crate) fn tune_raw(st: f32) -> u16 {
    (8192.0 + st * 8192.0).round().clamp(0.0, 16383.0) as u16
}

/// Decode [`tune_raw`] (callers pass the carrier's d1 = lsb, d2 = msb).
#[inline]
pub(crate) fn tune_st(d1: u8, d2: u8) -> f64 {
    ((((d2 & 0x7F) as i32) << 7 | (d1 & 0x7F) as i32) - 8192) as f64 / 8192.0
}

/// v401 (card t_8497ae2e): status byte of the PRIVATE per-note key marker
/// `[TUNE_KEY, physical_key, 0]` that [`stage_edo`] places before a VST3
/// per-note-tuned note-on / note-off — the per-voice token (two physical keys
/// can share one nearest 12-EDO key at N > 12, so the sounded key alone cannot
/// pair an off with its on). 0xF4 is an undefined system-common status: no
/// real channel-voice stream carries it, and only entries whose
/// [`TuneMode`] is `Vst3` ever receive one. The residual itself rides the
/// shared v400 kind-8 (0xF5) carrier ([`tune_raw`]).
pub(crate) const TUNE_KEY: u8 = 0xF4;
/// v401: `[TUNE_PANIC, 0, 0]` — release every per-note-tuned VST3 voice.
pub(crate) const TUNE_PANIC: u8 = 0xF6;

/// How a hosted plugin takes the EDO residual (see [`stage_edo`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TuneMode {
    /// Channel-wide pitch bend (VST2, scripts, non-advertising plugins).
    Off,
    /// v400: CLAP note-expression TUNING — kind-8 carrier + note-on.
    Clap,
    /// v401: VST3 `kTuningTypeID` — kind-8 carrier + [`TUNE_KEY`] + note-on.
    Vst3,
}

/// `true` = the v400 CLAP-style carrier target (the pre-v401 `tuned: bool`
/// meaning); VST3 callers pass [`TuneMode::Vst3`] explicitly.
impl From<bool> for TuneMode {
    fn from(b: bool) -> Self {
        if b { TuneMode::Clap } else { TuneMode::Off }
    }
}

/// v416 (card t_12453b40): voice-table capacity of one [`EdoRes`]. A chord
/// rarely holds more than a dozen notes per track; a full table degrades to
/// the legacy shared-channel path (never drops a note).
pub(crate) const EDO_VOICES: usize = 24;

/// Two residuals closer than this (semitones, 0.01 cent) are the SAME pitch
/// offset: such notes may share one channel wheel.
const EDO_RES_EPS: f32 = 1e-4;

/// One sounding hosted note staged by [`stage_edo`]'s bend path: the
/// physical key as written (`src` channel + `phys`), and what actually went
/// on the wire (`wire` channel + `key`).
#[derive(Clone, Copy, Default)]
struct EdoVoice {
    src: u8,
    phys: u8,
    wire: u8,
    key: u8,
}

/// Per-(track, feed-context) EDO staging state for [`stage_edo`].
///
/// * `res[w]` — the EDO residual (semitones) currently on WIRE channel `w`'s
///   pitch wheel (v164: lane/curve bends compose with it).
/// * v416: `voices` — every sounding note staged through the pitch-bend
///   path. Raw MIDI pitch bend is CHANNEL-wide, so a non-12 EDO chord whose
///   notes need DIFFERENT residuals cannot share a channel: the conflicting
///   note is rotated onto a free wire channel (MPE-style, one bend per
///   note) and its note-off follows it. `src_seen` = channels that have
///   carried a note as SOURCE (rotation prefers channels that never did).
#[derive(Clone, Copy)]
pub struct EdoRes {
    res: [f32; 16],
    /// Residual last INJECTED on each wire channel's wheel (what the plugin
    /// latched): a note needing a different one re-sends, an in-tune note
    /// after a bent one re-centers.
    wheel: [f32; 16],
    voices: [EdoVoice; EDO_VOICES],
    n: u8,
    src_seen: u16,
}

impl Default for EdoRes {
    fn default() -> Self {
        EdoRes {
            res: [0.0; 16],
            wheel: [0.0; 16],
            voices: [EdoVoice::default(); EDO_VOICES],
            n: 0,
            src_seen: 0,
        }
    }
}

impl std::ops::Index<usize> for EdoRes {
    type Output = f32;
    fn index(&self, c: usize) -> &f32 {
        &self.res[c]
    }
}

impl EdoRes {
    /// Forget every tracked voice (their synth was `all_off`ed / seeked).
    pub(crate) fn clear_voices(&mut self) {
        *self = Self::default();
    }

    /// Test/inspection: the residual currently on `c`'s wheel bookkeeping.
    #[cfg(test)]
    pub(crate) fn tracked(&self) -> usize {
        self.n as usize
    }

    fn live(&self) -> &[EdoVoice] {
        &self.voices[..self.n as usize]
    }

    /// Oldest voice staged for `(src, phys)`.
    fn find(&self, src: usize, phys: u8) -> Option<usize> {
        self.live().iter().position(|v| v.src as usize == src && v.phys == phys)
    }

    fn remove(&mut self, i: usize) -> EdoVoice {
        let v = self.voices[i];
        let n = self.n as usize;
        self.voices.copy_within(i + 1..n, i);
        self.n -= 1;
        v
    }

    fn push(&mut self, v: EdoVoice) {
        if (self.n as usize) < EDO_VOICES {
            self.voices[self.n as usize] = v;
            self.n += 1;
        }
    }

    fn busy(&self, w: usize) -> bool {
        self.live().iter().any(|v| v.wire as usize == w)
    }

    /// Wire channels OTHER than `c` carrying notes sourced from `c`
    /// (bit per channel): lane/CC/pressure follow their notes there.
    fn mirror_mask(&self, c: usize) -> u16 {
        self.live()
            .iter()
            .filter(|v| v.src as usize == c && v.wire as usize != c)
            .fold(0u16, |m, v| m | 1 << v.wire)
    }

    /// Wire channel for a new note on source channel `c` needing residual
    /// `r`: `c` itself unless it already carries notes at a DIFFERENT
    /// residual, then a free channel (never-a-source first, high to low),
    /// else None (table/channels exhausted -> caller shares `c`, legacy).
    fn pick_wire(&self, c: usize, r: f32) -> Option<usize> {
        if !self.busy(c) || (self.res[c] - r).abs() <= EDO_RES_EPS {
            return Some(c);
        }
        for pass in 0..2 {
            for w in (0..16usize).rev() {
                if pass == 0 && self.src_seen >> w & 1 != 0 {
                    continue;
                }
                if !self.busy(w) {
                    return Some(w);
                }
            }
        }
        None
    }
}

/// v401: public re-export of [`stage_edo`] for the acceptance probe
/// (`examples/v401_note_tuning_probe.rs`) — drives the EXACT live mapper.
#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub fn stage_edo_probe(
    evq: &mut Vec<(usize, [u8; 3])>,
    off: usize,
    kind: u8,
    ch: u8,
    d1: u8,
    d2: u8,
    res: &mut EdoRes,
    tuned: bool,
) {
    let mode = if tuned { TuneMode::Vst3 } else { TuneMode::Off };
    stage_edo(evq, off, kind, ch, d1, d2, res, mode)
}

/// v164 (card t_0c73850c): EDO-aware MIDI staging — the single source in
/// front of EVERY `evq.push` that feeds a hosted plugin (four live paths +
/// `render_midi_vst`; v150 single-source doctrine).
///
/// At the default 12-EDO tuning (`N == 12`, where every residual is exactly
/// zero for ANY root) this pushes the plain [`midi3_raw`] byte and nothing
/// else — the pre-v164 stream, byte-identical by pin
/// (`v164_stage_n12_is_byte_identical`).
///
/// With N ≠ 12 a physical key maps to the NEAREST 12-EDO key
/// ([`crate::tune::residual`]) — note-ON *and* note-OFF (a note-off that
/// named the physical key would never stop the played one) — and one
/// roll-space pitch bend (midipat ±12 st law) is injected immediately
/// before the remapped note-on. The v103 `queue()` choke point rescales it
/// into the track's announced bend range and fires the RPN0 burst on its
/// own; the v164 spike (since retired; live arbiter `examples/v165_bend_probe.rs`, ADLplug) proved
/// plugins LATCH that pre-note bend from the note's first sample. Lane
/// bends (kind 5) compose with the wire channel's residual kept in
/// `res[ch]`, so a glide moves RELATIVE to the EDO offset instead of
/// erasing it. Because the wheel LATCHES, an in-tune note after a bent one
/// re-centers it first (v416; the pre-v416 stream left the old bend on).
///
/// v416 (card t_12453b40): pitch bend is CHANNEL-wide, so chord notes that
/// need DIFFERENT residuals cannot share one channel. On this (bend) path
/// each note is therefore MPE-rotated: a note whose residual differs from
/// the notes already sounding on its channel goes to a FREE channel with its
/// own bend, its note-off follows it (voice table in [`EdoRes`]), and lane /
/// CC / pressure for the source channel are mirrored to the channels its
/// notes occupy. Mono lines, single notes and chords whose notes share one
/// residual stay on the source channel — byte-identical to before. Limits:
/// a plugin that ignores MIDI channels (omni, the usual VST2) sounds the
/// exact chord; a plugin that routes by channel (multitimbral parts) hears
/// the rotated notes on other parts; when all 16 channels / the voice table
/// are exhausted the legacy shared-bend behavior applies (never a dropped
/// note). A track bend range of 0 parks the wheel at center — residuals are
/// then lost and the nearest key alone decides the pitch.
///
/// v400 (card t_fa75827a): `tuned` = the target entry takes an EXACT
/// per-note tuning (`StageEntry::per_note_tuning` — a CLAP that
/// advertises the CLAP note dialect, i.e. `clap_event_note_expression`).
/// Then NO channel bend is injected at all: each note-on is preceded
/// (same offset, stable queue order) by ONE kind-8 tuning carrier holding
/// that note's own residual, so a chord's notes each sound at their exact
/// EDO pitch instead of sharing the last note's bend. `res[c]` stays 0 on
/// this path, so lane/curve bends compose to the plain lane value. At
/// N == 12 the fast path returns first: bytes identical either way.
///
/// v1055 (card t_fbce4948): the configured A4 reference rides the same
/// law — `tune::ref_offset_st()` folds into the residual on BOTH paths
/// (the wheel and the kind-8 per-note carrier), so a plugin at a
/// non-default reference plays the reference pitch even at N = 12 (the
/// byte-identical fast path then only fires at the default reference).
#[allow(clippy::too_many_arguments)]
pub(crate) fn stage_edo(
    evq: &mut Vec<(usize, [u8; 3])>,
    off: usize,
    kind: u8,
    ch: u8,
    d1: u8,
    d2: u8,
    res: &mut EdoRes,
    mode: impl Into<TuneMode>,
) {
    let mode: TuneMode = mode.into();
    let (n, root) = crate::tune::get();
    // v1055 (card t_fbce4948): the configured A4 reference enters as a
    // constant semitone offset folded into EVERY staged residual — the
    // wheel, the kind-8 carrier and (through `res.res`) the lane and
    // curve bends all carry reference + EDO together. Bit-exact 0.0 at
    // the default reference, so the fast path and every identity pin are
    // untouched.
    let ref_off = crate::tune::ref_offset_st() as f32;
    if n == 12 && res.n == 0 && ref_off == 0.0 {
        // Bit-identical fast path for every unretuned session.
        evq.push((off, midi3_raw(kind, ch, d1, d2)));
        return;
    }
    let c = (ch & 0x0F) as usize;
    // Bend-wire writer: one roll-space bend (the ONE emitter, v150) on `w`.
    let bend = |evq: &mut Vec<(usize, [u8; 3])>, at: usize, w: usize, st: f32| {
        let raw = crate::midipat::st_to_bend(st);
        evq.push((at, midi3_raw(5, w as u8, (raw & 0x7F) as u8, ((raw >> 7) & 0x7F) as u8)));
    };
    match kind {
        3 => {
            let (key, r_edo) = crate::tune::residual(n, root, d1);
            // v1055: EDO residual + A4 reference offset = the staged
            // residual. The kind-8 carrier clamps at ±1 st full scale,
            // so an extreme reference degrades gracefully (it never wraps
            // a note away); the wheel rides the ±12 st roll law.
            let r = r_edo + ref_off;
            if mode != TuneMode::Off {
                // v400 (t_fa75827a) CLAP / v401 (t_8497ae2e) VST3: exact
                // per-note pitch — the residual rides WITH the note, never on
                // the shared channel wheel (res stays 0 so lane/curve bends
                // compose with a zero residual). Always emitted (even r == 0)
                // so a stale tuning can never leak between notes. VST3 adds
                // the physical-key voice token between carrier and note-on.
                res.res[c] = 0.0;
                let raw = tune_raw(r);
                evq.push((off, midi3_raw(8, ch, (raw & 0x7F) as u8, ((raw >> 7) & 0x7F) as u8)));
                if mode == TuneMode::Vst3 {
                    evq.push((off, [TUNE_KEY, d1 & 0x7F, 0]));
                }
                evq.push((off, midi3_raw(3, ch, key, d2)));
                return;
            }
            res.src_seen |= 1 << c;
            // A retrigger of a still-held (src, phys) replaces its entry
            // (the plugin retriggers that key; one voice per physical key).
            if let Some(i) = res.find(c, d1) {
                res.remove(i);
            }
            let w = res.pick_wire(c, r).unwrap_or(c);
            res.res[w] = r;
            if (r - res.wheel[w]).abs() > 0.0 {
                // The injected residual travels THROUGH midi3_raw too
                // (kind 5 = the one bend emitter, v150 single-map doctrine).
                // v416: the wheel LATCHES, so an in-tune note after a bent
                // one (or onto a recycled channel) re-centers (r = 0).
                bend(evq, off.saturating_sub(1), w, r);
                res.wheel[w] = r;
            }
            evq.push((off, midi3_raw(3, w as u8, key, d2)));
            res.push(EdoVoice { src: c as u8, phys: d1, wire: w as u8, key });
        }
        0 => {
            // v401: a per-note-tuned VST3 voice is keyed by the PHYSICAL key
            // (see TUNE_KEY); tuned notes never enter the v416 voice table.
            // Stop the voice we ACTUALLY played, where we played it.
            let tracked = res.find(c, d1).filter(|_| mode != TuneMode::Vst3);
            if let Some(i) = tracked {
                let v = res.remove(i);
                evq.push((off, midi3_raw(0, v.wire, v.key, d2)));
            } else {
                if mode == TuneMode::Vst3 {
                    evq.push((off, [TUNE_KEY, d1 & 0x7F, 0]));
                }
                let (key, _) = crate::tune::residual(n, root, d1);
                evq.push((off, midi3_raw(0, ch, key, d2)));
            }
        }
        5 => {
            let lane = crate::midipat::bend_to_st(((d2 as u16) << 7) | (d1 as u16));
            bend(evq, off, c, lane + res.res[c]);
            let m = res.mirror_mask(c);
            for w in (0..16usize).filter(|w| m >> w & 1 != 0) {
                bend(evq, off, w, lane + res.res[w]);
            }
        }
        // v167 (pbc-1): curve bends (decicent tuple payload) compose the
        // same v164 residual law as lane bends above — the channel already
        // carries the last played key's residual, so the curve shifts
        // RELATIVE to the EDO offset instead of erasing it. Re-encoded to
        // the hosted wire form (see `curve_wire`) for the queue choke point.
        7 => {
            let lane = crate::audio::curve_st(d1, d2);
            evq.push((off, curve_wire(ch, lane + res.res[c])));
            let m = res.mirror_mask(c);
            for w in (0..16usize).filter(|w| m >> w & 1 != 0) {
                evq.push((off, curve_wire(w as u8, lane + res.res[w])));
            }
        }
        // Channel-wide controllers follow the source channel's notes onto
        // their rotated channels (sustain pedal, mod wheel, pressure).
        1 | 2 => {
            evq.push((off, midi3_raw(kind, ch, d1, d2)));
            let m = res.mirror_mask(c);
            for w in (0..16usize).filter(|w| m >> w & 1 != 0) {
                evq.push((off, midi3_raw(kind, w as u8, d1, d2)));
            }
            // CC 120 / 123 end every note of the channel: the table follows.
            if kind == 1 && (d1 == 120 || d1 == 123) {
                let mut i = 0;
                while i < res.n as usize {
                    if res.voices[i].src as usize == c {
                        res.remove(i);
                    } else {
                        i += 1;
                    }
                }
            }
        }
        // Per-note aftertouch names the key: aim it at the voice's own wire
        // and SOUNDED key when one is tracked.
        4 => match res.find(c, d1) {
            Some(i) => {
                let v = res.voices[i];
                evq.push((off, midi3_raw(4, v.wire, v.key, d2)));
            }
            None => evq.push((off, midi3_raw(kind, ch, d1, d2))),
        },
        _ => evq.push((off, midi3_raw(kind, ch, d1, d2))),
    }
}

/// Render staged absolute-sample events through `inst` into `len` samples
/// of `out` (starting at timeline `from`). Events outside the window are
/// ignored; notes ringing at `from` simply start ringing at sample 0 of
/// this bounce (offline bounces are stateless).
pub fn render_midi_events(
    inst: &crate::synth::Instance,
    ev: &mut [(u64, u8, u8, u8, u8)],
    from: u64,
    len: usize,
    out: &mut [f32],
) {
    let mut p: [f32; crate::synth::MAX_PARAMS] = [0.0; crate::synth::MAX_PARAMS];
    inst.read_params(&mut p);
    // Prime before events (see render_midi_block): a note at offset 0 must
    // not be delivered onto a script instrument that has never processed.
    unsafe { inst.process_into(&mut out[..0], &p) };
    let mut ev: Vec<(usize, u8, u8, u8, u8)> = ev
        .iter()
        .filter(|(at, ..)| *at >= from && *at - from < len as u64)
        .map(|(at, k, c, d1, d2)| ((*at - from) as usize, *k, *c, *d1, *d2))
        .collect();
    // Note-offs (kind 0) before note-ons (kind 3) at one sample.
    ev.sort_unstable();
    drive_script_events(inst, &ev, &p, out);
    inst.all_off();
}

/// Peak level below which a rendered MIDI block counts as silent
/// (~ -80 dBFS): only such blocks advance the synth's stop-the-clock timer.
const MIDI_SILENCE_FLOOR: f32 = 1e-4;
/// Consecutive silent blocks (nothing scheduled) after which a track's
/// synth stops advancing — a few tens of ms, far below any real tail but
/// long enough for the piano's ~70 ms damper release.
const MIDI_QUIET_BLOCKS: u32 = 6;

/// v33: the track-render gate (issue: "knobs and sliders don't update
/// unless a note is actively being played"). TRUE = skip this block.
/// First block is priming (positions only, no audio). Otherwise a block
/// renders when a pattern plays, live MIDI wants through, OR a plugin
/// synth is bound to a live track (`vst_open`) — plugins must run every
/// block or their meters/mod state/VST2-GUI-edited instance freeze
/// between notes. Script-only rigs keep the quiet-tail pause (free).
fn render_gate_blocked(block_n: usize, pattern_run: bool, live_any: bool, vst_open: bool) -> bool {
    block_n == 0 || (!pattern_run && !live_any && !vst_open)
}

/// The synth slot a live track plays: its own binding if any, else the
/// project default. TRUE when that resolves to a plugin instance.
fn slot_is_vst(
    slot: Option<&std::sync::Arc<SynthHandle>>,
    dflt: Option<&std::sync::Arc<SynthHandle>>,
) -> bool {
    slot.or(dflt)
        .is_some_and(|a| matches!(&**a, SynthHandle::Vst(_)))
}

/// Stage ONE track's pattern clips — and, when `live`, the raw keyboard
/// feed — into `ev` as `(block offset, kind, ch, d1, d2)` events, pushing
/// `ring` past every scheduled note-off. v33: factored out of the track
/// loop so the OWNER of a shared synth handle can stage its sharers'
/// events too (one merged stream per plugin instance; see
/// `render_midi_block`). Kind order puts offs (0) before ons (3) at equal
/// offsets so a retrigger never kills its own note.
/// v46: `only_lane = Some(li)` stages that child lane ALONE (poly mode
/// renders every child through its own synth copy; see the poly pass in
/// `render_midi_block`).
#[allow(clippy::too_many_arguments)]
fn stage_track_events(
    t: usize,
    arr: &Arrangement,
    midi_cache: &[Option<Arc<crate::midipat::Pattern>>],
    // v167: per-asset-index curve tick windows (from `Pattern::curve_regions`,
    // rebuilt by the RT on midi_gen) — lane events inside them are skipped.
    midi_regions: &[Vec<(u32, u32)>],
    live_ev: &[LiveEv],
    live: bool,
    pattern_run: bool,
    p0: u64,
    span_end: u64,
    block_n: usize,
    sr: u32,
    tc: crate::tempo::TickCtx,
    ev: &mut Vec<(usize, u8, u8, u8, u8)>,
    ring: &mut u64,
    only_lane: Option<usize>,
) {
    for (li, l) in arr.tracks[t].lanes.iter().enumerate() {
        if !pattern_run {
            break;
        }
        if only_lane.is_some_and(|w| w != li) {
            continue;
        }
        for cl in l.clips.iter() {
            let Some(Some(pat)) = midi_cache.get(cl.asset as usize) else {
                continue;
            };
            let avail = tc.alen(pat, cl, sr);
            let span = cl.span(avail);
            // Clip timeline window vs this block.
            if cl.end(avail) <= p0 || cl.pos >= span_end {
                continue;
            }
            let base = cl.pos.saturating_sub(cl.cut);
            for note in pat.notes.iter() {
                let s0 = tc.at(pat, cl, note.start, sr);
                if s0 < cl.cut || s0 - cl.cut >= span {
                    continue; // head trimmed away or past clip end
                }
                let on = base + s0;
                let len_s = tc.len_of(pat, cl, note.start, note.len, sr).max(1);
                if on >= p0 && on < span_end {
                    let vel = (note.vel as f32 * cl.gain * cl.fade_at(on, avail))
                        .clamp(0.0, 127.0)
                        .round() as u8;
                    if vel > 0 {
                        ev.push(((on - p0) as usize, 3, note.ch, note.note, vel));
                    }
                    let off_tl = on + len_s;
                    if off_tl >= p0 && off_tl < span_end {
                        ev.push(((off_tl - p0) as usize, 0, note.ch, note.note, 0));
                    }
                    *ring = (*ring).max(off_tl);
                } else if on < p0 && on + len_s > p0 && on + len_s <= span_end {
                    // Rang in earlier; its off lands in this block.
                    ev.push(((on + len_s - p0) as usize, 0, note.ch, note.note, 0));
                    *ring = (*ring).max(on + len_s);
                }
            }
            for m in pat.ccs.iter() {
                let s = tc.at(pat, cl, m.at, sr);
                if s < cl.cut || s - cl.cut >= span {
                    continue;
                }
                let at = base + s;
                if at >= p0 && at < span_end {
                    ev.push(((at - p0) as usize, 1, m.ch, m.num, m.val));
                }
            }
            for m in pat.press.iter() {
                let s = tc.at(pat, cl, m.at, sr);
                if s < cl.cut || s - cl.cut >= span {
                    continue;
                }
                let at = base + s;
                if at >= p0 && at < span_end {
                    ev.push(((at - p0) as usize, 2, m.ch, 0, m.val));
                }
            }
            // v42/MPE lanes: pattern bends and per-note aftertouch.
            // v167 (pbc-1): lane events inside an owned curve window are
            // skipped — the curve rides as sample-accurate kind-7 events
            // (block-relative offsets), see `materialize_curves`.
            let regs: &[(u32, u32)] = midi_regions
                .get(cl.asset as usize)
                .map(|v| v.as_slice())
                .unwrap_or(&[]);
            for m in pat.bends.iter() {
                if crate::midipat::Pattern::in_curve_region(regs, m.at) {
                    continue;
                }
                let s = tc.at(pat, cl, m.at, sr);
                if s < cl.cut || s - cl.cut >= span {
                    continue;
                }
                let at = base + s;
                if at >= p0 && at < span_end {
                    ev.push((
                        (at - p0) as usize,
                        5,
                        m.ch,
                        (m.val & 0x7F) as u8,
                        ((m.val >> 7) & 0x7F) as u8,
                    ));
                }
            }
            if pat.has_note_bends() {
                materialize_curves(pat, cl, sr, p0, span_end, tc, |s, ch, lo, hi| {
                    ev.push(((s - p0) as usize, KIND_CURVE, ch, lo, hi))
                });
            }
            for m in pat.polys.iter() {
                let s = tc.at(pat, cl, m.at, sr);
                if s < cl.cut || s - cl.cut >= span {
                    continue;
                }
                let at = base + s;
                if at >= p0 && at < span_end {
                    ev.push(((at - p0) as usize, 4, m.ch, m.note, m.val));
                }
            }
        }
    }
    // v32 live feed: this track's synth also plays what the player is
    // physically sending RIGHT NOW (selected + MIDI-rec-armed tracks, or
    // the ones a release has to follow; bound messages were filtered at the
    // port). v33: when the track
    // shares its synth handle, the owner stages this once per INSTANCE —
    // the exact duplicates that used to land here per sharing track are
    // what pushed voice-stealing plugins into dropping held notes.
    if live && !live_ev.is_empty() {
        for &(off, k, ch, d1, d2, to) in live_ev.iter() {
            if (to >> t) & 1 != 0 {
                ev.push((off.min(block_n), k, ch, d1, d2));
            }
        }
    }
}

impl Proc {
    /// Is (`ch`, `note`) on the instance track `t` plays still held by the
    /// keyboard, or by a clip across `p0`? A preview note-off must then
    /// leave the note alone.
    fn live_note_held(&self, t: usize, ch: u8, note: u8, p0: u64) -> bool {
        let handle = |x: usize| {
            self.synths_cache
                .get(x)
                .and_then(|o| o.as_ref())
                .or(self.dflt_synth.as_ref())
        };
        let Some(mine) = handle(t) else {
            return false;
        };
        // Poly strips play their copies, never the live instance.
        let shares = |x: usize| {
            !self.engine.poly_on(x)
                && (x == t || handle(x).is_some_and(|o| Arc::ptr_eq(o, mine)))
        };
        let keys = self.live_routes.key[(ch & 0x0F) as usize][(note & 0x7F) as usize];
        if (0..MAX_LOOPS).any(|x| (keys >> x) & 1 != 0 && shares(x)) {
            return true;
        }
        if !self.engine.transport_on() || self.cin_mode {
            return false;
        }
        let sr = self.sr.max(1);
        let tc = crate::tempo::TickCtx::new(self.tempo_cache.as_deref(), sr);
        self.arr.tracks.iter().enumerate().any(|(x, track)| {
            (self.engine.track_on(x) && shares(x))
                && track.lanes.iter().flat_map(|l| l.clips.iter()).any(|cl| {
                    let Some(Some(pat)) = self.midi_cache.get(cl.asset as usize) else {
                        return false;
                    };
                    let avail = tc.alen(pat, cl, sr);
                    if cl.pos >= p0 || cl.end(avail) <= p0 {
                        return false;
                    }
                    let span = cl.span(avail);
                    let base = cl.pos.saturating_sub(cl.cut);
                    pat.notes.iter().any(|n| {
                        if n.note != note || n.ch != ch {
                            return false;
                        }
                        let s0 = tc.at(pat, cl, n.start, sr);
                        if s0 < cl.cut || s0 - cl.cut >= span {
                            return false;
                        }
                        let on = base + s0;
                        on < p0 && on + tc.len_of(pat, cl, n.start, n.len, sr).max(1) > p0
                    })
                })
        })
    }

    /// v1520: stage the queued live-audition releases into this block's rows.
    fn stage_aud_releases(&mut self) {
        let mut q = std::mem::take(&mut self.aud_release);
        for &(t, ev) in q.iter() {
            let (_, kind, ch, _, _) = ev;
            // A replacement voice that opens with its own wheel value wins.
            if kind == 5
                && self.aud.iter().any(|(r, cur)| {
                    *cur == 0
                        && r.track == t
                        && r.ev.iter().take_while(|e| e.0 == 0).any(|e| e.1 == 5 && e.2 == ch)
                })
            {
                continue;
            }
            if self.aud_block[t].len() < 1024 {
                self.aud_block[t].push(ev);
                self.aud_mask |= 1u128 << t;
                self.aud_tail |= 1u128 << t;
            }
        }
        q.clear();
        self.aud_release = q;
    }

    /// Render every MIDI pattern clip sounding this block AND the live
    /// keyboard feed through each track's synth into `midi_scratch[t]`
    /// (mono). Notes are triggered by the pattern; a note whose head was
    /// trimmed away (`cut`) stays silent,
    /// one already ringing keeps ringing inside the synth until its off
    /// event — contiguous blocks make that seamless, and a transport seek
    /// `all_off`s everything. A track whose schedule is still ringing (or
    /// whose tail has not decayed yet) keeps ADVANCING its synth even on
    /// event-free blocks: the sound lives inside the instrument, and
    /// pausing the synth between events turned every sustained note into a
    /// one-block blip. v32: tracks named by a staged live message also
    /// receive what the player is physically sending this block (v1313:
    /// every selected + MIDI-rec armed track; bound messages were already
    /// filtered) — the
    /// live feed works with the transport STOPPED, which is exactly when
    /// auditioning a patch happens. Returns whether any track produced
    /// sound.
    fn render_midi_block(&mut self, p0: u64, block_n: usize, live_on: bool) -> bool {
        // Clear last block's scratch first (only rows that actually sounded).
        for (t, live) in self.midi_live.iter_mut().enumerate() {
            if *live {
                self.midi_scratch[t].iter_mut().for_each(|x| *x = 0.0);
                *live = false;
            }
        }
        // v32: live gate flipped off while keys were counted: those voices
        // must die NOW — a disabled feed never leaves a synth ringing.
        if !live_on && self.live_notes.iter().any(|x| *x != 0) {
            for (t, h) in self
                .synths_cache
                .iter()
                .enumerate()
                .filter_map(|(t, h)| h.as_ref().map(|h| (t, h)))
            {
                if self.live_notes[t] != 0 {
                    h.all_off();
                    self.edo_res[t].clear_voices();
                }
            }
            if self.live_notes.iter().enumerate().any(|(t, n)| {
                *n != 0
                    && self
                        .synths_cache
                        .get(t)
                        .map(|s| s.is_none())
                        .unwrap_or(true)
            }) {
                if let Some(d) = &self.dflt_synth {
                    d.all_off();
                    self.edo_res.iter_mut().for_each(EdoRes::clear_voices);
                }
            }
            self.live_notes = [0i32; MAX_LOOPS];
            // v33: a disabled feed never delivers stale carried messages
            // either — whatever was staged belongs to the OFF gate.
            self.live_ev.clear();
        }
        let note_dest: [u8; MAX_LOOPS] =
            core::array::from_fn(|t| self.engine.note_dest[t].load(Ordering::Relaxed));
        // (v1670: a routed sequencer plays with no asset loaded at all.)
        let pattern_run = self.engine.transport_on()
            && !self.cin_mode
            && (!self.midi_cache.is_empty() || note_dest.iter().any(|d| *d != note_route::NONE))
            && block_n != 0;
        // v1520: a ringing audition is not the stopped transport's to cut.
        // On the stop edge itself everything is swept as before.
        let was_running = std::mem::replace(&mut self.pat_ran, pattern_run);
        let keep = if was_running { 0 } else { self.aud_tail | self.note_routes.tail };
        // v1670: the source plugin may stop without sending its note-offs.
        self.note_routes.release_all |= was_running && !pattern_run;
        if !pattern_run {
            // Transport stopped (or the pattern table went away) while
            // pattern voices were sounding: silence them once so nothing
            // leaks into the next run, and drop all pattern sustain
            // bookkeeping. v32: a track HOLDING a live key keeps its
            // voices — the keyboard is not the transport, a held key rings
            // through a stopped transport until its key-up arrives.
            let kept = |t: usize| (keep >> t) & 1 != 0;
            if was_running || (0..MAX_LOOPS)
                .any(|t| !kept(t) && (self.midi_sustain[t] || self.midi_ring_to[t] != 0))
            {
                for (t, h) in self
                    .synths_cache
                    .iter()
                    .enumerate()
                    .filter_map(|(t, h)| h.as_ref().map(|h| (t, h)))
                {
                    // v38: a ringing AUDITION note is not the transport's
                    // to kill — the voice owns its note-offs.
                    // v1520: strips can share one instance; a ringing
                    // audition on any of them spares it.
                    let ringing = (0..MAX_LOOPS).any(|x| {
                        kept(x) && self.synths_cache[x].as_ref().is_some_and(|o| Arc::ptr_eq(o, h))
                    });
                    if self.live_notes[t].max(0) == 0 && self.aud_held[t] <= 0 && !ringing {
                        h.all_off();
                        self.edo_res[t].clear_voices();
                    }
                }
                if let Some(d) = &self.dflt_synth {
                    let held_on_default = self.live_notes.iter().enumerate().any(|(t, n)| {
                        (*n > 0 || self.aud_held[t] > 0 || kept(t))
                            && self
                                .synths_cache
                                .get(t)
                                .map(|s| s.is_none())
                                .unwrap_or(true)
                    });
                    if !held_on_default {
                        d.all_off();
                        self.edo_res.iter_mut().for_each(EdoRes::clear_voices);
                    }
                }
                // Lane copies own separate plugin note queues. Spare lane 0
                // when it is playing the keyboard or an audition, as above.
                for (t, row) in self.poly_cache.iter().enumerate() {
                    if !self.engine.poly_on(t) {
                        continue;
                    }
                    for (ci, copy) in row.iter().enumerate() {
                        if ci == 0 && (self.live_notes[t] > 0 || self.aud_held[t] > 0 || kept(t)) {
                            continue;
                        }
                        if let Some(h) = copy {
                            h.all_off();
                            self.edo_res[t].clear_voices();
                        }
                    }
                }
            }
            for t in (0..MAX_LOOPS).filter(|t| !kept(*t)) {
                self.midi_sustain[t] = false;
                self.midi_quiet[t] = 0;
                self.midi_ring_to[t] = 0;
            }
        }
        let live_any =
            live_on && (!self.live_ev.is_empty() || self.live_notes.iter().any(|x| *x > 0));
        // v38 R1: an audition voice in flight (or a held audition note)
        // opens the render path exactly like a physically held key. v46:
        // headless-copy rows and the default pseudo-slot drive it the same
        // way (their quiet tails keep the block alive until they decay).
        let aud_any = !self.aud.is_empty()
            || self.aud_held.iter().any(|h| *h > 0)
            || self.aud_iheld.iter().any(|h| *h > 0)
            || self.aud_isus.iter().any(|s| *s)
            || self.aud_pv_held > 0
            || self.aud_pv_sus
            || !self.aud_pblock.is_empty()
            // v250: a voice retiring THIS block staged its final events
            // (typically the note-off) into the rows, then drained the
            // pool — every other signal above already reads FALSE. A
            // mask bit means rows were staged this very block: gating
            // the pass then would silently swallow the events the
            // staging loop just queued (the v100/v106 ghost-note-off).
            || self.aud_mask != 0
            || self.aud_tail != 0
            || self.note_routes.tail != 0;
        // The PV row only means "audio this block" for blocks that
        // actually reach a render pass.
        self.aud_pv_any = false;
        // v33: with a plugin synth bound to any live track the render path
        // stays OPEN even fully idle: plugins run every block ("constantly
        // listening for all inputs") — their meters, mod/LFO displays and
        // pedal state only advance while process() runs, and a VST2
        // instrument GUI edits the LIVE instance, so a skipped block is a
        // frozen knob. Script synths are exempt: pausing them is free and
        // their sliders are host-side.
        let vst_open = (0..MAX_LOOPS).any(|t| {
            (self.engine.track_on(t)
                || (((self.aud_mask | self.aud_tail) >> t) & 1) != 0
                || self.aud_held[t] > 0)
                && (slot_is_vst(
                    self.synths_cache.get(t).and_then(|o| o.as_ref()),
                    self.dflt_synth.as_ref(),
                )
                    // v46: a poly track's live instance may be silent while
                    // its copies (which can be plugins) run every block.
                    || (self.engine.poly_on(t)
                        && self.poly_cache.get(t).is_some_and(|row| {
                            row.iter().any(|c| {
                                matches!(c.as_deref(), Some(SynthHandle::Vst(_)))
                            })
                        })))
        });
        if render_gate_blocked(block_n, pattern_run, live_any || aud_any, vst_open) {
            return false;
        }
        let sr = self.sr.max(1);
        let span_end = p0 + block_n as u64;
        let htp = self.host_tp_instr;
        let arr = self.arr.clone();
        let dflt = self.dflt_synth.clone();
        let engine = &self.engine;
        let mut any = false;
        let Proc {
            midi_ev,
            mono,
            midi_scratch,
            edo_res,
            aud_i_res,
            aud_p_res,
            midi_live,
            midi_ring_to,
            midi_sustain,
            midi_quiet,
            synth_p,
            synth_pg,
            synths_cache,
            midi_cache,
            tempo_cache,
            curve_regions,
            sil,
            evq,
            mono2,
            poly_pg,
            poly_cache,
            own,
            owner,
            live_ev,
            live_notes,
            aud_mask,
            aud_held,
            aud_tail,
            aud_block,
            aud_iblock,
            aud_iinst,
            aud_iheld,
            aud_isus,
            aud_iquiet,
            aud_pblock,
            aud_pv_inst,
            aud_pv_held,
            aud_pv_sus,
            aud_pv_quiet,
            aud_pv_row,
            aud_pv_any,
            note_routes,
            ..
        } = self;
        // v33: pass 0 — shared-handle ownership for this cycle. Tracks
        // rendering through the SAME synth instance (unbound tracks on a
        // shared default synth, or one plugin bound to several strips)
        // must not each push the live feed and each sum the plugin's one
        // output: the doubling choked voice-stealing synths (held notes
        // and pedal sustains died under dense chords) and phase-doubled
        // the mix. First sounding track owns the instance; only owners
        // stage (own + sharers' events, deduplicated) and render.
        own.clear();
        owner.fill(0xFF);
        for (t, owner_slot) in owner.iter_mut().enumerate() {
            // v46: a POLY track never feeds its live instance (its copies
            // render below), so it must not join the shared-handle
            // ownership math — otherwise it would claim the shared
            // default piano as "owner" and stage nothing into it.
            // v1520: except to play a hosted-plugin preview, which goes
            // to the live instance (only it holds the loaded preset).
            if engine.poly_on(t) && matches!(poly_cache.get(t), Some(row) if !row.is_empty()) {
                let previewing = (((*aud_mask | *aud_tail) >> t) & 1) != 0 || aud_held[t] > 0;
                // (A lane-0 copy that failed to spawn already falls back to
                // the live instance in the poly pass.)
                if !previewing
                    || poly_cache[t].first().is_none_or(Option::is_none)
                    || !slot_is_vst(synths_cache[t].as_ref(), dflt.as_ref())
                {
                    continue;
                }
            }
            // v38 R1: an audition target renders even with its play flag
            // OFF — auditioning must answer on ANY track, that is the
            // whole point ("place a note, hear the instrument").
            if !engine.track_on(t)
                && ((((*aud_mask | *aud_tail) >> t) & 1) == 0 && aud_held[t] <= 0)
            {
                continue;
            }
            let Some(h) = synths_cache
                .get(t)
                .cloned()
                .flatten()
                .or_else(|| dflt.clone())
            else {
                continue;
            };
            let ptr = Arc::as_ptr(&h) as usize;
            *owner_slot = match own.iter().position(|(p, _)| *p == ptr) {
                Some(i) => own[i].1 as u8,
                None => {
                    own.push((ptr, t));
                    t as u8
                }
            };
        }
        // v95 (sc-3) phase B: MUTED sidechain sources join rendering so a
        // muted sender's patterns/keys still produce their KEY (the tap
        // reads midi_scratch regardless of audibility). Only DEDICATED
        // instances qualify: staging a muted track's events into a SHARED
        // instance's merged stream would leak its notes through the
        // audible owner's row into the mix (v33 ownership cannot separate
        // them). Shared-synth muted senders: docs/SIDECHAIN.md.
        let sc_src = engine.sc_src_mask();
        if sc_src != 0 {
            for (t, owner_slot) in owner.iter_mut().enumerate() {
                if *owner_slot != 0xFF || (sc_src >> t) & 1 == 0 {
                    continue; // already participating / not a sender
                }
                if engine.poly_on(t)
                    && matches!(poly_cache.get(t), Some(row) if !row.is_empty())
                {
                    continue; // poly rows render their own copies
                }
                let Some(h) = synths_cache
                    .get(t)
                    .cloned()
                    .flatten()
                    .or_else(|| dflt.clone())
                else {
                    continue;
                };
                let ptr = Arc::as_ptr(&h) as usize;
                if own.iter().any(|(p, _)| *p == ptr) {
                    continue; // instance already owned by an audible track
                }
                own.push((ptr, t));
                *owner_slot = t as u8;
            }
        }
        // v1670: settle which plugins feed which instruments this block, and
        // release whatever a route that ended still holds.
        let live_inst = |t: usize| synths_cache[t].as_ref().or(dflt.as_ref());
        let poly_row = |t: usize| {
            poly_cache.get(t).filter(|row| engine.poly_on(t) && !row.is_empty())
        };
        let id = |h: &Arc<SynthHandle>| Arc::as_ptr(h) as usize;
        let want: [Option<note_route::Want>; MAX_LOOPS] = core::array::from_fn(|t| {
            // A poly strip's copies would each send the same notes.
            if note_dest[t] == note_route::NONE || !engine.track_on(t) || poly_row(t).is_some() {
                return None;
            }
            let h = live_inst(t)?;
            let SynthHandle::Vst(e) = &**h else { return None };
            if !e.emits_notes() || e.is_dead() {
                return None;
            }
            if note_routes.release_all {
                e.drop_notes();
            }
            Some(note_route::Want { dst: note_dest[t], inst: id(h) })
        });
        note_routes.begin(
            &want,
            owner,
            |d| {
                if let Some(row) = poly_row(d) {
                    let h = row[0].as_ref().or_else(|| live_inst(d))?;
                    return Some(note_route::Target { inst: id(h), owner: note_route::NONE });
                }
                let h = live_inst(d).filter(|_| owner[d] != note_route::NONE)?;
                Some(note_route::Target { inst: id(h), owner: owner[d] })
            },
            |d, inst| {
                // Not rendering (muted, unbound): it rests when it returns.
                let copies = poly_cache.get(d).into_iter().flatten().flatten();
                for h in synths_cache.iter().flatten().chain(dflt.as_ref()).chain(copies) {
                    if id(h) == inst {
                        h.all_off();
                        break;
                    }
                }
                edo_res[d].clear_voices();
            },
        );
        for k in 0..MAX_LOOPS {
            let t = note_routes.order[k] as usize;
            if owner[t] != t as u8 {
                continue; // sharer or no synth: the owner renders
            }
            let handle = match synths_cache
                .get(t)
                .cloned()
                .flatten()
                .or_else(|| dflt.clone())
            {
                Some(i) => i,
                None => continue, // no synth loaded at all: silence
            };
            midi_ev.clear();
            // Ring horizon: the latest sample this instance must keep the
            // synth advancing to (updated from every staged note-off).
            let mut ring = midi_ring_to[t];
            // v33: the owner stages EVERY sharer's events. Pattern
            // staging runs only while the transport table is live (v32:
            // the live feed runs regardless of transport) — and exactly
            // once per instance.
            for t2 in (0..MAX_LOOPS).filter(|x| owner[*x] == t as u8) {
                // A poly sharer brings only its preview. A switched-off
                // track is here for its preview, not its clips.
                let poly2 = engine.poly_on(t2)
                    && matches!(poly_cache.get(t2), Some(row) if !row.is_empty());
                let clips = pattern_run
                    && !poly2
                    && (engine.track_on(t2) || (sc_src >> t2) & 1 != 0);
                stage_track_events(
                    t2,
                    &arr,
                    midi_cache,
                    curve_regions,
                    live_ev,
                    live_on && !poly2,
                    clips,
                    p0,
                    span_end,
                    block_n,
                    sr,
                    crate::tempo::TickCtx::new(tempo_cache.as_deref(), sr),
                    midi_ev,
                    &mut ring,
                    None,
                );
                // v38 R1: this track's due audition events ride the SAME
                // merged per-instance stream (the sort/dedup below places
                // them at their exact offsets).
                if !aud_block[t2].is_empty() {
                    midi_ev.extend_from_slice(&aud_block[t2]);
                }
                if !poly2 {
                    note_routes.stage(t2, midi_ev);
                }
            }
            // (offset, kind) ordering puts offs (kind 0) before ons (kind
            // 3) at the same sample, so a retrigger never kills its own
            // note. v33 `dedup` collapses EXACT duplicates (same offset,
            // kind, ch, data — the signature of the live feed staged via
            // two sharing tracks); distinct events (two patterns' notes)
            // always survive.
            midi_ev.sort_unstable();
            midi_ev.dedup();
            let has_ev = !midi_ev.is_empty();
            // Render this block when it carries staged events OR when the
            // track is still sustaining (a scheduled note rings past this
            // block, or the synth's tail has not decayed yet). Pausing the
            // instrument on event-free blocks is what made every note a
            // one-block blip — the sound between events lives INSIDE the
            // synth (script voices / the plugin's own ring). A physically
            // held live key counts as sustaining too (v32) — on ANY track
            // sharing this instance.
            let routed =
                (0..MAX_LOOPS).any(|x| owner[x] == t as u8 && (note_routes.down >> x) & 1 != 0);
            let holding = routed || (live_on
                && (0..MAX_LOOPS).any(|x| owner[x] == t as u8 && live_notes[x] > 0))
                // v38 R1: a held AUDITION note keeps the instance
                // advancing exactly like a physically held key.
                || (0..MAX_LOOPS).any(|x| owner[x] == t as u8 && aud_held[x] > 0);
            // v33: PLUGIN instruments run EVERY block ("plugins should be
            // constantly listening for all inputs"): a plugin's own GUI
            // state, meters and modulation sources advance only while
            // process() runs, so an idle-skipped plugin looked frozen and
            // mod/pedal state lagged until the next note. Script synths
            // keep the quiet-tail gate — their sliders are host-side and
            // pausing them is free.
            let always = matches!(handle.as_ref(), SynthHandle::Vst(_));
            if !has_ev && !midi_sustain[t] && !holding && !always {
                continue;
            }
            let row = &mut midi_scratch[t];
            if row.len() < block_n {
                row.clear();
                row.resize(block_n, 0.0);
            }
            match handle.as_ref() {
                SynthHandle::Script(inst) => {
                    // Sliders: only refetch when the GUI actually moved one.
                    let gen = inst.param_gen();
                    if gen != synth_pg[t] {
                        inst.read_params(synth_p);
                        synth_pg[t] = gen;
                    }
                    // Prime the instrument with a zero-length block before
                    // delivering any event. A sampler syncs its asset buffer
                    // (and root param) inside process(), so a note staged at
                    // sample 0 delivered FIRST would find an empty buffer
                    // and vanish — the sampler "needs a synth re-selection
                    // to work" bug. One call, no audio, exact params.
                    render_script_arm(inst, midi_ev, synth_p, has_ev, mono, block_n, row);
                }
                SynthHandle::Vst(e) => {
                    // v33: ONE block call carrying every event at its
                    // exact sample position (was: process() split at each
                    // event boundary, all deltas 0 — fast retriggers and
                    // dense chords arrived smeared to internal-block
                    // starts). Silence drives generation; the plugin's
                    // ring and tail stay live.
                    sil.clear();
                    sil.resize(block_n, 0.0);
                    evq.clear();
                    for &(_off, kind, ch, d1, d2) in midi_ev.iter() {
                        stage_edo(evq, (_off).min(block_n), kind, ch, d1, d2, &mut edo_res[t], e.tune_mode());
                    }
                    e.set_transport(&htp);
                    e.process_with_midi(&sil[..block_n], &mut row[..block_n], evq);
                    note_routes.forward(t, owner, &handle, block_n);
                }
            }
            // Always-running plugins may GENERATE without events (drones,
            // arpeggiators): open the mix slot on audible output only, so
            // silent idling costs the sample loop nothing.
            let sounding = !always
                || has_ev
                || midi_sustain[t]
                || holding
                || row[..block_n].iter().fold(0.0f32, |m, x| m.max(x.abs())) >= MIDI_SILENCE_FLOOR;
            if sounding {
                midi_live[t] = true;
                any = true;
            }
            // Sustain bookkeeping. Keep advancing while the schedule rings
            // past this block; once nothing is scheduled, stop only after a
            // few near-silent rendered blocks, so the instrument's release
            // tail plays out fully but a dead track costs no CPU. (For
            // always-running plugins these flags only steer the mix-slot
            // decision above — rendering never stops.)
            midi_ring_to[t] = ring;
            if has_ev {
                midi_sustain[t] = true;
                midi_quiet[t] = 0;
            }
            // Quiet-tail decay runs only once nothing is held physically:
            // a key-down must never time out mid-press (v32). v38: a held
            // audition note counts the same way.
            // (A poly strip's tail is counted once, in the poly pass.)
            let poly = engine.poly_on(t) && poly_cache.get(t).is_some_and(|r| !r.is_empty());
            if !poly && !routed && ring <= span_end && live_notes[t].max(0) == 0 && aud_held[t] <= 0 {
                let peak = row[..block_n].iter().fold(0.0f32, |m, x| m.max(x.abs()));
                if peak < MIDI_SILENCE_FLOOR {
                    midi_quiet[t] = midi_quiet[t].saturating_add(1);
                    if midi_quiet[t] >= MIDI_QUIET_BLOCKS {
                        midi_sustain[t] = false;
                        midi_quiet[t] = 0;
                    }
                } else {
                    midi_quiet[t] = 0;
                }
            }
        }
        // =============== v46 POLY: one synth copy per child lane =========
        // A poly track bypasses the shared-instance map above entirely:
        // every child lane renders through its own headless copy of the
        // configured instrument, and the copies' mono outputs sum into
        // the track's scratch row — so the track's chain, gain, pan and
        // metering are untouched. Lanes past the copy row share copy 0
        // (the historic merged stream); the live keyboard feed and legacy
        // audition events land on copy 0. The live instance is never fed.
        for t in 0..MAX_LOOPS {
            if !engine.poly_on(t) {
                continue;
            }
            let Some(copies) = poly_cache.get(t).filter(|row| !row.is_empty()) else {
                continue;
            };
            // Keep script copies honest: the LIVE instance owns the
            // sliders, so push its param generation onto every copy
            // (cheap atomic pushes; VST copies resync from their own
            // host-visible mirrors at spawn and on rebinding).
            if let Some(live_h) = synths_cache
                .get(t)
                .cloned()
                .flatten()
                .or_else(|| dflt.clone())
            {
                if let SynthHandle::Script(live_i) = live_h.as_ref() {
                    let g = live_i.param_gen();
                    if g != poly_pg[t] {
                        let mut pv = [0.0f32; crate::synth::MAX_PARAMS];
                        live_i.read_params(&mut pv);
                        for c in copies.iter().flatten() {
                            if let SynthHandle::Script(ci) = c.as_ref() {
                                for (k, v) in pv.iter().enumerate() {
                                    ci.set_param(k, *v);
                                }
                            }
                        }
                        poly_pg[t] = g;
                    }
                }
            }
            let n_cp = copies.len().min(32);
            let n_lanes = arr.tracks[t].lanes.len();
            let routed = (note_routes.down >> t) & 1 != 0;
            let holding = routed || (live_on && live_notes[t] > 0) || aud_held[t] > 0;
            let always = copies
                .iter()
                .any(|c| matches!(c.as_deref(), Some(SynthHandle::Vst(_))));
            let mut ring = 0u64;
            let mut has_ev = false;
            let row = &mut midi_scratch[t];
            if row.len() < block_n {
                row.clear();
                row.resize(block_n, 0.0);
            }
            for (ci, copy) in copies.iter().take(n_cp).enumerate() {
                midi_ev.clear();
                let mut cring = 0u64;
                if pattern_run {
                    for li in 0..n_lanes {
                        let target = if li < n_cp { li } else { 0 };
                        if target != ci {
                            continue;
                        }
                        stage_track_events(
                            t,
                            &arr,
                            midi_cache,
                            curve_regions,
                            &[],
                            false,
                            true,
                            p0,
                            span_end,
                            block_n,
                            sr,
                            crate::tempo::TickCtx::new(tempo_cache.as_deref(), sr),
                            midi_ev,
                            &mut cring,
                            Some(li),
                        );
                    }
                }
                if ci == 0 {
                    if live_on {
                        stage_track_events(
                            t, &arr, midi_cache, curve_regions, live_ev, true, false, p0,
                            span_end, block_n, sr,
                            crate::tempo::TickCtx::new(tempo_cache.as_deref(), sr),
                            midi_ev, &mut cring, None,
                        );
                    }
                    // v1520: a preview the main pass owns is not repeated here.
                    if owner[t] == 0xFF && !aud_block[t].is_empty() {
                        midi_ev.extend_from_slice(&aud_block[t]);
                    }
                    note_routes.stage(t, midi_ev);
                }
                let cp_ev = !midi_ev.is_empty();
                has_ev |= cp_ev;
                ring = ring.max(cring);
                if !cp_ev && !always && !midi_sustain[t] && !holding {
                    continue;
                }
                let handle = match copy.clone().or_else(|| {
                    // Only copy 0 may fall back to the live handle (a
                    // spawn failure keeps the lane audible as a merged
                    // stream); a SECOND copy rendering through the live
                    // instance would stage its events twice.
                    if ci == 0 {
                        synths_cache
                            .get(t)
                            .cloned()
                            .flatten()
                            .or_else(|| dflt.clone())
                    } else {
                        None
                    }
                }) {
                    Some(h) => h,
                    None => continue,
                };
                midi_ev.sort_unstable();
                midi_ev.dedup();
                match handle.as_ref() {
                    SynthHandle::Script(inst) => {
                        let gen = inst.param_gen();
                        if gen != synth_pg[t] {
                            inst.read_params(synth_p);
                            synth_pg[t] = gen;
                        }
                        render_script_arm(inst, midi_ev, synth_p, cp_ev, mono, block_n, row);
                    }
                    SynthHandle::Vst(e) => {
                        sil.clear();
                        sil.resize(block_n, 0.0);
                        mono2.clear();
                        mono2.resize(block_n, 0.0);
                        evq.clear();
                        for &(_off, kind, ch, d1, d2) in midi_ev.iter() {
                            stage_edo(
                                evq,
                                (_off).min(block_n),
                                kind,
                                ch,
                                d1,
                                d2,
                                &mut edo_res[t],
                                e.tune_mode(),
                            );
                        }
                        e.set_transport(&htp);
                        e.process_with_midi(&sil[..block_n], &mut mono2[..block_n], evq);
                        for (r, m) in row[..block_n].iter_mut().zip(mono2[..block_n].iter()) {
                            *r += *m;
                        }
                    }
                }
            }
            // v1530: a poly track's copies carry the notes, but the plugin
            // window belongs to the live instance: keep it sounding.
            // Once per block: a preview (v1520) or another strip sharing the
            // instance may have rendered it already.
            let live = synths_cache.get(t).and_then(|s| s.as_ref());
            let ptr = live.map_or(0, |h| Arc::as_ptr(h) as usize);
            if let Some(SynthHandle::Vst(e)) = live.map(|h| h.as_ref()) {
                if e.editor_open()
                    && copies.first().is_some_and(|c| c.is_some())
                    && own.iter().all(|(p, _)| *p != ptr)
                {
                    own.push((ptr, t));
                    sil.clear();
                    sil.resize(block_n, 0.0);
                    mono2.clear();
                    mono2.resize(block_n, 0.0);
                    e.set_transport(&htp);
                    e.process_with_midi(&sil[..block_n], &mut mono2[..block_n], &[]);
                    for (r, m) in row[..block_n].iter_mut().zip(mono2[..block_n].iter()) {
                        *r += *m;
                    }
                }
            }
            let peak = row[..block_n].iter().fold(0.0f32, |m, x| m.max(x.abs()));
            if has_ev || midi_sustain[t] || holding || peak >= MIDI_SILENCE_FLOOR {
                midi_live[t] = true;
                any = true;
            }
            midi_ring_to[t] = ring;
            if has_ev {
                midi_sustain[t] = true;
                midi_quiet[t] = 0;
            }
            if !routed && ring <= span_end && live_notes[t].max(0) == 0 && aud_held[t] <= 0 {
                if peak < MIDI_SILENCE_FLOOR {
                    midi_quiet[t] = midi_quiet[t].saturating_add(1);
                    if midi_quiet[t] >= MIDI_QUIET_BLOCKS {
                        midi_sustain[t] = false;
                        midi_quiet[t] = 0;
                    }
                } else {
                    midi_quiet[t] = 0;
                }
            }
        }
        // v1670: a routed tail ends with the receiving instrument's sustain.
        for t in 0..MAX_LOOPS {
            let shared = midi_sustain.get(owner[t] as usize) == Some(&true);
            if (note_routes.down >> t) & 1 == 0 && !midi_sustain[t] && !shared {
                note_routes.tail &= !(1u128 << t);
            }
        }
        // =============== v46 headless audition copies =====================
        // Voices carrying their own synth copy render HERE, never in the
        // owner map above: the copy is fed nothing but that row's events,
        // so an audition can never touch the instance the clips and the
        // live keyboard play. Its mono output sums into the track's scratch
        // row afterwards, so it still rides that track's chain/gain/pan.
        for t in 0..MAX_LOOPS {
            let has_ev = !aud_iblock[t].is_empty();
            let held = aud_iheld[t];
            if !has_ev && held <= 0 && !aud_isus[t] {
                aud_iinst[t] = None; // row finished: release the copy
                continue;
            }
            let Some(handle) = aud_iinst[t].clone() else {
                aud_iinst[t] = None;
                continue;
            };
            let mut ev = std::mem::take(&mut aud_iblock[t]);
            ev.sort_unstable();
            let row = &mut midi_scratch[t];
            if row.len() < block_n {
                row.clear();
                row.resize(block_n, 0.0);
            }
            mono.clear();
            mono.resize(block_n, 0.0);
            match handle.as_ref() {
                SynthHandle::Script(inst) => {
                    inst.read_params(synth_p);
                    // Prime like the live pass (sampler asset sync).
                    prime_drive_script(inst, &ev, synth_p, has_ev, &mut mono[..block_n]);
                }
                SynthHandle::Vst(e) => {
                    sil.clear();
                    sil.resize(block_n, 0.0);
                    evq.clear();
                    for &(off, kind, ch, d1, d2) in ev.iter() {
                        stage_edo(evq, off.min(block_n), kind, ch, d1, d2, &mut aud_i_res[t], e.tune_mode());
                    }
                    e.set_transport(&htp);
                    e.process_with_midi(&sil[..block_n], &mut mono[..block_n], evq);
                }
            }
            let mut peak = 0.0f32;
            for (r, m) in row[..block_n].iter_mut().zip(mono[..block_n].iter()) {
                *r += *m;
                let a = m.abs();
                if a > peak {
                    peak = a;
                }
            }
            if peak >= MIDI_SILENCE_FLOOR {
                midi_live[t] = true;
                any = true;
            }
            // Copy-row sustain: keep advancing while its own notes are
            // held, and decay out with the same quiet-tail rule the live
            // pass uses (piano damper time, no infinite spin-up).
            if has_ev {
                aud_isus[t] = true;
                aud_iquiet[t] = 0;
            }
            if held <= 0 && !has_ev {
                if peak >= MIDI_SILENCE_FLOOR {
                    aud_iquiet[t] = 0;
                } else {
                    aud_iquiet[t] = aud_iquiet[t].saturating_add(1);
                    if aud_iquiet[t] >= MIDI_QUIET_BLOCKS {
                        aud_isus[t] = false;
                        aud_iquiet[t] = 0;
                        aud_iinst[t] = None;
                    }
                }
            }
        }
        // v46: the DEFAULT (no-track) audition pseudo-slot. Same private-
        // copy rendering, but the mono row mixes dead-centre into the
        // master in the sample loop (like an asset preview) — no track bus,
        // no mixer, no synth of any kind is involved.
        {
            let has_ev = !aud_pblock.is_empty();
            let live_pv = has_ev || *aud_pv_held > 0 || *aud_pv_sus;
            *aud_pv_any = false;
            if live_pv {
                if let Some(handle) = aud_pv_inst.clone() {
                    let mut ev = std::mem::take(aud_pblock);
                    ev.sort_unstable();
                    aud_pv_row.clear();
                    aud_pv_row.resize(block_n, 0.0);
                    match handle.as_ref() {
                        SynthHandle::Script(inst) => {
                            inst.read_params(synth_p);
                            prime_drive_script(inst, &ev, synth_p, has_ev, &mut aud_pv_row[..block_n]);
                        }
                        SynthHandle::Vst(e) => {
                            sil.clear();
                            sil.resize(block_n, 0.0);
                            evq.clear();
                            for &(off, kind, ch, d1, d2) in ev.iter() {
                                stage_edo(
                                    evq,
                                    off.min(block_n),
                                    kind,
                                    ch,
                                    d1,
                                    d2,
                                    &mut *aud_p_res,
                                    e.tune_mode(),
                                );
                            }
                            e.set_transport(&htp);
                            e.process_with_midi(&sil[..block_n], &mut aud_pv_row[..block_n], evq);
                        }
                    }
                    let peak = aud_pv_row[..block_n]
                        .iter()
                        .fold(0.0f32, |m, x| m.max(x.abs()));
                    *aud_pv_any = true;
                    if has_ev {
                        *aud_pv_sus = true;
                        *aud_pv_quiet = 0;
                    }
                    if *aud_pv_held <= 0 && !has_ev {
                        if peak >= MIDI_SILENCE_FLOOR {
                            *aud_pv_quiet = 0;
                        } else {
                            *aud_pv_quiet = aud_pv_quiet.saturating_add(1);
                            if *aud_pv_quiet >= MIDI_QUIET_BLOCKS {
                                *aud_pv_sus = false;
                                *aud_pv_quiet = 0;
                            }
                        }
                    }
                }
            }
        }
        // v33: the live feed is CONSUMED here — an early return above
        // (idle gate, zero-length block) leaves it staged, and
        // `Proc::process` carries it into the next cycle instead of
        // dropping the player's notes.
        live_ev.clear();
        any
    }
}

/// One staged audition row while a block renders:
/// `(sample offset in block, status kind, channel, data1, data2)` — the
/// exact shape `render_midi_block` consumes from `aud_block` (usize
/// offset, not the u64 voice-queue offset of `MidiEv`).
type AudRow = (usize, u8, u8, u8, u8);

/// v229 (OPT-R2): swap-guard law for the pre-built xf pair table — an
/// RT-inline predicate extracted twin-testable (`Proc` cannot be built
/// in unit tests): adopt table gen `tg` only when it is NEW to us AND
/// our arr/assets snapshots are exactly the engine's current ones.
/// Blocks where the snapshots lag a publish skip the swap (retry next
/// block), so the v219 law — the pair table always equals
/// f(arr snapshot, assets snapshot) — holds for EVERY processed block.
#[inline]
fn xf_table_swap_ok(
    tg: u64,
    tg_cache: u64,
    arr_gen: u64,
    arr_cache: u64,
    assets_gen: u64,
    assets_cache: u64,
) -> bool {
    tg != tg_cache && arr_gen == arr_cache && assets_gen == assets_cache
}

/// Realtime process handler. No allocation, no locks, no I/O: the slot pool
/// is fixed at startup and its raw port pointers are cached here; per-cycle
/// work is a handful of atomic loads plus one pass over the arrangement's
/// clips to build this block's entry list. The global transport advances the
/// playhead (or follows seeks), clips are summed where the playhead crosses
/// them, and takes capture raw input inline while armed.
struct Proc {
    /// WINDOWS-PORT W4: scratch the JACK shim materializes this cycle's MIDI
    /// events into (borrowed `RawMidi` → owned) before handing off to the
    /// backend-neutral `process_block`. Kept on `Proc` so the outer buffer
    /// never reallocs block-to-block; the per-event `Vec<u8>` count equals the
    /// old inline `e.bytes.to_vec()` exactly. (Distinct from `midi_scratch`,
    /// the per-track synth sample buffer.)
    mask_in: Arc<AtomicU64>,
    mask_out_l: Arc<AtomicU64>,
    mask_out_r: Arc<AtomicU64>,
    tx: EvtTx,
    midi_drops: Arc<AtomicU64>,
    gain: Arc<AtomicU32>,
    peak: Arc<AtomicU32>,
    /// v39: master-out tap ring (post-master-gain stereo → GUI meter).
    meter: Arc<crate::meter::MeterRing>,
    /// v39: scratch buffer holding one block's interleaved tap pairs.
    tap_buf: Vec<f32>,
    engine: Arc<Engine>,
    // RT-local take-capture state (audio thread only).
    prev_rec: [u8; MAX_LOOPS],
    /// v42 "p": the transport ran at least once since the current preview
    /// take armed — only then does a stopped transport COMMIT the preview
    /// (a take armed while stopped must not instantly self-commit empty).
    pv_seen: bool,
    /// v42: loop-record pass hand-off: sample position at which track t
    /// resumes capture after a wrap-commit (u64::MAX = nothing pending).
    lr_restart: [u64; MAX_LOOPS],
    /// Tracks that hit LOOP_CAP while recording: suppresses the auto-stop
    /// state store from re-firing on every remaining sample of the block.
    /// Cleared on the track's next state edge.
    rec_full: u128,
    /// v172: a fan capture run is live this cycle (shared cursor advancing).
    dev_run: bool,
    /// v172: per-track bit of "armed as a fan take last cycle" — the
    /// edge detector for run start + per-take start offset.
    prev_fan: [bool; MAX_LOOPS],
    /// RT-local playhead (the engine atomic is the published copy).
    pos: u64,
    /// Last transport flag; the rising edge re-anchors the metronome
    /// (nothing else consumes an edge — v474 retired the transport
    /// auto-stop).
    prev_transport: bool,
    /// Metronome flag of the previous block (activation edge, below).
    prev_metro: bool,
    /// Engine sample rate (for metronome math).
    sr: u32,
    /// Metronome clock: the grid index (click number on the timeline) last
    /// emitted (-1 = nothing yet, so a transport start on a grid line clicks
    /// immediately), the absolute sample the current click started at
    /// (-1 = idle) and its tone (0 = downbeat, 1 = quarter, 2 = subdivision).
    metro_idx: i64,
    metro_start: i64,
    metro_tone: u8,
    /// Free-running metronome position (samples). While the transport runs
    /// the click ticks off the transport position; with the transport
    /// stopped the click must keep ticking WITHOUT moving the playhead, so
    /// it counts on this clock instead. Re-anchored to the playhead on
    /// seeks/activation, and synced to the playhead on every transport
    /// block, so switching states never bursts or jumps the beat.
    metro_clock: f64,
    /// Absolute sample counter (click envelope clock).
    sample_no: u64,
    /// v439 (count-in): lead-in samples still to play (0 = idle), its total,
    /// the grid it clicks on, the last click key emitted (-1 = none), the
    /// lead-in offset of the CURRENT sub-block's first sample, whether the
    /// core is running a lead-in sub-block (transport treated as OFF,
    /// recorders held, clicks forced on), the wrapper's own transport-edge
    /// memory, and the scratch the block-boundary MIDI split moves the
    /// post-downbeat events through (capacity seeded: no RT allocation).
    cin_left: u64,
    cin_total: u64,
    cin_lead: crate::tempo::metro::LeadIn,
    cin_key: i64,
    cin_off: u64,
    cin_mode: bool,
    cin_prev_on: bool,
    cin_midi: Vec<(u32, Vec<u8>)>,
    /// Cached effect-chain table; refreshed from the engine when fx_gen
    /// moves (rare, user-driven; the steady-state RT path allocates
    /// NOTHING — measured by `v560_rt_steady_state_alloc_free`).
    fx_cache: Arc<[TrackFx; MAX_LOOPS]>,
    fx_cache_gen: u64,
    /// v272 (card t_caf1b643): the master chain cache + its per-slot RT
    /// rows (seeded like the track rows), refreshed off the SAME fx_gen
    /// guard. `master_active` = the chain is non-empty: an empty master
    /// chain skips the output stage entirely, so the default project
    /// runs today's code path bit-exactly (§ 13.4).
    master_fx_cache: Arc<TrackFx>,
    master_fx_rt: Vec<FxRt>,
    master_active: bool,
    /// Tier-6 ABI v4: block-start transport snapshot (refreshed once per
    /// RT block after the automation pass — the automation tempo rides
    /// `metro_bpm`, so read it AFTER that pass baked the value in).
    sync: crate::fx::SyncInfoV1,
    /// v520 (card t_d2de8ad2): the same block snapshot as hosted plugins
    /// see it (VST2 getTime / VST3 ProcessContext / CLAP transport).
    host_tp: crate::vsthost::HostTransport,
    /// v520: the same transport for the INSTRUMENT pass, which runs before
    /// `refresh_sync` (so it is built from the block start with the tempo
    /// the engine holds then; automation tempo lands one block later).
    host_tp_instr: crate::vsthost::HostTransport,
    /// Bumped on every `sync` refresh; per-slot `sync_seen` lags it, so
    /// each scripted instance gets exactly one push per block, lazily.
    sync_gen: u64,
    /// Per-track, per-slot cached slider snapshots (+ the instance
    /// generation they were read at), refreshed per block on change.
    fx_rt: Vec<Vec<FxRt>>,
    /// Cached project snapshots; refreshed when either generation moves.
    arr: Arc<Arrangement>,
    arr_cache_gen: u64,
    assets: Arc<AssetTable>,
    assets_cache_gen: u64,
    /// Asset preview: cached audition buffer (refreshed on preview_gen),
    /// its RT read cursor, and whether one plays this block.
    preview: PreviewVoices,
    preview_cache_gen: u64,
    /// RT read cursors, (voice id, sample index), kept across generation
    /// bumps so surviving voices never restart when a new one joins.
    preview_curs: Vec<(u64, usize)>,
    preview_live: bool,
    /// v1279: this block's preview samples while `preview_output` is open.
    preview_tap: Vec<f32>,
    /// Reusable per-block clip window list (taken out of self during the
    /// block so the sample loop can call `&mut self` effect code freely).
    clip_buf: Vec<ClipEntry>,
    /// v219 (CLIP-XF): same-lane overlap pairs `(track, serial_a,
    /// serial_b, s, e)`. v229 (OPT-R2): the table arrives PRE-BUILT from
    /// `Engine::set_project` (manager thread) as an Arc — the RT refresh
    /// is a gen check + Arc clone, never the O(clips²) sweep the v219
    /// in-callback rebuild ran at clip drag rate. Serial keying = the
    /// `track_xf_serial_pairs` walk order, which `collect_clips` mirrors,
    /// so entries resolve their ramps with no side channel. Empty (the
    /// common case) ⇒ the sample loop never touches the crossfade path.
    xf_table: Arc<[crate::arrange::XfPair]>,
    xf_table_gen: u64,
    /// v219: per-track curve snapshot (gen swap, v46 discipline). RT only
    /// reads it after the swap; weights() is allocation-free.
    xf_cfg: Arc<Vec<ClipXfCfg>>,
    xf_cfg_gen: u64,
    // ---- MIDI playback ------------------------------------------------------
    synths_cache: Arc<[Option<Arc<SynthHandle>>; MAX_LOOPS]>,
    synths_cache_gen: u64,
    dflt_synth: Option<Arc<SynthHandle>>,
    /// Per-block pre-master mix. Tracks whose chain hosts a plugin cannot
    /// use the per-sample path (a chain runs block-wise), so the block mix
    /// lands here and the port writes move to a post-loop pass — for every
    /// block, uniform path.
    mix_l: Vec<f32>,
    mix_r: Vec<f32>,
    /// Held-back track sums (tracks with a plugin in the chain) and monitor
    /// tap; plus the VST scratch buffer for block-wise chain passes.
    trk_bufs: Vec<Vec<f32>>,
    /// Tier-3: right halves of the held-back track sums (and the monitor
    /// tap). Only sized for tracks whose chain ran on this block; mono
    /// chains fill it identically to the left, stereo slots split it.
    trk_bufs2: Vec<Vec<f32>>,
    /// v32 R5: sidechain bus. `sc_apply[t]` is what track `t`'s scripted
    /// effects read THIS block (the previous block's source sum — one
    /// block of detection latency, see docs/SIDECHAIN.md); `sc_build[t]`
    /// accumulates this block's taps for the next one. `sc_active[t]`
    /// precomputes "mask != 0" so the sample loop stays branch-cheap.
    sc_apply: Vec<Vec<f32>>,
    sc_build: Vec<Vec<f32>>,
    /// v117: per-block edge tables — materialized (source, target) pairs,
    /// per-edge receive level and the block-constant tap scale. Taken out
    /// and given back like sc_apply/mix_l; grown ONCE to the structural
    /// bound MAX_SC_EDGES at the first appended edge (steady state: zero
    /// RT allocation; unrouted projects: zero cost — never grown). The
    /// pre-v117 [u8; 256] stack tables silently truncated past 256.
    sc_e_src: Vec<u8>,
    sc_e_tgt: Vec<u8>,
    sc_e_gain: Vec<f32>,
    sc_e_scale: Vec<f32>,
    sc_active: [bool; MAX_LOOPS],
    /// v189 (MIX-SC-1): per-slot (per-consumer) SC rows. `sc_sr_apply[t][k]`
    /// is this block's sidechain row for slot `k` of track `t` — only for
    /// slots with `sc_srcs != 0`; every other row stays EMPTY (consumers
    /// read the empty row as silence, never as a fallback to the track
    /// row — that choice reads the slot mask itself). `sc_sr_build[t][k]`
    /// accumulates the current block: same one-cycle feed-forward swap as
    /// sc_apply/sc_build (docs/SIDECHAIN.md). Slot edges live in parallel
    /// grow-once tables (source, target track, target slot, receive level
    /// → folded scale). NO structural cap: chains are unbounded, so the
    /// tables double-grow and NEVER refuse an append (v117 law, pinned).
    sc_sr_apply: Vec<Vec<Vec<f32>>>,
    sc_sr_build: Vec<Vec<Vec<f32>>>,
    sc_sr_e_src: Vec<u8>,
    sc_sr_e_tgt: Vec<u8>,
    sc_sr_e_slot: Vec<u32>,
    sc_sr_e_gain: Vec<f32>,
    sc_sr_e_scale: Vec<f32>,
    // ---- v186 (MIX-RT-1): track routing DAG (docs/MIXER-ROUTING.md) ------
    /// Graph materialized from the engine atomics whenever `route_gen`
    /// bumps (topological order + flat destination lists). Zero steady-state
    /// allocation: `rt_dsts` grows ONCE to MAX_ROUTE_EDGES like the v117 SC
    /// tables; the graph itself is fixed-size.
    rt_graph: routing::RouteGraph,
    rt_dsts: Vec<u8>,
    /// engine `route_gen` at the last materialization (u64::MAX forces the
    /// first block to build).
    rt_gen_seen: u64,
    /// Per-block snapshots of the atomics (the sample loop reads these).
    /// `rt_master` starts all-true so the untouched project keeps today's
    /// exact fold points; `rt_mask[t] != 0` marks a SENDER (its mono
    /// pre-chain contribution fans out to every destination bit).
    rt_mask: [u128; MAX_LOOPS],
    rt_master: [bool; MAX_LOOPS],
    /// v253 (§ 4.1): graph snapshots the per-sample edge sum reads as plain
    /// arrays (the rt_mask/rt_master pattern — the sample loop cannot hold
    /// a borrow of rt_graph across the `&mut self` chain calls).
    rt_has_in: [bool; MAX_LOOPS],
    rt_senders: [u8; MAX_LOOPS],
    rt_n_senders: usize,
    rt_needs: [u8; MAX_LOOPS],
    rt_n_needs: usize,
    rt_off: [u32; MAX_LOOPS + 1],
    /// v253: mono PRE-CHAIN receive accumulators (grow to n like trk_bufs;
    /// zeroed per sample for `rt_needs` nodes, summed from the senders in
    /// topological order, consumed by the destination's chain input at the
    /// same sample index — sample-aligned, § 4.5).
    rt_in: Vec<Vec<f32>>,
    mon_buf: Vec<f32>,
    mon_buf2: Vec<f32>,
    vst_tmp: Vec<f32>,
    /// v0.11 R5: automation asset table refresh pair.
    auto_cache: Arc<Vec<Option<Arc<crate::automation::Automation>>>>,
    auto_cache_gen: u64,
    /// v115: shared with Engine — set (never cleared) by the automation
    /// pass when a live clip's well-formed plugin target cannot route.
    auto_miss: Arc<AtomicBool>,
    /// v34 R11: last control-rate pass; held while the transport is
    /// stopped so automation does not snap back on pause.
    auto_last: AutoOut,
    /// MIDI pattern table (parallel to `assets`; refreshed on `midi_gen`).
    midi_cache: Arc<Vec<Option<Arc<crate::midipat::Pattern>>>>,
    midi_cache_gen: u64,
    /// v420: RT snapshot of the published tempo map (`tempo_gen` swap).
    tempo_cache: Option<Arc<crate::tempo::CompiledMap>>,
    tempo_cache_gen: u64,
    /// v167 (pbc-1): per-asset-index owned-curve tick windows (derived
    /// from `Pattern::curve_regions`, rebuilt on the same `midi_gen`
    /// swap) — playback staging skips baked-lane bends inside them.
    curve_regions: Vec<Vec<(u32, u32)>>,
    /// Events staged for the current block, sorted by (offset, kind):
    /// (sample offset, kind 0=note-off 1=CC 2=pressure 3=note-on, ch, d1, d2).
    midi_ev: Vec<(usize, u8, u8, u8, u8)>,
    /// Per-track synth render output for this block (mixed into `acc`).
    midi_scratch: Vec<Vec<f32>>,
    /// v164: last-note EDO residual currency (semitones) per (track, ch)
    /// for `stage_edo`'s lane-bend composition (see its doc). One row per
    /// FEED CONTEXT: `edo_res` serves the shared live/poly instances,
    /// `aud_i_res` the headless audition copies (separate instances — a
    /// preview must not poison the live currency and vice versa),
    /// `aud_p_res` the default-audition pseudo-slot.
    edo_res: [EdoRes; MAX_LOOPS],
    aud_i_res: [EdoRes; MAX_LOOPS],
    aud_p_res: EdoRes,
    midi_live: [bool; MAX_LOOPS],
    /// Latest staged note-off per track (timeline samples): the synth keeps
    /// rendering while the schedule is still ringing. The note sounds
    /// INSIDE the instrument between events, so event-free blocks must not
    /// pause it — skipping them rendered every sustained note as a blip.
    midi_ring_to: [u64; MAX_LOOPS],
    /// Track's synth is still advancing (until its tail falls silent).
    midi_sustain: [bool; MAX_LOOPS],
    /// Consecutive rendered near-silent blocks with nothing scheduled:
    /// this many and the synth stops advancing until the next note.
    midi_quiet: [u32; MAX_LOOPS],
    /// Per-track cached synth param snapshot + change counter.
    synth_p: [f32; crate::synth::MAX_PARAMS],
    synth_pg: [u64; MAX_LOOPS],
    /// Reusable mono render buffer for one track's synth block.
    mono: Vec<f32>,
    /// v46: second mono buffer — the POLY pass renders one synth copy at
    /// a time into it and sums into the track row.
    mono2: Vec<f32>,
    /// v46: per-track snapshot of the LIVE instance's script param
    /// generation; when it moves, every script copy of that track gets
    /// the new values pushed (copies stay honest to the patch you dialed).
    poly_pg: [u64; MAX_LOOPS],
    /// v46: RT snapshot of the engine's per-track poly copy rows
    /// (refreshed on `poly_gen`, gen-swap like every other table).
    poly_cache: PolyTable,
    poly_cache_gen: u64,
    /// Reusable zero input for driving a VSTi with no audio side-chain.
    sil: Vec<f32>,
    /// v33: (block offset, status message) stream encoded for
    /// `RtStageEntry::process_with_midi` — one call per block, events at
    /// their true sample positions.
    evq: Vec<(usize, [u8; 3])>,
    /// v33: shared-synth-handle identity for THIS cycle: `(Arc ptr, owner
    /// track)` pairs, rebuilt from scratch every block (capacity lives on
    /// after the first one). Two tracks rendering through one plugin
    /// instance must feed it ONE merged event stream — the doubling this
    /// replaces is what choked voice-stealing synths under dense chords.
    own: Vec<(usize, usize)>,
    /// v33: per-track owner map for `own` (track index of the handle
    /// owner; 0xFF = track has no synth this cycle).
    owner: [u8; MAX_LOOPS],
    /// v32 live MIDI: this block's UNBOUND feedable messages staged as
    /// `(block offset, kind, ch, d1, d2)` in the pattern event encoding.
    /// Cleared at block entry by the port reader; capacity is reserved at
    /// init, the 1024/block cap silently drops pathological floods only.
    live_ev: Vec<LiveEv>,
    /// v1313: where each held key / pedal / wheel went.
    live_routes: Box<LiveRoutes>,
    /// v32 live MIDI: physically held keys per track (note-on counted when
    /// a message is staged, note-off decrements). While > 0 the synth must
    /// keep advancing event-free blocks — a held key is a ringing key.
    live_notes: [i32; MAX_LOOPS],
    /// v38 R1: live audition voices `(request, cursor-sample)`, refreshed
    /// on `aud_gen` bumps exactly like `preview_curs` does for asset
    /// previews. Cursors advance with the RT block clock, so auditions run
    /// with the transport stopped.
    aud: Vec<(crate::audio::AudVoiceReq, u64)>,
    aud_seen_gen: u64,
    /// Staged-but-not-released AUDITION notes per track. Like
    /// `live_notes` a held audition note keeps the synth advancing and the
    /// transport-stop cleanup from killing it mid-voice.
    aud_held: [i32; MAX_LOOPS],
    /// Tracks with audition events due THIS block (drives owner-map and
    /// per-track event merge; rows are cleared for the tracks it names).
    aud_mask: u128,
    /// Per-track staging rows for `aud_mask` (capacity lives after the
    /// first touch; cleared per block for the rows used).
    aud_block: Vec<Vec<AudRow>>,
    /// v1520: note-offs / rest values owed to live instances by departed
    /// audition voices, staged into `aud_block` on the next pass.
    aud_release: Vec<(usize, AudRow)>,
    /// v1520: tracks whose live instance still rings from an audition; it
    /// stays audible and is skipped by the transport-stopped sweep.
    aud_tail: u128,
    /// Did the previous pass run pattern clips? Tells a transport stop
    /// (silence everything) from an audition tail on a parked transport.
    pat_ran: bool,
    /// v1670: plugin-generated notes on their way to other tracks.
    note_routes: note_route::NoteRoutes,
    /// v46: STAGED-COPY audition rows — voices that carry their own
    /// headless synth copy. Events stage into `aud_iblock` (never merged
    /// into the track's live synth stream), `aud_iinst` names the copy the
    /// row renders through (youngest voice's), `aud_iheld` counts its held
    /// notes, and `aud_isus`/`aud_iquiet` are the copy-row's own sustain
    /// bookkeeping (mirrors `midi_sustain`/`midi_quiet` for the live path).
    /// The rendered mono row sums into `midi_scratch[t]` AFTER the live
    /// synth pass, so the copy's audio still rides the track's chain.
    aud_iblock: Vec<Vec<AudRow>>,
    aud_iinst: Vec<Option<Arc<SynthHandle>>>,
    aud_iheld: [i32; MAX_LOOPS],
    aud_isus: [bool; MAX_LOOPS],
    aud_iquiet: [u32; MAX_LOOPS],
    /// v46: the DEFAULT (no-track) audition pseudo-slot (`AUD_PV`):
    /// renders through `aud_pv_inst`, mixes dead-centre into the master
    /// like an asset preview. `aud_pv_any` mirrors "the row has audio this
    /// block" for the sample loop.
    aud_pblock: Vec<AudRow>,
    aud_pv_inst: Option<Arc<SynthHandle>>,
    aud_pv_held: i32,
    aud_pv_sus: bool,
    aud_pv_quiet: u32,
    aud_pv_row: Vec<f32>,
    aud_pv_any: bool,
    /// v32: last bound-set snapshot + its generation (try_lock refresh).
    bound_cache: Arc<BoundSet>,
    bound_gen: u64,
    /// v32 R7: block-edge gain smoothing. Every gain multiplied per
    /// sample (track amp, monitor amp, master gain) linearly ramps from
    /// this block-start value to the new one across the block; a hard
    /// step is what the user hears as "static" at loop start/stop and on
    /// volume jumps. These hold the value at the START of each block.
    amp_env: [f32; MAX_LOOPS],
    /// v402: per-track whole-chain wet amount at the START of the block
    /// (1.0 = chain fully on). Ramps linearly to the flag's target across
    /// each block — the no-click bypass.
    chain_env: [f32; MAX_LOOPS],
    /// v402: dry copy scratch for the block-wise chain crossfade.
    byp_dry: Vec<f32>,
    /// v1306: per-track monitor input gain, and last block's selection.
    mon_env: [f32; MAX_LOOPS],
    mon_mask: u128,
    g_env: f32,
}

/// Build a fresh engine-side realtime handler from the manager-thread
/// handles (WINDOWS-PORT W5 extraction). Backend-neutral by construction:
/// the jack shim wraps the result in its `JackProc` plumbing struct; the
/// WASAPI shim wraps it the same way with device buffers. `sr` is the
/// live device rate (already pushed into the engine via set_sample_rate).
#[allow(clippy::too_many_arguments)] // Proc construction context
fn new_proc(
    evt_tx: EvtTx,
    gain: Arc<AtomicU32>,
    peak: Arc<AtomicU32>,
    meter: Arc<crate::meter::MeterRing>,
    midi_drops: Arc<AtomicU64>,
    mask_in: Arc<AtomicU64>,
    mask_out_l: Arc<AtomicU64>,
    mask_out_r: Arc<AtomicU64>,
    engine: Arc<Engine>,
    sr: u32,
) -> Proc {
    // v272: seed the master chain cache + RT rows from the engine's
    // current chain (the same launch-restore law as `fx_rt` below: a
    // config restore never bumps fx_gen, so waiting for a refresh would
    // leave the RT stage blind to a restored master chain).
    let mfx0 = engine.master_fx_table();
    Proc {
        mask_in: mask_in.clone(),
        mask_out_l: mask_out_l.clone(),
        mask_out_r: mask_out_r.clone(),
        tx: evt_tx.clone(),
        midi_drops,
        gain: gain.clone(),
        peak: peak.clone(),
        meter,
        tap_buf: Vec::new(),
        engine: engine.clone(),
        prev_rec: [TR_IDLE; MAX_LOOPS],
        rec_full: 0,
        dev_run: false,
        prev_fan: [false; MAX_LOOPS],
        pv_seen: false,
        lr_restart: [u64::MAX; MAX_LOOPS],
        pos: 0,
        prev_transport: false,
        prev_metro: false,
        sr,
        metro_idx: 0i64,
        metro_start: -1,
        metro_tone: 0,
        metro_clock: 0.0,
        sample_no: 0,
        cin_left: 0,
        cin_total: 0,
        cin_lead: crate::tempo::metro::LeadIn::none(),
        cin_key: -1,
        cin_off: 0,
        cin_mode: false,
        cin_prev_on: false,
        cin_midi: Vec::with_capacity(512),
        fx_cache: engine.fx_table(),
        fx_cache_gen: engine.fx_gen(),
        master_fx_cache: Arc::new(mfx0.clone()),
        // seed_fx_rt yields one row per chain; the master has exactly one.
        master_fx_rt: seed_fx_rt(std::slice::from_ref(&mfx0))
            .into_iter()
            .next()
            .unwrap_or_default(),
        master_active: !mfx0.is_empty(),
        sync: crate::fx::SyncInfoV1::idle(),
        host_tp: crate::vsthost::HostTransport::idle(),
        host_tp_instr: crate::vsthost::HostTransport::idle(),
        sync_gen: 0,
        // Seed from the engine's current chains: a launch that restores
        // chains from config never bumps fx_gen, so waiting for a refresh
        // here left an empty grid beside a non-empty cache → RT panic.
        fx_rt: seed_fx_rt(&engine.fx_table()[..]),
        arr: engine.arrangement(),
        arr_cache_gen: engine.arr_gen(),
        assets: engine.assets(),
        assets_cache_gen: engine.assets_gen(),
        preview: engine.preview_snapshot(),
        preview_cache_gen: engine.preview_gen(),
        preview_curs: Vec::new(),
        preview_live: false,
        preview_tap: Vec::with_capacity(8192),
        clip_buf: Vec::new(),
        xf_table: engine.xf_table(),
        xf_table_gen: engine.xf_table_gen(),
        xf_cfg: engine.clip_xf_cfg(),
        xf_cfg_gen: engine.clip_xf_gen(),
        synths_cache: engine.synths(),
        synths_cache_gen: engine.synths_gen(),
        mix_l: Vec::new(),
        mix_r: Vec::new(),
        trk_bufs: vec![Vec::new(); MAX_LOOPS],
        trk_bufs2: vec![Vec::new(); MAX_LOOPS],
        sc_apply: vec![Vec::new(); MAX_LOOPS],
        sc_build: vec![Vec::new(); MAX_LOOPS],
        sc_e_src: Vec::new(),
        sc_e_tgt: Vec::new(),
        sc_e_gain: Vec::new(),
        sc_e_scale: Vec::new(),
        sc_active: [false; MAX_LOOPS],
        sc_sr_apply: vec![Vec::new(); MAX_LOOPS],
        sc_sr_build: vec![Vec::new(); MAX_LOOPS],
        sc_sr_e_src: Vec::new(),
        sc_sr_e_tgt: Vec::new(),
        sc_sr_e_slot: Vec::new(),
        sc_sr_e_gain: Vec::new(),
        sc_sr_e_scale: Vec::new(),
        rt_graph: routing::RouteGraph::default(),
        rt_dsts: Vec::new(),
        rt_gen_seen: u64::MAX,
        rt_mask: [0u128; MAX_LOOPS],
        rt_master: [true; MAX_LOOPS],
        rt_has_in: [false; MAX_LOOPS],
        rt_senders: [0; MAX_LOOPS],
        rt_n_senders: 0,
        rt_needs: [0; MAX_LOOPS],
        rt_n_needs: 0,
        rt_off: [0; MAX_LOOPS + 1],
        rt_in: vec![Vec::new(); MAX_LOOPS],
        mon_buf: Vec::new(),
        mon_buf2: Vec::new(),
        vst_tmp: Vec::new(),
        dflt_synth: engine.default_synth(),
        midi_cache: engine.midi(),
        midi_cache_gen: engine.midi_gen(),
        tempo_cache: engine.tempo_map(),
        tempo_cache_gen: engine.tempo_gen(),
        // v167: derived windows must match the constructor's midi() snapshot
        // (the gen check below only refreshes on CHANGE).
        curve_regions: engine
            .midi()
            .iter()
            .map(|p| p.as_ref().map(|p| p.curve_regions()).unwrap_or_default())
            .collect(),
        auto_cache: engine.auto_assets(),
        auto_last: AutoOut::default(),
        auto_cache_gen: engine.auto_gen(),
        auto_miss: engine.auto_miss_flag(),
        // v1670: room for a full block of routed notes beside the clips'.
        midi_ev: Vec::with_capacity(2 * note_route::NOTES_PER_BLOCK),
        // One row per track, EXACTLY like trk_bufs: `render_midi_block`
        // indexes `midi_scratch[t]` the moment the first note stages, and an
        // empty vector there aborted the RT thread (v0.6/v0.7 MIDI crash).
        midi_scratch: vec![Vec::new(); MAX_LOOPS],
        // v164: EDO residual currency tables (see the Proc field doc).
        edo_res: [EdoRes::default(); MAX_LOOPS],
        aud_i_res: [EdoRes::default(); MAX_LOOPS],
        aud_p_res: EdoRes::default(),
        midi_live: [false; MAX_LOOPS],
        midi_ring_to: [0u64; MAX_LOOPS],
        midi_sustain: [false; MAX_LOOPS],
        midi_quiet: [0u32; MAX_LOOPS],
        synth_p: [0.0f32; crate::synth::MAX_PARAMS],
        synth_pg: [0u64; MAX_LOOPS],
        mono: Vec::new(),
        mono2: Vec::new(),
        poly_pg: [0u64; MAX_LOOPS],
        poly_cache: engine.poly_voices(),
        poly_cache_gen: engine.poly_gen(),
        sil: Vec::new(),
        evq: Vec::with_capacity(4 * note_route::NOTES_PER_BLOCK),
        own: Vec::with_capacity(MAX_LOOPS),
        owner: [0xFFu8; MAX_LOOPS],
        // v32: seeded like every other per-block buffer — the port reader
        // pushes into `live_ev` on the FIRST message the app ever sees.
        live_ev: Vec::with_capacity(64),
        live_notes: [0i32; MAX_LOOPS],
        live_routes: LiveRoutes::new(),
        // v38 R1: audition voices start empty; the engine's snapshot is
        // taken on the first generation bump like every other table.
        aud: Vec::new(),
        aud_seen_gen: engine.aud_gen(),
        aud_held: [0i32; MAX_LOOPS],
        aud_mask: 0,
        aud_block: vec![Vec::new(); MAX_LOOPS],
        aud_release: Vec::with_capacity(1024),
        aud_tail: 0,
        pat_ran: false,
        note_routes: note_route::NoteRoutes::new(),
        aud_iblock: vec![Vec::new(); MAX_LOOPS],
        aud_iinst: vec![None; MAX_LOOPS],
        aud_iheld: [0i32; MAX_LOOPS],
        aud_isus: [false; MAX_LOOPS],
        aud_iquiet: [0u32; MAX_LOOPS],
        aud_pblock: Vec::new(),
        aud_pv_inst: None,
        aud_pv_held: 0,
        aud_pv_sus: false,
        aud_pv_quiet: 0,
        aud_pv_row: Vec::new(),
        aud_pv_any: false,
        bound_cache: engine.midi_bound(),
        bound_gen: engine.midi_bound_gen(),
        // v32 R7: start at the default unity controls (no boot ramp).
        amp_env: [1.0; MAX_LOOPS],
        chain_env: [1.0; MAX_LOOPS],
        byp_dry: Vec::new(),
        mon_env: [1.0; MAX_LOOPS],
        mon_mask: engine.selection_mask(),
        g_env: 1.0,
    }
}

/// RT-side snapshot of one effect instance's sliders.
struct FxRt {
    gen: u64,
    p: [f32; crate::fx::MAX_PARAMS],
    /// Tier-6: `Proc.sync_gen` this slot last received a block-sync push
    /// at (ABI v4 scripts are fed once per block, lazily, on first use).
    sync_seen: u64,
}

/// Build the per-slot RT slider grid matching `table` (one row per track,
/// one `FxRt` per chain slot). Proc seeding AND the `process` refresh must
/// both use this: an empty grid next to a non-empty `fx_cache` makes
/// `fx_rt[t]` index out of bounds the first time such a track sounds.
fn seed_fx_rt(table: &[TrackFx]) -> Vec<Vec<FxRt>> {
    table
        .iter()
        .map(|tf| {
            tf.slots()
                .iter()
                .map(|_| FxRt {
                    gen: 0,
                    p: [0.0; crate::fx::MAX_PARAMS],
                    sync_seen: 0,
                })
                .collect()
        })
        .collect()
}

/// v272 (card t_caf1b643): the ONE chain-walk body — the track block pass
/// (`run_chain_block`) and the v272 master channel stage both run through
/// it, so the two owners cannot drift (single-home law). Stereo pair in/out
/// (`tmp` is scratch for plugin slots); `fx_rt` is aligned to the chain's
/// slots (seeded by `seed_fx_rt`). Scripted slots keep their per-slot
/// slider snapshots; plugins consume/replenish their rings. Tier-3:
/// scripted slots run the pair path; a plugin slot processes the LEFT
/// buffer and copies its mono output to both sides. The dry input is
/// already trim-scaled; pan/master are folded by the caller.
#[allow(clippy::too_many_arguments)] // the ONE chain-walk body: track pass + master stage share it; every arg is a distinct buffer/row table (single-home law beats a wrapper struct)
fn run_chain_refs(
    chain: &TrackFx,
    fx_rt: &mut [FxRt],
    sync: &crate::fx::SyncInfoV1,
    host_tp: &crate::vsthost::HostTransport,
    sync_gen: u64,
    buf: &mut [f32],
    buf2: &mut [f32],
    tmp: &mut [f32],
    sc: &[f32],
    srows: &[Vec<f32>],
) {
    let n = buf.len().min(tmp.len()).min(buf2.len());
    for (k, slot) in chain.slots().iter().enumerate() {
        // v80: muted slot = pass-through (same skip fx_mix applies).
        if slot.bypass {
            continue;
        }
        match &slot.kind {
            FxKind::Scripted { inst, .. } => {
                let rt = &mut fx_rt[k];
                let g = inst.param_gen();
                if g != rt.gen {
                    inst.read_params(&mut rt.p);
                    rt.gen = g;
                }
                // Tier-6: once-per-block transport push (this whole
                // call is one block).
                if rt.sync_seen != sync_gen {
                    inst.push_sync(sync);
                    rt.sync_seen = sync_gen;
                }
                // SAFETY: audio thread owns the live chain (as fx_mix).
                // v189: per-consumer slots read their OWN row (empty
                // row = silence for this block, never the shared row).
                let scol: &[f32] = if slot.sc_srcs != 0 {
                    srows.get(k).map_or(&[][..], |r| r.as_slice())
                } else {
                    sc
                };
                for j in 0..n {
                    let (l, r) = unsafe {
                        inst.call_sample_st(buf[j], buf2[j], &rt.p, *scol.get(j).unwrap_or(&0.0))
                    };
                    buf[j] = l;
                    buf2[j] = r;
                }
            }
            FxKind::Vst(e) => {
                // v261 (card t_4f016777, docs/SIDECHAIN.md § HOST SC
                // BUS): the LISTEN selection drives the plugin's own
                // side-chain input bus — same row law as the scripted
                // arm above (own mask -> own row, empty mask -> the
                // track-level row). Entries without an SC bus ignore
                // the feed (trait default), so this is behavior-
                // preserving for everything else.
                let scol: &[f32] = if slot.sc_srcs != 0 {
                    srows.get(k).map_or(&[][..], |r| r.as_slice())
                } else {
                    sc
                };
                // v520 (card t_d2de8ad2): the block's host transport rides
                // into the plugin BEFORE its process call (tempo-synced
                // LFOs / delays read it); the idle snapshot (bpm 0) is
                // refused inside set_transport.
                e.set_transport(host_tp);
                e.process_with_sc(&buf[..n], scol, &mut tmp[..n]);
                buf[..n].copy_from_slice(&tmp[..n]);
                buf2[..n].copy_from_slice(&tmp[..n]);
            }
        }
    }
}

/// v115: how a plugin-parameter automation target parsed. ONE grammar
/// shared by the RT router and the GUI dead-target scan (ui.rs) so both
/// sides agree on what "well-formed" means. `fx:<row>:<idx>` / `synth:<idx>`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PluginTarget {
    Synth(usize),
    Fx(usize, usize),
}

pub fn parse_plugin_target(t: &str) -> Option<PluginTarget> {
    if let Some(idx) = t.strip_prefix("synth:") {
        return idx.parse::<usize>().ok().map(PluginTarget::Synth);
    }
    let rest = t.strip_prefix("fx:")?;
    let (row_s, idx_s) = rest.split_once(':')?;
    Some(PluginTarget::Fx(
        row_s.parse::<usize>().ok()?,
        idx_s.parse::<usize>().ok()?,
    ))
}

/// v115: verdict of one routing attempt. Only `Unroutable` (well-formed id,
/// slot/handle gone — the chain-layout drift class) counts as an auto-miss;
/// `Malformed` is a save/import bug that never changes with the chain, and
/// `Landed` of course counts nothing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RouteVerdict {
    Landed,
    Unroutable,
    Malformed,
}

impl Proc {
    /// Tier-6 ABI v4: refresh the block-start transport snapshot and bump
    /// the lazy-push generation. Called ONCE per RT block, AFTER the
    /// automation pass (automation tempo lands in `metro_bpm` there).
    /// Scripts get their push on first use of the block (`sync_seen` vs
    /// `sync_gen`), so tracks that stay silent cost nothing.
    fn refresh_sync(&mut self, p0: u64, playing: bool) {
        self.sync = self.sync_for(p0, playing);
        self.host_tp = self.host_tp_for(&self.sync);
        self.sync_gen = self.sync_gen.wrapping_add(1);
    }

    /// The scripted-FX transport snapshot for a block starting at `p0`.
    fn sync_for(&self, p0: u64, playing: bool) -> crate::fx::SyncInfoV1 {
        let bpm = self.engine.metro_bpm.load(Ordering::Relaxed) as f64;
        let bpb = self.engine.metro_num.load(Ordering::Relaxed).max(1) as f64;
        match self.tempo_cache.as_deref().filter(|m| m.len() > 1) {
            // v420: multi-section map — playing section's tempo + bar
            // length, CONTINUOUS quarter position (a single-section map
            // keeps the legacy derivation byte-for-byte).
            Some(m) => {
                let (mb, bq, pq) = m.sync_at(p0);
                crate::fx::SyncInfoV1::block_at(p0 as i64, playing, mb, bq, self.sr.max(1) as f64, pq)
            }
            None => {
                let den = self.tempo_cache.as_deref().map_or(4, crate::tempo::CompiledMap::lone_den);
                let bar_q = bpb * 4.0 / den as f64;
                crate::fx::SyncInfoV1::block(p0 as i64, playing, bpm, bar_q, self.sr.max(1) as f64)
            }
        }
    }

    /// v520: [`Self::sync_for`] widened to what hosted plugins read — the
    /// exact signature + bar edge come from the tempo map when there is one.
    fn host_tp_for(&self, sync: &crate::fx::SyncInfoV1) -> crate::vsthost::HostTransport {
        crate::vsthost::HostTransport::live(
            sync,
            self.tempo_cache.as_deref(),
            self.engine.metro_num.load(Ordering::Relaxed),
        )
    }

    /// Run one track-output sample through the track's effect chain (the
    /// volume x gain trim has already been multiplied into `x`). Only for
    /// scripted-only chains; plugin chains go through `run_chain_block`.
    #[inline]
    fn fx_mix(&mut self, t: usize, x: f32, sc: f32, i: usize, srows: &[Vec<f32>]) -> (f32, f32) {
        let chain = &self.fx_cache[t];
        if chain.is_empty() {
            return (x, x);
        }
        let mut pair = (x, x);
        let sg = self.sync_gen;
        for (k, (slot, rt)) in chain
            .slots()
            .iter()
            .zip(self.fx_rt[t].iter_mut())
            .enumerate()
        {
            // v80: a muted slot passes audio through untouched. The
            // fx_rt row stays (zip alignment) — the mute flag is read,
            // the snapshot simply goes unused while bypassed.
            if slot.bypass {
                continue;
            }
            let FxKind::Scripted { inst, .. } = &slot.kind else {
                continue;
            };
            let g = inst.param_gen();
            if g != rt.gen {
                inst.read_params(&mut rt.p);
                rt.gen = g;
            }
            if rt.sync_seen != sg {
                inst.push_sync(&self.sync);
                rt.sync_seen = sg;
            }
            // SAFETY: the live chain is advanced by this thread only, and
            // `rt.p` holds the instance's current slider snapshot.
            // Tier-3: mono slots take the mid and return (y, y) — the
            // v3 dispatch itself, so mono chains behave bit-identically.
            // v189: a per-consumer slot reads its OWN row (0.0 when its
            // sources carried no material this block — never a fallback
            // to the shared row); untouched slots keep today's `sc`.
            let scx = if slot.sc_srcs != 0 {
                srows.get(k).and_then(|r| r.get(i)).copied().unwrap_or(0.0)
            } else {
                sc
            };
            pair = unsafe { inst.call_sample_st(pair.0, pair.1, &rt.p, scx) }
        }
        pair
    }

    /// Run a plugin-bearing chain over a whole block (stereo pair in,
    /// pair out — `tmp` is scratch). Scripted slots keep their per-slot
    /// slider snapshots (`fx_rt`); plugins consume/replenish their rings.
    /// Tier-3: scripted slots run the pair path; a plugin slot processes
    /// the LEFT buffer and copies its mono output to both sides.
    /// The dry input is already trim-scaled; pan/master are folded later.
    fn run_chain_block(
        &mut self,
        t: usize,
        buf: &mut [f32],
        buf2: &mut [f32],
        tmp: &mut [f32],
        sc: &[f32],
        srows: &[Vec<f32>],
    ) {
        let Self {
            fx_cache,
            fx_rt,
            sync,
            host_tp,
            sync_gen,
            ..
        } = self;
        // v272: the body moved to `run_chain_refs` — the ONE chain-walk
        // the track block pass and the master channel stage share (the
        // two owners cannot drift). The wrapper keeps the track call
        // sites bit-identical.
        run_chain_refs(
            &fx_cache[t],
            &mut fx_rt[t],
            sync,
            host_tp,
            *sync_gen,
            buf,
            buf2,
            tmp,
            sc,
            srows,
        );
    }

    /// Build this block's clip windows for the timeline span `[p0, p0 + n)`.
    /// `entries` is reused across blocks (cleared, never re-allocated).
    /// One control-rate automation pass (v0.11 R5). Returns the per-track
    /// mixer overrides and applies plugin-parameter targets straight to the
    /// live instances (atomic mirrors; `set_param_rt` never blocks).
    /// Later clips win over earlier ones (the last-voice-wins rule).
    fn eval_automation(&self, p0: u64) -> AutoOut {
        let mut out = AutoOut::new();
        if self.auto_cache_gen == 0 {
            return out;
        }
        let pos = p0 as i64;
        for (t, track) in self.arr.tracks.iter().enumerate() {
            if !self.engine.track_on(t) {
                continue;
            }
            for lane in &track.lanes {
                for cl in &lane.clips {
                    let Some(Some(a)) = self.auto_cache.get(cl.asset as usize).cloned() else {
                        continue;
                    };
                    // v34 R11: the curve drives ONLY its clip window.
                    //  * before the clip: this clip is silent (another
                    //    clip or the manual control wins);
                    //  * inside: the R4 clip-window wrap (repeat);
                    //  * after the last played sample: HOLD — the curve
                    //    evaluates at its last played source sample, so
                    //    the target stays where the automation left it
                    //    instead of snapping back to the pre-clip knob
                    //    value the moment the clip scrolls past.
                    let Some(rel) = crate::automation::clip_source_pos(
                        a.len_samples,
                        cl.cut,
                        cl.play_len,
                        pos - cl.pos as i64,
                    ) else {
                        continue;
                    };
                    let v = a.eval(rel);
                    match a.target.as_str() {
                        crate::automation::TARGET_TRACK_VOL => out.vol[t] = Some(v),
                        crate::automation::TARGET_TRACK_GAIN => out.gain[t] = Some(v),
                        crate::automation::TARGET_TRACK_PAN => out.pan[t] = Some(v),
                        crate::automation::TARGET_TRACK_MUTE => out.muted[t] = v >= 0.5,
                        crate::automation::TARGET_MASTER_VOL => out.master_vol = Some(v),
                        crate::automation::TARGET_MASTER_TEMPO => {
                            out.tempo = Some((v.round() as i64).clamp(20, 300) as u32)
                        }
                        other => {
                            // v115: a well-formed target whose slot vanished
                            // (chain edited under a live curve) used to die
                            // swallowed here. Raise the sticky flag once per
                            // block — the GUI badge + status scan surfaces
                            // it; never log/allocate on RT.
                            if self.route_plugin_param(t, other, v) == RouteVerdict::Unroutable {
                                self.auto_miss.store(true, Ordering::Relaxed);
                            }
                        }
                    }
                }
            }
        }
        out
    }

    /// Write one automated value to a `synth:<idx>` / `fx:<row>:<idx>`
    /// target on track `t`. v115: the verdict distinguishes "this chain has
    /// no such slot anymore" (Unroutable — what the auto-miss badge mirrors)
    /// from a target string that never parsed (Malformed — silence).
    fn route_plugin_param(&self, t: usize, target: &str, v: f32) -> RouteVerdict {
        let Some(parsed) = parse_plugin_target(target) else {
            return RouteVerdict::Malformed;
        };
        match parsed {
            PluginTarget::Synth(idx) => {
                let Some(Some(handle)) = self.synths_cache.get(t).cloned() else {
                    return RouteVerdict::Unroutable;
                };
                match handle.as_ref() {
                    // v507: curve values are normalized 0..1 (the
                    // `target_range` contract) - map onto the script's
                    // declared native range (twin of the v500 fx arm).
                    SynthHandle::Script(i) => {
                        let _ = i.set_param_norm(idx, v);
                    }
                    SynthHandle::Vst(e) => e.set_param_rt(idx, v),
                }
                RouteVerdict::Landed
            }
            PluginTarget::Fx(row, idx) => {
                let Some(tf) = self.fx_cache.get(t) else {
                    return RouteVerdict::Unroutable;
                };
                let Some(slot) = tf.slots().get(row) else {
                    return RouteVerdict::Unroutable;
                };
                match &slot.kind {
                    // v500: curve values are normalized 0..1 (the
                    // `target_range` contract) - map onto the script's
                    // declared native range (an undeclared idx is ignored by
                    // `set_param` itself).
                    FxKind::Scripted { inst, desc } => {
                        let _ = inst.set_param_norm(desc, idx, v);
                    }
                    FxKind::Vst(e) => e.set_param_rt(idx, v),
                }
                RouteVerdict::Landed
            }
        }
    }

    /// v790 (card t_c80477b7): per-track live look-ahead for plugin-delay
    /// compensation. A track gets `lead = TrackFx::latency_samples()`
    /// only when its chain hosts a plugin, is not bypassed, and nobody
    /// else taps its PRE-chain sum — a routing sender, a routing receiver
    /// or a sidechain source would hear the dry clip `lead` early / the
    /// mix would drift against its own tap (those keep the v710 report-only
    /// behaviour). Stack array, atomics only: no RT allocation.
    fn pdc_leads(&self, sc_src_any: u128) -> [u32; MAX_LOOPS] {
        let mut lead = [0u32; MAX_LOOPS];
        let mut any = false;
        for (t, l) in lead.iter_mut().enumerate() {
            let fx = &self.fx_cache[t];
            if fx.is_empty() || !fx.has_vst() {
                continue;
            }
            *l = fx.latency_samples().min(u32::MAX as u64) as u32;
            any |= *l != 0;
        }
        if !any {
            return lead;
        }
        let mut recv = 0u128;
        for t in 0..MAX_LOOPS {
            recv |= self.engine.track_route(t);
        }
        for (t, l) in lead.iter_mut().enumerate() {
            if *l != 0
                && (self.engine.chain_on[t].load(Ordering::Relaxed) == 0
                    || self.engine.track_route(t) != 0
                    || (recv >> t) & 1 != 0
                    || (sc_src_any >> t) & 1 != 0)
            {
                *l = 0;
            }
        }
        lead
    }

    fn collect_clips(
        &self,
        p0: u64,
        n: usize,
        hold_mask: u128,
        sc_src_mask: u128,
        look: (&[u32; MAX_LOOPS], (u64, u64)),
        entries: &mut Vec<ClipEntry>,
    ) {
        // v790: (per-track look-ahead, looping-transport wrap region).
        let (lead, wrap) = look;
        entries.clear();
        for (t, track) in self.arr.tracks.iter().enumerate() {
            // v32 R7: a just-muted track keeps its window while its release
            // ramp is running (hold_mask) — else the fade has nothing to
            // fade and the mute lands as a hard step.
            // v95 (sc-3): a sidechain SOURCE keeps its window even with the
            // play flag OFF — the tap is mute/vol-independent, so a muted
            // sender's clips still produce its key (docs/SIDECHAIN.md).
            if !self.engine.track_on(t)
                && (hold_mask >> t) & 1 == 0
                && (sc_src_mask >> t) & 1 == 0
            {
                continue;
            }
            // v219: serial counts EVERY clip of the walk (empty/MIDI ones
            // too) — the exact order `track_xf_serial_pairs` numbered.
            // v790: this track's read windows for the block — ONE segment
            // `(timeline start, out offset, len)` normally; a latent
            // track (`lead` > 0) reads `lead` samples ahead and, when the
            // looping transport wraps inside the look-ahead, TWO.
            let (segs, nseg) = clip_read_segments(p0, n, lead[t] as u64, wrap);
            let mut serial = 0u32;
            for lane in &track.lanes {
                for cl in &lane.clips {
                    let my_serial = serial;
                    serial += 1;
                    let data = match self.assets.get(cl.asset as usize) {
                        Some(d) if !d.is_empty() => d,
                        _ => continue,
                    };
                    let alen = data.len() as u64;
                    for &(seg_t0, out_off, seg_n) in &segs[..nseg] {
                    let span_end = seg_t0.saturating_add(seg_n as u64);
                    // Clip window on the timeline vs. this segment.
                    let c0 = cl.pos;
                    let c1 = cl.end(alen);
                    let w0 = c0.max(seg_t0);
                    let w1 = c1.min(span_end);
                    // Only the part backed by SOURCE data contributes; a
                    // trimmed start (`cut`) shifts the read offset, and a
                    // `play_len` past the data adds nothing (silence).
                    let dstart = cl.data_start();
                    let dend = cl.data_end(alen).min(c1);
                    let wd0 = w0.max(dstart);
                    let wd1 = w1.min(dend);
                    if wd0 < wd1 {
                        // The entry's pointer already includes the offset from
                        // the clip start to the window start, so the sample
                        // loop reads `ptr.add(i - i0)` with no per-sample math.
                        let off = (cl.cut + (wd0 - dstart)) as usize;
                        let off = off.min(data.len().saturating_sub(1));
                        let base = unsafe { data.as_ptr().add(off) };
                        let span = cl.span(alen);
                        let fi = cl.fade_in.min(span / 2);
                        let fo = cl.fade_out.min(span / 2);
                        // v219: attach this clip's overlap ramps (empty pair
                        // table — the common case — short-circuits at zero cost).
                        let mut xf_s = [0u64; MAX_XF_R];
                        let mut xf_e = [0u64; MAX_XF_R];
                        let mut xf_span = [0.0f32; MAX_XF_R];
                        let mut xf_hi = [false; MAX_XF_R];
                        let mut xf_n = 0u8;
                        for &(pt, a, b, s0, e0) in self.xf_table.iter() {
                            if pt as usize == t
                                && (a == my_serial || b == my_serial)
                                && (xf_n as usize) < MAX_XF_R
                            {
                                xf_s[xf_n as usize] = s0;
                                xf_e[xf_n as usize] = e0;
                                xf_span[xf_n as usize] = (e0 - s0) as f32;
                                xf_hi[xf_n as usize] = b == my_serial;
                                xf_n += 1;
                            }
                        }
                        entries.push(ClipEntry {
                            track: t as u8,
                            ptr: base,
                            i0: out_off + (wd0 - seg_t0) as usize,
                            i1: out_off + (wd1 - seg_t0) as usize,
                            gain: cl.gain,
                            pos: cl.pos,
                            fi_end: if fi > 0 { cl.data_start() + fi } else { 0 },
                            fi_step: if fi > 0 { 1.0 / fi as f32 } else { 0.0 },
                            fo_start: if fo > 0 { cl.end(alen) - fo } else { u64::MAX },
                            fo_end: cl.end(alen),
                            fo_step: if fo > 0 { 1.0 / fo as f32 } else { 0.0 },
                            xf_s,
                            xf_e,
                            xf_span,
                            xf_hi,
                            xf_n,
                            shift: seg_t0 as i64 - (p0 + out_off as u64) as i64,
                        });
                    }
                    }
                }
            }
        }
    }
}

/// v790 (card t_c80477b7, live look-ahead PDC): the timeline windows one
/// track's clips are READ from for the block `[p0, p0 + n)`. Returns up to
/// two `(timeline start, output offset, len)` segments (stack only).
/// `lead` = the track chain's reported plugin latency: the plugin emits
/// `input[k]` at `output[k + lead]`, so feeding it the source `lead`
/// samples AHEAD lands the sound on the grid. `wrap = (ls, le)` is the
/// looping transport region (`(0, 0)` = not looping): a read running
/// past `le` continues from `ls`, so a loop stays seamless. `lead == 0`
/// is the identity `[(p0, 0, n)]` — dry tracks are bit-identical.
fn clip_read_segments(p0: u64, n: usize, lead: u64, wrap: (u64, u64)) -> ([(u64, usize, usize); 2], usize) {
    let t0 = p0.saturating_add(lead);
    let (ls, le) = wrap;
    if lead == 0 || le <= ls || t0.saturating_add(n as u64) <= le {
        return ([(t0, 0, n), (0, 0, 0)], 1);
    }
    // The look-ahead window crosses the loop end: head up to `le`, tail
    // from the loop start (modulo the region for a lead longer than it).
    let region = le - ls;
    if t0 >= le {
        let t = ls + (t0 - le) % region;
        let first = ((le - t) as usize).min(n);
        return if first >= n {
            ([(t, 0, n), (0, 0, 0)], 1)
        } else {
            ([(t, 0, first), (ls, first, n - first)], 2)
        };
    }
    let head = (le - t0) as usize;
    ([(t0, 0, head), (ls, head, n - head)], 2)
}

/// v431: the project exactly as pushed (assets, arrangement, length).
type SrcProject = (Arc<AssetTable>, Arc<Arrangement>, u64);

/// v431 (tm-toggle-audio, docs/TEMPO-MAP-DESIGN.md 6.2/7): bake
/// every `Follow::Rhythm` AUDIO clip that crosses a differently-tempo'd
/// section into a time-stretched buffer appended to the asset table and
/// re-point the clip at it. Native tempo = the tempo of the section the
/// clip's audio STARTS in (the design's `native_bpm: None` law), so a
/// clip plays 1:1 where it starts and warps only after it crosses a
/// boundary. No map / one section / no Rhythm clip / nothing crossing =
/// the input Arcs come straight back. Runs off the RT thread (manager
/// or export worker); the engine plays an ordinary buffer.
fn derive_rhythm(
    cache: &std::sync::Mutex<Vec<BakeEntry>>,
    map: Option<&crate::tempo::CompiledMap>,
    sr: u32,
    assets: Arc<AssetTable>,
    arr: Arc<Arrangement>,
    len: u64,
) -> (Arc<AssetTable>, Arc<Arrangement>, u64) {
    let Some(map) = map.filter(|m| m.len() > 1 && sr > 0 && m.sample_rate() == sr)
    else {
        return (assets, arr, len);
    };
    let mut new_arr: Option<Arrangement> = None;
    let mut table: Vec<Arc<[f32]>> = Vec::new();
    for (t, track) in arr.tracks.iter().enumerate() {
        for (l, lane) in track.lanes.iter().enumerate() {
            for (c, cl) in lane.clips.iter().enumerate() {
                if cl.follow.is_time() {
                    continue;
                }
                let Some(data) = assets.get(cl.asset as usize).filter(|d| !d.is_empty()) else {
                    continue;
                };
                let alen = data.len() as u64;
                let avail = cl.avail(alen);
                let src_len = avail.min(cl.play_len.unwrap_or(avail));
                if src_len == 0 {
                    continue;
                }
                let start = cl.data_start();
                let segs = map.warp_segments(start, src_len, map.bpm_at(start));
                if segs.iter().all(|s| s.is_identity()) {
                    continue;
                }
                let out_len: u64 = segs.iter().map(|s| s.out_len).sum();
                let baked = bake_warp(cache, data, cl.cut, src_len, &segs);
                if table.is_empty() {
                    table = assets.as_ref().clone();
                }
                let id = table.len() as u32;
                table.push(baked);
                let a2 = new_arr.get_or_insert_with(|| (*arr).clone());
                let c2 = &mut a2.tracks[t].lanes[l].clips[c];
                c2.asset = id;
                c2.cut = 0;
                c2.play_len = cl.play_len.map(|p| p - src_len + out_len);
            }
        }
    }
    let Some(a2) = new_arr else {
        return (assets, arr, len);
    };
    let tbl = Arc::new(table);
    let end = a2.max_end(&|id| tbl.get(id as usize).map(|d| d.len() as u64).unwrap_or(0));
    (tbl, Arc::new(a2), len.max(end))
}

/// v431: bake (or fetch) the warp of `data[cut..cut+src_len]`.
fn bake_warp(
    cache: &std::sync::Mutex<Vec<BakeEntry>>,
    data: &Arc<[f32]>,
    cut: u64,
    src_len: u64,
    segs: &[crate::tempo::WarpSeg],
) -> Arc<[f32]> {
    let mut cache = cache.lock().unwrap();
    if let Some(e) = cache.iter().find(|e| {
        Arc::ptr_eq(&e.src, data) && e.cut == cut && e.src_len == src_len && e.segs == segs
    }) {
        return e.out.clone();
    }
    let pairs: Vec<(u64, u64)> = segs.iter().map(|s| (s.in_len, s.out_len)).collect();
    let a = (cut as usize).min(data.len());
    let b = (a + src_len as usize).min(data.len());
    let out: Arc<[f32]> = Arc::from(crate::sample_edit::warp(&data[a..b], &pairs));
    if cache.len() >= 16 {
        cache.remove(0);
    }
    cache.push(BakeEntry {
        src: data.clone(),
        cut,
        src_len,
        segs: segs.to_vec(),
        out: out.clone(),
    });
    out
}

/// v431: one cached PRESERVE RHYTHM bake (`bake_warp`). Holds the
/// source Arc so its pointer identity can never be recycled under the key.
struct BakeEntry {
    src: Arc<[f32]>,
    cut: u64,
    src_len: u64,
    segs: Vec<crate::tempo::WarpSeg>,
    out: Arc<[f32]>,
}

/// Per-block compact track lists for the mix loop (v0.10 / 128 tracks).
///
/// `entry_mask` marks tracks holding clip windows, `has_midi` + `midi_live`
/// the tracks whose synth is sounding, `chain` the tracks with a non-empty
/// FX chain (their tails must keep decaying), and `vst_mask` the tracks
/// whose chain hosts a plugin. Only these tracks touch the per-sample loop,
/// so CPU scales with ACTIVE tracks, not with the 128-track capacity.
#[derive(Clone, Copy)]
struct MixLists {
    mix: [u16; MAX_LOOPS],
    n_mix: usize,
    acc: [u16; MAX_LOOPS],
    n_acc: usize,
}

/// v1306: one track's place in this block's live-input monitor walk.
#[derive(Clone, Copy, Default)]
struct MonTrack {
    t: usize,
    /// Input gain at the block head and its per-sample step.
    gain: f32,
    gain_step: f32,
    /// Output membership fade (0 -> 1 joining, 1 -> 0 leaving).
    fade: f32,
    fade_step: f32,
    /// Plugin chain: runs block-wise after the sample loop.
    vst: bool,
    /// Last pre-pan chain output: keeps a ringing tail driven.
    pre: (f32, f32),
}

fn build_mix_lists(
    entry_mask: u128,
    has_midi: bool,
    midi_live: &[bool],
    audible: &[bool],
    vst_mask: &[bool],
    chain: &[bool],
    rt_recv: &[bool],
) -> MixLists {
    let mut out = MixLists {
        mix: [0u16; MAX_LOOPS],
        n_mix: 0,
        acc: [0u16; MAX_LOOPS],
        n_acc: 0,
    };
    for t in 0..MAX_LOOPS {
        let is_src = ((entry_mask >> t) & 1) != 0 || (has_midi && midi_live[t]);
        if is_src {
            out.acc[out.n_acc] = t as u16;
            out.n_acc += 1;
        }
        // v253 (§ 4.1): `rt_recv[t]` pulls RECEIVING buses into the mix even
        // with no own material — their chain input is `own×av + received`,
        // so a receive-only bus must run (and fold) like any other node.
        if audible[t] && (vst_mask[t] || chain[t] || is_src || rt_recv[t]) {
            out.mix[out.n_mix] = t as u16;
            out.n_mix += 1;
        }
    }
    out
}

impl Proc {
    /// THE engine entry point EVERY audio backend must call (WINDOWS-PORT
    /// W4; backend contract: `crate::backend`). Processes exactly one RT
    /// block of `n` frames: `midi` carries this block's raw MIDI events
    /// (block-relative sample offset + bytes, arrival order — fully consumed
    /// here), `io` hands out the live input/output slot buffers for this
    /// cycle. Reads the port masks and engine atomics, advances transport,
    /// mixes clips, runs chains, drives recording — all backend-neutral.
    ///
    /// RT contract (unchanged from the old inline `process`): only
    /// `try_lock` table refreshes, no IO, no panics, no allocation beyond
    /// moving each event's bytes into the GUI channel. The backend calls
    /// this from its realtime callback, once per cycle.
    ///
    /// v439: this is the thin COUNT-IN wrapper over `process_block_core`
    /// (the pre-v439 body; with no lead-in pending it is ONE delegating
    /// call, byte-identical output).
    pub fn process_block(
        &mut self,
        n: usize,
        midi: &mut Vec<(u32, Vec<u8>)>,
        io: &dyn crate::backend::BlockIo,
    ) {
        // v439 (count-in): the transport's rising edge consumes a pending
        // lead-in request; its falling edge cancels a running one.
        let on = self.engine.transport_on();
        if on != self.cin_prev_on {
            self.cin_prev_on = on;
            if on {
                self.cin_begin();
            } else {
                self.cin_abort();
            }
        } else if on && self.cin_left == 0 && self.engine.count_in_req.load(Ordering::Relaxed) != 0 {
            // A request raised while the transport was already rolling
            // (arm mid-playback) never counts in — drop it.
            self.engine.count_in_req.store(0, Ordering::Relaxed);
        }
        if self.cin_left == 0 || n == 0 {
            return self.process_block_core(n, midi, io);
        }
        // Lead-in sub-block: the first `head` samples of this block are
        // lead-in (transport held off, clicks on, recorders gated); when the
        // downbeat lands mid-block the REST runs as a normal sub-block over
        // an offset view of the same buffers — the take's first sample is the
        // exact downbeat sample, never rounded to a block edge.
        let head = self.cin_left.min(n as u64) as usize;
        self.cin_midi.clear();
        if head < n {
            // Events arrive time-sorted; the tail leaves `midi` for the
            // second core call below (moved, never reallocated).
            let split = midi.partition_point(|e| (e.0 as usize) < head);
            self.cin_midi.extend(midi.drain(split..));
        }
        self.cin_mode = true;
        self.cin_off = self.cin_total - self.cin_left;
        self.process_block_core(head, midi, io);
        self.cin_mode = false;
        self.cin_left -= head as u64;
        self.engine.count_in_left.store(self.cin_left, Ordering::SeqCst);
        if head < n {
            let h = head as u32;
            midi.extend(self.cin_midi.drain(..).map(|(t, b)| (t - h, b)));
            let tail = CinIo { io, off: head };
            self.process_block_core(n - head, midi, &tail);
        }
    }

    /// v420: pick up a newly published tempo map (try_lock: never blocks).
    fn refresh_tempo_cache(&mut self) {
        let tg = self.engine.tempo_gen();
        if tg != self.tempo_cache_gen {
            if let Ok(m) = self.engine.tempo.try_lock() {
                self.tempo_cache = m.clone();
                self.tempo_cache_gen = tg;
            }
        }
    }

    /// v439: transport rose - turn a pending count-in request into a lead-in
    /// on the grid (tempo + meter) of the section the playhead sits in.
    fn cin_begin(&mut self) {
        let bars = self.engine.count_in_req.load(Ordering::SeqCst);
        if bars == 0 {
            return;
        }
        // v1380: this runs before the block's own cache refresh.
        self.refresh_tempo_cache();
        let lead = crate::tempo::metro::MetroGrid::lead_in_for(
            self.tempo_cache.as_deref(),
            self.sr,
            self.engine.metro_bpm.load(Ordering::Relaxed),
            self.engine.metro_sub.load(Ordering::Relaxed),
            self.engine.metro_num.load(Ordering::Relaxed),
            self.engine.pos(),
            bars,
        );
        self.cin_lead = lead;
        self.cin_total = lead.len_samples();
        self.cin_left = self.cin_total;
        self.cin_key = -1;
        // Publish the lead-in BEFORE clearing the request: a GUI reader
        // always sees one of them set (no gap for a stamped note).
        self.engine.count_in_left.store(self.cin_left, Ordering::SeqCst);
        self.engine.count_in_req.store(0, Ordering::SeqCst);
    }

    /// v439: transport fell - a running lead-in dies with it.
    fn cin_abort(&mut self) {
        self.engine.count_in_req.store(0, Ordering::Relaxed);
        if self.cin_left != 0 {
            self.cin_left = 0;
            self.engine.count_in_left.store(0, Ordering::SeqCst);
        }
    }

    /// The per-block body (pre-v439 `process_block`); see the wrapper above.
    fn process_block_core(
        &mut self,
        n: usize,
        midi: &mut Vec<(u32, Vec<u8>)>,
        io: &dyn crate::backend::BlockIo,
    ) {
        // v32 R7: one block in units of per-sample step.
        let inv_n = if n > 0 { 1.0 / n as f32 } else { 0.0 };

        // --- v32 live MIDI feed state for this block ----------------------
        // The bound-message snapshot refreshes like every other table
        // (try_lock + generation). The target set is every SELECTED track —
        // the same rule the audio monitor follows — PLUS every track
        // armed for MIDI recording: the player must hear the take they are
        // laying down. Raw messages stay on the UI channel regardless:
        // bindings, the recorder and the monitor keep seeing everything.
        let bg = self.engine.midi_bound_gen();
        if bg != self.bound_gen {
            if let Ok(b) = self.engine.midi_bound.try_lock() {
                self.bound_cache = b.clone();
                self.bound_gen = bg;
            }
        }
        let midi_live_on = self.engine.midi_live();
        let mut live_mask: u128 = 0;
        if midi_live_on {
            live_mask = self.engine.selection_mask();
            for t in 0..MAX_LOOPS {
                if self.engine.midi_rec_arm(t) {
                    live_mask |= 1u128 << t;
                }
            }
        } else {
            self.live_routes.clear();
        }
        // v33: live messages staged but NOT rendered last cycle (idle
        // early-return, zero-length block, gate flipped off between
        // cycles) carry over instead of evaporating: their samples are
        // already in the past, so they fire at the head of this cycle,
        // in the order they arrived. (Consumption/clear moved into
        // `render_midi_block` — whoever renders the events clears them.)
        for e in self.live_ev.iter_mut() {
            e.0 = 0;
        }
        // MIDI: copy events out (bounded channel; count drops if the GUI is slow).
        let off_cap = n.saturating_sub(1);
        // v42/MPE: read once per block — bend/poly-AT ride the port only
        // when the user opted into MPE (classic single-channel rigs stay
        // byte-for-byte in the legacy behavior).
        let mpe_on = self.engine.mpe();
        // Consume the block's MIDI events in arrival order. The backend shim
        // already materialized them (one owned `Vec<u8>` per event — exactly
        // what the old inline `e.bytes.to_vec()` allocated); here the bytes
        // move on into the GUI channel unchanged.
        for (etime, bytes) in midi.drain(..) {
            // v32: stage the message for the track synths too. Bound
            // messages are CONTROL TRAFFIC (they drive bindings; the
            // recorder has always had the same rule) and never feed a
            // synth; the held-key count keeps a physically held key
            // ringing across event-free blocks.
            if live_mask != 0 {
                if let Some((kind, ch, d1, d2)) = live_event_kind(&bytes) {
                    if (kind < 4 || mpe_on) && !self.bound_cache.claims(kind, ch, d1) {
                        let msg = (kind, ch, d1, d2);
                        let to = self.live_routes.route(msg, live_mask, &mut self.live_notes);
                        if self.live_ev.len() < 1024 {
                            let off = (etime) as usize;
                            self.live_ev.push((off.min(off_cap), kind, ch, d1, d2, to));
                        }
                    }
                }
            }
            if self.tx.try_send(Evt::Midi(RawMidiMsg { bytes })).is_err() {
                self.midi_drops.fetch_add(1, Ordering::Relaxed);
            }
        }

        if n == 0 {
            return;
        }

        let in_mask = self.mask_in.load(Ordering::Relaxed);
        let out_mask_l = self.mask_out_l.load(Ordering::Relaxed);
        let out_mask_r = self.mask_out_r.load(Ordering::Relaxed);

        // --- engine snapshot for this cycle (atomics read once per block) ---
        // v439: a count-in sub-block runs with the transport held OFF (the
        // playhead and every clip stand still) while its clicks play.
        let transport = self.engine.transport_on() && !self.cin_mode;
        let seek = self.engine.take_seek();
        let proj_len = self.engine.proj_len().max(1);
        // v37 R5: while ANY recorder is armed the transport never
        // wraps its loop (a LOOP take is the exception — it WANTS the
        // wraps), so the take window is whatever the user records;
        // truncating at content length made "MIDI records only 1 bar".
        let rec_open = self.engine.recording();
        // v42: a LOOP take WANTS the timeline to keep wrapping — each wrap
        // commits one pass, so recording must not suspend the loop.
        let looprec_open = (0..MAX_LOOPS)
            .any(|t| self.engine.rec_state_of(t) == TR_REC && self.engine.rec_is_loop(t));
        let looping = self.engine.loop_tl() && (!rec_open || looprec_open);

        // Project snapshots: refresh Arcs when a generation moved (try_lock —
        // never blocks on the manager thread). Swapping the Arrangement also
        // re-derives nothing else; clip windows are rebuilt per block anyway.
        let ag = self.engine.arr_gen();
        if ag != self.arr_cache_gen {
            if let Ok(a) = self.engine.arr.try_lock() {
                self.arr = a.clone();
                self.arr_cache_gen = ag;
            }
        }
        let asg = self.engine.assets_gen();
        if asg != self.assets_cache_gen {
            if let Ok(a) = self.engine.assets.try_lock() {
                self.assets = a.clone();
                self.assets_cache_gen = asg;
            }
        }
        // v229 (OPT-R2): the clip-xf pair table Arc-swap. `set_project`
        // (manager thread) built it and bumped its gen LAST (assets →
        // arr → table), so whenever the gen moved, the engine already
        // carries the matching snapshots; the guard twin
        // `xf_table_swap_ok` additionally defers the swap until OUR
        // snapshots have caught up. RT cost: a few atomic loads plus an
        // Arc clone on edit frames — no scan, no allocation.
        let tg = self.engine.xf_table_gen();
        if xf_table_swap_ok(
            tg,
            self.xf_table_gen,
            self.engine.arr_gen(),
            self.arr_cache_gen,
            self.engine.assets_gen(),
            self.assets_cache_gen,
        ) {
            if let Ok(tab) = self.engine.xf_table.try_lock() {
                self.xf_table = tab.clone();
                self.xf_table_gen = tg;
            }
        }
        // v219 (CLIP-XF): per-track curve table (try_lock + gen swap — the
        // RT can never block on the UI thread).
        let cxg = self.engine.clip_xf_gen();
        if cxg != self.xf_cfg_gen {
            if let Ok(c) = self.engine.clip_xf.try_lock() {
                self.xf_cfg = c.clone();
                self.xf_cfg_gen = cxg;
            }
        }
        let sg = self.engine.synths_gen();
        if sg != self.synths_cache_gen {
            if let Ok(s) = self.engine.synths.try_lock() {
                self.synths_cache = s.clone();
                self.synths_cache_gen = sg;
                self.dflt_synth = self
                    .engine
                    .default_synth
                    .try_lock()
                    .ok()
                    .and_then(|d| d.clone());
            }
        }
        // v46: poly copy rows ride the same gen-swap discipline.
        let pg = self.engine.poly_gen();
        if pg != self.poly_cache_gen {
            if let Ok(p) = self.engine.poly_voices.try_lock() {
                self.poly_cache = p.clone();
                self.poly_cache_gen = pg;
            }
        }
        self.refresh_tempo_cache();
        let mg = self.engine.midi_gen();
        if mg != self.midi_cache_gen {
            if let Ok(m) = self.engine.midi.try_lock() {
                self.midi_cache = m.clone();
                self.midi_cache_gen = mg;
                // v167: curve windows ride the same gen swap (derived,
                // cheap, user-edit-rate only — the RT block reads the
                // cached table with a binary search, zero allocation).
                self.curve_regions = m
                    .iter()
                    .map(|p| p.as_ref().map(|p| p.curve_regions()).unwrap_or_default())
                    .collect();
            }
        }
        let ag = self.engine.auto_gen();
        if ag != self.auto_cache_gen {
            if let Ok(a) = self.engine.auto.try_lock() {
                self.auto_cache = a.clone();
                self.auto_cache_gen = ag;
            }
        }
        // Pick up edited effect chains (user action only; try_lock so the
        // audio path can never block on the manager thread).
        let fxg = self.engine.fx_gen();
        if fxg != self.fx_cache_gen {
            // v272: the master chain rides the SAME generation — one
            // refresh guard picks up both tables. Both locks are only
            // ever held for a clone by the manager thread (set_track_fx /
            // set_master_fx), so a lost try_lock simply defers the pair
            // to the next block — never a stale combination.
            if let (Ok(tb), Ok(m)) =
                (self.engine.fx.try_lock(), self.engine.master_fx.try_lock())
            {
                self.fx_cache = tb.clone();
                self.fx_cache_gen = fxg;
                self.fx_rt = seed_fx_rt(&self.fx_cache[..]);
                self.master_fx_cache = Arc::new(m.clone());
                self.master_fx_rt = seed_fx_rt(std::slice::from_ref(&*self.master_fx_cache))
                    .into_iter()
                    .next()
                    .unwrap_or_default();
                self.master_active = !self.master_fx_cache.is_empty();
                // Stamp the chain reaper (see `Engine::drain_vst_held`): the
                // displaced chain died right here, but every VST entry it
                // held also lives in `vst_held`, so no plugin destructor ran
                // on this thread — the UI may now collect them.
                let vg = self.engine.vst_gen();
                self.engine.vst_refreshed.store(vg, Ordering::Relaxed);
            }
        }
        // Asset preview: refresh the audition buffer on a generation change
        // (restarts its read cursor) and mirror the play flag every block —
        // the RT side clears the flag itself when a buffer runs out.
        let pvg = self.engine.preview_gen();
        if pvg != self.preview_cache_gen {
            let snap = self.engine.preview_snapshot();
            // Cursors are keyed by voice id: a new voice joins without
            // rewinding the ones already playing, and stopped voices lose
            // their cursor.
            let mut curs = std::mem::take(&mut self.preview_curs);
            curs.retain(|(vid, _)| snap.iter().any(|(v, _, _)| v == vid));
            for (vid, _, _) in snap.iter() {
                if !curs.iter().any(|(v, _)| v == vid) {
                    curs.push((*vid, 0));
                }
            }
            self.preview_curs = curs;
            self.preview = snap;
            self.preview_cache_gen = pvg;
        }
        self.preview_live =
            self.engine.preview_on.load(Ordering::Relaxed) != 0 && !self.preview_curs.is_empty();

        // Per-track output trim (volume x gain, linear) snapshotted once per
        // cycle; applied to each clip's PLAYBACK contribution only, so the
        // mix level rides the slider while recorded takes stay at raw input.
        let mut amp = [1.0f32; MAX_LOOPS];
        // Equal-power pan gains per track, snapshotted with the trim.
        let mut pgl = [F1S2; MAX_LOOPS];
        let mut pgr = [F1S2; MAX_LOOPS];
        // Tracks whose clips can sound at all this cycle: sounding (play)
        // AND not recording... (takes are raw — capture ignores the mix).
        let mut audible = [false; MAX_LOOPS];
        for (t, a) in amp.iter_mut().enumerate() {
            *a = f32::from_bits(self.engine.vol[t].load(Ordering::Relaxed))
                * f32::from_bits(self.engine.trk_gain[t].load(Ordering::Relaxed));
            let (l, r) = pan_gains(f32::from_bits(self.engine.pan[t].load(Ordering::Relaxed)));
            pgl[t] = l;
            pgr[t] = r;
            audible[t] = transport && self.engine.track_on(t);
        }

        // Input monitoring follows the track SELECTION (v1306): each
        // member's gain x volume, effect chain and pan shape its own copy
        // of the live pass-through (takes capture the raw, unprocessed
        // `src_in`). The gain ramps like every other multiplier (v32 R7).
        // Joining or leaving fades the track's whole OUTPUT over one block,
        // so a tail still ringing in its chain cannot click.
        let selection = self.engine.selection_mask();
        let monitor_on = self.engine.monitor_on.load(Ordering::Relaxed);
        let mut mon_list = [MonTrack::default(); MAX_LOOPS];
        let mut n_mon = 0usize;
        let mut rest = selection | self.mon_mask;
        while rest != 0 {
            let t = rest.trailing_zeros() as usize;
            rest &= rest - 1;
            let was = self.mon_mask & (1u128 << t) != 0;
            let is = selection & (1u128 << t) != 0;
            // Settings → live input monitoring off targets silence.
            let target = if monitor_on { amp[t] } else { 0.0 };
            let from = if was { self.mon_env[t] } else { target };
            let to = if is { target } else { from };
            self.mon_env[t] = to;
            let fade = if was { 1.0 } else { 0.0 };
            let fade_to = if is { 1.0 } else { 0.0 };
            mon_list[n_mon] = MonTrack {
                t,
                gain: from,
                gain_step: (to - from) * inv_n,
                fade,
                fade_step: (fade_to - fade) * inv_n,
                ..MonTrack::default()
            };
            n_mon += 1;
        }
        self.mon_mask = selection;

        // Compact list of recording tracks: the sample loop iterates only
        // these instead of all MAX_LOOPS slots per sample.
        let st_now: [u8; MAX_LOOPS] =
            core::array::from_fn(|i| self.engine.rec_state[i].load(Ordering::Relaxed));
        let mut rec_tracks: [u8; MAX_LOOPS] = [0u8; MAX_LOOPS];
        let mut nrec = 0usize;
        // v42 "p": tracks whose running take is a PREVIEW take capture the
        // track bus later (post-FX), not the raw input — so they leave the
        // input-capture list. Preview follows the transport: with the
        // transport stopped it captures nothing, and the moment the
        // transport stops with a preview running, the take commits itself.
        let mut pv_mask: u128 = 0;
        // v42: tracks whose live take is a loop take (pass commits on wrap).
        let mut loop_mask: u128 = 0;
        // v172: tracks whose live take is a PLAIN audio take: they capture
        // per DEVICE in the fan table (one shared cursor for one run)
        // instead of the summed dry input into their per-track buffer.
        let mut fan_now: u128 = 0;
        for (t, &s) in st_now.iter().enumerate() {
            if s != self.prev_rec[t] {
                self.rec_full &= !(1u128 << t);
                self.prev_rec[t] = s;
                // A freshly armed take has not seen the transport run yet.
                if s == TR_REC && self.engine.rec_is_preview(t) {
                    self.pv_seen = false;
                }
            }
            if s == TR_REC {
                if self.engine.rec_is_preview(t) {
                    pv_mask |= 1u128 << t;
                    // v1305: a preview take ships the per-track buffer even
                    // after a fan take ran on this track.
                    self.engine.fan_live[t].store(false, Ordering::Relaxed);
                } else {
                    rec_tracks[nrec] = t as u8;
                    nrec += 1;
                    if self.engine.rec_is_loop(t) {
                        loop_mask |= 1u128 << t;
                        // v172: preview/loop takes ride the legacy per-track
                        // path — this flag is what makes the manager stop
                        // path copy the per-track buffer for them.
                        self.engine.fan_live[t].store(false, Ordering::Relaxed);
                    } else {
                        fan_now |= 1u128 << t;
                    }
                }
            }
        }
        // v172: shared fan-run bookkeeping. A run starts with the first fan
        // arm after an idle gap (cursor at 0, connected slots snapshotted —
        // the INPUTS selection is LOCKED for the whole run). Every arm
        // takes its own start offset (+ the latency-compensation skip, same
        // contract as rec_sample's per-take skip). All RT-written.
        for t in 0..MAX_LOOPS {
            let on = fan_now & (1u128 << t) != 0;
            if on && !self.prev_fan[t] {
                if !self.dev_run {
                    self.dev_run = true;
                    self.engine.dev_len.store(0, Ordering::Relaxed);
                    self.engine
                        .fan_mask
                        .store(in_mask & ((1u64 << MAX_SLOTS) - 1), Ordering::Relaxed);
                }
                let skip = self.engine.latency_samples().min(LOOP_CAP);
                self.engine.fan_start[t].store(
                    self.engine.dev_len_of().saturating_add(skip).min(LOOP_CAP),
                    Ordering::Relaxed,
                );
                self.engine.fan_live[t].store(true, Ordering::Relaxed);
            }
            self.prev_fan[t] = on;
        }
        // v172: the shared cursor hit capacity — end every rolling fan take
        // (parity with rec_sample's per-track capacity stop). The claim ship
        // path reads the frozen cursor behind this.
        if self.dev_run && self.engine.dev_len_of() >= LOOP_CAP {
            for t in 0..MAX_LOOPS {
                if fan_now & (1u128 << t) != 0 {
                    self.engine.rec_state[t].store(TR_IDLE, Ordering::Relaxed);
                    self.engine.mark_take_pending(t);
                }
            }
            self.dev_run = false;
            fan_now = 0;
        }
        // v172: the last fan take ended (manager stop) — freeze the cursor
        // for the quiesced copy.
        if self.dev_run && fan_now == 0 {
            self.dev_run = false;
        }
        let any_rec = nrec > 0;
        // v42: a loop take ends with the transport — the last pass commits
        // like any other take and the loop flags are cleared for good.
        if loop_mask != 0 && !transport && !self.cin_mode {
            for t in 0..MAX_LOOPS {
                if loop_mask & (1u128 << t) != 0 {
                    self.engine.stop_rec_loop(t);
                    self.lr_restart[t] = u64::MAX;
                    if self.engine.rec_state_of(t) == TR_REC {
                        self.engine.rec_state[t].store(TR_IDLE, Ordering::Relaxed);
                        self.engine.mark_take_pending(t);
                    }
                }
            }
            loop_mask = 0;
        }
        if pv_mask != 0 {
            if transport {
                self.pv_seen = true;
            } else if self.pv_seen {
                // Transport actually ran since arming — end every preview
                // take now: TR_IDLE + hand the buffer to the manager.
                for t in 0..MAX_LOOPS {
                    if pv_mask & (1u128 << t) != 0 {
                        self.engine.rec_state[t].store(TR_IDLE, Ordering::Relaxed);
                        self.engine.mark_take_pending(t);
                    }
                }
                self.pv_seen = false;
                pv_mask = 0;
            }
        }
        let pv_mask = if transport { pv_mask } else { 0 };
        let any_pv = pv_mask != 0;

        // v95 (sc-3): union of all send masks — a track with clips that
        // keys SOME chain keeps its clip windows even when muted/stopped,
        // so this must gate clip_sound (and the idle return below) too.
        let sc_src_any = self.engine.sc_src_mask();
        let clip_sound = transport
            && self.arr.tracks.iter().enumerate().any(|(t, tr)| {
                let has_clips = tr.lanes.iter().any(|l| !l.clips.is_empty());
                has_clips && (self.engine.track_on(t) || (sc_src_any >> t) & 1 != 0)
            });
        // v32 R7: a release ramp from the previous block still running:
        // the mix must keep producing (fading) even though the gates
        // below already closed. The mask doubles as the "collect windows
        // even when muted" override for the fade blocks.
        let env_mask: u128 = (0..MAX_LOOPS).fold(0u128, |m, t| {
            if self.amp_env[t].abs() > 1e-4 {
                m | (1u128 << t)
            } else {
                m
            }
        });
        let env_held = env_mask != 0;
        let metro_on = self.engine.metro().0;
        if in_mask == 0
            && (out_mask_l | out_mask_r) == 0
            && !any_rec
            && !clip_sound
            && !env_held
            && !metro_on
            && !self.cin_mode
            && !self.preview_live
            && !self.aud_pv_any
            // v50 R3: a pending seek must still run one block even with
            // nothing connected — else the consumed seek never lands (the
            // playhead would freeze while stopped) and automation could
            // never follow it.
            && seek.is_none()
        {
            // v1279: an open drum plot still needs a clock to fall silent.
            if let Some((request, _)) = self.engine.preview_output.target() {
                self.engine.preview_output.publish(request, &[], n);
            }
            return; // nothing connected, nothing playing: idle
        }

        // --- transport position for this block ------------------------------
        let prev_pos = self.pos;
        if let Some(p) = seek {
            // v456: same SEEK_MAX sanity bound as `Engine::seek_to` — RT
            // must not re-clamp a legal placement (no project-end cap).
            self.pos = p.min(SEEK_MAX);
        }
        if seek.is_some() {
            // A jump in the timeline: nothing that was ringing still applies.
            // v416: every EDO voice table forgets its (now dead) notes.
            self.edo_res.iter_mut().for_each(EdoRes::clear_voices);
            self.aud_i_res.iter_mut().for_each(EdoRes::clear_voices);
            self.aud_p_res.clear_voices();
            for inst in self.synths_cache.iter().flatten() {
                inst.all_off();
            }
            // Poly lanes play separate instances, not the live track binding.
            for (t, row) in self.poly_cache.iter().enumerate() {
                if self.engine.poly_on(t) {
                    for inst in row.iter().flatten() {
                        inst.all_off();
                    }
                }
            }
            if let Some(d) = &self.dflt_synth {
                d.all_off();
            }
            // Sustain bookkeeping dies with the old timeline position.
            for t in 0..MAX_LOOPS {
                self.midi_sustain[t] = false;
                self.midi_quiet[t] = 0;
                self.midi_ring_to[t] = 0;
            }
            // v33: staged live messages belong to the abandoned position.
            self.live_ev.clear();
            self.note_routes.release_all = true;
            // Plugin buffers/rings in every chain: drop stale audio.
            for tf in self.fx_cache.iter() {
                for s in tf.slots() {
                    if let FxKind::Vst(e) = &s.kind {
                        e.flush();
                    }
                }
            }
            // v272: the master chain joins the flush (structurally
            // script-only in v272 — the arm is cheap insurance for the
            // follow-up that hosts plugins on the master bus).
            for s in self.master_fx_cache.slots() {
                if let FxKind::Vst(e) = &s.kind {
                    e.flush();
                }
            }
        }
        let mut p0 = self.pos;
        // Does the clock advance this block? ONLY the transport moves the
        // playhead — a bare metronome run ticks on its own free-running
        // clock (`metro_clock`) and must leave the (always-visible)
        // playhead exactly where it is. Stop means stop.
        let advance = transport;
        // The active loop region (samples): a looping transport wraps from
        // `ls` back at `le`. Degenerate requests fall back to the whole
        // project (`le = 0` means "the project end").
        let (ls, le) = clamp_loop_region(
            self.engine.loop_region().0,
            self.engine.loop_region().1,
            proj_len,
        );
        // End handling: a looping transport clips the block at the region
        // end (wrapped after the sample loop); a non-looping one has no end
        // to clip at.
        // v474 (t_976d90b8): a non-looping transport has NO implicit end —
        // it rolls on past the project end (silence from clips, the
        // metronome keeps clicking) until the user presses STOP.
        let mut block_n = n;
        if advance && looping {
            // Playhead outside the region (a handle dragged under it, or a
            // seek beyond it): re-enter at the region start.
            if p0 < ls || p0 >= le {
                p0 = ls;
                self.pos = ls;
            }
            if p0.saturating_add(n as u64) > le {
                block_n = (le - p0) as usize;
            }
        }

        // Build this block's clip windows over [p0, p0 + block_n). The list
        // lives in a local (taken out of self) so the sample loop below can
        // call `&mut self` effect code while iterating it.
        // v229: the pair table was Arc-swapped in the snapshot section.
        let mut entries = std::mem::take(&mut self.clip_buf);
        entries.clear();
        if clip_sound || env_held {
            // v790: per-track look-ahead = the chain's reported plugin
            // latency, for tracks whose pre-chain sum nobody else taps.
            let lead = self.pdc_leads(sc_src_any);
            let wrap = if advance && looping { (ls, le) } else { (0, 0) };
            self.collect_clips(p0, block_n, env_mask, sc_src_any, (&lead, wrap), &mut entries);
        }
        // MIDI pattern clips of this block, rendered per track through the
        // track's synth into `midi_scratch` (mixed in the sample loop).
        // v32: ALWAYS called now — even with the transport stopped it
        // renders the live keyboard feed (that call is how playing a synth
        // works while the timeline stands still).
        // --- v38 R1: audition voices --------------------------------------
        // Refresh like every preview table (gen check + snapshot), then
        // advance the pool with the block clock and stage due events.
        // Voices run whether the transport runs or not — the roll
        // auditions a patch precisely while the timeline stands still.
        let ag = self.engine.aud_gen.load(Ordering::Relaxed);
        if ag != self.aud_seen_gen {
            self.aud_seen_gen = ag;
            let snap = self.engine.audition_snapshot();
            // A replaced/stopped pool may leave held notes mid-voice:
            // those tracks get an all-notes-off (queued for the render).
            // v40: only voices actually LEAVING the pool — survivors now
            // keep their cursors (no rewind/replay), and their pending
            // held notes are still live, not orphans.
            for (req, cur) in self.aud.iter() {
                if snap.iter().any(|r| r.vid == req.vid) {
                    continue;
                }
                let pend = aud_pending(req.ev.as_ref(), *cur);
                // v1520: a live-instance voice may leave a pedal or wheel
                // engaged with no note held, so release it regardless.
                if req.inst.is_none() && req.track < MAX_LOOPS {
                    let left = aud_leftovers(req.ev.as_ref(), *cur);
                    aud_queue_release(&mut self.aud_release, req.track, &left);
                }
                if pend == 0 {
                    continue;
                }
                match (&req.inst, req.track < MAX_LOOPS) {
                    // v46 copy voice: its OWN instance dies, never a track
                    // synth — all_off kills the held notes on the copy.
                    (Some(h), true) => {
                        h.all_off();
                        self.aud_i_res[req.track].clear_voices();
                        let t = req.track;
                        self.aud_iheld[t] -= pend.min(self.aud_iheld[t].max(0));
                    }
                    (Some(h), false) => {
                        h.all_off();
                        self.aud_p_res.clear_voices();
                        self.aud_pv_held -= pend.min(self.aud_pv_held.max(0));
                    }
                    // Live-instance voice: released note by note above;
                    // an all-off would cut the clips' notes.
                    (None, true) => {
                        self.aud_held[req.track] -= pend.min(self.aud_held[req.track].max(0));
                    }
                    (None, false) => {
                        if let Some(h) = &self.aud_pv_inst {
                            h.all_off();
                        }
                        self.aud_p_res.clear_voices();
                        self.aud_pv_held -= pend.min(self.aud_pv_held.max(0));
                    }
                }
            }
            // v40: preserve per-voice cursors keyed by vid — a new voice
            // joining used to reseed EVERY voice at 0, replaying still
            // running auditions from the top on every click (the roll
            // preview "wall of sound").
            // v46: THE STUCK-NOTE SWEEP. A held note-outlives its voice
            // object (the stream ends at note-on; the held COUNT carries
            // the sustain), so the leave-the-pool loop above can never see
            // it — on STOP (empty snapshot) every held note of EVERY kind
            // — legacy track synth, headless copy, default-slot piano —
            // must die here, or its instance rings until the next loud
            // event (the reported "stuck on until you preview something
            // else"). All-off, then zero the books.
            if snap.is_empty() {
                for t in 0..MAX_LOOPS {
                    self.aud_held[t] = 0;
                    // v250: a gated retire block can leave a staged-but-
                    // never-delivered row behind (see aud_any below); the
                    // rows are owned by `aud_mask`, so zeroing the mask
                    // WITHOUT clearing the rows makes the orphan
                    // untracked — the next audition then appends behind
                    // it and re-releases its fresh voice (the v100/v106
                    // silent-second-round bug). Clear every row the mask
                    // forgets here.
                    self.aud_block[t].clear();
                    self.aud_iblock[t].clear();
                    if self.aud_iheld[t] > 0 || self.aud_isus[t] {
                        if let Some(h) = &self.aud_iinst[t] {
                            h.all_off();
                        }
                        self.aud_i_res[t].clear_voices();
                        self.aud_iinst[t] = None;
                        self.aud_iheld[t] = 0;
                        self.aud_isus[t] = false;
                        self.aud_iquiet[t] = 0;
                    }
                }
                if self.aud_pv_held > 0 || self.aud_pv_sus {
                    if let Some(h) = &self.aud_pv_inst {
                        h.all_off();
                    }
                    self.aud_p_res.clear_voices();
                }
                self.aud_pv_held = 0;
                self.aud_pv_sus = false;
                self.aud_pv_quiet = 0;
                self.aud_pv_inst = None;
                self.aud_pblock.clear();
                self.aud_mask = 0;
            }
            let old = std::mem::take(&mut self.aud);
            self.aud = snap
                .iter()
                .map(|r| {
                    let cur = old
                        .iter()
                        .find(|(q, _)| q.vid == r.vid)
                        .map(|(_, c)| *c)
                        .unwrap_or(0);
                    (r.clone(), cur)
                })
                .collect();
        }
        {
            // Clear last block's rows first (bounded by aud_mask).
            let mut m = self.aud_mask;
            while m != 0 {
                let t = m.trailing_zeros() as usize;
                m &= m - 1;
                if t < MAX_LOOPS {
                    self.aud_block[t].clear();
                    self.aud_iblock[t].clear();
                }
            }
            self.aud_mask = 0;
            self.aud_pblock.clear();
        }
        self.stage_aud_releases();
        let nn = n as u64;
        let off_cap = (n.saturating_sub(1)) as u64;
        let mut i = 0usize;
        while i < self.aud.len() {
            let (req, cur) = &mut self.aud[i];
            let end = cur.saturating_add(nn);
            let mut done = true;
            // v295: was every event of this voice already staged BEFORE
            // this block? (a held note's voice is "retired" after block 1)
            let was_done = req.ev.last().is_none_or(|e| e.0 < *cur);
            // v46: route this voice's due events to its row — the default
            // pseudo-slot (`AUD_PV`), a track's headless-COPY row, or the
            // legacy live-track row. Only copy/PV voices re-arm their
            // instance slot (the row renders through whatever it names).
            let pv = req.track >= MAX_LOOPS;
            let copy = !pv && req.inst.is_some();
            if pv {
                if req.inst.is_some() {
                    self.aud_pv_inst = req.inst.clone();
                }
            } else if copy {
                self.aud_iinst[req.track] = req.inst.clone();
            }
            // v1630: a released key's note-offs follow its note-ons through
            // the same row, AUD_MIN_MS after the start at the earliest.
            let released = req.vid <= self.engine.aud_rel.load(Ordering::SeqCst) && aud_held_key(req);
            let off_at = (self.sr as u64 * AUD_MIN_MS / 1000).max(*cur);
            let offs = req.ev.iter().filter(|_| released).map(|e| (off_at, 0, e.2, e.3, 0));
            for (off, kind, ch, d1, d2) in req.ev.iter().copied().chain(offs) {
                if off >= end {
                    done = false;
                    break; // sorted: everything past is future
                }
                if off >= *cur {
                    let o = (off - *cur).min(off_cap) as usize;
                    if pv {
                        if self.aud_pblock.len() < 1024 {
                            self.aud_pblock.push((o, kind, ch, d1, d2));
                            match kind {
                                3 => self.aud_pv_held += 1,
                                0 => self.aud_pv_held = (self.aud_pv_held - 1).max(0),
                                _ => {}
                            }
                        }
                    } else if copy {
                        let t = req.track;
                        if self.aud_iblock[t].len() < 1024 {
                            self.aud_iblock[t].push((o, kind, ch, d1, d2));
                            match kind {
                                3 => self.aud_iheld[t] += 1,
                                0 => self.aud_iheld[t] = (self.aud_iheld[t] - 1).max(0),
                                _ => {}
                            }
                            self.aud_mask |= 1u128 << t;
                        }
                    } else {
                        let t = req.track.min(MAX_LOOPS - 1);
                        self.aud_tail |= 1u128 << t;
                        if self.aud_block[t].len() < 1024 {
                            self.aud_block[t].push((o, kind, ch, d1, d2));
                            match kind {
                                3 => self.aud_held[t] += 1,
                                0 => self.aud_held[t] = (self.aud_held[t] - 1).max(0),
                                _ => {}
                            }
                            self.aud_mask |= 1u128 << t;
                        }
                    }
                }
            }
            *cur = end;
            if end >= self.sr as u64 * AUD_MIN_MS / 1000 {
                self.engine.aud_ripe.fetch_max(req.vid, Ordering::SeqCst);
            }
            // The roll playhead follows the YOUNGEST voice (last added);
            // a retired held voice no longer advances it.
            if !was_done {
                self.engine.aud_pos.store(*cur, Ordering::Relaxed);
            }
            // v295 (card t_26d68e96): a voice whose stream ENDS on an
            // unreleased note-on (the roll's press-and-hold audition) must
            // stay in `aud` until it LEAVES the pool — the generation
            // handler above is the only place that all-offs a replaced
            // voice's held note, and it can only see voices in `aud`.
            // Dropping it here let a stop+play swap inside ONE UI frame
            // (hold-drag to another pitch) skip the sweep, so the old
            // pitch kept ringing on the shared copy under the new one
            // ("C sounds as Bb"). Staging is unaffected: every event is
            // behind the cursor, so nothing re-stages.
            if released && done {
                self.aud.remove(i); // v1630: its note-offs are staged
            } else if aud_voice_retired(done, req.ev.as_ref(), *cur) {
                if req.inst.is_none() && req.track < MAX_LOOPS {
                    let left = aud_leftovers(req.ev.as_ref(), *cur);
                    aud_queue_release(&mut self.aud_release, req.track, &left);
                }
                self.aud.remove(i);
            } else {
                i += 1;
            }
        }
        // v1520: preview note-offs leave notes the keyboard or a clip holds.
        let mut rows = self.aud_mask;
        while rows != 0 {
            let t = rows.trailing_zeros() as usize;
            rows &= rows - 1;
            if !self.aud_block[t].iter().any(|e| e.1 == 0) {
                continue;
            }
            let mut row = std::mem::take(&mut self.aud_block[t]);
            row.retain(|&(_, kind, ch, d1, _)| kind != 0 || !self.live_note_held(t, ch, d1, p0));
            self.aud_block[t] = row;
        }
        if self.aud.is_empty()
            && !self.aud_held.iter().any(|h| *h > 0)
            && !self.aud_iheld.iter().any(|h| *h > 0)
            && self.aud_pv_held <= 0
        {
            // aud_on flips off only after OUR generation actually drained
            // — a voice staged the same frame stays armed (A3's stop
            // races resolved).
            if self.engine.aud_gen.load(Ordering::Relaxed) == self.aud_seen_gen
                && self.engine.aud_on.load(Ordering::Relaxed)
            {
                self.engine.aud_on.store(false, Ordering::Relaxed);
                // v40: the engine-side audition pool still holds retired
                // voices — arm the UI retire pass (mirrors preview_drained).
                self.engine.aud_drained.store(true, Ordering::Relaxed);
            }
        }
        // A voice whose every event is staged can already have retired
        // while its tail decays; aud_on stays true until the pool drains,
        // then the roll's stop button flips back on the next UI frame.
        self.host_tp_instr = self.host_tp_for(&self.sync_for(p0, transport));
        let has_midi = self.render_midi_block(p0, block_n, midi_live_on);
        // Observe the final per-track synth sum (including poly voices and
        // track audition) before clips, gain, routing or effects can touch it.
        if let Some((request, t)) = self.engine.synth_output.target() {
            let samples = if self.midi_live[t] {
                &self.midi_scratch[t][..block_n]
            } else {
                &[]
            };
            // A loop boundary can shorten the rendered span; clock the rest
            // of the block as silence, like the mix below.
            self.engine.synth_output.publish(request, samples, n);
        }
        if has_midi {
            // A track whose synth is sounding is audible even when the
            // transport is stopped: the live feed rides the track's own
            // chain × gain × volume × pan, exactly like its clips.
            // v95 (sc-3): a MUTED sidechain source may now be rendered
            // purely for its key (dedicated instances) — rendering alone
            // must not promote it into the mix. Only play-on tracks or
            // audition targets (v38: audition answers on ANY track) keep
            // the promotion.
            for (t, a) in audible.iter_mut().enumerate() {
                *a |= self.midi_live[t]
                    && (self.engine.track_on(t)
                        || (((self.aud_mask | self.aud_tail) >> t) & 1) != 0
                        || self.aud_held[t] > 0);
            }
        }
        // v1520: an audition tail ends with the instance's sustain.
        let mut tails = self.aud_tail;
        while tails != 0 {
            let t = tails.trailing_zeros() as usize;
            tails &= tails - 1;
            // A shared instance keeps its sustain on the owning strip.
            let shared = self.midi_sustain.get(self.owner[t] as usize) == Some(&true);
            if !self.midi_sustain[t] && !shared && self.aud_held[t] <= 0 {
                self.aud_tail &= !(1u128 << t);
            }
        }

        // --- automation assets (v0.11 R5) --------------------------------
        // Control-rate pass: every automation clip sounding at this block's
        // start position writes its ABSOLUTE curve value once, overriding
        // the manual control it targets (a curve wins over the knob it
        // rides while it sounds). Plugin-parameter targets
        // land directly on the live instances' atomics.
        // v34 R11: STOPPING keeps the last automation pass — a pause one
        // sample past an automation clip must not snap every automated
        // knob back. v50 R3: a SEEK runs the pass too even with the
        // transport stopped — automation follows the playhead at all
        // times, so scrubbing onto/over/off a curve applies its values
        // exactly where the (stationary) playhead now sits.
        if transport || seek.is_some() {
            self.auto_last = self.eval_automation(p0);
            // v35 R1: automation drives REAL controls (see apply_auto_real).
            self.engine.apply_auto_real(&self.auto_last);
            if let Some(mv) = self.auto_last.master_vol {
                // (the master atomic lives on the Backend; Proc holds the clone)
                self.gain.store(mv.max(0.0).to_bits(), Ordering::Relaxed);
            }
        }
        // Tier-6 ABI v4: refresh the scripted sync clock AFTER the
        // automation pass, so automation tempo rides this block's push.
        // Runs even while stopped — a seek must re-anchor the position.
        self.refresh_sync(p0, transport);
        let auto = self.auto_last;
        // v215: additive multi-solo gate — read the solo count ONCE per
        // block; 0 means the filter is OFF and per-track checks skip.
        let solo_filter = self.engine.solo_active();
        // v34 R11: publish the live automation values for the GUI.
        for t in 0..MAX_LOOPS {
            let nan = f32::NAN.to_bits();
            self.engine.auto_disp[0][t]
                .store(auto.vol[t].map_or(nan, |v| v.to_bits()), Ordering::Relaxed);
            self.engine.auto_disp[1][t]
                .store(auto.gain[t].map_or(nan, |v| v.to_bits()), Ordering::Relaxed);
            self.engine.auto_disp[2][t]
                .store(auto.pan[t].map_or(nan, |v| v.to_bits()), Ordering::Relaxed);
        }
        for t in 0..MAX_LOOPS {
            // v22: vol and gain automation COMPOSE — each curve overrides
            // only its own manual control (a gain curve keeps the fader,
            // a vol curve keeps the trim, both together ride together).
            if auto.vol[t].is_some() || auto.gain[t].is_some() {
                let v = auto.vol[t]
                    .unwrap_or_else(|| f32::from_bits(self.engine.vol[t].load(Ordering::Relaxed)));
                let g = auto.gain[t].unwrap_or_else(|| {
                    f32::from_bits(self.engine.trk_gain[t].load(Ordering::Relaxed))
                });
                amp[t] = v * g;
            }
            if let Some(pn) = auto.pan[t] {
                let (l, r) = pan_gains(pn);
                pgl[t] = l;
                pgr[t] = r;
            }
            if auto.muted[t] {
                amp[t] = 0.0;
            }
            // v215: a NOT-soloed track drops out of the mix while any solo
            // is active ("solo = mute everything except the soloed set").
            // Zeroes at the mute site so the block-edge ramp fades it like
            // a mute; the chain drive, the v95 tap and recording ride
            // `audible`, never `amp` — solo never gates a key or a take.
            if solo_filter && self.engine.solo[t].load(Ordering::Relaxed) == 0 {
                amp[t] = 0.0;
            }
        }

        // ---- v32 R7: block-edge gain smoothing ---------------------------
        // Every per-sample multiplier ramps from last block's value to
        // this block's target across the block. Tracks that fell SILENT
        // (mute, transport stop, automation off-clip) keep their mix slot
        // until the release ramp finishes: audio never gets cut mid-
        // waveform at a block edge — the "static" at loop start/stop and
        // volume jumps. Linear across ONE block (~21 ms at 1024/48k),
        // zero-cost when the target did not move.
        let mut amp_a = [0.0f32; MAX_LOOPS];
        let mut amp_s = [0.0f32; MAX_LOOPS];
        for t in 0..MAX_LOOPS {
            let tgt = if audible[t] { amp[t] } else { 0.0 };
            amp_a[t] = self.amp_env[t];
            amp_s[t] = (tgt - self.amp_env[t]) * inv_n;
            if !audible[t] && self.amp_env[t].abs() > 1e-4 {
                audible[t] = true; // hold the slot until the fade ends
            }
            self.amp_env[t] = tgt;
        }
        // v402: whole-chain bypass ramp. wet=1 -> steady-state is the
        // untouched bit-exact path; wet=0 steady = chain not driven at all
        // (state kept, nothing reset); in between the chain output
        // crossfades against the dry sum across ONE block.
        let mut ce_a = [1.0f32; MAX_LOOPS];
        let mut ce_s = [0.0f32; MAX_LOOPS];
        let mut chain_skip = [false; MAX_LOOPS];
        for t in 0..MAX_LOOPS {
            let tgt = if self.engine.chain_on[t].load(Ordering::Relaxed) != 0 {
                1.0f32
            } else {
                0.0
            };
            ce_a[t] = self.chain_env[t];
            ce_s[t] = (tgt - ce_a[t]) * inv_n;
            chain_skip[t] = ce_a[t] == 0.0 && tgt == 0.0;
            self.chain_env[t] = tgt;
        }

        // Cache this cycle's input buffers (raw pointers are stable). Only
        // the connected slots are kept, compacted to the front, so the sample
        // loop iterates the live ones with no per-sample null checks.
        // v42 MONITOR-STEAL FIX (tier-5b, docs/EFFECT-SUITE.md): with NO input
        // connected, the monitored chain used to run every sample on
        // silence — through the SAME script instances the playback path
        // uses. Narrow band/biquad state (vocoder banks) and envelope
        // followers cannot survive 2x-rate (signal, 0, signal, 0...)
        // interleaving; the vocoder's wet collapsed ~25x on the live bus
        // (first e2e to run a sidechain-consuming script on the SELECTED
        // track). Drive the monitor chain only while an input stream
        // exists — and per sample only while it (or its own tail) rings.
        let mut in_bufs: [*const f32; MAX_SLOTS] = [std::ptr::null(); MAX_SLOTS];
        let mut nin = 0usize;
        for s in 0..MAX_SLOTS {
            if in_mask & (1u64 << s) != 0 {
                // Null = slot has no buffer this cycle (old: null port).
                let bp = io.in_buf(s);
                if !bp.is_null() {
                    in_bufs[nin] = bp;
                    nin += 1;
                }
            }
        }
        let monitor_live = nin > 0;
        // Cache output buffers too: the stereo mix is computed once per
        // sample and written to every enabled slot according to its routing
        // — left bus, right bus, or the mono downmix (both bits).
        let mut out_bufs_l: [*mut f32; MAX_SLOTS] = [std::ptr::null_mut(); MAX_SLOTS];
        let mut out_bufs_r: [*mut f32; MAX_SLOTS] = [std::ptr::null_mut(); MAX_SLOTS];
        let mut out_bufs_m: [*mut f32; MAX_SLOTS] = [std::ptr::null_mut(); MAX_SLOTS];
        let (mut nl, mut nr, mut nm) = (0usize, 0usize, 0usize);
        for s in 0..MAX_SLOTS {
            let l = out_mask_l & (1u64 << s) != 0;
            let r = out_mask_r & (1u64 << s) != 0;
            if !(l || r) {
                continue;
            }
            // Null = slot has no buffer this cycle (old: null port).
            let b = io.out_buf(s);
            if b.is_null() {
                continue;
            }
            match (l, r) {
                (true, false) => {
                    out_bufs_l[nl] = b;
                    nl += 1;
                }
                (false, true) => {
                    out_bufs_r[nr] = b;
                    nr += 1;
                }
                _ => {
                    out_bufs_m[nm] = b;
                    nm += 1;
                }
            }
        }
        let ins = &in_bufs[..nin];

        // v35 R1: master automation now WRITES self.gain (real value),
        // so the multiplier is gone — reading the atomic already includes
        // the curve, and it holds the last automated value when stopped.
        let g = f32::from_bits(self.gain.load(Ordering::Relaxed));
        // v32 R7: the master knob / master automation ramps too.
        let g_a = self.g_env;
        let g_s = (g - g_a) * inv_n;
        self.g_env = g;

        // Metronome grid on the timeline: click k at timeline sample
        // `k * sub_len` (sub = clicks per beat). Track the grid index last
        // emitted so playhead crossings — while playing OR while scrubbing —
        // fire exactly one click each. Re-anchored on transport starts and
        // seeks (the position jump itself must not burst-fire).
        // v422: the click grid is the pure `tempo::metro::MetroGrid` seam —
        // one tempo (legacy, byte-identical) or the published map's sections
        // (clicks + accents restart at every section downbeat). The tempo
        // curve (`auto.tempo`) still overrides the playing section's spacing.
        let metro_bpm = self.engine.metro_bpm.load(Ordering::Relaxed);
        let metro_sub = self.engine.metro_sub.load(Ordering::Relaxed);
        let metro_num = self.engine.metro_num.load(Ordering::Relaxed);
        let metro_map = self.tempo_cache.clone(); // refcount bump, no alloc
        let metro_grid = crate::tempo::metro::MetroGrid::new(
            metro_map.as_deref(),
            self.sr,
            metro_bpm,
            auto.tempo,
            metro_sub,
            metro_num,
        );
        // The next click is the first grid line at or after the playhead.
        // Re-anchor on transport starts and backward seeks; a forward seek
        // keeps the old anchor so crossing grid lines while scrubbing still
        // fires one click each. Any seek or start also re-anchors the
        // free-running click clock to the (now stationary) playhead, so a
        // bare metronome run ticks from where the playhead sits.
        if seek.is_some_and(|p| p <= prev_pos)
            || (transport && !self.prev_transport)
            || (metro_on && !self.prev_metro)
        {
            // Activating the click (or starting/seeking back into a run)
            // drops the anchor one grid line behind the playhead, so the
            // very first block fires the click at the current line.
            self.metro_idx = metro_grid.anchor_before(self.pos as f64);
            self.metro_clock = self.pos as f64;
        } else if seek.is_some() {
            // Forward seek: keep the grid anchor (scrub crossings still
            // tick), but jump the click clock to the new position.
            self.metro_clock = self.pos as f64;
        }
        self.prev_transport = transport;
        self.prev_metro = metro_on;
        let metro_base = self.metro_clock;
        // v1380: a wider grid (tempo, beat value) numbers this position below
        // the last click: re-anchor, or the click is silent until it catches up.
        let at = if advance { self.pos as f64 } else { metro_base };
        if metro_grid.key_at(at) < self.metro_idx {
            self.metro_idx = metro_grid.anchor_before(at);
        }
        let metro_dur = (self.sr / 40).max(2); // 25 ms click
        let metro_decay = self.sr as f32 * 0.012;

        // Mixer gate: while the transport runs, every sounding track's chain
        // processes each sample (so delay/reverb tails keep decaying across
        // silent gaps instead of freezing). With no clips out and no effect
        // chains there is nothing to run at all. `entries` is
        // block-constant: the accumulator only needs refilling when this
        // block actually holds clip windows.
        let mut mixer_live = clip_sound || env_held || has_midi;
        let mut chain_mask = [false; MAX_LOOPS];
        let mut any_chain = false;
        for (t, m) in chain_mask.iter_mut().enumerate() {
            *m = !self.fx_cache[t].is_empty();
            any_chain |= *m;
        }
        if transport && !mixer_live {
            mixer_live = any_chain;
        }
        // Per-track sample accumulators for the clip mix.
        let mut acc = [0.0f32; MAX_LOOPS];

        // Tracks whose chain hosts a plugin: their per-track sums (and the
        // monitor tap) run the chain block-wise after the sample loop.
        let mut vst_mask = [false; MAX_LOOPS];
        // v1530: a plugin window in a chain can play on its own (preview
        // buttons), so its chain also runs while the transport is stopped.
        // Mute and solo still silence it. Exactly ONE pass may drive the
        // chain: the monitor pass when the input feeds it, else the track's.
        let mut window_open = 0u128;
        if !transport {
            for (t, a) in amp.iter().enumerate() {
                if *a != 0.0
                    && self.engine.track_on(t)
                    && self.fx_cache[t].slots().iter().any(|s| {
                        !s.bypass && matches!(&s.kind, FxKind::Vst(e) if e.editor_open())
                    })
                {
                    window_open |= 1u128 << t;
                }
            }
        }
        let mut monitored = 0u128;
        for m in &mut mon_list[..n_mon] {
            let open = monitor_live && window_open & (1u128 << m.t) != 0;
            monitored |= u128::from(open) << m.t;
            m.vst = (audible[m.t] || open) && !chain_skip[m.t] && self.fx_cache[m.t].has_vst();
        }
        for t in 0..MAX_LOOPS {
            let alone = (window_open & !monitored) & (1u128 << t) != 0;
            vst_mask[t] = (audible[t] || alone) && !chain_skip[t] && self.fx_cache[t].has_vst();
        }
        let mon_vst = mon_list[..n_mon].iter().any(|m| m.vst);
        let has_vst = vst_mask.iter().any(|v| *v) || mon_vst;

        // ---- v186 (MIX-RT-1): routing graph block setup -------------------
        // Re-materialize ONLY when a route write bumped the generation: a
        // steady-state block pays ONE atomic load (cheaper than the SC scan
        // law, and the fast-path verdict rides the cached graph). Masks and
        // master-bytes are snapshotted here so the sample loop reads plain
        // arrays (docs/MIXER-ROUTING.md § 5). v253: the graph walk data the
        // per-sample edge sum needs (senders/needs/offsets/has_in) is
        // snapshotted alongside — and the materialization runs BEFORE
        // build_mix_lists because a node that only RECEIVES material must
        // join the mix list for its chain to fold the sum (§ 4.1).
        let rgen = self.engine.route_gen.load(Ordering::Relaxed);
        if rgen != self.rt_gen_seen {
            self.rt_gen_seen = rgen;
            let mut rmaster = [true; MAX_LOOPS];
            for (t, rm) in rmaster.iter_mut().enumerate() {
                self.rt_mask[t] = self.engine.track_route(t);
                *rm = self.engine.track_route_master(t);
            }
            self.rt_master = rmaster;
            self.rt_graph =
                routing::RouteGraph::build(&self.rt_mask, &self.rt_master, &mut self.rt_dsts);
            let g = &self.rt_graph;
            self.rt_has_in = g.has_in;
            self.rt_senders = g.senders;
            self.rt_n_senders = g.n_senders;
            self.rt_needs = g.needs_acc;
            self.rt_n_needs = g.n_needs_acc;
            self.rt_off = g.off;
        }

        // v0.10 (128 tracks): compact per-block lists of the tracks that can
        // actually contribute — clip windows, live MIDI, or a non-empty FX
        // chain (whose tail must keep decaying). The per-sample loop below
        // touches ONLY these, so an empty 128-track project costs exactly
        // what an empty 16-track one did before.
        let mut entry_mask = 0u128;
        for e in entries.iter() {
            entry_mask |= 1u128 << e.track;
        }
        let lists = build_mix_lists(
            entry_mask,
            has_midi,
            &self.midi_live,
            &audible,
            &vst_mask,
            &chain_mask,
            &self.rt_has_in,
        );
        let MixLists {
            mix: mix_list,
            n_mix: nmix,
            acc: acc_list,
            n_acc: nacc,
        } = lists;

        // ---- v32 R5 / v95: sidechain bus block setup ---------------------
        // Sends are read every block from the engine atomics (UI writes
        // land next block). Edges expand to (source, target) pairs —
        // v95: an edge exists whenever the source has MATERIAL this block
        // (a clip window or live/pattern MIDI), whether or not it is
        // AUDIBLE: mute and the fader never touch the key. The tap scale
        // is the sender's post-pan, pre-fader mono downmix
        //   fold = trk_gain x (pgl + pgr) / sqrt(2)
        // (block-constant — the bus feeds a detector, steps are inaudible;
        // volume/mute/master NEVER enter it — docs/SIDECHAIN.md). A
        // project without routing costs one atomic AND per track.
        // v117 (t_7609b30f): the tables are engine-owned buffers taken out
        // and given back like sc_apply/mix_l. Grown ONCE (at the first
        // appended edge, below) to the structural bound MAX_SC_EDGES =
        // MAX_LOOPS x MAX_LOOPS — every legal route fits, so an append can
        // never be refused and silent truncation is structurally impossible.
        // Steady state allocates nothing (RT rule); an unrouted project
        // never grows them at all. (The pre-v117 [u8; 256] stack tables
        // dropped edge 257+ with no counter and no notice — while the
        // render_tracks export mirror was uncapped, so exports and
        // speakers disagreed. Pins: v117_live_edge_table_*.)
        let mut e_src = std::mem::take(&mut self.sc_e_src);
        let mut e_tgt = std::mem::take(&mut self.sc_e_tgt);
        // v97 (sc-4): per-edge receive level read once per block alongside
        // the masks (UI writes land next block — every SC setter is
        // block-constant by construction).
        let mut e_gain = std::mem::take(&mut self.sc_e_gain);
        let mut e_scale = std::mem::take(&mut self.sc_e_scale);
        let mut n_edge = 0usize;
        let mut sc_any = false;
        for tg in 0..MAX_LOOPS {
            let m: u128 = self.engine.sc_send(tg);
            self.sc_active[tg] = m != 0;
            if m == 0 {
                continue;
            }
            sc_any = true;
            for s in 0..MAX_LOOPS {
                // Sources with no material this block must NOT tap a
                // stale acc[] row — they simply get no edge.
                let sourced = (entry_mask >> s) & 1 != 0 || self.midi_live[s];
                if (m >> s) & 1 != 0 && sourced {
                    if e_src.len() < MAX_SC_EDGES {
                        // Grow-once (v117): the first edge ever pays the
                        // full structural bound; every later block finds
                        // the tables at length and allocates nothing.
                        e_src.resize(MAX_SC_EDGES, 0);
                        e_tgt.resize(MAX_SC_EDGES, 0);
                        e_gain.resize(MAX_SC_EDGES, 1.0);
                        e_scale.resize(MAX_SC_EDGES, 0.0);
                    }
                    e_src[n_edge] = s as u8;
                    e_tgt[n_edge] = tg as u8;
                    e_gain[n_edge] = self.engine.sc_recv_gain(tg, s);
                    n_edge += 1;
                }
            }
        }
        // v189 (MIX-SC-1): expand the per-consumer (per-slot) SC edges from
        // the chain cache. Slot `k` of track `tg` keys from its OWN
        // `sc_srcs` mask — never from the track-level send mask (docs/
        // SIDECHAIN.md § per-consumer). Rows exist ONLY for slots with a
        // non-zero mask and are zeroed every block: a custom slot whose
        // sources are silent this block feeds 0.0, never a stale row and
        // never the track row. The sourcing filter is the v117 one
        // (material this block, muted sources included — the v95 tap law
        // now applies per consumer too). NO structural cap: chains are
        // unbounded, so the tables double-grow and an append is NEVER
        // refused (v117 law — silent truncation is the bug itself).
        let mut sc_sr_apply = std::mem::take(&mut self.sc_sr_apply);
        let mut sc_sr_build = std::mem::take(&mut self.sc_sr_build);
        // v117 pattern: engine-owned grow-once edge tables, taken out for
        // the sample loop and returned at block end.
        let mut sc_sr_e_src = std::mem::take(&mut self.sc_sr_e_src);
        let mut sc_sr_e_tgt = std::mem::take(&mut self.sc_sr_e_tgt);
        let mut sc_sr_e_slot = std::mem::take(&mut self.sc_sr_e_slot);
        let mut sc_sr_e_gain = std::mem::take(&mut self.sc_sr_e_gain);
        let mut sc_sr_e_scale = std::mem::take(&mut self.sc_sr_e_scale);
        let mut n_sr = 0usize;
        let mut sr_any = false;
        for tg in 0..MAX_LOOPS {
            for (k, slot) in self.fx_cache[tg].slots().iter().enumerate() {
                let m = slot.sc_srcs;
                if m == 0 {
                    continue;
                }
                sr_any = true;
                while sc_sr_build[tg].len() <= k {
                    sc_sr_build[tg].push(Vec::new());
                }
                while sc_sr_apply[tg].len() <= k {
                    sc_sr_apply[tg].push(Vec::new());
                }
                if sc_sr_build[tg][k].len() < n {
                    sc_sr_build[tg][k].resize(n, 0.0);
                }
                sc_sr_build[tg][k].fill(0.0);
                let mut mm = m;
                while mm != 0 {
                    let s = mm.trailing_zeros() as usize;
                    mm &= mm - 1;
                    if (entry_mask >> s) & 1 == 0 && !self.midi_live[s] {
                        continue;
                    }
                    if n_sr == sc_sr_e_src.len() {
                        // Grow-by-doubling — an append can never be refused.
                        let grow = (sc_sr_e_src.len() * 2).max(1024);
                        sc_sr_e_src.resize(grow, 0);
                        sc_sr_e_tgt.resize(grow, 0);
                        sc_sr_e_slot.resize(grow, 0);
                        sc_sr_e_gain.resize(grow, 1.0);
                        sc_sr_e_scale.resize(grow, 0.0);
                    }
                    sc_sr_e_src[n_sr] = s as u8;
                    sc_sr_e_tgt[n_sr] = tg as u8;
                    sc_sr_e_slot[n_sr] = k as u32;
                    sc_sr_e_gain[n_sr] = self.engine.sc_recv_gain(tg, s);
                    n_sr += 1;
                }
            }
        }
        // v95: per-block tap scale (see above). The trk_gain atomic
        // already carries this block's automation gain (apply_auto_real
        // writes it before the sample loop); pgl/pgr carry automation pan.
        let mut sc_fold = [0.0f32; MAX_LOOPS];
        if sc_any || sr_any {
            // v260 (SC-LISTEN): the v99 sender-side fold is retired (listen-
            // only model) — the tap is exactly the v95 law:
            // gain x pan-law, volume/mute never touch the key.
            for t in 0..MAX_LOOPS {
                let g = f32::from_bits(self.engine.trk_gain[t].load(Ordering::Relaxed));
                sc_fold[t] = g * (pgl[t] + pgr[t]) * F1S2;
            }
        }
        // v97 (sc-4): fold each edge's receive level into a per-edge tap
        // scale (block-constant, same inaudibility argument as sc_fold).
        // v117: e_scale is the engine-owned buffer taken above — by here
        // it is at MAX_SC_EDGES length whenever n_edge > 0.
        for k in 0..n_edge {
            e_scale[k] = sc_fold[e_src[k] as usize] * e_gain[k];
        }
        // v189: identical fold law for the per-slot edges — tap -> send
        // gain/pan -> per-pair receive level (docs/SIDECHAIN.md), so a
        // sender keyed into both a track row and a slot row contributes
        // the exact same scaled tap to both.
        for k in 0..n_sr {
            sc_sr_e_scale[k] = sc_fold[sc_sr_e_src[k] as usize] * sc_sr_e_gain[k];
        }
        let mut sc_apply = std::mem::take(&mut self.sc_apply);
        let mut sc_build = std::mem::take(&mut self.sc_build);
        if sc_any {
            for t in 0..MAX_LOOPS {
                if self.sc_active[t] {
                    if sc_apply[t].len() < n {
                        sc_apply[t].resize(n, 0.0);
                    }
                    if sc_build[t].len() < n {
                        sc_build[t].resize(n, 0.0);
                    }
                    sc_build[t][..n].fill(0.0);
                }
            }
        }
        let sc_empty: [f32; 0] = [];

        // Per-block mix buffers (taken out of self so the sample loop can
        // call `&mut self` effect code freely; `clip_buf` uses the same trick).
        let mut mix_l = std::mem::take(&mut self.mix_l);
        let mut mix_r = std::mem::take(&mut self.mix_r);
        let mut trk_bufs = std::mem::take(&mut self.trk_bufs);
        let mut trk_bufs2 = std::mem::take(&mut self.trk_bufs2);
        // v186: routing holds given out and back like trk_bufs (§ RT rule:
        // grow-once, zero allocation steady-state; never touched at all when
        // the project is on the all-master fast path).
        let mut rt_in = std::mem::take(&mut self.rt_in);
        let mut mon_buf = std::mem::take(&mut self.mon_buf);
        let mut mon_buf2 = std::mem::take(&mut self.mon_buf2);
        let mut vst_tmp = std::mem::take(&mut self.vst_tmp);
        let mut byp_dry = std::mem::take(&mut self.byp_dry);
        mix_l.clear();
        mix_l.resize(n, 0.0);
        mix_r.clear();
        mix_r.resize(n, 0.0);
        // v1279: sized only while the drum window listens.
        let preview_request = self.engine.preview_output.target();
        let mut preview_tap = std::mem::take(&mut self.preview_tap);
        preview_tap.clear();
        if preview_request.is_some() {
            preview_tap.resize(n, 0.0);
        }
        vst_tmp.clear();
        vst_tmp.resize(n, 0.0);
        byp_dry.clear();
        byp_dry.resize(n, 0.0);
        for (t, buf) in trk_bufs.iter_mut().enumerate() {
            buf.clear();
            if vst_mask[t] {
                buf.resize(n, 0.0);
            }
        }
        for (t, buf) in trk_bufs2.iter_mut().enumerate() {
            buf.clear();
            if vst_mask[t] {
                buf.resize(n, 0.0);
            }
        }
        // v186: size the receive accumulators (grow-only; an all-master
        // project never reaches this). v253: one MONO row per receiving node
        // — fed per-sample by the in-loop edge sum, consumed at the same
        // index by the destination's chain input (§ 4.1).
        if !self.rt_graph.fast {
            for k in 0..self.rt_n_needs {
                let t = self.rt_needs[k] as usize;
                if rt_in[t].len() < n {
                    rt_in[t].resize(n, 0.0);
                }
            }
        }
        if mon_vst {
            mon_buf.clear();
            mon_buf.resize(n, 0.0);
            mon_buf2.clear();
            mon_buf2.resize(n, 0.0);
        }

        // v42: loop pass hand-off — resume capture at the scheduled
        // position (set at the wrap commit; the manager has copied the
        // finished pass out of the buffer long before this fires).
        for t in 0..MAX_LOOPS {
            if self.lr_restart[t] != u64::MAX {
                if self.pos >= self.lr_restart[t] {
                    self.lr_restart[t] = u64::MAX;
                    if self.engine.rec_is_loop(t) && self.engine.rec_state_of(t) == TR_IDLE {
                        self.engine.start_rec(t);
                        self.engine.clear_rec_skip(t);
                    }
                } else if !self.engine.rec_is_loop(t) {
                    self.lr_restart[t] = u64::MAX;
                }
            }
        }

        // v172: the fan capture set is locked for the whole run — read the
        // snapshot once per block (RT-stable across the sample loop).
        let fan_mask_run = if self.dev_run {
            self.engine.fan_mask_of()
        } else {
            0
        };
        let mut peak_val: u32 = 0;
        let mut pos_now = self.pos;
        for i in 0..n {
            // Output buffer writes beyond `block_n` (the clip tail of a
            // loop-wrap block) still need to emit silence.
            let live = i < block_n;

            // Dry mix of the connected inputs.
            let mut dry = 0.0f32;
            for b in ins {
                dry += unsafe { *b.add(i) };
            }
            // Live input for this sample. Latency compensation is NOT a
            // running input delay: it only discards the first `latency`
            // samples of a fresh take (engine `rec_skip`), so monitoring
            // stays exactly aligned with the timeline grid while the
            // button-press silence at a take's start gets trimmed away.
            let src_in = dry;

            // Take capture (raw input; independent of the mix and of the
            // transport — an armed track records whenever there is input,
            // even while the transport is stopped).
            // v439: no recorder captures during a count-in sub-block.
            if any_rec && !self.cin_mode {
                for &ti in &rec_tracks[..nrec] {
                    let t = ti as usize;
                    // v172: plain audio takes capture per-device below;
                    // only loop takes still take the summed dry input.
                    if fan_now & (1u128 << t) != 0 {
                        continue;
                    }
                    if self.engine.rec_sample(t, src_in) && self.rec_full & (1u128 << t) == 0 {
                        // Capacity reached: stop capturing into this track;
                        // the manager still hasn't been told, so finish the
                        // take here and hand it over asynchronously.
                        self.rec_full |= 1u128 << t;
                        self.engine.rec_state[t].store(TR_IDLE, Ordering::Relaxed);
                        self.engine.mark_take_pending(t);
                        // v42: the take cap ends a loop for good.
                        if self.engine.rec_is_loop(t) {
                            self.engine.stop_rec_loop(t);
                            self.lr_restart[t] = u64::MAX;
                        }
                    }
                }
                // v172: per-device fan capture — every connected slot of the
                // run's snapshotted set written under ONE shared cursor (a
                // slot disconnected mid-run honestly reads as silence).
                // Nothing ticked: slot 0 advances on the summed (silent) dry
                // input, so a no-device take stays one sane silent clip.
                if self.dev_run {
                    let off = self.engine.dev_len_of();
                    if off < LOOP_CAP {
                        if fan_mask_run == 0 {
                            self.engine.dev_write(0, off, src_in);
                        } else {
                            for s in 0..MAX_SLOTS {
                                if fan_mask_run >> s & 1 == 0 {
                                    continue;
                                }
                                let b = io.in_buf(s);
                                let v = if b.is_null() {
                                    0.0
                                } else {
                                    unsafe { *b.add(i) }
                                };
                                self.engine.dev_write(s, off, v);
                            }
                        }
                        self.engine.dev_len.store(off + 1, Ordering::Relaxed);
                    }
                }
            }

            // Clip mix: sum the entries covering this sample into their
            // track accumulators, then run the mixer over every sounding
            // track (chains keep decaying through silent gaps).
            let mut play_l = 0.0f32;
            let mut play_r = 0.0f32;
            if live && mixer_live {
                if nacc != 0 {
                    for k in 0..nacc {
                        acc[acc_list[k] as usize] = 0.0;
                    }
                    for e in entries.iter() {
                        if i >= e.i0 && i < e.i1 {
                            let mut v = unsafe { *e.ptr.add(i - e.i0) } * e.gain;
                            let s = (p0 as i64 + i as i64 + e.shift) as u64;
                            if s < e.fi_end {
                                v *= (s - e.pos) as f32 * e.fi_step;
                            } else if s >= e.fo_start {
                                v *= (e.fo_end - s) as f32 * e.fo_step;
                            }
                            // v219 (CLIP-XF): same-lane overlap crossfade.
                            // Weights are evaluated ONLY inside an overlap
                            // window (outside, the sample keeps the exact
                            // historical expression — bit-identical); the
                            // curve + Custom node table are the per-track
                            // snapshot, and the pair's EARLIER clip takes
                            // w_lo, the LATER w_hi. Degradation (empty /
                            // dangling table → linear) is `weights`' § 4 law.
                            if e.xf_n != 0 {
                                v *= clip_xf_gain(&self.xf_cfg[e.track as usize], e, s);
                            }
                            acc[e.track as usize] += v;
                        }
                    }
                    if has_midi {
                        for &tt in &acc_list[..nacc] {
                            let t = tt as usize;
                            if self.midi_live[t] && i < block_n {
                                acc[t] += self.midi_scratch[t][i];
                            }
                        }
                    }
                }
                // v253 (§ 4.1/§ 4.5): the routing edge sum — per sample,
                // topologically ordered. Receive accumulators start silent;
                // every SENDER in topo order fans its mono pre-chain
                // contribution (own × av + whatever it received) unity into
                // each destination. Destinations read rt_in at THIS sample
                // index below (chain input) — same-sample delivery, zero
                // latency (§ 4.5); the sender list is topo-ordered, so the
                // cascade read of rt_in[si][i] sees upstream material
                // already accumulated (§ 4.3 forwarding). A muted/in-audible
                // node propagates nothing (§ 4.3 cascade). An all-master
                // project pays one branch here and nothing else.
                if !self.rt_graph.fast {
                    for k in 0..self.rt_n_needs {
                        rt_in[self.rt_needs[k] as usize][i] = 0.0;
                    }
                    for sk in 0..self.rt_n_senders {
                        let si = self.rt_senders[sk] as usize;
                        if !audible[si] {
                            continue;
                        }
                        let av_s = amp_a[si] + amp_s[si] * i as f32;
                        let mut v = acc[si] * av_s;
                        if self.rt_has_in[si] {
                            v += rt_in[si][i];
                        }
                        for k in self.rt_off[si] as usize..self.rt_off[si + 1] as usize {
                            let d = self.rt_dsts[k] as usize;
                            rt_in[d][i] += v;
                        }
                    }
                }
                for &tt in &mix_list[..nmix] {
                    let t = tt as usize;
                    let a = acc[t];
                    // v32 R7: ramped track trim (block-constant `amp` was
                    // the click at mute toggles / volume jumps).
                    let av = amp_a[t] + amp_s[t] * i as f32;
                    // v95 (sc-3): the sidechain tap used to live HERE, at
                    // `a * av` — which made mute and the fader kill the key
                    // (the reported bug). It moved below the mix loop:
                    // audibility-independent, scaled by sc_fold instead.
                    // v253 (§ 4.1): the chain input is own×av PLUS the
                    // mono received sum fanned above. Fast-path projects
                    // and nodes without incoming edges keep the literal
                    // `a * av` expression (bit-exact default law).
                    let x = if !self.rt_graph.fast && self.rt_has_in[t] {
                        a * av + rt_in[t][i]
                    } else {
                        a * av
                    };
                    if vst_mask[t] {
                        // Held back: this track's chain (scripts and
                        // plugins, in chain order) runs block-wise over
                        // the pre-pan sum after the sample loop.
                        trk_bufs[t][i] = x;
                        trk_bufs2[t][i] = x;
                    } else {
                        // v32 R5: this track's scripted chain sees last
                        // block's sidechain sum (0.0 when no send routed).
                        let scv = if self.sc_active[t] {
                            sc_apply[t][i]
                        } else {
                            0.0
                        };
                        // Tier-3: the chain returns a pair; mono-only
                        // chains return (y, y), so the pan fold is the
                        // historical mono law bit-for-bit.
                        let (ml, mr) = if chain_skip[t] {
                            (x, x)
                        } else {
                            let w = self.fx_mix(t, x, scv, i, &sc_sr_apply[t]);
                            if ce_s[t] == 0.0 && ce_a[t] == 1.0 {
                                w
                            } else {
                                // v402: whole-chain bypass crossfade.
                                let e = ce_a[t] + ce_s[t] * i as f32;
                                (x + (w.0 - x) * e, x + (w.1 - x) * e)
                            }
                        };
                        let (pl, pr) = (ml * pgl[t], mr * pgr[t]);
                        // v42 "p": preview take — tap the track bus right
                        // here (post-FX, post-trim, mono fold): exactly the
                        // contribution this track adds to the master.
                        if any_pv
                            && pv_mask & (1u128 << t) != 0
                            && self.engine.rec_sample(t, (pl + pr) * F1S2)
                            && self.rec_full & (1u128 << t) == 0
                        {
                            self.rec_full |= 1u128 << t;
                            self.engine.rec_state[t].store(TR_IDLE, Ordering::Relaxed);
                            self.engine.mark_take_pending(t);
                        }
                        // v186/v253 (§ 4.1 bit-exact decomposition): a track
                        // routed to MASTER folds its processed pair in HERE,
                        // at today's exact point. v253: that pair now ALREADY
                        // contains everything the track received (it entered
                        // the chain input above), so the master's routed
                        // sum needs no separate stage. A track whose set is
                        // {MASTER} behaves bit-for-bit like an untouched one.
                        if self.rt_master[t] {
                            play_l += pl;
                            play_r += pr;
                        }
                    }
                }
                // v95 (sc-3): sidechain tap — EVERY routed source feeds
                // its targets this block, audible or not (the old tap sat
                // inside the audibility-gated mix loop above, so sender
                // mute/volume killed the key — the reported bug). Edges
                // are pre-filtered to sources with material this block;
                // e_scale is the sender's gain x pan-fold x the target's
                // v97 receive level for this edge — the fader, every mute
                // and the master never touch it. Consumed NEXT block (one
                // block of detector lag).
                if n_edge != 0 {
                    for k in 0..n_edge {
                        let tap = acc[e_src[k] as usize] * e_scale[k];
                        sc_build[e_tgt[k] as usize][i] += tap;
                    }
                }
                // v189 (MIX-SC-1): per-consumer taps — the same tap feeds
                // every consumer that selected this source (track row
                // and/or slot rows), each at the identical block-constant
                // scale. Muted sources reach here exactly like the
                // v95 law: their material still keys its consumers.
                if n_sr != 0 {
                    for k in 0..n_sr {
                        let tap = acc[sc_sr_e_src[k] as usize] * sc_sr_e_scale[k];
                        sc_sr_build[sc_sr_e_tgt[k] as usize][sc_sr_e_slot[k] as usize][i] += tap;
                    }
                }
            }

            // Metronome click (added to the output mix only — `dry` never
            // sees it, so it can never be recorded into a take). While the
            // transport runs the clicks tick off the transport position;
            // with it stopped they tick off the free-running click clock,
            // which leaves the playhead untouched.
            // v37 R3: while a PREVIEW buffer plays, the free-running click
            // is muted — the piano roll stamps its pattern-locked click
            // grid INTO the preview audio (two phase-unsynced metros at
            // once was unusable for composing).
            let mut click = 0.0f32;
            if live && self.cin_mode {
                // v439: the lead-in click rides the metronome voice (so the
                // tone/envelope are the live click's) on the lead-in grid -
                // forced on even when the metronome is off.
                let key = self.cin_lead.key_at((self.cin_off + i as u64) as i64);
                if key > self.cin_key {
                    self.cin_key = key;
                    self.metro_start = self.sample_no as i64;
                    self.metro_tone = self.cin_lead.tone(key);
                }
            } else if live && metro_on && !self.preview_live {
                let p = if advance {
                    (p0 + i as u64) as f64
                } else {
                    metro_base + i as f64
                };
                let idx = metro_grid.key_at(p);
                if idx > self.metro_idx {
                    self.metro_idx = idx;
                    self.metro_start = self.sample_no as i64;
                    // Tone of this click (downbeat / beat / subdivision) —
                    // decided by the grid seam, per section under a map.
                    self.metro_tone = metro_grid.tone(idx);
                }
            }
            if self.metro_start >= 0 {
                let k = self.sample_no as i64 - self.metro_start;
                if k >= 0 && (k as u32) < metro_dur {
                    let kf = k as f32;
                    // Three distinct tones: downbeat (high, loudest),
                    // quarter note (mid), subdivision (low, softest).
                    let (f, a) = match self.metro_tone {
                        0 => (1760.0f32, 0.5f32),
                        1 => (1175.0, 0.35),
                        _ => (880.0, 0.25),
                    };
                    click = (kf * std::f32::consts::TAU * f / self.sr as f32).sin()
                        * (-kf / metro_decay).exp()
                        * a;
                } else {
                    self.metro_start = -1;
                }
            }
            self.sample_no += 1;

            // Asset audition: next sample of the preview buffer, dead
            // centre like the click, output mix only (never recorded).
            // Auto-stops when the buffer runs out.
            let mut pvc = 0.0f32;
            if self.preview_live {
                let mut any = false;
                for (k, (_, idx)) in self.preview_curs.iter_mut().enumerate() {
                    let buf = &self.preview[k].2;
                    if *idx < buf.len() {
                        pvc += buf[*idx] * F1S2;
                        if let Some(tap) = preview_tap.get_mut(i) {
                            *tap += buf[*idx];
                        }
                        *idx += 1;
                        any = true;
                    }
                }
                if !any {
                    // All voices finished: auto-stop like a single one-shot.
                    self.preview_live = false;
                    self.engine.preview_on.store(0, Ordering::Relaxed);
                    // v40: arm the UI retire pass (App::logic) — the engine
                    // pool still holds the dead voice and its sample Arc;
                    // leaving it is what made previews replay when a new RT
                    // handler reseeded cursors at 0.
                    self.engine.preview_drained.store(true, Ordering::Relaxed);
                }
            }

            // v46: default-route audition row (headless piano copy) —
            // dead centre like the click, output mix only (never recorded
            // into a take).
            let pvca = if self.aud_pv_any && i < self.aud_pv_row.len() {
                self.aud_pv_row[i] * F1S2
            } else {
                0.0
            };

            // Live input rides each selected track's chain/trim/pan; the
            // click always sits dead centre. At unity trim and centre pan
            // the L/R pair still sums to the historical unity mono mix.
            // A monitored chain still runs every sample (tails decay); a
            // track with a VST insert is held back for the block-wise pass
            // below instead of feeding the mix directly.
            let mut mon = (0.0f32, 0.0f32);
            if monitor_live {
                for m in &mut mon_list[..n_mon] {
                    if m.vst {
                        continue;
                    }
                    // Runs only while input is present or the monitor's own
                    // tail still rings; otherwise the playback path stays the
                    // ONLY writer to the chain's script instances.
                    if src_in == 0.0 && m.pre.0 * m.pre.0 + m.pre.1 * m.pre.1 <= 1e-12 {
                        m.pre = (0.0, 0.0);
                        continue;
                    }
                    let t = m.t;
                    // v189: monitor mixes keep the documented sc-silence
                    // law — empty srows = per-slot rows also read 0.0.
                    let dry = src_in * (m.gain + m.gain_step * i as f32);
                    m.pre = if chain_skip[t] {
                        (dry, dry)
                    } else {
                        let w = self.fx_mix(t, dry, 0.0, i, &[]);
                        if ce_s[t] == 0.0 && ce_a[t] == 1.0 {
                            w
                        } else {
                            let e = ce_a[t] + ce_s[t] * i as f32;
                            (dry + (w.0 - dry) * e, dry + (w.1 - dry) * e)
                        }
                    };
                    let fade = m.fade + m.fade_step * i as f32;
                    mon.0 += m.pre.0 * pgl[t] * fade;
                    mon.1 += m.pre.1 * pgr[t] * fade;
                }
            }
            let clickc = click * F1S2;
            // Pre-master, pre-gain mix; ports get written post-loop (once any
            // VST inserts have run). The output mix is NEVER delayed: what
            // the user hears stays exactly on the timeline grid (latency
            // compensation only trims the start of a fresh take — see
            // `Engine::rec_sample`).
            mix_l[i] = mon.0 + clickc + play_l + pvc + pvca;
            mix_r[i] = mon.1 + clickc + play_r + pvc + pvca;

            // Advance the transport clock (only while running).
            if live && advance {
                pos_now += 1;
            }
        }

        if let Some((request, _)) = preview_request {
            self.engine.preview_output.publish(request, &preview_tap, n);
        }
        self.preview_tap = preview_tap;

        // Plugin chains: run the held-back track sums (pre-pan) and the
        // monitor tap through their full chains block-wise, folding each
        // result into the mix at the track's pan / the monitor level.
        if has_vst {
            for t in 0..MAX_LOOPS {
                if !vst_mask[t] {
                    continue;
                }
                let (buf, buf2, tmp) = (&mut trk_bufs[t], &mut trk_bufs2[t], &mut vst_tmp);
                // v32 R5: scripted slots inside a plugin-bearing chain get
                // their sidechain row too; the plugin slots ignore it.
                let scrow: &[f32] = if self.sc_active[t] {
                    &sc_apply[t]
                } else {
                    &sc_empty
                };
                let ramping = !(ce_s[t] == 0.0 && ce_a[t] == 1.0);
                if ramping {
                    byp_dry[..n].copy_from_slice(&buf[..n]);
                }
                self.run_chain_block(t, buf, buf2, tmp, scrow, &sc_sr_apply[t]);
                if ramping {
                    // v402: whole-chain bypass crossfade (dry = the
                    // pre-chain sum, identical on both sides).
                    for i in 0..n {
                        let e = ce_a[t] + ce_s[t] * i as f32;
                        let d = byp_dry[i];
                        buf[i] = d + (buf[i] - d) * e;
                        buf2[i] = d + (buf2[i] - d) * e;
                    }
                }
                // v42 "p": preview tap for plugin-bearing chains (same
                // post-FX, post-trim mono fold as the scripted path).
                let pvt = any_pv && pv_mask & (1u128 << t) != 0;
                // v186/v253: same decomposition as the scripted path — the
                // pair folds into the master at today's point only when
                // routed to master. v253: trk_bufs already carry the
                // received sum (added at the chain-input write in the
                // sample loop), so this fold covers own + received; the
                // chain ran over that whole sum (§ 4.1).
                let rt_fold = self.rt_master[t];
                for i in 0..n {
                    let (l, r) = (buf[i] * pgl[t], buf2[i] * pgr[t]);
                    if rt_fold {
                        mix_l[i] += l;
                        mix_r[i] += r;
                    }
                    if pvt
                        && self.engine.rec_sample(t, (l + r) * F1S2)
                        && self.rec_full & (1u128 << t) == 0
                    {
                        self.rec_full |= 1u128 << t;
                        self.engine.rec_state[t].store(TR_IDLE, Ordering::Relaxed);
                        self.engine.mark_take_pending(t);
                    }
                }
            }
            // v1306: plugin monitor chains run one after another through
            // the same two buffers, so a bigger selection needs no more.
            for m in mon_list[..n_mon].iter().filter(|m| m.vst && monitor_live) {
                let t = m.t;
                for i in 0..n {
                    // SAFETY: the cycle's input buffers, `n` frames each.
                    let src: f32 = ins.iter().map(|b| unsafe { *b.add(i) }).sum();
                    let v = src * (m.gain + m.gain_step * i as f32);
                    mon_buf[i] = v;
                    mon_buf2[i] = v;
                }
                let (buf, buf2, tmp) = (&mut mon_buf, &mut mon_buf2, &mut vst_tmp);
                // v189: monitor chains keep the documented sc-silence
                // law — empty srows = per-slot rows also read 0.0.
                let ramping = !(ce_s[t] == 0.0 && ce_a[t] == 1.0);
                if ramping {
                    byp_dry[..n].copy_from_slice(&buf[..n]);
                }
                self.run_chain_block(t, buf, buf2, tmp, &sc_empty, &[]);
                if ramping {
                    for i in 0..n {
                        let e = ce_a[t] + ce_s[t] * i as f32;
                        let d = byp_dry[i];
                        buf[i] = d + (buf[i] - d) * e;
                        buf2[i] = d + (buf2[i] - d) * e;
                    }
                }
                for i in 0..n {
                    let fade = m.fade + m.fade_step * i as f32;
                    mix_l[i] += buf[i] * pgl[t] * fade;
                    mix_r[i] += buf2[i] * pgr[t] * fade;
                }
            }
        }

        // v272 (card t_caf1b643): the MASTER channel stage — the sum of
        // everything routed to MASTER (scripted folds inside the sample
        // loop + plugin folds above, each post its own chain) passes
        // through the master chain HERE, before the ramped master fader
        // below: FX -> level -> physical output (docs/MIXER-ROUTING.md
        // § 13). The chain walks the stereo mix in place with the ONE
        // chain body the track pass uses (run_chain_refs — the two
        // owners cannot drift). An empty master chain skips the stage
        // entirely: the default project runs the pre-v272 code path,
        // bit-exact (docs/MIXER-ROUTING.md § 13.1/§ 13.4). No sidechain
        // rides the master chain (the slots read silence, § 13.1); the
        // meter tap below sits POST-chain by construction (§ 13.3).
        if self.master_active {
            let Self {
                master_fx_cache,
                master_fx_rt,
                sync,
                host_tp,
                sync_gen,
                ..
            } = self;
            run_chain_refs(
                master_fx_cache,
                &mut master_fx_rt[..],
                sync,
                host_tp,
                *sync_gen,
                &mut mix_l,
                &mut mix_r,
                &mut vst_tmp,
                &sc_empty,
                &[],
            );
        }

        // v186 (MIX-RT-1): topological fan-out summing — RETIRED by v253.
        // The pre-chain tap (§ 4.1 amendment) makes the post-loop stage
        // structurally impossible AND unnecessary: scripted chains run
        // inline inside the sample loop and cannot be retro-fed, so the
        // edge sum now lives IN the loop (see "routing edge sum" above),
        // arriving at each destination's chain input at the same sample
        // index — and the destination's own master fold already carries
        // the processed sum of everything it received. § 4.5 zero-latency
        // law: same-sample delivery, stricter than the retired stage.

        // Master gain + port writes (moved out of the sample loop so VST
        // inserts can run before the mix leaves the callback).
        // v39: the master tap doubles the block for the GUI meter ring —
        // SPSC, never blocks; a stalled UI only drops meter resolution.
        let mut tap = std::mem::take(&mut self.tap_buf);
        tap.resize(n * 2, 0.0);
        for i in 0..n {
            // v32 R7: ramped master (g_a → g across the block).
            let gm = g_a + g_s * i as f32;
            let v_l = mix_l[i] * gm;
            let v_r = mix_r[i] * gm;
            tap[2 * i] = v_l;
            tap[2 * i + 1] = v_r;
            let av = v_l.abs().max(v_r.abs());
            if av.to_bits() > peak_val {
                peak_val = av.to_bits();
            }
            if nm > 0 {
                let v_m = (v_l + v_r) * F1S2;
                for b in &out_bufs_m[..nm] {
                    unsafe { *b.add(i) = v_m };
                }
            }
            for b in &out_bufs_l[..nl] {
                unsafe { *b.add(i) = v_l };
            }
            for b in &out_bufs_r[..nr] {
                unsafe { *b.add(i) = v_r };
            }
        }
        self.meter.write(&tap[..n * 2]);
        self.tap_buf = tap;

        // Give the per-block buffers back for the next block.
        self.mix_l = mix_l;
        self.mix_r = mix_r;
        self.trk_bufs = trk_bufs;
        self.trk_bufs2 = trk_bufs2;
        self.rt_in = rt_in;
        // v32 R5: publish this block's taps as next block's SC input.
        std::mem::swap(&mut sc_apply, &mut sc_build);
        self.sc_apply = sc_apply;
        self.sc_build = sc_build;
        // v189: per-slot rows ride the same one-cycle swap.
        std::mem::swap(&mut sc_sr_apply, &mut sc_sr_build);
        self.sc_sr_apply = sc_sr_apply;
        self.sc_sr_build = sc_sr_build;
        // v117: edge tables back for the next block (grow-once buffers).
        self.sc_e_src = e_src;
        self.sc_e_tgt = e_tgt;
        // v189: per-slot edge tables return the same way.
        self.sc_sr_e_src = sc_sr_e_src;
        self.sc_sr_e_tgt = sc_sr_e_tgt;
        self.sc_sr_e_slot = sc_sr_e_slot;
        self.sc_sr_e_gain = sc_sr_e_gain;
        self.sc_sr_e_scale = sc_sr_e_scale;
        self.sc_e_gain = e_gain;
        self.sc_e_scale = e_scale;
        self.mon_buf = mon_buf;
        self.mon_buf2 = mon_buf2;
        self.vst_tmp = vst_tmp;
        self.byp_dry = byp_dry;

        // Give the clip window list back for the next block.
        self.clip_buf = entries;

        // Continuous loop: at the loop region end the playhead wraps back to
        // the region start; a non-looping transport rolls on past the
        // project end (v474) and only STOP parks it. The block was clipped
        // at `le`, so one wrap per block.
        if advance {
            if looping {
                if let Some(wrapped) = wrap_pos(pos_now, ls, le) {
                    pos_now = wrapped;
                    // v1670: a sequencer may jump back without its note-offs.
                    self.note_routes.release_all = true;
                    // Wrap re-anchors the metronome grid without a burst.
                    self.metro_idx = metro_grid.anchor_before(pos_now as f64);
                    // v42: loop record — every pass commits as its own take
                    // and capture resumes ~50 ms after the wrap; passes
                    // stack as child clips, so the loop ADDS up by playback.
                    if loop_mask != 0 {
                        for t in 0..MAX_LOOPS {
                            if loop_mask & (1u128 << t) != 0
                                && self.engine.rec_state_of(t) == TR_REC
                            {
                                self.engine.rec_state[t].store(TR_IDLE, Ordering::Relaxed);
                                self.engine.mark_take_pending(t);
                                self.lr_restart[t] =
                                    pos_now + (self.engine.sample_rate() as u64) / 20;
                            }
                        }
                    }
                }
                self.pos = pos_now;
            } else {
                // v474: no project-end clamp — any running transport
                // (take or plain play) carries the playhead past the end.
                self.pos = pos_now;
            }
        }
        // Keep the free-running click clock glued to the playhead while the
        // transport advances; with the transport stopped and the click on,
        // it counts on through the live samples on its own (the playhead
        // itself stays put).
        if advance {
            self.metro_clock = self.pos as f64;
        } else if metro_on {
            self.metro_clock = metro_base + block_n as f64;
        }
        // Publish the playhead for the GUI (display resolution is far
        // coarser than the block rate).
        self.engine.pos.store(self.pos, Ordering::Relaxed);
        self.engine.preview_pos.store(
            self.preview_curs
                .last()
                .map(|(_, i)| *i as u64)
                .unwrap_or(0),
            Ordering::Relaxed,
        );
        self.peak.store(peak_val, Ordering::Relaxed);
        // v258 (card t_a21b9228): a block whose peak clears ~-70 dBFS is
        // observable on the master meter — count it so the paint tier can
        // keep the UI smooth while audio moves. Silence: one compare.
        // (`peak_val` is the f32 peak in ATOMIC-u32 bit patterns.)
        if f32::from_bits(peak_val) > 3e-4 {
            self.engine.audio_activity.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arrange::Clip;
    /// instances, leaving the live ones untouched) after the vol x gain trim,
    /// and honour per-track play/stop, panning and clip placement.
    #[test]
    fn v34_automation_clip_window_bounds_and_tail_hold() {
        use crate::automation::clip_source_pos as csp;
        // 1000-sample curve, clip plays the whole thing
        assert_eq!(csp(1000, 0, None, -1), None, "before the clip is silent");
        assert_eq!(csp(1000, 0, None, 0), Some(0));
        assert_eq!(csp(1000, 0, None, 400), Some(400));
        // a clip SHORTER than the curve wraps inside its own window
        assert_eq!(csp(1000, 0, Some(2000), 1500), Some(500));
        // past the window: HOLD the last played source sample — never a
        // wrap back to the beginning (that was the "value snaps back" bug)
        assert_eq!(csp(1000, 0, Some(500), 700), Some(499));
        assert_eq!(csp(1000, 0, Some(500), 500), Some(499));
        // a cut start shifts the window; the hold lands on the cut's last
        // sample, not on the curve head
        assert_eq!(csp(1000, 200, None, 2000), Some(999));
        assert_eq!(csp(1000, 200, Some(100), 150), Some(299));
    }

    #[test]
    fn pan_gains_are_equal_power_and_mono_safe() {
        // Hard positions.
        let (l, r) = pan_gains(0.0);
        assert!((l - 1.0).abs() < 1e-6 && r.abs() < 1e-6, "0 = hard left");
        let (l, r) = pan_gains(1.0);
        assert!(l.abs() < 1e-6 && (r - 1.0).abs() < 1e-6, "1 = hard right");
        // Centre: 1/sqrt2 on both buses, so the (L + R)/sqrt2 downmix of a
        // centred source is exactly unity — the historical mono mix intact.
        let (l, r) = pan_gains(0.5);
        assert!((l - F1S2).abs() < 1e-6 && (r - F1S2).abs() < 1e-6);
        assert!(((l + r) * F1S2 - 1.0).abs() < 1e-4);
        // Constant power across the whole field; clamped outside [0, 1].
        for k in 0..=16 {
            let p = k as f32 / 16.0;
            let (l, r) = pan_gains(p);
            assert!((l * l + r * r - 1.0).abs() < 1e-3, "power at p={p}");
        }
        assert_eq!(pan_gains(-2.0), pan_gains(0.0));
        assert_eq!(pan_gains(9.0), pan_gains(1.0));
    }

    #[test]
    fn engine_fresh() {
        let e = Engine::new();
        for i in 0..MAX_LOOPS {
            assert_eq!(e.rec_state_of(i), TR_IDLE);
            assert_eq!(e.rec_len_of(i), 0);
            assert!(e.track_on(i), "tracks start sounding");
        }
        assert!(!e.transport_on());
        assert_eq!(e.pos(), 0);
        assert!(e.loop_tl(), "the timeline loops by default");
        assert_eq!(e.take_seek(), None);
    }

    #[test]
    fn loop_pan_defaults_centre_and_clamps() {
        let e = Engine::new();
        assert!((e.loop_pan(3) - 0.5).abs() < 1e-9, "default is centre");
        e.set_loop_pan(3, 0.25);
        assert!((e.loop_pan(3) - 0.25).abs() < 1e-6);
        e.set_loop_pan(3, 4.0);
        assert!((e.loop_pan(3) - 1.0).abs() < 1e-6, "clamped to full right");
        e.set_loop_pan(3, -1.0);
        assert_eq!(e.loop_pan(3), 0.0, "clamped to full left");
    }

    /// v35 R1 pin: an automation clip drives the REAL control. Rendering
    /// the whole project walks the curve; the engine atomic behind the
    /// manual knob must end AT the curve's tail and HOLD there (nothing
    /// v35 R1 pin: automation writes REAL controls. `apply_auto_real` is
    /// the one function the RT block calls after the control-rate pass;
    /// driving it directly is driving the shipped code path (the offline
    /// render path intentionally uses manual values, so it cannot stand
    /// in for this test). A later pass without a target must not reset
    /// the stored value — pause holds, grab continues from it.
    #[test]
    fn v35_automation_writes_real_controls() {
        let e = Engine::new();
        let mut a = AutoOut::new();
        a.vol[1] = Some(0.3);
        a.gain[2] = Some(0.5);
        a.pan[3] = Some(-0.25);
        a.tempo = Some(96);
        e.apply_auto_real(&a);
        assert!(
            (e.loop_vol(1) - 0.3).abs() < 1e-6,
            "track vol real value: {}",
            e.loop_vol(1)
        );
        assert!((e.loop_gain(2) - 0.5).abs() < 1e-6, "gain real value");
        assert!(
            (e.loop_pan(3) + 0.25).abs() < 1e-6,
            "pan real value: {}",
            e.loop_pan(3)
        );
        assert_eq!(e.metro_bpm_now(), 96, "tempo real value");
        // Untargeted controls keep the manual value.
        assert!((e.loop_vol(0) - 1.0).abs() < 1e-6, "untargeted vol");
        // A block with no active clip does not snap anything back.
        e.apply_auto_real(&AutoOut::new());
        assert!(
            (e.loop_vol(1) - 0.3).abs() < 1e-6,
            "pause holds the real value"
        );
        assert_eq!(e.metro_bpm_now(), 96, "tempo holds");
    }

    #[test]
    fn seek_clamps_and_publishes() {
        let e = Engine::new();
        e.set_project(Arc::new(vec![]), Arc::new(Arrangement::new()), 1000);
        e.seek_to(400);
        assert_eq!(e.pos(), 400);
        assert_eq!(e.take_seek(), Some(400));
        assert_eq!(e.take_seek(), None);
        // v35 R2: past the project end the playhead rides the tail grid.
        // v456 (t_c8215d99): no project-relative cap any more — only the
        // SEEK_MAX sanity ceiling bounds placement.
        e.seek_to(5000);
        assert_eq!(e.pos(), 5000, "past-the-end placement is legal");
        e.seek_to(u64::MAX);
        assert_eq!(e.pos(), SEEK_MAX, "clamped at the sanity ceiling only");
    }

    /// v35 R2 pin: the playhead can be placed beyond the last measure.
    #[test]
    fn v35_seek_placeable_beyond_project_end() {
        let e = Engine::new();
        e.set_project(Arc::new(vec![]), Arc::new(Arrangement::new()), 1000);
        e.seek_to(1000 + 700);
        assert_eq!(e.pos(), 1700);
        // v456 (t_c8215d99, retargets the v35 "shrink pulls it back" law):
        // a shrinking project leaves the playhead where it was put.
        e.set_project(Arc::new(vec![]), Arc::new(Arrangement::new()), 900);
        assert_eq!(e.pos(), 1700, "project shrink keeps the playhead put");
    }

    /// v456 (t_c8215d99): the playhead is placeable ANYWHERE — 10 hours of
    /// samples and a u64::MAX-class request on an EMPTY project and on a
    /// project with a clip — bounded only by `SEEK_MAX`; the RT block
    /// consumes the seek WITHOUT re-clamping a legal placement; a project
    /// shrink / clip deletion never moves it.
    #[test]
    fn v456_seek_uncapped_placement_and_rt_matches() {
        let ten_h: u64 = 10 * 3600 * 48_000;
        assert!(ten_h < SEEK_MAX, "10 h must be inside the sanity bound");
        // Empty project (1-bar-class length).
        let e = Arc::new(Engine::new());
        e.set_project(Arc::new(vec![]), Arc::new(Arrangement::new()), 100);
        e.seek_to(ten_h);
        assert_eq!(e.pos(), ten_h, "10 h on an empty project lands there");
        e.seek_to(u64::MAX);
        assert_eq!(e.pos(), SEEK_MAX, "u64::MAX clamps to the ceiling only");
        e.seek_to(SEEK_MAX - 1);
        assert_eq!(e.pos(), SEEK_MAX - 1, "just under the ceiling is exact");
        // With a clip in the project.
        let assets: Arc<AssetTable> = Arc::new(vec![Arc::from(vec![0.1f32; 4800])]);
        let mut arr = Arrangement::new();
        arr.insert(0, 0, crate::arrange::Clip::new(0, 0));
        let arr = Arc::new(arr);
        e.set_project(assets.clone(), arr.clone(), 4800);
        e.seek_to(ten_h);
        assert_eq!(e.pos(), ten_h, "10 h with clips lands there too");
        // Shrink / clip deletion leave it alone.
        e.set_project(Arc::new(vec![]), Arc::new(Arrangement::new()), 100);
        assert_eq!(e.pos(), ten_h, "shrink does not drag the playhead back");
        // RT consumes the (legal) seek verbatim: transport off, no re-clamp.
        e.set_transport(false);
        e.seek_to(ten_h);
        let mut p = v117_proc(&e);
        v117_run_blocks(&mut p, 256, 64);
        assert_eq!(e.pos(), ten_h, "RT block did not re-clamp the placement");
    }

    /// v52 R4: two tracks can HOLD takes simultaneously and stopping one
    /// leaves the other running — the record-group master arms several
    /// members at once and depends on this engine-side independence.
    #[test]
    fn v52_two_tracks_record_simultaneously() {
        let e = Engine::new();
        e.set_project(Arc::new(vec![]), Arc::new(Arrangement::new()), 100_000);
        e.seek_to(1000);
        e.start_rec(0);
        e.start_rec(3);
        assert_eq!(e.rec_state_of(0), TR_REC);
        assert_eq!(e.rec_state_of(3), TR_REC, "two tracks arm at once");
        for _ in 0..32 {
            // Contract: rec_sample only returns TRUE when the take buffer
            // is full — capture itself happens on the false path.
            assert!(!e.rec_sample(0, 0.25));
            assert!(!e.rec_sample(3, -0.25));
        }
        assert!(e.rec_len_of(0) > 0 && e.rec_len_of(3) > 0, "both feeders fill");
        // Stop one: the other keeps capturing (mirrors STOP semantics —
        // only the bounced member changes state).
        e.rec_state[3].store(TR_IDLE, Ordering::Relaxed);
        assert_eq!(e.rec_state_of(0), TR_REC, "one stop must not affect the other");
        let (_at, data, _pv) = e.copy_take(0);
        assert!(!data.is_empty(), "the running member's take is complete");
    }

    #[test]
    fn take_capture_and_finish_roundtrip() {
        let e = Engine::new();
        e.set_project(Arc::new(vec![]), Arc::new(Arrangement::new()), 10_000);
        e.seek_to(500);
        e.start_rec(2);
        assert_eq!(e.rec_state_of(2), TR_REC);
        assert_eq!(
            e.rec_at(2),
            500,
            "the take remembers where the playhead was"
        );
        // Simulate RT capture.
        for k in 0..100u32 {
            e.rec_write(2, k, k as f32 * 0.01);
        }
        e.rec_len[2].store(100, Ordering::Relaxed);
        let (at, data, _pv) = e.copy_take(2);
        assert_eq!(at, 500);
        assert_eq!(data.len(), 100);
        assert!((data[50] - 0.5).abs() < 1e-6);
        assert_eq!(e.rec_state_of(2), TR_IDLE);
    }

    /// v42 "p": the preview arming must snapshot at start_rec, survive the
    /// take, report out of copy_take exactly once, and clear for next time.
    #[test]
    fn v42_preview_take_arming_snapshots_and_clears() {
        let e = Engine::new();
        // plain take: no preview flag anywhere
        e.start_rec(1);
        assert!(!e.rec_is_preview(1), "default take is an audio take");
        let (_, _, pv) = e.copy_take(1);
        assert!(!pv, "plain take reports preview=false");
        // preview take
        e.set_rec_preview(2, true);
        e.start_rec(2);
        assert!(e.rec_is_preview(2));
        e.set_rec_preview(2, false);
        assert!(
            e.rec_is_preview(2),
            "start_rec snapshots — mid-take flips ignored"
        );
        let (_, _, pv) = e.copy_take(2);
        assert!(pv, "the finished take reports preview=true");
        assert!(!e.rec_is_preview(2), "cleared at commit");
        e.start_rec(2);
        assert!(!e.rec_is_preview(2), "the next take starts clean");
        e.copy_take(2);
    }

    /// v42: pass commits must keep the loop flag across start_rec restarts,
    /// while STOP (stop_rec_loop) clears armed AND live.
    #[test]
    fn v42_loop_take_flags_survive_pass_restarts() {
        let e = Engine::new();
        e.set_rec_loop(3, true);
        e.start_rec(3);
        assert!(e.rec_is_loop(3), "the take inherits the loop arming");
        // A pass commit (RT idles + pends, manager copies) must NOT clear
        // the flag — the user has not stopped yet.
        e.copy_take(3);
        assert!(e.rec_is_loop(3), "pass commit keeps the loop alive");
        e.start_rec(3); // next pass
        assert!(e.rec_is_loop(3), "restart re-snapshots from the live flag");
        e.copy_take(3);
        e.stop_rec_loop(3);
        assert!(!e.rec_is_loop(3), "STOP clears armed AND live");
        assert!(!e.rec_loop_armed(3), "STOP clears armed AND live");
    }

    /// v169: the manager-side partial-take pump ships monotonically growing
    /// DELTA events for a running take, ships nothing while it idles, and
    /// restarts the stream at frame 0 for a new pass (loop record — the
    /// arming position `at` differs).
    #[test]
    fn v169_pump_emits_deltas_and_resets_on_new_pass() {
        let e = Engine::new();
        e.set_project(Arc::new(vec![]), Arc::new(Arrangement::new()), 100_000);
        let (tx, rx) = std::sync::mpsc::sync_channel::<Evt>(32);
        let tx = EvtTx(tx); // v251: ping-on-send sender
        let mut sent = [(0u64, 0u64); MAX_LOOPS];

        e.seek_to(4000);
        e.start_rec(0);
        for k in 0..900u32 {
            e.rec_write(0, k, (k as f32) * 0.001);
        }
        e.rec_len[0].store(900, Ordering::Relaxed);
        pump_live_takes(&e, &tx, &mut sent);
        let (track, at, first) = match rx.try_recv() {
            Ok(Evt::TakeProgress { track, at, frames }) => (track, at, frames),
            other => panic!("expected TakeProgress, got {other:?}"),
        };
        assert_eq!((track, at), (0, 4000), "first event names the pass");
        assert_eq!(first.len(), 900);
        assert!(
            (first[500] - 0.5).abs() < 1e-6,
            "delta carries the captured frames"
        );

        // A growing take ships ONLY the new tail (GUI accumulates).
        for k in 900..2000u32 {
            e.rec_write(0, k, (k as f32) * 0.001);
        }
        e.rec_len[0].store(2000, Ordering::Relaxed);
        pump_live_takes(&e, &tx, &mut sent);
        let second = match rx.try_recv() {
            Ok(Evt::TakeProgress { frames, .. }) => frames,
            other => panic!("expected a delta TakeProgress, got {other:?}"),
        };
        assert_eq!(second.len(), 1100, "only the frames since the last tick");
        assert!((second[0] - 0.9).abs() < 1e-6, "delta starts at the cursor");
        pump_live_takes(&e, &tx, &mut sent);
        assert!(rx.try_recv().is_err(), "a tick without new frames ships nothing");

        // New pass (loop-record re-arm at a different position): the stream
        // restarts from frame 0 — the GUI side replaces the ghost.
        e.rec_state[0].store(TR_IDLE, Ordering::Relaxed);
        pump_live_takes(&e, &tx, &mut sent);
        assert!(rx.try_recv().is_err(), "a stopped take never streams");
        e.seek_to(50_000);
        e.start_rec(0);
        e.rec_write(0, 0, 0.5);
        e.rec_len[0].store(1, Ordering::Relaxed);
        pump_live_takes(&e, &tx, &mut sent);
        match rx.try_recv() {
            Ok(Evt::TakeProgress { at, frames, .. }) => {
                assert_eq!(at, 50_000, "the new pass reports its own arming pos");
                assert_eq!(frames.len(), 1, "new pass restarts the stream at 0");
                assert!((frames[0] - 0.5).abs() < 1e-6);
            }
            other => panic!("expected restart TakeProgress, got {other:?}"),
        }
        // Stopped tracks reset their bookkeeping (a later track-0 pass with
        // the SAME at must not inherit the old cursor).
        e.rec_state[0].store(TR_IDLE, Ordering::Relaxed);
        pump_live_takes(&e, &tx, &mut sent);
        assert_eq!(sent[0], (0, 0), "idle tick clears the bookkeeping");
    }

    /// v169 (AC group recording): every armed track gets its own progress
    /// stream — own arming position, own frame count, no cross-talk.
    #[test]
    fn v169_pump_group_recording_is_per_track() {
        let e = Engine::new();
        e.set_project(Arc::new(vec![]), Arc::new(Arrangement::new()), 100_000);
        let (tx, rx) = std::sync::mpsc::sync_channel::<Evt>(32);
        let tx = EvtTx(tx); // v251: ping-on-send sender
        let mut sent = [(0u64, 0u64); MAX_LOOPS];
        e.seek_to(1000);
        e.start_rec(1);
        e.seek_to(9000);
        e.start_rec(4);
        for k in 0..40u32 {
            e.rec_write(1, k, 0.1);
        }
        e.rec_len[1].store(40, Ordering::Relaxed);
        for k in 0..10u32 {
            e.rec_write(4, k, -0.2);
        }
        e.rec_len[4].store(10, Ordering::Relaxed);
        pump_live_takes(&e, &tx, &mut sent);
        let mut seen = [false; 2];
        while let Ok(ev) = rx.try_recv() {
            match ev {
                Evt::TakeProgress { track, at, frames } => {
                    if track == 1 {
                        assert_eq!((at, frames.len()), (1000, 40));
                        seen[0] = true;
                    } else if track == 4 {
                        assert_eq!((at, frames.len()), (9000, 10));
                        seen[1] = true;
                    } else {
                        panic!("unexpected track {track}");
                    }
                }
                other => panic!("only progress events expected, got {other:?}"),
            }
        }
        assert!(seen[0] && seen[1], "both group members streamed");
    }

    /// v169: an EMPTY stop discards the take — besides the existing notice it
    /// must also emit `Evt::TakeDiscarded` so the GUI drops any live ghost.
    #[test]
    fn v169_empty_stop_discards() {
        let e = Engine::new();
        let (tx, rx) = std::sync::mpsc::sync_channel::<Evt>(32);
        let tx = EvtTx(tx); // v251: ping-on-send sender
        toggle_record(&e, 2, &NullSession, &tx);
        assert_eq!(e.rec_state_of(2), TR_REC, "first press arms");
        toggle_record(&e, 2, &NullSession, &tx);
        assert_eq!(e.rec_state_of(2), TR_IDLE, "second press stops");
        let mut notice = false;
        let mut discarded = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                Evt::TrackNotice { ref rest, .. } if rest.contains("empty take discarded") => notice = true,
                Evt::TakeDiscarded { track: 2 } => discarded = true,
                other => panic!("unexpected event {other:?}"),
            }
        }
        assert!(notice, "the existing discard notice still ships");
        assert!(discarded, "the ghost-kill event ships alongside it");
    }

    /// v172 test-only backend: reports a fixed slot→name table (the
    /// per-device take labels the manager ships with); otherwise a park.
    struct NamedSession(Vec<Option<String>>);
    impl ManagerBackend for NamedSession {
        fn refresh(&mut self, _tx: &EvtTx) {}
        fn apply(&mut self, _ins: &[String], _outs: &[(String, u8)], _tx: &EvtTx) {}
        fn idle(&mut self, _tx: &EvtTx) {}
        fn teardown(&mut self) {}
        fn input_names(&self) -> Vec<Option<String>> {
            self.0.clone()
        }
        // v216: mirror the JACK override — classify against a fixed
        // "slooper" client name so the ship-path gate is testable
        // headless (the live impl keys the same helper to the live name).
        fn is_self_output(&self, name: &str) -> bool {
            is_self_output_port("slooper", name)
        }
    }

    /// v172 R1: a stopped fan take ships ONE `Evt::Take` per captured slot,
    /// each carrying that device's own frames (not the summed mix) and its
    /// port name. Slots 0+2 ticked → exactly two takes.
    #[test]
    fn v172_ship_fans_one_take_per_device() {
        let e = Engine::new();
        e.ensure_dev_bufs();
        let (tx, rx) = std::sync::mpsc::sync_channel::<Evt>(32);
        let tx = EvtTx(tx); // v251: ping-on-send sender
        e.start_rec(0);
        e.fan_start[0].store(0, Ordering::Relaxed);
        e.fan_live[0].store(true, Ordering::Relaxed);
        e.fan_mask.store(0b101, Ordering::Relaxed);
        for k in 0..64u32 {
            e.dev_write(0, k, 0.25);
            e.dev_write(2, k, -0.5);
        }
        e.dev_len.store(64, Ordering::Relaxed);
        e.rec_state[0].store(TR_IDLE, Ordering::Relaxed);
        ship_take(
            &e,
            0,
            &NamedSession(vec![
                Some("Motif M2:capture-1".into()),
                None,
                Some("system:capture_2".into()),
            ]),
            &tx,
        );
        let mut got: Vec<(Option<String>, Vec<f32>)> = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            if let Evt::Take {
                track,
                data,
                preview,
                device,
                ..
            } = ev
            {
                assert_eq!(track, 0);
                assert!(!preview);
                got.push((device, data.to_vec()));
            } else {
                panic!("only takes expected, got {ev:?}");
            }
        }
        assert_eq!(got.len(), 2, "one clip per ticked device, not one mix");
        assert_eq!(got[0].0.as_deref(), Some("Motif M2:capture-1"));
        assert_eq!(got[1].0.as_deref(), Some("system:capture_2"));
        assert!(got[0].1.iter().all(|&v| (v - 0.25).abs() < 1e-6));
        assert!(got[1].1.iter().all(|&v| (v + 0.5).abs() < 1e-6));
    }

    /// v216 (rec-out0 report): the shared self-output classifier. Positives:
    /// slooper's own pool outputs in every JACK separator flavor, and the
    /// renamed second instance's own ports against its own name. Negatives:
    /// own INPUTS, a *different* slooper instance's outputs (legitimate
    /// external input), name-sharing clients, out-of-pool indices, and
    /// malformed/no-prefix names.
    #[test]
    fn v216_helper_classifies_self_out_ports() {
        for (client, port) in [
            ("slooper", "slooper:out0"),
            ("slooper", "slooper:out15"),
            ("slooper", "slooper.out0"),
            ("slooper", "slooper/out3"),
            ("slooper", "slooper-out7"),
            ("slooper-1", "slooper-1:out0"),
        ] {
            assert!(
                is_self_output_port(client, port),
                "{port} must classify as {client}'s own output"
            );
        }
        for (client, port) in [
            ("slooper", "slooper:in0"),
            ("slooper", "slooper-1:out0"),
            ("slooper", "sloppertv:out0"),
            ("slooper", "M Series Pro:capture_FL"),
            ("slooper", "slooper:out16"),
            ("slooper", "slooper:out"),
            ("slooper", "slooper:"),
            ("slooper", "slooper"),
            ("slooper", "out0"),
            ("slooper", "slooper:out0x"),
        ] {
            assert!(
                !is_self_output_port(client, port),
                "{port} must NOT classify as {client}'s own output"
            );
        }
    }

    /// v216 (rec-out0 report): an 'aud' fan run whose input roster contains
    /// slooper's OWN output port ships NO take for that slot — even though
    /// the slot captured real signal (the self-loop carries the master mix,
    /// so the v199 silence floor never catches it). Every external device
    /// still ships its own labeled take, unchanged.
    #[test]
    fn v216_ship_skips_self_output_slot() {
        let e = Engine::new();
        e.ensure_dev_bufs();
        let (tx, rx) = std::sync::mpsc::sync_channel::<Evt>(32);
        let tx = EvtTx(tx); // v251: ping-on-send sender
        e.start_rec(0);
        e.fan_start[0].store(0, Ordering::Relaxed);
        e.fan_live[0].store(true, Ordering::Relaxed);
        e.fan_mask.store(0b111, Ordering::Relaxed);
        for k in 0..64u32 {
            e.dev_write(0, k, 0.25);
            e.dev_write(1, k, 0.75); // the self slot WITH signal
            e.dev_write(2, k, -0.5);
        }
        e.dev_len.store(64, Ordering::Relaxed);
        e.rec_state[0].store(TR_IDLE, Ordering::Relaxed);
        ship_take(
            &e,
            0,
            &NamedSession(vec![
                Some("Motif M2:capture-1".into()),
                Some("slooper:out0".into()),
                Some("system:capture_2".into()),
            ]),
            &tx,
        );
        let mut got: Vec<(String, Vec<f32>)> = Vec::new();
        let mut echoed = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                Evt::Take {
                    track,
                    data,
                    preview,
                    device,
                    ..
                } => {
                    assert_eq!(track, 0);
                    assert!(!preview, "skipped slot must not leak as a preview take");
                    got.push((device.unwrap_or_default(), data.to_vec()));
                }
                Evt::TrackNotice { ref rest, .. }
                    if rest.contains("own output") && rest.contains("slooper:out0") =>
                {
                    echoed = true;
                }
                other => panic!("unexpected event {other:?}"),
            }
        }
        assert_eq!(
            got.iter().map(|(d, _)| d.as_str()).collect::<Vec<_>>(),
            vec!["Motif M2:capture-1", "system:capture_2"],
            "the self-out slot ships nothing; externals ship as before"
        );
        assert!(got[0].1.iter().all(|&v| (v - 0.25).abs() < 1e-6));
        assert!(got[1].1.iter().all(|&v| (v + 0.5).abs() < 1e-6));
        assert!(echoed, "the skipped self-output is named in an echo, not silent");
    }

    /// v216: a fan run where the ONLY captured slot is slooper's own output
    /// must end like any non-shipped run: zero takes, the discard echo, and
    /// the ghost-kill event — no clip, no lingering live ghost.
    #[test]
    fn v216_self_only_run_discards_ghost() {
        let e = Engine::new();
        e.ensure_dev_bufs();
        let (tx, rx) = std::sync::mpsc::sync_channel::<Evt>(32);
        let tx = EvtTx(tx); // v251: ping-on-send sender
        e.start_rec(0);
        e.fan_start[0].store(0, Ordering::Relaxed);
        e.fan_live[0].store(true, Ordering::Relaxed);
        e.fan_mask.store(0b10, Ordering::Relaxed);
        for k in 0..32u32 {
            e.dev_write(1, k, 0.5);
        }
        e.dev_len.store(32, Ordering::Relaxed);
        e.rec_state[0].store(TR_IDLE, Ordering::Relaxed);
        ship_take(
            &e,
            0,
            &NamedSession(vec![None, Some("slooper:out0".into())]),
            &tx,
        );
        let mut took = false;
        let mut echo = false;
        let mut discard = false;
        let mut ghost = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                Evt::Take { .. } => took = true,
                Evt::TrackNotice { ref rest, .. } if rest.contains("own output") => echo = true,
                Evt::TrackNotice { ref rest, .. } if rest.contains("empty take discarded") => discard = true,
                Evt::TakeDiscarded { track: 0 } => ghost = true,
                other => panic!("unexpected event {other:?}"),
            }
        }
        assert!(!took, "the self-output slot ships no clip");
        assert!(echo && discard && ghost, "echo + discard + ghost-kill all fire");
    }

    /// v216 seam law: the self-output block must live at exactly ONE site
    /// per layer — the JACK apply refusal, the live-name session override,
    /// and the shared ship gate. Needles are assembled with `concat!` so
    /// this test's own text can never satisfy its scan (source-pin
    /// vacuity law); comment-prefixed lines never count (active-call law).
    #[test]
    fn v216_self_block_lives_at_both_seams() {
        let jack = include_str!("jack.rs");
        let me = include_str!("mod.rs");
        let active = |src: &str, needle: &str| -> usize {
            src.lines()
                .filter(|l| !l.trim_start().starts_with("//"))
                .filter(|l| l.contains(needle))
                .count()
        };
        assert_eq!(
            active(jack, concat!("is_self_output_port", "(client.name(), &src)")),
            1,
            "apply_layout must refuse self-input wiring at exactly one active site"
        );
        assert_eq!(
            active(jack, concat!("is_self_output_port", "(c.as_client().name(), name)")),
            1,
            "JackSession must override is_self_output against the LIVE client name"
        );
        assert_eq!(
            active(me, concat!("session.is_self_output", "(d)")),
            1,
            "the shared ship gate must be the single OS-neutral block point"
        );
    }

    /// v172 R7 RETARGETED by v199: with nothing ticked the run still
    /// advanced slot 0 on the summed dry input — but a take that captured
    /// no signal must NOT place a blank clip (the connected-but-unused
    /// input-port report): zero takes ship, a discard echo and the
    /// ghost-kill event do instead.
    #[test]
    fn v172_ship_zero_devices_discards_silent() {
        let e = Engine::new();
        e.ensure_dev_bufs();
        let (tx, rx) = std::sync::mpsc::sync_channel::<Evt>(32);
        let tx = EvtTx(tx); // v251: ping-on-send sender
        e.start_rec(0);
        e.fan_start[0].store(0, Ordering::Relaxed);
        e.fan_live[0].store(true, Ordering::Relaxed);
        e.fan_mask.store(0, Ordering::Relaxed);
        for k in 0..32u32 {
            e.dev_write(0, k, 0.0);
        }
        e.dev_len.store(32, Ordering::Relaxed);
        e.rec_state[0].store(TR_IDLE, Ordering::Relaxed);
        ship_take(&e, 0, &NamedSession(vec![]), &tx);
        let mut notice = false;
        let mut discarded = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                Evt::TrackNotice { ref rest, .. } if rest.contains("empty take discarded") => notice = true,
                Evt::TakeDiscarded { track: 0 } => discarded = true,
                other => panic!("no clip may ship from a silent take, got {other:?}"),
            }
        }
        assert!(notice, "the discard echo ships");
        assert!(discarded, "the ghost-kill event ships alongside it");
    }

    /// v199 AC1/AC5 (root-cause pin, RED pre-fix): a fan run with a
    /// connected-but-silent slot (port connected, nothing playing into it
    /// — digital zero) and one live slot ships EXACTLY ONE clip, carrying
    /// the capturing device's name. The silent device gets a discard
    /// Notice naming it; a live take shipped, so no ghost-kill event.
    #[test]
    fn v199_fan_silent_slot_ships_no_clip() {
        let e = Engine::new();
        e.ensure_dev_bufs();
        let (tx, rx) = std::sync::mpsc::sync_channel::<Evt>(32);
        let tx = EvtTx(tx); // v251: ping-on-send sender
        e.start_rec(0);
        e.fan_start[0].store(0, Ordering::Relaxed);
        e.fan_live[0].store(true, Ordering::Relaxed);
        e.fan_mask.store(0b011, Ordering::Relaxed); // slots 0+1 connected
        for k in 0..64u32 {
            e.dev_write(0, k, 0.0); // connected-but-unused port
            e.dev_write(1, k, 0.5);
        }
        e.dev_len.store(64, Ordering::Relaxed);
        e.rec_state[0].store(TR_IDLE, Ordering::Relaxed);
        ship_take(
            &e,
            0,
            &NamedSession(vec![
                Some("system:capture_1".into()),
                Some("system:capture_2".into()),
            ]),
            &tx,
        );
        let mut takes: Vec<(Option<String>, Vec<f32>)> = Vec::new();
        let mut notices: Vec<String> = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            match ev {
                Evt::Take { track, data, preview, device, .. } => {
                    assert_eq!(track, 0);
                    assert!(!preview);
                    takes.push((device, data.to_vec()));
                }
                Evt::TrackNotice { rest, .. } => notices.push(rest),
                other => {
                    panic!("a silent slot must ship nothing at all, got {other:?}")
                }
            }
        }
        assert_eq!(takes.len(), 1, "one clip per CAPTURING device — silence ships nothing");
        assert_eq!(
            takes[0].0.as_deref(),
            Some("system:capture_2"),
            "the shipped clip carries the live device's name"
        );
        assert!(takes[0].1.iter().all(|&v| (v - 0.5).abs() < 1e-6));
        assert!(
            notices.iter().any(|m| m.contains("capture_1")),
            "the discarded device is named in the echo: {notices:?}"
        );
    }

    /// v199 AC2: an all-silent fan run ships NO clip and kills the live
    /// ghost (`Evt::TakeDiscarded`) exactly like an empty stop.
    #[test]
    fn v199_fan_all_silent_discards_ghost() {
        let e = Engine::new();
        e.ensure_dev_bufs();
        let (tx, rx) = std::sync::mpsc::sync_channel::<Evt>(32);
        let tx = EvtTx(tx); // v251: ping-on-send sender
        e.start_rec(5);
        e.fan_start[5].store(0, Ordering::Relaxed);
        e.fan_live[5].store(true, Ordering::Relaxed);
        e.fan_mask.store(0b100, Ordering::Relaxed);
        for k in 0..48u32 {
            e.dev_write(2, k, 0.0);
        }
        e.dev_len.store(48, Ordering::Relaxed);
        e.rec_state[5].store(TR_IDLE, Ordering::Relaxed);
        ship_take(&e, 5, &NamedSession(vec![Some("Mic".into()); 3]), &tx);
        let mut discarded = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                Evt::Take { .. } => panic!("a silent take must never place a clip"),
                Evt::TakeDiscarded { track: 5 } => discarded = true,
                Evt::TrackNotice { .. } => {}
                other => panic!("unexpected {other:?}"),
            }
        }
        assert!(discarded, "the ghost-kill event ships when nothing was captured");
    }

    /// v199 (class fix — sibling ship path): the legacy per-track path
    /// (preview / loop commits / plain takes) discards a full-length
    /// silent capture the same way. No blank clip can land from ANY path.
    #[test]
    fn v199_legacy_silent_take_discarded() {
        let e = Engine::new();
        let (tx, rx) = std::sync::mpsc::sync_channel::<Evt>(32);
        let tx = EvtTx(tx); // v251: ping-on-send sender
        e.start_rec(1); // fan_live stays false: the legacy per-track path
        for _ in 0..1024 {
            assert!(!e.rec_sample(1, 0.0)); // non-empty, but digital zero
        }
        e.rec_state[1].store(TR_IDLE, Ordering::Relaxed);
        ship_take(&e, 1, &NullSession, &tx);
        let mut notice = false;
        let mut discarded = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                Evt::Take { .. } => panic!("a silent legacy take must not ship"),
                Evt::TrackNotice { ref rest, .. } if rest.contains("empty take discarded") => notice = true,
                Evt::TakeDiscarded { track: 1 } => discarded = true,
                other => panic!("unexpected {other:?}"),
            }
        }
        assert!(notice, "silent reads as empty: the same discard echo");
        assert!(discarded);
    }

    /// v199: the silence floor law, both polarities + NaN-as-signal
    /// (never silently drop corrupted data).
    #[test]
    fn v199_silent_floor_law() {
        assert!(!take_captured(&[0.0; 8]), "digital silence is not a capture");
        assert!(
            !take_captured(&[4e-6, -9e-6, 0.0]),
            "sub-floor fizz (< -100 dBFS) is converter hiss, not signal"
        );
        assert!(take_captured(&[0.0, 2e-5, 0.0]), "at/above the floor is signal");
        assert!(take_captured(&[0.0, 1e-3, 0.0]));
        assert!(take_captured(&[f32::NAN]), "NaN is kept, never dropped as silence");
    }

    /// v172 (root cause of the "recording always makes 2 clips" report):
    /// a user-stopped take must ship exactly once AND leave the capacity
    /// claim empty. The v0.10 64→128 widening inverted the stop path's
    /// clear into `mark_take_pending` (a SET), so the next idle claim
    /// shipped the same take a second time.
    #[test]
    fn v172_user_stop_ships_once_not_twice() {
        let e = Engine::new();
        let (tx, rx) = std::sync::mpsc::sync_channel::<Evt>(32);
        let tx = EvtTx(tx); // v251: ping-on-send sender
        toggle_record(&e, 2, &NullSession, &tx); // arm
        assert_eq!(e.rec_state_of(2), TR_REC);
        for _ in 0..128u32 {
            assert!(!e.rec_sample(2, 0.5));
        }
        toggle_record(&e, 2, &NullSession, &tx); // stop + ship
        let mut takes = 0;
        while let Ok(ev) = rx.try_recv() {
            if matches!(ev, Evt::Take { .. }) {
                takes += 1;
            }
        }
        assert_eq!(takes, 1, "the stop ships exactly one take");
        assert_eq!(
            e.claim_takes(),
            0,
            "the stop must CLEAR the pending bit — a set bit re-ships the same take"
        );
    }

    /// v172 R9: the v169 live ghost follows a rolling fan take by reading
    /// the PRIMARY (lowest ticked) device slot — the per-track buffer stays
    /// empty for a fan take, so a pump that still read it would stream
    /// silence.
    #[test]
    fn v172_pump_streams_primary_device_slot() {
        let e = Engine::new();
        e.ensure_dev_bufs();
        let (tx, rx) = std::sync::mpsc::sync_channel::<Evt>(32);
        let tx = EvtTx(tx); // v251: ping-on-send sender
        e.start_rec(3);
        e.rec_at[3].store(500, Ordering::Relaxed);
        e.fan_start[3].store(0, Ordering::Relaxed);
        e.fan_live[3].store(true, Ordering::Relaxed);
        e.fan_mask.store(0b110, Ordering::Relaxed); // slots 1+2 ticked: primary = 1
        for k in 0..40u32 {
            e.dev_write(1, k, 0.75);
            e.dev_write(2, k, -0.75);
        }
        e.dev_len.store(40, Ordering::Relaxed);
        let mut sent = [(0u64, 0u64); MAX_LOOPS];
        pump_live_takes(&e, &tx, &mut sent);
        let mut streamed = false;
        while let Ok(ev) = rx.try_recv() {
            if let Evt::TakeProgress { track, at, frames } = ev {
                assert_eq!((track, at), (3, 500));
                assert_eq!(frames.len(), 40);
                assert!(frames.iter().all(|&v| (v - 0.75).abs() < 1e-6),
                    "ghost streams the PRIMARY slot (slot 1), not slot 2");
                streamed = true;
            } else {
                panic!("only progress expected, got {ev:?}");
            }
        }
        assert!(streamed, "the ghost grows from the fan table");
        // No new frames -> no re-stream (sent bookkeeping advanced).
        pump_live_takes(&e, &tx, &mut sent);
        assert!(rx.try_recv().is_err(), "no delta -> no progress event");
    }

    /// v201 AC1: the live ghost's frame stream IS the committed take —
    /// summed pump deltas over several ticks equal the shared fan cursor
    /// exactly (no over- or under-count vs real capture time), and the
    /// final `copy_dev_take` span for EVERY slot matches what was watched.
    #[test]
    fn v201_ghost_fan_stream_equals_committed_take() {
        let e = Engine::new();
        e.ensure_dev_bufs();
        let (tx, rx) = std::sync::mpsc::sync_channel::<Evt>(64);
        let tx = EvtTx(tx); // v251: ping-on-send sender
        e.start_rec(2);
        e.rec_at[2].store(1000, Ordering::Relaxed);
        e.fan_start[2].store(0, Ordering::Relaxed);
        e.fan_live[2].store(true, Ordering::Relaxed);
        e.fan_mask.store(0b11, Ordering::Relaxed); // slots 0+1 ticked: primary = 0
        let mut sent = [(0u64, 0u64); MAX_LOOPS];
        let mut ghost = 0usize;
        let mut prev = 0u32;
        for end in [300u32, 900, 1600] {
            for k in prev..end {
                e.dev_write(0, k, 0.4);
                e.dev_write(1, k, -0.2);
            }
            prev = end;
            e.dev_len.store(end, Ordering::Relaxed);
            pump_live_takes(&e, &tx, &mut sent);
            while let Ok(ev) = rx.try_recv() {
                if let Evt::TakeProgress { track, at, frames } = ev {
                    assert_eq!((track, at), (2, 1000));
                    assert!(
                        frames.iter().all(|&v| (v - 0.4).abs() < 1e-6),
                        "the ghost streams the primary slot"
                    );
                    ghost += frames.len();
                } else {
                    panic!("only progress expected, got {ev:?}");
                }
            }
        }
        assert_eq!(ghost, 1600, "ghost frames == shared cursor advance == capture time");
        assert_eq!(e.copy_dev_take(2, 0).len(), ghost, "committed slot 0 == what was watched");
        assert_eq!(e.copy_dev_take(2, 1).len(), ghost, "committed slot 1 == what was watched");
        assert_eq!(e.fan_frames_of(2) as usize, ghost, "the pump's cursor view agrees too");
    }

    /// v201: the `fan_start` latency-skip offset counts OUT of BOTH the
    /// ghost and the commit — frames written before the run's start offset
    /// stream to neither, so ghost == commit stays exact across the skip.
    #[test]
    fn v201_ghost_skips_fan_latency_offset() {
        let e = Engine::new();
        e.ensure_dev_bufs();
        let (tx, rx) = std::sync::mpsc::sync_channel::<Evt>(16);
        let tx = EvtTx(tx); // v251: ping-on-send sender
        e.start_rec(7);
        e.rec_at[7].store(500, Ordering::Relaxed);
        e.fan_start[7].store(64, Ordering::Relaxed); // 64 frames latency skip
        e.fan_live[7].store(true, Ordering::Relaxed);
        e.fan_mask.store(0b1, Ordering::Relaxed);
        let mut sent = [(0u64, 0u64); MAX_LOOPS];
        for k in 0..40u32 {
            e.dev_write(0, k, 0.6);
        }
        e.dev_len.store(40, Ordering::Relaxed);
        pump_live_takes(&e, &tx, &mut sent);
        assert!(
            rx.try_recv().is_err(),
            "frames below the run's start offset stream nothing to the ghost"
        );
        for k in 40..104u32 {
            e.dev_write(0, k, 0.6);
        }
        e.dev_len.store(104, Ordering::Relaxed);
        pump_live_takes(&e, &tx, &mut sent);
        let mut ghost = 0usize;
        while let Ok(ev) = rx.try_recv() {
            if let Evt::TakeProgress { frames, .. } = ev {
                ghost += frames.len();
            } else {
                panic!("progress only expected, got {ev:?}");
            }
        }
        assert_eq!(ghost, 40, "ghost counts only frames past the skip");
        assert_eq!(
            e.copy_dev_take(7, 0).len(),
            ghost,
            "commit == watched (the skip applies to both sides)"
        );
    }

    /// v172: the RT half of the fan capture cannot be unit-driven (Proc is
    /// built in the JACK activation factory — w4 doctrine), so the wiring
    /// is source-pinned: plain takes skip the summed capture, the shared
    /// cursor writes every snapshotted slot, and the run bookkeeping
    /// (start snapshot / freeze / capacity stop) is in place.
    #[test]
    fn v172_rt_fan_capture_wired() {
        let src = include_str!("mod.rs").replace("\r\n", "\n");
        let body = super::w4_tests::extract_fn(&src, "fn process_block_core(");
        // Plain audio takes must NOT get the summed dry sample any more…
        assert!(
            body.contains("if fan_now & (1u128 << t) != 0 {"),
            "fan tracks must skip the summed rec_sample capture"
        );
        // …they are captured per slot under the shared cursor instead.
        assert!(
            body.contains("if self.dev_run {") && body.contains("self.engine.dev_write(s, off, v);"),
            "per-slot fan capture must write under the shared cursor"
        );
        assert!(
            body.contains("if fan_mask_run == 0 {"),
            "the zero-device fallback (slot 0 on the summed dry) must stay wired"
        );
        // Run bookkeeping: in_mask snapshot at start, cursor reset, capacity stop.
        assert!(
            body.contains(".fan_mask\n                        .store(in_mask & ((1u64 << MAX_SLOTS) - 1)"),
            "the run must snapshot the connected slots (selection locked at start)"
        );
        assert!(
            body.contains("self.engine.dev_len.store(0, Ordering::Relaxed);"),
            "a fresh run must reset the shared cursor"
        );
        assert!(
            body.contains("if self.dev_run && self.engine.dev_len_of() >= LOOP_CAP {"),
            "the shared capacity stop must end every rolling fan take"
        );
    }

    /// Latency compensation is a START-of-take skip: a fresh recording
    /// discards its first `latency` input samples (so the button click that
    /// started it — a few ms late through the mic — lands at content[0]),
    /// while everything after the skip is captured live.
    /// Live input monitoring defaults on and mutes ONLY the pass-through
    /// gain when switched off (regression pin for the Settings toggle).
    #[test]
    fn monitoring_toggle_gates_live_input() {
        let e = Engine::new();
        assert!(e.monitor_on(), "monitoring defaults on (current behavior)");
        assert_eq!(e.monitor_amp(0.75), 0.75);
        e.set_monitor_on(false);
        assert_eq!(e.monitor_amp(0.75), 0.0, "off mutes the pass-through");
        e.set_monitor_on(true);
        assert_eq!(e.monitor_amp(0.75), 0.75, "back on restores it");
    }

    #[test]
    fn latency_skips_silence_at_recording_start() {
        let e = Engine::new();
        e.latency.store(5, Ordering::Relaxed);
        e.start_rec(0);
        assert_eq!(e.rec_state_of(0), TR_REC);
        for k in 1..=10 {
            assert!(!e.rec_sample(0, k as f32));
        }
        // The first 5 samples were discarded; content starts at sample #6 —
        // exactly the latency-compensated moment.
        let (_at, data, _pv) = e.copy_take(0);
        assert_eq!(&data[..], &[6.0, 7.0, 8.0, 9.0, 10.0]);

        // A second take re-arms from the current latency, and a latency of 0
        // records immediately.
        e.latency.store(0, Ordering::Relaxed);
        e.start_rec(0);
        assert!(!e.rec_sample(0, 42.0));
        assert_eq!(e.rec_len_of(0), 1);
        assert_eq!(e.rec_read(0, 0), 42.0);
    }

    /// Changing the latency mid-take must not retroactively shift the
    /// recording in progress: the skip is armed at start_rec time.
    #[test]
    fn latency_change_mid_take_does_not_shift_recording() {
        let e = Engine::new();
        e.latency.store(3, Ordering::Relaxed);
        e.start_rec(0);
        assert!(!e.rec_sample(0, 1.0)); // consumes one armed skip
        e.latency.store(5000, Ordering::Relaxed); // huge change mid-take
        assert!(!e.rec_sample(0, 2.0)); // armed skip has 2 left
        assert!(!e.rec_sample(0, 3.0)); // ...and captures nothing more
        assert!(!e.rec_sample(0, 4.0)); // skip exhausted: capture resumes
        let (_at, data, _pv) = e.copy_take(0);
        assert_eq!(
            &data[..],
            &[4.0],
            "only the samples after the armed 3-sample skip"
        );
    }

    #[test]
    fn rec_sample_never_overshoots_capacity() {
        let e = Engine::new();
        // Fill exactly to capacity, one sample at a time (RT path).
        for _ in 0..LOOP_CAP {
            assert!(!e.rec_sample(0, 1.0));
        }
        assert_eq!(e.rec_len_of(0), LOOP_CAP);
        // Once full, further samples must report "full" and must not push the
        // counter past LOOP_CAP.
        for _ in 0..1024 {
            assert!(e.rec_sample(0, 0.0));
        }
        assert_eq!(e.rec_len_of(0), LOOP_CAP);
    }

    /// v0.9: per-clip gain + fades must be sample-accurate in the mixdown
    /// (this exercises the export path; the live path shares `fade_at`).
    #[test]
    fn v09_clip_gain_and_fade_shape_render() {
        let a: Arc<[f32]> = Arc::from(vec![1.0f32; 4000]);
        let mut arr = Arrangement::new();
        let mut cl = Clip::new(0, 0);
        cl.gain = 0.5;
        cl.fade_in = 1000;
        cl.fade_out = 1000;
        arr.insert(0, 0, cl);
        let e = Engine::new();
        e.set_project(Arc::new(vec![a]), Arc::new(arr), 4000);
        let out = e.render_project().expect("clips exist");
        assert!(out[0].abs() < 1e-4, "fade-in starts silent, got {}", out[0]);
        assert!((out[500] - 0.25).abs() < 1e-3, "mid fade-in ~ half gain");
        assert!((out[2000] - 0.5).abs() < 1e-3, "body carries the gain");
        assert!((out[3500] - 0.25).abs() < 1e-3, "mid fade-out ~ half gain");
        assert!(out[3999].abs() < 1e-3, "fade-out lands on silence");
    }

    /// v0.9: splitting a clip must not change a single sample — the right
    /// half continues the source at the matching offset.
    #[test]
    fn v09_split_renders_identically() {
        let a: Arc<[f32]> = Arc::from(
            (0..4000)
                .map(|k| if k < 2000 { 0.25f32 } else { 0.75 })
                .collect::<Vec<f32>>(),
        );
        let whole = Clip::new(0, 0);
        let mut arr1 = Arrangement::new();
        arr1.insert(0, 0, whole);
        let e1 = Engine::new();
        e1.set_project(Arc::new(vec![a.clone()]), Arc::new(arr1), 4000);
        let before = e1.render_project().unwrap();

        let (l, r) = whole.split_at(2000, a.len() as u64).unwrap();
        let mut arr2 = Arrangement::new();
        arr2.insert(0, 0, l);
        arr2.insert(0, 0, r);
        let e2 = Engine::new();
        e2.set_project(Arc::new(vec![a]), Arc::new(arr2), 4000);
        let after = e2.render_project().unwrap();
        let diff = before
            .iter()
            .zip(after.iter())
            .fold(0f32, |m, (x, y)| m.max((x - y).abs()));
        assert!(diff < 1e-9, "split changed the render by {diff}");
    }

    /// v0.9: MIDI clips carry the same clip properties — gain and the fade
    /// ramp scale NOTE VELOCITY (reaper-style item volume), silent parts
    /// drop the note entirely.
    #[test]
    fn v09_fade_scales_midi_velocity() {
        use crate::midipat::{Pattern, PPQ};
        let mut pat = Pattern::new(120);
        // beat 0 (fade-in, sample 0), beat 1 (24000 samples: past the fade)
        for start in [0u32, PPQ as u32] {
            pat.notes.push(crate::midipat::Note {
                ch: 0,
                note: 60,
                vel: 100,
                press: 0,
                start,
                len: (PPQ / 2) as u32,
                bend: None,
            });
        }
        let mut cl = Clip::new(0, 0);
        cl.fade_in = 4800; // 100 ms
        let mut ev = Vec::new();
        stage_midi_events(&pat, &cl, 48_000, crate::tempo::TickCtx::legacy(), &mut ev);
        let ons: Vec<_> = ev.iter().filter(|e| e.1 == 3).cloned().collect();
        assert_eq!(ons.len(), 1, "note inside the silent fade start drops");
        assert_eq!(ons[0].0, 24000);
        assert_eq!(ons[0].4, 100);
        // Pure gain halves the velocity; 4x clamps at 127.
        let mut cl2 = Clip::new(0, 0);
        cl2.gain = 0.5;
        ev.clear();
        stage_midi_events(&pat, &cl2, 48_000, crate::tempo::TickCtx::legacy(), &mut ev);
        let ons: Vec<_> = ev.iter().filter(|e| e.1 == 3).cloned().collect();
        assert_eq!(ons.len(), 2);
        assert!(ons.iter().all(|e| e.4 == 50), "gain 0.5: {ons:?}");
        let mut cl3 = Clip::new(0, 0);
        cl3.gain = 4.0;
        ev.clear();
        stage_midi_events(&pat, &cl3, 48_000, crate::tempo::TickCtx::legacy(), &mut ev);
        let ons: Vec<_> = ev.iter().filter(|e| e.1 == 3).cloned().collect();
        assert!(ons.iter().all(|e| e.4 == 127), "gain clamps: {ons:?}");
    }

    /// v333 (card t_497ae33c — user: "pitch bend MIDI commands
    /// specifically aren't being sent to plugins"): a bend DRAWN IN THE
    /// PIANO ROLL must reach a hosted plugin through the FULL live chain —
    /// pattern -> stage_track_events (the JACK-callback stager, kind-7
    /// materialization + curve-region lane skip) -> stage_edo -> queue
    /// (BendMirror curve arm) -> partition -> plugin event list — with
    /// ZERO drops. The v103/v297 pins prove the wire law from raw 0xE0
    /// bytes onward; nothing drove the chain from the PATTERN side, which
    /// is exactly where the regression lived: the fresh-epoch per-event
    /// RPN0 re-burst multiplied the dense curve stream 7× and overflowed
    /// the per-block event pool (pre-fix: 1545 drops in the first block,
    /// the curve's tail eaten) — and the f32-ULP widen announced 8 st for
    /// a +7 st curve (pre-fix RPN0-msb=8).
    ///
    /// Track range 2 st; the drawn curve demands +7 st. The queue must
    /// auto-widen to EXACTLY 7 st and announce it over RPN0 (nothing else
    /// in this session can announce 7), and the curve stream must DELIVER
    /// every bend: a fresh fixture instance reads 0.0, and the note-end
    /// recenter after a +7 st ramp lands 8192 as the last delivered bend.
    #[test]
    fn v333_repro_roll_curve_bend_reaches_clap_plugin() {
        use crate::midipat::{Note, NoteBend, Pattern, PPQ};
        use crate::vsthost::StageEntry as _;

        let e = crate::claphost::tests::fixture_entry("gain");
        e.set_bend_range(2);

        // The pattern the user draws in the roll: one note carrying a
        // 0 -> +7 st ramp curve.
        let mut pat = Pattern::new(120);
        pat.notes.push(Note {
            ch: 0,
            note: 60,
            vel: 100,
            press: 0,
            start: 0,
            len: PPQ as u32,
            bend: Some(0),
        });
        pat.note_bends
            .push(NoteBend::new([(0.0f32, 0.0f32), (1.0f32, 700.0f32)]));
        pat.len_ticks = PPQ as u32;

        let mut arr = Arrangement::new();
        arr.insert(0, 0, Clip::new(0, 0));
        let midi_cache: Vec<Option<Arc<Pattern>>> = vec![Some(Arc::new(pat))];
        let regions: Vec<Vec<(u32, u32)>> =
            vec![midi_cache[0].as_ref().unwrap().curve_regions()];

        // THE live block stager — the JACK callback's own call, simulated
        // FAITHFULLY: engine-block-sized feed/drain cycles (the real
        // callback never feeds more than one block's events per call).
        const BLOCK: usize = 512;
        let mut ev: Vec<(usize, u8, u8, u8, u8)> = Vec::new();
        let mut evq: Vec<(usize, [u8; 3])> = Vec::new();
        let mut res = EdoRes::default();
        let sil = vec![0.0f32; BLOCK];
        let mut out = vec![0.0f32; BLOCK];
        let mut ring = 0u64;
        let mut total = 0usize;
        let mut n7 = 0usize;
        for p0 in (0..48_000).step_by(BLOCK) {
            let span_end = (p0 + BLOCK) as u64;
            ev.clear();
            stage_track_events(
                0,
                &arr,
                &midi_cache,
                &regions,
                &[],
                false,
                true,
                p0 as u64,
                span_end,
                BLOCK,
                48_000,
                crate::tempo::TickCtx::legacy(),
                &mut ev,
                &mut ring,
                None,
            );
            n7 += ev.iter().filter(|x| x.1 == 7).count();
            total += ev.len();
            // The exact live mapper + the queue choke point.
            evq.clear();
            for &(off, kind, ch, d1, d2) in ev.iter() {
                stage_edo(&mut evq, off.min(BLOCK), kind, ch, d1, d2, &mut res, false);
            }
            e.process_with_midi(&sil, &mut out, &evq);
        }
        eprintln!(
            "v333 repro: {total} events staged over 94 blocks ({n7} kind-7 curve); RPN0-msb={:?} last-bend={:?} drops={}",
            e.plug_value(5),
            e.plug_value(4),
            e.midi_drops()
        );
        assert!(n7 > 0, "the drawn curve materialized NO kind-7 events at all");
        assert_eq!(
            e.plug_value(5),
            Some(7.0),
            "the curve's auto-widened +7 st range reached the plugin's RPN0 input"
        );
        assert_eq!(
            e.plug_value(4),
            Some(8192.0),
            "curve bend events were DELIVERED (last = the note-end recenter)"
        );
        // Direction + magnitude at the plugin side (AC 2b): the +7 st ramp
        // at the announced range 7 peaks at FULL UP deflection — the
        // signed extreme observer (fixture probe id 10) reads +8191. The
        // pre-epsilon-fix range 8 would peak at +7167 (7*8191/8).
        assert_eq!(
            e.plug_value(10),
            Some(8191.0),
            "plugin-side bend extreme: +7 st = full UP deflection at range 7"
        );
        assert_eq!(e.midi_drops(), 0, "the curve stream never overflows the queue");
    }

    /// Helper: two assets, track 0 clip at 0, track 1 clip offset by 1000.
    fn two_track_project() -> (Arc<Engine>, Arc<[f32]>, Arc<[f32]>) {
        let a0: Arc<[f32]> = Arc::from(vec![0.5f32; 2000]);
        let a1: Arc<[f32]> = Arc::from(vec![0.25f32; 2000]);
        let mut arr = Arrangement::new();
        arr.insert(0, 0, Clip::new(0, 0));
        arr.insert(1, 0, Clip::new(1, 1000));
        let e = Engine::new();
        e.set_project(Arc::new(vec![a0.clone(), a1.clone()]), Arc::new(arr), 4000);
        (e, a0, a1)
    }

    #[test]
    fn render_project_places_mutes_and_mixes() {
        let (e, _a0, _a1) = two_track_project();
        let out = e.render_project().expect("clips exist");
        assert_eq!(out.len(), 4000);
        // [0,1000): only track 0's asset (unity trims, centre pan).
        assert!((out[500] - 0.5).abs() < 1e-6);
        // [1000,2000): both assets summed additively.
        assert!((out[1500] - 0.75).abs() < 1e-6);
        // [2000,3000): track 1 only.
        assert!((out[2500] - 0.25).abs() < 1e-6);
        assert!((out[3999]).abs() < 1e-9, "past the last clip is silence");

        // Stopping a track mutes it in the render (the mix truth).
        e.set_track_on(0, false);
        let out = e.render_project().unwrap();
        assert!(out[500].abs() < 1e-9);
        assert!((out[2500] - 0.25).abs() < 1e-6);

        // Volume trim rides the render.
        e.set_track_on(0, true);
        e.set_loop_vol(1, 0.5);
        let out = e.render_project().unwrap();
        assert!((out[2500] - 0.125).abs() < 1e-5, "half volume");

        // Single-track export ignores the mute flag (explicit request).
        e.set_loop_vol(1, 1.0); // reset the trim so the level reads pure
        e.set_track_on(1, false);
        let one = e.render_track(1).unwrap();
        assert!((one[2500] - 0.25).abs() < 1e-5);
    }

    #[test]
    fn render_child_lanes_stack() {
        let a: Arc<[f32]> = Arc::from(vec![0.5f32; 1000]);
        let mut arr = Arrangement::new();
        // Two clips of the same asset overlapping on different lanes.
        arr.insert(4, 0, Clip::new(0, 0));
        arr.insert(4, 1, Clip::new(0, 500));
        let e = Engine::new();
        e.set_project(Arc::new(vec![a]), Arc::new(arr), 2000);
        let out = e.render_project().unwrap();
        assert!((out[250] - 0.5).abs() < 1e-6);
        assert!((out[750] - 1.0).abs() < 1e-6, "lanes sum additively");
    }

    #[test]
    fn render_empty_project_is_none() {
        let e = Engine::new();
        e.set_project(Arc::new(vec![]), Arc::new(Arrangement::new()), 1000);
        assert!(e.render_project().is_none());
        assert!(e.render_track(0).is_none());
    }

    #[test]
    #[ignore = "slow-tier: wall-clock heavy (deep render/scan flow)"]
    fn render_applies_effect_chain() {
        if !crate::fx::rustc_available() {
            return; // environments without a compiler skip the loader
        }
        let dir = std::env::temp_dir().join(format!("slooper-fxrender-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(crate::fx::TEMPLATE_FILE), crate::fx::TEMPLATE_SRC).unwrap();
        let mut reg = crate::fx::Registry::open(dir.clone());
        reg.rescan();
        assert!(reg.desc("template").is_some(), "template must load");

        let e = Engine::new();
        let a: Arc<[f32]> = Arc::from(vec![0.5f32; 4000]);
        let mut arr = Arrangement::new();
        arr.insert(0, 0, Clip::new(0, 0));
        e.set_project(Arc::new(vec![a]), Arc::new(arr), 4000);
        let desc = reg.desc("template").unwrap().clone();

        // No chain: the render is the content itself (trim = 1).
        let plain = e.render_project().unwrap();
        assert!(plain.iter().take(4000).all(|&v| (v - 0.5).abs() < 1e-6));

        // Template at depth 0: exact pass-through, per the ABI contract.
        let inst0 = reg
            .create_instance("template", 48000.0, &[0.0, 4.0, 1.0, 1.0])
            .unwrap();
        e.set_track_fx(
            0,
            TrackFx {
                slots: std::sync::Arc::new(vec![FxSlot::scripted(inst0, desc.clone())]),
            },
        );
        assert_eq!(e.fx_gen(), 1);
        let thru = e.render_project().unwrap();
        assert!(
            thru.iter().take(4000).all(|&v| (v - 0.5).abs() < 1e-3),
            "depth 0 must pass through"
        );

        // depth 1 / mix 1: the tremolo must dip the render (a full LFO
        // cycle lands inside the 4000-sample window at 4 Hz).
        let inst1 = reg
            .create_instance("template", 48000.0, &[1.0, 4.0, 1.0, 1.0])
            .unwrap();
        e.set_track_fx(
            0,
            TrackFx {
                slots: std::sync::Arc::new(vec![FxSlot::scripted(inst1.clone(), desc)]),
            },
        );
        assert_eq!(e.fx_gen(), 2);
        let wet = e.render_project().unwrap();
        let lo = wet.iter().take(4000).copied().fold(f32::MAX, f32::min);
        assert!(lo < 0.45, "tremolo must modulate the render (min was {lo})");
        // Rendering ran on private clones: the live instance is untouched.
        assert_eq!(inst1.param(0), 1.0);
        assert_eq!(e.fx_table()[0].slots().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_project_bounds_the_playhead() {
        let e = Engine::new();
        e.set_project(Arc::new(vec![]), Arc::new(Arrangement::new()), 10_000);
        e.seek_to(9_000);
        // v456 (t_c8215d99): a project can shrink under the playhead — it
        // STAYS (the old clamp-to-new-end law is retired); only proj_len moves.
        e.set_project(Arc::new(vec![]), Arc::new(Arrangement::new()), 1_000);
        assert_eq!(e.pos(), 9_000);
        assert_eq!(e.proj_len(), 1_000);
    }

    #[test]
    fn metro_defaults_roundtrip() {
        let e = Engine::new();
        assert_eq!(e.metro(), (false, 120, 1, 4));
    }

    // ===================== v0.10 acceptance pins (v40 semantics) ============
    //
    // v40 flipped the v0.10 ADDITIVE preview pool (stack up to 12 voices) to
    // a SINGLE replacing voice: rack browsing stacked overlapping previews
    // that never retired and looked like "preview runs constantly". The
    // per-id stop stays (rack row toggle), only the stacking died.

    /// AC8.1/8.2 (v40): a new preview start REPLACES the previous voice —
    /// one preview at a time, with a fresh unique voice id.
    #[test]
    fn v40_preview_new_start_replaces_previous() {
        let e = Engine::new();
        let a: Arc<[f32]> = Arc::from(vec![0.5f32; 100]);
        let b: Arc<[f32]> = Arc::from(vec![0.25f32; 80]);
        e.play_preview(1, a.clone());
        let vid1 = e.preview_snapshot()[0].0;
        e.play_preview(2, b.clone());
        let snap = e.preview_snapshot();
        assert_eq!(snap.len(), 1, "a new start retires the previous voice");
        assert_eq!(snap[0].1, 2, "the NEW asset is the one auditioning");
        assert_ne!(snap[0].0, vid1, "voice ids are unique");
        assert!(e.preview_active());
    }

    #[test]
    fn v40_preview_repeat_same_asset_restarts() {
        let e = Engine::new();
        let a: Arc<[f32]> = Arc::from(vec![0.5f32; 100]);
        e.play_preview(7, a.clone());
        e.play_preview(7, a);
        let snap = e.preview_snapshot();
        assert_eq!(snap.len(), 1, "a repeat restarts — never stacks");
        assert_ne!(snap[0].0, 0);
        assert!(e.preview_active());
    }

    #[test]
    fn v40_preview_stop_clears() {
        let e = Engine::new();
        let a: Arc<[f32]> = Arc::from(vec![0.5f32; 40]);
        e.play_preview(3, a.clone());
        assert!(e.preview_active());
        // Rack toggle on a voice that was already replaced: no-op.
        e.stop_preview_id(1);
        assert!(e.preview_active(), "stopping an absent id keeps the voice");
        // Stopping the live id empties the pool and clears the flag.
        e.stop_preview_id(3);
        assert!(e.preview_snapshot().is_empty());
        assert!(!e.preview_active(), "nothing left: auditions fully stopped");
        // Global stop clears everything at once.
        e.play_preview(5, a);
        e.stop_preview();
        assert!(e.preview_snapshot().is_empty());
        assert!(!e.preview_active());
    }

    #[test]
    fn v40_preview_pool_stays_single() {
        let e = Engine::new();
        for i in 0..30u32 {
            let a: Arc<[f32]> = Arc::from(vec![0.05f32; 20]);
            e.play_preview(i, a);
        }
        let snap = e.preview_snapshot();
        assert_eq!(snap.len(), 1, "single-voice pool: {}", snap.len());
        assert_eq!(snap.last().unwrap().1, 29, "the most recent start survives");
    }

    /// v40: the RT→UI retire handshake. RT drains → flag; UI `take_*`
    /// consumes it EXACTLY once; a fresh start re-arms (clears) it.
    #[test]
    fn v40_drain_flag_roundtrip() {
        let e = Engine::new();
        let a: Arc<[f32]> = Arc::from(vec![0.5f32; 10]);
        e.play_preview(1, a.clone());
        assert!(!e.take_preview_drained(), "no drain yet");
        assert!(!e.preview_pool_empty(), "voice is in the pool");
        e.debug_mark_auditions_drained(); // simulate the RT drain branch
        assert!(e.take_preview_drained(), "flag consumed exactly once");
        assert!(!e.take_preview_drained(), "flag cleared by the take");
        assert!(e.take_aud_drained(), "audition flag mirrored too");
        // A fresh start must never inherit the drain flag.
        e.debug_mark_auditions_drained();
        e.play_preview(2, a);
        assert!(!e.take_preview_drained(), "new start disarms the old flag");
    }

    /// AC7.2: per-block work scales with ACTIVE tracks, not the 128
    /// capacity — the compact lists must hold exactly the sounding ones.
    #[test]
    fn v10_active_track_list_compact() {
        let mut audible = [true; MAX_LOOPS];
        let no = [false; MAX_LOOPS];
        let mut midi_live = [false; MAX_LOOPS];
        let mut chain = [false; MAX_LOOPS];

        // One clip on track 70 in a 128-track project.
        let l = build_mix_lists(1u128 << 70, false, &midi_live, &audible, &no, &chain, &no);
        assert_eq!(l.n_mix, 1, "only the clip track reaches the mix loop");
        assert_eq!(l.mix[0], 70);
        assert_eq!(l.n_acc, 1);

        // Live MIDI on 9 and an FX chain tail on 5 add exactly two more.
        midi_live[9] = true;
        chain[5] = true;
        let l = build_mix_lists(1u128 << 70, true, &midi_live, &audible, &no, &chain, &no);
        assert_eq!(l.n_mix, 3);
        assert_eq!(l.n_acc, 2, "tail track accumulates nothing");

        // Inaudible (track-off) contributes nothing at all.
        audible = [false; MAX_LOOPS];
        let l = build_mix_lists(1u128 << 70, true, &midi_live, &audible, &no, &chain, &no);
        assert_eq!(l.n_mix, 0);
    }

    /// AC7.1: tracks past the old 16 limit are real: track 64 plays, and
    /// its play flag mutes it like any other track.
    #[test]
    fn v10_track_64_plays_and_mutes() {
        let a: Arc<[f32]> = Arc::from(
            (0..1000)
                .map(|k| ((k % 40) as f32) * 0.01 - 0.2)
                .collect::<Vec<f32>>(),
        );
        let mut arr = Arrangement::new();
        arr.insert(64, 0, Clip::new(0, 0));
        let e = Engine::new();
        e.set_project(Arc::new(vec![a]), Arc::new(arr), 1000);
        let out = e.render_project().expect("render");
        let peak = out.iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!(peak > 0.05, "clip on track 64 must sound (peak {peak})");

        e.set_track_on(64, false);
        let out = e.render_project().unwrap_or_default();
        let peak = out.iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!(peak < 1e-9, "stopped track 64 must be silent, got {peak}");
    }

    /// AC6.1 (sample side): a track's audio clip renders EXACTLY its
    /// samples — no synth, no doubling — even when the same engine also
    /// holds a MIDI clip elsewhere.
    #[test]
    fn v10_audio_clip_is_sample_only_midi_is_synth_only() {
        let a: Arc<[f32]> = Arc::from(
            (0..600)
                .map(|k| (k as f32) * 0.001 - 0.3)
                .collect::<Vec<f32>>(),
        );
        // Pattern asset (id 1) on track 2: the SAMPLE path must ignore it
        // entirely — pattern audio comes only through the track's synth,
        // which the head render never runs.
        let pat = crate::midipat::Pattern::new(120);
        let mut arr = Arrangement::new();
        arr.insert(1, 0, Clip::new(0, 0));
        arr.insert(2, 0, Clip::new(1, 0));
        let e = Engine::new();
        e.set_project(
            Arc::new(vec![a.clone(), Arc::from(Vec::<f32>::new())]),
            Arc::new(arr),
            600,
        );
        e.set_midi_assets(Arc::new(vec![None, Some(std::sync::Arc::new(pat))]));
        let out = e.render_project().expect("render");
        assert_eq!(out.len(), 600);
        for (i, want) in a.iter().enumerate() {
            assert!(
                (out[i] - want).abs() < 1e-6,
                "sample {i}: {} vs {want} — audio clip must render exactly its samples",
                out[i]
            );
        }
        // A pattern clip contributes zero samples to the render.
        let mut arr2 = Arrangement::new();
        arr2.insert(2, 0, Clip::new(1, 0));
        let e2 = Engine::new();
        e2.set_project(Arc::new(vec![a]), Arc::new(arr2), 600);
        e2.set_midi_assets(Arc::new(vec![
            None,
            Some(std::sync::Arc::new(crate::midipat::Pattern::new(120))),
        ]));
        let out = e2.render_project().unwrap_or_default();
        let peak = out.iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!(
            peak < 1e-9,
            "a MIDI clip never renders raw samples (peak {peak})"
        );
    }

    /// AC1.3: the full user flow with NO re-selection ritual: bind a fresh
    /// sampler to asset id 2, play a note (must sound); then the user drags
    /// a NEW sample in under the same asset id and plays again — the new
    /// content sounds immediately. Both stages use the SAME instance, i.e.
    /// exactly what the track keeps while the user swaps samples.
    #[test]
    fn v10_sampler_binding_needs_no_ritual() {
        let dir = std::env::temp_dir().join(format!("sp-ritual-{}", std::process::id()));
        std::env::set_var("SLOOPER_SYNTHS_DIR", &dir);
        let reg = crate::synth::Registry::open(dir.clone());
        std::env::remove_var("SLOOPER_SYNTHS_DIR");

        let table = |v: f32| {
            let mut t: Vec<crate::assets::AssetData> = (0..3)
                .map(|_| std::sync::Arc::from(Vec::<f32>::new()))
                .collect();
            t[2] = std::sync::Arc::from(vec![v; 1200]);
            std::sync::Arc::new(t)
        };
        crate::synth::set_host_assets(table(0.85), 48_000);
        let inst = reg
            .create_instance("sampler", 48_000.0, &[2.0, 48.0, 1.0])
            .expect("fresh sampler binds without ritual");
        let render = |inst: &crate::synth::Instance| {
            let mut ev = vec![(0u64, 3u8, 0u8, 60u8, 110u8), (30_000, 0, 0, 60, 0)];
            let mut out = vec![0f32; 48_000 / 8];
            render_midi_events(inst, &mut ev, 0, out.len(), &mut out);
            out.iter().fold(0f32, |m, x| m.max(x.abs()))
        };
        let first = render(&inst);
        assert!(first > 0.5, "first bound sample must sound (peak {first})");
        // User drags a new sample in (same id, new contents) — play again.
        crate::synth::set_host_assets(table(0.05), 48_000);
        let second = render(&inst);
        assert!(
            second < first / 8.0 && second > 0.01,
            "new sample must sound without re-selecting the synth: {second} vs {first}"
        );
        crate::synth::set_host_assets(std::sync::Arc::new(Vec::new()), 48_000);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// AC6.2 (v40 semantics): preview is a SINGLE replacing voice and the
    /// per-id stop stays a safe no-op for ids the pool no longer holds.
    #[test]
    fn v10_audition_voices_are_additive_and_isolated() {
        let e = Engine::new();
        let a: Arc<[f32]> = Arc::from(vec![0.5f32; 500]);
        let b: Arc<[f32]> = Arc::from(vec![0.5f32; 500]);
        e.play_preview(1, a.clone());
        e.play_preview(1, a.clone()); // v40: a repeat replaces, never stacks
        assert_eq!(e.preview_snapshot().len(), 1, "one voice after repeats");
        e.play_preview(2, b);
        let snap = e.preview_snapshot();
        assert_eq!(snap.len(), 1, "the new start replaced asset 1");
        assert_eq!(snap[0].1, 2);
        // Stopping an id the pool no longer holds: no-op, never panics,
        // and it must not stop the live voice of another asset.
        e.stop_preview_id(1);
        assert_eq!(e.preview_snapshot().len(), 1, "the live voice survives");
        e.stop_preview_id(99); // unknown id: no-op, never panics
        assert_eq!(e.preview_snapshot().len(), 1);
        e.stop_preview_id(2);
        assert!(
            e.preview_snapshot().is_empty(),
            "stopping the live id clears"
        );
    }

    /// v32: the live-MIDI feed subset. The bug: MIDI reached the UI (the
    /// monitor blinked, bindings fired, recording armed) and NOTHING fed
    /// the synths live. The feed speaks exactly the synth's event
    /// vocabulary — note on/off, CC, channel pressure — and nothing else
    /// (pitch bend is recorded per-clip and rewritten at its own grid
    /// resolution; feeding it live would fight that, same reason the
    /// recorder keeps `live_ev` empty for it).
    #[test]
    fn v32_live_event_kind_is_the_feed_vocabulary() {
        assert_eq!(live_event_kind(&[0x90, 60, 100]), Some((3, 0, 60, 100)));
        assert_eq!(live_event_kind(&[0x9F, 127, 1]), Some((3, 15, 127, 1)));
        // note-on vel 0 and 0x8x are the same note-off to the feed.
        assert_eq!(live_event_kind(&[0x90, 60, 0]), Some((0, 0, 60, 0)));
        assert_eq!(live_event_kind(&[0x83, 61, 0]), Some((0, 3, 61, 0)));
        assert_eq!(live_event_kind(&[0xB1, 7, 90]), Some((1, 1, 7, 90)));
        assert_eq!(live_event_kind(&[0xD2, 40]), Some((2, 2, 0, 40)));
        // Outside the vocabulary (the e2e monitor's own message list sends
        // program change / system — they must drop, not wedge anything).
        assert_eq!(live_event_kind(&[0xC2, 11]), None); // program change
                                                        // v42/MPE: bend (kind 5, LSB/MSB) and poly AT (kind 4, note/val)
                                                        // are parsed now — the engine's MPE switch gates whether they ever
                                                        // reach an instrument.
        assert_eq!(live_event_kind(&[0xE0, 0, 64]), Some((5, 0, 0, 64))); // pitch bend
        assert_eq!(live_event_kind(&[0xA3, 60, 9]), Some((4, 3, 60, 9))); // poly AT
        assert_eq!(live_event_kind(&[0xF0, 1, 2]), None); // system
        assert_eq!(live_event_kind(&[0x3C]), None); // non-status
        assert_eq!(live_event_kind(&[]), None);
        // Truncated note-on: velocity 0 reads as a release, never a stuck
        // note.
        assert_eq!(live_event_kind(&[0x90, 60]), Some((0, 0, 60, 0)));
    }

    /// v33: the shared-instance staging contract. One synth handle bound
    /// to (or defaulted onto) several tracks is fed ONE merged stream:
    /// each sharer's events are staged, and EXACT duplicates — the live
    /// keyboard feed seen through every sharing track — collapse to a
    /// single delivery. Without this the plugin's voice allocator saw
    /// doubled note-ons and stole held notes under dense chords.
    #[test]
    fn v33_shared_instance_stages_the_live_feed_once() {
        use crate::midipat::Pattern;
        let mut pat = Pattern::new(120);
        // One short note at tick 0: 10 ticks at 120 BPM = 500 samples
        // (PPQ is 480 — a quarter note is 24000 samples here).
        pat.notes.push(crate::midipat::Note {
            ch: 0,
            note: 60,
            vel: 100,
            press: 0,
            start: 0,
            len: 10,
        bend: None,});
        let mut arr = Arrangement::new();
        arr.insert(0, 0, Clip::new(0, 0));
        let cache: Vec<Option<std::sync::Arc<Pattern>>> = vec![Some(std::sync::Arc::new(pat))];
        // The keyboard holds C4 — staged ONCE into live_ev by the port.
        let live_ev = vec![(5usize, 3u8, 0u8, 60u8, 100u8, 0b11u128)];

        // Owner staging pass: track 0 (its own clip + live) and track 1
        // (no clip, live) share this instance.
        let mut ev = Vec::new();
        let mut ring = 0u64;
        stage_track_events(
            0, &arr, &cache, &[], &live_ev, true, true, 0, 512, 512, 48_000, crate::tempo::TickCtx::legacy(), &mut ev, &mut ring,
            None,
        );
        stage_track_events(
            1, &arr, &cache, &[], &live_ev, true, false, 0, 512, 512, 48_000, crate::tempo::TickCtx::legacy(), &mut ev, &mut ring,
            None,
        );
        ev.sort_unstable();
        let doubled = ev.len();
        ev.dedup();
        assert_eq!(doubled, 4, "pattern on/off + two live copies expected");
        assert_eq!(
            ev,
            vec![(0, 3, 0, 60, 100), (5, 3, 0, 60, 100), (500, 0, 0, 60, 0)],
            "after dedup: pattern note (on+off) once, live note-on ONCE"
        );
        assert_eq!(ring, 500, "ring must track the scheduled note-off");

        // A live note held past the block must survive while `live` is
        // staged, and the ring keeps the engine advancing to its off.
        let held = vec![(9usize, 3u8, 2u8, 70u8, 90u8, 1u128 << 4)];
        let mut ev = Vec::new();
        stage_track_events(
            4, &arr, &cache, &[], &held, true, false, 0, 512, 512, 48_000, crate::tempo::TickCtx::legacy(), &mut ev, &mut ring,
            None,
        );
        assert_eq!(ev, vec![(9, 3, 2, 70, 90)]);
    }

    /// v33: the "knobs and sliders don't update unless a note is actively
    /// being played" gate. With a plugin synth bound, idle blocks MUST
    /// still render — the plugin's meters/mod/pedal state, and for VST2
    /// the very instance the GUI edits, only advance inside process().
    /// Script-only rigs keep the free quiet-tail pause; block 0 is priming.
    #[test]
    fn v33_render_gate_keeps_plugins_rendering_while_idle() {
        // Script-only idle: gated (pause, silence).
        assert!(render_gate_blocked(3, false, false, false));
        // Plugin synth bound: an idle block is NEVER skipped.
        assert!(!render_gate_blocked(3, false, false, true));
        // Playing or live input: never gated, any handle kind.
        assert!(!render_gate_blocked(3, true, false, false));
        assert!(!render_gate_blocked(3, false, true, false));
        // Priming: block 0 always skips audio.
        assert!(render_gate_blocked(0, true, true, true));
        // The plugin term must be load-bearing (pre-v33 code gated the
        // plugin-idle case exactly like script-idle — this fails on it).
        assert_ne!(
            render_gate_blocked(3, false, false, false),
            render_gate_blocked(3, false, false, true),
            "idle+plugin must differ from idle+script"
        );
    }

    /// v32: the bound-message exclusion for live playing. Rule (the same
    /// one MIDI recording already used): bound = control traffic. Note-off
    /// is NEVER claimed — blocking a bound note-on while its release passes
    /// is how stuck notes are born, and an unbound key must keep working.
    /// A bound CC knob owns its whole axis (continuous actions read CC 7
    /// under a CC 7 label).
    #[test]
    fn v32_boundset_claims_only_control_traffic() {
        let bs = BoundSet {
            exact: vec![bind_key(0, 0, 36), bind_key(1, 2, 7)],
            axes: vec![axis_key(1, 5)],
        };
        assert!(bs.claims(3, 0, 36), "bound note-on");
        assert!(!bs.claims(3, 1, 36), "same note, other channel");
        assert!(!bs.claims(3, 0, 37), "same channel, other note");
        assert!(bs.claims(1, 2, 7), "bound CC");
        assert!(bs.claims(1, 5, 42), "a knob owns its whole axis");
        assert!(!bs.claims(1, 6, 42), "neighbour CC feeds");
        assert!(
            !bs.claims(0, 0, 36),
            "note-off never claimed — no stuck notes"
        );
        assert!(
            !bs.claims(2, 3, 0),
            "channel pressure is unbindable → feeds"
        );
        assert!(!bs.claims(3, 0, 60), "unbound keys play");
        assert!(BoundSet::default().axes.is_empty());
    }

    /// v32: the engine-side live state the UI mirrors on boot and every
    /// change. Default ON (playing a controller should just work), a
    /// generation bump on bound-set refresh (the RT pulls at the next
    /// block), and the per-track recorder mask.
    #[test]
    fn v32_engine_live_midi_state() {
        let e = Engine::new();
        assert!(e.midi_live(), "live MIDI defaults ON");
        e.set_midi_live(false);
        assert!(!e.midi_live());
        assert!(!e.midi_rec_arm(3));
        e.set_midi_rec_arm(3, true);
        assert!(e.midi_rec_arm(3));
        e.set_midi_rec_arm(3, false);
        assert!(!e.midi_rec_arm(3));
        let g0 = e.midi_bound_gen();
        e.set_midi_bound(BoundSet {
            exact: vec![bind_key(0, 0, 60)],
            axes: vec![],
        });
        assert_eq!(e.midi_bound_gen(), g0 + 1, "RT refreshes on the gen bump");
        assert!(e.midi_bound().claims(3, 0, 60));
        drop(e);
    }

    /// v37 R5: a project push never drags the playhead back — while a take
    /// runs it lives PAST the old content end on purpose (the clamp firing
    /// mid-take truncated recordings). v456 (t_c8215d99) retargeted: the
    /// clamp is retired for the idle case too (name kept for lineage).
    #[test]
    fn v37_recording_flag_gates_the_project_end_clamp() {
        let e = Engine::new();
        let empty_assets: Arc<crate::audio::AssetTable> = Arc::new(Vec::new());
        let set = |e: &Engine| {
            e.set_project(
                empty_assets.clone(),
                Arc::new(crate::arrange::Arrangement::new()),
                2000,
            )
        };
        set(&e);
        assert!(!e.recording(), "not recording by default");
        e.force_pos(5000);
        set(&e);
        // v456 (t_c8215d99): the project-end clamp is retired — idle too.
        assert_eq!(e.pos(), 5000, "idle: playhead no longer clamps back");
        e.set_recording(true);
        assert!(e.recording());
        e.force_pos(5000);
        set(&e);
        assert_eq!(e.pos(), 5000, "recording: playhead runs past the old end");
        e.set_recording(false);
    }

    #[test]
    fn v38_audition_voice_lifecycle() {
        let e = Engine::new();
        assert!(!e.audition_active(), "nothing armed by default");
        let ev: Arc<[MidiEv]> = vec![(0u64, 3u8, 0u8, 60u8, 100u8), (16000, 0, 0, 60, 0)].into();
        e.play_audition(3, ev.clone(), None);
        assert!(e.audition_active(), "armed by a voice");
        assert_eq!(e.audition_snapshot().len(), 1, "one voice in the pool");
        e.play_audition(3, ev, None); // additive taps stack (v0.10 key semantics)
        assert_eq!(e.audition_snapshot().len(), 2);
        e.stop_audition();
        assert!(!e.audition_active(), "stopped");
        assert!(e.audition_snapshot().is_empty(), "pool purged");
        // An empty event list never arms the flag (an empty-pattern
        // preview must not stick the roll in STOP state).
        let empty: Arc<[MidiEv]> = vec![].into();
        e.play_audition(0, empty, None);
        assert!(!e.audition_active(), "empty voice is no voice");
    }

    /// v46: a voice given a headless synth COPY keeps it in the published
    /// snapshot — RT renders that instance, never the track's live synth.
    /// `AUD_PV` (the default no-track route) is a legal pseudo-slot.
    #[test]
    fn v46_audition_voice_carries_its_headless_copy() {
        let e = Engine::new();
        let reg = crate::synth::Registry::open(crate::synth::default_dir());
        let inst = reg
            .create_instance("piano", 44100.0, &[])
            .expect("bundled piano must compile and load");
        let h = std::sync::Arc::new(SynthHandle::Script(inst));
        let ev: Arc<[MidiEv]> = vec![(0u64, 3u8, 0u8, 60u8, 100u8)].into();
        e.play_audition(2, ev.clone(), Some(h.clone()));
        let snap = e.audition_snapshot();
        assert_eq!(snap.len(), 1);
        assert!(
            snap[0]
                .inst
                .as_ref()
                .is_some_and(|c| std::sync::Arc::ptr_eq(c, &h)),
            "the voice renders through the COPY it was given"
        );
        e.play_audition(AUD_PV, ev, Some(h));
        assert_eq!(
            e.audition_snapshot().len(),
            2,
            "PV pseudo-slot accepts voices"
        );
        e.stop_audition();
        assert!(e.audition_snapshot().is_empty(), "stop purges the pool");
    }

    /// v96 (sc-2): the pool must hold voices on DIFFERENT tracks
    /// SIMULTANEOUSLY — the multi-track preview stages one voice per
    /// routed track, so coexistence is the load-bearing property.
    #[test]
    fn v96_pool_holds_multi_track_voices() {
        let e = Engine::new();
        let a: Arc<[MidiEv]> = vec![(0u64, 3u8, 0u8, 36u8, 100u8)].into();
        let b: Arc<[MidiEv]> = vec![(0u64, 3u8, 0u8, 69u8, 100u8)].into();
        e.play_audition(0, a, None);
        e.play_audition(1, b, None);
        let mut tr: Vec<usize> = e.audition_snapshot().iter().map(|r| r.track).collect();
        tr.sort_unstable();
        assert_eq!(tr, vec![0, 1], "voices coexist per routed track");
        assert!(e.audition_active());
        e.stop_audition();
        assert!(
            e.audition_snapshot().is_empty(),
            "ONE stop purges every routed voice"
        );
    }

    /// Helper for the v46 poly pins: a 2-lane / 2-note arrangement.
    fn v46_poly_arrangement(second_lane_only: Option<bool>) -> crate::arrange::Arrangement {
        use crate::arrange::{Clip, Lane};
        let mut arr = crate::arrange::Arrangement::new();
        let clip = |a: u32| Clip::new(a, 0);
        match second_lane_only {
            Some(true) => {
                arr.tracks[0].lanes = vec![Lane {
                    clips: vec![clip(1)],
                }];
            }
            Some(false) => {
                arr.tracks[0].lanes = vec![Lane {
                    clips: vec![clip(0)],
                }];
            }
            None => {
                arr.tracks[0].lanes = vec![
                    Lane {
                        clips: vec![clip(0)],
                    },
                    Lane {
                        clips: vec![clip(1)],
                    },
                ];
            }
        }
        arr
    }

    /// v46: a fresh master instance of the bundled piano, bound as track
    /// 0's instrument (a bare Engine has no default synth).
    fn v46_piano_master() -> Arc<SynthHandle> {
        let reg = crate::synth::Registry::open(crate::synth::default_dir());
        Arc::new(SynthHandle::Script(
            reg.create_instance("piano", 44100.0, &[])
                .expect("bundled piano must compile and load"),
        ))
    }

    fn poly_row(e: &Engine, t: usize) -> usize {
        e.poly_voices().get(t).map(|r| r.len()).unwrap_or(0)
    }

    fn v46_poly_patterns() -> Arc<Vec<Option<Arc<crate::midipat::Pattern>>>> {
        use crate::midipat::{Note, Pattern};
        let mut pa = Pattern::new(120);
        pa.len_ticks = 480;
        pa.notes.push(Note {
            ch: 0,
            note: 48,
            vel: 100,
            press: 0,
            start: 0,
            len: 240,
        bend: None,});
        let mut pb = Pattern::new(120);
        pb.len_ticks = 480;
        pb.notes.push(Note {
            ch: 0,
            note: 55,
            vel: 90,
            press: 0,
            start: 0,
            len: 240,
        bend: None,});
        Arc::new(vec![Some(Arc::new(pa)), Some(Arc::new(pb))])
    }

    /// v46: the per-track poly mode flag + copy row publish atomically,
    /// keep published handles, and die with the mode.
    #[test]
    fn v46_poly_row_publishes_and_clears() {
        let e = Engine::new();
        assert!(!e.poly_on(0) && poly_row(&e, 0) == 0, "mono by default");
        let master = v46_piano_master();
        e.set_track_synth(0, Some(master.clone()));
        let copies: Vec<Option<Arc<SynthHandle>>> =
            (0..2).map(|_| spawn_synth_copy(&master, 44100)).collect();
        let keep = copies[0].clone();
        e.set_track_poly(0, true, copies);
        assert!(e.poly_on(0));
        assert_eq!(poly_row(&e, 0), 2, "one copy per child lane");
        e.set_project(
            Arc::new(vec![]),
            Arc::new(v46_poly_arrangement(None)),
            22050,
        );
        assert!(
            std::sync::Arc::ptr_eq(
                e.poly_voices()[0][0].as_ref().unwrap(),
                keep.as_ref().unwrap()
            ),
            "re-publishing the project keeps the copies (no respawn churn)"
        );
        e.set_track_poly(0, false, Vec::new());
        assert!(!e.poly_on(0) && poly_row(&e, 0) == 0, "mono clears the row");
    }

    /// v46 R2: exporting a POLY track must equal the per-lane renders
    /// summed (each lane through its own synth), while the monophonic
    /// export keeps the historic single-instance merged rendering.
    #[test]
    fn v46_poly_export_equals_sum_of_lane_renders() {
        let n = 22050usize;
        let e = Engine::new();
        e.set_midi_assets(v46_poly_patterns());
        e.set_track_on(0, true);
        let master = v46_piano_master();
        e.set_track_synth(0, Some(master.clone()));
        // Per-lane references (monophonic renders).
        e.set_project(
            Arc::new(vec![]),
            Arc::new(v46_poly_arrangement(Some(false))),
            n as u64,
        );
        let a = e.render_tracks(Some(0), n).expect("lane A renders");
        e.set_project(
            Arc::new(vec![]),
            Arc::new(v46_poly_arrangement(Some(true))),
            n as u64,
        );
        let b = e.render_tracks(Some(0), n).expect("lane B renders");
        // Both lanes, monophonic: one shared instance (historic).
        e.set_project(
            Arc::new(vec![]),
            Arc::new(v46_poly_arrangement(None)),
            n as u64,
        );
        let mono = e.render_tracks(Some(0), n).expect("mono renders");
        // POLY: two fresh copies render one lane each; the sum must match
        // A + B (the synth is linear, so lane renders add exactly).
        let master = v46_piano_master();
        e.set_track_synth(0, Some(master.clone()));
        let copies: Vec<Option<Arc<SynthHandle>>> =
            (0..2).map(|_| spawn_synth_copy(&master, 44100)).collect();
        e.set_track_poly(0, true, copies);
        let poly = e.render_tracks(Some(0), n).expect("poly renders");
        assert_eq!(poly.len(), mono.len());
        let mut max = 0.0f32;
        let mut drift = 0.0f32;
        for i in 0..n {
            max = max.max(mono[i].abs()).max(poly[i].abs());
            drift = drift.max((poly[i] - (a[i] + b[i])).abs());
        }
        assert!(
            drift < 1e-4 * (1.0 + max),
            "poly export drift {drift} (max {max})"
        );
        assert!(max > 0.01, "the renders must actually sound");
    }

    #[test]
    fn v295_held_audition_voice_stays_listed_until_replaced() {
        // The roll's hold voice = ONE note-on, no note-off.
        let held = [(0u64, 3u8, 0u8, 60u8, 100u8)];
        assert!(
            !aud_voice_retired(true, &held, 512),
            "a staged-but-unreleased note keeps its voice listed (the swap sweep needs it)"
        );
        assert!(
            !aud_voice_retired(false, &held, 0),
            "events still to stage: never retired"
        );
        // A finite note (pattern preview): off staged -> retires as before.
        let fin = [(0u64, 3u8, 0u8, 60u8, 100u8), (100, 0, 0, 60, 0)];
        assert!(!aud_voice_retired(true, &fin, 50), "ringing: stays");
        assert!(aud_voice_retired(true, &fin, 150), "released: retires");
        assert!(aud_voice_retired(true, &[], 0), "empty stream retires");
        // Source pin (unique call-site marker, concat! so it cannot match
        // itself): the RT block retires voices ONLY through the helper.
        let src = include_str!("mod.rs");
        let call = concat!("if aud_voice", "_retired(done, req.ev.as_ref(), *cur) {");
        assert_eq!(src.matches(call).count(), 1, "single RT retire site");
    }

    #[test]
    fn v38_audition_pending_counts_staged_notes() {
        // Sorted pattern encoding: 3 = note-on, 0 = note-off.
        let ev = [
            (0u64, 3u8, 0u8, 60u8, 100u8),
            (100, 0, 0, 60, 0),
            (200, 3, 0, 61, 90),
        ];
        assert_eq!(aud_pending(&ev, 0), 0, "nothing staged yet");
        assert_eq!(aud_pending(&ev, 50), 1, "first note ringing");
        assert_eq!(aud_pending(&ev, 150), 0, "its off arrived");
        assert_eq!(aud_pending(&ev, 250), 1, "second note held");
    }

    // ---- v48: export identity — one continuous chain pass per track -----
    //
    // Live bus rules the export must reproduce: the track chain is fed the
    // clip sum post-trim and runs CONTINUOUSLY — delay/reverb tails ring
    // across clip boundaries and past the last clip, chain state never
    // resets between clips, and routed sidechain sends reach the target's
    // chain (muted sources contribute no tap, mirroring the audible gate).

    /// Deterministic feedback comb (a delay/reverb stand-in): taps every
    /// `time` seconds, decaying by `fb`. Params: time (s), fb, wet mix.
    const V48_ECHO_SRC: &str = r#"include!("effect_api.rs");

struct Echo { sr: f64, buf: Vec<f32>, w: usize }

const P_TIME: usize = 0;
const P_FB: usize = 1;
const P_MIX: usize = 2;

extern "C" fn create(sample_rate: f64) -> *mut core::ffi::c_void {
    let sr = sample_rate.max(1.0);
    let n = (sr * 0.125) as usize + 3;
    Box::into_raw(Box::new(Echo { sr, buf: vec![0.0f32; n], w: 0 })) as *mut core::ffi::c_void
}
extern "C" fn destroy(state: *mut core::ffi::c_void) {
    if !state.is_null() { drop(unsafe { Box::from_raw(state as *mut Echo) }); }
}
extern "C" fn process(state: *mut core::ffi::c_void, input: f32, params: *const f32) -> f32 {
    if state.is_null() { return input; }
    let st = unsafe { &mut *(state as *mut Echo) };
    let time = unsafe { *params.add(P_TIME) } as f64;
    let fb = unsafe { *params.add(P_FB) };
    let mix = unsafe { *params.add(P_MIX) };
    let n = st.buf.len();
    let d = ((time * st.sr).round() as usize).clamp(1, n - 1);
    let wet = st.buf[(st.w + n - d) % n];
    st.buf[st.w] = input + fb * wet;
    st.w = (st.w + 1) % n;
    input + mix * wet
}

static PARAMS: [EffectParamV1; 3] = [
    EffectParamV1 { label: c"time".as_ptr(), min: 0.001, max: 0.1, default: 0.015625 },
    EffectParamV1 { label: c"fb".as_ptr(), min: 0.0, max: 0.95, default: 0.5 },
    EffectParamV1 { label: c"mix".as_ptr(), min: 0.0, max: 2.0, default: 1.0 },
];
pub static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI,
    name: c"V48 Comb".as_ptr(),
    author: core::ptr::null(),
    description: core::ptr::null(),
    n_params: 3,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
};
#[no_mangle]
pub extern "C" fn slooper_effect_info() -> *const EffectInfoV1 { &DESC }
"#;

    /// v2 sidechain duck: output x (1 - 0.9 * min(|sc|, 1)).
    const V48_SC_SRC: &str = r#"include!("effect_api.rs");

extern "C" fn create(_sr: f64) -> *mut core::ffi::c_void {
    Box::into_raw(Box::new(0usize)) as *mut core::ffi::c_void
}
extern "C" fn destroy(_s: *mut core::ffi::c_void) {
    if !_s.is_null() { drop(unsafe { Box::from_raw(_s as *mut usize) }); }
}
extern "C" fn process(_s: *mut core::ffi::c_void, input: f32, _p: *const f32) -> f32 { input }
extern "C" fn process_sc(_s: *mut core::ffi::c_void, input: f32, _p: *const f32, sc: f32) -> f32 {
    input * (1.0 - 0.9 * sc.abs().min(1.0))
}

static PARAMS: [EffectParamV1; 1] = [
    EffectParamV1 { label: c"none".as_ptr(), min: 0.0, max: 1.0, default: 0.0 },
];
pub static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI,
    name: c"V48 Duck".as_ptr(),
    author: core::ptr::null(),
    description: core::ptr::null(),
    n_params: 1,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
};
pub static DESC2: EffectInfoV2 = EffectInfoV2 {
    abi: SLOOPER_EFFECT_ABI_V2,
    name: c"V48 Duck".as_ptr(),
    author: core::ptr::null(),
    description: core::ptr::null(),
    n_params: 1,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
    process_sc,
};
#[no_mangle]
pub extern "C" fn slooper_effect_info() -> *const EffectInfoV1 { &DESC }
#[no_mangle]
pub extern "C" fn slooper_effect_info_v2() -> *const EffectInfoV2 { &DESC2 }
"#;

    /// Load a test effect script into a private registry (temp dir).
    pub(super) fn v48_reg(tag: &str, file: &str, src: &str) -> (crate::fx::Registry, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("slooper-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{file}.rs")), src).unwrap();
        let mut reg = crate::fx::Registry::open(dir.clone());
        reg.rescan();
        assert!(reg.desc(file).is_some(), "test effect {file} must load");
        (reg, dir)
    }

    fn v48_click(one: usize) -> Arc<[f32]> {
        let mut d = vec![0.0f32; one];
        d[0] = 1.0;
        Arc::from(d)
    }

    /// Tap assert: powers of two on both sides, 1e-6 only absorbs the pan
    /// downmix's last bit.
    fn v48_tap(out: &[f32], i: usize, want: f32) {
        assert!(
            (out[i] - want).abs() < 1e-6,
            "out[{i}] = {} want {want}",
            out[i]
        );
    }

    fn v48_comb(e: &Engine, reg: &crate::fx::Registry, t: usize) {
        let inst = reg
            .create_instance("v48echo", 48000.0, &[0.015625, 0.5, 1.0])
            .unwrap();
        let desc = reg.desc("v48echo").unwrap().clone();
        e.set_track_fx(
            t,
            TrackFx {
                slots: Arc::new(vec![FxSlot::scripted(inst, desc)]),
            },
        );
    }

    /// R1: an echo tail RINGS PAST the clip end. d = 750, fb 0.5, mix 1: a
    /// 1000-sample click clip in a 4000-project must place comb taps at
    /// 750, 1500, 2250, 3000, 3750 — everything past sample 1000 was hard
    /// silence in the historical per-clip phase-0 render.
    #[test]
    #[ignore = "slow-tier: wall-clock heavy (deep render/scan flow)"]
    fn v48_export_tail_rings_past_clip_end() {
        if !crate::fx::rustc_available() {
            return;
        }
        let (reg, dir) = v48_reg("v48echo1", "v48echo", V48_ECHO_SRC);
        let e = Engine::new();
        e.set_sample_rate(48000);
        let mut arr = Arrangement::new();
        arr.insert(0, 0, Clip::new(0, 0));
        e.set_project(Arc::new(vec![v48_click(1000)]), Arc::new(arr), 4000);
        v48_comb(&e, &reg, 0);
        let out = e.render_project().expect("render");
        v48_tap(&out, 0, 1.0); // dry click
        v48_tap(&out, 750, 1.0); // tap 1 — inside the clip
        v48_tap(&out, 1500, 0.5); // past the source: the reported bug
        v48_tap(&out, 2250, 0.25);
        v48_tap(&out, 3000, 0.125);
        v48_tap(&out, 3750, 0.0625);
        assert!(out[1200].abs() < 1e-9, "gap between taps stays silent");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// R2: chain state SURVIVES the gap between clips. Click A at 0, click
    /// B at 1200 (both 1000 long): ONE continuous chain hears both — A's
    /// later taps ring inside and after B's window while B builds its own
    /// echo train. Fresh per-clip instances could not produce tap(1500) =
    /// 0.5 (inside B's span, from A).
    #[test]
    #[ignore = "slow-tier: wall-clock heavy (deep render/scan flow)"]
    fn v48_export_chain_state_survives_gap() {
        if !crate::fx::rustc_available() {
            return;
        }
        let (reg, dir) = v48_reg("v48echo2", "v48echo", V48_ECHO_SRC);
        let e = Engine::new();
        e.set_sample_rate(48000);
        let mut arr = Arrangement::new();
        arr.insert(0, 0, Clip::new(0, 0));
        arr.insert(0, 0, Clip::new(1, 1200));
        e.set_project(
            Arc::new(vec![v48_click(1000), v48_click(1000)]),
            Arc::new(arr),
            4000,
        );
        v48_comb(&e, &reg, 0);
        let out = e.render_project().expect("render");
        v48_tap(&out, 1200, 1.0); // B's dry click
        v48_tap(&out, 1500, 0.5); // A's tap ringing INSIDE B's old window
        v48_tap(&out, 1950, 1.0); // B's tap 1 (1200 + 750)
        v48_tap(&out, 2250, 0.25); // A continues
        v48_tap(&out, 2700, 0.5); // B continues
        v48_tap(&out, 3000, 0.125);
        v48_tap(&out, 3450, 0.25);
        assert!(out[2400].abs() < 1e-9, "gap between taps stays silent");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// R3: a selection export runs the chain over the WHOLE window, so
    /// clip A's tail flows into clip B's part of the window; the window
    /// still ends at the selection end (taps beyond it are truncated).
    #[test]
    #[ignore = "slow-tier: wall-clock heavy (deep render/scan flow)"]
    fn v48_export_selection_window_chain() {
        if !crate::fx::rustc_available() {
            return;
        }
        let (reg, dir) = v48_reg("v48echo3", "v48echo", V48_ECHO_SRC);
        let e = Engine::new();
        e.set_sample_rate(48000);
        let mut arr = Arrangement::new();
        arr.insert(0, 0, Clip::new(0, 0));
        arr.insert(0, 0, Clip::new(1, 1200));
        e.set_project(
            Arc::new(vec![v48_click(1000), v48_click(1000)]),
            Arc::new(arr),
            4000,
        );
        v48_comb(&e, &reg, 0);
        let (from, out) = e
            .render_selection(&[(0, 0, 0), (0, 0, 1)])
            .expect("selection render");
        assert_eq!(from, 0);
        assert_eq!(out.len(), 2200, "window = first start .. last end");
        v48_tap(&out, 1500, 0.5); // A's tail across the gap, inside window
        v48_tap(&out, 1950, 1.0); // B's tap 1
        assert!(out[2199].abs() < 1e-9, "window end is a cut, not a fade");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// R4: a routed sidechain send reaches the target's chain in the
    /// export (v2 scripts duck under the source's post-trim dry taps), and
    /// muting the source removes the tap — the live audible gate mirrored.
    #[test]
    #[ignore = "slow-tier: wall-clock heavy (deep render/scan flow)"]
    fn v48_export_sidechain_ducks_target() {
        if !crate::fx::rustc_available() {
            return;
        }
        let (reg, dir) = v48_reg("v48sc", "v48sc", V48_SC_SRC);
        let e = Engine::new();
        e.set_sample_rate(48000);
        let src: Arc<[f32]> = Arc::from(vec![1.0f32; 1500]);
        let mut arr = Arrangement::new();
        arr.insert(0, 0, Clip::new(0, 0)); // track 0: constant source
        arr.insert(1, 0, Clip::new(1, 500)); // track 1: click at 500
        e.set_project(Arc::new(vec![src, v48_click(1000)]), Arc::new(arr), 1500);
        let inst = reg.create_instance("v48sc", 48000.0, &[0.0]).unwrap();
        let desc = reg.desc("v48sc").unwrap().clone();
        e.set_track_fx(
            1,
            TrackFx {
                slots: Arc::new(vec![FxSlot::scripted(inst, desc)]),
            },
        );
        e.set_sc_send(1, 1 << 0);
        let out = e.render_project().expect("render");
        v48_tap(&out, 0, 1.0); // source is dry at unity
        assert!(
            (out[500] - 1.1).abs() < 1e-6,
            "target click must duck to 0.1 under the tap, got {}",
            out[500]
        );
        // v95 CONTRACT CHANGE (sc-3): muting the sender no longer kills
        // its key. The audio disappears, the tap SURVIVES: the click is
        // still ducked (sc = 1.0 x fold(centre) x gain(1) = 1.0 -> the
        // click renders at 1 x (1 - 0.9 x 1.0) = 0.1).
        e.set_track_on(0, false);
        let out2 = e.render_project().expect("render");
        assert!(out2[0].abs() < 1e-9, "muted source contributes no audio");
        v48_tap(&out2, 500, 0.1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- v95 (sc-3): tap = post sender gain/pan, pre volume/mute --------
    // User report 2026-11-18: the send must be COMPLETELY independent of
    // the sender's mix level (mute / fader) and must PRESERVE the sender's
    // gain and pan on the key signal. Tap law:
    //   sc[i] = dry[i] x trk_gain x (pgl + pgr) x 1/sqrt(2)
    // i.e. the track's dry post-trim sum fed through the track's own mono
    // downmix law (centre = unity so pre-existing routes keep their level;
    // hard L/R = 0.707). Volume, mute (play switch AND automation) and the
    // master gain never scale the key.

    /// Shared v95 rig: constant 0.25 source on track 0, unity click at
    /// sample 500 on track 1 through the V48 duck script
    /// (out x (1 - 0.9 x min(|sc|,1))), send armed 0 -> 1.
    fn v95_sc_rig(tag: &str) -> (Arc<Engine>, std::path::PathBuf) {
        let (reg, dir) = v48_reg(tag, "v48sc", V48_SC_SRC);
        let e = Engine::new();
        e.set_sample_rate(48000);
        let src: Arc<[f32]> = Arc::from(vec![0.25f32; 1500]);
        let mut arr = Arrangement::new();
        arr.insert(0, 0, Clip::new(0, 0)); // track 0: constant source
        arr.insert(1, 0, Clip::new(1, 500)); // track 1: click at 500
        e.set_project(Arc::new(vec![src, v48_click(1000)]), Arc::new(arr), 1500);
        let inst = reg.create_instance("v48sc", 48000.0, &[0.0]).unwrap();
        let desc = reg.desc("v48sc").unwrap().clone();
        e.set_track_fx(
            1,
            TrackFx {
                slots: Arc::new(vec![FxSlot::scripted(inst, desc)]),
            },
        );
        e.set_sc_send(1, 1 << 0);
        (e, dir)
    }

    #[test]
    fn v95_sc_export_muted_sender_still_keys() {
        if !crate::fx::rustc_available() {
            return;
        }
        let (e, dir) = v95_sc_rig("v95scmute");
        let out = e.render_project().expect("render");
        // Baseline: 0.25 source audio + click 1.0 ducked to 0.775.
        v48_tap(&out, 500, 1.025);
        // MUTE the sender: audio leaves the mix, the KEY must not.
        e.set_track_on(0, false);
        let out2 = e.render_project().expect("render");
        assert!(out2[0].abs() < 1e-9, "muted source contributes no audio");
        v48_tap(&out2, 500, 0.775); // the duck SURVIVES the sender's mute
        // Fader to zero: same story — silence in the mix, key alive.
        e.set_track_on(0, true);
        e.set_loop_vol(0, 0.0);
        let out3 = e.render_project().expect("render");
        assert!(out3[0].abs() < 1e-9, "zero-volume source contributes no audio");
        v48_tap(&out3, 500, 0.775); // ... and the duck survives the fader
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v95_sc_export_tap_tracks_gain_pan() {
        if !crate::fx::rustc_available() {
            return;
        }
        // KEY PRESERVATION (acceptance: pan/gain moves on the sender
        // audibly change the key signal): with the sender MUTED (its audio
        // gone) the duck depth is pure key level:
        //   out[500] = 1 x (1 - 0.9 x sc),  sc = 0.25 x gain x fold,
        //   fold = (pgl + pgr) x 1/sqrt(2)  (centre 1.000, hard L/R 0.707).
        let (e, dir) = v95_sc_rig("v95scgp");
        e.set_track_on(0, false);
        e.set_loop_gain(0, 0.5);
        let o = e.render_project().expect("render");
        v48_tap(&o, 500, 1.0 - 0.9 * 0.125); // sc = 0.25 x 0.5
        e.set_loop_gain(0, 2.0);
        let o = e.render_project().expect("render");
        v48_tap(&o, 500, 1.0 - 0.9 * 0.5); // sc = 0.25 x 2 — twice the key
        // Hard-left pan at unity gain: the key rides the downmix fold.
        e.set_loop_gain(0, 1.0);
        e.set_loop_pan(0, 0.0);
        let o = e.render_project().expect("render");
        let sc = 0.25 * std::f32::consts::FRAC_1_SQRT_2;
        v48_tap(&o, 500, 1.0 - 0.9 * sc);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v97 (sc-4): the receive-level table is unity everywhere on a fresh
    /// engine — an untouched project sums its sends exactly like pre-v97.
    #[test]
    fn v97_engine_sc_recv_defaults_and_clamp() {
        let e = Engine::new();
        assert_eq!(e.sc_recv_gain(1, 0), 1.0, "unity default = pre-v97 sum");
        assert_eq!(e.sc_recv_gain(7, 7), 1.0, "every slot exists");
        e.set_sc_recv_gain(1, 0, 0.5);
        assert!((e.sc_recv_gain(1, 0) - 0.5).abs() < 1e-6);
        assert_eq!(e.sc_recv_gain(0, 1), 1.0, "the reverse pair is independent");
        assert_eq!(e.sc_recv_gain(1, 2), 1.0, "neighbours untouched");
        e.set_sc_recv_gain(3, 4, -2.0);
        assert_eq!(e.sc_recv_gain(3, 4), 0.0, "negative clamps to silence");
    }

    /// v97 rig: TWO senders into target 1 (A = 0.25 DC on track 0, B = 0.5
    /// DC on track 2), click 1.0 on the target at sample 500.
    fn v97_sc_rig2(tag: &str) -> (Arc<Engine>, std::path::PathBuf) {
        let (reg, dir) = v48_reg(tag, "v48sc", V48_SC_SRC);
        let e = Engine::new();
        e.set_sample_rate(48000);
        let src_a: Arc<[f32]> = Arc::from(vec![0.25f32; 1500]);
        let src_b: Arc<[f32]> = Arc::from(vec![0.5f32; 1500]);
        let mut arr = Arrangement::new();
        arr.insert(0, 0, Clip::new(0, 0)); // sender A
        arr.insert(1, 0, Clip::new(1, 500)); // target: click at 500
        arr.insert(2, 0, Clip::new(2, 0)); // sender B
        e.set_project(Arc::new(vec![src_a, v48_click(1000), src_b]), Arc::new(arr), 1500);
        let inst = reg.create_instance("v48sc", 48000.0, &[0.0]).unwrap();
        let desc = reg.desc("v48sc").unwrap().clone();
        e.set_track_fx(
            1,
            TrackFx {
                slots: Arc::new(vec![FxSlot::scripted(inst, desc)]),
            },
        );
        e.set_sc_send(1, (1 << 0) | (1 << 2));
        (e, dir)
    }

    /// v97 (sc-4): per-(target, source) receive levels in the export mirror
    /// — same mask, different pair levels, different ducks. Senders are
    /// MUTED so their AUDIO cannot bias the tap (v95: mute keeps the key),
    /// making out[500] a pure readout of the summed, levelled key:
    ///   out[500] = 1 x (1 - 0.9 x sc),  sc = 0.25 x gA + 0.5 x gB.
    #[test]
    fn v97_sc_export_recv_gain_scales_pair() {
        if !crate::fx::rustc_available() {
            return;
        }
        let (e, dir) = v97_sc_rig2("v97pair");
        e.set_track_on(0, false);
        e.set_track_on(2, false);
        // A full, B silent: sc = 0.25 — exactly the v95 single-send duck.
        e.set_sc_recv_gain(1, 0, 1.0);
        e.set_sc_recv_gain(1, 2, 0.0);
        let o = e.render_project().expect("render");
        v48_tap(&o, 500, 1.0 - 0.9 * 0.25);
        // Swap the pair levels: now B (twice the material) drives the key.
        e.set_sc_recv_gain(1, 0, 0.0);
        e.set_sc_recv_gain(1, 2, 1.0);
        let o = e.render_project().expect("render");
        v48_tap(&o, 500, 1.0 - 0.9 * 0.5);
        // Half A + half B: linear blend of the two contributions.
        e.set_sc_recv_gain(1, 0, 0.5);
        e.set_sc_recv_gain(1, 2, 0.5);
        let o = e.render_project().expect("render");
        v48_tap(&o, 500, 1.0 - 0.9 * (0.125 + 0.25));
        // Both zero: routed but silent key — the click rides unducked.
        e.set_sc_recv_gain(1, 0, 0.0);
        e.set_sc_recv_gain(1, 2, 0.0);
        let o = e.render_project().expect("render");
        v48_tap(&o, 500, 1.0);
        // Unity again (the DEFAULT — deleting the pair state must restore
        // the pre-v97 blend of 0.25 + 0.5).
        e.set_sc_recv_gain(1, 0, 1.0);
        e.set_sc_recv_gain(1, 2, 1.0);
        let o = e.render_project().expect("render");
        v48_tap(&o, 500, 1.0 - 0.9 * 0.75);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v99 (sc-5) -> v260 (SC-LISTEN) RETARGET (card t_4f016777): the
    /// per-SENDER send gain/pan seam is REMOVED (docs/SIDECHAIN.md §
    /// LISTEN-ONLY model). Its engine-direct coverage moves to the tap
    /// itself: with no sender fold, the export duck of a MUTED sender is
    /// exactly the v95 law on BOTH targets at once, and per-pair (v97)
    /// receive levels still mix them independently. (The sender tables'
    /// absence is compile-time proof here — the setters do not exist —
    /// plus the ACTIVE-line scan pin `v260_sc_sender_surfaces_absent_scan`
    /// in ui::tests.)
    #[test]
    fn v260_sc_engine_listen_row_defaults() {
        let e = Engine::new();
        // Receive table: v97 law intact (unity default, clamp, per-pair).
        assert_eq!(e.sc_recv_gain(0, 1), 1.0, "unity default");
        e.set_sc_recv_gain(3, 1, 0.5);
        assert!((e.sc_recv_gain(3, 1) - 0.5).abs() < 1e-6);
        assert_eq!(e.sc_recv_gain(3, 2), 1.0, "neighbour pair independent");
        e.set_sc_recv_gain(4, 1, -2.0);
        assert_eq!(e.sc_recv_gain(4, 1), 0.0, "negative clamps to silence");
        // The listen-row seam keeps the v32 self-bit law untouched.
        e.set_sc_send(7, 1 << 7 | 1 << 2);
        assert_eq!(e.sc_send(7), 1 << 2, "self bit cleared on the way in");
    }

    /// v99 rig (kept for v260 LISTEN-ONLY retargets): ONE sender (0.25 DC,
    /// MUTED — v95: mute keeps the key) into TWO targets (tracks 1 and 2,
    /// each running the v48sc duck script over a 1.0 click: out =
    /// 1 - 0.9 x |sc|). Target A's click lands at sample 400, B's at 600,
    /// so the render output reads both ducks — the v260 pins prove the
    /// two targets share the v95 tap exactly and diverge only under their
    /// own per-pair receive levels.
    fn v99_sc_rig(tag: &str) -> (Arc<Engine>, std::path::PathBuf) {
        let (reg, dir) = v48_reg(tag, "v48sc", V48_SC_SRC);
        let e = Engine::new();
        e.set_sample_rate(48000);
        let src: Arc<[f32]> = Arc::from(vec![0.25f32; 1500]);
        let mut arr = Arrangement::new();
        arr.insert(0, 0, Clip::new(0, 0)); // sender (muted below)
        arr.insert(1, 0, Clip::new(1, 400)); // target A: click at 400
        arr.insert(2, 0, Clip::new(2, 600)); // target B: click at 600
        e.set_project(
            Arc::new(vec![src, v48_click(1000), v48_click(1000)]),
            Arc::new(arr),
            1500,
        );
        for t in [1usize, 2] {
            let inst = reg.create_instance("v48sc", 48000.0, &[0.0]).unwrap();
            let desc = reg.desc("v48sc").unwrap().clone();
            e.set_track_fx(
                t,
                TrackFx {
                    slots: Arc::new(vec![FxSlot::scripted(inst, desc)]),
                },
            );
        }
        e.set_sc_send(1, 1 << 0);
        e.set_sc_send(2, 1 << 0);
        e.set_track_on(0, false); // muted: audio gone, key intact (v95 law)
        (e, dir)
    }

    /// v99 (sc-5) -> v260 (SC-LISTEN) RETARGET: the sender-level scaling
    /// legs are retired (no sender fold exists); the export mirror must
    /// now produce EXACTLY the v95 tap law on both targets (muted sender,
    /// default project = unity tap 0.25) and per-pair (v97) receive levels
    /// keep mixing them independently — consumer-side-only key shaping
    /// (docs/SIDECHAIN.md § LISTEN-ONLY model).
    #[test]
    fn v260_sc_export_v95_tap_both_targets_exact() {
        if !crate::fx::rustc_available() {
            return;
        }
        let (e, dir) = v99_sc_rig("v260tap");
        // No sender table anymore: unity tap = the pure v95 law, BOTH
        // targets duck identically (v99 asserted the same numbers AT unity
        // send — they are now the ONLY numbers).
        let o = e.render_project().expect("render");
        v48_tap(&o, 400, 1.0 - 0.9 * 0.25);
        v48_tap(&o, 600, 1.0 - 0.9 * 0.25);
        // Per-receive levels shape the KEY at the LISTENER: A half-open,
        // B closed — they diverge exactly.
        e.set_sc_recv_gain(1, 0, 0.5);
        e.set_sc_recv_gain(2, 0, 0.0);
        let o = e.render_project().expect("render");
        v48_tap(&o, 400, 1.0 - 0.9 * 0.125);
        v48_tap(&o, 600, 1.0);
        let _ = std::fs::remove_dir_all(&dir);
    }
    // ---- v117 (t_7609b30f): the LIVE SC edge table must hold EVERY route.
    // The 128x128 send matrix (MAX_LOOPS=128, u128 masks) permits up to
    // 16384 (source,target) edges, but process_block materialized them
    // into a [u8; 256] stack table and dropped every edge past the 256th
    // (target-major order) with NO counter, NO notice and NO UI cap. The
    // offline export mirror (render_tracks) has no cap — so dense projects
    // ducked on export but NOT on speakers, silently. These pins drive
    // process_block directly (new_proc + stub BlockIo) — the render-based
    // v48/v95 pins exercise the uncapped mirror, not this table.

    /// v117: mono-capture stub — one block of output buffer per call.
    struct V117Io {
        out: Vec<f32>,
    }
    impl crate::backend::BlockIo for V117Io {
        fn in_buf(&self, _slot: usize) -> *const f32 {
            std::ptr::null()
        }
        fn out_buf(&self, slot: usize) -> *mut f32 {
            if slot == 0 {
                self.out.as_ptr() as *mut f32
            } else {
                std::ptr::null_mut()
            }
        }
    }

    /// v117: RT-harness proc — slot 0 carries BOTH output mask bits
    /// (mask_out_l=1, mask_out_r=1), so the core routes it through the
    /// mono-fold path v_m = (v_l + v_r)/sqrt2: a centre-panned click
    /// keeps unity exactly like the v48/v95 mirror asserts absorb.
    pub(super) fn v117_proc(e: &Arc<Engine>) -> Proc {
        v281_proc(e, 0)
    }

    pub(super) fn v117_run_blocks(p: &mut Proc, len: usize, n: usize) -> Vec<f32> {
        let mut evs: Vec<(u32, Vec<u8>)> = Vec::new();
        let mut out = vec![0.0f32; len];
        let mut b = 0;
        while b < len {
            let io = V117Io {
                out: vec![0.0f32; n],
            };
            p.process_block(n, &mut evs, &io);
            let take = n.min(len - b);
            out[b..b + take].copy_from_slice(&io.out[..take]);
            b += take;
        }
        out
    }

    /// Feed real RT blocks to the UI tap without opening an audio device.
    #[allow(clippy::type_complexity)] // same timestamped MIDI queue as process_block
    pub(crate) fn test_synth_pump(e: &Arc<Engine>, block_frames: usize) -> impl FnMut(&mut Vec<(u32, Vec<u8>)>) {
        let mut proc = v117_proc(e);
        let io = V117Io { out: vec![0.0; block_frames] };
        move |events| proc.process_block(block_frames, events, &io)
    }

    fn v1213_fm_registry() -> crate::synth::Registry {
        let dir = std::env::temp_dir().join(format!("sp-v1213-fm-{}", std::process::id()));
        crate::synth::Registry::open(dir)
    }

    fn v1213_fm_engine(reg: &crate::synth::Registry) -> Arc<Engine> {
        let e = Engine::new();
        e.set_sample_rate(48000);
        e.set_midi_live(true);
        let fm = reg.create_instance("fm", 48000.0, &[]).expect("bundled FM instrument");
        e.set_track_synth(0, Some(Arc::new(SynthHandle::Script(fm))));
        e
    }

    #[test]
    fn v1213_synth_output_follows_the_rendered_track() {
        let e = v1213_fm_engine(&v1213_fm_registry());
        let mut proc = v117_proc(&e);
        let n = 256;
        let io = V117Io { out: vec![0.0; n] };
        let mut events = Vec::new();
        let mut samples = Vec::new();

        e.set_synth_output_track(Some(0));
        proc.process_block(n, &mut events, &io);
        assert_eq!(e.drain_synth_output(0, &mut samples, n), n, "an open idle window gets clocked silence");
        assert!(samples.iter().all(|&x| x == 0.0));

        events.push((0, vec![0x90, 60, 100]));
        proc.process_block(n, &mut events, &io);
        assert_eq!(e.drain_synth_output(1, &mut samples, n), 0, "other tracks cannot read this tap");
        assert_eq!(e.drain_synth_output(0, &mut samples, n), n);
        assert!(samples.iter().any(|x| x.abs() > 1e-4), "a held FM note must reach its own tap");
        assert_eq!(samples, proc.midi_scratch[0][..n], "tap is the exact pre-mix synth signal");
        assert_eq!(crate::testing_alloc::allocs_during(|| proc.process_block(n, &mut events, &io)), 0);

        // Leave the last sounding block unread, then switch to a quiet track.
        e.set_synth_output_track(Some(1));
        assert_eq!(e.drain_synth_output(1, &mut samples, n), 0, "no previous track's data");
        proc.process_block(n, &mut events, &io);
        assert_eq!(e.drain_synth_output(1, &mut samples, n), n);
        assert!(samples.iter().all(|&x| x == 0.0));

        e.set_synth_output_track(None);
        proc.process_block(n, &mut events, &io);
        assert_eq!(e.drain_synth_output(1, &mut samples, n), 0);
        assert!(samples.is_empty());
    }

    #[test]
    fn v1213_synth_tap_preserves_output_bits() {
        let reg = v1213_fm_registry();
        let render = |track| {
            let e = v1213_fm_engine(&reg);
            let mut arr = Arrangement::new();
            arr.insert(1, 0, crate::arrange::Clip::new(0, 0));
            let backing: Arc<[f32]> = Arc::from(vec![0.125; 4096]);
            e.set_project(Arc::new(vec![backing]), Arc::new(arr), 4096);
            e.set_transport(true);
            e.set_synth_output_track(track);
            let mut proc = v117_proc(&e);
            let mut events = vec![(0, vec![0x90, 60, 100])];
            let io = V117Io { out: vec![0.0; 256] };
            proc.process_block(256, &mut events, &io);
            assert!(io.out.windows(2).any(|p| (p[0] - p[1]).abs() > 1e-5), "synth audible over backing clip");
            if let Some(t) = track {
                let mut samples = Vec::new();
                assert_eq!(e.drain_synth_output(t, &mut samples, 256), 256);
                if t == 0 {
                    assert!(samples.iter().any(|x| x.abs() > 1e-4));
                } else {
                    assert!(samples.iter().all(|&x| x == 0.0), "an audio clip is not synth output");
                }
            }
            io.out.iter().map(|x| x.to_bits()).collect::<Vec<_>>()
        };
        let closed = render(None);
        assert_eq!(closed, render(Some(0)), "tapping the sounding synth is bit-identical");
        assert_eq!(closed, render(Some(1)), "tapping a quiet synth lane is also bit-identical");
    }

    /// v560 (card t_fef4eb49): the fx_cache comment claimed the RT thread's
    /// only allocation was the rare fx_gen refresh. MEASURED, not opinion:
    /// a steady-state block (transport stopped, nothing armed, empty
    /// project) allocates ZERO on the calling thread — the v439 count-in
    /// buffer and the fx_gen refresh are the only allocation sites and
    /// both are user-driven (outside this window). The v451 expr pin's
    /// allocator now lives in `crate::testing_alloc` (one global
    /// allocator per binary).
    #[test]
    fn v560_rt_steady_state_alloc_free() {
        let e = Arc::new(Engine::new());
        e.set_sample_rate(48000);
        let mut p = v117_proc(&e);
        let mut evs: Vec<(u32, Vec<u8>)> = Vec::new();
        let io = V117Io {
            out: vec![0.0f32; 256],
        };
        // Warm-up: first-touch and std-internal init must not ride the
        // counter; only the measured window does.
        for _ in 0..4 {
            p.process_block(256, &mut evs, &io);
        }
        let n = crate::testing_alloc::allocs_during(|| {
            for _ in 0..64 {
                p.process_block(256, &mut evs, &io);
            }
        });
        assert_eq!(n, 0, "steady-state RT block allocated {n} time(s)");
    }

    /// v560 (card t_fef4eb49): the production half of this file (up to the
    /// first `#[cfg(test)]`) must not regress to the retired pre-v474
    /// contract wording ("park/auto-stop at the project end", the v474
    /// "PlayAll guard") nor name a removed identifier (`chains_snapshot`,
    /// `finish_take`, `has_entries`, the renamed v164 pin). Needles are
    /// concat!-split so the pin cannot pass off its own literals;
    /// sabotage-proved both polarities.
    #[test]
    fn v560_audio1_prod_text_no_stale_park_contract() {
        let src = include_str!("mod.rs");
        let prod = &src[..src.find(concat!("#[cfg(", "test)]\nmod tests {")).unwrap()];
        let stale = [
            concat!("park at the ", "end"),
            concat!("park at the project ", "end"),
            concat!("parks at the project ", "end"),
            concat!("park or wrap at the ", "project"),
            concat!("PlayAll ", "guard"),
            concat!("finish_", "take"),
            concat!("chains_", "snapshot"),
            concat!("has_", "entries"),
            concat!("v164_stage_n12_", "passthrough"),
        ];
        for needle in stale {
            assert!(
                !prod.contains(needle),
                "stale comment contract regressed into prod text: {needle:?}"
            );
        }
    }

    #[test]
    fn v117_live_edge_table_keys_targets_past_256() {
        if !crate::fx::rustc_available() {
            return;
        }
        let (reg, dir) = v48_reg("v117sc400", "v48sc", V48_SC_SRC);
        let e = Engine::new();
        e.set_sample_rate(48000);
        let src: Arc<[f32]> = Arc::from(vec![0.01f32; 1536]);
        let click = v48_click(64);
        let mut arr = Arrangement::new();
        for s in 5..105usize {
            arr.insert(s, 0, Clip::new(0, 0)); // constant material
        }
        for t in 1..=4usize {
            arr.insert(t, 0, Clip::new(1, 1000)); // click being ducked
        }
        arr.insert(106, 0, Clip::new(1, 1100)); // unrouted control click
        e.set_project(Arc::new(vec![src, click]), Arc::new(arr), 1536);
        let mut m = 0u128;
        for s in 5..105 {
            m |= 1u128 << s;
        }
        let desc = reg.desc("v48sc").unwrap().clone();
        for t in 1..=4usize {
            let inst = reg.create_instance("v48sc", 48000.0, &[0.0]).unwrap();
            e.set_track_fx(
                t,
                TrackFx {
                    slots: Arc::new(vec![FxSlot::scripted(inst, desc.clone())]),
                },
            );
            e.set_sc_send(t, m); // 100 sources each -> 400 edges total
        }
        // Control: same effect, NO send — must stay at unity (guards the
        // fix against over-keying). Track 106 is OUTSIDE the 5..105
        // sender band so the mute loop below never touches it.
        let inst = reg.create_instance("v48sc", 48000.0, &[0.0]).unwrap();
        e.set_track_fx(
            106,
            TrackFx {
                slots: Arc::new(vec![FxSlot::scripted(inst, desc)]),
            },
        );
        // v95 (sc-3): mute removes the AUDIO but keeps the KEY material —
        // so the capture at 1000 is purely the four target clicks.
        for s in 5..105 {
            e.set_track_on(s, false);
        }
        e.set_transport(true);
        let mut p = v117_proc(&e);
        let out = v117_run_blocks(&mut p, 1536, 512);
        // Target-major fill: edges 257..400 fed target 3 (only 56 of its
        // 100 survived) and target 4 (none) under the old cap. Post-fix
        // all four saturate: sc = 100 x 0.01 = 1.0 -> click x 0.1 each.
        let got = out[1000];
        assert!(
            (got - 0.4f32).abs() < 0.02,
            "out[1000] = {got} want 0.4 (4 saturated ducks); \
             ~1.7 = truncated edges (t3 partial, t4 un-keyed) = THE BUG"
        );
        assert!(
            (out[1100] - 1.0f32).abs() < 0.01,
            "unrouted control must stay at unity, got {}",
            out[1100]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v117_live_edge_table_dense_matrix_no_loss() {
        if !crate::fx::rustc_available() {
            return;
        }
        let (reg, dir) = v48_reg("v117sc16k", "v48sc", V48_SC_SRC);
        let e = Engine::new();
        e.set_sample_rate(48000);
        let src: Arc<[f32]> = Arc::from(vec![0.01f32; 1536]);
        let mut arr = Arrangement::new();
        arr.insert(0, 0, Clip::new(2, 1100)); // control click (unrouted)
        for t in 1..128usize {
            arr.insert(t, 0, Clip::new(0, 0)); // material (audible: 0.01)
            arr.insert(t, 1, Clip::new(1, 1000)); // click being ducked
            e.set_sc_send(t, !1u128 & !(1u128 << t)); // every other track
        }
        e.set_project(
            Arc::new(vec![src, v48_click(64), v48_click(64)]),
            Arc::new(arr),
            1536,
        );
        let desc = reg.desc("v48sc").unwrap().clone();
        for t in 0..128usize {
            let inst = reg.create_instance("v48sc", 48000.0, &[0.0]).unwrap();
            e.set_track_fx(
                t,
                TrackFx {
                    slots: Arc::new(vec![FxSlot::scripted(inst, desc.clone())]),
                },
            );
        }
        e.set_transport(true);
        let mut p = v117_proc(&e);
        let out = v117_run_blocks(&mut p, 1536, 512);
        // 127 targets x 126 senders = 16002 edges (98% of the structural
        // bound). The old cap keyed only the first two targets. Post-fix
        // every target saturates: (click 1.0 + material 0.01) x 0.1 each.
        let want = 127.0f32 * 1.01 * 0.1;
        let got = out[1000];
        assert!(
            (got - want).abs() < 0.05,
            "out[1000] = {got} want {want}; ~126 = truncated (THE BUG)"
        );
        // At 1100 only the ducked material tails (+ the control click).
        let want2 = 1.0f32 + 127.0 * 0.01 * 0.1;
        assert!(
            (out[1100] - want2).abs() < 0.05,
            "out[1100] = {} want {want2}",
            out[1100]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v117_live_edge_table_has_no_truncation_guard() {
        let src = include_str!("mod.rs").replace("\r\n", "\n");
        let body = super::w4_tests::extract_fn(&src, "fn process_block_core(");
        // Full-body sanity anchor (same pattern as w4_rt_core): the SC tap
        // consumption must be inside the extracted body.
        assert!(
            body.contains("sc_build[e_tgt[k] as usize]"),
            "body truncated"
        );
        // Polarity A: the silent-drop append guard may NEVER come back —
        // the table is sized to the structural bound, so an append that
        // could be refused is the bug itself. concat! so this pin's own
        // source can never satisfy its scan.
        let forbidden = concat!("n_edge <", " e_src.len()");
        assert!(
            !body.contains(forbidden),
            "process_block re-grew a silent edge-table cap: `{forbidden}`"
        );
        // Polarity B: the table must ACTUALLY be resized to the
        // structural bound (MAX_LOOPS x MAX_LOOPS) — not merely mention
        // it: the needle is the resize call itself (a comment mentioning
        // the const while sizing to a literal passed this pin vacuously —
        // sabotage-caught v117). The fix is present, not just the guard.
        assert!(
            body.contains(concat!("resize(MAX_", "SC_EDGES")),
            "process_block must size the SC edge table to MAX_SC_EDGES"
        );
    }

    // ---- v281 (latency audit, card t_0c0fffb4): the engine adds ZERO
    // BLOCKS of latency — this family pins that law from both ends.
    //
    // The longest live route (external source -> in-slot -> input monitor
    // -> track chain -> MIX-RT-1 routing fan-out -> master chain -> master
    // fader -> out-slot) runs entirely inside ONE process_block call: a
    // signal entering at sample i of a block must leave at sample i of the
    // SAME block. The server-cycle portion of the budget lives BELOW the
    // engine and is measured out-of-band (examples/latency_probe.rs +
    // docs/LATENCY.md). Any future staging, priming block, or queue between
    // input and output reddens these pins BEFORE it becomes user-perceived
    // latency.

    /// v281: input+output stub — slot 0 serves BOTH directions (the v117
    /// idiom with the input half added; the mask decides whether the core
    /// reads the input side at all).
    struct V281Io {
        inp: Vec<f32>,
        out: Vec<f32>,
    }
    impl crate::backend::BlockIo for V281Io {
        fn in_buf(&self, slot: usize) -> *const f32 {
            if slot == 0 {
                self.inp.as_ptr()
            } else {
                std::ptr::null()
            }
        }
        fn out_buf(&self, slot: usize) -> *mut f32 {
            if slot == 0 {
                self.out.as_ptr() as *mut f32
            } else {
                std::ptr::null_mut()
            }
        }
    }

    /// The RT-harness proc body with an explicit input mask (single home;
    /// `v117_proc` is the mask_in = 0 — no input side — case).
    pub(super) fn v281_proc(e: &Arc<Engine>, mask_in: u64) -> Proc {
        let (h, _rx) = std::sync::mpsc::sync_channel::<Evt>(64);
        let tx = EvtTx(h);
        new_proc(
            tx,
            Arc::new(std::sync::atomic::AtomicU32::new(1.0f32.to_bits())),
            Arc::new(std::sync::atomic::AtomicU32::new(0)),
            Arc::new(crate::meter::MeterRing::new()),
            Arc::new(std::sync::atomic::AtomicU64::new(0)),
            Arc::new(std::sync::atomic::AtomicU64::new(mask_in)),
            Arc::new(std::sync::atomic::AtomicU64::new(1)),
            Arc::new(std::sync::atomic::AtomicU64::new(1)),
            e.clone(),
            48000,
        )
    }

    #[test]
    fn v281_monitor_route_same_block() {
        // Engine::new defaults carry the law: selected track 0, monitor ON,
        // unity gain/vol (mon_env seeds at 1.0 — no startup ramp), metronome
        // OFF. This is the default live-mixing configuration.
        let e = Engine::new();
        e.set_sample_rate(48000);
        let mut p = v281_proc(&e, 1); // slot 0 connected as input
        let n = 256;
        let mut inp = vec![0.0f32; n];
        inp[0] = 1.0; // single-sample impulse at the block head
        let io = V281Io {
            inp,
            out: vec![0.0f32; n],
        };
        let mut evs: Vec<(u32, Vec<u8>)> = Vec::new();
        p.process_block(n, &mut evs, &io);
        // LAW: the impulse leaves in the SAME block, at the SAME sample.
        let first = io.out.iter().position(|&v| v.abs() > 0.25);
        assert_eq!(
            first,
            Some(0),
            "the monitor route must pass the impulse through in the same block \
             at sample 0; first loud sample = {first:?} — any internal staging \
             shows up here as added latency"
        );
        // A single-sample impulse stays single-sample: nothing diffused it
        // (a delay line or re-pump would smear the impulse across the block).
        let tail = io.out[1..].iter().filter(|v| v.abs() > 1e-6).count();
        assert_eq!(tail, 0, "impulse diffused over {tail} later samples");
    }

    #[test]
    fn v281_playback_start_first_audio() {
        // "playback start -> first audio": the FIRST block processed after
        // the transport flag goes on must already carry the clip — no
        // priming block, no pre-roll stall. (The server-cycle portion of
        // the boundary is measured by examples/latency_probe.rs.)
        let e = Engine::new();
        e.set_sample_rate(48000);
        let mat: Arc<[f32]> = v186_tone(0.25, 512); // constant: robust to phase
        let mut arr = Arrangement::new();
        arr.insert(0, 0, Clip::new(0, 0)); // asset 0 at sample 0, plays to end
        e.set_project(Arc::new(vec![mat]), Arc::new(arr), 512);
        e.set_transport(true);
        let mut p = v281_proc(&e, 0); // no input side
        let n = 256;
        let io = V281Io {
            inp: vec![],
            out: vec![0.0f32; n],
        };
        let mut evs: Vec<(u32, Vec<u8>)> = Vec::new();
        p.process_block(n, &mut evs, &io);
        let loud = io.out.iter().filter(|v| v.abs() > 0.01).count();
        assert!(
            loud > 0,
            "the first block after set_transport(true) must carry clip audio \
             (playback start -> first audio = 0 extra blocks); got silence"
        );
    }

    #[test]
    #[ignore = "slow-tier: wall-time-heavy per-block cost table (v281 latency audit)"]
    fn v281_rt_block_cost_budget() {
        if !crate::fx::rustc_available() {
            return;
        }
        // The per-block cost the JACK quantum negotiation must fit under
        // (docs/LATENCY.md). Worst realistic live-mix rig, built
        // CUMULATIVELY so each config's numbers decompose the cost:
        //   bare 16 tracks (app default) -> +3 script FX/track
        //   -> +routing fan-out (every track -> 2 destinations + master)
        //   -> +2-slot master chain (v272) = the worst case.
        let (reg, dir) = v48_reg("v281cost", "v48sc", V48_SC_SRC);
        let desc = reg.desc("v48sc").unwrap().clone();
        let e = Engine::new();
        e.set_sample_rate(48000);
        let mat: Arc<[f32]> = v186_tone(0.01, 4096);
        let mut arr = Arrangement::new();
        for t in 0..16usize {
            arr.insert(t, 0, Clip::new(0, 0));
        }
        e.set_project(Arc::new(vec![mat]), Arc::new(arr), 4096);
        e.set_transport(true);
        let mk_slots = |k: usize| -> Vec<FxSlot> {
            (0..k)
                .map(|_| {
                    let inst = reg.create_instance("v48sc", 48000.0, &[0.0]).unwrap();
                    FxSlot::scripted(inst, desc.clone())
                })
                .collect()
        };

        let mut rows = String::new();
        let configs = [
            ("bare-16t", false, false, false),
            ("+3fx-per-track", true, false, false),
            ("+route-fanout", true, true, false),
            ("+master-fx-WORST", true, true, true),
        ];
        for &(name, chains, routes, master) in &configs {
            if chains {
                for t in 0..16usize {
                    e.set_track_fx(t, TrackFx { slots: Arc::new(mk_slots(3)) });
                }
            }
            if routes {
                for t in 0..16usize {
                    // Acyclic fan-out: every track -> the next two HIGHER
                    // tracks + master (a wrapping mask makes a cycle, and the
                    // routing materializer rejects cycles at RT — the guard
                    // itself is audit-worthy: routing.rs panics rather than
                    // materializing a loop).
                    let mask: u128 = if t + 2 < 16 {
                        (1u128 << (t + 1)) | (1u128 << (t + 2))
                    } else if t + 1 < 16 {
                        1u128 << (t + 1)
                    } else {
                        0
                    };
                    e.set_track_route(t, mask, true);
                }
            }
            if master {
                e.set_master_fx(TrackFx { slots: Arc::new(mk_slots(2)) });
            }
            let mut p = v281_proc(&e, 0);
            for &n in &[1024usize, 512, 256, 64] {
                let mut evs: Vec<(u32, Vec<u8>)> = Vec::new();
                let io = V281Io {
                    inp: vec![],
                    out: vec![0.0f32; n],
                };
                // Warm-up: the first calls absorb table refreshes and
                // first-touch of the reused buffers.
                for _ in 0..20 {
                    p.process_block(n, &mut evs, &io);
                }
                let reps = 300;
                let t0 = std::time::Instant::now();
                for _ in 0..reps {
                    p.process_block(n, &mut evs, &io);
                }
                let per = t0.elapsed().as_secs_f64() * 1e6 / reps as f64;
                rows.push_str(&format!(
                    "{name:18} n={n:4}  {per:9.1} us/block  {:8.3} us/1k-samples\n",
                    per * 1000.0 / n as f64
                ));
                // Budget walls: structural-regression detectors sized for
                // the DEV profile (~1.8x over its gate-time worst config,
                // n=1024: 2.26 ms) - there they catch >=2x cost growth.
                // MEASURED v545 under citest (what the slow tier and CI
                // run): worst n=1024 472 us vs the 4000 us wall (~8x),
                // n=64 31 us vs 1000 us (~32x) - so on citest the walls
                // only catch ORDER-OF-MAGNITUDE growth (a per-block
                // allocation storm, a staging queue), never machine noise.
                // Gate-time table: docs/LATENCY.md.
                let budget = match n {
                    1024 => 4_000.0, // 19% of the 21.3 ms observed period
                    512 => 3_000.0,  // 28% of the 10.67 ms period
                    256 => 2_000.0,  // 37% of the 5.33 ms period
                    _ => 1_000.0,    // 64 frames: 75% of the 1.33 ms period
                };
                assert!(
                    per < budget,
                    "{name} n={n}: {per:.1} us/block exceeds the {budget:.0} us \
                     budget wall (docs/LATENCY.md)"
                );
            }
        }
        eprintln!(
            "v281 per-block cost table (worst-case rig, dev profile — release/citest runs faster):\n{rows}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- v186 (MIX-RT-1): live routing through the real Proc -------------
    // Same RT harness as v117 (V117Io slot 0 = L+R mono-fold, so a
    // centre-panned signal keeps unity). Clips + constant assets only —
    // no script compile, quick tier.

    fn v186_tone(v: f32, n: usize) -> Arc<[f32]> {
        Arc::from(vec![v; n])
    }

    fn v186_bits(x: &[f32]) -> Vec<u32> {
        x.iter().map(|v| v.to_bits()).collect()
    }

    /// Engine rig: track 0 plays a 0.25 tone at vol 0.5 (centre), track 1
    /// is a silent bus. Steady state after block 1 (amp ramps settle).
    fn v186_engine() -> (Arc<Engine>, usize) {
        let e = Engine::new();
        e.set_sample_rate(48000);
        let n = 1024usize;
        let mut arr = Arrangement::new();
        arr.insert(0, 0, Clip::new(0, 0));
        e.set_project(Arc::new(vec![v186_tone(0.25, n)]), Arc::new(arr), n as u64);
        e.set_loop_vol(0, 0.5);
        e.set_transport(true);
        (e, n)
    }

    fn v186_capture(e: &Arc<Engine>, n: usize) -> Vec<f32> {
        let mut p = v117_proc(e);
        v117_run_blocks(&mut p, n, 512)
    }

    #[test]
    fn v186_rt_default_route_bit_exact() {
        // R3 / § 4.5: writing EXPLICIT {MASTER} sets (bumping route_gen and
        // forcing a full materialization) must leave the master stream
        // byte-identical to the untouched project — the all-master fast
        // path is the pre-routing code, unchanged. Third capture with a REAL edge
        // proves the harness actually discriminates (anti-vacuity leg).
        let (e, n) = v186_engine();
        let base = v186_capture(&e, n);
        assert!(base[700].abs() > 0.05, "tone must ride the bus (got {})", base[700]);
        for t in 0..MAX_LOOPS {
            e.set_track_route(t, 0, true);
        }
        assert!(e.routes_all_master());
        let again = v186_capture(&e, n);
        assert_eq!(
            v186_bits(&base),
            v186_bits(&again),
            "explicit {{MASTER}} routes must be BIT-exact vs untouched defaults"
        );
        // Discrimination leg: route 0 -> {1} (master OFF) and MUTE the bus.
        // A unity bus path sounds like the direct path (that is the law),
        // so the discriminating state is the cascade: muting the bus must
        // silence the steady master (proves routing is actually live).
        e.set_track_route(0, 1 << 1, false);
        e.set_track_route(1, 0, true);
        e.set_track_on(1, false);
        let routed = v186_capture(&e, n);
        assert!(
            routed[700] == 0.0,
            "bus-only route through a MUTED bus must silence the master (got {})",
            routed[700]
        );
    }

    #[test]
    fn v186_rt_fanout_unity_and_bus_fader() {
        // R3 / § 4.2+§ 4.3: 0 -> {MASTER, 1}, 1 -> {MASTER}: the master
        // carries the sender's contribution TWICE — its direct copy plus
        // the copy through the destination's (here passthrough, centre-
        // panned) chain, unity, NOT 2/3 of anything (v253 § 4.1: both
        // copies are equal only because the destination is neutral; its
        // chain/pan now shape what it forwards). The bus FADER rides only
        // its own material, so sweeping it leaves the master byte-identical
        // (§ 4.2: each sender's gain was baked at its own tap).
        let (e, n) = v186_engine();
        let single = v186_capture(&e, n);
        e.set_track_route(0, 1 << 1, true);
        let single_v = single[700];
        let fan = v186_capture(&e, n);
        assert!(
            (fan[700] - 2.0 * single_v).abs() < 0.05 * single_v.abs() + 1e-6,
            "fan-out must be exactly twice the single path (unity edges): \
             single {single_v}, fan {}, expected {}",
            fan[700],
            2.0 * single_v
        );
        // Bus fader sweep: track 1 has no material of its own, so its
        // volume must not touch the received material (bit-exact law).
        e.set_loop_vol(1, 0.3);
        let f30 = v186_capture(&e, n);
        e.set_loop_vol(1, 0.9);
        let f90 = v186_capture(&e, n);
        assert_eq!(
            v186_bits(&f30),
            v186_bits(&f90),
            "the destination fader never rides received material (§ 4.2)"
        );
    }

    #[test]
    fn v186_rt_mute_cascades() {
        // R3 / § 4.3: 0 -> {1} (master OFF), 1 -> {MASTER}: the bus is the
        // sender's ONLY path to the master; muting the bus mutes everything
        // it received, unmuting restores it bit-for-bit.
        let (e, n) = v186_engine();
        e.set_track_route(0, 1 << 1, false);
        e.set_track_route(1, 0, true);
        let via_bus = v186_capture(&e, n);
        assert!(
            (via_bus[700] - 0.125).abs() < 0.01,
            "bus path carries the sender once ({} want ~0.125)",
            via_bus[700]
        );
        e.set_track_on(1, false);
        let muted = v186_capture(&e, n);
        // Probe the steady window: a mute fades the bus out (amp-hold keeps
        // the slot alive until the fade completes), so only post-fade
        // samples must be silent.
        assert!(
            muted[700] == 0.0 && muted[900] == 0.0,
            "muting the bus must mute everything routed through it (got {} {})",
            muted[700],
            muted[900]
        );
        e.set_track_on(1, true);
        let back = v186_capture(&e, n);
        assert_eq!(v186_bits(&via_bus), v186_bits(&back));
    }

    #[test]
    fn v186_rt_export_matches_live_fanout() {
        // R7 export-speakers-agreement. v253 § 4.1/§ 4.2 amendment (the
        // routed copy now rides the DESTINATION's pan — the sender's pan
        // never rides the mono pre-pan edge): with 0 -> {1} (master off)
        // the routed export equals the default export EXACTLY when sender
        // and destination share a pan (the pan-fold is still applied
        // ONCE, now at the destination). Discrimination legs prove the
        // pan law: sweeping the sender changes nothing bit-for-bit;
        // sweeping the destination changes everything.
        let (e, n) = v186_engine();
        e.set_loop_pan(0, 0.3);
        e.set_loop_pan(1, 0.3);
        let base = e.render_tracks(None, n).expect("export");
        e.set_track_route(0, 1 << 1, false);
        e.set_track_route(1, 0, true);
        let routed = e.render_tracks(None, n).expect("export routed");
        assert!(base.iter().any(|v| v.abs() > 0.05), "baseline export audible");
        assert_eq!(
            v186_bits(&base),
            v186_bits(&routed),
            "export must mirror the live fan-out (unity, pan-fold once — \
             now at the destination, docs/MIXER-ROUTING.md § 4.1 v253)"
        );
        // Sender pan sweep: the tap sits PRE-pan, the export cannot notice.
        e.set_loop_pan(0, -0.7);
        let r_src = e.render_tracks(None, n).expect("export sender-pan");
        assert_eq!(
            v186_bits(&routed),
            v186_bits(&r_src),
            "the sender's pan must never ride a routed edge into the export (§ 4.2 v253)"
        );
        // Destination pan sweep: it shapes everything it folds.
        e.set_loop_pan(1, -0.7);
        let r_dst = e.render_tracks(None, n).expect("export dest-pan");
        assert_ne!(
            v186_bits(&routed),
            v186_bits(&r_dst),
            "the destination's pan must shape the routed export (§ 4.2 v253)"
        );
    }

    #[test]
    fn v186_rt_sc_independence() {
        // R8 § 9 decoupling law: route writes never touch an SC atomic.
        // (v260 SC-LISTEN retarget: the per-sender gain/pan tables are
        // retired with the sender model — the surviving SC state is the
        // listen-row masks + the per-pair receive levels.)
        let e = Engine::new();
        e.set_sc_send(3, 1 << 9);
        e.set_sc_recv_gain(4, 2, 0.4);
        let sends: Vec<u128> = (0..MAX_LOOPS).map(|t| e.sc_send(t)).collect();
        let recvs: Vec<f32> = (0..64usize)
            .flat_map(|t| (0..64usize).map(move |s| (t, s)))
            .map(|(t, s)| e.sc_recv_gain(t, s))
            .collect();
        // A dense burst of route writes (including the same tracks).
        for t in 0..MAX_LOOPS {
            e.set_track_route(t, (1u128 << ((t + 1) % MAX_LOOPS)) | (1u128 << ((t + 7) % MAX_LOOPS)), t % 3 != 0);
        }
        assert_eq!((0..MAX_LOOPS).map(|t| e.sc_send(t)).collect::<Vec<_>>(), sends);
        assert_eq!(
            (0..64usize)
                .flat_map(|t| (0..64usize).map(move |s| (t, s)))
                .map(|(t, s)| e.sc_recv_gain(t, s))
                .collect::<Vec<_>>(),
            recvs
        );
    }

    #[test]
    fn v186_rt_setter_clears_self_and_allows_nowhere() {
        // R1/R4 § 5 + § 7. RETARGETED v254 (§ 7 amendment, card
        // t_a990da43): the never-empty normalization is REVOKED —
        // (mask 0, master off) stores as nowhere. The self bit stays
        // cleared.
        let e = Engine::new();
        assert!(e.track_route_master(9) && e.track_route(9) == 0, "default {{MASTER}}");
        e.set_track_route(9, (1 << 9) | (1 << 20), false);
        assert_eq!(e.track_route(9), 1 << 20, "self bit cleared");
        assert!(!e.track_route_master(9), "bus-only set is supported");
        assert!(!e.routes_all_master(), "bus-only state flips the verdict");
        e.set_track_route(9, 1 << 9, false);
        assert_eq!(e.track_route(9), 0, "self-only mask empties the mask");
        assert!(!e.track_route_master(9), "v254 § 7: MASTER is NOT re-armed");
        assert!(!e.routes_all_master(), "a nowhere set keeps the fast path OFF");
        e.set_track_route(9, 0, true);
        assert!(e.track_route_master(9), "explicit {{MASTER}} restores the default");
        assert!(e.routes_all_master(), "back to explicit {{MASTER}} = fast");
    }

    #[test]
    fn v254_nowhere_silent_in_master_and_restore_bit_exact() {
        // Card AC (docs/MIXER-ROUTING.md § 7 amendment): deselect ALL
        // destinations -> the channel feeds nothing (silent master, live
        // RT path); re-enabling {MASTER} restores the untouched stream
        // BIT-EXACTLY (§ 4.5 fast-path law survives the excursion).
        let (e, n) = v186_engine();
        let base = v186_capture(&e, n);
        assert!(base[700].abs() > 0.05, "tone must ride the master (got {})", base[700]);
        e.set_track_route(0, 0, false); // nowhere (v254 § 7)
        assert!(!e.routes_all_master(), "nowhere must NOT be swallowed by the fast path");
        assert!(!e.track_route_master(0) && e.track_route(0) == 0, "setter stores the empty set");
        let off = v186_capture(&e, n);
        assert!(
            off[700] == 0.0 && off[900] == 0.0,
            "a nowhere channel must be silent at the master (got {} {})",
            off[700],
            off[900]
        );
        e.set_track_route(0, 0, true); // re-enable {MASTER}
        assert!(e.routes_all_master(), "explicit {{MASTER}} returns to the fast path");
        let back = v186_capture(&e, n);
        assert_eq!(
            v186_bits(&base),
            v186_bits(&back),
            "re-enabling {{MASTER}} must restore the all-master audio bit-exact"
        );
    }

    #[test]
    fn v254_export_nowhere_leaks_nothing() {
        // Export-speakers-agreement under the v254 law: a nowhere track
        // is silent on EVERY render path. (a) full export, (b) its STEM
        // (single-track export = what the track adds to the mix — and
        // nowhere adds nothing), (c) material routed INTO a nowhere bus,
        // and (d) restoring both tracks to {MASTER} returns the
        // untouched export bit-for-bit. Pre-fix (v253 tree) (a) leaked:
        // the nowhere node has no edges, so the routing graph never
        // marked it involved and the historical streaming fallback
        // rendered it into `out`.
        let silent = |r: Option<Vec<f32>>| -> bool {
            match r {
                None => true,
                Some(b) => !b.iter().any(|v| v.abs() > 1e-9),
            }
        };
        let (e, n) = v186_engine();
        let base = e.render_tracks(None, n).expect("export audible");
        assert!(base.iter().any(|v| v.abs() > 0.05), "baseline export audible");
        e.set_track_route(0, 0, false); // nowhere
        assert!(silent(e.render_tracks(None, n)), "nowhere full export must be silent");
        assert!(silent(e.render_tracks(Some(0), n)), "nowhere STEM export must be silent");
        // Nowhere DEAD-END BUS: 0 -> {1} (sender master OFF), bus 1
        // nowhere: the chain runs over the sum (§ 4.3) and folds nowhere.
        e.set_track_route(0, 1 << 1, false);
        e.set_track_route(1, 0, false);
        assert!(
            silent(e.render_tracks(None, n)),
            "material routed into a nowhere bus must not leak into the export"
        );
        // (d) restore {MASTER} — bit-exact vs the untouched export.
        e.set_track_route(0, 0, true);
        e.set_track_route(1, 0, true);
        let back = e.render_tracks(None, n).expect("restored export");
        assert_eq!(v186_bits(&base), v186_bits(&back), "restored export bit-exact (§ 4.5)");
    }

    // ---- v272 (card t_caf1b643): the MASTER channel — a routable -------
    // post-FX processing bus (docs/MIXER-ROUTING.md § 13): every track
    // routed to MASTER contributes its POST-chain output; the sum passes
    // through the master's OWN chain before the master fader and the
    // ports. Harness = v186/v253's (real Proc, compiled ×2 script, rustc
    // guard): one ×2 slot doubles a signal, so the master table is
    // observable as a 2× on the captured physical output.

    /// Publish the master chain as `n` ×2 script slots.
    fn v272_gain_master(e: &Engine, reg: &crate::fx::Registry, n: usize) {
        let desc = reg.desc("v253x2").unwrap().clone();
        let slots: Vec<FxSlot> = (0..n)
            .map(|_| {
                FxSlot::scripted(
                    reg.create_instance("v253x2", 48000.0, &[0.0]).unwrap(),
                    desc.clone(),
                )
            })
            .collect();
        e.set_master_fx(TrackFx { slots: Arc::new(slots) });
    }

    #[test]
    fn v272_master_chain_processes_the_sum() {
        // AC pin (a): tracks whose destination set includes MASTER
        // contribute their post-chain output, and the master chain
        // processes the SUM. Single sender: base ~0.125, the ×2 master
        // chain doubles the physical output. Fan-out leg: 0 -> {MASTER, 1}
        // makes the master carry the sender TWICE (the v186 fan-out law —
        // own copy + the copy through the neutral bus); the ×2 master
        // chain doubles THAT sum — proving the chain processes the sum,
        // not just the direct copy.
        if !crate::fx::rustc_available() {
            return;
        }
        let (reg, dir) = v48_reg("v272master", "v253x2", V253_X2_SRC);
        let (e, n) = v186_engine();
        let base = v186_capture(&e, n);
        assert!(
            base[700].abs() > 0.05,
            "tone must ride the master (got {})",
            base[700]
        );
        v272_gain_master(&e, &reg, 1);
        let doubled = v186_capture(&e, n);
        assert!(
            (doubled[700] - 2.0 * base[700]).abs() < 0.02,
            "master chain must process the master sum: base {} doubled want \
             ~{}, got {}",
            base[700],
            2.0 * base[700],
            doubled[700]
        );
        // Fan-out sum leg: 0 -> {MASTER, 1} (master = 2x0.125 = 0.25 in,
        // ×2 chain out = 0.5 = 4x base).
        e.set_track_route(0, 1 << 1, true);
        let fan = v186_capture(&e, n);
        assert!(
            (fan[700] - 4.0 * base[700]).abs() < 0.03,
            "master chain processes the FAN-OUT sum: 0.25 into ×2 = 0.5 \
             (want ~{}, got {})",
            4.0 * base[700],
            fan[700]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v272_master_excluded_track_absent_from_master() {
        // AC pin (b): a track whose destinations EXCLUDE master does not
        // appear at the master output — even with an active master chain
        // (the chain processes silence; it never fabricates signal). The
        // nowhere route (v254 § 7) is the exclusion law; restoring
        // {MASTER} brings the doubled signal back (discrimination leg).
        if !crate::fx::rustc_available() {
            return;
        }
        let (reg, dir) = v48_reg("v272excl", "v253x2", V253_X2_SRC);
        let (e, n) = v186_engine();
        v272_gain_master(&e, &reg, 1); // the ×2 master chain stays live
        e.set_track_route(0, 0, false); // nowhere: excludes MASTER
        let off = v186_capture(&e, n);
        assert!(
            off[700] == 0.0 && off[900] == 0.0,
            "an excluded (nowhere) track must not appear at the master \
             output (got {} {})",
            off[700],
            off[900]
        );
        e.set_track_route(0, 0, true); // {MASTER} again
        let back = v186_capture(&e, n);
        assert!(
            (back[700] - 0.25).abs() < 0.02,
            "restoring {{MASTER}} must carry the doubled tone (~0.25, got {})",
            back[700]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v272_default_master_chain_bit_exact() {
        // AC pin (c) / § 13.4: the default project (every track -> MASTER,
        // EMPTY master chain) is bit-exact vs pre-v272 — the MIX-RT-1
        // default-route law extended over the master chain: an explicit
        // empty set_master_fx (bumping fx_gen, forcing the RT refresh)
        // must not change one sample. The discrimination leg (a real ×2
        // chain differs) proves the harness actually reads the master
        // table — anti-vacuity, the v186 law.
        let (e, n) = v186_engine();
        let base = v186_capture(&e, n);
        assert!(
            base[700].abs() > 0.05,
            "tone must ride the bus (got {})",
            base[700]
        );
        e.set_master_fx(TrackFx::default());
        let empty = v186_capture(&e, n);
        assert_eq!(
            v186_bits(&base),
            v186_bits(&empty),
            "an EMPTY master chain must be BIT-exact vs the untouched \
             project (§ 13.4)"
        );
        if crate::fx::rustc_available() {
            let (reg, dir) = v48_reg("v272bitex", "v253x2", V253_X2_SRC);
            v272_gain_master(&e, &reg, 1);
            let doubled = v186_capture(&e, n);
            assert!(
                (doubled[700] - 2.0 * base[700]).abs() < 0.02,
                "the ×2 master chain must differ from the empty one (got {})",
                doubled[700]
            );
            assert_ne!(
                v186_bits(&base),
                v186_bits(&doubled),
                "the harness must DISCRIMINATE the master table"
            );
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn v272_export_master_chain_full_only() {
        // § 13.3 export-speakers-agreement: the master chain rides the
        // FULL export (the folded mix = what the speakers get); STEMS stay
        // per-track/clip contributions — the master bus is not part of a
        // stem. Empty master chain: the full export stays BIT-exact
        // (§ 13.4 legacy law).
        if !crate::fx::rustc_available() {
            return;
        }
        let (reg, dir) = v48_reg("v272export", "v253x2", V253_X2_SRC);
        let (e, n) = v186_engine();
        let base_full = e.render_tracks(None, n).expect("export audible");
        let base_stem = e.render_tracks(Some(0), n).expect("stem audible");
        e.set_master_fx(TrackFx::default()); // explicit empty: § 13.4 law
        let empty_full = e.render_tracks(None, n).expect("export audible");
        assert_eq!(
            v186_bits(&base_full),
            v186_bits(&empty_full),
            "empty master chain must leave the full export BIT-exact (§ 13.4)"
        );
        v272_gain_master(&e, &reg, 1);
        let full = e.render_tracks(None, n).expect("export audible");
        assert!(
            (full[n / 2] - 2.0 * base_full[n / 2]).abs() < 0.02,
            "the master chain must process the full export: {} want ~{}",
            full[n / 2],
            2.0 * base_full[n / 2]
        );
        let stem = e.render_tracks(Some(0), n).expect("stem audible");
        assert_eq!(
            v186_bits(&base_stem),
            v186_bits(&stem),
            "stems ignore the master bus (§ 13.3 — per-track contributions)"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v186_rt_fast_path_gate() {
        // R2 source law (unique call-site needles, not comment prose): the
        // generation-gated materialization and the fast-path gate around the
        // topo stage sit INSIDE process_block, and the grow-once table size
        // lives in the routing core.
        let src = include_str!("mod.rs");
        let body = super::w4_tests::extract_fn(src, "fn process_block_core(");
        assert!(
            body.contains("routing::RouteGraph::build(&self.rt_mask"),
            "process_block must materialize the routing graph from the atomics"
        );
        assert_eq!(
            body.matches("if !self.rt_graph.fast {").count(),
            2,
            "BOTH v186/v253 slow-path stages (buffer sizing + the in-loop \
             edge sum) must stay gated by the all-master fast path — \
             removing either gate re-routes every default project through \
             the routing pass"
        );
        assert!(
            body.contains("if self.rt_master[t] {")
                && body.contains("let rt_fold = self.rt_master[t];"),
            "BOTH master folds (scripted play + vst chain path) must ride \
             the per-track master byte — dropping either re-adds bus-only \
             material to the master directly"
        );
        let core = include_str!("routing.rs");
        assert!(
            core.contains("dsts.resize(MAX_ROUTE_EDGES, 0)"),
            "routing tables must grow ONCE to the structural bound (v117 law)"
        );
    }

    #[test]
    fn v186_rt_routing_bound() {
        // R10: the structural bound is the FULL matrix — 128-track fan-out
        // can never be refused (t_7609b30f no-silent-caps law).
        assert_eq!(routing::MAX_ROUTE_EDGES, MAX_LOOPS * MAX_LOOPS);
        assert_eq!(routing::MASTER_DEST, 255);
    }

    #[test]
    fn v186_rt_render_selection_unaffected() {
        // § 9 scope: render_selection lists clips directly — routing must
        // not alter selection renders (the mirror lives in render_tracks).
        let (e, _n) = v186_engine();
        e.set_track_route(0, 1 << 1, false);
        let sel = e.render_selection(&[(0, 0, 0)]).expect("selection renders");
        assert!(sel.1.iter().any(|v| *v > 0.0));
    }

    // ---- v253 (ROUTE-PREFX): routes carry the PRE-effect-chain tap ------
    // docs/MIXER-ROUTING.md § 4 as AMENDED 2026-12-03 (card t_609327c5):
    // a routed edge carries the sender's mono (acc × av, pre chain, pre
    // pan) into the DESTINATION'S CHAIN INPUT. Harness = v186's (tone
    // 0.25 on track 0 at vol 0.5 → tap value 0.125 centre; bus-only path
    // lands it on the master at ~0.125, see v186_rt_mute_cascades). The
    // test chain is a compiled ×2 script (rustc guard, v189 precedent):
    // two ×2 slots in one chain = ×4.

    const V253_X2_SRC: &str = r#"include!("effect_api.rs");

extern "C" fn create(_sr: f64) -> *mut core::ffi::c_void {
    Box::into_raw(Box::new(0usize)) as *mut core::ffi::c_void
}
extern "C" fn destroy(_s: *mut core::ffi::c_void) {
    if !_s.is_null() { drop(unsafe { Box::from_raw(_s as *mut usize) }); }
}
extern "C" fn process(_s: *mut core::ffi::c_void, input: f32, _p: *const f32) -> f32 {
    input * 2.0
}
extern "C" fn process_sc(_s: *mut core::ffi::c_void, input: f32, _p: *const f32, _sc: f32) -> f32 {
    input * 2.0
}

static PARAMS: [EffectParamV1; 1] = [
    EffectParamV1 { label: c"none".as_ptr(), min: 0.0, max: 1.0, default: 0.0 },
];
pub static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI,
    name: c"V253 X2".as_ptr(),
    author: core::ptr::null(),
    description: core::ptr::null(),
    n_params: 1,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
};
pub static DESC2: EffectInfoV2 = EffectInfoV2 {
    abi: SLOOPER_EFFECT_ABI_V2,
    name: c"V253 X2".as_ptr(),
    author: core::ptr::null(),
    description: core::ptr::null(),
    n_params: 1,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
    process_sc,
};
#[no_mangle]
pub extern "C" fn slooper_effect_info() -> *const EffectInfoV1 { &DESC }
#[no_mangle]
pub extern "C" fn slooper_effect_info_v2() -> *const EffectInfoV2 { &DESC2 }
"#;

    /// Publish track `t`'s chain as `n` ×2 script slots (n=2 → ×4).
    fn v253_gain_track(e: &Engine, reg: &crate::fx::Registry, t: usize, n: usize) {
        let desc = reg.desc("v253x2").unwrap().clone();
        let slots: Vec<FxSlot> = (0..n)
            .map(|_| {
                FxSlot::scripted(reg.create_instance("v253x2", 48000.0, &[0.0]).unwrap(), desc.clone())
            })
            .collect();
        e.set_track_fx(t, TrackFx { slots: Arc::new(slots) });
    }

    #[test]
    fn v253_route_prefx_chain_processes_received() {
        // § 4.1 THE feature pin: A -> {B} (master OFF), B chain ×2 — the
        // master must sound A DOUBLED (B's chain processes the received
        // material); with no chain on B the same route sounds A once.
        if !crate::fx::rustc_available() {
            return;
        }
        let (reg, dir) = v48_reg("v253prefx", "v253x2", V253_X2_SRC);
        let (e, n) = v186_engine();
        e.set_track_route(0, 1 << 1, false);
        let once = v186_capture(&e, n);
        v253_gain_track(&e, &reg, 1, 1);
        let twice = v186_capture(&e, n);
        assert!(
            (once[700] - 0.125).abs() < 0.01,
            "unity bus path ~0.125 (got {})",
            once[700]
        );
        assert!(
            (twice[700] - 0.25).abs() < 0.02,
            "destination chain must process the received signal: 2x0.125 \
             want ~0.25, got {}",
            twice[700]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v253_route_prefx_tap_is_pre_source_chain() {
        // THE tap-point discriminator: A (chain ×2) -> {MASTER, B}, B chain
        // ×4. v253 law: master = own×2 (0.25) + chain_B(acc×av, PRE A's
        // chain) = 0.25 + 4×0.125 (0.5) = 0.75. The retired post-FX tap
        // would have delivered A's CHAINED pair: 0.25 + 4×0.25 = 1.25.
        if !crate::fx::rustc_available() {
            return;
        }
        let (reg, dir) = v48_reg("v253tap", "v253x2", V253_X2_SRC);
        let (e, n) = v186_engine();
        v253_gain_track(&e, &reg, 0, 1); // A chain x2
        v253_gain_track(&e, &reg, 1, 2); // B chain x4
        e.set_track_route(0, 1 << 1, true);
        let cap = v186_capture(&e, n);
        assert!(
            (cap[700] - 0.75).abs() < 0.03,
            "pre-chain tap: own(2x0.125) + chainB(4x0.125) = 0.75 \
             (post-FX law would be 1.25); got {}",
            cap[700]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v253_route_prefx_cascade_pre_chain() {
        // § 4.3 forwarding: A(0) -> B(1) -> C(2), B chain ×2, C chain ×4,
        // only C reaches the master. B forwards at the tap (PRE its own
        // chain), so C processes A raw: master = 4×0.125 = 0.5. The old
        // post-FX cascade would have compounded: 8×0.125 = 1.0.
        if !crate::fx::rustc_available() {
            return;
        }
        let (reg, dir) = v48_reg("v253casc", "v253x2", V253_X2_SRC);
        let (e, n) = v186_engine();
        v253_gain_track(&e, &reg, 1, 1); // B x2
        v253_gain_track(&e, &reg, 2, 2); // C x4
        e.set_track_route(0, 1 << 1, false);
        e.set_track_route(1, 1 << 2, false);
        e.set_track_route(2, 0, true);
        let cap = v186_capture(&e, n);
        assert!(
            (cap[700] - 0.5).abs() < 0.02,
            "pre-chain cascade: C receives A RAW (4x0.125 = 0.5; \
             post-FX cascade would be 1.0); got {}",
            cap[700]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v253_route_prefx_sender_pan_baked_dest_pan_rides() {
        // § 4.2 (amended): the tap is mono PRE-pan — the sender's pan
        // NEVER rides the edge (bit-identical sweeps), while the
        // destination's own pan shapes the summed output.
        let (e, n) = v186_engine();
        e.set_track_route(0, 1 << 1, false); // A -> B, master OFF
        e.set_loop_pan(0, 0.6);
        e.set_loop_pan(1, -0.4);
        let base = v186_capture(&e, n);
        assert!(base[700].abs() > 0.05, "route must be audible");
        // Sweep the SENDER's pan: the tap sits upstream of it, so the
        // master must not notice — bit-for-bit.
        e.set_loop_pan(0, -0.3);
        let swept = v186_capture(&e, n);
        assert_eq!(
            v186_bits(&base),
            v186_bits(&swept),
            "the sender's pan must never ride a v253 edge (§ 4.2)"
        );
        // Sweep the DESTINATION's pan: it shapes everything it folds.
        e.set_loop_pan(1, 0.9);
        let dest = v186_capture(&e, n);
        assert_ne!(v186_bits(&base), v186_bits(&dest), "destination pan rides the sum");
    }

    #[test]
    fn v253_route_own_contribution_stays_bit_exact() {
        // Card AC: "with A also routed to master, A's OWN contribution
        // stays the current math." A -> {MASTER}+{B}; MUTE B (cascade drops
        // the received path entirely): the master must be bit-identical to
        // the untouched all-master capture — from block 1 on. (Block 0 is
        // EXCLUDED by law, not by convenience: a fresh Proc seeds
        // amp_env=[1.0;] and v32 R7's release ramp holds the just-muted
        // receiver audible for exactly one block — a pre-existing fade the
        // sibling v186 pins document; the steady state must be exact.)
        let (e, n) = v186_engine();
        let base = v186_capture(&e, n);
        assert!(base[700].abs() > 0.05);
        e.set_track_route(0, 1 << 1, true); // master ON + bus
        e.set_track_on(1, false); // B muted: cascade = zero contribution
        let cap = v186_capture(&e, n);
        assert_eq!(
            v186_bits(&base[512..]),
            v186_bits(&cap[512..]),
            "own master contribution must survive a {{MASTER}}+bus edit \
             bit-for-bit in steady state (§ 4.1 decomposition)"
        );
    }

    #[test]
    fn v253_mix_list_pulls_receive_only_bus() {
        // build_mix_lists § 4.1 leg: a node with an incoming edge joins
        // the mix list with NO own material/chain (the retired topo stage
        // folded it without ever running; v253 delivery needs its chain
        // to run). Negative: not audible -> excluded; sender-only -> not
        // included (its edge fires from the sum loop, no mix slot needed).
        let audible = [true; MAX_LOOPS];
        let no = [false; MAX_LOOPS];
        let midi_live = [false; MAX_LOOPS];
        let chain = [false; MAX_LOOPS];
        let mut recv = [false; MAX_LOOPS];
        let mut mask = [0u128; MAX_LOOPS];
        mask[7] = 1 << 42; // 7 sends, 42 receives
        let mut master = [true; MAX_LOOPS];
        master[7] = false;
        let mut dsts = Vec::new();
        let g = routing::RouteGraph::build(&mask, &master, &mut dsts);
        assert_eq!(g.n_topo, 2);
        let mut off_hit = false;
        for (t, r) in recv.iter_mut().enumerate() {
            if g.has_in[t] {
                *r = true;
                assert_eq!(t, 42);
                off_hit = true;
            }
        }
        assert!(off_hit);
        let l = build_mix_lists(0, false, &midi_live, &audible, &no, &chain, &recv);
        assert_eq!(l.n_mix, 1, "the receive-only bus reaches the mix loop");
        assert_eq!(l.mix[0], 42);
        assert_eq!(l.n_acc, 0, "receiving is not material");
        let mut muted = [true; MAX_LOOPS];
        muted[42] = false;
        let l = build_mix_lists(0, false, &midi_live, &muted, &no, &chain, &recv);
        assert_eq!(l.n_mix, 0, "audibility gate still applies to receivers");
        // v253 graph core: SENDER walk list, topo-ordered.
        assert_eq!(g.n_senders, 1);
        assert_eq!(g.senders[0], 7, "the sender is listed, the receiver is not");
    }

    // ---- v189 (MIX-SC-1): per-consumer (per-slot) sidechain feeds -------
    // Same RT harness as v117/v186 (V48 Duck keys off `sc` with
    // out = in * (1 - 0.9 * |sc|); a 50-track band of 0.01 material keys a
    // factor 0.55 duck, a 67-track band of 0.02 saturates to 0.1). Slots
    // carry their OWN source mask; the track-level row must then contribute
    // NOTHING to the slot (docs/SIDECHAIN.md § per-consumer).
    // Rig style = v117: ONE small shared asset table (asset id != track
    // id) and clicks at sample-exact positions deep in their block.

    /// v189 rig: private registry with the V48 Duck compiled, plus the
    /// temp dir (caller removes it).
    fn v189_rig(tag: &str) -> Option<(crate::fx::Registry, std::path::PathBuf)> {
        if !crate::fx::rustc_available() {
            return None;
        }
        Some(v48_reg(tag, "v48sc", V48_SC_SRC))
    }

    /// v189: publish track `t`'s chain as ONE duck slot keyed by `sc_srcs`.
    fn v189_duck_track(e: &Engine, reg: &crate::fx::Registry, t: usize, sc_srcs: u128) {
        let desc = reg.desc("v48sc").unwrap().clone();
        let inst = reg.create_instance("v48sc", 48000.0, &[0.0]).unwrap();
        e.set_track_fx(
            t,
            TrackFx {
                slots: Arc::new(vec![
                    FxSlot::scripted(inst, desc).with_sc_srcs(sc_srcs)
                ]),
            },
        );
    }

    /// v189: 50-track band 10..60 (slot feed, asset 0.01) + 67-track band
    /// 60..127 (track-level feed, asset 0.02 — saturates). Both inside the
    /// u128 / MAX_LOOPS domain (0..=127).
    const V189_B1: std::ops::Range<usize> = 10..60;
    const V189_B2: std::ops::Range<usize> = 60..127;

    fn v189_const(v: f32, n: usize) -> Arc<[f32]> {
        Arc::from(vec![v; n])
    }

    #[test]
    fn v207_stock_compressor_slot_keys_duck_only_chosen_source() {
        // MIX-SC-3 acceptance: a STOCK compressor slot, told to listen to
        // one source track, ducks ONLY while that source carries material
        // — through the real render path with the real bundled script
        // (not a probe script). ext sc = the detector follows the slot row.
        if !crate::fx::rustc_available() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("slooper-v207sc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut reg = crate::fx::Registry::open(dir.clone());
        reg.rescan();
        // [thr, ratio, att, rel, knee, makeup, mix, ext sc]
        let duck_params = [-24.0f32, 12.0, 0.5, 10.0, 0.0, 1.0, 1.0, 1.0];
        let deaf_params = [-24.0f32, 12.0, 0.5, 10.0, 0.0, 1.0, 1.0, 0.0];
        let n = 8192usize;
        let mut gate = vec![0.0f32; n];
        gate[2048..6144].fill(0.3); // the key plays the middle half
        let assets: Vec<Arc<[f32]>> = vec![
            v189_const(0.0, n),
            v189_const(0.01, n), // the target (a quiet constant)
            Arc::from(gate),
        ];
        let run_leg = |ext: &[f32; 8]| -> Vec<f32> {
            let mut arr = Arrangement::new();
            arr.insert(0, 0, Clip::new(1, 0)); // target track
            arr.insert(1, 0, Clip::new(2, 0)); // source track (audio OFF)
            let e = Engine::new();
            e.set_sample_rate(48000);
            e.set_project(Arc::new(assets.clone()), Arc::new(arr), n as u64);
            e.set_track_on(1, false); // v95: audio off, KEY stays
            let desc = reg.desc("compressor").unwrap().clone();
            let inst = reg.create_instance("compressor", 48000.0, ext).unwrap();
            e.set_track_fx(
                0,
                TrackFx {
                    slots: Arc::new(vec![FxSlot::scripted(inst, desc).with_sc_srcs(1 << 1)]),
                },
            );
            e.set_transport(true);
            v117_run_blocks(&mut v117_proc(&e), n, 512)
        };
        let got = run_leg(&duck_params);
        // Baseline: the quiet constant passes the -24 dB threshold clean.
        assert!(
            (got[500] - 0.01).abs() < 0.001,
            "baseline out[500] = {} want 0.01",
            got[500]
        );
        // Ducked: key material reaches the slot row one block late.
        let mut ducked = 0.0f32;
        for &y in &got[3200..5900] {
            ducked = ducked.max(y.abs());
        }
        assert!(
            ducked < 0.005,
            "peak during the chosen source = {ducked} want < 0.005 (GR ~15 dB => ~0.002)"
        );
        // Recovered: the source stopped -> release (10 ms) is far over.
        assert!(
            (got[7500] - 0.01).abs() < 0.0015,
            "out[7500] = {} want 0.01 (recovered)",
            got[7500]
        );
        // Negative control: the SAME feed, ext sc = 0 — the pre-v207
        // detector never hears the slot row -> no duck at any point.
        let deaf = run_leg(&deaf_params);
        assert!(
            (deaf[4000] - 0.01).abs() < 0.0015,
            "amt=0 must be deaf to the per-instance row: out[4000] = {}",
            deaf[4000]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v1214_host_key_duck_follows_live_and_export_slot_rows() {
        // Use the actual script loader and both live chain entry points.
        // The simple v1 doubler is memoryless, so every sample (not just a
        // steady-state window) can be compared across the SC block delay.
        let (v1, _) = V253_X2_SRC.rsplit_once("#[no_mangle]\npub extern \"C\" fn slooper_effect_info_v2").unwrap();
        let (reg, dir) = v48_reg("v1214key", "v1214x2", v1);
        const BLOCK: usize = 128;
        const START: usize = BLOCK * 4;
        const END: usize = BLOCK * 24;
        const LEN: usize = BLOCK * 300;
        let render = |amount: f32, own: u128, shared: u128, mixed: bool, stem: &str| {
            let e = Arc::new(Engine::new());
            e.set_sample_rate(48000);
            let mut a = Arrangement::new();
            a.insert(0, 0, Clip::new(0, 0));
            a.insert(1, 0, Clip::new(1, START as u64));
            // Source 2 has no clip. An exclusive pick must NEVER fall back
            // to the track row even when that row carries a full key.
            e.set_project(Arc::new(vec![v189_const(0.125, LEN), v189_const(-1.0, END - START)]), Arc::new(a), LEN as u64);
            e.set_track_on(1, false);
            e.set_sc_send(0, shared);
            let vals: Vec<f32> = reg.desc(stem).unwrap().params.iter().map(|p| match p.label.as_str() {
                "ext sc" | "duck" => 1.0,
                _ => p.default,
            }).collect();
            let inst = reg.create_instance(stem, 48000.0, &vals).unwrap();
            let _ = inst.set_sc_duck_amount(amount);
            let s = FxSlot::scripted(inst, reg.desc(stem).unwrap().clone()).with_sc_srcs(own);
            let mut slots = vec![s];
            if mixed {
                // Identity probe selects the plugin-bearing block path.
                slots.push(FxSlot::vst(Arc::new(super::w12g_tests::V261Probe::default())));
            }
            e.set_track_fx(0, TrackFx { slots: Arc::new(slots) });
            let bounce = e.render_project().unwrap();
            e.set_transport(true);
            let play = v117_run_blocks(&mut v117_proc(&e), LEN, BLOCK);
            (play, bounce)
        };
        let (play, bounce) = render(1.0, 0, 1 << 1, false, "v1214x2");
        assert_eq!(play.len(), LEN);
        assert_eq!(bounce.len(), LEN);
        assert!((bounce[START - 1] - 0.25).abs() < 1e-6, "unkeyed wet output");
        assert!((bounce[START + 239] - (0.125 + 0.125 / std::f32::consts::E)).abs() < 1e-5, "5 ms attack");
        assert!((bounce[END + 6719] - (0.25 - 0.125 / std::f32::consts::E)).abs() < 1e-5, "140 ms release");
        assert!((bounce[END - 1] - 0.125).abs() < 1e-5, "full key reaches dry");
        assert!((bounce[LEN - 1] - 0.25).abs() < 0.001, "recovers when key stops");
        for (i, (&live, &offline)) in play[BLOCK..].iter().zip(&bounce).enumerate() {
            assert!((live - offline).abs() < 1e-6, "live/export differ at sample {i}: {live} vs {offline}");
        }
        let (mixed_play, mixed_bounce) = render(1.0, 1 << 1, 1 << 2, true, "v1214x2");
        assert_eq!(mixed_play, play, "mixed chain uses its own (not the track) row");
        assert_eq!(mixed_bounce, bounce, "export also uses the slot's own row");
        let (_, half) = render(0.5, 0, 1 << 1, false, "v1214x2");
        assert!((half[END - 1] - 0.1875).abs() < 1e-5, "half amount blends halfway to dry");
        let (off_play, off_bounce) = render(0.0, 0, 1 << 1, false, "v1214x2");
        let (unrouted_play, unrouted_bounce) = render(0.0, 0, 0, false, "v1214x2");
        let (silent_play, silent_bounce) = render(1.0, 1 << 2, 1 << 1, false, "v1214x2");
        let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(&off_play), bits(&unrouted_play));
        assert_eq!(bits(&off_bounce), bits(&unrouted_bounce));
        assert_eq!(bits(&silent_play), bits(&off_play), "exclusive silent key never falls back");
        assert_eq!(bits(&silent_bounce), bits(&off_bounce));

        // Delay and vocoder have stereo key paths, but not the exact-v2
        // flag. An injected host amount must be inaudible for both.
        assert!(!reg.has_native_key("overdrive"), "stock stereo compatibility hook ignores key");
        for stem in ["compressor", "limiter", "multiband", "vfilter", "delay", "vocoder", "sidechain_comp"] {
            assert!(reg.has_native_key(stem), "{stem} must keep its native key");
        }
        for stem in ["compressor", "delay", "vocoder"] {
            let (on, on_bounce) = render(1.0, 0, 1 << 1, false, stem);
            let (off, off_bounce) = render(0.0, 0, 1 << 1, false, stem);
            assert!(off[START..END].iter().any(|x| (x - 0.125).abs() > 1e-4), "{stem}: audible non-dry control");
            assert_eq!(bits(&on), bits(&off), "{stem}: no host duck in live");
            assert_eq!(bits(&on_bounce), bits(&off_bounce), "{stem}: no host duck in export");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn v189_slot_api_set_get_clears_self() {
        let e = Engine::new();
        // No chain installed -> refusal, no panic; getters read 0/false.
        assert!(!e.set_sc_slot_src(3, 0, 1 << 5), "no chain = no edit");
        assert_eq!(e.sc_slot_src(3, 0), 0);
        assert!(!e.sc_has_incoming(3));
        let Some((reg, dir)) = v189_rig("v189api") else { return };
        let mut m = 0u128;
        for s in 5..105 {
            m |= 1u128 << s;
        }
        m |= 1u128 << 127; // full domain: the last track IS addressable
        // Out-of-range SLOT on an installed-but-empty chain -> refusal.
        v189_duck_track(&e, &reg, 3, 0);
        assert!(!e.set_sc_slot_src(3, 9, m), "no such slot");
        // The self bit is cleared on the way in (set_sc_send law).
        assert!(e.set_sc_slot_src(3, 0, m | (1 << 3)));
        assert_eq!(e.sc_slot_src(3, 0), m, "self bit cleared, domain intact");
        // Published union drives the v95 render gate (sc_src_mask) and
        // sc_has_incoming; an empty-chain republish DROPS the union.
        assert!(e.sc_src_mask() & m == m, "slot union extends sc_src_mask");
        assert!(e.sc_has_incoming(3));
        v189_duck_track(&e, &reg, 3, 0); // 0 mask rides the republish
        assert_eq!(e.sc_src_mask() & m, 0, "union follows the published rows");
        assert!(!e.sc_has_incoming(3));
        // Track-level sends feed sc_has_incoming independently of slots.
        e.set_sc_send(7, 1 << 9);
        assert!(e.sc_has_incoming(7));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v189_slot_feed_is_exclusive_of_track_mask() {
        let Some((reg, dir)) = v189_rig("v189excl") else { return };
        let n = 1536usize;
        let mut arr = Arrangement::new();
        arr.insert(1, 0, Clip::new(3, 1200)); // the ducked click
        for s in V189_B1 {
            arr.insert(s, 0, Clip::new(1, 0)); // 0.01 material
        }
        for s in V189_B2 {
            arr.insert(s, 0, Clip::new(2, 0)); // 0.02 material (saturating)
        }
        let e = Engine::new();
        e.set_sample_rate(48000);
        e.set_project(
            Arc::new(vec![
                v189_const(0.0, n),
                v189_const(0.01, n),
                v189_const(0.02, n),
                v48_click(64),
            ]),
            Arc::new(arr),
            n as u64,
        );
        for s in V189_B1.chain(V189_B2.clone()) {
            e.set_track_on(s, false); // v95: audio off, KEY stays
        }
        let mut m1 = 0u128;
        for s in V189_B1 {
            m1 |= 1u128 << s;
        }
        let mut m2 = 0u128;
        for s in V189_B2 {
            m2 |= 1u128 << s;
        }
        e.set_track_route(1, 0, true);
        v189_duck_track(&e, &reg, 1, m1); // slot listens to B1 ONLY
        e.set_sc_send(1, m2); // track row listens to B2 (1.0 -> 0.1)
        e.set_transport(true);
        let got = v117_run_blocks(&mut v117_proc(&e), n, 512);
        // Exclusive law: ONLY the 50-source slot band keys -> 1 - 0.9*0.5
        // = 0.55. A track-row FALLBACK would land on ~0.1 (B2 saturates);
        // an ADDITIVE sum also lands on ~0.1 (0.5+1.0 saturates); an
        // ignored slot gives 1.0. 0.55 is only the per-consumer feed.
        assert!(
            (got[1200] - 0.55).abs() < 0.02,
            "out[1200] = {} want 0.55 (slot band keys ALONE); \
             ~0.1 = track row added/fell back (THE BUG); 1.0 = slot un-keyed",
            got[1200]
        );
        // Bit-exact DEFAULT law: clearing the slot mask hands the slot the
        // untouched track-level row -> the B2 duck exactly as pre-v189.
        assert!(e.set_sc_slot_src(1, 0, 0));
        let got = v117_run_blocks(&mut v117_proc(&e), n, 512);
        assert!(
            (got[1200] - 0.1).abs() < 0.02,
            "empty slot mask = legacy feed: out[1200] = {} want ~0.1",
            got[1200]
        );
        // Per-pair v97 receive level scales a slot edge like a track edge:
        // halving every B1 sender's receive level halves the key.
        assert!(e.set_sc_slot_src(1, 0, m1));
        for s in V189_B1 {
            e.set_sc_recv_gain(1, s, 0.5);
        }
        let got = v117_run_blocks(&mut v117_proc(&e), n, 512);
        assert!(
            (got[1200] - 0.775).abs() < 0.02,
            "v97 receive level on slot edges: out[1200] = {} want ~0.775",
            got[1200]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v189_slot_muted_or_silent_sources_still_key() {
        let Some((reg, dir)) = v189_rig("v189tap") else { return };
        let n = 1536usize;
        let mut arr = Arrangement::new();
        arr.insert(1, 0, Clip::new(1, 1200)); // click (shared asset 1)
        for s in V189_B1 {
            arr.insert(s, 0, Clip::new(0, 0)); // 0.01 material (asset 0)
        }
        let e = Engine::new();
        e.set_sample_rate(48000);
        e.set_project(
            Arc::new(vec![v189_const(0.01, n), v48_click(64)]),
            Arc::new(arr),
            n as u64,
        );
        let mut m1 = 0u128;
        for s in V189_B1 {
            m1 |= 1u128 << s;
        }
        v189_duck_track(&e, &reg, 1, m1);
        e.set_transport(true);
        // v95 tap law PER CONSUMER: muted sources still key their slot.
        for s in V189_B1 {
            e.set_track_on(s, false);
        }
        let got = v117_run_blocks(&mut v117_proc(&e), n, 512);
        assert!(
            (got[1200] - 0.55).abs() < 0.02,
            "muted slot sources must still key: {} want 0.55",
            got[1200]
        );
        // Unmute but set volume to ZERO: the tap is volume-independent.
        for s in V189_B1 {
            e.set_track_on(s, true);
            e.set_loop_vol(s, 0.0);
        }
        let got = v117_run_blocks(&mut v117_proc(&e), n, 512);
        assert!(
            (got[1200] - 0.55).abs() < 0.02,
            "zero-VOLUME slot sources must still key: {} want 0.55",
            got[1200]
        );
        // v260 (SC-LISTEN): the per-pair LISTEN level IS the kill switch
        // (the v99 per-sender send gain is retired with the sender model).
        for s in V189_B1 {
            e.set_sc_recv_gain(1, s, 0.0);
        }
        let got = v117_run_blocks(&mut v117_proc(&e), n, 512);
        assert!(
            (got[1200] - 1.0).abs() < 0.02,
            "receive level 0 kills the key (v97 law, listener side): {} want 1.0",
            got[1200]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v260 (SC-LISTEN) RETARGET of `v189_slot_and_track_rows_share_the_
    /// sender_fold` (card t_4f016777): with the per-sender fold retired
    /// (docs/SIDECHAIN.md § LISTEN-ONLY model), BOTH consumer rows share
    /// the RAW v95 tap — unity tap 0.5 keys each row to 0.55 (sum 1.10) —
    /// and each row is now silenced INDEPENDENTLY by its own per-pair
    /// (v97) listen level, not by a shared sender knob.
    #[test]
    fn v260_sc_slot_and_track_rows_share_the_tap() {
        let Some((reg, dir)) = v189_rig("v260tap2") else { return };
        let n = 1536usize;
        let mut arr = Arrangement::new();
        // One shared click asset serves BOTH consumers (v117 pattern).
        arr.insert(1, 0, Clip::new(1, 1200)); // slot consumer
        arr.insert(2, 0, Clip::new(1, 1200)); // track-row consumer
        for s in V189_B1 {
            arr.insert(s, 0, Clip::new(0, 0));
        }
        let e = Engine::new();
        e.set_sample_rate(48000);
        e.set_project(
            Arc::new(vec![v189_const(0.01, n), v48_click(64)]),
            Arc::new(arr),
            n as u64,
        );
        for s in V189_B1 {
            e.set_track_on(s, false);
        }
        let mut m1 = 0u128;
        for s in V189_B1 {
            m1 |= 1u128 << s;
        }
        v189_duck_track(&e, &reg, 1, m1); // slot row keys from B1
        v189_duck_track(&e, &reg, 2, 0); // track row keys from B1 (legacy)
        e.set_sc_send(2, m1);
        e.set_transport(true);
        // Unity tap with NO sender fold: each consumer sees sc = 0.5 ->
        // factor 0.55 each -> sum 1.10.
        let got = v117_run_blocks(&mut v117_proc(&e), n, 512);
        assert!(
            (got[1200] - 1.10).abs() < 0.03,
            "shared raw tap: {} want 1.10 (0.55 + 0.55)",
            got[1200]
        );
        // The SLOT consumer's listen levels silence it alone: the track
        // row keeps keying at 0.55 while its own bus rides open.
        for s in V189_B1 {
            e.set_sc_recv_gain(1, s, 0.0);
        }
        let got = v117_run_blocks(&mut v117_proc(&e), n, 512);
        assert!(
            (got[1200] - 1.55).abs() < 0.03,
            "per-pair listen level silences ONE row only: {} want 1.55",
            got[1200]
        );
        // ...and the track-row consumer's own levels silence the other:
        // both listeners closed -> unducked sum.
        for s in V189_B1 {
            e.set_sc_recv_gain(2, s, 0.0);
        }
        let got = v117_run_blocks(&mut v117_proc(&e), n, 512);
        assert!(
            (got[1200] - 2.0).abs() < 0.02,
            "closing both listeners opens both rows: {} want 2.0",
            got[1200]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v189_slot_edges_grow_past_initial_table() {
        // Dense mirror of v117_live_edge_table_dense_matrix_no_loss with
        // EVERY edge on a per-slot table: 127 targets x 126 senders =
        // 16002 slot edges (15x past the initial 1024-entry grow step).
        let Some((reg, dir)) = v189_rig("v189dense") else { return };
        let n = 1536usize;
        let mut arr = Arrangement::new();
        arr.insert(0, 0, Clip::new(2, 1100)); // control click (never keyed)
        for t in 1..128usize {
            arr.insert(t, 0, Clip::new(0, 0)); // material (audible 0.01)
            arr.insert(t, 1, Clip::new(1, 1000)); // click being ducked
        }
        let e = Engine::new();
        e.set_sample_rate(48000);
        e.set_project(
            Arc::new(vec![v189_const(0.01, n), v48_click(64), v48_click(64)]),
            Arc::new(arr),
            n as u64,
        );
        for t in 0..128usize {
            let m = if t == 0 { 0u128 } else { !1u128 & !(1u128 << t) };
            v189_duck_track(&e, &reg, t, m);
        }
        e.set_transport(true);
        let out = v117_run_blocks(&mut v117_proc(&e), n, 512);
        // Every target saturates (126 x 0.01 = 1.26 -> key 1.0): each
        // contributes click 1.0 + material 0.01 at factor 0.1.
        let want = 127.0f32 * 1.01 * 0.1;
        assert!(
            (out[1000] - want).abs() < 0.05,
            "out[1000] = {} want {want}; short = truncated slot edges (THE BUG)",
            out[1000]
        );
        let want2 = 1.0f32 + 127.0 * 0.01 * 0.1;
        assert!(
            (out[1100] - want2).abs() < 0.05,
            "out[1100] = {} want {want2}",
            out[1100]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v189_slot_edge_table_has_no_truncation_guard() {
        let src = include_str!("mod.rs").replace("\r\n", "\n");
        let body = super::w4_tests::extract_fn(&src, "fn process_block_core(");
        // The slot taps must be consumed inside the extracted body
        // (full-body sanity anchor, v117 pattern).
        assert!(
            body.contains("sc_sr_build[sc_sr_e_tgt[k] as usize]"),
            "body truncated"
        );
        // Polarity A: an append-refusing guard for the slot tables may
        // NEVER come back (the v117 law). concat! keeps this pin's own
        // source from satisfying its scan.
        let forbidden = concat!("n_sr <", " sc_sr_e_src.len()");
        assert!(
            !body.contains(forbidden),
            "process_block re-grew a silent slot-edge cap: `{forbidden}`"
        );
        // Polarity B: the doubling resize is REALLY there (the call
        // itself, not a comment): a comment-only mention passes vacuously.
        assert!(
            body.contains(concat!(") * 2).max(", "1024)")),
            "process_block must grow the slot edge table by doubling"
        );
    }

    #[test]
    fn v189_slot_feed_has_one_block_lag() {
        let Some((reg, dir)) = v189_rig("v189lag") else { return };
        let n = 1536usize;
        let mut arr = Arrangement::new();
        // Clicks deep INSIDE their blocks: 60 in block 0 (0..511), 600 in
        // block 1 (512..1023) — shared click asset 1.
        arr.insert(1, 0, Clip::new(1, 60));
        arr.insert(1, 1, Clip::new(1, 600));
        for s in V189_B1 {
            arr.insert(s, 0, Clip::new(0, 0));
        }
        let e = Engine::new();
        e.set_sample_rate(48000);
        e.set_project(
            Arc::new(vec![v189_const(0.01, n), v48_click(64)]),
            Arc::new(arr),
            n as u64,
        );
        let mut m1 = 0u128;
        for s in V189_B1 {
            m1 |= 1u128 << s;
            e.set_track_on(s, false); // key only, no audio
        }
        v189_duck_track(&e, &reg, 1, m1);
        e.set_transport(true);
        let out = v117_run_blocks(&mut v117_proc(&e), n, 512);
        // The apply/build swap gives slot rows the SAME one-block lag the
        // track rows have: block 0's click is not keyed yet; block 1's
        // click rides the row built from block 0's taps. Measurement note:
        // the v32 R7 release ramp means the MUTED source material still
        // fades out THROUGH block 0 — a single-sample read would measure
        // click + fade floor. The click is an impulse (asset d[0] only),
        // so sample+1 is the pure local floor: the difference isolates the
        // click's own factor on both sides of the block boundary.
        let f0 = out[60] - out[61];
        let f1 = out[600] - out[601];
        assert!(
            (f0 - 1.0).abs() < 0.01,
            "first block must not see the slot feed yet: factor {} want 1.0",
            f0
        );
        assert!(
            (f1 - 0.55).abs() < 0.02,
            "second block must carry the built row: factor {} want 0.55",
            f1
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v189_routing_change_leaves_slot_feed_bitexact() {
        // § 9 decoupling, audible direction: a dense fan of mixer-route
        // writes (the v186 setter the MIX-RT-1 card owns) must leave the
        // per-slot SC feed — and the rendered mix — BIT-IDENTICAL.
        let Some((reg, dir)) = v189_rig("v189disc") else { return };
        let n = 1536usize;
        let mut arr = Arrangement::new();
        arr.insert(1, 0, Clip::new(1, 1200)); // click (shared asset 1)
        for s in V189_B1 {
            arr.insert(s, 0, Clip::new(0, 0)); // 0.01 material (asset 0)
        }
        let e = Engine::new();
        e.set_sample_rate(48000);
        e.set_project(
            Arc::new(vec![v189_const(0.01, n), v48_click(64)]),
            Arc::new(arr),
            n as u64,
        );
        for s in V189_B1 {
            e.set_track_on(s, false); // sources: key only, no audio
        }
        let mut m1 = 0u128;
        for s in V189_B1 {
            m1 |= 1u128 << s;
        }
        v189_duck_track(&e, &reg, 1, m1);
        e.set_transport(true);
        let base = v117_run_blocks(&mut v117_proc(&e), n, 512);
        assert!(
            (base[1200] - 0.55).abs() < 0.02,
            "rig must duck first: {}",
            base[1200]
        );
        // The route matrix, RETARGETED by v253 (§ 4.1/§ 9): sweep = keys ->
        // 60 (master OFF), 60 -> master, consumer 1 bus-only -> 61, 61 ->
        // master (the v186 "nowhere = master" law forces that edge anyway:
        // `set_route(i, 0, false)` normalizes to master). Under the OLD
        // post-FX tap this mix was bit-identical to the base (61 merely
        // re-folded 1's ducked pair). Under the v253 pre-chain tap 61 now
        // carries 1's RAW signal — so the pin's decomposition proof moves
        // to the new law: with 1's own master edge ADDED, the master must
        // be per-sample bit-exactly `own (the base duck — proving the § 9
        // SC feed survived route churn) + bus (the raw copy)` — in steady
        // state (block 0 excluded: the fresh-Proc amp_env seed plays the
        // muted keys once via v32 R7's hold, with different summation
        // associativity, in BOTH captures — a pre-existing law window).
        for s in V189_B1 {
            e.set_track_route(s, 1 << 60, false);
        }
        e.set_track_route(60, 0, true);
        e.set_track_route(1, 1 << 61, false);
        e.set_track_route(61, 0, true);
        let routed = v117_run_blocks(&mut v117_proc(&e), n, 512);
        e.set_track_route(1, 1 << 61, true); // own master edge ADDED
        let both = v117_run_blocks(&mut v117_proc(&e), n, 512);
        for k in 512..n {
            assert_eq!(
                v186_bits(&[both[k]])[0],
                v186_bits(&[base[k] + routed[k]])[0],
                "v253 § 4.1 decomposition at {k}: master must be exactly \
                 the own ducked fold + the raw bus fold — any deviation \
                 means route churn moved the per-slot SC feed (THE BUG) \
                 or the edge fired twice"
            );
        }
        assert!(
            (base[1200] - 0.55).abs() < 0.02 && routed[1200] > 0.9,
            "law shape: base ducked ({}) vs raw bus copy ({})",
            base[1200],
            routed[1200]
        );
        for t in 0..MAX_LOOPS {
            e.set_track_route(t, 0, true);
        }
        let back = v117_run_blocks(&mut v117_proc(&e), n, 512);
        assert_eq!(v186_bits(&base), v186_bits(&back));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v189_sc_slot_edit_leaves_routing_bitexact() {
        // § 9 decoupling, table direction (the v186_rt_sc_independence
        // mirror): slot-source writes never touch a routing atomic.
        let e = Engine::new();
        e.set_track_route(9, (1 << 20) | (1 << 21), false);
        e.set_track_route(30, 1 << 40, true);
        let routes: Vec<u128> = (0..MAX_LOOPS).map(|t| e.track_route(t)).collect();
        let masters: Vec<bool> = (0..MAX_LOOPS).map(|t| e.track_route_master(t)).collect();
        let all_master = e.routes_all_master();
        let mut m = 0u128;
        for s in 5..105 {
            m |= 1u128 << s;
        }
        for t in 0..MAX_LOOPS {
            let _ = e.set_sc_slot_src(t, 0, m); // most refuse (no chain)
        }
        assert_eq!((0..MAX_LOOPS).map(|t| e.track_route(t)).collect::<Vec<_>>(), routes);
        assert_eq!(
            (0..MAX_LOOPS).map(|t| e.track_route_master(t)).collect::<Vec<_>>(),
            masters
        );
        assert_eq!(e.routes_all_master(), all_master);
    }

    #[test]
    fn v189_route_write_leaves_slot_state_bitexact() {
        // v186_rt_sc_independence, per-consumer roster: a dense burst of
        // route writes never moves a published slot mask, the union
        // behind sc_src_mask, or sc_has_incoming.
        let Some((reg, dir)) = v189_rig("v189disc2") else { return };
        let e = Engine::new();
        e.set_sample_rate(48000);
        let mut sm = 0u128;
        for s in [12usize, 40, 77, 127] {
            sm |= 1u128 << s;
        }
        v189_duck_track(&e, &reg, 4, sm);
        v189_duck_track(&e, &reg, 40, 1 << 12);
        e.set_sc_recv_gain(4, 12, 0.25);
        let masks: Vec<u128> = (0..MAX_LOOPS).map(|t| e.sc_slot_src(t, 0)).collect();
        let union = e.sc_src_mask();
        let inco: Vec<bool> = (0..MAX_LOOPS).map(|t| e.sc_has_incoming(t)).collect();
        for t in 0..MAX_LOOPS {
            e.set_track_route(t, (1u128 << ((t + 1) % MAX_LOOPS)) | (1u128 << ((t + 7) % MAX_LOOPS)), t % 3 != 0);
        }
        assert_eq!(
            (0..MAX_LOOPS).map(|t| e.sc_slot_src(t, 0)).collect::<Vec<_>>(),
            masks
        );
        assert_eq!(e.sc_src_mask(), union);
        assert_eq!((0..MAX_LOOPS).map(|t| e.sc_has_incoming(t)).collect::<Vec<_>>(), inco);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v189_slot_export_mirror_mutes_and_volumes() {
        // export-speakers-agreement for per-consumer rows: the tap hold
        // covers SLOT sources with the same mute/volume independence.
        let Some((reg, dir)) = v189_rig("v189expo") else { return };
        let n = 1536usize;
        let mut arr = Arrangement::new();
        // Shared table: asset 0 = 0.01 material, asset 1 = click (both
        // the consumer and the never-keyed control play it). Track 7 is
        // OUTSIDE every band, so nothing else ever touches it.
        arr.insert(1, 0, Clip::new(1, 1200)); // slot consumer
        arr.insert(7, 0, Clip::new(1, 1300)); // control (never keyed)
        for s in V189_B1 {
            arr.insert(s, 0, Clip::new(0, 0)); // audible sources
        }
        let e = Engine::new();
        e.set_sample_rate(48000);
        e.set_project(
            Arc::new(vec![v189_const(0.01, n), v48_click(64)]),
            Arc::new(arr),
            n as u64,
        );
        let mut m1 = 0u128;
        for s in V189_B1 {
            m1 |= 1u128 << s;
        }
        v189_duck_track(&e, &reg, 1, m1);
        // Sources AUDIBLE: the slot row ducks ONLY the consumer's audio
        // (click 1.0 -> 0.55) — the 50 un-ducked source constants add 0.5.
        let base = e.render_tracks(None, n).expect("export");
        assert!(
            (base[1200] - 1.05).abs() < 0.03,
            "export duck of a slot consumer: {} want 1.05 (0.55 + 0.5);              1.5 = export never keyed the slot row (THE BUG)",
            base[1200]
        );
        assert!(
            (base[1300] - 1.5).abs() < 0.03,
            "un-keyed control click in export: {} want 1.5 (click + the \
             same 0.5 audible source constants add at every sample)",
            base[1300]
        );
        // v99 per-sender VOLUME 0 removes the source AUDIO but not the
        // key — the consumer stays ducked.
        for s in V189_B1 {
            e.set_loop_vol(s, 0.0);
        }
        let vol0 = e.render_tracks(None, n).expect("export vol0");
        assert!(
            (vol0[1200] - 0.55).abs() < 0.02,
            "volume lifted the export key (THE BUG): {} want 0.55",
            vol0[1200]
        );
        // v95 MUTE likewise: audio gone, key stays.
        for s in V189_B1 {
            e.set_track_on(s, false);
        }
        let muted = e.render_tracks(None, n).expect("export muted");
        assert!(
            (muted[1200] - 0.55).abs() < 0.02,
            "mute lifted the export key (THE BUG): {} want 0.55",
            muted[1200]
        );
        assert!(
            (muted[1300] - 1.0).abs() < 0.01,
            "control click while sources muted: {} want 1.0",
            muted[1300]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- v215 (card t_0a148554): additive track SOLO ------------------
    // Solo law (design note on the card): the master mix plays the UNION
    // of any number of soloed tracks; N=0 disables the filter; mute wins
    // over solo; explicit per-track renders IGNORE solo like the play
    // flag (stems always complete); the sidechain tap is never gated.

    fn v215_solo_engine() -> (Arc<Engine>, usize) {
        let e = Engine::new();
        e.set_sample_rate(48000);
        let n = 1024usize;
        let mut arr = Arrangement::new();
        // Three windows, one per track, spatially DISJOINT so every
        // assertion attributes the master to exactly one track.
        let a0 = Arc::from({
            let mut v = vec![0.0f32; n];
            v[..400].fill(0.25);
            v
        });
        let a1 = Arc::from({
            let mut v = vec![0.0f32; n];
            v[400..800].fill(0.5);
            v
        });
        let a2 = Arc::from({
            let mut v = vec![0.0f32; n];
            v[800..].fill(1.0);
            v
        });
        arr.insert(0, 0, Clip::new(0, 0));
        arr.insert(1, 0, Clip::new(1, 0));
        arr.insert(2, 0, Clip::new(2, 0));
        e.set_project(Arc::new(vec![a0, a1, a2]), Arc::new(arr), n as u64);
        e.set_transport(true);
        (e, n)
    }

    // ==== v402 (card t_baf9fa60): per-track WHOLE-CHAIN enable ============

    /// Deterministic quarter-gain script, shared by the v402 whole-chain
    /// pins and the v80 offline-bypass pin (negative control: ON must move
    /// the signal, else the OFF identity proves nothing).
    pub(super) const QUARTER_SRC: &str = r#"include!("effect_api.rs");

extern "C" fn create(_sr: f64) -> *mut core::ffi::c_void {
    Box::into_raw(Box::new(0usize)) as *mut core::ffi::c_void
}
extern "C" fn destroy(_s: *mut core::ffi::c_void) {
    if !_s.is_null() { drop(unsafe { Box::from_raw(_s as *mut usize) }); }
}
extern "C" fn process(_s: *mut core::ffi::c_void, input: f32, _p: *const f32) -> f32 {
    input * 0.25
}

static PARAMS: [EffectParamV1; 0] = [];
pub static DESC: EffectInfoV1 = EffectInfoV1 {
abi: SLOOPER_EFFECT_ABI,
name: c"Quarter".as_ptr(),
author: core::ptr::null(),
description: core::ptr::null(),
n_params: 0,
params: PARAMS.as_ptr(),
create,
destroy,
process,
};
#[no_mangle]
pub extern "C" fn slooper_effect_info() -> *const EffectInfoV1 { &DESC }
"#;

    /// Engine with track 0 playing a constant 0.8 clip through a one-slot
    /// quarter-gain chain (`chain` = false: no chain, the dry reference).
    fn v402_engine(reg: &crate::fx::Registry, chain: bool) -> Arc<Engine> {
        let e = Engine::new();
        e.set_sample_rate(48000);
        let mat: Arc<[f32]> = Arc::from(vec![0.8f32; 8192]);
        let mut arr = Arrangement::new();
        arr.insert(0, 0, Clip::new(0, 0));
        e.set_project(Arc::new(vec![mat]), Arc::new(arr), 8192);
        if chain {
            let desc = reg.desc("v402quarter").unwrap().clone();
            let inst = reg.create_instance("v402quarter", 48000.0, &[]).unwrap();
            e.set_track_fx(
                0,
                TrackFx {
                    slots: Arc::new(vec![FxSlot::scripted(inst, desc)]),
                },
            );
        }
        e
    }

    /// AC1 (offline): flag off -> the project / track / selection render
    /// equals the chain-free dry render BIT-FOR-BIT; flag on -> processed;
    /// the slot table is untouched (no state reset: same instance Arc).
    #[test]
    fn v402_chain_off_offline_renders_dry_bit_exact() {
        if !crate::fx::rustc_available() {
            return;
        }
        let (reg, dir) = v48_reg("v402off", "v402quarter", QUARTER_SRC);
        let e = v402_engine(&reg, true);
        let dry = v402_engine(&reg, false);
        assert!(e.chain_enabled(0), "default: every chain enabled");
        let on = e.render_project().unwrap();
        let ref_dry = dry.render_project().unwrap();
        assert!(
            (on[1000] - 0.2).abs() < 1e-4,
            "chain ON processes (0.8 * 0.25): {}",
            on[1000]
        );
        let slot_before = match &e.fx_table()[0].slots[0].kind {
            FxKind::Scripted { inst, .. } => Arc::as_ptr(inst) as usize,
            _ => panic!("scripted slot"),
        };
        e.set_chain_enabled(0, false);
        let off = e.render_project().unwrap();
        assert_eq!(
            v186_bits(&off),
            v186_bits(&ref_dry),
            "chain OFF renders the dry sum bit-exactly"
        );
        let trk = e.render_track(0).unwrap();
        assert_eq!(
            v186_bits(&trk),
            v186_bits(&dry.render_track(0).unwrap()),
            "stem render honours the flag"
        );
        let (_, selr) = e.render_selection(&[(0, 0, 0)]).unwrap();
        let (_, seld) = dry.render_selection(&[(0, 0, 0)]).unwrap();
        assert_eq!(v186_bits(&selr), v186_bits(&seld), "selection honours the flag");
        let slot_after = match &e.fx_table()[0].slots[0].kind {
            FxKind::Scripted { inst, .. } => Arc::as_ptr(inst) as usize,
            _ => panic!("scripted slot"),
        };
        assert_eq!(slot_before, slot_after, "the chain stays installed (state kept)");
        e.set_chain_enabled(0, true);
        let back = e.render_project().unwrap();
        assert_eq!(v186_bits(&back), v186_bits(&on), "re-enable restores the chain");
        // out-of-range reads enabled, setter ignores it (no panic).
        assert!(e.chain_enabled(MAX_LOOPS + 5));
        e.set_chain_enabled(MAX_LOOPS + 5, false);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// AC1 (live RT): the whole-chain flag ramps across ONE block (no
    /// step), settles to the chain-free path bit-exactly, and ramps back
    /// to the processed signal.
    #[test]
    fn v402_chain_off_rt_ramps_then_dry_bit_exact() {
        if !crate::fx::rustc_available() {
            return;
        }
        let (reg, dir) = v48_reg("v402rt", "v402quarter", QUARTER_SRC);
        let n = 256usize;
        let run = |_e: &Arc<Engine>, p: &mut Proc, blocks: usize| -> Vec<f32> {
            v117_run_blocks(p, blocks * n, n)
        };
        let e_dry = v402_engine(&reg, false);
        e_dry.set_transport(true);
        let mut p_dry = v117_proc(&e_dry);
        let dry = run(&e_dry, &mut p_dry, 12);
        let e_on = v402_engine(&reg, true);
        e_on.set_transport(true);
        let mut p_on = v117_proc(&e_on);
        let wet = run(&e_on, &mut p_on, 12);
        assert!(
            wet[5 * n + 10] < dry[5 * n + 10] * 0.5,
            "contrast: the chain quarter-gains the live mix ({} vs {})",
            wet[5 * n + 10],
            dry[5 * n + 10]
        );
        // Toggled engine: 4 blocks on, flip OFF, 4 blocks, flip ON, 4 blocks.
        let e = v402_engine(&reg, true);
        e.set_transport(true);
        let mut p = v117_proc(&e);
        let a = run(&e, &mut p, 4);
        assert_eq!(v186_bits(&a), v186_bits(&wet[..4 * n]), "on: untouched path");
        e.set_chain_enabled(0, false);
        let ramp = run(&e, &mut p, 1);
        // the ramp block starts at the wet value and ends near dry, with
        // NO per-sample step larger than the linear slope would give.
        let (w0, d0) = (wet[4 * n], dry[4 * n]);
        assert!((ramp[0] - w0).abs() < 1e-5, "ramp starts wet: {} vs {}", ramp[0], w0);
        let max_step = ((d0 - w0) / n as f32).abs() * 2.0 + 1e-6;
        for k in 1..n {
            assert!(
                (ramp[k] - ramp[k - 1]).abs() <= max_step,
                "no click: step {} at {k} > {max_step}",
                (ramp[k] - ramp[k - 1]).abs()
            );
        }
        assert!(
            (ramp[n - 1] - d0).abs() < (d0 - w0).abs() * 0.02 + 1e-5,
            "ramp ends at dry: {} vs {}",
            ramp[n - 1],
            d0
        );
        let off = run(&e, &mut p, 3);
        assert_eq!(
            v186_bits(&off),
            v186_bits(&dry[5 * n..8 * n]),
            "settled OFF == chain-free path, bit for bit"
        );
        e.set_chain_enabled(0, true);
        let _ramp_up = run(&e, &mut p, 1);
        let on2 = run(&e, &mut p, 3);
        assert_eq!(
            v186_bits(&on2),
            v186_bits(&wet[9 * n..12 * n]),
            "re-enabled settles back to the processed path"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v215_solo_two_of_three_project_render() {
        // AC2: two of three tracks soloed -> the master render holds
        // exactly their union; removing every solo restores the full mix
        // bit-for-bit (N=0 = filter off).
        let (e, n) = v215_solo_engine();
        let base = e.render_tracks(None, n).expect("base export");
        assert!(
            (base[100] - 0.25).abs() < 1e-6
                && (base[500] - 0.5).abs() < 1e-6
                && (base[900] - 1.0).abs() < 1e-6,
            "no-solo baseline must carry all three windows: {} {} {}",
            base[100],
            base[500],
            base[900]
        );
        assert!(!e.solo_active(), "fresh engine: filter off");
        e.set_track_solo(0, true);
        e.set_track_solo(2, true);
        assert!(e.solo_active(), "two solos engage the filter");
        let soloed = e.render_tracks(None, n).expect("solo export");
        assert_eq!(
            soloed[500], 0.0,
            "the un-soloed track must leave the master render entirely"
        );
        assert_eq!(
            (soloed[0], soloed[100], soloed[200], soloed[399]),
            (base[0], base[100], base[200], base[399]),
            "solo must not reshape the soloed tracks' own material"
        );
        assert_eq!(
            (soloed[800], soloed[900], soloed[1023]),
            (base[800], base[900], base[1023])
        );
        e.set_track_solo(0, false);
        e.set_track_solo(2, false);
        assert!(!e.solo_active());
        let back = e.render_tracks(None, n).expect("restored export");
        assert_eq!(v186_bits(&base), v186_bits(&back));
    }

    #[test]
    fn v215_solo_mute_precedence() {
        // AC3a: mute wins over solo — solo never revives a muted track
        // (and while it is the only solo, the whole render goes silent);
        // unmuting re-applies the solo filter, unsoloing the full mix.
        let (e, n) = v215_solo_engine();
        let base = e.render_tracks(None, n).expect("base export");
        e.set_track_solo(1, true);
        e.set_track_on(1, false);
        assert!(
            e.render_tracks(None, n).is_none(),
            "the only solo is MUTED: mute wins — the mix must be silent \
             (None = empty mix, same law as muting every track)"
        );
        e.set_track_on(1, true);
        let un = e.render_tracks(None, n).expect("unmuted, still soloed");
        assert!((un[500] - base[500]).abs() < 1e-6, "unmute re-filters");
        assert_eq!(un[100], 0.0);
        assert_eq!(un[900], 0.0);
        e.set_track_solo(1, false);
        let back = e.render_tracks(None, n).expect("restored export");
        assert_eq!(v186_bits(&base), v186_bits(&back));
    }

    #[test]
    fn v215_solo_stem_render_ignores_solo() {
        // AC3c: explicit per-track renders (the EXPORT Track-N scope and
        // the v212 batch) ignore solo exactly like the play flag — stems
        // always come out complete, no matter what is soloed.
        let (e, _n) = v215_solo_engine();
        let plain2 = e.render_track(2).expect("track 2 stem, filter off");
        assert!(plain2.iter().any(|v| v.abs() > 0.5));
        e.set_track_solo(0, true); // track 2 NOT soloed
        let stem2 = e.render_track(2).expect("track 2 stem, solo elsewhere");
        assert_eq!(v186_bits(&plain2), v186_bits(&stem2));
        // Muted stem renders too (pre-existing play-flag law; the solo
        // filter is symmetric with it here).
        e.set_track_on(2, false);
        let stem2m = e.render_track(2).expect("muted stem still renders");
        assert_eq!(v186_bits(&plain2), v186_bits(&stem2m));
    }

    #[test]
    fn v215_solo_never_gates_sc_taps() {
        // v95 tap law extended to solo (v215): a soloed-away source loses
        // its AUDIO but never its KEY — the consumer stays ducked exactly
        // as under the mute/volume mirrors above.
        let Some((reg, dir)) = v189_rig("v215solo") else { return };
        let n = 1536usize;
        let mut arr = Arrangement::new();
        arr.insert(1, 0, Clip::new(1, 1200)); // slot consumer (click)
        arr.insert(7, 0, Clip::new(1, 1300)); // control (never keyed)
        for s in V189_B1 {
            arr.insert(s, 0, Clip::new(0, 0)); // audible sources
        }
        let e = Engine::new();
        e.set_sample_rate(48000);
        e.set_project(
            Arc::new(vec![v189_const(0.01, n), v48_click(64)]),
            Arc::new(arr),
            n as u64,
        );
        let mut m1 = 0u128;
        for s in V189_B1 {
            m1 |= 1u128 << s;
        }
        v189_duck_track(&e, &reg, 1, m1);
        let base = e.render_tracks(None, n).expect("export");
        assert!(
            (base[1200] - 1.05).abs() < 0.03,
            "baseline duck of a slot consumer: {} want 1.05",
            base[1200]
        );
        // SOLO the consumer: every source + the control fall out of the
        // mix, but their keys must keep driving the ducked click.
        e.set_track_solo(1, true);
        let soloed = e.render_tracks(None, n).expect("solo export");
        assert!(
            (soloed[1200] - 0.55).abs() < 0.02,
            "solo lifted the export key (THE BUG): {} want 0.55 (1.0 = \
             tap died with the audio)",
            soloed[1200]
        );
        // The filter really filtered: the un-soloed control's click and
        // the sources' 0.5 DC bed are gone from the master.
        assert!(
            soloed[1300..1344].iter().all(|v| v.abs() < 1e-4),
            "un-soloed control must vanish from the soloed master"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v189_slot_many_slots_all_key() {
        // NO-SILENT-CAP law, chain side: ONE track carries 300 duck
        // slots, each keyed by its OWN single source. Every slot row
        // contributes the serial factor (1 - 0.9*0.01) to the click at
        // 1200 — a table size silently dropping a slot raises the
        // product ~0.91 %, far outside tolerance.
        let Some((reg, dir)) = v189_rig("v189many") else { return };
        let n = 1536usize;
        let mut arr = Arrangement::new();
        arr.insert(1, 0, Clip::new(1, 1200)); // click on track 1
        for s in 10..128usize {
            arr.insert(s, 0, Clip::new(0, 0)); // 0.01 material
        }
        let e = Engine::new();
        e.set_sample_rate(48000);
        e.set_project(
            Arc::new(vec![v189_const(0.01, n), v48_click(64)]),
            Arc::new(arr),
            n as u64,
        );
        for s in 10..128usize {
            e.set_track_on(s, false); // key only, no audio
        }
        let desc = reg.desc("v48sc").unwrap().clone();
        let mut slots = Vec::new();
        for k in 0..300usize {
            let inst = reg.create_instance("v48sc", 48000.0, &[0.0]).unwrap();
            slots.push(
                FxSlot::scripted(inst, desc.clone())
                    .with_sc_srcs(1u128 << (10 + k % 118)),
            );
        }
        e.set_track_fx(1, TrackFx { slots: Arc::new(slots) });
        e.set_transport(true);
        let got = v117_run_blocks(&mut v117_proc(&e), n, 512);
        let want = (1.0f64 - 0.9 * 0.01).powi(300) as f32; // ~0.066
        assert!(
            (got[1200] - want).abs() < 1.5e-4,
            "300-slot chain: got {} want {want}; each dropped slot row              lifts the product by ~1% (0.991) — tolerance catches ONE",
            got[1200]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v203 (t_c47c97f4) → RETARGETED by v474 (t_976d90b8): the old end-park
    /// law is GONE. A non-looping transport has no implicit end whether or
    /// not a recorder is armed — the exemption (`recording()`) no longer
    /// matters for parking and both variants roll past `proj_len`.
    /// The synchronous publish-before-start in the UI arm (v203) is STILL
    /// load-bearing for LOOP mode: loop on + empty project degenerates to a
    /// 1-sample region and freezes the playhead without it (measured and
    /// pinned by `v545_loop_on_empty_project_rolls_only_with_recording_exemption`).
    /// Same rig as v117: new_proc + stub BlockIo, driven blocks.
    /// `new_proc` seeds pos at 0 and the engine defaults LOOP ON, so the
    /// pins set the loop off explicitly and enter the tail via the seek
    /// slot RT consumes.
    #[test]
    fn v203_rt_transport_rolls_past_end_with_or_without_recorder() {
        // (a) No exemption: v474 — the transport KEEPS rolling past proj_len.
        let e = Arc::new(Engine::new());
        e.set_project(
            Arc::new(vec![]),
            Arc::new(crate::arrange::Arrangement::new()),
            100,
        );
        e.set_loop_tl(false);
        e.set_transport(true);
        e.set_recording(false);
        e.seek_to(90);
        let mut p = v117_proc(&e);
        v117_run_blocks(&mut p, 128, 64);
        assert!(e.transport_on(), "v474: no end-of-project auto-stop");
        assert!(e.pos() > e.proj_len(), "v474: playhead rolls past the end: pos {}", e.pos());
        // (b) Recorder armed: same tail position, same result - the
        // transport KEEPS running past the end (the take owns the
        // timeline; proj_len grows when the take bounces).
        let e2 = Arc::new(Engine::new());
        e2.set_project(
            Arc::new(vec![]),
            Arc::new(crate::arrange::Arrangement::new()),
            100,
        );
        e2.set_loop_tl(false);
        e2.set_transport(true);
        e2.set_recording(true);
        e2.seek_to(90);
        let mut p2 = v117_proc(&e2);
        v117_run_blocks(&mut p2, 128, 64);
        assert!(e2.transport_on(), "an armed recorder rolls past the end too");
        assert!(e2.pos() > 100, "playhead runs past the old content end: {}", e2.pos());
    }

    /// v545 (t_06c3c1cc): the v203 publish-before-start in the UI arm is
    /// LOAD-BEARING, not belt-and-braces. With LOOP ON (the engine
    /// default) and an EMPTY project the loop region degenerates to one
    /// sample (`proj_len` floors to 1), so a transport started WITHOUT the
    /// recording exemption never leaves the first sample — the "playback
    /// does not roll" symptom; with `set_recording(true)` published first
    /// the loop wrap is suspended and the playhead rolls.
    #[test]
    fn v545_loop_on_empty_project_rolls_only_with_recording_exemption() {
        let mk = |rec: bool| {
            let e = Arc::new(Engine::new());
            e.set_project(
                Arc::new(vec![]),
                Arc::new(crate::arrange::Arrangement::new()),
                0,
            );
            e.set_loop_tl(true);
            e.set_recording(rec);
            e.set_transport(true);
            e
        };
        let e = mk(false);
        v117_run_blocks(&mut v117_proc(&e), 8_192, 512);
        eprintln!("v545 DIAG no-exemption pos={}", e.pos());
        assert!(e.pos() < 2, "loop on + empty project, no exemption: frozen at {}", e.pos());
        let e2 = mk(true);
        v117_run_blocks(&mut v117_proc(&e2), 8_192, 512);
        eprintln!("v545 DIAG exemption pos={}", e2.pos());
        assert!(e2.pos() >= 8_192, "exemption suspends the 1-sample loop: {}", e2.pos());
    }

    /// v474 (t_976d90b8): a non-looping transport has NO implicit end. From
    /// before the end it rolls >= 10 s of engine time past `proj_len` and
    /// only STOP parks it; started parked PAST the end it advances from
    /// exactly there (no jump to 0, no auto-stop). The loop wrap is
    /// unchanged (control: loop ON keeps the playhead inside the region).
    #[test]
    fn v474_transport_rolls_past_project_end_until_stop() {
        let sr = 48_000u64;
        let mk = |loop_on: bool| {
            let e = Arc::new(Engine::new());
            e.set_project(
                Arc::new(vec![]),
                Arc::new(crate::arrange::Arrangement::new()),
                1_000,
            );
            e.set_loop_tl(loop_on);
            e.set_recording(false);
            e
        };
        // (a) from before the end: >= 10 s of engine time, past proj_len.
        let e = mk(false);
        e.seek_to(900);
        e.set_transport(true);
        let mut p = v117_proc(&e);
        v117_run_blocks(&mut p, (sr * 10 + 4_096) as usize, 512);
        assert!(e.transport_on(), "no auto-stop at the project end");
        assert!(
            e.pos() >= 900 + sr * 10,
            "playhead advanced >= 10 s past proj_len: {}",
            e.pos()
        );
        // STOP parks it: position holds across further blocks.
        e.set_transport(false);
        v117_run_blocks(&mut p, 1_024, 512);
        let parked = e.pos();
        v117_run_blocks(&mut p, 1_024, 512);
        assert_eq!(e.pos(), parked, "STOP parks the playhead");
        // (b) started parked past the end: rolls from THERE, not from 0.
        let e2 = mk(false);
        e2.seek_to(50_000);
        e2.set_transport(true);
        let mut p2 = v117_proc(&e2);
        v117_run_blocks(&mut p2, 2_048, 512);
        assert!(e2.transport_on(), "starts and keeps running past the end");
        assert!(e2.pos() >= 50_000 + 2_048, "advances from the parked spot: {}", e2.pos());
        // (c) control: loop ON still wraps inside the project region.
        let e3 = mk(true);
        e3.set_transport(true);
        let mut p3 = v117_proc(&e3);
        v117_run_blocks(&mut p3, 8_192, 512);
        assert!(e3.pos() <= 1_000, "loop on keeps wrapping: {}", e3.pos());
    }

    // ---- v239 (OPT-R2 sweep finding #5): offline render reads the ----
    // slider row ONCE per slot per pass, not once per sample. The chain
    // pass feeds every sample the same frozen row (private copies have a
    // single owner and no rides mid-pass), so the pass must stay
    // BIT-identical to the retired per-sample read shape.

    /// v239 test effect: param-gain + sidechain duck + a one-tap memory
    /// (params AND sc AND state all live in the measured path).
    const V239_P_SRC: &str = r#"include!("effect_api.rs");

extern "C" fn create(_sr: f64) -> *mut core::ffi::c_void {
    Box::into_raw(Box::new(0.0f32)) as *mut core::ffi::c_void
}
extern "C" fn destroy(_s: *mut core::ffi::c_void) {
    if !_s.is_null() { drop(unsafe { Box::from_raw(_s as *mut f32) }); }
}
extern "C" fn process(_s: *mut core::ffi::c_void, input: f32, p: *const f32) -> f32 {
    input * (unsafe { *p })
}
extern "C" fn process_sc(s: *mut core::ffi::c_void, input: f32, p: *const f32, sc: f32) -> f32 {
    let st = unsafe { &mut *(s as *mut f32) };
    let y = input * (unsafe { *p }) * (1.0 - 0.5 * sc.abs().min(1.0)) + *st * 0.25;
    *st = y;
    y
}

static PARAMS: [EffectParamV1; 1] = [
    EffectParamV1 { label: c"gain".as_ptr(), min: 0.0, max: 2.0, default: 0.5 },
];
pub static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI, name: c"V239 Duck".as_ptr(), author: core::ptr::null(),
    description: core::ptr::null(), n_params: 1, params: PARAMS.as_ptr(),
    create, destroy, process,
};
pub static DESC2: EffectInfoV2 = EffectInfoV2 {
    abi: SLOOPER_EFFECT_ABI_V2, name: c"V239 Duck".as_ptr(), author: core::ptr::null(),
    description: core::ptr::null(), n_params: 1, params: PARAMS.as_ptr(),
    create, destroy, process, process_sc,
};
#[no_mangle]
pub extern "C" fn slooper_effect_info() -> *const EffectInfoV1 { &DESC }
#[no_mangle]
pub extern "C" fn slooper_effect_info_v2() -> *const EffectInfoV2 { &DESC2 }
"#;

    /// Source law: inside the render chain pass the retired per-sample
    /// helper and any raw `read_params` call are GONE, and the hoisted
    /// frozen-row read sits ABOVE the per-sample loop (one read per slot
    /// per pass). Needles concat-split (self-satisfaction law); body
    /// scoped between the two stable fn anchors, so the pin's own
    /// contract-mirror calls in this module never enter the slice.
    #[test]
    fn v239_chain_read_hoisted_source_law() {
        let src = include_str!("mod.rs").replace("\r\n", "\n");
        let s0 = src.find("fn run_chain_over(").expect("render chain pass present");
        let s1 = src[s0..]
            .find("fn render_midi_any(")
            .expect("next-fn anchor present");
        let body = &src[s0..s0 + s1];
        assert_eq!(
            body.matches(concat!("process_private_", "st_sc(")).count(),
            0,
            "the per-sample private helper must not run inside the render pass"
        );
        assert_eq!(
            body.matches("read_params").count(),
            0,
            "no raw param read may reappear inside the render pass"
        );
        let hoist = concat!("frozen_", "params(");
        assert_eq!(
            body.matches(hoist).count(),
            1,
            "exactly one frozen-row read per pass (per slot, above the loop)"
        );
        let loop_at = body
            .find("for (i, x) in buf.iter_mut()")
            .expect("sample loop present");
        assert!(
            body.find(hoist).unwrap() < loop_at,
            "the frozen read must sit ABOVE the per-sample loop — inside it \
             re-reads the row every sample, the exact cost this pass retires"
        );
        // fx.rs twin: the frozen variant must be a THIN forward — a param
        // read sneaked into the wrapper is the retired per-sample cost
        // wearing the hoist's clothes (the mod.rs body law cannot see it).
        let fx = include_str!("../fx.rs").replace("\r\n", "\n");
        let fs0 = fx
            .find("pub unsafe fn process_private_st_sc_frozen(")
            .expect("frozen variant present");
        let fbody = &fx[fs0..fs0 + fx[fs0..].find("\n    }").expect("variant body end")];
        assert_eq!(
            fbody.matches("read_params").count(),
            0,
            "the frozen variant must not re-read sliders per call"
        );
        assert_eq!(
            fbody.matches("call_sample_st(").count(),
            1,
            "the frozen variant must be a thin forward to the FFI dispatch"
        );
    }

    /// API law: a held row is FROZEN (mid-pass rides must not leak into
    /// it), the next read sees the ride, and the frozen variant answers
    /// bit-identically to the legacy helper for the same live values.
    #[test]
    fn v239_frozen_params_snapshot_law() {
        if !crate::fx::rustc_available() {
            return;
        }
        let (reg, dir) = v48_reg("v239snap", "v239p", V239_P_SRC);
        let inst = reg.create_instance("v239p", 48000.0, &[0.5]).unwrap();
        let row = inst.frozen_params();
        assert_eq!(row[0], 0.5, "row carries the seeded slider");
        inst.set_param(0, 1.25);
        assert_eq!(
            row[0],
            0.5,
            "a held row is FROZEN — a slider ride must not leak into a running pass"
        );
        assert_eq!(inst.frozen_params()[0], 1.25, "the next pass's read sees the ride");
        // API parity: frozen variant == legacy helper on identical
        // values AND identical state — the script keeps a memory, so the
        // two legs must run on fresh sibling instances.
        let fa = reg.create_instance("v239p", 48000.0, &[0.5]).unwrap();
        let fb = reg.create_instance("v239p", 48000.0, &[0.5]).unwrap();
        let r = fa.frozen_params();
        assert_eq!(
            unsafe { fa.process_private_st_sc_frozen(0.4, 0.4, 0.3, &r) },
            fb.process_private_st_sc(0.4, 0.4, 0.3),
            "the frozen row must feed the script exactly like the per-sample read"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The regression pin: the chain pass (frozen row, per pass) is
    /// BIT-identical to the retired per-sample read shape on real
    /// material — both v189 feed legs (slot-exclusive row, track row) —
    /// plus a param-contrast leg proving the pins are not vacuous.
    #[test]
    fn v239_chain_frozen_row_bit_identical() {
        if !crate::fx::rustc_available() {
            return;
        }
        let (reg, dir) = v48_reg("v239bi", "v239p", V239_P_SRC);
        let desc = reg.desc("v239p").unwrap().clone();
        let e = Engine::new();
        let sr = 48000u32;
        let n = 2048usize;
        let inp: Vec<f32> = (0..n)
            .map(|i| {
                ((i as f32) * 0.01).sin() * 0.8 + if i % 512 == 0 { 0.2 } else { 0.0 }
            })
            .collect();
        let sc_row: Vec<f32> = (0..n)
            .map(|i| if (300..900).contains(&i) { 0.6 } else { 0.0 })
            .collect();
        let chain = |gain: f32, mask: u128| {
            let inst = reg.create_instance("v239p", sr as f64, &[gain]).unwrap();
            TrackFx {
                slots: Arc::new(vec![FxSlot::scripted(inst, desc.clone()).with_sc_srcs(mask)]),
            }
        };
        // Legacy contract mirror: fresh private copy, read + call per
        // sample (the pre-v239 shape), fed the same sidechain values.
        let legacy = |gain: f32, feed: &[f32]| -> Vec<f32> {
            let inst = reg.create_instance("v239p", sr as f64, &[gain]).unwrap();
            let mut y = vec![0.0f32; n];
            for (i, &x) in inp.iter().enumerate() {
                let mut p = [0.0f32; crate::fx::MAX_PARAMS];
                inst.read_params(&mut p);
                y[i] = unsafe { inst.call_sample_st(x, x, &p, feed[i]) }.0;
            }
            y
        };
        // Leg A: slot-exclusive row (v189 law: slot_sc[0] only).
        let mut a = inp.clone();
        run_chain_over(
            &chain(0.5, 1),
            sr,
            &mut a,
            &offline_sync(&e, sr, 0),
            &[],
            std::slice::from_ref(&sc_row),
        );
        assert_eq!(
            a,
            legacy(0.5, &sc_row),
            "frozen-row pass must be BIT-identical to per-sample reads (slot row)"
        );
        // Leg B: track-level row (empty slot rows → the track `sc`).
        let mut b = inp.clone();
        run_chain_over(
            &chain(0.5, 0),
            sr,
            &mut b,
            &offline_sync(&e, sr, 0),
            &sc_row,
            &[],
        );
        assert_eq!(
            b,
            legacy(0.5, &sc_row),
            "frozen-row pass must be BIT-identical to per-sample reads (track row)"
        );
        // Contrast: the slider actually flows into the pass (no vacuous
        // silence) and the effect actually moved the signal.
        let mut c = inp.clone();
        run_chain_over(
            &chain(1.0, 1),
            sr,
            &mut c,
            &offline_sync(&e, sr, 0),
            &[],
            std::slice::from_ref(&sc_row),
        );
        assert_ne!(a, c, "a param change must change the render");
        assert_ne!(a, inp, "the scripted slot must move the signal");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v239 timing bench (manual, prints ns/sample): the render pass over
    /// 4 M samples through ONE scripted slot. Lets a future lane re-measure
    /// the hoist's per-sample cost against a legacy build:
    ///   cargo test v239_bench -- --ignored --nocapture
    #[test]
    #[ignore = "slow-tier: benchmark timing (manual, prints ns/sample)"]
    fn v239_bench_render_ns_per_sample() {
        if !crate::fx::rustc_available() {
            return;
        }
        let (reg, dir) = v48_reg("v239bench", "v239p", V239_P_SRC);
        let desc = reg.desc("v239p").unwrap().clone();
        let e = Engine::new();
        let sr = 48000u32;
        let n = 4_000_000usize;
        let inp: Vec<f32> = (0..n).map(|i| ((i as f32) * 0.013).sin()).collect();
        let inst = reg.create_instance("v239p", sr as f64, &[0.5]).unwrap();
        let chain = TrackFx {
            slots: Arc::new(vec![FxSlot::scripted(inst, desc)]),
        };
        let mut best = f64::MAX;
        for _ in 0..5 {
            let mut buf = inp.clone();
            let t = std::time::Instant::now();
            run_chain_over(&chain, sr, &mut buf, &offline_sync(&e, sr, 0), &[], &[]);
            best = best.min(t.elapsed().as_nanos() as f64 / n as f64);
        }
        eprintln!("v239 bench: {best:.2} ns/sample through one scripted slot");
        assert!(inp.iter().any(|v| *v != 0.0), "bench material is silent");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v361 (REF-FIND t_af6231d4): `chain_fold_into` is the single export-leg
    /// tail — chain pass, then `out[k] += s * pdown`, reporting contribution.
    /// Behavior: an empty chain is the identity pass, so the fold must equal
    /// `out + trk * pdown` exactly, accumulate onto prior content, tolerate
    /// `trk` shorter than `out` (selection/short rows), and report `false`
    /// for an empty row (the `any` accounting contract).
    #[test]
    fn v361_chain_fold_into_folds_pan_and_reports_contribution() {
        let e = Engine::new();
        let sr = 48000u32;
        let chain = TrackFx {
            slots: Arc::new(Vec::new()),
        };
        let trk: Vec<f32> = (0..8).map(|i| i as f32 * 0.25 - 1.0).collect();
        let mut out = vec![0.5f32; 10];
        let any = chain_fold_into(&chain, sr, trk.clone(), &offline_sync(&e, sr, 0), &[], &[], 0.5, &mut out);
        assert!(any, "a non-empty row must report contribution");
        for k in 0..8 {
            assert_eq!(out[k], 0.5 + trk[k] * 0.5, "fold math at {k}");
        }
        assert_eq!(&out[8..], &[0.5, 0.5], "samples past the row stay untouched");
        let mut out2 = vec![0.25f32; 4];
        let any2 = chain_fold_into(&chain, sr, Vec::new(), &offline_sync(&e, sr, 0), &[], &[], 1.0, &mut out2);
        assert!(!any2, "an empty row contributes nothing");
        assert_eq!(out2, vec![0.25f32; 4]);
    }

    /// v361 source pin: every scripted-instrument leg goes through the shared
    /// prime/drive helpers, and every export leg through `chain_fold_into`.
    /// Needles are concat-split so this pin's own text never matches itself;
    /// the helper definitions are the ONLY allowed raw sites.
    #[test]
    fn v361_render_legs_use_shared_helpers() {
        let src = include_str!("mod.rs").replace("\r\n", "\n");
        let prod = &src[..src.find(concat!("#[cfg(", "test)]\nmod tests {")).unwrap()];
        let active = |needle: &str| {
            prod.lines()
                .filter(|l| {
                    let t = l.trim_start();
                    !t.starts_with("//")
                })
                .filter(|l| l.contains(needle))
                .count()
        };
        // Raw zero-length prime: exactly ONE active site (inside prime_drive_script).
        assert_eq!(
            active(concat!("process_into(&mut [], ", "p)")),
            1,
            "the zero-length prime must live only in prime_drive_script"
        );
        assert_eq!(
            active(concat!("process_into(&mut [], ", "synth_p)")),
            0,
            "no render leg may re-implement the prime inline"
        );
        // drive_script_events: its definition + the single helper call.
        assert_eq!(
            active(concat!("drive_script_events", "(")),
            3,
            "drive_script_events: def + prime_drive_script + the offline render_midi_events bounce"
        );
        assert_eq!(active(concat!("prime_drive_script", "(")), 4, "def + render_script_arm + 2 audition legs");
        assert_eq!(active(concat!("render_script_arm", "(")), 3, "def + live + poly legs");
        // Export legs: raw run_chain_over remains only for master/bus (&[] rows)
        // and the helper itself; the four track legs fold via chain_fold_into.
        assert_eq!(active(concat!("chain_fold_into", "(")), 5, "def + 4 export legs");
    }

    /// v570 (debt sweep t_ec142056): test-helper single homes. The comment-
    /// stripping source scanner, the quarter-gain effect script and the
    /// RT-harness proc each have ONE definition — a copy pasted back into a
    /// sibling module (they were byte-identical x3 / x2 / x3) fails here.
    /// Needles are concat!-split so this pin never matches its own literal.
    #[test]
    fn v570_test_helpers_have_single_homes() {
        let src = include_str!("mod.rs").replace("\r\n", "\n");
        let count = |needle: &str| src.matches(needle).count();
        assert_eq!(count(concat!("fn code(", "src: &str) -> String {")), 1, "code() scanner copy");
        assert_eq!(count(concat!("const QUARTER", "_SRC: &str")), 1, "quarter-gain script copy");
        // Test-tail `new_proc(` construction sites: v281_proc's body and the
        // v439 rig; v117_proc and v261 delegate to v281_proc.
        let tail = &src[src.find(concat!("#[cfg(test)]\n", "mod tests {")).unwrap()..];
        let calls = tail.matches(concat!("= new_", "proc(")).count()
            + tail.matches(concat!("        new_", "proc(\n")).count();
        assert_eq!(calls, 2, "RT-harness proc construction sites");
    }

    include!("v1306_monitor_selection_tests.rs");
    include!("v1313_midi_selection_tests.rs");
    include!("v1520_live_preview_tests.rs");
    include!("v1630_short_click_tests.rs");
    include!("v1650_transport_tests.rs");
    include!("v1670_note_route_tests.rs");
}

#[cfg(test)]
pub(crate) use tests::test_synth_pump;

#[cfg(test)]
// Drive exactly one queued project publish without opening an audio device.
pub(crate) fn drain_project_cmd(engine: &Arc<Engine>, cmd: Cmd) {
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let (evt_tx, _evt_rx) = mpsc::sync_channel(8);
    cmd_tx.send(cmd).unwrap();
    cmd_tx.send(Cmd::Quit).unwrap();
    assert_eq!(
        manager_loop(&cmd_rx, &EvtTx(evt_tx), engine, engine.sample_rate(), &mut NullSession),
        ManagerExit::Quit,
    );
}

#[cfg(test)]
// v1305: run one command through the real manager loop, returning its events.
pub(crate) fn drain_cmd_events(engine: &Arc<Engine>, cmd: Cmd) -> Vec<Evt> {
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let (evt_tx, evt_rx) = mpsc::sync_channel(256);
    cmd_tx.send(cmd).unwrap();
    cmd_tx.send(Cmd::Quit).unwrap();
    manager_loop(&cmd_rx, &EvtTx(evt_tx), engine, engine.sample_rate(), &mut NullSession);
    evt_rx.try_iter().collect()
}

/// WINDOWS-PORT W4 contract pins: the RT core (`Proc::process_block`) must
/// stay backend-neutral, the jack shim must stay ~pure plumbing, and the
/// seam (`crate::backend::BlockIo`) must stay wired. These are source-text
/// consistency pins (the W3 pattern): they run on every OS including
/// Windows CI, and they went red under a sabotage of each seam.
#[cfg(test)]
mod w4_tests {
    /// Source for scanning (single home for the w5/w12f/w12g scans): line
    /// comments stripped (prose may legitimately name the symbols the pins
    /// ban) and the test tail dropped (the pins themselves contain the
    /// literals — counting them would be self-referential).
    pub(super) fn code(src: &str) -> String {
        let cut = src.find("\n#[cfg(test)]").unwrap_or(src.len());
        src[..cut]
            .lines()
            .map(|l| l.split("//").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Extract one indented `fn` body: from `needle` to the first line that
    /// is exactly `    }` (the fn's closing brace — body lines are >= 8).
    pub(super) fn extract_fn(src: &str, needle: &str) -> String {
        let start = src.find(needle).expect("fn not found");
        let rest = &src[start..];
        let end = rest
            .find("\n    }\n")
            .expect("closing brace not found — body layout changed?");
        rest[..end + "\n    }\n".len()].to_string()
    }

    #[test]
    fn w4_rt_core_is_backend_neutral() {
        // W5 split: the engine core lives in mod.rs; the jack shim in jack.rs.
        // CRLF-normalized: Windows CI checkouts may carry CRLF (git
        // core.autocrlf), which would hide the "\n    }\n" closing-brace
        // anchor. .gitattributes pins eol=lf; this is defense in depth.
        let src = include_str!("mod.rs").replace("\r\n", "\n");
        let body = extract_fn(&src, "fn process_block_core(");
        // Full-body sanity: the playhead/peak publish must be inside.
        assert!(body.contains("self.peak.store(peak_val"), "body truncated");
        // No JACK-specific identifier may appear in the engine core again.
        for banned in [
            "j::",
            "jack_port",
            "ProcessScope",
            "self.ports",
            "self.midi_in",
            "Control::",
            "n_frames()",
        ] {
            assert!(
                !body.contains(banned),
                "process_block must be backend-neutral, found `{banned}`"
            );
        }
    }

    #[test]
    fn w4_backend_contract_wired() {
        let be = include_str!("../backend.rs");
        for shape in [
            "pub trait BlockIo",
            "fn in_buf(&self, slot: usize) -> *const f32;",
            "fn out_buf(&self, slot: usize) -> *mut f32;",
        ] {
            assert!(be.contains(shape), "backend.rs lost `{shape}`");
        }
        assert!(
            include_str!("../lib.rs").contains("pub mod backend;"),
            "backend module not declared"
        );
        let src = include_str!("jack.rs");
        assert!(
            src.contains("impl crate::backend::BlockIo for JackIo"),
            "jack BlockIo impl missing"
        );
        // (needle split so this pin's own source does not count as a hit)
        let needle = concat!("self.proc.process_", "block(n, &mut evs, &io);");
        assert_eq!(
            src.matches(needle).count(),
            1,
            "exactly one process_block call site (the shim)"
        );
    }

    #[test]
    fn w4_jack_shim_is_pure_plumbing() {
        let src = include_str!("jack.rs");
        let start = src
            .find("impl ProcessHandler for JackProc {")
            .expect("shim missing");
        let end = src[start..].find("struct JackIo").expect("JackIo missing");
        let shim = &src[start..start + end];
        // The shim owns mix/transport state: none of its vocabulary.
        for banned in ["clip", "transport", "peak", "meter", "engine.", "gain"] {
            assert!(
                !shim.contains(banned),
                "jack shim must be pure plumbing, found `{banned}`"
            );
        }
        // The event scratch round-trip (take -> fill -> hand off -> store).
        for shape in [
            "std::mem::take(&mut self.midi_ev_scratch)",
            "evs.clear();",
            "self.midi_ev_scratch = evs;",
        ] {
            assert!(shim.contains(shape), "shim lost `{shape}`");
        }
    }
}

/// W5 structural pins (WINDOWS-PORT): the split must STAY split. Source
/// scans like the w4 family — they assert the seam shapes that let the two
/// backends compile independently, and each fails if code migrates back
/// into the shared module or across the cfg boundary.
#[cfg(test)]
mod w5_tests {
    fn cargo_toml() -> &'static str {
        include_str!("../../Cargo.toml")
    }

    use super::w4_tests::code;

    #[test]
    fn w5_backend_deps_are_cfg_gated() {
        let t = cargo_toml();
        // Line-based truth: a `jack = ` SUBLITERAL also matches a COMMENTED
        // `#jack = ` line — substring containment here is vacuously true
        // (sabotage-proved). Require an actual, uncommented key line.
        let live_key = |section: &str, key: &str| {
            section
                .lines()
                .map(|l| l.trim())
                .any(|l| l.starts_with(&format!("{key} =")) && !l.starts_with('#'))
        };
        let lin = t
            .split("[target.'cfg(windows)'.dependencies]")
            .next()
            .unwrap();
        assert!(
            lin.contains("[target.'cfg(not(windows))'.dependencies]") && live_key(lin, "jack"),
            "jack must stay in the cfg(not(windows)) target table"
        );
        assert!(
            !lin.contains("windows = {"),
            "windows crate leaked into the non-windows table"
        );
        let win = t
            .split_once("[target.'cfg(windows)'.dependencies]")
            .unwrap()
            .1;
        assert!(
            win.contains("windows = {"),
            "windows crate missing from cfg(windows) table"
        );
        // W12f: jack is ALSO a Windows target dep — same crate/version,
        // never linked (jack-sys dlopens at runtime; the exe must show no
        // libjack import — proven by the W13b-style PE/NEEDED discipline).
        assert!(
            live_key(win.split("[build-dependencies]").next().unwrap(), "jack"),
            "W12f: native JACK-on-Windows needs jack in the windows table"
        );
        assert!(win
            .split("[build-dependencies]")
            .next()
            .unwrap()
            .contains("Win32_Media_Audio"));
        // shared [dependencies] must not re-add either crate
        let shared = t.split_once("[target.").unwrap_or((t, "")).0;
        assert!(
            !shared.contains("\njack = ") && !shared.contains("\nwindows = "),
            "backend dep left the target table"
        );
    }

    #[test]
    fn w5_shared_module_has_no_backend_vocabulary() {
        let src = code(include_str!("mod.rs"));
        // `jack::run` appears once per OS spawn point (W12f made the jack
        // backend selectable on Windows too); wasapi stays Windows-only.
        assert_eq!(
            src.matches("jack::run").count(),
            2,
            "one jack:: entry call per OS spawn point"
        );
        assert_eq!(src.matches("wasapi::run").count(), 1);
        for banned in ["use jack::", "jack_sys", "ProcessScope", "j::"] {
            assert!(
                !src.contains(banned),
                "backend vocabulary `{banned}` migrated into mod.rs"
            );
        }
        // and the OS modules are cfg-declared: wasapi Windows-only, jack
        // compiling on BOTH since W12f (runtime dlopen keeps it free)
        assert!(
            src.contains("\npub mod jack;"),
            "jack mod must compile on both OSes (W12f)"
        );
        assert!(
            src.contains("#[cfg(windows)]\nmod wasapi;"),
            "wasapi mod not cfg-gated"
        );
    }

    #[test]
    fn w5_manager_loop_is_backend_neutral() {
        let src = code(include_str!("mod.rs"));
        let start = src.find("fn manager_loop(").expect("manager_loop missing");
        let end = src[start..]
            .find("fn clamp_loop_region(")
            .expect("manager_loop region end missing");
        let body = &src[start..start + end];
        for banned in [
            "send_ports",
            "apply_layout",
            "rescan_midi",
            "active.",
            "j::",
            "jack",
        ] {
            assert!(
                !body.contains(banned),
                "manager_loop must be backend-neutral, found `{banned}`"
            );
        }
        for shape in [
            "session.refresh(evt_tx)",
            "session.apply(&ins, &outs, evt_tx)",
            "session.idle(evt_tx)",
        ] {
            assert!(
                body.contains(shape),
                "manager_loop lost seam call `{shape}`"
            );
        }
    }

    // --- W9: the Windows MIDI seam (docs/WINDOWS-PORT.md) ------------------
    use super::{Evt, ManagerBackend};
    use crate::audio::EvtTx;

    #[test]
    fn w9_manager_routes_midi_cmd_to_the_session_hook() {
        let src = code(include_str!("mod.rs"));
        // Assert the CALL (unique-call-site marker, W8b pin lore).
        assert!(
            src.contains("Ok(Cmd::SetMidiInputs(sel)) => session.set_midi_inputs(&sel, evt_tx),"),
            "manager_loop does not route SetMidiInputs to the backend hook"
        );
        // The trait default is an empty no-op...
        assert!(
            src.contains(
                "fn set_midi_inputs(&mut self, _sel: &[String], _tx: &EvtTx) {}"
            ),
            "the ManagerBackend default hook changed shape"
        );
        // ...and JACK does NOT override it: Linux keeps its auto-connect
        // contract structurally, not just behaviorally.
        let jack = include_str!("jack.rs");
        assert!(
            !jack.contains("fn set_midi_inputs"),
            "JackSession must not override the no-op MIDI hook (Linux = JACK MIDI only)"
        );
        assert!(
            jack.contains("fn rescan_midi_sources"),
            "Linux auto-connect machinery vanished"
        );
        assert!(
            !jack.contains("midiin"),
            "the W9 bus must not touch the JACK path"
        );
    }

    /// Compile-time proof of the trait default: a session that does not
    /// implement `set_midi_inputs` must still be constructible — this test
    /// only fails to COMPILE if the default ever disappears.
    struct DefaultOnly;
    impl ManagerBackend for DefaultOnly {
        fn refresh(&mut self, _tx: &EvtTx) {}
        fn apply(&mut self, _ins: &[String], _outs: &[(String, u8)], _tx: &EvtTx) {}
        fn idle(&mut self, _tx: &EvtTx) {}
        fn teardown(&mut self) {}
    }

    #[test]
    fn w9_midi_hook_default_compiles_without_override() {
        let mut s = DefaultOnly;
        let (tx, _rx) = std::sync::mpsc::sync_channel::<Evt>(1);
        let tx = EvtTx(tx); // v251: ping-on-send sender
        s.set_midi_inputs(&["anything".into()], &tx); // no-op on every OS
    }

    #[test]
    fn w9_wasapi_rt_feeds_midi_before_the_handoff() {
        let wasapi = include_str!("wasapi.rs");
        let feed = wasapi
            .find("self.midi.drain_into(evs, midi_ts);")
            .expect("RT loop must drain the WinMM bus");
        let hand = wasapi
            .find("self.proc.process_block(n, evs, &io);")
            .expect("RT loop must hand off to the engine");
        assert!(feed < hand, "the bus must be drained BEFORE process_block");
        // Shared bus, not owned: RtCfg gets an Arc clone of the session's.
        assert!(wasapi.contains("midi: self.midi_q.clone(),"));
        assert!(wasapi.contains("midi_q: MidiInQueue::new(),"));
        // Windows overrides the hook; teardown closes devices before COM.
        assert!(wasapi
            .contains("fn set_midi_inputs(&mut self, sel: &[String], tx: &EvtTx) {"));
        let td = wasapi
            .find("fn teardown(&mut self) {")
            .expect("teardown missing");
        assert!(
            wasapi[td..].contains("self.midi_conns.clear()"),
            "WinMM devices must be closed on teardown"
        );
    }

    /// W12b: the stamps must reach the queue AND be converted before the
    /// engine hand-off (needles are the exact call literals — unique call
    /// sites, sabotage-verifiable).
    #[test]
    fn w12b_wasapi_spreads_stamps_into_the_block() {
        let wasapi = include_str!("wasapi.rs");
        // The midir callback forwards its µs timestamp (no more `_ts`).
        assert!(
            wasapi.contains("|ts, bytes, p| p.on_bytes(bytes, ts)"),
            "the WinMM timestamp must ride into the queue"
        );
        // Spread runs on the drained batch AFTER the drain and BEFORE the
        // hand-off, with the STREAM's clock.
        let feed = wasapi
            .find("self.midi.drain_into(evs, midi_ts);")
            .expect("drain call literal moved");
        let spread = wasapi
            .find("midiin::spread(evs, midi_ts, self.sr, n as u32);")
            .expect("RT loop must convert stamps to frame offsets");
        let hand = wasapi
            .find("self.proc.process_block(n, evs, &io);")
            .expect("RT loop must hand off to the engine");
        assert!(
            feed < spread && spread < hand,
            "spread sits between drain and hand-off"
        );
        // The scratch pair is cleared together — positional pairing by construction.
        assert!(wasapi.contains("evs.clear();\n        midi_ts.clear();"));
        // RtCfg gets the stream clock at construction (unique: `Mix.sr` is
        // passed positionally to Proc, only the RtCfg literal carries the
        // `sr:` label).
        assert!(wasapi.contains("sr: rstream.mix.sr,"));
    }

    #[test]
    fn w5_each_backend_builds_proc_once_and_shims_once() {
        // (backend files need no filter: their literals ARE the pinned shapes)
        let jack = include_str!("jack.rs");
        let wasapi = include_str!("wasapi.rs");
        assert_eq!(
            jack.matches("proc: new_proc(").count(),
            1,
            "jack builds new_proc once"
        );
        assert_eq!(
            wasapi.matches("proc: new_proc(").count(),
            1,
            "wasapi builds new_proc once"
        );
        // one process_block call site per shim (w4 pins guard the jack one)
        assert_eq!(
            wasapi
                .matches("self.proc.process_block(n, evs, &io);")
                .count(),
            1,
            "wasapi shim must hand off exactly once"
        );
        // each backend implements BlockIo
        assert!(jack.contains("impl crate::backend::BlockIo for JackIo"));
        assert!(wasapi.contains("impl crate::backend::BlockIo for WasapiIo"));
        // engine-side init exists ONLY in the shared builder
        let src = code(include_str!("mod.rs"));
        assert_eq!(
            src.matches("mix_l: Vec::new(),").count(),
            1,
            "Proc init duplicated"
        );
    }

    #[test]
    fn w5_e2e_suite_is_cfg_unix() {
        let e2e = include_str!("../../tests/e2e.rs");
        assert!(
            e2e.contains("#![cfg(not(windows))]"),
            "the live-JACK e2e suite must be cfg'd out on Windows"
        );
    }
}

/// W12a pins (WINDOWS-PORT): RT scheduling + device-loss auto-recovery in
/// the Windows backend. The pure decision table is pinned in `rt_recovery`
/// itself; these are source-wiring scans (the w5 pattern — every OS runs
/// them, red under sabotage of each seam).
#[cfg(test)]
mod w12a_tests {
    fn wasapi() -> String {
        include_str!("wasapi.rs").replace("\r\n", "\n")
    }

    #[test]
    fn w12a_rt_thread_boost_is_wired_once() {
        let src = wasapi();
        // Unique call-site marker (W8b pin lore): exactly one boost, at the
        // RT entry; both scheduling classes and the revert must be present.
        assert_eq!(src.matches("let _boost = boost_rt_thread();").count(), 1);
        for shape in [
            "AvSetMmThreadCharacteristicsW(w!(\"Pro Audio\")",
            "SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL)",
            "AvRevertMmThreadCharacteristics(*h)",
        ] {
            assert!(src.contains(shape), "boost machinery lost `{shape}`");
        }
    }

    #[test]
    fn w12a_wait_failed_guard_precedes_index_math() {
        // The pre-W12a bug: WAIT_FAILED - WAIT_OBJECT_0(0) is never None,
        // so a dead-handle wait busy-spun the RT loop and stored no fault.
        let src = wasapi();
        let wait = src
            .find("WaitForMultipleObjects(&handles")
            .expect("wait loop missing");
        let guard = src
            .find("if got == WAIT_FAILED")
            .expect("W12a: WAIT_FAILED guard missing");
        let math = src
            .find("let k = got.0 - WAIT_OBJECT_0.0;")
            .expect("index math missing");
        assert!(
            wait < guard && guard < math,
            "the dead-handle wait must be checked BEFORE the index arithmetic"
        );
        // the guard stores a fault and breaks — never falls through.
        // Whitespace-insensitive: rustfmt may wrap the store call.
        let win: String = src[guard..guard + 600]
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        assert!(
            win.contains("self.fault.store(rt_recovery::FAULT_DEVICE,Ordering::SeqCst);"),
            "guard must store the device-loss fault"
        );
    }

    #[test]
    fn w12a_fault_is_classified_at_every_error_exit() {
        let src = wasapi();
        // render + capture arms each store the CLASSIFIED code...
        assert_eq!(
            src.matches("self.fault.store(f.code, Ordering::SeqCst);")
                .count(),
            2
        );
        // ...from the one-HRESULT classifier (exact call-site shape: a bare
        // substring check sabotage-PASSES vacuously — proven this session).
        assert!(src.contains("let code = if e.code() == AUDCLNT_E_DEVICE_INVALIDATED {"));
        // The RT config receives the shared fault slot (Arc clone, w9-style).
        assert_eq!(src.matches("fault: self.fault.clone(),").count(), 1);
    }

    #[test]
    fn w12a_idle_asks_the_recovery_table() {
        let src = wasapi();
        let start = src
            .find("fn idle(&mut self, tx: &EvtTx) {")
            .expect("idle lost its recovery-aware signature");
        let end = start
            + src[start..]
                .find("fn set_midi_inputs")
                .expect("idle region end");
        let body = &src[start..end];
        for shape in [
            "self.fault.swap(rt_recovery::FAULT_NONE, Ordering::SeqCst)",
            "rt_recovery::plan(fault, self.last_patch.as_ref(), present, self.retry_budget)",
            "self.retry_budget = rt_recovery::RETRY_BUDGET",
            "self.retry_budget = self.retry_budget.saturating_sub(1)",
            "self.apply(&patch.0, &patch.1, tx)",
        ] {
            assert!(body.contains(shape), "idle recovery lost `{shape}`");
        }
    }

    #[test]
    fn w12a_apply_records_the_patch_silence_forgets_it() {
        let src = wasapi();
        assert_eq!(
            src.matches("self.last_patch = Some((ins.to_vec(), outs.to_vec()));")
                .count(),
            1
        );
        assert_eq!(
            src.matches("self.rt_spawn = Some(std::time::Instant::now());")
                .count(),
            1
        );
        // The clear lives in the ok_out == 0 branch (before the render
        // endpoint is resolved), not somewhere the recovery could hit.
        let silence = src[src.find("fn apply(&mut self").expect("apply missing")..]
            .split_once("let rid = out_map")
            .expect("silent path region")
            .0
            .to_string();
        assert!(silence.contains("self.last_patch = None;"));
        // the module itself is declared (needle split: this pin's text must
        // not self-match)
        assert!(include_str!("mod.rs").contains(concat!("mod rt_rec", "overy;")));
    }
}

/// v118 (card t_0bba9aaa): the Linux JACK path must NOTICE a dead server
/// and RECONNECT. The pure decision table is pinned in `rt_recovery`
/// itself (v118_jack_* there); these are the source-wiring scans — the
/// w12a/w5 pattern: OS-neutral text scans every suite runs, each red if
/// its seam gets sabotaged. `code()` strips comments so doc prose can
/// never satisfy a needle (the w12e active-call lesson).
#[cfg(test)]
mod v118_tests {
    fn code() -> String {
        include_str!("jack.rs")
            .replace("\r\n", "\n")
            .lines()
            .map(|l| l.split("//").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Whitespace-free window, w12a style: robust against wrapping.
    fn squish(src: &str, from: usize, len: usize) -> String {
        src[from..from + len]
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect()
    }

    #[test]
    fn v118_jack_shutdown_latches_death_flag() {
        // The jack crate registers jack_on_info_shutdown in activate_async
        // and surfaces it ONLY as NotificationHandler::shutdown; our
        // handler must implement it and latch the shared flag — the
        // primary (fast, ~1 idle tick) death signal.
        let src = code();
        let s = src
            .find("unsafe fn shutdown(&mut self")
            .expect("Notif::shutdown absent — server death is never noticed via the callback");
        // exactly one shutdown impl in the file
        assert_eq!(src[s + 1..].find("unsafe fn shutdown(&mut self"), None);
        let win = squish(&src, s, 400);
        assert!(
            win.contains("self.server_dead.store(true,Ordering::SeqCst);"),
            "shutdown must latch the death flag (no allocate, no block)"
        );
    }

    #[test]
    fn v118_jack_process_beats_the_liveness_counter() {
        // Backstop signal: the RT shim bumps a counter entering and leaving
        // every block (odd = inside, v1550); the idle tick's `jack_beat`
        // rule reads it. Exactly TWO bump sites, inside the ProcessHandler
        // impl (the RT entry), around the engine call.
        let src = code();
        assert_eq!(
            src.matches("self.liveness.fetch_add(1, Ordering::Relaxed);")
                .count(),
            2
        );
        let impl_at = src
            .find("impl ProcessHandler for JackProc {")
            .expect("shim missing");
        let bump = src
            .find("self.liveness.fetch_add")
            .expect("no liveness bump");
        let proc_at = src[impl_at..]
            .find("fn process(")
            .map(|o| impl_at + o)
            .expect("process missing");
        assert!(bump > proc_at, "liveness bump must live inside process()");
        let engine = src
            .find("self.proc.process_block(n, &mut evs, &io);")
            .expect("engine call missing");
        let exit_bump = src
            .rfind("self.liveness.fetch_add")
            .expect("no exit bump");
        assert!(
            bump < engine && engine < exit_bump,
            "the beats must bracket the engine call"
        );
    }

    #[test]
    fn v118_jack_idle_asks_the_loss_table() {
        // The manager idle hook: liveness check -> mourn (once) -> step
        // the reconnect table -> rebuild. Same wiring contract shape as
        // w12a_idle_asks_the_recovery_table.
        let src = code();
        let start = src
            .find("fn idle(&mut self, tx: &EvtTx) {")
            .expect("idle lost its recovery-aware body");
        let end = start
            + src[start..]
                .find("fn teardown")
                .expect("idle region end");
        let body = &src[start..end];
        for shape in [
            "rt_recovery::jack_beat(&mut self.loss, ticks, now)",
            "self.mourn(now, tx)",
            "rt_recovery::jack_loss_step(&mut self.loss, now)",
            "self.rebuild(now, tx)",
            // the pre-existing duty must survive: MIDI rescan on the live path
            "rescan_midi_sources(c.as_client(), tx, midi_sources)",
        ] {
            assert!(body.contains(shape), "idle recovery lost `{shape}`");
        }
        // Exactly one death transition per tick pass.
        assert_eq!(src.matches("self.mourn(now, tx)").count(), 1);
    }

    // ---- v224 (OPT-R2 core): port-registration storm coalescing. ----
    // Sweep opt-sweep-20261130-core #1: every port/client registration
    // notification used to run a FULL remote-port enumeration on JACK's
    // notify thread (and, on the hidden-clients cache expiry, spawn
    // pactl + 2× pw-cli). New law: notify thread only marks `ports_dirty`;
    // the manager's idle tick drains it into ONE full Evt::Ports.

    #[test]
    fn v224_notify_path_only_marks_dirty() {
        let src = code();
        let start = src
            .find("impl NotificationHandler for Notif {")
            .expect("Notif impl lost");
        // The two registration handlers are the region from the impl head
        // to `fn xrun` (everything below xrun is out of scope).
        let end = start + src[start..].find("fn xrun").expect("xrun region end");
        let body = &src[start..end];
        // Old contract FORBIDDEN on the notify thread: no enumeration, no
        // process-spawning cache, no direct push helper. (code() strips
        // `//` comments, so a commented-out call can never satisfy the
        // presence half below — and never trips these either.)
        for banned in [
            "send_ports_try",
            "enumerate_visible_ports",
            "hidden_clients_cached",
        ] {
            assert!(!body.contains(banned), "notify thread `{banned}` is back");
        }
        // New contract: exact active-form store, exactly one per handler.
        assert_eq!(
            body.matches("self.ports_dirty.store(true, Ordering::Relaxed);")
                .count(),
            2
        );
    }

    #[test]
    fn v224_idle_drains_dirty_flag_with_full_list() {
        let src = code();
        let start = src
            .find("fn idle(&mut self, tx: &EvtTx) {")
            .expect("idle lost its recovery-aware body");
        let end = start + src[start..].find("fn teardown").expect("idle region end");
        let body = &src[start..end];
        // Exact-form conditional swap: the `if` prefix makes the v216
        // `if false && <swap>` sabotage a MISS, not a vacuous pass.
        assert_eq!(
            body.matches("if ports_dirty.swap(false, Ordering::Relaxed) {")
                .count(),
            1
        );
        // The drain body is a FULL manager-thread send (the same seam
        // `refresh` uses), inside the drain block.
        let d = body
            .find("if ports_dirty.swap(false, Ordering::Relaxed) {")
            .unwrap();
        assert!(
            body[d..].contains("send_ports(c.as_client(), tx);"),
            "port drain no longer sends the full list"
        );
        // Placement law: the drain lives in the ALIVE block — after the
        // live MIDI rescan, before the death transition. (A drain moved
        // into the dead path would never push while audio is healthy.)
        let drain = d;
        let rescan = body
            .find("rescan_midi_sources(c.as_client(), tx, midi_sources);")
            .expect("live MIDI rescan vanished");
        let mourn = body.find("self.mourn(now, tx);").expect("mourn vanished");
        assert!(
            rescan < drain && drain < mourn,
            "port drain left the alive path"
        );
    }

    #[test]
    fn v224_send_ports_try_retired() {
        // The whole-file sweep: the notify-thread push helper must not
        // resurrect under its old name (zero occurrences in jack.rs).
        assert_eq!(code().matches("send_ports_try").count(), 0);
    }

    #[test]
    fn v224_dirty_slot_single_origin() {
        let src = code();
        // Single-slot plumbing (liveness/server_dead idiom): exactly one
        // Arc origin in run()...
        assert_eq!(
            src.matches("let ports_dirty = Arc::new(AtomicBool::new(false));")
                .count(),
            1
        );
        // ...three struct fields (JackSession + RecoverCtx + Notif),
        assert_eq!(src.matches("ports_dirty: Arc<AtomicBool>,").count(), 3);
        // ...two clone hand-offs: run() hands the slot to the rebuild
        // context, bring_up re-hands it to every fresh Notif (first boot
        // + every rebuild go through that ONE construction site).
        assert_eq!(
            src.matches("ports_dirty: ports_dirty.clone(),").count(),
            2
        );
        // ...and exactly the two notify-side stores as writers (the idle
        // drain is counted by the pin above).
        assert_eq!(
            src.matches("ports_dirty.store(true, Ordering::Relaxed);").count(),
            2
        );
    }

    #[test]
    fn v118_jack_user_gets_exactly_one_message_per_stage() {
        // Status-line contract (R2/R3): one death announcement, one
        // recovery echo, one give-up line, one queued-apply echo — each
        // literal appears exactly ONCE in the backend, so no code path
        // can spam or silently skip it.
        let src = code();
        for phrase in [
            "JACK server lost",
            "Audio thread blocked",
            "JACK server recovered",
            "reconnect attempts stopped",
            "port selection queued for the next reconnect",
        ] {
            assert_eq!(
                src.matches(phrase).count(),
                1,
                "status phrase `{phrase}` must appear exactly once"
            );
        }
        // The death announcement is an Evt::Error carrying that phrase,
        // sent from mourn (the transition fn) — not from a per-tick arm.
        let m = src
            .find("fn mourn(&mut self, now: u64, tx: &EvtTx)")
            .expect("mourn missing");
        let win = squish(&src, m, 1200);
        assert!(
            win.contains("Evt::Error(msg)") || win.contains("Evt::Error(msg.into())"),
            "mourn must announce via Evt::Error"
        );
        assert!(
            win.contains("clear_all_callbacks"),
            "mourn must disarm callbacks before dropping the dead client"
        );
        assert!(
            win.contains("self.loss=rt_recovery::JackLoss::new(now)"),
            "mourn must open a fresh loss event (full budget)"
        );
    }

    #[test]
    fn v118_jack_bootstrap_single_entry() {
        // R6: ONE bootstrap for boot and every rebuild — the reconnect
        // can never drift from the initial path. Unique-call-site counts
        // (the w12a/w5 idiom), comment-stripped so doc prose cannot
        // satisfy them.
        let src = code();
        assert_eq!(
            src.matches("Client::new(CLIENT_NAME").count(),
            1,
            "bootstrap consolidated: exactly one jack client creation site"
        );
        assert_eq!(
            src.matches("bring_up(").count(),
            3,
            "bring_up defined once, called from run() and rebuild()"
        );
        // The Ready/ports announcement is likewise shared (boot + rebuild
        // report identically), and the SR push lives ONLY in bring_up.
        assert_eq!(src.matches("Evt::Ready").count(), 1);
        assert_eq!(src.matches("engine.set_sample_rate(sr)").count(), 1);
        // Boot failure wording byte-preserved (the W5/W12f UX contract).
        for shape in [
            "No JACK/PipeWire-JACK server available",
            "failed to register input slot in",
            "failed to register output slot out",
            "failed to create MIDI input port",
            "failed to activate JACK client",
        ] {
            assert!(src.contains(shape), "boot failure wording lost: `{shape}`");
        }
        assert_eq!(
            src.matches("return ManagerExit::Unavailable").count(),
            3,
            "dll guard + NoServer + Setup park (setup sites folded into bring_up)"
        );
    }

    #[test]
    fn v118_jack_dead_session_plumbing_is_dead_safe() {
        // R5: once a dead client is REACHABLE (client == None while the
        // loop still runs), every hook must survive it. teardown once
        // panicked its expect() on this path.
        let src = code();
        let t = src
            .find("fn teardown(&mut self) {")
            .expect("teardown missing");
        let t_end = t + src[t..].find("struct RawPorts").expect("teardown region end");
        let body = &src[t..t_end];
        assert!(
            body.contains("if let Some(client) = self.client.take()"),
            "teardown must tolerate an already-dead client (no expect-panic)"
        );
        assert!(
            !body.contains("self.client()"),
            "teardown must not call the expect() accessor before the take"
        );
        let r = src
            .find("fn refresh(&mut self, tx: &EvtTx) {")
            .expect("refresh missing");
        let r_end = r + src[r..].find("fn apply(").expect("refresh region end");
        let rbody = &src[r..r_end];
        assert!(
            rbody.contains("if let Some(c) = &self.client"),
            "refresh must be a no-op while the client is dead"
        );
        assert!(!rbody.contains("self.client()"), "same expect trap");
        // R4/R5: apply remembers the desired patch (single site) and a
        // dead-but-recoverable session rearms the table instead of
        // erroring at the user.
        assert_eq!(
            src.matches("self.desired = Some((ins.to_vec(), outs.to_vec()));")
                .count(),
            1
        );
        let a = src.find("fn apply(&mut self").expect("apply missing");
        let a_end = a + src[a..].find("fn idle").expect("apply region end");
        let abody = &src[a..a_end];
        assert!(
            abody.contains("rt_recovery::jack_rearm(&mut self.loss, now);"),
            "a user Apply while dead must rearm the reconnect table"
        );
    }

    #[test]
    fn v118_jack_rebuild_restores_live_state() {
        // R4: success path rewires EVERYTHING through the new client:
        // patch bookkeeping + RT masks reset, replay through the real
        // apply seam, Ready/ports re-announced, table revived. Failure
        // path classifies the stage (absent vs refusing) for the budget.
        let src = code();
        let r = src
            .find("fn rebuild(&mut self, now: u64, tx: &EvtTx)")
            .expect("rebuild missing");
        let r_end = r
            + src[r..]
                .find("impl ManagerBackend for JackSession")
                .expect("rebuild region end");
        let body = squish(&src, r, r_end - r);
        for shape in [
            "self.client=Some(active)",
            "announce_live(self.client(),tx)",
            "letticks=self.liveness.load(Ordering::Relaxed);rt_recovery::jack_revive(&mutself.loss,ticks,now)",
            "self.cur_in=vec![None;MAX_SLOTS];",
            "self.cur_out=vec![None;MAX_SLOTS];",
            "self.mask_in.store(0,Ordering::Relaxed);",
            "self.mask_out_l.store(0,Ordering::Relaxed);",
            "self.mask_out_r.store(0,Ordering::Relaxed);",
            "self.apply(&i,&o,tx)",
            "rt_recovery::jack_rebuild_failed(&mutself.loss,false,now)",
            "rt_recovery::jack_rebuild_failed(&mutself.loss,true,now)",
        ] {
            assert!(body.contains(shape), "rebuild lost `{shape}`");
        }
    }
}

/// W12f structural + logic pins (WINDOWS-PORT): native JACK on Windows.
/// Pure decision cores (backend resolution, DLL discovery path logic) run
/// on EVERY OS; OS-gated pins run where they apply; source scans lock the
/// dispatch shapes (same style as the w5 family).
#[cfg(test)]
mod w12f_tests {
    use super::w4_tests::code;

    #[test]
    fn w12f_resolve_backend_matrix() {
        use super::resolve_backend;
        use super::BackendKind::*;
        // auto: native JACK iff discovered; else the shipped WASAPI.
        assert_eq!(resolve_backend(None, "auto", true), Jack);
        assert_eq!(resolve_backend(None, "auto", false), Wasapi);
        // Explicit words win over discovery. Explicit "jack" WITHOUT a DLL
        // stays Jack on purpose — jack::run then reports the missing DLL
        // (Evt::Unavailable) instead of silently switching backends.
        assert_eq!(resolve_backend(None, "jack", false), Jack);
        assert_eq!(resolve_backend(None, "wasapi", true), Wasapi);
        // Junk/empty cfg words behave like auto; case/whitespace tolerant.
        assert_eq!(resolve_backend(None, "", true), Jack);
        assert_eq!(resolve_backend(None, "nonsense", false), Wasapi);
        assert_eq!(resolve_backend(None, " WASAPI ", false), Wasapi);
        // Env beats config; a BLANK env means "not set", not "auto".
        assert_eq!(resolve_backend(Some("wasapi"), "jack", true), Wasapi);
        assert_eq!(resolve_backend(Some("JACK"), "wasapi", false), Jack);
        assert_eq!(resolve_backend(Some("  "), "wasapi", true), Wasapi);
    }

    #[test]
    fn w12f_dll_pick_prefers_override_then_dirs_then_requires_exact_name() {
        use super::jack::dll::pick;
        let root = std::env::temp_dir().join(format!("sp-w12f-pick-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (a, b, ov) = (root.join("pathA"), root.join("pathB"), root.join("custom"));
        for d in [&a, &b, &ov] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(a.join("libjack64.dll"), b"x").unwrap();
        std::fs::write(b.join("libjack64.dll"), b"x").unwrap();
        std::fs::write(ov.join("libjack64.dll"), b"x").unwrap();
        std::fs::write(ov.join("jack.dll"), b"x").unwrap();

        // No override: first DIRECTORY in search order wins.
        assert_eq!(
            pick(None, &[a.clone(), b.clone()], "libjack64.dll").as_deref(),
            Some(a.join("libjack64.dll").as_path())
        );
        // Override wins even while dirs also carry the DLL.
        assert_eq!(
            pick(
                Some(ov.join("libjack64.dll").as_path()),
                std::slice::from_ref(&a),
                "libjack64.dll"
            )
            .as_deref(),
            Some(ov.join("libjack64.dll").as_path())
        );
        // A WRONG-NAME override is rejected (jack-sys dlopens the bare
        // JACK_LIB name; an odd file name could never resolve back) and
        // the scan proceeds normally...
        assert_eq!(
            pick(
                Some(ov.join("jack.dll").as_path()),
                std::slice::from_ref(&a),
                "libjack64.dll"
            )
            .as_deref(),
            Some(a.join("libjack64.dll").as_path()),
            "wrong-named override must not hijack the scan"
        );
        // ...which with no candidate dirs yields nothing.
        assert_eq!(
            pick(Some(ov.join("jack.dll").as_path()), &[], "libjack64.dll"),
            None
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn w12f_jack_dirs_covers_installer_layouts_sorted() {
        use super::jack::dll::jack_dirs_in;
        let root = std::env::temp_dir().join(format!("sp-w12f-pf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for d in ["Jack", "Jack2", "jacktools", "NotJack"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(root.join("jackfile"), b"x").unwrap(); // jack*-NAMED FILE: not a dir

        let dirs = jack_dirs_in(&root);
        // Every Jack* DIR contributes itself + lib64 + bin + lib.
        assert_eq!(dirs.len(), 4 * 3, "3 Jack* dirs x 4 candidates");
        assert!(dirs.contains(&root.join("Jack").join("lib64")));
        assert!(dirs.contains(&root.join("Jack2").join("bin")));
        assert!(dirs.contains(&root.join("jacktools").join("lib")));
        assert!(!dirs.iter().any(|d| d.starts_with(root.join("NotJack"))));
        assert!(!dirs.iter().any(|d| d == &root.join("jackfile")));
        // Deterministic: roots sorted (b before lower-case).
        assert_eq!(dirs[0], root.join("Jack"));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn w12f_backend_choice_shape_is_pinned_in_the_spawn_point() {
        let src = code(include_str!("mod.rs"));
        // Exactly two spawn points: Linux dispatches jack directly; the
        // Windows twin resolves first and can reach BOTH backends.
        assert_eq!(src.matches(concat!("fn run_", "backend")).count(), 2);
        let first = src.find(concat!("fn run_", "backend")).unwrap();
        let second = src[first + 1..]
            .find(concat!("fn run_", "backend"))
            .unwrap()
            + first
            + 1;
        let body_at = |from: usize| {
            let rest = &src[from..];
            &rest[..rest.find("\n}").unwrap() + 2]
        };
        let lin = body_at(first);
        assert!(
            lin.contains(concat!("jack::", "run")),
            "Linux still dispatches jack directly"
        );
        assert!(
            !lin.contains("resolve_backend"),
            "Linux resolves nothing (byte-inert)"
        );
        assert!(
            !lin.contains(concat!("dll::fou", "nd")),
            "Linux never consults DLL discovery"
        );
        let win = body_at(second);
        assert!(
            win.contains("resolve_backend("),
            "Windows resolves the backend"
        );
        assert!(
            win.contains("SLOOPER_AUDIO_BACKEND"),
            "env override wired at spawn"
        );
        assert!(
            win.contains(concat!("jack::dll::", "found")),
            "discovery feeds the choice"
        );
        assert!(win.contains(concat!("jack::", "run")) && win.contains("wasapi::run"));
    }

    #[test]
    fn w12f_windows_jack_run_guards_missing_dll_before_any_call() {
        let jack = code(include_str!("jack.rs"));
        let guard = jack
            .find(concat!("if dll::found().is_none", "()"))
            .expect("W12f missing-DLL guard absent from jack::run");
        assert!(
            jack[..guard].trim_end().ends_with("#[cfg(windows)]"),
            "the guard must be Windows-only (Linux path byte-identical)"
        );
        let open = jack.find("Client::new(").expect("Client::new missing");
        assert!(guard < open, "guard must precede the FIRST jack-sys entry");
        let seg = &jack[guard..open];
        assert!(
            seg.contains("Evt::Unavailable"),
            "missing DLL reports honestly, never panics"
        );
        assert!(
            seg.contains("SLOOPER_JACK_DLL"),
            "the hint names the override switch"
        );
    }

    /// The jack-sys lazy loader panics when the bare name fails to load,
    /// so discovery (NOT jack-sys) must be the first thing to touch the
    /// DLL — pinned by construction: nothing in `dll` calls into the jack
    /// crate except the `JACK_LIB` name constant.
    #[test]
    fn w12f_discovery_never_calls_into_jack_sys() {
        let jack = code(include_str!("jack.rs"));
        let dll = &jack[jack.find("pub mod dll {").expect("dll module missing")..];
        assert!(
            !dll.contains("Client::new"),
            "discovery must not open JACK clients"
        );
        assert!(
            !dll.contains("jack_client_open("),
            "discovery must not CALL jack symbols, only look them up"
        );
    }

    /// W12f (Windows CI): a file named like the jack lib that is not a PE
    /// must fail validation and the discovery scan — the runner has no
    /// jack, so the honest outcome is "no native JACK", WASAPI stays.
    #[cfg(windows)]
    #[test]
    fn w12f_garbage_dll_is_rejected_not_loaded() {
        use super::jack::dll::{discover, validate};
        let root = std::env::temp_dir().join(format!("sp-w12f-junk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let junk = root.join(super::jack::dll::dll_name());
        std::fs::write(&junk, b"not a PE image, certainly not jack").unwrap();
        assert!(!validate(&junk), "a text file must not pass as a JACK lib");
        assert!(
            discover(Some(junk.as_os_str())).is_none(),
            "an explicit garbage override must not be forced through"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    /// Linux inertness: discovery is a no-op (JACK is THE backend), and
    /// the Linux suite's `found()` stub agrees with the selector.
    #[cfg(not(windows))]
    #[test]
    fn w12f_linux_discovery_is_a_noop() {
        assert!(
            super::jack::dll::found().is_none(),
            "Linux never discovers anything — JACK is THE backend"
        );
    }
}

// W12g (WINDOWS-PORT): hot backend swap — the receiving end of
// `Cmd::SwitchBackend` and the shape of the Windows switch loop. The
// manager loop itself is OS-neutral, so its verdict behavior is proven
// RIGHT HERE on Linux; the Windows-only plumbing is source-pinned and
// exercised by the windows-native job.
#[cfg(test)]
mod w12g_tests {
    use super::*;
    use super::w4_tests::code;
    use super::tests::{v117_proc, v48_reg, QUARTER_SRC};

    /// The park verdict comes back with its payload. OS-neutral proof of
    /// the Windows hot-swap's receiving end: a parked loop (NullSession)
    /// survives an idle tick (no busy-spin, no events) and switches out.
    #[test]
    fn w12g_parked_loop_is_alive_quiet_and_switches_out() {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (evt_tx, evt_rx) = mpsc::sync_channel::<Evt>(8);
        let evt_tx = EvtTx(evt_tx); // v251: ping-on-send sender
        let engine = Arc::new(Engine::new());
        // Let the 250 ms idle tick fire at least once before switching:
        // proves the park services the queue instead of spinning or dying.
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(320));
            let _ = cmd_tx.send(Cmd::SwitchBackend(BackendKind::Jack));
        });
        let exit = manager_loop(&cmd_rx, &evt_tx, &engine, 48_000, &mut NullSession);
        assert_eq!(exit, ManagerExit::Switch(BackendKind::Jack));
        assert!(
            evt_rx.try_recv().is_err(),
            "a parked slooper touches no device and sends no events"
        );
    }

    /// Quit-class hygiene in the park: device commands are ignored without
    /// inventing events, and Quit leaves with `ManagerExit::Quit` (the
    /// Windows loop then drops the thread exactly like the pre-W12g one).
    #[test]
    fn w12g_park_ignores_device_cmds_and_quit_leaves() {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (evt_tx, evt_rx) = mpsc::sync_channel::<Evt>(8);
        let evt_tx = EvtTx(evt_tx); // v251: ping-on-send sender
        let engine = Arc::new(Engine::new());
        cmd_tx.send(Cmd::Refresh).unwrap();
        cmd_tx
            .send(Cmd::Apply {
                ins: vec!["ghost".into()],
                outs: vec![("ghost".into(), 3)],
            })
            .unwrap();
        cmd_tx.send(Cmd::Quit).unwrap();
        let exit = manager_loop(&cmd_rx, &evt_tx, &engine, 48_000, &mut NullSession);
        assert_eq!(exit, ManagerExit::Quit);
        assert!(evt_rx.try_recv().is_err(), "NullSession is a no-op session");
    }

    /// Immediate (pre-idle) switch returns the verdict without waiting:
    /// a Settings pick lands on the dispatch loop within one recv.
    #[test]
    fn w12g_switch_verdict_lands_immediately() {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (evt_tx, _evt_rx) = mpsc::sync_channel::<Evt>(8);
        let evt_tx = EvtTx(evt_tx); // v251: ping-on-send sender
        let engine = Arc::new(Engine::new());
        cmd_tx
            .send(Cmd::SwitchBackend(BackendKind::Wasapi))
            .unwrap();
        let t0 = std::time::Instant::now();
        let exit = manager_loop(&cmd_rx, &evt_tx, &engine, 48_000, &mut NullSession);
        assert_eq!(exit, ManagerExit::Switch(BackendKind::Wasapi));
        assert!(t0.elapsed() < std::time::Duration::from_millis(200));
    }

    /// Shape pins: manager_loop gained the verdict; the Linux dispatch
    /// twin stays inert (no park, no switch machinery, verdict discarded);
    /// the Windows twin runs the loop over BOTH backends and parks.
    #[test]
    fn w12g_verdict_plumbing_is_shape_pinned() {
        let src = code(include_str!("mod.rs"));
        let start = src.find("fn manager_loop(").expect("manager_loop missing");
        let body = &src[start..start + src[start..].find("fn clamp_loop_region(").unwrap()];
        assert!(
            body.contains("-> ManagerExit"),
            "manager_loop lost its verdict"
        );
        assert!(body.contains("Cmd::SwitchBackend(kind)"));
        assert!(body.contains("ManagerExit::Switch(kind)"));

        let sites: Vec<usize> = src
            .match_indices("fn run_backend")
            .map(|(i, _)| i)
            .collect();
        assert_eq!(sites.len(), 2, "still exactly two run_backend twins");
        let body_at = |from: usize| {
            let rest = &src[from..];
            &rest[..rest.find("\n}").unwrap() + 2]
        };
        let lin = body_at(sites[0]);
        assert!(
            lin.contains("jack::run") && lin.contains("let _ ="),
            "Linux dispatches jack and DISCARDS the verdict"
        );
        for banned in ["resolve_backend", "NullSession", "ManagerExit::Switch"] {
            assert!(
                !lin.contains(banned),
                "Linux dispatch must stay inert: {banned}"
            );
        }
        let win = body_at(sites[1]);
        for shape in [
            "loop {",
            "ManagerExit::Quit => return",
            "ManagerExit::Switch(next)",
            "ManagerExit::Unavailable",
            "manager_loop(&cmd_rx, &evt_tx, &engine, sr, &mut NullSession)",
            "jack::run(",
            "wasapi::run(",
            "jack::dll::found()",
            "resolve_backend(",
        ] {
            assert!(win.contains(shape), "Windows switch loop lost `{shape}`");
        }
    }

    /// Both backends: the null-audio path still LEAVES (`Quit` — headless
    /// tests see the identical thread death they always did), every
    /// honest-failure path PARKS (`Unavailable`, after Evt::Unavailable).
    #[test]
    fn w12g_backend_run_verdicts_pinned() {
        let jack = code(include_str!("jack.rs"));
        let nul = jack
            .find("null audio (SLOOPER_NULL_AUDIO)")
            .expect("null-audio path gone");
        assert!(
            jack[nul..nul + 120].contains("return ManagerExit::Quit"),
            "null audio must still QUIT the thread (no park)"
        );
        assert_eq!(
            jack.matches("return ManagerExit::Unavailable").count(),
            3,
            "jack honest-failure parks: dll guard + no-server + setup-refusal \
             (v118: the per-registration sites folded into bring_up's verdict)"
        );
        let was = code(include_str!("wasapi.rs"));
        let nul = was
            .find("null audio (SLOOPER_NULL_AUDIO)")
            .expect("null-audio path gone");
        assert!(was[nul..nul + 120].contains("return ManagerExit::Quit"));
        assert!(
            was.contains("return ManagerExit::Unavailable"),
            "COM failure must park"
        );
    }

    /// The GUI-facing helper: resolves exactly like startup dispatch
    /// (env > explicit > auto+discovery) and only ever sends on Windows.
    #[test]
    fn w12g_switch_backend_helper_shape() {
        let src = code(include_str!("mod.rs"));
        let sw = &src[src
            .find("pub fn switch_backend")
            .expect("switch_backend helper gone")..];
        let sw = &sw[..sw.find("\n    }").unwrap() + 2];
        assert!(sw.contains("cfg!(windows)"), "Linux must stay send-inert");
        assert!(
            sw.contains("resolve_backend("),
            "must mirror startup resolution"
        );
        assert!(sw.contains("SLOOPER_AUDIO_BACKEND"));
        assert!(sw.contains("jack::dll::found()"));
        assert!(sw.contains("Cmd::SwitchBackend(kind)"));
    }

    /// v63 (user bug: "sample edits show in the GUI but playback never
    /// changes"): the RT/offline mix reads the LATEST pushed asset table,
    /// not the one first installed. Same clip, same arrangement — a
    /// `set_project` swap must be audible on the very next render. This
    /// is the engine half of the contract the GUI satisfies by pushing
    /// after every sample edit (`se_apply`).
    #[test]
    fn v63_engine_playback_reads_pushed_table() {
        let fwd: Arc<[f32]> = Arc::from(vec![0.1f32, 0.2, 0.3, 0.4]);
        let rev: Arc<[f32]> = Arc::from(vec![0.4f32, 0.3, 0.2, 0.1]);
        let mut arr = Arrangement::new();
        arr.insert(0, 0, crate::arrange::Clip::new(0, 0));
        let e = Engine::new();
        e.set_sample_rate(48_000);
        e.set_project(Arc::new(vec![fwd.clone()]), Arc::new(arr.clone()), 4);
        let out1 = e.render_project().expect("clip renders");
        e.set_project(Arc::new(vec![rev.clone()]), Arc::new(arr), 4);
        let out2 = e.render_project().expect("clip still renders");
        assert!(
            (out1[0] - 0.1).abs() < 1e-6 && (out1[3] - 0.4).abs() < 1e-6,
            "first table plays: got {:?} {:?}",
            &out1[..4],
            &out2[..4]
        );
        assert!(
            (out2[0] - 0.4).abs() < 1e-6 && (out2[3] - 0.1).abs() < 1e-6,
            "the SWAPPED table plays (this is the v63 bug's engine half)"
        );
    }

    /// v63: the push seam is honest — `Backend::cmd` counts exactly the
    /// `SetProject` commands (the headless pins watch this counter because
    /// under SLOOPER_NULL_AUDIO the manager thread is gone and
    /// `engine.assets()` can never show a command landing).
    #[test]
    fn v63_backend_counts_set_project_pushes() {
        let b = Backend::start();
        // Drain the startup event noise; we only care about the counter.
        let base = b.set_project_pushes.load(Ordering::Relaxed);
        b.cmd(Cmd::SetLoop(false));
        assert_eq!(b.set_project_pushes.load(Ordering::Relaxed), base, "other cmds do not tick");
        b.cmd(Cmd::SetProject {
            assets: Arc::new(Vec::new()),
            arr: Arc::new(crate::arrange::Arrangement::new()),
            len: 0,
        });
        assert_eq!(b.set_project_pushes.load(Ordering::Relaxed), base + 1, "SetProject ticks once");
    }

    /// v80 (TS-005): a muted slot is a real offline pass-through — the
    /// render must mirror the live mix byte-identically (export identity
    /// rule) — and the mute flag rides the published fx table.
    #[test]
    fn v80_offline_bypass_identity_and_table() {
        // QUARTER_SRC is the negative control: an UN-muted render must
        // visibly move, else the identity proves nothing.
        let (reg, dir) = v48_reg("v80quarter", "v80quarter", QUARTER_SRC);
        let desc = reg.desc("v80quarter").unwrap().clone();
        let mk_slot = |bypass: bool| {
            FxSlot::scripted(
                reg.create_instance("v80quarter", 48000.0, &[]).unwrap(),
                desc.clone(),
            )
            .with_bypass(bypass)
        };
        let e = Engine::new();
        let inp: Vec<f32> = vec![0.8f32; 2048];
        // Muted: byte-identical pass-through.
        let chain_on = TrackFx {
            slots: Arc::new(vec![mk_slot(true)]),
        };
        let mut buf = inp.clone();
        run_chain_over(&chain_on, 48000, &mut buf, &offline_sync(&e, 48000, 0), &[], &[]);
        assert!(
            buf.iter().all(|v| (*v - 0.8).abs() < 1e-6),
            "a muted slot must pass audio through untouched; got {buf:?}"
        );
        // Same chain, un-muted: the effect DOES move the signal (contrast
        // — without it the identity assert above could pass vacuously).
        let chain_off = TrackFx {
            slots: Arc::new(vec![mk_slot(false)]),
        };
        let mut buf2 = inp.clone();
        run_chain_over(&chain_off, 48000, &mut buf2, &offline_sync(&e, 48000, 0), &[], &[]);
        assert!(
            (buf2[1000] - 0.2).abs() < 1e-4,
            "un-muted quarter-gain renders 0.2 from 0.8; got {}",
            buf2[1000]
        );
        // The flag rides the published table (what the RT refresh reads).
        e.set_track_fx(0, chain_off);
        assert!(!e.fx_table()[0].slots[0].bypass, "table carries un-muted");
        e.set_track_fx(1, chain_on);
        assert!(e.fx_table()[1].slots[0].bypass, "table carries the mute");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v115_target_parser_grammar() {
        use super::{parse_plugin_target, PluginTarget};
        assert_eq!(parse_plugin_target("fx:0:1"), Some(PluginTarget::Fx(0, 1)));
        assert_eq!(parse_plugin_target("fx:12:3"), Some(PluginTarget::Fx(12, 3)));
        assert_eq!(parse_plugin_target("synth:7"), Some(PluginTarget::Synth(7)));
        // v115 neutralization sentinel: never routable, never a false
        // auto-miss either (parse fails => the pass ignores it).
        assert_eq!(parse_plugin_target("fx:gone:0"), None);
        assert_eq!(parse_plugin_target("fx:1"), None);
        assert_eq!(parse_plugin_target("fx:a:b"), None);
        assert_eq!(parse_plugin_target("track.vol"), None);
        assert_eq!(parse_plugin_target("synth:1x"), None);
    }

    // ==== v150 (card t_3911ce56): MIDI dispatch / byte-map single-source ====

    /// This module's source with comment lines (`//`, `///`) stripped — a
    /// needle surviving only in lore comments must not feed the counts
    /// (v12e lesson), and the pin's own literals are split with `concat!`
    /// (v148 lesson) so the test text contributes no occurrence.
    fn v150_active_src() -> String {
        let src = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/audio/mod.rs"
        ))
        .expect("module source readable");
        src.lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The scripted-instrument dispatch match + scan loop must exist ONCE
    /// (apply_script_event / drive_script_events); every RT drain — offline
    /// bounce, owner-map, v46 poly-lane, audition-copy, pseudo-slot — must
    /// call the shared driver. A 6th hand-rolled window, or a drain that
    /// diverges from the helper, trips this pin.
    #[test]
    fn v150_script_dispatch_window_appears_once() {
        let src = v150_active_src();
        assert_eq!(
            src.matches(concat!("inst.", "poly_at(ch, d1, d2)")).count(),
            1,
            "the MPE dispatch arm must live only in apply_script_event"
        );
        assert_eq!(
            src.matches(concat!("drive_", "script_events(inst")).count(),
            2,
            "v361: the offline bounce + prime_drive_script (the single wrapper the \
             four live/audition drains route through — v361_render_legs_use_shared_helpers \
             pins those four call sites) are the only direct driver calls"
        );
        assert_eq!(
            src.matches(concat!("ev[i].0 == ", "raw")).count(),
            1,
            "the raw-offset scan guard must live only in drive_script_events"
        );
    }

    /// The 6-arm VST byte-mapping must exist ONCE (midi3_raw) with all
    /// live drains staging through it. v158 (card t_6be29eaa) closed the
    /// last exception: `render_midi_vst` (offline bounce) used to carry a
    /// legacy 4-arm matcher whose missing kind-4/5 arms fired ghost notes
    /// on export — it now calls midi3_raw too, so 0x90 counts exactly 1
    /// and the call sites are one definition + five.
    #[test]
    fn v150_vst_byte_map_window_appears_once() {
        let src = v150_active_src();
        assert_eq!(
            src.matches(concat!("0xA0 ", "| ch & 0x0F")).count(),
            1,
            "per-note aftertouch staging must live only in midi3_raw"
        );
        assert_eq!(
            src.matches(concat!("0xE0 ", "| ch & 0x0F")).count(),
            2,
            "bend staging must live only in midi3_raw (v167: arm 5 roll + \
             arm 7 offset-binary curve are the two sanctioned siblings)"
        );
        assert_eq!(
            src.matches(concat!("mi", "di3_raw(")).count(),
            19,
            "one definition + twelve emits inside stage_edo (v164 dispatch \
             arms + v400 tune carrier + v416 voice-rotation emits) + the \
             curve_wire wrapper + five v167 wire-law pin sites (v164: the \
             EDO pass owns every mapper call; feed sites call only the \
             wrapper)"
        );
        assert_eq!(
            src.matches(concat!("0x90 ", "| ch & 0x0F")).count(),
            1,
            "note-on staging lives only in midi3_raw (v158 retired the legacy matcher)"
        );
    }

    /// drive_script_events drives a REAL loop: the inter-event gap and the
    /// tail render audio (a broken gap renderer would go silent against the
    /// silent negative control), nothing sounds before the note-on, events
    /// at/past the window end dispatch without OOB or a spin, and MPE kinds
    /// 4/5 are tolerated. Fresh instance per case — no cross-contamination.
    #[test]
    fn v150_drive_script_events_gap_render_and_edges() {
        let reg = crate::synth::Registry::open(crate::synth::default_dir());
        let fresh = || -> (std::sync::Arc<crate::synth::Instance>, [f32; crate::synth::MAX_PARAMS]) {
            let inst = reg
                .create_instance("piano", 44_100.0, &[])
                .expect("bundled piano must compile and load");
            let mut p = [0.0f32; crate::synth::MAX_PARAMS];
            inst.read_params(&mut p);
            (inst, p)
        };
        let peak = |v: &[f32]| v.iter().fold(0f32, |m, x| m.max(x.abs()));
        let n = 22_050usize;

        // Negative control: no events -> pure silence.
        let (inst, p) = fresh();
        let mut out = vec![0f32; n];
        drive_script_events(&inst, &[], &p, &mut out);
        assert!(peak(&out) < 1e-9, "event-free drive is silent, got {}", peak(&out));

        // Note-on at sample 2 rings through the tail: audio must exist well
        // past the last event (gap + tail process_into actually render).
        let (inst, p) = fresh();
        let mut out = vec![0f32; n];
        drive_script_events(&inst, &[(2usize, 3u8, 0u8, 60u8, 110u8)], &p, &mut out);
        assert!(peak(&out) > 0.05, "a staged note must sound (peak {})", peak(&out));
        assert!(
            peak(&out[n * 3 / 4..]) > 0.002,
            "the drive must keep rendering after the last event (peak {})",
            peak(&out[n * 3 / 4..])
        );

        // Late note-on: nothing may sound before its offset.
        let (inst, p) = fresh();
        let mut out = vec![0f32; n];
        drive_script_events(&inst, &[(20_000usize, 3u8, 0u8, 64u8, 110u8)], &p, &mut out);
        assert!(
            peak(&out[..10_000]) < 1e-9,
            "no audio may precede the note-on (peak {})",
            peak(&out[..10_000])
        );
        assert!(peak(&out[20_500..]) > 0.05, "the late note must sound (peak {})", peak(&out[20_500..]));

        // Events AT and PAST the window end dispatch in order — no OOB,
        // no spin (the helper's raw-offset guard), kinds 4/5 survive.
        let (inst, p) = fresh();
        let mut out = vec![0f32; n];
        let edge = [
            (n, 3u8, 0u8, 60u8, 100u8),
            (n + 5, 4u8, 0u8, 60u8, 90u8),
            (n + 9, 5u8, 0u8, 1u8, 64u8),
            (n + 5_000, 3u8, 0u8, 61u8, 100u8),
        ];
        drive_script_events(&inst, &edge, &p, &mut out);
        // (sorted raw offsets: n < n+5 < n+9 < n+5000)
        assert_eq!(out.len(), n, "past-the-end events never extend the window");
    }

    // ---- v153: tests/e2e.rs bootstrap hygiene --------------------------
    //
    // The e2e suite skips itself on CI runners (no live JACK server), so
    // its dedup contract CANNOT be enforced from inside it — it is pinned
    // here, in the quick tier, where it runs on BOTH OSes. The scan
    // target is tests/e2e.rs; this file hosts the needles, so there is no
    // self-file vacuity, but the literals are still concat!-split so a
    // future move of these pins INTO the scanned file can't pass silently.

    fn v153_e2e_src() -> String {
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/e2e.rs"))
            .expect("e2e source readable")
    }

    /// `e2e_lock()`, `start_backend()` and `Client::new(` are seam-only:
    /// the first two live ONLY inside `e2e_backend` (the lock can never be
    /// forgotten), and raw clients only in the capture fixtures plus the
    /// documented one-off rigs (a fixture of one is not dedup). A test
    /// re-inlining bootstrap reddens this pin naming the offending fn.
    #[test]
    fn v153_e2e_bootstrap_lives_only_in_the_seams() {
        const ALLOW_CLIENT: &[&str] = &[
            "e2e_capture",
            "e2e_capture_src",
            "e2e_capture_sumdif",
            "e2e_capture_lr",
            // documented one-off shapes (REQUIREMENTS §4): live-MIDI stage
            // rig, 2-source mix client, MIDI emitters, stereo monitor,
            // tier6 sync rig (1<<20 ring + source control).
            "e2e_live_midi_input_plays_synths",
            "e2e_audio_mixing",
            "e2e_midi_monitor",
            "e2e_midi_capture_and_fire_sinco",
            "e2e_selected_loop_monitoring",
            "e2e_tier6_host_sync_live",
        ];
        let mut offenders: Vec<String> = Vec::new();
        let mut cur = "FILE-PROLOGUE".to_string();
        for line in v153_e2e_src().lines() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            if let Some(rest) = line.strip_prefix("fn ") {
                cur = rest.split('(').next().unwrap_or("?").to_string();
            }
            let seam_hit = line.contains(concat!("= e2e_", "lock()"))
                || line.contains(concat!("= start_", "backend()"));
            if seam_hit && cur != "e2e_backend" {
                offenders.push(format!("{cur}: e2e_lock/start_backend outside e2e_backend"));
            }
            if line.contains(concat!("Client::", "new(")) && !ALLOW_CLIENT.contains(&cur.as_str())
            {
                offenders.push(format!("{cur}: raw Client::new outside the fixtures"));
            }
        }
        assert!(
            offenders.is_empty(),
            "v153 seam bypass in tests/e2e.rs:\n{}",
            offenders.join("\n")
        );
    }

    /// Capture-ring construction is fixture-owned: the inline idiom may
    /// only appear in the four capture fixtures plus the two allow-listed
    /// one-off rings (1<<16 monitor, 1<<20 tier6). New tests must ask the
    /// fixtures for a ring instead of hand-rolling atomics arrays.
    #[test]
    fn v153_e2e_rings_are_built_in_fixtures_only() {
        const ALLOW_INLINE: &[&str] = &[
            "e2e_live_midi_input_plays_synths",
            "e2e_selected_loop_monitoring",
            "e2e_tier6_host_sync_live",
        ];
        const ALLOW_FIXTURE: &[&str] = &[
            "e2e_capture",
            "e2e_capture_src",
            "e2e_capture_sumdif",
            "e2e_capture_lr",
        ];
        let mut offenders: Vec<String> = Vec::new();
        let mut cur = "FILE-PROLOGUE".to_string();
        for line in v153_e2e_src().lines() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            if let Some(rest) = line.strip_prefix("fn ") {
                cur = rest.split('(').next().unwrap_or("?").to_string();
            }
            let inline_ring = line.contains(concat!("(0..ring_", "n).map("));
            let fixture_ring = line.contains(concat!("(0..RING_", "N).map("));
            if inline_ring && !ALLOW_INLINE.contains(&cur.as_str()) {
                offenders.push(format!("{cur}: inline ring construction (use a fixture)"));
            }
            if fixture_ring && !ALLOW_FIXTURE.contains(&cur.as_str()) {
                offenders.push(format!("{cur}: RING_N use outside the fixtures"));
            }
        }
        assert!(
            offenders.is_empty(),
            "v153 ring-construction drift in tests/e2e.rs:\n{}",
            offenders.join("\n")
        );
    }

    // ==== v261 (card t_4f016777): the LISTEN row reaches PLUGIN slots ====

    /// Stub plugin entry: records the side-chain slice of every
    /// `process_with_sc` call (and asserts `process` arrives with an
    /// empty one). Both trait methods are implemented explicitly so the
    /// default mutual-delegation can never recurse here.
    #[derive(Default)]
    pub(super) struct V261Probe {
        pub(in crate::audio) got: std::sync::Mutex<Vec<Vec<f32>>>,
    }
    impl crate::vsthost::StageEntry for V261Probe {
        fn name(&self) -> &str {
            "v261-probe"
        }
        fn path(&self) -> &std::path::Path {
            std::path::Path::new("/")
        }
        fn spec(&self) -> &(std::path::PathBuf, crate::vsthost::VstKind) {
            static S: std::sync::OnceLock<(std::path::PathBuf, crate::vsthost::VstKind)> =
                std::sync::OnceLock::new();
            S.get_or_init(|| (std::path::PathBuf::from("/"), crate::vsthost::VstKind::V2))
        }
        fn kind(&self) -> crate::vsthost::VstKind {
            crate::vsthost::VstKind::V2
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn descs(&self) -> &[crate::vsthost::VstParamDesc] {
            &[]
        }
        fn params(&self) -> &std::sync::Arc<crate::vsthost::VstParams> {
            static P: std::sync::OnceLock<std::sync::Arc<crate::vsthost::VstParams>> =
                std::sync::OnceLock::new();
            P.get_or_init(|| crate::vsthost::VstParams::new(&[]))
        }
        fn has_editor(&self) -> bool {
            false
        }
        fn set_param(&self, _i: usize, _v: f32) {}
        fn set_param_rt(&self, _i: usize, _v: f32) {}
        fn process(&self, i: &[f32], o: &mut [f32]) {
            self.got.lock().unwrap().push(Vec::new());
            let n = i.len().min(o.len());
            o[..n].copy_from_slice(&i[..n]);
        }
        fn process_with_sc(&self, i: &[f32], sc: &[f32], o: &mut [f32]) {
            self.got.lock().unwrap().push(sc.to_vec());
            let n = i.len().min(o.len());
            o[..n].copy_from_slice(&i[..n]);
        }
        fn process_with_midi(&self, i: &[f32], o: &mut [f32], _e: &[(usize, [u8; 3])]) {
            self.process(i, o);
        }
        fn all_notes_off(&self) {}
        fn flush(&self) {}
        fn midi_drops(&self) -> u64 {
            0
        }
    }

    /// The chain pass hands a VST slot EXACTLY the row law the scripted
    /// arm uses (docs/SIDECHAIN.md § row law): empty mask -> the
    /// track-level row; per-slot mask -> its own row only. This is the
    /// LISTEN-selection -> plugin-SC-bus seam; the fixture pins prove
    /// the host->plugin hop, this pin proves the engine hands over the
    /// RIGHT row per slot.
    #[test]
    fn v261_sc_chain_row_law_reaches_plugin_slots() {
        let e = Engine::new();
        let p0 = std::sync::Arc::new(V261Probe::default());
        let p1 = std::sync::Arc::new(V261Probe::default());
        e.set_track_fx(
            0,
            TrackFx {
                slots: Arc::new(vec![
                    FxSlot::vst(p0.clone()),
                    FxSlot::vst(p1.clone()).with_sc_srcs(1 << 2),
                ]),
            },
        );
        let mut p = v117_proc(&e);
        let n = 8usize;
        let track_sc = vec![0.5f32; n];
        // srows are SLOT-indexed (run_chain_block's contract): slot 1
        // carries the row for its own mask; slot 0 gets an unused row.
        let srows: Vec<Vec<f32>> = vec![Vec::new(), vec![0.25f32; n]];
        let mut buf = vec![1.0f32; n];
        let mut buf2 = vec![1.0f32; n];
        let mut tmp = vec![0.0f32; n];
        p.run_chain_block(0, &mut buf, &mut buf2, &mut tmp, &track_sc, &srows);
        let g0 = p0.got.lock().unwrap();
        let g1 = p1.got.lock().unwrap();
        assert_eq!(g0.len(), 1, "slot 0 ran");
        assert_eq!(&g0[0][..n], &track_sc[..], "empty mask consumes the track row");
        assert_eq!(g1.len(), 1, "slot 1 ran");
        assert_eq!(&g1[0][..n], &vec![0.25f32; n][..], "masked slot consumes ONLY its own row");
        assert!(g1[0].iter().all(|v| (*v - 0.25).abs() < 1e-9), "no track-row leak into a masked slot");
    }

    // ==== v158 (card t_6be29eaa): offline VST bounce shares the live byte map ====

    /// Recording `StageEntry` (v60-Dummy shape): captures every raw
    /// message `render_midi_vst` stages via `process_with_midi`, tagged
    /// with its ABSOLUTE sample offset — the mock accumulates block
    /// lengths, which is exactly how render_midi_vst drives consecutive
    /// full `VST_BLOCK` chunks (no gaps).
    /// Captured `(absolute_sample_offset, raw_message)` pairs with the
    /// running block-length sum (named for clippy type_complexity).
    type V158Staged = (usize, Vec<(usize, [u8; 3])>);
    #[derive(Default)]
    struct V158Rec {
        got: std::sync::Mutex<V158Staged>,
    }
    impl crate::vsthost::StageEntry for V158Rec {
        fn name(&self) -> &str {
            "v158-rec"
        }
        fn path(&self) -> &std::path::Path {
            std::path::Path::new("/")
        }
        fn spec(&self) -> &(std::path::PathBuf, crate::vsthost::VstKind) {
            static S: std::sync::OnceLock<(std::path::PathBuf, crate::vsthost::VstKind)> =
                std::sync::OnceLock::new();
            S.get_or_init(|| (std::path::PathBuf::from("/"), crate::vsthost::VstKind::V2))
        }
        fn kind(&self) -> crate::vsthost::VstKind {
            crate::vsthost::VstKind::V2
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn descs(&self) -> &[crate::vsthost::VstParamDesc] {
            &[]
        }
        fn params(&self) -> &std::sync::Arc<crate::vsthost::VstParams> {
            static P: std::sync::OnceLock<std::sync::Arc<crate::vsthost::VstParams>> =
                std::sync::OnceLock::new();
            P.get_or_init(|| crate::vsthost::VstParams::new(&[]))
        }
        fn has_editor(&self) -> bool {
            false
        }
        fn set_param(&self, _i: usize, _v: f32) {}
        fn set_param_rt(&self, _i: usize, _v: f32) {}
        fn process(&self, _i: &[f32], _o: &mut [f32]) {}
        fn process_with_midi(&self, _i: &[f32], o: &mut [f32], events: &[(usize, [u8; 3])]) {
            let mut g = self.got.lock().unwrap();
            for (off, m) in events {
                let abs = g.0 + *off;
                g.1.push((abs, *m));
            }
            g.0 += o.len();
        }
        fn all_notes_off(&self) {}
        fn flush(&self) {}
        fn midi_drops(&self) -> u64 {
            0
        }
    }

    /// The offline bounce must stage the SAME raw bytes as the live path
    /// (v150 single source): kind 4 -> 0xA0 and kind 5 -> 0xE0 with the
    /// 14-bit LSB/MSB split intact — never a ghost note-on (the exact bug
    /// class the v33 lore comment in render_midi_vst describes for kind 2,
    /// which the legacy matcher still carried for kinds 4/5). Kinds
    /// 0/1/2/3 stay byte-identical to the old matcher (incl. the >=1
    /// velocity clamp), and every event lands at its own offset across
    /// the 512-sample internal chunking.
    #[test]
    fn v158_render_midi_vst_mpe_kinds_reach_plugin() {
        let rec = V158Rec::default();
        let e: &dyn crate::vsthost::StageEntry = &rec;
        let ev: [(u64, u8, u8, u8, u8); 8] = [
            (10, 3, 2, 60, 100), // note-on
            (30, 4, 2, 60, 90),  // per-note AT (v42 MPE)
            (70, 5, 2, 0x23, 0x45), // 14-bit bend: d1 = LSB, d2 = MSB
            (120, 1, 2, 7, 64),  // CC
            (160, 2, 2, 0, 100), // channel pressure
            (200, 0, 2, 60, 0),  // note-off
            (600, 4, 2, 61, 33), // AT in the SECOND internal block
            (700, 3, 2, 62, 0),  // note-on with vel 0 -> must clamp to 1
        ];
        let mut out = vec![0f32; 1024];
        render_midi_vst(e, &ev, 0, 1024, &mut out, &crate::vsthost::HostTransport::idle());
        let msgs = rec.got.lock().unwrap().1.clone();
        let status = |m: [u8; 3]| m[0] & 0xF0;
        let by = |st: u8| -> Vec<(usize, [u8; 3])> {
            msgs.iter().copied().filter(|(_, m)| status(*m) == st).collect()
        };
        // Only the two kind-3 events may be note-ons. Pre-fix this is the
        // smoking gun: kinds 4/5 fall into the `_` arm (5 "note-ons", the
        // bend's LSB as a KEY = the reported ghost note).
        assert_eq!(
            by(0x90),
            vec![(10, [0x92, 60, 100]), (700, [0x92, 62, 1])],
            "only kind-3 events may stage as note-ons (ghost-note class); got {msgs:?}"
        );
        assert_eq!(
            by(0xA0),
            vec![(30, [0xA2, 60, 90]), (600, [0xA2, 61, 33])],
            "kind-4 per-note AT must reach the plugin as 0xA0 (both blocks); got {msgs:?}"
        );
        assert_eq!(
            by(0xE0),
            vec![(70, [0xE2, 0x23, 0x45])],
            "kind-5 bend must reach the plugin as 0xE0 LSB/MSB intact; got {msgs:?}"
        );
        // Regression half: the three arms the legacy matcher already had
        // are byte-identical through midi3_raw.
        assert!(msgs.contains(&(120, [0xB2, 7, 64])), "CC unchanged: {msgs:?}");
        assert!(msgs.contains(&(160, [0xD2, 100, 0])), "CP unchanged: {msgs:?}");
        assert!(msgs.contains(&(200, [0x82, 60, 0])), "note-off unchanged: {msgs:?}");
    }

    /// The legacy matcher must be GONE: render_midi_vst stages through the
    /// module's single mapper. Source scan with comment lines stripped
    /// (v150_active_src) so lore comments never feed the needles. The fn
    /// name deliberately avoids the scanned needles (self-file vacuity).
    /// v164 (card t_0c73850c): the mapper is now stage_edo (which routes
    /// every byte through midi3_raw) — the site calls the WRAPPER, never
    /// the raw mapper directly, so the EDO pass can never be skipped.
    #[test]
    fn v158_render_midi_vst_offline_bounce_shares_the_mapper() {
        let src = v150_active_src();
        let start = src
            .find(concat!("fn render_", "midi_vst_notes("))
            .expect("offline bounce present");
        let end = start + 1 + src[start + 1..].find("fn ").expect("next fn after render_midi_vst_notes");
        let body = &src[start..end];
        assert_eq!(
            body.matches(concat!("stage_", "edo(")).count(),
            1,
            "render_midi_vst must stage through stage_edo (single source with the live path)"
        );
        assert_eq!(
            body.matches(concat!("mi", "di3_raw(")).count(),
            0,
            "no site may bypass stage_edo and call the raw mapper"
        );
        for needle in [
            concat!("0x9", "0 | ch & 0x0F"),
            concat!("0x8", "0 | ch & 0x0F"),
            concat!("0xB", "0 | ch & 0x0F"),
            concat!("0xD", "0 | ch & 0x0F"),
        ] {
            assert_eq!(
                body.matches(needle).count(),
                0,
                "no local byte-map arm may survive in render_midi_vst: {needle}"
            );
        }
    }

    // ---- v164 (card t_0c73850c): EDO staging pass ----

    #[test]
    fn v164_stage_n12_is_byte_identical() {
        // R4 (HARD): at N=12 the staging pass is the OLD push, byte for
        // byte, for every event kind — no bend, no remap, no extra events.
        let back = crate::tune::get();
        crate::tune::set(12, 60);
        let cases: &[(u8, u8, u8, u8, [u8; 3])] = &[
            (3, 1, 60, 99, [0x91, 60, 99]),
            (3, 0, 9, 0, [0x90, 9, 1]),
            (0, 1, 61, 0, [0x81, 61, 0]),
            (1, 2, 7, 64, [0xB2, 7, 64]),
            (2, 3, 0, 66, [0xD3, 66, 0]),
            (4, 4, 60, 40, [0xA4, 60, 40]),
            (5, 5, 0x15, 0x42, [0xE5, 0x15, 0x42]),
        ];
        for (kind, ch, d1, d2, want) in cases {
            let mut evq: Vec<(usize, [u8; 3])> = Vec::new();
            let mut res = EdoRes::default();
            stage_edo(&mut evq, 7, *kind, *ch, *d1, *d2, &mut res, false);
            assert_eq!(evq.len(), 1, "kind {kind} injected extra events");
            assert_eq!(evq[0], (7, *want), "kind {kind} drifted");
        }
        crate::tune::set(back.0, back.1);
    }

    #[test]
    fn v164_stage_24_maps_keys_and_injects_residual() {
        // R5 (24-EDO end-to-end at the staging boundary): every key is one
        // half-step of SOUND — key 61 (C#-quarter) plays key 60 bent +50c,
        // key 62 plays 61 un-bent, key 84 (two physical octaves up... one
        // EDO octave) plays 72: two physical octaves span one sounded
        // octave, and the note-off stops the key that ACTUALLY played.
        let back = crate::tune::get();
        crate::tune::set(24, 60);
        // +50 c in roll space, the ONE encoder the bend lane uses.
        let raw = crate::midipat::st_to_bend(0.5);
        let bend50 = [0xE1, (raw & 0x7F) as u8, ((raw >> 7) & 0x7F) as u8];
        let mut evq: Vec<(usize, [u8; 3])> = Vec::new();
        let mut res = EdoRes::default();
        stage_edo(&mut evq, 10, 3, 1, 61, 99, &mut res, false);
        assert_eq!(
            evq,
            vec![(9, bend50), (10, [0x91, 60, 99])],
            "key 61 = bend +50c then key 60"
        );
        assert_eq!(res[1], 0.5, "residual remembered for the bend lane");
        evq.clear();
        stage_edo(&mut evq, 10, 0, 1, 61, 0, &mut res, false);
        assert_eq!(evq, vec![(10, [0x81, 60, 0])], "off stops the played key");
        evq.clear();
        stage_edo(&mut evq, 4, 3, 1, 62, 99, &mut res, false);
        // v416: the wheel LATCHES (key 61 left +50c on it), so the in-tune
        // note re-centers it first - pre-v416 the +50c leaked into key 62.
        assert_eq!(
            evq,
            vec![(3, [0xE1, 0x00, 0x40]), (4, [0x91, 61, 99])],
            "key 62 sits on key 61, on a re-centered wheel"
        );
        assert_eq!(res[1], 0.0, "in-tune note clears the remembered residual");
        evq.clear();
        stage_edo(&mut evq, 2, 3, 1, 84, 90, &mut res, false);
        assert_eq!(
            evq,
            vec![(2, [0x91, 72, 90])],
            "key 84 (one EDO octave above 60) sounds key 72 — one octave"
        );
        crate::tune::set(back.0, back.1);
    }

    #[test]
    fn v164_stage_lane_bend_composes_residual() {
        // R5b: a piano-roll GLIDE never erases the EDO offset — the lane
        // bend is re-emitted as lane + residual (the channel is shared by
        // both, and the note itself is fixed at the nearest key).
        let back = crate::tune::get();
        crate::tune::set(24, 60);
        let mut evq: Vec<(usize, [u8; 3])> = Vec::new();
        let mut res = EdoRes::default();
        stage_edo(&mut evq, 0, 3, 1, 61, 99, &mut res, false); // installs res=+0.5
        assert_eq!(evq[0].0, 0, "offset 0 saturates (never wraps)");
        evq.clear();
        let lane = crate::midipat::st_to_bend(1.0);
        stage_edo(
            &mut evq,
            5,
            5,
            1,
            (lane & 0x7F) as u8,
            ((lane >> 7) & 0x7F) as u8,
            &mut res,
            false,
        );
        assert_eq!(evq.len(), 1);
        let got = evq[0].1;
        let want = crate::midipat::st_to_bend(1.5); // lane 1.0 + residual 0.5
        assert_eq!(
            got,
            [0xE1, (want & 0x7F) as u8, ((want >> 7) & 0x7F) as u8],
            "lane bend + EDO residual compose into ONE message"
        );
        crate::tune::set(back.0, back.1);
    }

    // ---- v1055 (card t_fbce4948): the A4 reference rides the staging ----

    /// Guard: the reference atomic is process state — every pin restores it.
    struct V1055RefGuard(f64);
    impl V1055RefGuard {
        fn new() -> Self {
            Self(crate::tune::get_ref())
        }
    }
    impl Drop for V1055RefGuard {
        fn drop(&mut self) {
            crate::tune::set_ref(self.0);
        }
    }

    #[test]
    fn v1055_ref_stage_inherits_reference() {
        let _g = V1055RefGuard::new();
        let back = crate::tune::get();
        crate::tune::set(12, 60);
        // 432 Hz standard: 12·log2(432/440) ≈ -0.3177 st.
        crate::tune::set_ref(432.0);
        let want = crate::tune::ref_offset_st() as f32;
        assert!((want - (12.0 * (432.0f64 / 440.0).log2()) as f32).abs() < 1e-6);

        // Wheel path (TuneMode::Off): at N=12 the reference alone leaves
        // the fast path — the note rides a bend of exactly the offset,
        // and the sounded key stays the physical key.
        let mut evq: Vec<(usize, [u8; 3])> = Vec::new();
        let mut res = EdoRes::default();
        stage_edo(&mut evq, 10, 3, 1, 69, 99, &mut res, false);
        assert_eq!(evq.len(), 2, "bend + note-on: {evq:?}");
        assert!(
            (v416_bend_st(evq[0].1) - want).abs() < 0.01,
            "wheel bend {} vs {want}",
            v416_bend_st(evq[0].1)
        );
        assert_eq!(evq[1], (10, [0x91, 69, 99]), "key 69 unchanged at N=12");

        // Lane bend composes with the latched reference (never erases it).
        evq.clear();
        let lane = crate::midipat::st_to_bend(0.0);
        stage_edo(
            &mut evq,
            4,
            5,
            1,
            (lane & 0x7F) as u8,
            ((lane >> 7) & 0x7F) as u8,
            &mut res,
            false,
        );
        assert_eq!(evq.len(), 1);
        assert!(
            (v416_bend_st(evq[0].1) - want).abs() < 0.01,
            "lane composes the reference: {}",
            v416_bend_st(evq[0].1)
        );

        // Per-note carriers (CLAP / VST3): the kind-8 carrier holds the
        // reference offset exactly; the voice table stays empty on this
        // path (res.res stays 0 — lane bends compose with a zero residual).
        for mode in [TuneMode::Clap, TuneMode::Vst3] {
            let mut evq: Vec<(usize, [u8; 3])> = Vec::new();
            let mut res = EdoRes::default();
            stage_edo(&mut evq, 8, 3, 0, 69, 100, &mut res, mode);
            let carrier = evq[0].1;
            assert_eq!(carrier[0], 0xF5, "kind-8 carrier first");
            let got = tune_st(carrier[1], carrier[2]);
            assert!((got - want as f64).abs() < 1e-3, "{mode:?} carrier {got} vs {want}");
            if mode == TuneMode::Vst3 {
                assert_eq!(evq[1].1[0], TUNE_KEY, "VST3 voice token");
                assert_eq!(evq[2], (8, [0x90, 69, 100]));
            } else {
                assert_eq!(evq[1], (8, [0x90, 69, 100]));
            }
            assert_eq!(res.tracked(), 0, "{mode:?} path keeps the voice table empty");
        }

        // Default reference: the byte-identical fast path is back (the
        // v164 pin's law — one event, plain bytes).
        crate::tune::set_ref(crate::tune::A4_DEFAULT_HZ);
        let mut evq: Vec<(usize, [u8; 3])> = Vec::new();
        let mut res = EdoRes::default();
        stage_edo(&mut evq, 7, 3, 1, 60, 99, &mut res, false);
        assert_eq!(evq, vec![(7, [0x91, 60, 99])], "default ref: fast path");
        crate::tune::set(back.0, back.1);
    }

    // ---- v416 (card t_12453b40): per-note channel rotation (bend path) ----

    /// Decode a staged roll-space bend message to semitones.
    fn v416_bend_st(m: [u8; 3]) -> f32 {
        crate::midipat::bend_to_st(((m[2] as u16) << 7) | m[1] as u16)
    }

    /// (channel, sounded key, wheel in effect) per note-on, replaying the
    /// stream in order.
    fn v416_sounded(evq: &[(usize, [u8; 3])]) -> Vec<(u8, u8, f32)> {
        let mut wheel = [0.0f32; 16];
        let mut out = Vec::new();
        for (_, m) in evq {
            let ch = (m[0] & 0x0F) as usize;
            match m[0] & 0xF0 {
                0xE0 => wheel[ch] = v416_bend_st(*m),
                0x90 => out.push((ch as u8, m[1], wheel[ch])),
                _ => {}
            }
        }
        out
    }

    #[test]
    fn v416_chord_19edo_rotates_notes_onto_distinct_channels() {
        let back = crate::tune::get();
        crate::tune::set(19, 60);
        let mut evq = Vec::new();
        let mut res = EdoRes::default();
        let keys = [60u8, 65, 69, 74];
        for k in keys {
            stage_edo(&mut evq, 10, 3, 1, k, 99, &mut res, false);
        }
        let sounded = v416_sounded(&evq);
        assert_eq!(sounded.len(), 4);
        // Every sounding note carries ITS OWN exact residual: pitch error
        // (nearest key + wheel vs the exact EDO pitch) is sub-cent.
        for (k, (_, key, wheel)) in keys.iter().zip(&sounded) {
            let want = crate::tune::key(19, 60, *k) as f32 + 69.0;
            let got = *key as f32 + wheel;
            assert!((got - want).abs() < 0.005, "key {k}: sounds {got} want {want}");
        }
        // Notes with DIFFERENT residuals never share a channel.
        for i in 0..sounded.len() {
            for j in i + 1..sounded.len() {
                if (sounded[i].2 - sounded[j].2).abs() > 1e-3 {
                    assert_ne!(sounded[i].0, sounded[j].0, "notes {i}/{j} share a wheel");
                }
            }
        }
        assert_eq!(sounded[0].0, 1, "first note stays on its own channel");
        let chans: std::collections::HashSet<u8> = sounded.iter().map(|s| s.0).collect();
        assert!(chans.len() >= 3, "a 4-note 19-EDO chord uses >=3 channels: {sounded:?}");
        crate::tune::set(back.0, back.1);
    }

    #[test]
    fn v416_note_off_follows_the_rotated_channel() {
        let back = crate::tune::get();
        crate::tune::set(19, 60);
        let mut evq = Vec::new();
        let mut res = EdoRes::default();
        let keys = [60u8, 65, 69];
        for k in keys {
            stage_edo(&mut evq, 0, 3, 1, k, 99, &mut res, false);
        }
        let ons: Vec<(u8, u8)> = evq
            .iter()
            .filter(|(_, m)| m[0] & 0xF0 == 0x90)
            .map(|(_, m)| (m[0] & 0x0F, m[1]))
            .collect();
        // Release in a DIFFERENT order than pressed.
        for i in [2usize, 0, 1] {
            evq.clear();
            stage_edo(&mut evq, 5, 0, 1, keys[i], 0, &mut res, false);
            assert_eq!(evq.len(), 1);
            let m = evq[0].1;
            assert_eq!(m[0] & 0xF0, 0x80);
            assert_eq!((m[0] & 0x0F, m[1]), ons[i], "off of key {} hits its on", keys[i]);
        }
        assert_eq!(res.tracked(), 0, "table empties with the chord");
        crate::tune::set(back.0, back.1);
    }

    #[test]
    fn v416_mono_and_in_tune_chords_stay_on_the_source_channel() {
        let back = crate::tune::get();
        crate::tune::set(19, 60);
        // A mono run (each note released before the next): never rotates.
        let mut evq = Vec::new();
        let mut res = EdoRes::default();
        for k in [60u8, 65, 69, 74] {
            stage_edo(&mut evq, 4, 3, 2, k, 90, &mut res, false);
            stage_edo(&mut evq, 8, 0, 2, k, 0, &mut res, false);
        }
        assert!(evq.iter().all(|(_, m)| m[0] & 0x0F == 2), "mono line leaves ch 2: {evq:?}");
        // Two keys sharing one residual (an octave apart) share the channel.
        evq.clear();
        let mut res = EdoRes::default();
        stage_edo(&mut evq, 0, 3, 3, 60, 90, &mut res, false);
        stage_edo(&mut evq, 0, 3, 3, 79, 90, &mut res, false); // 19 steps = one octave
        assert!(evq.iter().all(|(_, m)| m[0] & 0x0F == 3), "same residual shares: {evq:?}");
        // 12-EDO is byte-identical, tracked or not.
        crate::tune::set(12, 60);
        evq.clear();
        let mut res = EdoRes::default();
        for k in [60u8, 64, 67] {
            stage_edo(&mut evq, 0, 3, 5, k, 90, &mut res, false);
        }
        assert_eq!(evq, vec![(0, [0x95, 60, 90]), (0, [0x95, 64, 90]), (0, [0x95, 67, 90])]);
        assert_eq!(res.tracked(), 0, "12-EDO tracks nothing");
        crate::tune::set(back.0, back.1);
    }

    #[test]
    fn v416_lane_bend_follows_every_rotated_voice() {
        let back = crate::tune::get();
        crate::tune::set(19, 60);
        let mut evq = Vec::new();
        let mut res = EdoRes::default();
        for k in [60u8, 65, 69] {
            stage_edo(&mut evq, 0, 3, 1, k, 99, &mut res, false);
        }
        let live = v416_sounded(&evq);
        evq.clear();
        let lane = crate::midipat::st_to_bend(1.0);
        stage_edo(&mut evq, 9, 5, 1, (lane & 0x7F) as u8, ((lane >> 7) & 0x7F) as u8, &mut res, false);
        let by_ch: std::collections::HashMap<u8, f32> =
            evq.iter().map(|(_, m)| (m[0] & 0x0F, v416_bend_st(*m))).collect();
        assert_eq!(by_ch.len(), 3, "one bend per occupied channel: {evq:?}");
        for (ch, _, wheel) in live {
            let got = by_ch[&ch];
            assert!((got - (1.0 + wheel)).abs() < 0.003, "ch {ch}: lane+own residual, got {got}");
        }
        crate::tune::set(back.0, back.1);
    }

    #[test]
    fn v416_exhaustion_degrades_to_shared_channel_never_drops_a_note() {
        let back = crate::tune::get();
        crate::tune::set(19, 60);
        let mut evq = Vec::new();
        let mut res = EdoRes::default();
        // 40 distinct keys held at once: far beyond 16 channels / 24 voices.
        for k in 30u8..70 {
            stage_edo(&mut evq, 0, 3, 0, k, 99, &mut res, false);
        }
        let ons = evq.iter().filter(|(_, m)| m[0] & 0xF0 == 0x90).count();
        assert_eq!(ons, 40, "every note-on still staged");
        // An off of an untracked key falls back to source channel + nearest key.
        evq.clear();
        stage_edo(&mut evq, 1, 0, 0, 69, 0, &mut res, false);
        assert_eq!(evq.len(), 1);
        assert_eq!(evq[0].1[0] & 0xF0, 0x80);
        crate::tune::set(back.0, back.1);
    }

    #[test]
    fn v416_tuned_path_never_rotates() {
        let back = crate::tune::get();
        crate::tune::set(19, 60);
        let mut evq = Vec::new();
        let mut res = EdoRes::default();
        for k in [60u8, 65, 69] {
            stage_edo(&mut evq, 0, 3, 1, k, 99, &mut res, true);
        }
        assert!(evq.iter().all(|(_, m)| m[0] & 0x0F == 1 || m[0] == 0xF5), "{evq:?}");
        assert_eq!(res.tracked(), 0, "per-note-tuned entries keep no voice table");
        crate::tune::set(back.0, back.1);
    }

    // ---- v400 (card t_fa75827a): exact per-note tuning staging ----

    #[test]
    fn v400_stage_tuned_chord_carries_one_tuning_per_note_and_no_bend() {
        // 19-EDO chord on ONE channel, capable target: every note-on is
        // preceded by ITS OWN tuning carrier; no 0xE0 bend anywhere.
        let back = crate::tune::get();
        crate::tune::set(19, 60);
        let mut evq: Vec<(usize, [u8; 3])> = Vec::new();
        let mut res = EdoRes::default();
        let keys = [60u8, 65, 69];
        for k in keys {
            stage_edo(&mut evq, 10, 3, 1, k, 99, &mut res, true);
        }
        assert_eq!(evq.len(), 6, "one carrier + one note-on per chord note");
        assert!(
            evq.iter().all(|(_, m)| m[0] & 0xF0 != 0xE0),
            "capable path injects NO channel pitch bend: {evq:?}"
        );
        assert_eq!(res[1], 0.0, "no shared channel residual state");
        for (i, k) in keys.iter().enumerate() {
            let (key, r) = crate::tune::residual(19, 60, *k);
            let (car, on) = (evq[2 * i].1, evq[2 * i + 1].1);
            assert_eq!(car[0], 0xF5, "carrier precedes its own note-on");
            assert_eq!(on, [0x91, key, 99]);
            let got = tune_st(car[1], car[2]);
            let err_cents = (got - r as f64).abs() * 100.0;
            assert!(err_cents < 0.02, "key {k}: carrier {got} vs residual {r} ({err_cents} c)");
        }
        // The chord really does have DIFFERENT per-note offsets (the bug:
        // one shared bend could only represent one of them).
        let r0 = tune_st(evq[0].1[1], evq[0].1[2]);
        let r1 = tune_st(evq[2].1[1], evq[2].1[2]);
        assert!((r0 - r1).abs() > 0.05, "chord residuals differ ({r0} vs {r1})");
        // Off stops the key that played; lane bends compose to the bare lane.
        evq.clear();
        stage_edo(&mut evq, 3, 0, 1, 65, 0, &mut res, true);
        assert_eq!(evq.len(), 1);
        assert_eq!(evq[0].1[0], 0x81);
        crate::tune::set(back.0, back.1);
    }

    #[test]
    fn v400_stage_incapable_target_keeps_the_bend_path_and_n12_is_identical() {
        let back = crate::tune::get();
        crate::tune::set(19, 60);
        let (mut a, mut b) = (Vec::new(), Vec::new());
        let (mut ra, mut rb) = (EdoRes::default(), EdoRes::default());
        stage_edo(&mut a, 10, 3, 1, 65, 99, &mut ra, false);
        assert_eq!(a.len(), 2, "legacy: bend + note-on");
        assert_eq!(a[0].1[0], 0xE1, "legacy residual rides the channel wheel");
        assert!(ra[1] != 0.0, "legacy keeps the channel residual");
        // N=12: tuned true/false are BYTE-identical (no carrier at all).
        crate::tune::set(12, 60);
        for k in [60u8, 61, 77] {
            a.clear();
            b.clear();
            stage_edo(&mut a, 4, 3, 2, k, 90, &mut ra, false);
            stage_edo(&mut b, 4, 3, 2, k, 90, &mut rb, true);
            assert_eq!(a, b, "12-EDO must not depend on the capability");
            assert_eq!(a, vec![(4, [0x92, k, 90])]);
        }
        crate::tune::set(back.0, back.1);
    }

    #[test]
    fn v400_tune_carrier_roundtrip_is_sub_cent() {
        for st in [-0.5f32, -0.263, -0.0001, 0.0, 0.1, 0.4999, 0.5] {
            let raw = tune_raw(st);
            let back = tune_st((raw & 0x7F) as u8, ((raw >> 7) & 0x7F) as u8);
            assert!((back - st as f64).abs() * 100.0 < 0.02, "{st} -> {back}");
        }
        assert_eq!(tune_raw(0.0), 8192, "zero offset = offset-binary center");
    }

    // ---- v167 (card t_879a77ef): drawn-curve carrier laws ----

    /// The hosted wire law, hand-derived (NOT copied from `curve_wire`):
    /// standard MIDI 14-bit pair, offset-binary around 8192, 0.004 st
    /// quantum, byte-2 bit-7 as the DIRECT-CURRENCY marker — plus the
    /// collision polarity that keeps live wheel / hand-imported 0xE
    /// bends on the untouched v103 roll law.
    #[test]
    fn v167_curve_wire_law() {
        // Offset-binary center: 0 st = raw 8192 = (64 << 7) | 0.
        assert_eq!(curve_wire(0, 0.0), [0xE0, 0x00, 0x40 | 0x80]);
        // +24 st: q = 6000, raw = 14192 = (110 << 7) | 112.
        assert_eq!(
            curve_wire(0, 24.0),
            [0xE0, 112, 110 | 0x80],
            "up full scale, hand-derived"
        );
        // -24 st: q = -6000, raw = 2192 = (17 << 7) | 16.
        assert_eq!(
            curve_wire(0, -24.0),
            [0xE0, 16, 17 | 0x80],
            "down full scale, hand-derived (sign SURVIVES the wire)"
        );
        // Round-trip ladder; wire quantum 0.004 -> error <= 0.002; clamp
        // at +-8191 units = +-32.764 st (covers the +-24 st curve bound).
        for st in [
            0.0f32, 0.004, -0.004, 0.1234, -0.1234, 12.34, -12.34, 23.996, 24.0, -24.0, 32.764,
            -32.764, 100.0, -100.0,
        ] {
            let m = curve_wire(3, st);
            assert_eq!(m[0], 0xE3, "status carries the channel");
            assert_ne!(m[2] & 0x80, 0, "marker set on every curve wire byte");
            let want = st.clamp(-32.764, 32.764);
            let got = curve_wire_st(m);
            assert!(
                (got - want).abs() <= 0.0021,
                "wire round-trip {st} -> {got}"
            );
        }
        // Tuple -> wire -> decode (the staging dispatch): tuple quantum
        // 0.001 st + wire quantum 0.004 st.
        let ev = curve_ev(0, 5, 17.25);
        let m = midi3_raw(7, 5, ev.3, ev.4);
        assert_eq!(m[0], 0xE5);
        assert!(
            (curve_wire_st(m) - 17.25).abs() <= 0.004,
            "tuple+wire compound quantization: {}",
            curve_wire_st(m)
        );
        // Collision polarity: EVERY legacy writer masks byte 2 to 7 bits,
        // so the marker can never arrive from wheel/lane/CC/AT traffic.
        for d2 in 0u8..=255 {
            assert_eq!(midi3_raw(5, 2, 0x7F, d2)[2] & 0x80, 0, "roll bend hi byte masks");
            assert_eq!(midi3_raw(1, 2, 0x7F, d2)[2] & 0x80, 0, "CC hi byte masks");
            assert_eq!(midi3_raw(4, 2, 0x7F, d2)[2] & 0x80, 0, "poly-AT hi byte masks");
        }
        assert_eq!(midi3_raw(5, 2, 0x7F, 0xFF)[2], 0x7F);
    }

    /// "As fast as they want" is a MATERIALIZE law: one event per sample
    /// the curve value moves on, constant segments exactly one (plus the
    /// v214 per-note center hand-back at the note-end sample when the curve
    /// ends off-center) — and the per-block materialize (windowed calls)
    /// must stitch into the exact single-window stream (no drops or
    /// duplicates at block edges).
    #[test]
    fn v167_curve_generator_emits_per_moving_sample() {
        let nb = crate::midipat::NoteBend::new(vec![(0.0, 0.0), (1.0, 2400.0)]);
        let mut got: Vec<(u64, f32)> = Vec::new();
        note_curve_events(&nb, 0, 1000, 4800, 0, u64::MAX, true, |s, _c, lo, hi| {
            got.push((s, curve_st(lo, hi)));
        });
        // v214: the ramp's 4800 moving samples PLUS the hand-back at r.
        assert_eq!(got.len(), 4801, "a ramp must emit at EVERY sample + reset");
        assert_eq!(got.first().unwrap().0, 1000, "stream starts at note-on");
        assert_eq!(got.last().unwrap().0, 5800, "v214: the LAST event is at note-end");
        assert!(got.last().unwrap().1.abs() < 5e-4, "…and it is CENTER");
        // Hand-derived linear law (2-point PCHIP IS linear), compared at
        // the event's own sample: +-24 st is reached UNCLAMPED; decicent
        // carrier quantum puts the floor at 5e-4 st.
        for (i, (s, st)) in got[..4800].iter().enumerate() {
            assert_eq!(*s, 1000 + i as u64, "consecutive sample offsets");
            let ideal = 24.0 * (i as f32 / 4800.0);
            assert!((st - ideal).abs() <= 1.1e-3, "sample {i}: {st} vs {ideal}");
        }
        // Constant curve: ONE hold event (the instrument holds it) + the
        // v214 hand-back — not 4800, and not silent-after-end.
        let flat = crate::midipat::NoteBend::new(vec![(0.0, 500.0), (1.0, 500.0)]);
        let mut n = 0usize;
        note_curve_events(&flat, 0, 0, 4800, 0, u64::MAX, true, |_, _, _, _| n += 1);
        assert_eq!(n, 2, "a constant curve is one hold + one hand-back");
        // A curve that ALREADY ends at center needs no hand-back: the last
        // in-span sample IS its final event (no redundant 0.0 at r).
        let zero_end = crate::midipat::NoteBend::new(vec![(0.0, 1200.0), (1.0, 0.0)]);
        let mut ze: Vec<(u64, f32)> = Vec::new();
        note_curve_events(&zero_end, 0, 0, 4800, 0, u64::MAX, true, |s, _, lo, hi| {
            ze.push((s, curve_st(lo, hi)));
        });
        assert_eq!(ze.last().unwrap().0, 4799, "no extra event at r for a zero end");
        // Split windows (the materialize_curves block loop) == one window.
        let mut two: Vec<(u64, f32)> = Vec::new();
        for (w0, w1) in [(0u64, 3000u64), (3000, u64::MAX)] {
            note_curve_events(&nb, 0, 1000, 4800, w0, w1, true, |s, _c, lo, hi| {
                two.push((s, curve_st(lo, hi)));
            });
        }
        assert_eq!(two, got, "block-split materialization must stitch exactly");
        // v214: a block boundary EXACTLY at r — the boundary block (a==b)
        // still delivers the hand-back, exactly once, as its first event.
        let mut edge: Vec<(u64, f32)> = Vec::new();
        for (w0, w1) in [(0u64, 5800u64), (5800, u64::MAX)] {
            note_curve_events(&nb, 0, 1000, 4800, w0, w1, true, |s, _c, lo, hi| {
                edge.push((s, curve_st(lo, hi)));
            });
        }
        assert_eq!(edge, got, "note-end ON a block boundary must not drop the reset");
    }

    // ---- v214 (card t_924382a8): per-note re-center at the carrier ----
    //
    // Channel bend LATCHES; the carrier must therefore hand back the center
    // when a curve note's life ends, or the next (possibly plain) note plays
    // at the old pitch — the exact user report. Suppression: while a
    // SAME-CHANNEL curve note strictly owns the end tick, that note owns
    // the channel (its constant curve would be permanently stomped).

    /// 120 BPM @48 k: one quarter note = 24000 samples.
    fn v214_pat(pts: Vec<(f32, f32)>, ch: u8) -> crate::midipat::Pattern {
        let mut p = crate::midipat::Pattern::new(120);
        p.notes.push(crate::midipat::Note {
            ch,
            note: 60,
            vel: 100,
            press: 0,
            start: 0,
            len: 480,
            bend: Some(0),
        });
        p.note_bends.push(crate::midipat::NoteBend::new(pts));
        p
    }

    #[test]
    fn v214_pattern_stream_recenters_at_note_end() {
        let p = v214_pat(vec![(0.0, 0.0), (1.0, 1200.0)], 0);
        let ev = pattern_curve_events(&p, 48_000);
        let r = 24_000u64; // note end: 480 ticks @120 BPM @48 k
        // THE law: the stream's LAST event is a center hand-back exactly
        // at the note-end sample — before v214 the stream just stopped at
        // +12 st and the channel latched it into the next note.
        let at_r: Vec<&(u64, u8, u8, u8, u8)> =
            ev.iter().filter(|e| e.0 == r).collect();
        assert_eq!(at_r.len(), 1, "exactly one event at note end");
        assert!(curve_st(at_r[0].3, at_r[0].4).abs() < 5e-4, "it is CENTER");
        assert_eq!(ev.last().unwrap().0, r, "the reset TERMINATES the stream");
    }

    #[test]
    fn v214_reset_suppressed_by_same_channel_overlap() {
        // A [0, 24000) ends +12 st; B (SAME ch) [12000, 36000) owns a
        // CONSTANT curve — it emits once, so A's reset inside its span
        // would be a permanent stomp. B's own end is free → it recenters.
        let mut p = crate::midipat::Pattern::new(120);
        p.notes.push(crate::midipat::Note {
            ch: 0,
            note: 60,
            vel: 100,
            press: 0,
            start: 0,
            len: 480,
            bend: Some(0),
        });
        p.notes.push(crate::midipat::Note {
            ch: 0,
            note: 64,
            vel: 100,
            press: 0,
            start: 240,
            len: 480,
            bend: Some(1),
        });
        p.note_bends.push(crate::midipat::NoteBend::new(vec![(0.0, 0.0), (1.0, 1200.0)]));
        p.note_bends.push(crate::midipat::NoteBend::new(vec![(0.0, 300.0), (1.0, 300.0)]));
        let ev = pattern_curve_events(&p, 48_000);
        let zero_at = |s: u64| {
            ev.iter().any(|e| e.0 == s && curve_st(e.3, e.4).abs() < 5e-4)
        };
        assert!(!zero_at(24_000), "A's reset stomps the curve note owning that tick");
        assert!(zero_at(36_000), "B's own end must re-center the channel");
    }

    #[test]
    fn v214_reset_not_suppressed_across_channels() {
        // Bend is PER-CHANNEL currency: a curve note on ch 1 owning the
        // tick must not silence the ch-0 hand-back (nor its own).
        let mut p = crate::midipat::Pattern::new(120);
        p.notes.push(crate::midipat::Note {
            ch: 0,
            note: 60,
            vel: 100,
            press: 0,
            start: 0,
            len: 480,
            bend: Some(0),
        });
        p.notes.push(crate::midipat::Note {
            ch: 1,
            note: 64,
            vel: 100,
            press: 0,
            start: 240,
            len: 480,
            bend: Some(1),
        });
        p.note_bends.push(crate::midipat::NoteBend::new(vec![(0.0, 0.0), (1.0, 1200.0)]));
        p.note_bends.push(crate::midipat::NoteBend::new(vec![(0.0, 300.0), (1.0, 300.0)]));
        let ev = pattern_curve_events(&p, 48_000);
        let zero_at = |s: u64, ch: u8| {
            ev.iter().any(|e| e.0 == s && e.2 == ch && curve_st(e.3, e.4).abs() < 5e-4)
        };
        assert!(zero_at(24_000, 0), "ch0 re-centers despite the ch1 overlap");
        assert!(zero_at(36_000, 1), "ch1 re-centers at its own end");
    }

    // ---- v219 (CLIP-XF, card t_9fa8e8ad): same-lane clip overlap xf ----

    /// Two flat assets of DIFFERENT level (1.0 / 2.0) so the overlap sum
    /// identifies which clip contributes what: a1 spans the first
    /// 2000 samples, a2 placed at 1000 overlaps [1000, 2000).
    fn v219_xf_project(
        curve: u8,
        nodes: Vec<crate::xfcurve::XfNode>,
    ) -> Arc<Engine> {
        v219_xf_project_at(curve, nodes, 0, 1000)
    }

    /// `lane2` places the second clip on a different lane (negative
    /// control: placement puts it on a child track → additive, no crossfade).
    fn v219_xf_project_at(
        curve: u8,
        nodes: Vec<crate::xfcurve::XfNode>,
        lane2: usize,
        pos2: u64,
    ) -> Arc<Engine> {
        let a1: Arc<[f32]> = Arc::from(vec![1.0f32; 2000]);
        let a2: Arc<[f32]> = Arc::from(vec![2.0f32; 2000]);
        let mut arr = Arrangement::new();
        arr.insert(0, 0, crate::arrange::Clip::new(0, 0));
        arr.insert(0, lane2, crate::arrange::Clip::new(1, pos2));
        let e = Engine::new();
        e.set_clip_xf(0, curve, nodes.into());
        e.set_project(Arc::new(vec![a1, a2]), Arc::new(arr), 3000);
        e
    }

    /// The contract at overlap sample `s` (0-based): OUT = 1·w_lo + 2·w_hi
    /// with the ONE `weights` law at t = (s-1000)/1000.
    fn v219_expect(curve: u8, nodes: &[crate::xfcurve::XfNode], s: usize) -> f32 {
        let t = (s as f32 - 1000.0) / 1000.0;
        let (lo, hi) = crate::xfcurve::weights(crate::xfcurve::XfCurve::from_id(curve), nodes, t);
        lo + 2.0 * hi
    }

    #[test]
    fn v219_overlap_crossfades_per_curve() {
        // AC1/AC3: every built-in arm sums the overlap through weights().
        for id in 0..=5u8 {
            let e = v219_xf_project(id, vec![]);
            let out = e.render_project().expect("clips exist");
            for s in [1000usize, 1125, 1250, 1500, 1750, 1875, 1999] {
                let want = v219_expect(id, &[], s);
                assert!(
                    (out[s] - want).abs() < 1e-5,
                    "curve {id} @ {s}: got {} want {want}",
                    out[s]
                );
            }
        }
    }

    #[test]
    fn v219_sine_default_and_constant_power() {
        // AC1: the Engine default (and the pre-v219-file project default)
        // is equal power — and equal power keeps the SUM OF SQUARES of the
        // pair constant across the ramp (the law behind "no dip/boost";
        // the linear pair dips to half power at the midpoint).
        let e = Engine::new();
        assert_eq!(e.clip_xf_at(0).id, crate::xfcurve::XfCurve::Sine.id());
        let (wlo0, whi0) =
            crate::xfcurve::weights(crate::xfcurve::XfCurve::Sine, &[], 0.0);
        let p0 = wlo0 * wlo0 + whi0 * whi0;
        for i in 0..=100i32 {
            let t = i as f32 / 100.0;
            let (lo, hi) =
                crate::xfcurve::weights(crate::xfcurve::XfCurve::Sine, &[], t);
            assert!(
                (lo * lo + hi * hi - p0).abs() < 1e-5,
                "sine power not constant at t={t}"
            );
        }
        let (lo, hi) = crate::xfcurve::weights(crate::xfcurve::XfCurve::Linear, &[], 0.5);
        assert!((lo * lo + hi * hi - 0.5).abs() < 1e-6, "linear mid dips to half power");
        // Rendered midpoint under the default = sine hand value (guards
        // against the law itself breaking in lockstep with the pins).
        let a1: Arc<[f32]> = Arc::from(vec![1.0f32; 2000]);
        let a2: Arc<[f32]> = Arc::from(vec![2.0f32; 2000]);
        let mut arr = Arrangement::new();
        arr.insert(0, 0, crate::arrange::Clip::new(0, 0));
        arr.insert(0, 0, crate::arrange::Clip::new(1, 1000));
        let e = Engine::new();
        e.set_project(Arc::new(vec![a1, a2]), Arc::new(arr), 3000);
        let out = e.render_project().unwrap();
        // Midpoint: 1·cos(π/4) + 2·sin(π/4) = 3/√2 (the equal-power sum
        // of a 1.0 and a 2.0 source — power held, no null/dip).
        let mid = 3.0 * std::f32::consts::FRAC_1_SQRT_2;
        assert!((out[1500] - mid).abs() < 1e-4, "default sine mid {} vs {mid}", out[1500]);
    }

    #[test]
    fn v219_overlap_boundaries_step_continuous() {
        // AC1: no clicks — the ramp is continuous at BOTH overlap ends, so
        // with flat sources the sample-to-sample jump stays under one
        // sample's worth of ramp slope for every arm (a hard cut jumps
        // 1.0: |Δ| ≤ (source step) · max per-sample weight delta ≈ 2e-3).
        for id in 0..=5u8 {
            let e = v219_xf_project(id, vec![]);
            let out = e.render_project().unwrap();
            for s in [1000usize, 2000] {
                let jump = (out[s] - out[s - 1]).abs();
                assert!(jump < 5e-3, "curve {id} boundary jump at {s}: {jump}");
            }
        }
    }

    #[test]
    fn v219_no_overlap_renders_bit_identical() {
        // AC3: with no same-lane pair, the mix path must be byte-identical
        // whatever curve is armed (ramps are never created; zero cost).
        let a1: Arc<[f32]> = Arc::from(vec![1.0f32; 2000]);
        let a2: Arc<[f32]> = Arc::from(vec![2.0f32; 2000]);
        let mut arr = Arrangement::new();
        arr.insert(0, 0, crate::arrange::Clip::new(0, 0));
        arr.insert(0, 0, crate::arrange::Clip::new(1, 2500)); // gap: no overlap at all
        let e0 = Engine::new();
        e0.set_project(Arc::new(vec![a1.clone(), a2.clone()]), Arc::new(arr.clone()), 4500);
        let base = e0.render_project().unwrap();
        for id in 0..=5u8 {
            let e = Engine::new();
            e.set_clip_xf(0, id, Arc::from(vec![crate::xfcurve::XfNode { t: 0.0, v: 0.0, c: 0.0 }, crate::xfcurve::XfNode { t: 1.0, v: 1.0, c: 2.0 }]));
            e.set_project(Arc::new(vec![a1.clone(), a2.clone()]), Arc::new(arr.clone()), 4500);
            let out = e.render_project().unwrap();
            assert_eq!(base, out, "curve {id} changed a no-overlap render");
        }
    }

    #[test]
    fn v219_child_lane_and_other_tracks_stay_additive() {
        // AC1 scope law: only the SAME lane crossfades. Same span on a
        // second lane → additive stack (3.0 in the overlap), exactly as
        // before v219 (placement tests unchanged).
        let e = v219_xf_project_at(1, vec![], 1, 1000);
        let out = e.render_project().unwrap();
        assert!((out[1500] - 3.0).abs() < 1e-6, "child lane must stack additively, got {}", out[1500]);
    }

    #[test]
    fn v219_custom_preset_and_dangling_degrade() {
        // AC2 (engine half): id 255 sums through the RESOLVED node table;
        // a straight 0→1 line equals the linear arm, and a dangling name
        // (empty table) degrades to linear per SAMPLER-XFADE § 4.
        use crate::xfcurve::XfNode;
        let nodes =
            vec![XfNode { t: 0.0, v: 0.0, c: 0.0 }, XfNode { t: 1.0, v: 1.0, c: 0.0 }];
        let e = v219_xf_project(255, nodes.clone());
        let out = e.render_project().unwrap();
        for s in [1000usize, 1250, 1500, 1999] {
            let want = v219_expect(0, &[], s); // linear equivalence
            assert!((out[s] - want).abs() < 1e-5, "custom @ {s}: {} vs {want}", out[s]);
        }
        let e = v219_xf_project(255, vec![]); // dangling
        let out = e.render_project().unwrap();
        assert!((out[1500] - 1.5).abs() < 1e-5, "dangling custom must render linear");
    }

    #[test]
    fn v219_render_selection_shares_the_law() {
        // The export-of-selection render applies the SAME overlap law to
        // same-lane items — and a cross-lane selection stays additive.
        let e = v219_xf_project(1, vec![]);
        let (from, out) = e
            .render_selection(&[(0, 0, 0), (0, 0, 1)])
            .expect("selection renders");
        assert!(from <= 1500, "selection starts at/before the overlap");
        let i = 1500 - from as usize;
        let want = v219_expect(1, &[], 1500);
        assert!((out[i] - want).abs() < 1e-4, "selection xf mid {} vs {want}", out[i]);
        let e = v219_xf_project_at(1, vec![], 1, 1000);
        let (from, out) = e
            .render_selection(&[(0, 0, 0), (0, 1, 0)])
            .expect("cross-lane selection renders");
        let i = 1500 - from as usize;
        assert!(
            (out[i] - 3.0).abs() < 1e-4,
            "cross-lane selection must stack additively, got {}",
            out[i]
        );
    }

    #[test]
    fn v219_render_track_matches_project_mix() {
        // render_track (stem/FAN path) shares the same ramp law: a single
        // track's stem equals the project mix sample-for-sample.
        let e = v219_xf_project(2, vec![]);
        let proj = e.render_project().unwrap();
        let trk = e.render_track(0).expect("track clips");
        assert_eq!(proj.len(), trk.len());
        let diff = proj.iter().zip(trk.iter()).fold(0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(diff < 1e-9, "render_track diverged by {diff}");
    }

    #[test]
    fn v219_pair_xf_gain_units() {
        // The shared offline law, isolated: no covering window = 1.0
        // (identity), earlier clip takes w_lo, later takes w_hi, and a
        // clip paired on BOTH sides gets the PRODUCT of both windows.
        let pairs = vec![(0usize, 1usize, 100u64, 200u64), (1, 2, 100, 200)];
        let cv = crate::xfcurve::XfCurve::Linear;
        assert_eq!(pair_xf_gain(&[], 0, cv, &[], 150), 1.0, "no pairs = identity");
        assert_eq!(pair_xf_gain(&pairs, 0, cv, &[], 50), 1.0, "outside any window");
        assert!((pair_xf_gain(&pairs, 0, cv, &[], 150) - 0.5).abs() < 1e-6, "earlier = lo");
        assert!((pair_xf_gain(&pairs, 1, cv, &[], 150) - 0.25).abs() < 1e-6, "middle = hi·lo");
        assert!((pair_xf_gain(&pairs, 2, cv, &[], 150) - 0.5).abs() < 1e-6, "later = hi");
        // Custom with a dangling (empty) table degrades to linear (§ 4).
        let (lo, hi) = crate::xfcurve::weights(crate::xfcurve::XfCurve::Custom, &[], 0.5);
        assert!((pair_xf_gain(&pairs, 0, crate::xfcurve::XfCurve::Custom, &[], 150) - lo).abs() < 1e-6);
        let _ = hi;
    }

    #[test]
    fn v219_rt_ramp_gain_matches_the_offline_law() {
        // The RT callback's array-based twin computes the SAME product
        // (this is the only behavioral pin for the live mix multiply —
        // Proc itself is RT-inline and cannot be built in unit tests).
        let e = ClipEntry {
            track: 0,
            ptr: std::ptr::null(),
            i0: 0,
            i1: 0,
            gain: 1.0,
            pos: 0,
            fi_end: 0,
            fi_step: 0.0,
            fo_start: u64::MAX,
            fo_end: 0,
            fo_step: 0.0,
            xf_s: [100, 400, 0, 0],
            xf_e: [200, 500, 0, 0],
            xf_span: [100.0, 100.0, 0.0, 0.0],
            xf_hi: [true, false, false, false],
            xf_n: 2,
            shift: 0,
        };
        let cfg = ClipXfCfg { id: 0, nodes: std::sync::Arc::new([]) };
        assert_eq!(clip_xf_gain(&cfg, &e, 50), 1.0, "outside every window");
        assert!((clip_xf_gain(&cfg, &e, 150) - 0.5).abs() < 1e-6, "hi-slot weight");
        assert!((clip_xf_gain(&cfg, &e, 450) - 0.5).abs() < 1e-6, "lo-slot weight");
        // Cross-check every arm sample-for-sample against pair_xf_gain.
        let pairs = vec![(9usize, 7usize, 100u64, 200u64), (7, 8, 400, 500)];
        for id in 0..=5u8 {
            let cv = crate::xfcurve::XfCurve::from_id(id);
            for s in [100u64, 133, 200, 402, 499] {
                let want = pair_xf_gain(&pairs, 7, cv, &[], s);
                let got = clip_xf_gain(&ClipXfCfg { id, nodes: std::sync::Arc::new([]) }, &e, s);
                assert!((want - got).abs() < 1e-6, "arm {id} @ {s}: {got} vs {want}");
            }
        }
    }

    /// Wiring pins (source-scan, active lines only): the RT loop and both
    /// offline renders must actually CALL the shared law, and the RT
    /// ramp-attach must survive in `collect_clips`. Needles are concat-
    /// split so this test's own text can never satisfy them.
    #[test]
    fn v219_every_mix_path_wires_the_shared_law() {
        let src = include_str!("mod.rs");
        let active = |needle: &str| {
            src.lines()
                .filter(|l| l.contains(needle) && !l.trim_start().starts_with("//"))
                .count()
        };
        assert_eq!(
            active(concat!("v *= clip_xf_ga", "in(&self.xf_cfg[e.track as usize], e, s);")),
            1,
            "the live RT multiply calls the RT twin exactly once"
        );
        assert_eq!(
            active(concat!("v *= pair_xf_ga", "in(&pairs, cj, xcv, &x_nodes, ks);")),
            2,
            "project/track render AND selection render each call the offline law"
        );
        assert_eq!(
            active(concat!("xf_hi[xf_n as usi", "ze] = b == my_serial;")),
            1,
            "collect_clips still attaches the serial-tagged ramps (RT path)"
        );
    }

    // ---- v229 (OPT-R2, card t_f4b3428d): xf pair table off the RT ------

    #[test]
    fn v229_set_project_publishes_pair_table() {
        // AC2: the table is BUILT in the SetProject path (manager
        // thread) and published with a gen — content twins the pinned
        // scan through the real publish, follows edits, and the
        // v219-fixture literal pins the exact table.
        let e = v219_xf_project_at(0, vec![], 0, 1000); // overlap [1000,2000)
        assert_eq!(e.xf_table_gen(), 1, "one set_project = one table gen");
        assert_eq!(
            &e.xf_table()[..],
            &[(0u8, 0u32, 1u32, 1000u64, 2000u64)][..],
            "v219 overlap fixture = exactly one track-0 pair row"
        );
        let arr = e.arrangement();
        let assets = e.assets();
        let alen = |id: u32| -> u64 {
            assets.get(id as usize).map(|d| d.len() as u64).unwrap_or(0)
        };
        let want: Vec<crate::arrange::XfPair> = (0..MAX_LOOPS)
            .flat_map(|t| {
                arr.track_xf_serial_pairs(t, &alen)
                    .into_iter()
                    .map(move |(a, b, s, ee)| (t as u8, a, b, s, ee))
            })
            .collect();
        assert_eq!(&e.xf_table()[..], &want[..], "published table == pinned scan");
        // Cross-lane placement (additive lane law) → no pairs at all.
        let e2 = v219_xf_project_at(0, vec![], 1, 1000);
        assert!(e2.xf_table().is_empty(), "cross-lane overlap must not pair");
        // A second set_project re-publishes: gen bumps AND the content
        // follows the edit (gap placement ⇒ empty table).
        let a1: Arc<[f32]> = Arc::from(vec![1.0f32; 2000]);
        let a2: Arc<[f32]> = Arc::from(vec![2.0f32; 2000]);
        let mut arr2 = Arrangement::new();
        arr2.insert(0, 0, crate::arrange::Clip::new(0, 0));
        arr2.insert(0, 0, crate::arrange::Clip::new(1, 2500)); // gap
        e.set_project(Arc::new(vec![a1, a2]), Arc::new(arr2), 4500);
        assert_eq!(e.xf_table_gen(), 2, "second publish bumps the gen");
        assert!(e.xf_table().is_empty(), "table follows the edit");
    }

    #[test]
    fn v229_swap_guard_law() {
        // AC3 twin of the RT-inline predicate: a new table is adopted
        // ONLY while both project snapshots equal the engine's current
        // gens (never pair a new table with stale arr/assets), and the
        // same gen is never re-adopted (idle frames: zero Arc traffic).
        assert!(xf_table_swap_ok(2, 1, 5, 5, 9, 9), "new table + fresh snapshots: swap");
        assert!(!xf_table_swap_ok(2, 1, 4, 5, 9, 9), "arr snapshot lags: defer");
        assert!(!xf_table_swap_ok(2, 1, 5, 5, 8, 9), "assets snapshot lags: defer");
        assert!(!xf_table_swap_ok(2, 2, 5, 5, 9, 9), "same gen: never re-clone");
        assert!(xf_table_swap_ok(0, 1, 5, 5, 9, 9), "mismatch after wrap: swaps again");
    }

    #[test]
    fn v229_rt_path_never_rebuilds_pairs() {
        // AC1/AC4 wiring laws (production-region scan via the local
        // code() cut, comment lines stripped, needles concat-split so
        // this test's own text can never satisfy them).
        let src = include_str!("mod.rs");
        let prod = code(src);
        let active = |needle: &str| {
            prod.lines()
                .filter(|l| l.contains(needle) && !l.trim_start().starts_with("//"))
                .count()
        };
        for gone in [
            concat!("rebuild_xf", "_pairs"),
            concat!("xf_", "dirty"),
            concat!("track_xf_serial", "_pairs"),
        ] {
            assert_eq!(
                active(gone),
                0,
                "the audio module still references `{gone}` — the O(clips²) scan is back on the RT path"
            );
        }
        assert_eq!(
            active(concat!("if xf_table_swap", "_ok(")),
            1,
            "exactly one guarded table swap"
        );
        assert_eq!(
            active(concat!("self.xf_table = tab.c", "lone();")),
            1,
            "exactly one RT Arc-swap site"
        );
        assert_eq!(
            active(concat!("in self.xf_tab", "le.iter()")),
            1,
            "collect_clips consumes the swapped table"
        );
        assert_eq!(
            active(concat!("arr.xf_pair_ta", "ble(")),
            1,
            "the sweep builder is called exactly once — in set_project"
        );
        // PLACEMENT law: the table Arc-swap precedes clip-window build.
        let body = super::w4_tests::extract_fn(src, "fn process_block_core(");
        let swap = body
            .find(concat!("if xf_table_swap", "_ok("))
            .expect("pair-table swap guard missing from process_block");
        let collect = body
            .find(concat!("self.collect_clip", "s("))
            .expect("collect_clips call missing from process_block");
        assert!(swap < collect, "the table swap must precede clip-window building");
        // set_project PUBLISH ORDER law (the guard's premise): the table
        // gen bumps LAST — assets → arr → table — so any reader that
        // sees the new table gen finds current snapshot gens.
        let sp0 = src.find("pub fn set_project(").unwrap();
        let sp = &src[sp0..sp0 + src[sp0..].find("set_midi_assets").unwrap()];
        let ta = sp.find(concat!("assets_gen.fetch_a", "dd(1")).unwrap();
        let tr = sp.find(concat!("arr_gen.fetch_a", "dd(1")).unwrap();
        let tt = sp.find(concat!("xf_table_gen.fetch_a", "dd(1")).unwrap();
        assert!(ta < tt && tr < tt, "table gen must bump AFTER both snapshot gens");
    }

    /// v234 (OPT-R2): the finiteness gate at THE publish seam. A
    /// non-finite table publishes as the empty § 4 signal (curve id
    /// preserved); valid and empty tables pass through byte-identical
    /// (the gate must never silently normalize or rewrite).
    #[test]
    fn v234_publish_gate_empties_nonfinite_table() {
        let e = Engine::new();
        let junk = vec![
            crate::xfcurve::XfNode { t: 0.0, v: 0.0, c: 0.0 },
            crate::xfcurve::XfNode { t: 0.5, v: f32::NAN, c: 0.0 },
            crate::xfcurve::XfNode { t: 1.0, v: 1.0, c: 0.0 },
        ];
        e.set_clip_xf(0, crate::xfcurve::XF_CUSTOM_ID, junk.into());
        let cfg = e.clip_xf_at(0);
        assert_eq!(cfg.id, crate::xfcurve::XF_CUSTOM_ID, "selection stays Custom");
        assert!(cfg.nodes.is_empty(), "non-finite table publishes as the empty degrade signal");
        let good = vec![
            crate::xfcurve::XfNode { t: 0.0, v: 0.0, c: 0.0 },
            crate::xfcurve::XfNode { t: 0.37, v: 0.62, c: -0.25 },
            crate::xfcurve::XfNode { t: 1.0, v: 1.0, c: 0.0 },
        ];
        e.set_clip_xf(0, crate::xfcurve::XF_CUSTOM_ID, good.clone().into());
        assert_eq!(&*e.clip_xf_at(0).nodes, &good[..], "valid table passes through UNtouched");
        e.set_clip_xf(1, 3, Vec::new().into());
        assert!(e.clip_xf_at(1).nodes.is_empty(), "the empty built-in arm stays empty");
    }

    /// v234 (OPT-R2): the § 4 audible law THROUGH the gate — a Custom
    /// curve whose published table was non-finite renders BIT-IDENTICAL
    /// to Linear and to Custom+empty (exactly what the retired per-sample
    /// scan produced: every weight fell back to the linear pair).
    #[test]
    fn v234_published_nan_table_renders_linear() {
        let junk = vec![
            crate::xfcurve::XfNode { t: 0.0, v: f32::NAN, c: 0.0 },
            crate::xfcurve::XfNode { t: 1.0, v: 1.0, c: 0.0 },
        ];
        let bad = v219_xf_project(crate::xfcurve::XF_CUSTOM_ID, junk)
            .render_project()
            .expect("clips exist");
        let lin = v219_xf_project(0, vec![]).render_project().expect("clips exist");
        let empty = v219_xf_project(crate::xfcurve::XF_CUSTOM_ID, vec![])
            .render_project()
            .expect("clips exist");
        assert_eq!(bad, lin, "degraded Custom must be bit-identical to Linear");
        assert_eq!(bad, empty, "…and to Custom + an empty table");
    }

    /// v234 (OPT-R2): both mix twins over the GATED published table.
    /// Valid custom table: RT twin == offline twin == direct `weights`
    /// sample-for-sample. Junk table: the gate emptied it, so both twins
    /// answer the linear ramp everywhere in the window — never NaN.
    #[test]
    fn v234_twin_law_over_gated_table() {
        let e = Engine::new();
        let good = vec![
            crate::xfcurve::XfNode { t: 0.0, v: 0.0, c: 0.0 },
            crate::xfcurve::XfNode { t: 0.5, v: 0.9, c: 0.4 },
            crate::xfcurve::XfNode { t: 1.0, v: 1.0, c: 0.0 },
        ];
        e.set_clip_xf(0, crate::xfcurve::XF_CUSTOM_ID, good.clone().into());
        let cfg = e.clip_xf_at(0);
        assert_eq!(&*cfg.nodes, &good[..], "gate forwards the valid table");
        let ent = ClipEntry {
            track: 0,
            ptr: std::ptr::null(),
            i0: 0,
            i1: 0,
            gain: 1.0,
            pos: 0,
            fi_end: 0,
            fi_step: 0.0,
            fo_start: u64::MAX,
            fo_end: 0,
            fo_step: 0.0,
            xf_s: [100, 0, 0, 0],
            xf_e: [200, 0, 0, 0],
            xf_span: [100.0, 0.0, 0.0, 0.0],
            xf_hi: [true, false, false, false],
            xf_n: 1,
            shift: 0,
        };
        let pairs = vec![(9usize, 7usize, 100u64, 200u64)];
        for s in [100u64, 133, 160, 199] {
            let t = (s - 100) as f32 / 100.0;
            let (_, hi) = crate::xfcurve::weights(crate::xfcurve::XfCurve::Custom, &good, t);
            let rt = clip_xf_gain(&cfg, &ent, s);
            let off = pair_xf_gain(&pairs, 7, crate::xfcurve::XfCurve::Custom, &cfg.nodes, s);
            assert!((rt - hi).abs() < 1e-9, "RT twin @ {s}: {rt} vs {hi}");
            assert!((off - hi).abs() < 1e-9, "offline twin @ {s}: {off} vs {hi}");
        }
        // Junk published → gate empties it → both twins answer linear.
        e.set_clip_xf(
            0,
            crate::xfcurve::XF_CUSTOM_ID,
            vec![
                crate::xfcurve::XfNode { t: 0.0, v: f32::NAN, c: 0.0 },
                crate::xfcurve::XfNode { t: 1.0, v: 1.0, c: 0.0 },
            ]
            .into(),
        );
        let cfg = e.clip_xf_at(0);
        assert!(cfg.nodes.is_empty());
        for s in [100u64, 133, 160, 199] {
            let t = (s - 100) as f32 / 100.0;
            let (_, hi) = crate::xfcurve::weights(crate::xfcurve::XfCurve::Linear, &[], t);
            assert_eq!(clip_xf_gain(&cfg, &ent, s), hi, "RT twin linear @ {s}");
            assert_eq!(
                pair_xf_gain(&pairs, 7, crate::xfcurve::XfCurve::Custom, &cfg.nodes, s),
                hi,
                "offline Custom+empty linear @ {s}"
            );
        }
    }

    /// v234 (OPT-R2) wiring pins (source-scan): the ONLY production write
    /// of a ClipXfCfg table is the `*slot` store INSIDE `set_clip_xf`,
    /// and that setter's body actually calls the publish gate. Needles
    /// concat-split (self-satisfaction law); comment lines skipped.
    #[test]
    fn v234_gate_wiring_pinned() {
        let src = include_str!("mod.rs");
        let start = src.find(concat!("pub fn set_", "clip_xf(")).expect("setter present");
        let body = &src[start..start + src[start..].find("\n    }").expect("body end")];
        assert_eq!(
            body.matches(concat!("table_", "ok(&nodes)")).count(),
            1,
            "set_clip_xf must validate once via the publish gate"
        );
        let active = |needle: &str| {
            src.lines()
                .filter(|l| l.contains(needle) && !l.trim_start().starts_with("//"))
                .count()
        };
        assert_eq!(
            active(concat!("*slot = ClipXfCfg", " { id, nodes }")),
            1,
            "single table write, inside the gated setter"
        );
    }

    /// v345 (card t_096e194e) dead-pub-surface pin: `monitor_amp` /
    /// `rec_read` are pin-facing mirrors of LIVE behavior (the monitoring
    /// toggle + latency-take regression pins) and stay private; the
    /// monitor_on field doc must no longer claim the RT gates "via
    /// monitor_amp" (it gates inline in Proc::process). Needles
    /// concat!-split (vacuity doctrine).
    #[test]
    fn v345_dead_surface_audio() {
        let src = include_str!("mod.rs");
        assert!(
            !src.contains(concat!("pub fn ", "monitor_amp(")),
            "monitor_amp must stay private (v345)"
        );
        assert!(src.contains(concat!("fn ", "monitor_amp(&self")));
        assert!(
            !src.contains(concat!("pub fn ", "rec_read(")),
            "rec_read must stay private (v345)"
        );
        assert!(src.contains(concat!("fn ", "rec_read(&self")));
        assert!(
            !src.contains(concat!("Gate on the RT thread ", "via")),
            "the false monitor_on doc claim must stay retired (v345)"
        );
    }

    /// v585 (card t_292dca01) debt sweep: engine accessors with ZERO
    /// production callers (pin readbacks only) are `#[cfg(test)]`-gated so
    /// release builds carry no dead surface, and the unused v439
    /// `publish_count_in_left` seam is gone (the RT stores `count_in_left`
    /// directly; no pin or caller used the wrapper). Needles are
    /// concat!-split (vacuity doctrine); the scan covers ONLY the
    /// production half (everything before this module).
    #[test]
    fn v585_zero_caller_engine_accessors_test_gated() {
        let src = include_str!("mod.rs");
        let split = concat!("#[cfg(test)]\n", "mod tests {");
        let prod = &src[..src.find(split).expect("tests module marker")];
        let lines: Vec<&str> = prod.lines().collect();
        for name in [
            "rec_read",
            "monitor_amp",
            "rec_preview_armed",
            "rec_loop_armed",
            "sc_slot_src",
            "sc_has_incoming",
            "routes_all_master",
            "clip_xf_at",
            "bump_audio_activity",
        ] {
            let needle = format!("fn {name}(&self");
            let at = lines
                .iter()
                .position(|l| l.contains(&needle) && !l.trim_start().starts_with("//"))
                .unwrap_or_else(|| panic!("{name} declaration missing"));
            let gated = lines[at.saturating_sub(4)..at]
                .iter()
                .any(|l| l.trim_start().starts_with(concat!("#[cfg(", "test)]")));
            assert!(gated, "{name}: zero production callers => must be cfg(test) (v585)");
        }
        assert!(
            !src.contains(concat!("fn publish_count_in", "_left")),
            "the unused v439 publish seam must stay retired (v585)"
        );
    }
}


/// v420 (card t_a5702a9a, docs/TEMPO-MAP-DESIGN.md § 6.2/§ 8): the engine's
/// MIDI staging follows the published tempo map.
#[cfg(test)]
mod v420_tests {
    use super::*;
    use crate::arrange::{Arrangement, Clip};
    use crate::midipat::{Note, Pattern, PPQ};
    use crate::tempo::{TempoMap, TickCtx};

    const SR: u32 = 48_000;

    /// 120 bpm 4/4 for 2 bars, then 90 bpm 3/4 onward.
    fn two_sections() -> TempoMap {
        let mut m = TempoMap::single(120, 4, 1);
        let b = m.insert(2).unwrap();
        m.set(b, 90, 3, 4, 1).unwrap();
        m
    }

    fn note(start: u32, len: u32) -> Note {
        Note { ch: 0, note: 60, vel: 100, press: 0, start, len, bend: None }
    }

    /// v429: only `Rhythm` clips walk the map — the v420 map pins use these.
    fn rhythm_clip(pos: u64) -> Clip {
        let mut c = Clip::new(0, pos);
        c.follow = crate::tempo::Follow::Rhythm;
        c
    }

    /// Notes at every quarter of a 12-quarter pattern (bar 0-1 = 8 quarters
    /// at 120, then 4 quarters at 90).
    fn pat12() -> Pattern {
        let mut p = Pattern::new(120);
        p.len_ticks = 12 * PPQ as u32;
        for q in 0..12u32 {
            p.notes.push(note(q * PPQ as u32, PPQ as u32 / 2));
        }
        p
    }

    fn ons(ev: &[(u64, u8, u8, u8, u8)]) -> Vec<u64> {
        let mut v: Vec<u64> = ev.iter().filter(|e| e.1 == 3).map(|e| e.0).collect();
        v.sort_unstable();
        v
    }

    /// ACCEPTANCE 1: a 2-section map (120 bpm 4/4 then 90 bpm 3/4) renders
    /// note-on sample positions EXACTLY per the conversion seam — pinned
    /// against both the seam's walk and hand-computed constants.
    #[test]
    fn v420_two_section_note_ons_follow_the_seam() {
        let c = two_sections().compile(SR);
        let (b1, _) = c.section_bounds(1);
        assert_eq!(b1, 192_000, "2 bars x 4 q x 24000 spq");
        let pat = pat12();
        let cl = rhythm_clip(0);
        let mut ev = Vec::new();
        stage_midi_events(&pat, &cl, SR, TickCtx::new(Some(&c), SR), &mut ev);
        let got = ons(&ev);
        let want: Vec<u64> = (0..12u64)
            .map(|q| {
                if q < 8 {
                    q * 24_000
                } else {
                    192_000 + (q - 8) * 32_000 // 90 bpm = 32000 samples/quarter
                }
            })
            .collect();
        assert_eq!(got, want, "hand constants");
        for (q, g) in got.iter().enumerate() {
            assert_eq!(*g, c.walk_ticks(0, q as u32 * PPQ as u32), "seam walk q={q}");
        }
        // A legacy (no map) stage of the same clip must DIFFER after the
        // boundary — the pin really exercises the map.
        let mut lev = Vec::new();
        stage_midi_events(&pat, &cl, SR, TickCtx::legacy(), &mut lev);
        assert_ne!(ons(&lev), got);
        assert_eq!(ons(&lev)[..8], got[..8], "section 0 is untouched");
    }

    /// A note straddling the boundary: its note-off lands where the SEAM
    /// says (the tail of the note runs at the new tempo).
    #[test]
    fn v420_note_straddling_a_boundary_spans_both_tempos() {
        let c = two_sections().compile(SR);
        let mut pat = Pattern::new(120);
        pat.len_ticks = 12 * PPQ as u32;
        // starts 1 quarter before the boundary, 3 quarters long
        pat.notes.push(note(7 * PPQ as u32, 3 * PPQ as u32));
        let mut ev = Vec::new();
        stage_midi_events(&pat, &rhythm_clip(0), SR, TickCtx::new(Some(&c), SR), &mut ev);
        let on = ev.iter().find(|e| e.1 == 3).unwrap().0;
        let off = ev.iter().find(|e| e.1 == 0).unwrap().0;
        assert_eq!(on, 7 * 24_000);
        // 1 quarter at 120 (to 192000) + 2 quarters at 90 (64000)
        assert_eq!(off, 192_000 + 64_000);
    }

    /// A clip placed INSIDE section 1 plays at that section's tempo (the
    /// walk starts at the clip, not at bar 0).
    #[test]
    fn v420_clip_inside_a_later_section_uses_its_tempo() {
        let c = two_sections().compile(SR);
        let mut pat = Pattern::new(120); // authored at 120, plays at 90
        pat.notes.push(note(PPQ as u32, 120));
        let cl = rhythm_clip(200_000);
        let mut ev = Vec::new();
        stage_midi_events(&pat, &cl, SR, TickCtx::new(Some(&c), SR), &mut ev);
        assert_eq!(ons(&ev), vec![200_000 + 32_000]);
    }

    /// `Clip.cut` (head trim) stays pattern-relative: the surviving notes
    /// keep their walked positions measured from the clip start.
    #[test]
    fn v420_cut_head_walks_from_the_clip_start() {
        let c = two_sections().compile(SR);
        let pat = pat12();
        let mut cl = rhythm_clip(100_000);
        cl.cut = 48_000; // 2 quarters of pattern time at 120 bpm
        let mut ev = Vec::new();
        stage_midi_events(&pat, &cl, SR, TickCtx::new(Some(&c), SR), &mut ev);
        let got = ons(&ev);
        assert_eq!(got.len(), 10, "quarters 0,1 trimmed away");
        // quarter 2 sits at the clip start; quarter q at walk((q-2)*PPQ).
        for (i, g) in got.iter().enumerate() {
            let q = i as u32 + 2;
            assert_eq!(*g, 100_000 + c.walk_len(100_000, (q - 2) * PPQ as u32), "q={q}");
        }
    }

    /// ACCEPTANCE 2: a single-section map (or none, or a wrong-rate one) is
    /// BYTE-IDENTICAL to the legacy path for every staged lane, over the
    /// bpm x clip-offset x cut sweep.
    #[test]
    fn v420_single_section_is_byte_identical_to_legacy() {
        let mut base = pat12();
        base.ccs.push(crate::midipat::Cc { at: 100, ch: 0, num: 1, val: 5 });
        for bpm in [20u32, 77, 90, 120, 133, 300] {
            let one = TempoMap::single(bpm, 4, 1).compile(SR);
            let other_rate = TempoMap::single(bpm, 4, 1).compile(44_100);
            let mut p = base.clone();
            p.bpm = bpm as u16;
            for (pos, cut) in [(0u64, 0u64), (12_345, 0), (7, 4_321)] {
                let mut cl = Clip::new(0, pos);
                cl.cut = cut;
                let mut a = Vec::new();
                stage_midi_events(&p, &cl, SR, TickCtx::legacy(), &mut a);
                for ctx in [
                    TickCtx::new(Some(&one), SR),
                    TickCtx::new(None, SR),
                    TickCtx::new(Some(&other_rate), SR),
                ] {
                    assert!(!ctx.follows_map());
                    let mut b = Vec::new();
                    stage_midi_events(&p, &cl, SR, ctx, &mut b);
                    assert_eq!(a, b, "bpm {bpm} pos {pos} cut {cut}");
                }
            }
        }
    }

    /// The RT stager (`stage_track_events`) follows the map block by block:
    /// every note-on lands at the seam sample, offsets are block-relative.
    #[test]
    fn v420_rt_stager_follows_the_map_across_blocks() {
        let c = two_sections().compile(SR);
        let pat = pat12();
        let mut arr = Arrangement::default();
        arr.insert(0, 0, rhythm_clip(0));
        let cache: Vec<Option<Arc<Pattern>>> = vec![Some(Arc::new(pat))];
        const BLOCK: usize = 512;
        let mut abs = Vec::new();
        let mut ring = 0u64;
        for p0 in (0..300_000usize).step_by(BLOCK) {
            let mut ev = Vec::new();
            stage_track_events(
                0, &arr, &cache, &[], &[], false, true, p0 as u64, (p0 + BLOCK) as u64, BLOCK,
                SR, TickCtx::new(Some(&c), SR), &mut ev, &mut ring, None,
            );
            for e in ev.iter().filter(|e| e.1 == 3) {
                abs.push(p0 as u64 + e.0 as u64);
            }
        }
        let want: Vec<u64> = (0..12u32).map(|q| c.walk_ticks(0, q * PPQ as u32)).collect();
        assert_eq!(abs, want);
    }

    /// Engine publish seam: `set_tempo_map` bumps the gen, round-trips the
    /// Arc, and clears with `None`.
    #[test]
    fn v420_engine_publishes_the_tempo_map() {
        let e = Engine::new();
        assert!(e.tempo_map().is_none());
        let g0 = e.tempo_gen();
        let m = Arc::new(two_sections().compile(SR));
        e.set_tempo_map(Some(m.clone()));
        assert_eq!(e.tempo_gen(), g0 + 1);
        assert_eq!(e.tempo_map().unwrap().len(), 2);
        e.set_tempo_map(None);
        assert!(e.tempo_map().is_none());
        assert_eq!(e.tempo_gen(), g0 + 2);
    }

    /// Offline sync push: a multi-section map reports the playing section's
    /// tempo, its bar length in quarters and the CONTINUOUS quarter
    /// position; a single-section map (or none) keeps the legacy numbers.
    #[test]
    fn v420_sync_push_follows_the_map() {
        let e = Engine::new();
        let legacy = offline_sync(&e, SR, 96_000);
        e.set_tempo_map(Some(Arc::new(TempoMap::single(120, 4, 1).compile(SR))));
        let one = offline_sync(&e, SR, 96_000);
        assert_eq!(legacy.bpm.to_bits(), one.bpm.to_bits());
        assert_eq!(legacy.pos_beats.to_bits(), one.pos_beats.to_bits());
        let c = Arc::new(two_sections().compile(SR));
        e.set_tempo_map(Some(c.clone()));
        let s0 = offline_sync(&e, SR, 96_000); // 4 quarters in, section 0
        assert_eq!((s0.bpm, s0.beats_per_bar, s0.pos_beats), (120.0, 4.0, 4.0));
        let s1 = offline_sync(&e, SR, 192_000 + 32_000); // 1 quarter into 3/4 @ 90
        assert_eq!((s1.bpm, s1.beats_per_bar), (90.0, 3.0));
        assert!((s1.pos_beats - 9.0).abs() < 1e-9, "pos_beats {}", s1.pos_beats);
    }
}

/// v431 (card t_6b784bc9, docs/TEMPO-MAP-DESIGN.md 6.2/7): PRESERVE RHYTHM
/// audio clips are time-stretched across tempo sections; PRESERVE TIME (the
/// default) is the pre-v431 render, byte-identical.
#[cfg(test)]
mod v431_tests {
    use super::*;
    use crate::arrange::Clip;
    use crate::tempo::{Follow, TempoMap};

    const SR: u32 = 48_000;
    /// 4 bars of 4/4 @ 120 bpm = 16 quarters x 24000 spq.
    const CLIP: usize = 384_000;

    /// 120 bpm for 2 bars (192 000 samples), then 90 bpm.
    fn map() -> Arc<crate::tempo::CompiledMap> {
        let mut m = TempoMap::single(120, 4, 1);
        let b = m.insert(2).unwrap();
        m.set(b, 90, 4, 4, 1).unwrap();
        Arc::new(m.compile(SR))
    }

    fn tone() -> Arc<[f32]> {
        (0..CLIP)
            .map(|i| 0.5 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / SR as f32).sin())
            .collect::<Vec<f32>>()
            .into()
    }

    /// Engine holding ONE 4-bar tone clip at 0 with the given mode/map.
    fn engine(follow: Follow, m: Option<Arc<crate::tempo::CompiledMap>>) -> Arc<Engine> {
        let e = Engine::new();
        e.set_sample_rate(SR);
        e.set_tempo_map(m);
        let mut cl = Clip::new(0, 0);
        cl.follow = follow;
        let mut arr = Arrangement::new();
        arr.insert(0, 0, cl);
        e.set_project(Arc::new(vec![tone()]), Arc::new(arr), CLIP as u64);
        e
    }

    fn render(e: &Engine) -> Vec<f32> {
        e.render_project().expect("project renders")
    }

    /// Index one past the last non-silent sample.
    fn sounding_len(v: &[f32]) -> usize {
        v.iter().rposition(|x| x.abs() > 1e-4).map(|i| i + 1).unwrap_or(0)
    }

    fn bits(v: &[f32]) -> Vec<u32> {
        v.iter().map(|x| x.to_bits()).collect()
    }

    /// The definition at the 120 -> 90 boundary: 8 quarters play in the
    /// 120 section, 8 more in the 90 section (32 000 spq).
    #[test]
    fn v431_warp_segments_follow_the_definition() {
        let segs = map().warp_segments(0, CLIP as u64, 120);
        let v: Vec<(u64, u64)> = segs.iter().map(|s| (s.in_len, s.out_len)).collect();
        assert_eq!(v, vec![(192_000, 192_000), (192_000, 256_000)]);
        // A clip wholly inside the 90 section whose native tempo is the
        // section's own: nothing to stretch.
        let inside = map().warp_segments(192_000, 64_000, 90);
        assert!(inside.iter().all(|s| s.is_identity()), "{inside:?}");
        // Native 120 audio laid wholly inside 90: ratio 4/3 over one segment.
        let one = map().warp_segments(192_000, 48_000, 120);
        assert_eq!(one.len(), 1);
        assert_eq!((one[0].in_len, one[0].out_len), (48_000, 64_000));
    }

    /// PRESERVE RHYTHM: rendered length = the stretched definition.
    #[test]
    fn v431_rhythm_render_length_matches_the_definition() {
        let e = engine(Follow::Rhythm, Some(map()));
        let out = render(&e);
        let n = sounding_len(&out);
        assert!(n.abs_diff(448_000) <= 8, "rhythm length {n}, want 448000 (192000 + 256000)");
        assert!(e.proj_len() >= 448_000, "project grew to hold the stretched clip");
    }

    /// PRESERVE TIME: plays at native speed whatever the map says.
    #[test]
    fn v431_time_render_length_is_native() {
        let e = engine(Follow::Time, Some(map()));
        let out = render(&e);
        assert!(sounding_len(&out).abs_diff(CLIP) <= 8, "time length {}", sounding_len(&out));
    }

    /// No clicks at the seam: peak stays at the source's, and the largest
    /// sample-to-sample step around the boundary stays within ~2x the
    /// source's own maximum slope (a raw concatenation of two phases of a
    /// 440 Hz tone jumps by far more).
    #[test]
    fn v431_rhythm_seam_has_no_click() {
        let e = engine(Follow::Rhythm, Some(map()));
        let out = render(&e);
        let peak = out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!((0.45..=0.56).contains(&peak), "peak {peak}");
        let slope = 0.5 * 2.0 * std::f32::consts::PI * 440.0 / SR as f32; // ~0.0288
        let seam = 192_000usize;
        let mut worst = 0.0f32;
        for i in (seam - 2048)..(seam + 2048) {
            worst = worst.max((out[i + 1] - out[i]).abs());
        }
        assert!(worst < 2.0 * slope, "seam step {worst} vs source slope {slope}");
        // And nowhere else in the clip either.
        let all = out[..440_000].windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(all < 2.0 * slope, "max step {all} vs {slope}");
    }

    /// DEFAULT = the pre-v431 render, byte-identical: a Time clip under a
    /// multi-section map renders the same bits as with no map at all, and a
    /// Rhythm clip with no map / one section is identical too.
    #[test]
    fn v431_default_mode_render_is_byte_identical() {
        let none = bits(&render(&engine(Follow::Time, None)));
        assert_eq!(none, bits(&render(&engine(Follow::Time, Some(map())))));
        assert_eq!(none, bits(&render(&engine(Follow::Rhythm, None))));
        let one = Arc::new(TempoMap::single(120, 4, 1).compile(SR));
        assert_eq!(none, bits(&render(&engine(Follow::Rhythm, Some(one)))));
        // Anti-vacuity: the Rhythm render under the 2-section map differs.
        assert_ne!(none, bits(&render(&engine(Follow::Rhythm, Some(map())))));
    }

    /// A map edit AFTER the project push re-warps (and clearing the map
    /// restores the native render) without a second set_project.
    #[test]
    fn v431_map_edit_rewarps_published_clip() {
        let e = engine(Follow::Rhythm, None);
        let native = sounding_len(&render(&e));
        assert!(native.abs_diff(CLIP) <= 8);
        e.set_tempo_map(Some(map()));
        assert!(sounding_len(&render(&e)).abs_diff(448_000) <= 8);
        e.set_tempo_map(None);
        assert!(sounding_len(&render(&e)).abs_diff(CLIP) <= 8);
    }

    /// Warp bake is cached: the same source/segments hit one buffer.
    #[test]
    fn v431_bake_is_cached_per_source_and_segments() {
        let e = engine(Follow::Rhythm, Some(map()));
        let a1 = e.assets();
        let (sa, sr, _) = e.src_proj.lock().unwrap().clone().unwrap();
        e.set_project(sa, sr, CLIP as u64);
        let a2 = e.assets();
        assert_eq!(a1.len(), 2, "source + one baked buffer");
        assert!(Arc::ptr_eq(&a1[1], &a2[1]), "re-publish reuses the bake");
        assert_eq!(e.bake_cache.lock().unwrap().len(), 1);
    }
}

/// v429 (tm-toggle-midi, t_4f26892d): MIDI clips honor the per-clip
/// preserve-rhythm / preserve-time toggle across a tempo change.
#[cfg(test)]
mod v429_tests {
    use super::*;
    use crate::arrange::{Arrangement, Clip};
    use crate::midipat::{Note, Pattern, PPQ};
    use crate::tempo::{Follow, TempoMap, TickCtx};

    const SR: u32 = 48_000;

    /// 120 bpm for 2 bars of 4/4, then 60 bpm.
    fn map() -> TempoMap {
        let mut m = TempoMap::single(120, 4, 1);
        let b = m.insert(2).unwrap();
        m.set(b, 60, 4, 4, 1).unwrap();
        m
    }

    fn pat() -> Pattern {
        let mut p = Pattern::new(120);
        p.len_ticks = 12 * PPQ as u32;
        for q in 0..12u32 {
            p.notes.push(Note { ch: 0, note: 60, vel: 100, press: 0, start: q * PPQ as u32, len: 120, bend: None });
        }
        p
    }

    fn ons(ev: &[(u64, u8, u8, u8, u8)]) -> Vec<u64> {
        let mut v: Vec<u64> = ev.iter().filter(|e| e.1 == 3).map(|e| e.0).collect();
        v.sort_unstable();
        v
    }

    fn stage(mode: Follow) -> Vec<u64> {
        let c = map().compile(SR);
        let mut cl = Clip::new(0, 0);
        cl.follow = mode;
        let mut ev = Vec::new();
        stage_midi_events(&pat(), &cl, SR, TickCtx::new(Some(&c), SR), &mut ev);
        ons(&ev)
    }

    /// RHYTHM: beat positions kept, wall-time stretches - notes after the
    /// boundary (bar 2 = 192000) sit 48000 samples apart (60 bpm).
    #[test]
    fn v429_rhythm_clip_keeps_beats_and_stretches_wall_time() {
        let got = stage(Follow::Rhythm);
        let want: Vec<u64> = (0..12u64)
            .map(|q| if q < 8 { q * 24_000 } else { 192_000 + (q - 8) * 48_000 })
            .collect();
        assert_eq!(got, want);
    }

    /// TIME: wall-time positions kept (pattern's own 120 bpm), beats shift
    /// - the map's tempo change never moves a note.
    #[test]
    fn v429_time_clip_keeps_wall_time_across_the_change() {
        let got = stage(Follow::Time);
        let want: Vec<u64> = (0..12u64).map(|q| q * 24_000).collect();
        assert_eq!(got, want);
    }

    /// DEFAULT = pre-v429: a fresh clip is `Time` and stages byte-identical to
    /// the legacy (map-less) path, for the whole event list.
    #[test]
    fn v429_default_mode_is_todays_behavior_exactly() {
        assert_eq!(Clip::new(0, 0).follow, Follow::Time);
        let c = map().compile(SR);
        for (pos, cut) in [(0u64, 0u64), (150_000, 0), (30_000, 24_000)] {
            let mut cl = Clip::new(0, pos);
            cl.cut = cut;
            let (mut a, mut b) = (Vec::new(), Vec::new());
            stage_midi_events(&pat(), &cl, SR, TickCtx::legacy(), &mut a);
            stage_midi_events(&pat(), &cl, SR, TickCtx::new(Some(&c), SR), &mut b);
            assert_eq!(a, b, "pos {pos} cut {cut}");
        }
    }

    /// The RT block stager honors the toggle per clip.
    #[test]
    fn v429_rt_stager_gates_the_walk_per_clip() {
        let c = map().compile(SR);
        let mut abs: [Vec<u64>; 2] = [Vec::new(), Vec::new()];
        for (i, mode) in [Follow::Time, Follow::Rhythm].into_iter().enumerate() {
            let mut cl = Clip::new(0, 0);
            cl.follow = mode;
            let mut arr = Arrangement::default();
            arr.insert(0, 0, cl);
            let cache: Vec<Option<Arc<Pattern>>> = vec![Some(Arc::new(pat()))];
            let mut ring = 0u64;
            const BLOCK: usize = 512;
            for p0 in (0..700_000usize).step_by(BLOCK) {
                let mut ev = Vec::new();
                stage_track_events(
                    0, &arr, &cache, &[], &[], false, true, p0 as u64, (p0 + BLOCK) as u64, BLOCK,
                    SR, TickCtx::new(Some(&c), SR), &mut ev, &mut ring, None,
                );
                for e in ev.iter().filter(|e| e.1 == 3) {
                    abs[i].push(p0 as u64 + e.0 as u64);
                }
            }
        }
        assert_eq!(abs[0], (0..12u64).map(|q| q * 24_000).collect::<Vec<_>>());
        assert_eq!(abs[1][8], 192_000);
        assert_eq!(abs[1][9], 240_000);
        assert_ne!(abs[0], abs[1]);
    }

    /// Clip length follows the mode: a Rhythm clip's `alen` is the walked
    /// span (2 bars at 120 + 4 quarters at 60), a Time clip's the pattern's.
    #[test]
    fn v429_clip_length_follows_the_mode() {
        let c = map().compile(SR);
        let tc = TickCtx::new(Some(&c), SR);
        let p = pat();
        let mut cl = Clip::new(0, 0);
        assert_eq!(tc.alen(&p, &cl, SR), p.len_samples(SR));
        cl.follow = Follow::Rhythm;
        assert_eq!(tc.alen(&p, &cl, SR), 192_000 + 4 * 48_000);
    }
}

// ---- v439 (card t_7474aac2): COUNT-IN before a recording starts ------------
// The RT half is driven through `process_block` (new_proc + stub BlockIo, the
// v117/v281 idiom): 120 bpm 4/4 @ 48k = 24000 samples per beat, so a 2-bar
// count-in is 8 clicks and a 192000-sample lead-in.
#[cfg(test)]
mod v439_tests {
    use super::*;

    const SR: u32 = 48_000;
    const BEAT: usize = 24_000;

    /// Slot 0 serves both directions; the input is a unique ramp
    /// (`base + i + 1`) so a take's first sample names its source frame.
    struct Io {
        inp: Vec<f32>,
        out: Vec<f32>,
    }
    impl crate::backend::BlockIo for Io {
        fn in_buf(&self, slot: usize) -> *const f32 {
            if slot == 0 {
                self.inp.as_ptr()
            } else {
                std::ptr::null()
            }
        }
        fn out_buf(&self, slot: usize) -> *mut f32 {
            if slot == 0 {
                self.out.as_ptr() as *mut f32
            } else {
                std::ptr::null_mut()
            }
        }
    }

    fn rig() -> (Arc<Engine>, Proc, std::sync::mpsc::Receiver<Evt>) {
        let e = Engine::new();
        e.set_sample_rate(SR);
        // Output capture must be the CLICK only (the input monitor would
        // pass the ramp straight through).
        e.set_monitor_on(false);
        e.ensure_dev_bufs();
        let (h, rx) = std::sync::mpsc::sync_channel::<Evt>(4096);
        let p = new_proc(
            EvtTx(h),
            Arc::new(AtomicU32::new(1.0f32.to_bits())),
            Arc::new(AtomicU32::new(0)),
            Arc::new(crate::meter::MeterRing::new()),
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicU64::new(1)), // slot 0 connected as input
            Arc::new(AtomicU64::new(1)), // mono-fold output (v117 idiom)
            Arc::new(AtomicU64::new(1)),
            e.clone(),
            SR,
        );
        (e, p, rx)
    }

    /// Run `total` frames in blocks of `n` (event offsets per block via
    /// `midi_at`), returning the output stream.
    fn run(p: &mut Proc, total: usize, n: usize, midi_at: &dyn Fn(usize) -> Vec<(u32, Vec<u8>)>) -> Vec<f32> {
        run_from(p, 0, total, n, midi_at)
    }

    /// `base` = absolute frame of the first block (keeps the input ramp and
    /// the MIDI schedule continuous across calls).
    fn run_from(
        p: &mut Proc,
        base: usize,
        total: usize,
        n: usize,
        midi_at: &dyn Fn(usize) -> Vec<(u32, Vec<u8>)>,
    ) -> Vec<f32> {
        let mut out = Vec::with_capacity(total);
        let mut done = 0usize;
        while done < total {
            let inp: Vec<f32> = (0..n).map(|i| (base + done + i + 1) as f32).collect();
            let io = Io { inp, out: vec![0.0; n] };
            let mut evs = midi_at(base + done);
            p.process_block(n, &mut evs, &io);
            let take = n.min(total - done);
            out.extend_from_slice(&io.out[..take]);
            done += n;
        }
        out
    }

    fn no_midi(_: usize) -> Vec<(u32, Vec<u8>)> {
        Vec::new()
    }

    /// Onsets of the click stream: first non-silent sample after >= 2000
    /// silent ones, with the click's peak.
    fn onsets(out: &[f32]) -> Vec<(usize, f32)> {
        let mut v = Vec::new();
        let mut quiet = 100_000usize;
        let mut cur: Option<(usize, f32)> = None;
        for (i, s) in out.iter().enumerate() {
            if s.abs() > 1e-6 {
                if quiet >= 2000 {
                    if let Some(c) = cur.take() {
                        v.push(c);
                    }
                    cur = Some((i, 0.0));
                }
                if let Some(c) = cur.as_mut() {
                    c.1 = c.1.max(s.abs());
                }
                quiet = 0;
            } else {
                quiet += 1;
            }
        }
        if let Some(c) = cur {
            v.push(c);
        }
        v
    }

    fn arm_audio_take(e: &Engine) {
        e.set_recording(true);
        e.start_rec(0);
        assert_eq!(e.rec_state_of(0), TR_REC);
    }

    #[test]
    fn v439_two_bar_count_in_eight_clicks_then_take_on_the_downbeat() {
        let (e, mut p, _rx) = rig();
        arm_audio_take(&e);
        e.request_count_in(2);
        e.set_transport(true);
        // 777-frame blocks: the downbeat (192000) lands MID-block, so the
        // sample-exact split is what is under test, not block alignment.
        let blocks = (192_000 + 6_000) / 777 + 1;
        let total = blocks * 777;
        let after = total - 192_000; // frames past the downbeat
        let out = run(&mut p, total, 777, &no_midi);
        // metronome is OFF (default) yet the lead-in clicked: 8 clicks, on
        // the beat grid, bar accent (tone 0 = loudest) on 0 and 4.
        assert!(!e.metro().0, "metronome stays off");
        let on = onsets(&out[..192_000]);
        assert_eq!(on.len(), 8, "8 clicks precede the downbeat: {on:?}");
        for (k, (at, _)) in on.iter().enumerate() {
            assert!(
                (k * BEAT..=k * BEAT + 2).contains(at),
                "click {k} at {at}, wanted {}",
                k * BEAT
            );
        }
        assert!(on[0].1 > on[1].1 * 1.2 && on[4].1 > on[5].1 * 1.2, "bar accents: {on:?}");
        assert_eq!(onsets(&out[192_000..]).len(), 0, "no clicks after the downbeat (metro off)");
        // The playhead held for the whole lead-in and runs from the
        // downbeat: 6000 frames after it.
        assert_eq!(e.pos(), after as u64, "playhead = frames since the downbeat");
        assert_eq!(e.rec_at(0), 0, "take lands at the playhead it was armed on");
        assert!(!e.counting_in(), "lead-in finished");
        // The take: its FIRST sample is input frame 192000 (value 192001),
        // contiguous after, exactly 6000 long — no extra latency.
        let n = e.fan_frames_of(0) as usize;
        assert_eq!(n, after, "capture ran only from the downbeat");
        let take = e.copy_dev_take(0, 0);
        assert_eq!(take[0], 192_001.0, "take's first sample = the downbeat frame");
        assert_eq!(take[after - 1], (192_000 + after) as f32);
        assert!(take.windows(2).all(|w| w[1] == w[0] + 1.0), "contiguous, no gap");
    }

    /// v1380: a lone section of `num`/`den` published to the engine.
    fn lone(e: &Engine, bpm: u32, num: u32, den: u32) {
        let mut m = crate::tempo::TempoMap::single(bpm, num, 1);
        m.set(0, bpm, num, den, 1).unwrap();
        e.set_tempo_map(Some(Arc::new(m.compile(SR))));
        e.metro_bpm.store(bpm, Ordering::Relaxed);
        e.metro_num.store(num, Ordering::Relaxed);
        e.metro_sub.store(1, Ordering::Relaxed);
    }

    #[test]
    fn v1380_lone_section_beat_value_sets_the_click_and_bar_accent() {
        let (e, mut p, _rx) = rig();
        lone(&e, 120, 3, 8);
        e.metro_on.store(1, Ordering::Relaxed);
        e.set_transport(true);
        let on = onsets(&run(&mut p, 7 * BEAT / 2, 640, &no_midi));
        assert_eq!(on.len(), 7, "an eighth is half a quarter: {on:?}");
        for (k, (at, _)) in on.iter().enumerate() {
            assert!((k * BEAT / 2..=k * BEAT / 2 + 2).contains(at), "click {k} at {at}");
        }
        assert!(on[0].1 > on[1].1 * 1.2 && on[3].1 > on[4].1 * 1.2, "accent every 3: {on:?}");
    }

    /// A wider grid numbers the same playhead lower: the click must carry on
    /// from there, whether the beat value or the tempo widened it.
    #[test]
    fn v1380_widening_the_click_mid_play_keeps_it_ticking() {
        for (bpm, den) in [(120, 4), (60, 8), (60, 4)] {
            let (e, mut p, _rx) = rig();
            lone(&e, 120, 4, 8);
            e.metro_on.store(1, Ordering::Relaxed);
            e.set_transport(true);
            let played = 20 * BEAT;
            run(&mut p, played, 640, &no_midi);
            lone(&e, bpm, 4, den);
            let beat = BEAT * 120 / bpm as usize * 4 / den as usize;
            let out = run_from(&mut p, played, 3 * beat, 640, &no_midi);
            let on = onsets(&out);
            assert_eq!(on.len(), 3, "{bpm} bpm 1/{den}: {on:?}");
        }
    }

    #[test]
    fn v1380_count_in_sync_and_plugin_transport_use_the_beat_value() {
        let (e, mut p, _rx) = rig();
        lone(&e, 120, 3, 8);
        arm_audio_take(&e);
        e.request_count_in(1);
        e.set_transport(true);
        let out = run(&mut p, 2 * BEAT, 640, &no_midi);
        let on = onsets(&out[..3 * BEAT / 2]);
        assert_eq!(on.len(), 3, "three eighths of lead-in: {on:?}");
        assert_eq!(e.pos(), (BEAT / 2) as u64, "the take starts after one 3/8 bar");

        let at = 4 * BEAT as i64; // four quarters = 2 bars of 3/8 plus two eighths
        for tp in [offline_host_tp(&e, SR, at), p.host_tp_for(&p.sync_for(at as u64, true))] {
            assert_eq!((tp.num, tp.den, tp.bar_number), (3, 8, 2));
            assert!((tp.bar_start_q - 3.0).abs() < 1e-9, "bar edge {}", tp.bar_start_q);
            assert!((tp.pos_q - 4.0).abs() < 1e-9);
        }
        assert_eq!(offline_sync(&e, SR, at).beats_per_bar, 1.5);
        assert_eq!(p.sync_for(at as u64, true).beats_per_bar, 1.5);
    }

    #[test]
    fn v439_count_in_zero_is_byte_identical_to_no_count_in() {
        let run_one = |poke: bool| {
            let (e, mut p, _rx) = rig();
            e.metro_on.store(1, Ordering::Relaxed);
            arm_audio_take(&e);
            if poke {
                e.request_count_in(0);
            }
            e.set_transport(true);
            let out = run(&mut p, 50_560, 640, &no_midi);
            let take = e.copy_dev_take(0, 0).to_vec();
            (out, take, e.pos())
        };
        let a = run_one(false);
        let b = run_one(true);
        assert_eq!(a.0.iter().map(|v| v.to_bits()).collect::<Vec<_>>(), b.0.iter().map(|v| v.to_bits()).collect::<Vec<_>>());
        assert_eq!(a.1, b.1);
        assert_eq!(a.2, b.2);
        assert_eq!(a.1[0], 1.0, "no lead-in: the take starts on input frame 0");
        assert_eq!(a.2, 50_560);
        // anything outside {0,1,2,4} sanitizes to off
        let (e, _p, _rx) = rig();
        e.request_count_in(3);
        assert_eq!(e.count_in_request(), 0);
        e.request_count_in(4);
        assert_eq!(e.count_in_request(), 4);
    }

    #[test]
    fn v439_loop_record_starts_on_the_downbeat_and_wraps_after() {
        let (e, mut p, rx) = rig();
        e.set_project(Arc::new(vec![]), Arc::new(Arrangement::new()), 96_000);
        e.set_loop_region(0, 96_000);
        e.set_loop_tl(true);
        e.set_rec_loop(0, true);
        arm_audio_take(&e);
        e.request_count_in(1);
        e.set_transport(true);
        // 1 bar = 96000 samples = the whole loop region: the lead-in must
        // NOT wrap/commit anything, the take starts clean at the downbeat.
        run(&mut p, 96_000, 1000, &no_midi);
        assert_eq!(e.claim_takes(), 0, "no pass committed during the lead-in");
        assert_eq!(e.rec_len_of(0), 0, "nothing captured during the lead-in");
        assert!(e.rec_is_loop(0));
        // First loop pass: capture from the downbeat, wrap commits it.
        run_from(&mut p, 96_000, 96_000, 1000, &no_midi);
        let got = e.claim_takes();
        assert_eq!(got & 1, 1, "the first loop pass committed at the wrap");
        assert_eq!(e.rec_at(0), 0);
        let first = e.rec_read(0, 0);
        assert_eq!(first, 96_001.0, "loop pass starts on the downbeat frame");
        drop(rx);
    }

    #[test]
    fn v439_arming_while_rolling_never_counts_in() {
        // "Punch" style: the transport is already running when the recorder
        // arms — the request is dropped and the take starts right there.
        let (e, mut p, _rx) = rig();
        e.set_transport(true);
        run(&mut p, 5_000, 500, &no_midi);
        assert_eq!(e.pos(), 5_000);
        arm_audio_take(&e);
        e.request_count_in(2);
        let out = run(&mut p, 4_000, 500, &no_midi);
        assert!(!e.counting_in());
        assert_eq!(e.count_in_request(), 0, "stale request dropped");
        assert_eq!(onsets(&out).len(), 0, "no clicks");
        assert_eq!(e.pos(), 9_000, "playhead never held");
        assert_eq!(e.rec_at(0), 5_000);
        assert_eq!(e.copy_dev_take(0, 0)[0], 1.0 + 0.0, "take begins on the first block after arming");
    }

    #[test]
    fn v439_midi_events_survive_the_downbeat_split() {
        let (e, mut p, rx) = rig();
        e.set_transport(false);
        e.request_count_in(1); // 96000-sample lead-in
        e.set_transport(true);
        // Block 96 (frames 95808..96000+...) with n=1000: downbeat at 96000
        // sits at offset 192 of the block starting at 95808? use n=1000
        // blocks: block 95 covers 95000..96000 (pure lead-in); use n=777.
        let ev = |done: usize| -> Vec<(u32, Vec<u8>)> {
            if done == 95_571 {
                // offset 10 = lead-in side, offset 500 = past the downbeat
                vec![(10, vec![0x90, 60, 100]), (500, vec![0x80, 60, 0])]
            } else {
                Vec::new()
            }
        };
        run(&mut p, 97_000, 777, &ev);
        let mut seen = 0;
        while let Ok(m) = rx.try_recv() {
            if matches!(m, Evt::Midi(_)) {
                seen += 1;
            }
        }
        assert_eq!(seen, 2, "events either side of the downbeat both reach the GUI");
    }

    #[test]
    fn v439_stop_cancels_a_running_count_in() {
        let (e, mut p, _rx) = rig();
        e.request_count_in(2);
        e.set_transport(true);
        run(&mut p, 10_000, 500, &no_midi);
        assert!(e.counting_in(), "lead-in running");
        assert_eq!(e.pos(), 0, "playhead held");
        e.set_transport(false);
        run(&mut p, 1_000, 500, &no_midi);
        assert!(!e.counting_in(), "stop ended the lead-in");
        assert_eq!(e.pos(), 0);
    }

    #[test]
    fn v439_config_roundtrip_and_sanitize() {
        use crate::config::Config;
        assert_eq!(Config::default().count_in_bars, 0, "default off");
        for ok in [0u32, 1, 2, 4] {
            let c = Config { count_in_bars: ok, ..Config::default() };
            let j = serde_json::to_string(&c).unwrap();
            let back: Config = serde_json::from_str(&j).unwrap();
            assert_eq!(back.count_in_bars, ok);
        }
        let bad: Config = serde_json::from_str(r#"{"count_in_bars": 3}"#).unwrap();
        assert_eq!(bad.count_in_bars, 0, "an unoffered length loads as off");
        let old: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(old.count_in_bars, 0, "pre-v439 files load as off");
    }

    /// Source pins (unique active call sites): the wrapper delegates with no
    /// lead-in, the core gates capture/transport on `cin_mode`.
    #[test]
    fn v439_rt_wiring_is_pinned() {
        let src = include_str!("mod.rs").replace("\r\n", "\n");
        let active = |needle: &str| {
            src.lines()
                .filter(|l| !l.trim_start().starts_with("//"))
                .filter(|l| l.contains(needle))
                .count()
        };
        for needle in [
            concat!("return self.process_block_core", "(n, midi, io);"),
            concat!("let transport = self.engine.transport_on() ", "&& !self.cin_mode;"),
            concat!("if any_rec ", "&& !self.cin_mode {"),
            concat!("if live ", "&& self.cin_mode {"),
        ] {
            assert_eq!(active(needle), 1, "unique active site: {needle}");
        }
    }
}

/// v520 (card t_d2de8ad2): hosted plugins receive the engine transport.
/// Seam pins — the format pins (vsthost/claphost `v520_*`) prove the
/// host->plugin hop per format; these prove the ENGINE hands the right
/// snapshot to every plugin call site (chain slot, instrument, offline).
#[cfg(test)]
mod v520_tests {
    use super::*;
    use crate::tempo::TempoMap;
    use crate::vsthost::HostTransport;

    const SR: u32 = 48_000;

    /// Records every transport pushed before a process call.
    #[derive(Default)]
    struct Rec {
        tp: std::sync::Mutex<Vec<HostTransport>>,
    }
    impl crate::vsthost::StageEntry for Rec {
        fn name(&self) -> &str {
            "v520-rec"
        }
        fn path(&self) -> &std::path::Path {
            std::path::Path::new("v520-rec")
        }
        fn spec(&self) -> &(std::path::PathBuf, crate::vsthost::VstKind) {
            static S: std::sync::OnceLock<(std::path::PathBuf, crate::vsthost::VstKind)> =
                std::sync::OnceLock::new();
            S.get_or_init(|| (std::path::PathBuf::from("v520-rec"), crate::vsthost::VstKind::V2))
        }
        fn kind(&self) -> crate::vsthost::VstKind {
            crate::vsthost::VstKind::V2
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn descs(&self) -> &[crate::vsthost::VstParamDesc] {
            &[]
        }
        fn params(&self) -> &std::sync::Arc<crate::vsthost::VstParams> {
            static P: std::sync::OnceLock<std::sync::Arc<crate::vsthost::VstParams>> =
                std::sync::OnceLock::new();
            P.get_or_init(|| crate::vsthost::VstParams::new(&[]))
        }
        fn has_editor(&self) -> bool {
            false
        }
        fn set_param(&self, _i: usize, _v: f32) {}
        fn set_param_rt(&self, _i: usize, _v: f32) {}
        fn set_transport(&self, t: &HostTransport) {
            self.tp.lock().unwrap().push(*t);
        }
        fn process(&self, i: &[f32], o: &mut [f32]) {
            let n = i.len().min(o.len());
            o[..n].copy_from_slice(&i[..n]);
        }
        fn process_with_midi(&self, i: &[f32], o: &mut [f32], _e: &[(usize, [u8; 3])]) {
            self.process(i, o);
        }
        fn all_notes_off(&self) {}
        fn flush(&self) {}
        fn midi_drops(&self) -> u64 {
            0
        }
    }

    fn proc_for(e: &Arc<Engine>) -> Proc {
        // v570: single RT-harness proc home (mask_in 0, 48 kHz == SR here).
        super::tests::v117_proc(e)
    }

    /// Run one chain block with the engine's current transport and return
    /// what the plugin slot was handed.
    fn chain_tp(e: &Arc<Engine>, p0: u64, playing: bool) -> HostTransport {
        let rec = Arc::new(Rec::default());
        e.set_track_fx(
            0,
            TrackFx {
                slots: Arc::new(vec![FxSlot::vst(rec.clone())]),
            },
        );
        let mut p = proc_for(e);
        p.refresh_sync(p0, playing);
        let n = 8usize;
        let (mut buf, mut buf2, mut tmp) = (vec![0.5f32; n], vec![0.5f32; n], vec![0.0f32; n]);
        p.run_chain_block(0, &mut buf, &mut buf2, &mut tmp, &[], &[]);
        let got = rec.tp.lock().unwrap();
        assert_eq!(got.len(), 1, "the plugin slot got exactly one transport push per block");
        got[0]
    }

    /// Legacy single-tempo project: the plugin slot sees the ENGINE tempo
    /// (not the 120 BPM default), metro_num as the numerator, the playing
    /// flag and the playhead's quarter position.
    #[test]
    fn v520_chain_slot_sees_engine_tempo_signature_playing() {
        let e = Engine::new();
        e.metro_bpm.store(77, Ordering::Relaxed);
        e.metro_num.store(3, Ordering::Relaxed);
        // 77 BPM @ 48k: 4 quarters in.
        let at = (4.0 * 60.0 * SR as f64 / 77.0).round() as u64;
        let t = chain_tp(&e, at, true);
        assert_eq!(t.bpm, 77.0, "project tempo, not 120");
        assert_eq!((t.num, t.den), (3, 4));
        assert!(t.playing);
        assert!((t.pos_q - 4.0).abs() < 1e-3, "pos_q {}", t.pos_q);
        assert_eq!(t.pos_samples, at as i64);
        assert_eq!(t.sample_rate, SR as f64);
        // Stopped transport is pushed too (plugins react to a paused host).
        let s = chain_tp(&e, at, false);
        assert!(!s.playing, "stopped flag reaches the plugin");
        // A tempo change between blocks reaches the plugin on the next block.
        e.metro_bpm.store(133, Ordering::Relaxed);
        assert_eq!(chain_tp(&e, at, true).bpm, 133.0, "tempo change reaches the plugin");
    }

    /// Multi-section tempo map: at a playhead inside the 3/4 @ 90 section
    /// the plugin reads that SECTION's tempo + exact signature + bar edge
    /// (the engine's "tempo map at the playhead").
    #[test]
    fn v520_chain_slot_follows_the_tempo_map_at_the_playhead() {
        let e = Engine::new();
        let mut m = TempoMap::single(120, 4, 1);
        let b = m.insert(2).unwrap();
        m.set(b, 90, 3, 4, 1).unwrap();
        e.set_tempo_map(Some(Arc::new(m.compile(SR))));
        // Section 1 starts at bar 2 = 8 quarters @ 120 = 192_000 samples;
        // +32_000 = one quarter into it @ 90 BPM (32_000 samples/quarter).
        let t = chain_tp(&e, 192_000 + 32_000, true);
        assert_eq!((t.bpm, t.num, t.den), (90.0, 3, 4));
        assert!((t.pos_q - 9.0).abs() < 1e-9, "continuous quarters {}", t.pos_q);
        assert_eq!(t.bar_number, 2, "bar counter continues across the boundary");
        assert!((t.bar_start_q - 8.0).abs() < 1e-9, "bar edge {}", t.bar_start_q);
        let first = chain_tp(&e, 96_000, true);
        assert_eq!((first.bpm, first.num, first.den), (120.0, 4, 4), "section 0 unchanged");
    }

    /// Offline passes (export / bounce / audition render) hand private
    /// plugin copies the SAME tempo the live path would: `offline_host_tp`
    /// follows the map at the pass origin, and `render_midi_vst` advances
    /// it per internal chunk.
    #[test]
    fn v520_offline_pass_transport_follows_map_and_chunks() {
        let e = Engine::new();
        e.metro_bpm.store(77, Ordering::Relaxed);
        assert_eq!(offline_host_tp(&e, SR, 0).bpm, 77.0, "legacy offline tempo");
        let mut m = TempoMap::single(120, 4, 1);
        let b = m.insert(2).unwrap();
        m.set(b, 90, 3, 4, 1).unwrap();
        e.set_tempo_map(Some(Arc::new(m.compile(SR))));
        let t = offline_host_tp(&e, SR, 224_000);
        assert_eq!((t.bpm, t.num, t.den), (90.0, 3, 4), "offline pass at the 90 BPM section");
        let rec = Rec::default();
        let mut out = vec![0.0f32; 1024];
        render_midi_vst(&rec, &[], 0, 1024, &mut out, &t);
        let got = rec.tp.lock().unwrap();
        assert_eq!(got.len(), 2, "one push per internal VST_BLOCK chunk");
        assert_eq!(got[0].pos_samples, 224_000);
        assert_eq!(got[1].pos_samples, 224_000 + 512, "second chunk advanced one block");
        assert!(got[1].pos_q > got[0].pos_q, "playing transport advances");
    }

    /// Source pins (active lines only): every live instrument arm pushes
    /// the transport right before its process call, the chain Vst arm
    /// does, and the offline chain pass does. Comment lines are skipped
    /// (a commented-out call must not satisfy).
    #[test]
    fn v520_every_plugin_call_site_pushes_the_transport() {
        let src = include_str!("mod.rs").replace("\r\n", "\n");
        let cut = src.find("\n#[cfg(test)]").unwrap_or(src.len());
        let src = &src[..cut];
        let active: Vec<&str> = src
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect();
        let mut instr = 0;
        for (i, l) in active.iter().enumerate() {
            if l.contains(concat!("e.process_with_midi(&sil[", "..block_n]")) {
                instr += 1;
                assert!(
                    i > 0 && active[i - 1].contains(concat!("e.set_transport(", "&htp);")),
                    "instrument arm #{instr} must push the transport right before process_with_midi"
                );
            }
        }
        assert_eq!(instr, 5, "five live VSTi arms (clips, poly, poly editor window, audition, audition-preview)");
        assert!(
            active.iter().any(|l| l.contains(concat!("e.set_transport(", "host_tp);"))),
            "chain Vst arm pushes the block transport"
        );
        assert!(
            active.iter().any(|l| l
                .contains(concat!("pv.set_transport(&crate::vsthost::", "HostTransport::from_sync(sync));"))),
            "offline chain pass pushes the pass transport"
        );
    }
}

#[cfg(test)]
mod v710_tests {
    //! v710 (card t_473f1089): plugin-delay compensation. Fixed-latency
    //! (100-sample delay) fixtures per format under tests/fixtures/v710
    //! (scripts/porting/v710_build_fixtures.sh): VST2 `initialDelay`,
    //! VST3 `getLatencySamples`, CLAP `clap.latency`.
    use super::*;
    use crate::vsthost::{StageEntry, VstKind};

    const SR: u32 = 48_000;
    const LAT: u32 = 100;

    fn fixture(file: &str) -> std::path::PathBuf {
        let p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/v710")
            .join(file);
        assert!(p.is_file(), "v710 fixture missing: {} (run scripts/porting/v710_build_fixtures.sh)", p.display());
        p
    }

    /// (label, entry) for the three formats, opened fresh each call.
    fn open_fmt(fmt: &str) -> Arc<dyn StageEntry> {
        match fmt {
            "vst2" => {
                let f = if cfg!(windows) { "v710-lat-vst2.dll" } else { "v710-lat-vst2.so" };
                crate::vsthost::open(&fixture(f), VstKind::V2, SR, None).expect("vst2 opens").entry
            }
            "vst3" => {
                let f = if cfg!(windows) { "v710-lat-vst3.dll" } else { "v710-lat-vst3.so" };
                crate::vsthost::open(&fixture(f), VstKind::V3, SR, None).expect("vst3 opens").entry
            }
            _ => {
                let f = if cfg!(windows) { "v710-lat-win.clap" } else { "v710-lat.clap" };
                crate::vsthost::open_pid(
                    &fixture(f),
                    VstKind::Clap,
                    Some("com.slooper.fixture-lat"),
                    SR,
                    None,
                    None,
                )
                .expect("clap opens")
                .entry
            }
        }
    }

    fn argmax(v: &[f32]) -> (usize, f32) {
        v.iter()
            .enumerate()
            .fold((0, 0.0f32), |m, (i, x)| if x.abs() > m.1 { (i, x.abs()) } else { m })
    }

    fn impulse(n: usize, at: usize) -> Vec<f32> {
        let mut v = vec![0.0f32; n];
        v[at] = 1.0;
        v
    }

    const FMTS: [&str; 3] = ["vst2", "vst3", "clap"];

    /// Every format reports its fixture's latency (negative control: the
    /// latency-free fixtures of other families report 0).
    #[test]
    fn v710_each_format_reports_its_latency() {
        for f in FMTS {
            let e = open_fmt(f);
            assert_eq!(e.latency_samples(), LAT, "{f}: reported latency");
        }
        // Negative control: plugins that report nothing stay at 0.
        let w6 = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/w6").join(
            if cfg!(windows) { "w6-vst2.dll" } else { "w6-vst2.so" },
        );
        let z = crate::vsthost::open(&w6, VstKind::V2, SR, None).expect("w6 opens").entry;
        assert_eq!(z.latency_samples(), 0, "initialDelay 0 reports 0");
    }

    /// Vacuity guard: the fixtures REALLY delay by LAT samples when driven
    /// raw (so the compensation below is what restores alignment).
    #[test]
    fn v710_fixture_really_delays_raw() {
        for f in FMTS {
            let e = open_fmt(f);
            let inp = impulse(2048, 700);
            let mut out = vec![0.0f32; 2048];
            e.process(&inp, &mut out);
            let (at, pk) = argmax(&out);
            assert!(pk > 0.5, "{f}: impulse came out (peak {pk})");
            assert_eq!(at, 700 + LAT as usize, "{f}: raw output is LAT samples late");
        }
    }

    /// The offline chain pass (export / stem / clip render single source)
    /// compensates: the impulse lands on its own sample.
    #[test]
    fn v710_offline_chain_pass_is_sample_aligned() {
        let e = Engine::new();
        for f in FMTS {
            let ent = open_fmt(f);
            let chain = TrackFx {
                slots: Arc::new(vec![FxSlot::vst(ent)]),
            };
            let mut buf = impulse(4096, 1000);
            run_chain_over(&chain, SR, &mut buf, &offline_sync(&e, SR, 0), &[], &[]);
            let (at, pk) = argmax(&buf);
            assert!(pk > 0.5, "{f}: impulse survived the pass (peak {pk})");
            assert_eq!(at, 1000, "{f}: compensated pass lands on the dry position");
            assert!(
                buf.iter().enumerate().all(|(i, x)| i == 1000 || x.abs() < 1e-6),
                "{f}: nothing else sounds"
            );
        }
    }

    /// A long render (beyond the 64k entry rings) stays aligned too.
    #[test]
    fn v710_long_render_stays_aligned() {
        let e = Engine::new();
        let ent = open_fmt("vst3");
        let chain = TrackFx {
            slots: Arc::new(vec![FxSlot::vst(ent)]),
        };
        let mut buf = impulse(300_000, 250_000);
        run_chain_over(&chain, SR, &mut buf, &offline_sync(&e, SR, 0), &[], &[]);
        let (at, pk) = argmax(&buf);
        assert!(pk > 0.5, "impulse survived (peak {pk})");
        assert_eq!(at, 250_000);
    }

    /// Chain total = sum of NON-bypassed hosted slots; a bypassed slot adds
    /// nothing and is skipped by the pass (alignment unchanged).
    #[test]
    fn v710_chain_latency_sums_and_skips_bypass() {
        let a = open_fmt("vst2");
        let b = open_fmt("clap");
        let chain = TrackFx {
            slots: Arc::new(vec![FxSlot::vst(a.clone()), FxSlot::vst(b.clone())]),
        };
        assert_eq!(chain.latency_samples(), 2 * LAT as u64, "two plugins sum");
        let byp = TrackFx {
            slots: Arc::new(vec![FxSlot::vst(a), FxSlot::vst(b).with_bypass(true)]),
        };
        assert_eq!(byp.latency_samples(), LAT as u64, "bypassed slot adds none");
        assert_eq!(TrackFx { slots: Arc::new(vec![]) }.latency_samples(), 0, "empty = 0");
        let e = Engine::new();
        let mut buf = impulse(4096, 500);
        run_chain_over(&chain, SR, &mut buf, &offline_sync(&e, SR, 0), &[], &[]);
        assert_eq!(argmax(&buf).0, 500, "a two-plugin chain compensates the SUM");
    }

    /// Mock VSTi reporting 64 samples: each note-on at offset k sounds at
    /// k + 64 (absolute). The offline MIDI bounce must put it back on k.
    struct LatSynth {
        lat: u32,
        abs: std::sync::Mutex<usize>,
        due: std::sync::Mutex<Vec<usize>>,
    }
    impl StageEntry for LatSynth {
        fn name(&self) -> &str {
            "v710-latsynth"
        }
        fn path(&self) -> &std::path::Path {
            std::path::Path::new("v710-latsynth")
        }
        fn spec(&self) -> &(std::path::PathBuf, VstKind) {
            static S: std::sync::OnceLock<(std::path::PathBuf, VstKind)> = std::sync::OnceLock::new();
            S.get_or_init(|| (std::path::PathBuf::from("v710-latsynth"), VstKind::V2))
        }
        fn kind(&self) -> VstKind {
            VstKind::V2
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn descs(&self) -> &[crate::vsthost::VstParamDesc] {
            &[]
        }
        fn params(&self) -> &Arc<crate::vsthost::VstParams> {
            static P: std::sync::OnceLock<Arc<crate::vsthost::VstParams>> = std::sync::OnceLock::new();
            P.get_or_init(|| crate::vsthost::VstParams::new(&[]))
        }
        fn has_editor(&self) -> bool {
            false
        }
        fn latency_samples(&self) -> u32 {
            self.lat
        }
        fn set_param(&self, _i: usize, _v: f32) {}
        fn set_param_rt(&self, _i: usize, _v: f32) {}
        fn process(&self, _i: &[f32], _o: &mut [f32]) {}
        fn process_with_midi(&self, _i: &[f32], o: &mut [f32], events: &[(usize, [u8; 3])]) {
            let mut abs = self.abs.lock().unwrap();
            let mut due = self.due.lock().unwrap();
            for (off, m) in events {
                if m[0] & 0xF0 == 0x90 && m[2] > 0 {
                    due.push(*abs + *off + self.lat as usize);
                }
            }
            for (k, x) in o.iter_mut().enumerate() {
                *x = if due.contains(&(*abs + k)) { 1.0 } else { 0.0 };
            }
            *abs += o.len();
        }
        fn all_notes_off(&self) {}
        fn flush(&self) {}
        fn midi_drops(&self) -> u64 {
            0
        }
    }

    #[test]
    fn v710_vsti_midi_bounce_is_compensated() {
        let ev: [(u64, u8, u8, u8, u8); 2] = [(10, 3, 0, 60, 100), (700, 3, 0, 62, 100)];
        let tp = crate::vsthost::HostTransport::idle();
        for (lat, label) in [(64u32, "compensated"), (0, "negative control")] {
            let s = LatSynth {
                lat,
                abs: Default::default(),
                due: Default::default(),
            };
            let mut out = vec![0f32; 1024];
            render_midi_vst_aligned(&s, &ev, 0, 1024, &mut out, &tp);
            let hits: Vec<usize> = out.iter().enumerate().filter(|(_, x)| **x > 0.5).map(|(i, _)| i).collect();
            assert_eq!(hits, vec![10, 700], "{label}: notes sit on their grid samples");
        }
    }

    /// The compensation is wired at BOTH offline seams (source pins with
    /// concat-split needles; the pass bodies are the unique call sites).
    #[test]
    fn v710_compensation_sources_wired() {
        let src = include_str!("mod.rs");
        let chunk = super::w4_tests::extract_fn(src, "fn vst_chunk(");
        assert!(chunk.contains(concat!("e.latency", "_samples()")), "vst_chunk reads the latency");
        assert!(chunk.contains(concat!("&out[lat", "..lat + n]")), "vst_chunk discards the pre-roll");
        assert!(
            chunk.contains(concat!("const SLICE: usize = ", "crate::vsthost::VST_BLOCK * 16")),
            "vst_chunk feeds bounded slices"
        );
        let midi = super::w4_tests::extract_fn(src, "fn render_midi_vst_aligned(");
        assert!(midi.contains(concat!("e.latency", "_samples()")), "VSTi bounce reads the latency");
    }
}

#[cfg(test)]
mod v790_tests {
    //! v790 (card t_c80477b7): live look-ahead plugin-delay compensation.
    //! The v710 fixed-latency fixture (100 samples) sits on track 0; track 1
    //! is dry. Both play the same impulse clip through the REAL RT block
    //! (`process_block`), mixed to one output.
    use super::*;
    use crate::arrange::{Arrangement, Clip};
    use crate::vsthost::VstKind;

    const SR: u32 = 48_000;
    const LAT: usize = 100;
    const AT: usize = 3000;

    fn lat_entry() -> Arc<dyn crate::vsthost::StageEntry> {
        let f = if cfg!(windows) { "v710-lat-vst3.dll" } else { "v710-lat-vst3.so" };
        let p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v710").join(f);
        assert!(p.is_file(), "v710 fixture missing: {}", p.display());
        crate::vsthost::open(&p, VstKind::V3, SR, None).expect("vst3 fixture opens").entry
    }

    fn impulse_asset() -> Arc<[f32]> {
        let mut v = vec![0.0f32; 8192];
        v[AT] = 1.0;
        Arc::from(v)
    }

    /// Live mix of the given tracks' impulse clips; returns the output.
    /// `tweak` runs on the engine before the first block.
    fn run(tracks: &[usize], latent: &[usize], tweak: impl FnOnce(&Arc<Engine>)) -> Vec<f32> {
        let e = Arc::new(Engine::new());
        e.set_sample_rate(SR);
        let mut arr = Arrangement::new();
        for &t in tracks {
            arr.insert(t, 0, Clip::new(0, 0));
        }
        e.set_project(Arc::new(vec![impulse_asset()]), Arc::new(arr), 8192);
        for &t in latent {
            e.set_track_fx(
                t,
                TrackFx {
                    slots: Arc::new(vec![FxSlot::vst(lat_entry())]),
                },
            );
        }
        tweak(&e);
        e.set_transport(true);
        let mut p = super::tests::v117_proc(&e);
        super::tests::v117_run_blocks(&mut p, 6144, 1024)
    }

    fn hits(o: &[f32]) -> Vec<usize> {
        o.iter().enumerate().filter(|(_, v)| v.abs() > 0.05).map(|(i, _)| i).collect()
    }

    /// The headline: a latent track's clip lands ON the grid, with the dry
    /// track in the same live mix (one coincident impulse, not two).
    #[test]
    fn v790_latent_track_lands_on_the_grid_with_a_dry_track() {
        let dry = hits(&run(&[1], &[], |_| {}));
        assert_eq!(dry, vec![AT], "dry reference sits on its grid sample");
        let mix = run(&[0, 1], &[0], |_| {});
        assert_eq!(hits(&mix), vec![AT], "latent + dry impulses coincide at the grid sample: {:?}", hits(&mix));
        let solo = run(&[0], &[0], |_| {});
        assert_eq!(hits(&solo), vec![AT], "the latent track alone is on the grid too");
    }

    /// Negative control (also the documented limit): a track whose
    /// pre-chain sum a sidechain taps keeps the v710 report-only
    /// behaviour — the plugin delay is audible, proving the pin above is
    /// not vacuous (the fixture REALLY delays by LAT).
    #[test]
    fn v790_sidechain_source_track_stays_report_only() {
        // track 1 is keyed BY track 0 (set_sc_send names the receiver).
        let o = run(&[0], &[0], |e| e.set_sc_send(1, 1u128 << 0));
        assert_eq!(hits(&o), vec![AT + LAT], "SC-source latent track is LAT late, as before");
    }

    /// A routing sender (its pre-chain sum feeds another track) keeps today's
    /// behaviour as well.
    #[test]
    fn v790_routing_sender_stays_report_only() {
        let o = run(&[0], &[0], |e| {
            e.set_track_route(0, 1u128 << 2, true);
        });
        // The destination track hears the dry pre-chain sum on the grid, the
        // master leg hears the plugin output LAT late — exactly v710.
        assert_eq!(hits(&o), vec![AT, AT + LAT], "a routing sender keeps its report-only behaviour");
    }

    /// Whole-chain bypass: no plugin runs, so no look-ahead (else the clip
    /// would sound LAT early).
    #[test]
    fn v790_chain_bypass_reads_no_lookahead() {
        let o = run(&[0], &[0], |e| e.chain_on[0].store(0, Ordering::Relaxed));
        assert_eq!(hits(&o), vec![AT], "bypassed chain = dry clip on the grid, not early");
    }

    /// Read-window geometry: identity for lead 0; ahead by `lead`; a loop
    /// wrap splits the read (head to the loop end, tail from its start).
    #[test]
    fn v790_read_segments_geometry() {
        assert_eq!(clip_read_segments(1000, 256, 0, (0, 0)), ([(1000, 0, 256), (0, 0, 0)], 1));
        assert_eq!(clip_read_segments(1000, 256, 100, (0, 0)), ([(1100, 0, 256), (0, 0, 0)], 1));
        // Loop 0..1200: block 1000..1256 reads 1100..1356 -> wraps at 1200.
        assert_eq!(clip_read_segments(1000, 256, 100, (0, 1200)), ([(1100, 0, 100), (0, 100, 156)], 2));
        // Look-ahead window entirely past the loop end -> from the start.
        assert_eq!(clip_read_segments(1150, 64, 100, (0, 1200)), ([(50, 0, 64), (0, 0, 0)], 1));
        // Not wrapping inside the region: single segment.
        assert_eq!(clip_read_segments(0, 256, 100, (0, 1200)), ([(100, 0, 256), (0, 0, 0)], 1));
    }

    /// Looping transport: the look-ahead read wraps to the loop start, so a
    /// clip just after the loop head stays on the grid on every pass. The
    /// FIRST pass loses it (cold start: the plugin was not primed — the
    /// documented L-sample limit); passes 2+ are exact.
    #[test]
    fn v790_loop_wrap_keeps_the_grid() {
        let e = Arc::new(Engine::new());
        e.set_sample_rate(SR);
        let mut v = vec![0.0f32; 2048];
        v[20] = 1.0;
        let mut arr = Arrangement::new();
        arr.insert(0, 0, Clip::new(0, 0));
        e.set_project(Arc::new(vec![Arc::from(v)]), Arc::new(arr), 2048);
        e.set_track_fx(0, TrackFx { slots: Arc::new(vec![FxSlot::vst(lat_entry())]) });
        e.set_loop_region(0, 2048);
        e.set_loop_tl(true);
        e.set_transport(true);
        let mut p = super::tests::v117_proc(&e);
        let o = super::tests::v117_run_blocks(&mut p, 6144, 1024);
        assert_eq!(hits(&o), vec![2048 + 20, 4096 + 20], "passes 2+ land on the loop grid: {:?}", hits(&o));
    }

    /// Fades evaluate at the SOURCE timeline position: a latent track's
    /// fade-in must match the dry track's sample-for-sample once the plugin
    /// is primed (the shifted read must not shift the envelope).
    #[test]
    fn v790_fade_follows_the_source_timeline() {
        let go = |latent: bool| {
            let e = Arc::new(Engine::new());
            e.set_sample_rate(SR);
            let mut arr = Arrangement::new();
            let mut c = Clip::new(0, 0);
            c.fade_in = 1500;
            arr.insert(0, 0, c);
            e.set_project(Arc::new(vec![Arc::from(vec![0.25f32; 4096])]), Arc::new(arr), 4096);
            if latent {
                e.set_track_fx(0, TrackFx { slots: Arc::new(vec![FxSlot::vst(lat_entry())]) });
            }
            e.set_transport(true);
            let mut p = super::tests::v117_proc(&e);
            super::tests::v117_run_blocks(&mut p, 2048, 1024)
        };
        let (dry, lat) = (go(false), go(true));
        assert!(dry[700] > 0.01 && dry[700] < dry[1400], "dry fade ramps up");
        // Skip the cold-start window (the plugin's first LAT samples).
        for i in 4 * LAT..2048 {
            assert!((dry[i] - lat[i]).abs() < 1e-5, "sample {i}: dry {} vs latent {}", dry[i], lat[i]);
        }
    }

    /// Source pins (active-line scan): the RT path uses the look-ahead
    /// helpers and allocates nothing — stack arrays only.
    #[test]
    fn v790_rt_wiring_and_no_alloc() {
        let src = include_str!("mod.rs");
        let core = super::w4_tests::extract_fn(src, "fn process_block_core(");
        assert!(core.contains(concat!("self.pdc", "_leads(")), "block core derives the leads");
        let leads = super::w4_tests::extract_fn(src, "fn pdc_leads(");
        for bad in ["vec!", "Vec::", ".collect", "Box::", "to_vec", "String", "format!"] {
            assert!(!leads.contains(bad), "pdc_leads must not allocate ({bad})");
        }
        let seg = super::w4_tests::extract_fn(src, "fn clip_read_segments(");
        for bad in ["vec!", "Vec::", ".collect", "Box::", "to_vec"] {
            assert!(!seg.contains(bad), "clip_read_segments must not allocate ({bad})");
        }
        let cc = super::w4_tests::extract_fn(src, "fn collect_clips(");
        assert!(cc.contains(concat!("clip_read", "_segments(")), "collect_clips reads through the segments");
    }
}

// ---- v1305 (card t_8d4bff80): takes on several tracks at once ---------------
#[cfg(test)]
mod v1305_tests {
    use super::*;

    /// A take that already ended (a preview take ends with the transport,
    /// before the queued stop arrives) must not be re-armed by the stop.
    #[test]
    fn v1305_stop_never_rearms_a_finished_take() {
        let e = Engine::new();
        e.start_rec(0);
        for _ in 0..64 {
            e.rec_sample(0, 0.5);
        }
        let stop = Cmd::SetRecord { tracks: vec![0, 1], on: false };
        let evs = drain_cmd_events(&e, stop);
        assert_eq!(e.rec_state_of(0), TR_IDLE);
        assert_eq!(e.rec_state_of(1), TR_IDLE, "idle track stays idle");
        let takes = evs.iter().filter(|v| matches!(v, Evt::Take { .. })).count();
        assert_eq!(takes, 1);
    }

    /// A preview arm leaves the per-device path, so its take ships the track
    /// bus buffer and not an earlier audio take's device audio.
    #[test]
    fn v1305_preview_arm_after_an_audio_take_leaves_the_fan_path() {
        let e = Engine::new();
        e.fan_live[0].store(true, Ordering::Relaxed);
        e.set_rec_preview(0, true);
        e.start_rec(0);
        let mut p = super::tests::v117_proc(&e);
        super::tests::v117_run_blocks(&mut p, 64, 64);
        assert!(!e.fan_live_of(0));
    }

    struct LiveIn {
        inp: Vec<f32>,
        out: Vec<f32>,
    }
    impl crate::backend::BlockIo for LiveIn {
        fn in_buf(&self, slot: usize) -> *const f32 {
            if slot == 0 {
                self.inp.as_ptr()
            } else {
                std::ptr::null()
            }
        }
        fn out_buf(&self, slot: usize) -> *mut f32 {
            if slot == 0 {
                self.out.as_ptr() as *mut f32
            } else {
                std::ptr::null_mut()
            }
        }
    }

    /// Two tracks armed together each get their own take through the real RT
    /// per-device capture, and one stop ends both at the same length.
    #[test]
    fn v1305_two_tracks_each_ship_the_live_input() {
        let e = Engine::new();
        e.set_sample_rate(48_000);
        assert!(drain_cmd_events(&e, Cmd::SetRecord { tracks: vec![0, 2], on: true }).is_empty());
        let mut p = super::tests::v281_proc(&e, 1);
        let io = LiveIn {
            inp: vec![0.5; 256],
            out: vec![0.0; 256],
        };
        let mut evs: Vec<(u32, Vec<u8>)> = Vec::new();
        for _ in 0..4 {
            p.process_block(256, &mut evs, &io);
        }
        let takes: Vec<(usize, usize, bool)> =
            drain_cmd_events(&e, Cmd::SetRecord { tracks: vec![0, 2], on: false })
                .iter()
                .filter_map(|v| match v {
                    Evt::Take { track, data, .. } => {
                        Some((*track, data.len(), data.iter().all(|&x| x == 0.5)))
                    }
                    _ => None,
                })
                .collect();
        assert_eq!(takes, [(0, 1024, true), (2, 1024, true)]);
    }
}

#[cfg(test)]
mod v1530_tests {
    use super::tests::{v117_proc, v117_run_blocks};
    use super::*;
    use std::sync::atomic::AtomicBool;

    /// A chain plugin that sounds on its own, like a preview button.
    struct Preview {
        open: AtomicBool,
        calls: std::sync::atomic::AtomicUsize,
    }
    impl crate::vsthost::StageEntry for Preview {
        fn name(&self) -> &str {
            "v1530-preview"
        }
        fn path(&self) -> &std::path::Path {
            std::path::Path::new("v1530-preview")
        }
        fn spec(&self) -> &(std::path::PathBuf, crate::vsthost::VstKind) {
            static S: std::sync::OnceLock<(std::path::PathBuf, crate::vsthost::VstKind)> =
                std::sync::OnceLock::new();
            S.get_or_init(|| ("v1530-preview".into(), crate::vsthost::VstKind::V3))
        }
        fn kind(&self) -> crate::vsthost::VstKind {
            crate::vsthost::VstKind::V3
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn descs(&self) -> &[crate::vsthost::VstParamDesc] {
            &[]
        }
        fn params(&self) -> &Arc<crate::vsthost::VstParams> {
            static P: std::sync::OnceLock<Arc<crate::vsthost::VstParams>> =
                std::sync::OnceLock::new();
            P.get_or_init(|| crate::vsthost::VstParams::new(&[]))
        }
        fn has_editor(&self) -> bool {
            true
        }
        fn editor_open(&self) -> bool {
            self.open.load(Ordering::Relaxed)
        }
        fn set_param(&self, _i: usize, _v: f32) {}
        fn set_param_rt(&self, _i: usize, _v: f32) {}
        fn process(&self, _i: &[f32], o: &mut [f32]) {
            self.calls.fetch_add(1, Ordering::Relaxed);
            o.fill(0.25);
        }
        fn process_with_midi(&self, i: &[f32], o: &mut [f32], _e: &[(usize, [u8; 3])]) {
            self.process(i, o);
        }
        fn all_notes_off(&self) {}
        fn flush(&self) {}
        fn midi_drops(&self) -> u64 {
            0
        }
    }

    #[test]
    fn v1530_open_plugin_window_is_heard_with_the_transport_stopped() {
        let e = Engine::new();
        let preview = Arc::new(Preview { open: AtomicBool::new(false), calls: Default::default() });
        e.set_track_fx(0, TrackFx { slots: Arc::new(vec![FxSlot::vst(preview.clone())]) });
        let mut p = v117_proc(&e);
        let mut peak = || {
            // Two passes: the first may still be ramping.
            v117_run_blocks(&mut p, 256, 256);
            v117_run_blocks(&mut p, 256, 256).iter().fold(0.0f32, |m, v| m.max(v.abs()))
        };
        assert_eq!(peak(), 0.0, "no window, stopped transport: the chain idles");
        preview.open.store(true, Ordering::Relaxed);
        assert!(peak() > 0.2, "a sound made in the open window reaches the output");
        e.set_track_on(0, false);
        assert_eq!(peak(), 0.0, "a muted track stays silent");
        e.set_track_on(0, true);
        assert!(peak() > 0.2);
        preview.open.store(false, Ordering::Relaxed);
        assert_eq!(peak(), 0.0, "closing the window idles the chain again");
    }

    /// The same for an instrument window: the live instance is heard with
    /// the transport stopped, also when a poly track's copies carry the notes.
    #[test]
    fn v1530_open_instrument_window_is_heard_on_mono_and_poly_tracks() {
        let preview = |open| Arc::new(Preview { open: AtomicBool::new(open), calls: Default::default() });
        for poly in [false, true] {
            let e = Engine::new();
            let live = preview(true);
            e.set_track_synth(0, Some(Arc::new(SynthHandle::Vst(live))));
            if poly {
                let copy = Arc::new(SynthHandle::Vst(preview(false)));
                e.set_track_poly(0, true, vec![Some(copy)]);
            }
            let mut p = v117_proc(&e);
            v117_run_blocks(&mut p, 256, 256);
            let peak = v117_run_blocks(&mut p, 256, 256)
                .iter()
                .fold(0.0f32, |m, v| m.max(v.abs()));
            // Both fixtures render a constant: the copy alone on a poly
            // track, plus the live instance behind the window.
            let want = if poly { 0.4 } else { 0.2 };
            assert!(peak > want, "poly={poly}: live instance heard, peak {peak}");
        }
    }

    /// One block of audio is one process call: a poly track's preview renders
    /// the live instance in the main pass, so its open window must not run it
    /// again, and neither must a second strip bound to the same instance.
    #[test]
    fn v1530_open_window_processes_the_live_instance_once_per_block() {
        for (preview, shared) in [(true, false), (false, true), (false, false)] {
            let e = Engine::new();
            let live = Arc::new(Preview { open: AtomicBool::new(true), calls: Default::default() });
            let copy = Arc::new(Preview { open: AtomicBool::new(false), calls: Default::default() });
            let handle = Arc::new(SynthHandle::Vst(live.clone()));
            e.set_track_synth(0, Some(handle.clone()));
            e.set_track_poly(0, true, vec![Some(Arc::new(SynthHandle::Vst(copy.clone())))]);
            if shared {
                e.set_track_synth(1, Some(handle));
            }
            let mut p = v117_proc(&e);
            if preview {
                e.play_audition(0, vec![(0, 3, 0, 60, 100)].into(), None);
            }
            v117_run_blocks(&mut p, 1024, 256);
            let blocks = copy.calls.load(Ordering::Relaxed);
            assert!(blocks > 0);
            assert_eq!(
                live.calls.load(Ordering::Relaxed),
                blocks,
                "preview={preview} shared={shared}"
            );
        }
    }
}
