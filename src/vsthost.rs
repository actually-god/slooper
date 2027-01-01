//! VST hosting: discover plugins in user-set VST folders, instantiate them,
//! and run them through realtime stage entries.
//!
//! One [`RtStageEntry`] per track holds the plugin plus ring buffers:
//! slooper's block size is whatever the JACK callback hands us, while both
//! plugin APIs (and the VST3 realtime runner especially) want a fixed
//! processing size, so audio is accumulated and fed to the plugin in fixed
//! [`VST_BLOCK`]-sized chunks. Tracks are mono in slooper: the mono signal
//! feeds the main inputs and the first output pair is averaged back to
//! mono (a single output passes through at unity).
//!
//! Threading discipline (mirrors `vst3_host::realtime` rules):
//! * VST2/VST3 instances are created on the vst2-gui thread and moved (as
//!   `Arc<RtStageEntry>`) into the engine, where the audio thread processes
//!   them. `process`/`flush` use the entry's interior mutability and are
//!   audio-thread-only (same shape as the scripted-FX instances).
//! * Dropping the last reference to an entry destroys nothing on that thread:
//!   `RtStageEntry`'s `Drop` pushes the plugin onto the [`Teardown`] list and
//!   the vst2-gui thread, which created it, destroys it.
//! * Parameters ride [`VstParams`] (normalized 0..=1 atomics shared with
//!   the UI). VST3 changes are additionally pushed into the runner's
//!   command ring ([`RtStageEntry::set_param`]); VST2 has no ring, so the
//!   audio thread polls the atomics and calls `set_parameter` at the block
//!   boundary.
//! * [`Backend`] wraps raw plugin handles; the `unsafe impl Send` documents
//!   why moving the *owner* between threads is sound.

use std::cell::UnsafeCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

pub use crate::hosttransport::HostTransport;
use crate::hosttransport::{V2Time, V3Sent};
use crate::vstedit::knobs::{Gesture, Report, Reports};

pub(crate) mod presets;

/// Fixed processing granularity handed to plugins (samples).
pub const VST_BLOCK: usize = 512;
/// Upper bound on tracked parameters per plugin. Surge XT alone
/// enumerates ~2.9 k VST3 parameters; the old cap of 64 truncated the
/// table so that nearly every knob a big synth reported via
/// `performEdit` mapped to no cell and died at the editor drain —
/// windows "did nothing until closed" (v23 user report). 8192 covers the
/// VST2 spec maximum (1024) and every real-world VST3 with room; the
/// per-block param diff scans this many atomics only when a generation
/// bump happened, which stays microseconds on the RT thread.
pub const VST_MAX_PARAMS: usize = 8192;
/// Ring capacity: covers the largest plausible JACK callback plus slop.
/// The rings never grow past this (oldest samples are dropped on overflow),
/// which keeps the audio thread allocation-free after load.
const RING_CAP: usize = 1 << 16;

/// Realtime f32 ring (v16 pipeline pass): fixed capacity, memcpy in/out.
/// The previous per-sample `VecDeque` churn (push/pop/Option-unwrap per
/// sample, 3 rings per plugin) showed up as pointless audio-thread work;
/// this version moves whole blocks and never allocates or unwraps.
/// Overflow keeps the NEWEST samples and reports how many oldest were
/// dropped, so the echo ring can stay history-consistent (v0.6 behavior).
pub(crate) struct FxRing {
    buf: Vec<f32>,
    head: usize,
    count: usize,
}

impl FxRing {
    // (methods below are host(crate)-shared with claphost)
    pub(crate) fn with_capacity(cap: usize) -> Self {
        Self {
            buf: vec![0.0f32; cap],
            head: 0,
            count: 0,
        }
    }
    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.count
    }
    #[inline]
    pub(crate) fn clear(&mut self) {
        self.head = 0;
        self.count = 0;
    }
    /// Append a block; returns how many oldest samples overflowed away.
    pub(crate) fn push_slice(&mut self, s: &[f32]) -> usize {
        let cap = self.buf.len();
        if s.len() >= cap {
            // Bigger than the whole ring: keep its newest window.
            let start = s.len() - cap;
            self.buf.copy_from_slice(&s[start..]);
            let dropped = self.count + start;
            self.head = 0;
            self.count = cap;
            return dropped;
        }
        let over = self.count + s.len();
        let dropped = over.saturating_sub(cap);
        if dropped > 0 {
            self.head = (self.head + dropped) % cap;
            self.count -= dropped;
        }
        let start = (self.head + self.count) % cap;
        let first = (cap - start).min(s.len());
        self.buf[start..start + first].copy_from_slice(&s[..first]);
        if s.len() > first {
            self.buf[..s.len() - first].copy_from_slice(&s[first..]);
        }
        self.count += s.len();
        dropped
    }
    /// Drop `n` oldest samples (max `count`).
    pub(crate) fn drop_front(&mut self, n: usize) {
        let n = n.min(self.count);
        self.head = (self.head + n) % self.buf.len();
        self.count -= n;
    }
    /// Copy out up to `dst.len()` samples; returns how many were taken.
    pub(crate) fn drain_into(&mut self, dst: &mut [f32]) -> usize {
        let cap = self.buf.len();
        let n = self.count.min(dst.len());
        let first = (cap - self.head).min(n);
        dst[..first].copy_from_slice(&self.buf[self.head..self.head + first]);
        if n > first {
            dst[first..n].copy_from_slice(&self.buf[..n - first]);
        }
        self.head = (self.head + n) % cap;
        self.count -= n;
        n
    }
}

// ---------------------------------------------------------------- kinds ---

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VstKind {
    V2,
    V3,
    /// CLAP 1.x (`src/claphost.rs`); shares this hosting envelope, the
    /// backend itself is fully separate.
    Clap,
}

impl VstKind {
    pub fn tag(self) -> &'static str {
        match self {
            VstKind::V2 => "VST2",
            VstKind::V3 => "VST3",
            VstKind::Clap => "CLAP",
        }
    }
    /// Round-trip through config strings.
    pub fn parse(s: &str) -> Option<VstKind> {
        match s {
            "VST2" => Some(VstKind::V2),
            "VST3" => Some(VstKind::V3),
            "CLAP" => Some(VstKind::Clap),
            _ => None,
        }
    }
}

/// v67: a plugin-initiated preset-load report. The CLAP v1 ABI has NO
/// host-side preset enumeration - `clap.preset-load/2` is instead the
/// plugin's way to tell the host "I loaded a preset through my own
/// machinery" (`loaded`) or "a load location failed" (`on_error`).
/// VST2/VST3 and bundled plugins never emit these.
#[derive(Debug, Clone)]
pub enum PresetLoadEvent {
    Loaded {
        location: String,
        load_key: Option<String>,
    },
    Failed {
        location: String,
        load_key: Option<String>,
        message: String,
    },
}

/// v79: `clap_preset_discovery_location_kind` — what `kind` means in
/// [`PresetLocation`] and what `load_preset_location` forwards as the
/// extension's `location_kind`. Values are ABI; do not renumber.
pub const PRESET_KIND_FILE: u32 = 0;
pub const PRESET_KIND_PLUGIN: u32 = 1;

/// v79: one preset the host *discovered* and can command the plugin to
/// load (`clap_plugin_preset_load::from_location(kind, location,
/// load_key)`). Produced by the CLAP preset-discovery handshake; every
/// other backend reports none. `location=None` + kind PLUGIN means the
/// plugin DSO itself is the container (only `load_key` addresses).
#[derive(Debug, Clone)]
pub struct PresetLocation {
    /// Display name as the plugin reported it.
    pub name: String,
    /// Container key; None = the location file IS the whole preset.
    pub load_key: Option<String>,
    /// `PRESET_KIND_FILE` or `PRESET_KIND_PLUGIN` (ABI u32).
    pub kind: u32,
    /// File path for kind FILE; None for kind PLUGIN.
    pub location: Option<String>,
    /// True when flagged factory content (vs user/discovered files).
    pub factory: bool,
}

/// One live plugin (any format) behind one control/audio surface. The VST2
/// and VST3 backends live in `RtStageEntry`; CLAP in `claphost::
/// ClapStageEntry`. Chains, synth handles and the UI all traffic in
/// `Arc<dyn StageEntry>` so a new plugin format is a new implementor, never
/// a new chain-row variant.
pub trait StageEntry: Send + Sync {
    fn name(&self) -> &str;
    fn path(&self) -> &std::path::Path;
    fn spec(&self) -> &(std::path::PathBuf, VstKind);
    fn kind(&self) -> VstKind;
    /// Concrete type for backend-specific host APIs (probes, editors,
    /// tests): VST2/VST3 host code downcasts back to `RtStageEntry`.
    fn as_any(&self) -> &dyn std::any::Any;
    /// Multi-plugin files (CLAP, VST3 suites) address the concrete plugin by
    /// id; a file holding one VST2/VST3 plugin returns None.
    fn plugin_id(&self) -> Option<&str> {
        None
    }
    fn descs(&self) -> &[VstParamDesc];
    fn params(&self) -> &std::sync::Arc<VstParams>;
    fn has_editor(&self) -> bool;
    /// v42: true once this entry threw a C++ exception (dead wine bridge)
    /// and was parked by the FFI firewall. Built-in entries never die.
    fn is_dead(&self) -> bool {
        false
    }
    /// v435 (card t_6aad5b7c): true when this entry exposes a side-chain
    /// INPUT bus the host feeds through [`Self::process_with_sc`] (VST3
    /// activated SideChain bus, CLAP non-main input port). Fixed at open,
    /// control-thread safe. VST2 / SC-less plugins / scripts = false (the
    /// v80 honesty doctrine: the mixer SC pickers only advertise slots
    /// that can HEAR a key).
    fn has_sc_bus(&self) -> bool {
        false
    }
    /// v710 (card t_473f1089): the plugin's REPORTED processing latency in
    /// samples at the open sample rate — VST2 `AEffect.initialDelay`, VST3
    /// `IAudioProcessor::getLatencySamples`, CLAP `clap_plugin_latency.get`.
    /// Read ONCE at open (control thread); the audio thread never calls
    /// plugin code for it. Offline renders compensate it (feed `L` extra
    /// zeros, discard the first `L` output samples) so a lookahead plugin
    /// lands sample-aligned with the dry path; live clip playback reads the
    /// track's clips `L` samples ahead (v790, `Proc::pdc_leads`), and only
    /// the live monitor REPORTS it (docs/LATENCY.md). Default 0 = scripts.
    fn latency_samples(&self) -> u32 {
        0
    }
    fn set_param(&self, index: usize, value: f32);
    fn set_param_rt(&self, index: usize, value: f32);
    /// v60: factory program ("patch") names in plugin order. Snapshot
    /// taken once at open — NEVER plugin code per call; empty means this
    /// backend/plugin reports none: VST2 since v60, VST3 since v66, and
    /// CLAP never — the v1 ABI has no enumeration; a CLAP plugin that
    /// loads its OWN preset reports it via `take_preset_report` instead.
    fn programs(&self) -> Vec<String> {
        Vec::new()
    }
    /// v60: currently selected factory program (`None` = backend does
    /// not track one).
    fn current_program(&self) -> Option<usize> {
        None
    }
    /// v60: switch the LIVE instance to factory program `index`; true =
    /// the plugin accepted it. Control thread only (VST2 dispatches on
    /// the plugin GUI thread, the same way the plugin's own editor does);
    /// never touches a dead/parked entry.
    fn select_program(&self, _index: usize) -> bool {
        false
    }
    /// v62: re-read the plugin's current program into the entry snapshot,
    /// so a program the plugin changed inside its OWN editor becomes
    /// visible to the host (combo + persistence capture). Inert for
    /// backends without program tracking; control thread only, like
    /// `select_program`.
    fn refresh_program(&self) {}
    /// v67: pop the most recent plugin-side preset-load report (CLAP
    /// `clap.preset-load`; the PARAMETERS window echoes it while the
    /// entry is on screen). Drained once; always None on backends with
    /// no such notification. The sink is mutex-guarded (a plugin thread
    /// writes, the control thread reads).
    fn take_preset_report(&self) -> Option<PresetLoadEvent> {
        None
    }
    /// v79: true when the plugin hosts `clap_plugin_preset_load` and the
    /// host may command loads ([`Self::load_preset_location`]). CLAP-only
    /// surface; false for every other backend and any CLAP plugin that
    /// does not implement the extension.
    fn supports_preset_load(&self) -> bool {
        false
    }
    /// v79: presets discovered through the plugin's preset-discovery
    /// provider (factory presets bundled in the DSO + presets found in
    /// the locations the provider declared). Computed once per entry and
    /// cached; empty when nothing was discovered. Control thread only
    /// (plugin provider code runs under `vst_loader_lock`).
    fn preset_locations(&self) -> Vec<PresetLocation> {
        Vec::new()
    }
    /// v79: command the LIVE instance to load the preset at
    /// (`kind`, `location`, `load_key`) — `clap_plugin_preset_load::from_
    /// location`. Ok = the plugin accepted it; Err carries the plugin's
    /// own refusal message when it reported one. Any `loaded`/`on_error`
    /// report the command provokes is DRAINED here (the caller's return
    /// value is authoritative — the PARAMETERS pump must not echo our own
    /// command back later). Control thread only, under
    /// `vst_loader_lock` (same discipline class as the CLAP open path).
    fn load_preset_location(
        &self,
        _kind: u32,
        _location: Option<&str>,
        _load_key: Option<&str>,
    ) -> Result<(), String> {
        Err("this plugin format hosts no preset loading".into())
    }
    /// v79: file entry point for [`Self::load_preset_location`] — kind
    /// FILE, whole file is the preset (no container key). The OS file
    /// dialog and the headless pins share this ONE seam (v69 doctrine:
    /// entry points cannot drift).
    fn load_preset_file(&self, path: &std::path::Path) -> Result<(), String> {
        self.load_preset_location(PRESET_KIND_FILE, path.to_str(), None)
    }
    /// One engine block, mono in/out, internally chunked to `VST_BLOCK`.
    /// Audio thread only.
    fn process(&self, input: &[f32], output: &mut [f32]);
    /// [`Self::process`] with per-sample-offset raw MIDI queued first.
    /// Audio thread only.
    fn process_with_midi(&self, input: &[f32], output: &mut [f32], events: &[(usize, [u8; 3])]);
    /// v261 (card t_4f016777): [`Self::process`] plus a mono side-chain
    /// feed aligned to `input` (same absolute block window). Hosted
    /// plugins that expose a side-chain INPUT bus receive `sc` there;
    /// entries WITHOUT such a bus (every VST2, SC-less VST3, scripts)
    /// keep the default — the feed is dropped, behavior byte-identical.
    /// Audio thread only.
    fn process_with_sc(&self, input: &[f32], sc: &[f32], output: &mut [f32]) {
        let _ = sc;
        self.process(input, output);
    }
    /// v520 (card t_d2de8ad2): the host transport the NEXT `process*` call
    /// runs under — playing flag, tempo, time signature and timeline
    /// position at `input[0]` of that call. Hosted plugins render
    /// tempo-synced LFOs / delays / arps from it (VST2 `getTime`, VST3
    /// `ProcessContext` via the runner ring, CLAP `clap_event_transport`);
    /// before v520 nothing pushed it and every plugin ran at a fixed
    /// 120 BPM 4/4. Audio thread only, like `process`. Default no-op:
    /// entries with no transport consumer (mocks, scripts) ignore it.
    fn set_transport(&self, t: &HostTransport) {
        let _ = t;
    }
    /// v401 (card t_8497ae2e): true when this hosted plugin tunes PER NOTE
    /// (a VST3 plugin advertising `kTuningTypeID` note expression). The EDO
    /// staging pass then emits per-note tuning markers instead of the one
    /// channel-wide bend residual, so chords at N != 12 keep every note's
    /// exact pitch. Default false = today's bend path (VST2, CLAP, VST3
    /// without the expression, scripts).
    fn note_tuning(&self) -> bool {
        false
    }
    /// v1670: this plugin has a note OUTPUT (sequencer, arpeggiator), so its
    /// track can feed another track's instrument. VST3 only for now.
    fn emits_notes(&self) -> bool {
        false
    }
    /// v1670: append the notes the plugin generated for the `block_n` samples
    /// the last `process*` call returned, as `(offset, kind, ch, key, vel)`
    /// with kind 0 = off and 3 = on. Never grows `out` past its capacity.
    /// True = notes were lost since the last take (flush, overflow): release
    /// everything taken before. Audio thread only.
    fn take_notes(&self, block_n: usize, out: &mut Vec<NoteEv>) -> bool {
        let _ = (block_n, out);
        false
    }
    /// v1670: discard generated notes not taken yet (stop, loop wrap). The
    /// next [`Self::take_notes`] reports the loss. Audio thread only.
    fn drop_notes(&self) {}
    /// Release delivered notes at the next plugin block head. Suppress the
    /// host panic CCs if that block contains a new note-on. Audio thread only.
    fn all_notes_off(&self);
    /// Drop all buffered audio (transport seek). Audio thread only.
    fn flush(&self);
    fn midi_drops(&self) -> u64;
    /// v400 (card t_fa75827a): TRUE when this entry takes an EXACT per-note
    /// tuning offset (CLAP: the plugin advertises the CLAP note dialect on
    /// its input note port = `clap_event_note_expression`), so
    /// `audio::stage_edo` sends each note's EDO residual WITH the note
    /// (kind-8 carrier, 0xF5 on the wire) instead of the one channel-wide
    /// pitch bend that chord notes would share. Default false: VST2 /
    /// VST3 / built-ins / non-advertising CLAPs keep the bend path.
    fn per_note_tuning(&self) -> bool {
        false
    }
    /// v401: how [`crate::audio::stage_edo`] must deliver the EDO residual to
    /// this entry — derived from the two capability flags (VST3 `kTuningTypeID`
    /// wins; CLAP note dialect next; everything else keeps the bend path).
    fn tune_mode(&self) -> crate::audio::TuneMode {
        if self.note_tuning() {
            crate::audio::TuneMode::Vst3
        } else if self.per_note_tuning() {
            crate::audio::TuneMode::Clap
        } else {
            crate::audio::TuneMode::Off
        }
    }
    /// v103 (card t_62c5a14e): per-track pitch-bend RANGE in semitones
    /// (0 = bend disabled) sent to the plugin as RPN0 and used to rescale
    /// the roll-space bend currency (midipat::BEND_FULL_ST, ±12 st full
    /// scale) into the plugin's wheel. The UI table is the single truth:
    /// a plugin never reports its own RPN. Default no-op backends simply
    /// keep the ±2 default (which matches the industry default anyway).
    fn set_bend_range(&self, _st: u8) {}
    fn bend_range(&self) -> u8 {
        DEFAULT_BEND_RANGE
    }
    /// v297 (card t_3ae5cef9): the plugin's OWN full-scale pitch-bend range
    /// in semitones, when it ships a detectable bend-range control (Ultra's
    /// "Bend Range" param). `None` = the plugin has none, so the track
    /// range is the only limit. The UI echoes a curve whose depth exceeds
    /// this (AC-3: never silently the wrong note).
    fn bend_range_limit(&self) -> Option<u8> {
        None
    }
    /// Serial state chunk (VST3 shadow-editor harvest, CLAP `clap.state`);
    /// control thread only.
    fn chunk(&self) -> Option<Vec<u8>> {
        None
    }
    /// v1890: what a private copy is opened with ([`open_pid`]'s `saved` and
    /// `patch`) to sound like this instance does now. VST2 and CLAP are asked
    /// themselves, because a preset change reaches no parameter cell; VST3
    /// answers with its cells and last known state. Blocks on the plugin's
    /// control thread: never call it from the UI or audio thread.
    fn live_patch(&self) -> (Vec<f32>, Option<VstPatch>) {
        (self.params().values(), None)
    }
    /// VST2 editor dispatch handle (`None` for every other format).
    fn vst2_handle(&self) -> Option<Vst2Handle> {
        None
    }
    /// A window of this instance's own UI is open and may make sound
    /// (preview buttons). Lock-free: the audio thread reads it.
    fn editor_open(&self) -> bool {
        false
    }
    /// VST3 editor on the sounding instance; error for every other format.
    /// v85: `title` is the window identity the host wants the container
    /// to carry (plugin name + track/slot — see ui.rs
    /// `editor_window_title`); the default impl has no window to name.
    fn open_vst3_editor(
        &self,
        _sample_rate: u32,
        _title: &str,
    ) -> Result<crate::vstedit::EditorWindow, String> {
        Err("this plugin format hosts no editor window".into())
    }
    /// v259 (card t_de9809a4, amends the v34 CLAP window-less doctrine):
    /// the plugin's OWN CLAP editor — an embedded native window on the
    /// SOUNDING instance (see `claphost::GuiCtl`; VST2-style same-instance
    /// hosting, not a VST3-style shadow). Error for every other format;
    /// `has_editor()` is the gate the UI checks first (probed once at
    /// open, lock-free). Same handle contract as `open_vst3_editor`.
    fn open_clap_editor(
        &self,
        _sample_rate: u32,
        _title: &str,
    ) -> Result<crate::vstedit::EditorWindow, String> {
        Err("this plugin format hosts no editor window".into())
    }
}

/// v103: per-track pitch-bend range default (semitones, ±). Most hardware
/// and GM synths default to ±2, but hosted plugins vary wildly; slooper
/// now ALWAYS announces the track's range via RPN0 so the depth written
/// in the piano roll means the same thing on every plugin.
pub const DEFAULT_BEND_RANGE: u8 = 2;

/// v103: map a roll-space 14-bit bend (full scale ±12 st, the midipat
/// law shared by the roll editor, the scripted synths and every engine
/// feed) into a plugin-channel 14-bit bend whose full scale is ±`range`
/// st. Depth-preserving with a clamp: written semitones are heard
/// exactly for |st| <= range; deeper bends wall at the range — raising
/// the track range is the fix for those (documented in CHANGELOG).
/// `range == 0` parks the wheel at center (bend disabled).
pub fn bend_rescale(raw14: u16, range: u8) -> u16 {
    if range == 0 {
        return 8192;
    }
    let st = crate::midipat::bend_to_st(raw14);
    let d = (st / range as f32 * 8191.0)
        .round()
        .clamp(-8191.0, 8191.0) as i32;
    (d + 8192) as u16
}

/// v103: the six CCs that program RPN-0 (pitch bend sensitivity):
/// select slot 0/0, write MSB semitones + LSB cents, close the slot.
/// Same bytes reach VST2 (processEvents), VST3 (ControlChange events —
/// the v33 wire already forwards CCs; VST3 defines no universal native
/// bend-range parameter, raw MIDI RPN is the portable path) and CLAP
/// (raw MIDI events).
fn rpn0_burst(ch: u8, range: u8) -> [[u8; 3]; 6] {
    let b = 0xB0 | (ch & 0x0F);
    [
        [b, 101, 0],
        [b, 100, 0],
        [b, 6, range.min(127)],
        [b, 38, 0],
        [b, 101, 127],
        [b, 100, 127],
    ]
}

// --------------------------------------------- v297 plugin bend-range cell ---

/// v297 (card t_3ae5cef9): a plugin that ships its OWN pitch-bend-range
/// control (Ultra's JUCE "Bend Range" param is the reported case) ignores
/// the host's RPN0 announcement and scales the wheel by that control's
/// value alone. The host rescales a drawn curve to the ANNOUNCED track
/// range, so whenever the two disagree the bend lands on the wrong note.
///
/// The fix is to DETECT that cell at open and DRIVE it to the track range
/// (the same value RPN0 announces), so the plugin's wheel scale == the
/// range every curve/wheel is encoded against. The cell's norm↔semitone
/// law is calibrated from the plugin's OWN label formatter (three samples,
/// linear fit) — never host-invented. `BendRangeCell` is the calibrated
/// result: `semitones(norm) = intercept + slope * norm`.
#[derive(Clone, Copy, Debug)]
pub struct BendRangeCell {
    /// Descriptor index of the plugin's bend-range parameter.
    pub index: usize,
    /// Semitones at norm 0 (the fit's intercept).
    pub intercept: f32,
    /// Semitones per unit norm (the fit's slope; > 0).
    pub slope: f32,
}

impl BendRangeCell {
    /// The plugin's full-scale bend range (semitones at norm 1.0).
    pub fn full_scale_st(&self) -> f32 {
        self.intercept + self.slope
    }
    /// Normalized cell value that makes the plugin's scale `st` semitones,
    /// clamped to the cell's 0..=1 span (a demand deeper than the plugin's
    /// full scale walls at 1.0 — the caller echoes that limit, AC-3).
    pub fn norm_for(&self, st: f32) -> f32 {
        if self.slope.abs() < f32::EPSILON {
            return 0.0;
        }
        ((st - self.intercept) / self.slope).clamp(0.0, 1.0)
    }
}

/// Parse the first non-negative number out of a plugin label ("2", "12 st",
/// "±3.5", "24"). Returns None when there is no number. Magnitude only —
/// a bend-range label is a span, and "±N"/"-N" both mean N.
fn parse_label_semitones(text: &str) -> Option<f32> {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    // Skip to the first digit (ignoring signs, units, spaces).
    while i < bytes.len() && !bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i >= bytes.len() {
        return None;
    }
    let start = i;
    let mut seen_dot = false;
    while i < bytes.len() {
        let c = bytes[i];
        if c.is_ascii_digit() {
            i += 1;
        } else if c == b'.' && !seen_dot {
            seen_dot = true;
            i += 1;
        } else {
            break;
        }
    }
    std::str::from_utf8(&bytes[start..i]).ok()?.parse::<f32>().ok()
}

/// v297: sample points for the norm↔semitone calibration (the two ends fix
/// the line; the middles prove it is linear and not a curve).
const BEND_CELL_NORMS: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

/// v297: detect a plugin's own pitch-bend-range parameter and calibrate its
/// norm↔semitone law. `sample(desc_index, norm)` returns the plugin's OWN
/// label for that cell at that normalized value (VST3 `format_parameter`,
/// CLAP `value_to_text`). Conservative by construction — returns None (the
/// RPN0-only path) unless the name says "bend"+"range", the cell is
/// writable, the labels parse, the fit is linear, and the full scale is a
/// plausible bend span (0.5..=96 st). A plugin without such a control is
/// left exactly as before.
pub(crate) fn detect_bend_range_cell(
    descs: &[VstParamDesc],
    mut sample: impl FnMut(usize, f64) -> Option<String>,
) -> Option<BendRangeCell> {
    for (k, d) in descs.iter().enumerate() {
        if !d.writable || d.program_change {
            continue;
        }
        let n = d.name.to_lowercase();
        if !(n.contains("bend") && n.contains("range")) {
            continue;
        }
        let mut vals: Vec<f32> = Vec::with_capacity(BEND_CELL_NORMS.len());
        let mut ok = true;
        for &norm in &BEND_CELL_NORMS {
            match sample(k, norm).and_then(|t| parse_label_semitones(&t)) {
                Some(v) if v.is_finite() => vals.push(v),
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok || vals.len() != BEND_CELL_NORMS.len() {
            continue;
        }
        let intercept = vals[0];
        let slope = vals[BEND_CELL_NORMS.len() - 1] - intercept;
        let full = intercept + slope;
        // A real bend-range control spans a plausible width and increases
        // with the knob. Reject degenerate / reversed / tiny spans.
        if slope.is_nan() || slope <= 0.25 || !(0.5..=96.0).contains(&full) {
            continue;
        }
        // Linearity: every middle sample must sit on the end-to-end line
        // (labels are integer-quantized, so allow a quantization-sized gap).
        let tol = 0.2 * slope.max(1.0);
        let linear = BEND_CELL_NORMS.iter().enumerate().all(|(i, &norm)| {
            let predicted = intercept + slope * norm as f32;
            (vals[i] - predicted).abs() <= tol
        });
        if linear {
            return Some(BendRangeCell {
                index: k,
                intercept,
                slope,
            });
        }
    }
    None
}

// --------------------------------------------- v242 single homes (OPT-R2) ---

/// v242 (card t_48ccb303): the pending→deliver partition shared by
/// `RtStageEntry::deliver_midi` and `claphost::fill_events` — a hand-copied
/// cross-file twin before, so every law change had to land in both copies
/// (the CLAP twin even paid a `.clone()` per kept message that the Copy
/// `QueuedMidi` made unnecessary from the start).
///
/// Everything due before `end` moves into `deliver` (fed order, then a
/// STABLE sort by position — the engine feeds offs before ons at the same
/// sample and equal positions must keep that order); the rest compacts
/// inside `pending`, fed order preserved. One pass, in place, no
/// allocation: `deliver` is cleared, never destroyed, so its capacity
/// persists across blocks (the v141 no-churn law).
pub(crate) fn partition_due(
    pending: &mut Vec<QueuedMidi>,
    deliver: &mut Vec<QueuedMidi>,
    end: i64,
) {
    deliver.clear();
    let mut keep = 0usize;
    for k in 0..pending.len() {
        let mut q = pending[k];
        if q.pos < end {
            q.fed_order = k as u16; // MIDI_QUEUE_CAP fits in u16
            deliver.push(q);
        } else {
            pending[keep] = q;
            keep += 1;
        }
    }
    pending.truncate(keep);
    // The original index makes this heap-free sort stable at equal positions.
    deliver.sort_unstable_by_key(|q| (q.pos, q.fed_order));
}

/// v242 (card t_48ccb303): the single home of the v103+v167 pitch-bend
/// currency law. Before this it existed in FOUR byte-equivalent copies —
/// curve arm + roll arm each in `RtStageEntry::queue` and
/// `claphost::queue_msg`, plus a block-head adopt-and-announce twin in each
/// host's process loop — and v167's direct-currency patch had to touch
/// every copy in lockstep (its comment blocks are the proof).
///
/// The law (engine bends are roll-space, ±12 st full scale — the midipat
/// rule; plugins receive them rescaled to the track's RPN0-announced
/// range):
///
/// * Roll arm: a bend (status 0xE0, data2 bit-7 clear) is [`bend_rescale`]d
///   to the track range, and a channel whose RPN0 has not been announced
///   since the last range change carries the [`rpn0_burst`] first.
/// * Curve arm (v167 pbc-1): data2 bit-7 marks a DRAWN-CURVE bend in
///   `curve_wire` currency (offset-binary, 0.004 st steps), not a wheel
///   value. Roll law physically walls at ±12 st, so the curve first
///   AUTO-WIDENS the announced range to ceil(|st|) capped 24 — clearing
///   this channel's announce mask so the burst re-fires BEFORE the bend
///   (the block-head adopt re-arms every other channel) — and the
///   plugin-currency 14-bit value is pushed VERBATIM: no rescale, no ±12
///   clamp. Legacy roll writers always mask data2 to 7 bits, so bit-7
///   cannot collide with a wheel/lane bend.
/// * Block-head adopt: a control-thread range change is adopted once per
///   block and announced eagerly on ch0 (the "on init" burst of the first
///   block after load, the "on change" burst of later diffs); the announce
///   mask resets so other channels' reactive re-announce arms.
pub(crate) struct BendMirror {
    /// Entry-shared pitch-bend range: the control thread writes it via
    /// `StageEntry::set_bend_range`; the RT thread reads it per block.
    pub(crate) range: Arc<AtomicU8>,
    /// Range the RT thread has adopted; u8::MAX until the first block
    /// (forces the eager init announcement).
    pub(crate) seen: u8,
    /// Channels whose RPN0 was announced since the last range change —
    /// a bend on a clear channel carries its own burst first.
    pub(crate) announced: u16,
    /// v297 (card t_3ae5cef9): the last 14-bit wheel value pushed per
    /// channel. A drawn curve materializes ONE event per moving sample
    /// (48 k/s per bent note), but the plugin wheel is coarser — almost
    /// every consecutive sample lands on the SAME 14-bit value. Re-pushing
    /// it floods `pending_midi` (cap `MIDI_QUEUE_CAP` → silent drops that
    /// eat note-offs) and costs a plugin event per sample. `u16::MAX` is
    /// the "nothing pushed yet" sentinel (no real wheel value reaches it:
    /// pushed values are clamped to 1..=16383). Invalidated on every range
    /// change (a value's meaning is range-relative) and on `flush` (queued
    /// messages were dropped, so the plugin's wheel state is unknown).
    last_wheel: [u16; 16],
}

impl BendMirror {
    pub(crate) fn new(range: Arc<AtomicU8>) -> Self {
        BendMirror {
            range,
            seen: u8::MAX,
            announced: 0,
            last_wheel: [u16::MAX; 16],
        }
    }

    /// v297: drop the per-channel wheel memory. Called when the announced
    /// range changes (the same 14-bit value now means a different pitch, so
    /// nothing may be suppressed) and after `flush` (queued messages were
    /// dropped, so the plugin's wheel state is unknown).
    pub(crate) fn reset_wheel(&mut self) {
        self.last_wheel = [u16::MAX; 16];
    }

    /// Queue-side law: pass ONE channel-voice message through the currency
    /// translation, pushing every resulting 3-byte message — an optional
    /// [`rpn0_burst`] first, then the translated bend (or the untouched
    /// message itself) — through `push`.
    ///
    /// Push contract (preserves each host's established overflow behavior):
    /// return `false` only if the burst must STOP at the first rejected
    /// message (the VST twin's old counted-then-`break` loop); a host that
    /// counts overflows and keeps counting (CLAP) always returns `true`.
    /// Either way the final bend message itself is still attempted once.
    pub(crate) fn apply(&mut self, msg: [u8; 3], mut push: impl FnMut([u8; 3]) -> bool) {
        if msg[0] & 0xF0 != 0xE0 {
            push(msg);
            return;
        }
        let raw = ((msg[2] as u16) << 7) | (msg[1] as u16);
        let ch = (msg[0] & 0x0F) as usize;
        let bit = 1u16 << ch;
        if msg[2] & 0x80 != 0 {
            // v167 curve arm (see the law on the struct).
            let st = crate::audio::curve_wire_st(msg);
            // v333 (card t_497ae33c): QUANTUM-AWARE ceil — curve_wire_st
            // decodes the 0.004 st wire quantum in f32, which lands 1 ULP
            // above integer semitones (a +7 st curve reads 7.0000005); a
            // bare ceil() then announced 8 st for a 7 st curve. Half the
            // wire quantum (0.002) absorbs the ULP without letting a
            // genuinely deeper value (n + 0.004) under-announce.
            let need = (st.abs() - 0.002).max(0.0).ceil().clamp(1.0, 24.0) as u8;
            let cur = self.range.load(Ordering::Relaxed);
            let r = cur.max(need);
            let mut widened = false;
            if r > cur {
                self.range.store(r, Ordering::Relaxed);
                // v297: the wheel value's pitch meaning is range-relative —
                // a widen invalidates every channel's dedup memory.
                self.reset_wheel();
                widened = true;
            }
            let v = (8192.0 + (st * 8191.0 / r as f32).round()).clamp(1.0, 16383.0) as u16;
            // v297: suppress a wheel value the channel ALREADY holds (and
            // has been announced for). The curve generator emits one event
            // per moving sample; consecutive samples overwhelmingly land on
            // the same 14-bit value, and re-pushing it is pure overhead —
            // pending_midi pressure (drops!) + a plugin event per sample.
            // The RPN0 announce is NOT suppressed: a widen (or an un-
            // announced channel / fresh range) still carries its burst.
            if !widened && self.last_wheel[ch] == v && self.seen != u8::MAX && self.announced & bit != 0
            {
                return;
            }
            // v333 (card t_497ae33c): the announce fires ONCE per channel
            // per range epoch — the `announced` mask IS that tracker (cold
            // at a fresh entry, re-armed by every widen and by adopt's
            // range-change reset). The old `seen == u8::MAX` term re-burst
            // on EVERY event of the first block after each plugin load: a
            // dense drawn curve (~1 event per moving sample, v167 law)
            // multiplied 7× and overflowed the per-block event pool (CLAP
            // EV_POOL_CAP) and the pending queue — the drops ate the curve
            // bends themselves ("pitch bend MIDI commands aren't being
            // sent to plugins"). The first bend of each channel in the
            // epoch still carries its burst (mask cold), so the plugin
            // always learns the range BEFORE its first bent note.
            if widened || self.announced & bit == 0 {
                self.announced &= !bit; // stale currency — re-arm
                for b in rpn0_burst(msg[0] & 0x0F, r) {
                    if !push(b) {
                        break;
                    }
                }
                self.announced |= bit;
            }
            push([msg[0], (v & 0x7F) as u8, ((v >> 7) & 0x7F) as u8]);
            self.last_wheel[ch] = v;
            return;
        }
        // v103 roll arm. The LIVE wheel is NEVER suppressed (a held wheel
        // that stops moving is cheap, and dropping a real move would be a
        // bug) — but it still records `last_wheel` so the curve arm's dedup
        // sees the value the plugin actually holds on this channel.
        let r = self.range.load(Ordering::Relaxed);
        // v333 (card t_497ae33c): same once-per-epoch law as the curve arm
        // — the old `seen == u8::MAX` term re-burst on every live-wheel
        // message of the first block after a load (same flood class).
        if self.announced & bit == 0 {
            for b in rpn0_burst(msg[0] & 0x0F, r) {
                if !push(b) {
                    break;
                }
            }
            self.announced |= bit;
        }
        let v = bend_rescale(raw, r);
        push([msg[0], (v & 0x7F) as u8, ((v >> 7) & 0x7F) as u8]);
        self.last_wheel[ch] = v;
    }

    /// Block-head adopt-and-announce (see the law on the struct): when the
    /// shared range differs from `seen`, push the ch0 [`rpn0_burst`] and
    /// re-arm the mask. `push` follows [`Self::apply`]'s contract — the VST
    /// twin's old loop stopped WITHOUT counting (returns false on overflow),
    /// the CLAP twin counted every message (always returns true). Returns the
    /// newly adopted range (None = unchanged).
    pub(crate) fn adopt(&mut self, mut push: impl FnMut([u8; 3]) -> bool) -> Option<u8> {
        let br = self.range.load(Ordering::Relaxed);
        if br == self.seen {
            return None;
        }
        if self.seen != u8::MAX {
            self.announced = 0;
            // v297: the range changed — every remembered wheel value now
            // means a different pitch, so the curve arm's dedup must start
            // from a clean slate (nothing suppressed until re-pushed).
            self.reset_wheel();
        }
        for m in rpn0_burst(0, br) {
            if !push(m) {
                break;
            }
        }
        self.announced |= 1; // ch0 just got it
        self.seen = br;
        // v297: the newly adopted range — the host drives a plugin's OWN
        // bend-range control with it (covers the RT auto-widen, which no
        // control-thread `set_bend_range` call ever sees).
        Some(br)
    }
}

impl StageEntry for RtStageEntry {
    fn is_dead(&self) -> bool {
        self.dead.load(Ordering::Relaxed)
    }
    fn has_sc_bus(&self) -> bool {
        self.sc_bus
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn name(&self) -> &str {
        RtStageEntry::name(self)
    }
    fn path(&self) -> &std::path::Path {
        RtStageEntry::path(self)
    }
    fn spec(&self) -> &(std::path::PathBuf, VstKind) {
        RtStageEntry::spec(self)
    }
    fn kind(&self) -> VstKind {
        RtStageEntry::kind(self)
    }
    fn plugin_id(&self) -> Option<&str> {
        self.plugin_id.as_deref()
    }
    fn descs(&self) -> &[VstParamDesc] {
        RtStageEntry::descs(self)
    }
    fn params(&self) -> &std::sync::Arc<VstParams> {
        RtStageEntry::params(self)
    }
    fn has_editor(&self) -> bool {
        RtStageEntry::has_editor(self)
    }
    fn latency_samples(&self) -> u32 {
        self.latency
    }
    fn set_param(&self, index: usize, value: f32) {
        RtStageEntry::set_param(self, index, value)
    }
    fn set_param_rt(&self, index: usize, value: f32) {
        RtStageEntry::set_param_rt(self, index, value)
    }
    fn programs(&self) -> Vec<String> {
        self.programs.clone()
    }
    fn current_program(&self) -> Option<usize> {
        let p = self.program.load(Ordering::Relaxed);
        (p >= 0).then_some(p as usize)
    }
    fn select_program(&self, index: usize) -> bool {
        RtStageEntry::select_program(self, index)
    }
    fn refresh_program(&self) {
        RtStageEntry::refresh_program(self)
    }
    fn process(&self, input: &[f32], output: &mut [f32]) {
        RtStageEntry::process(self, input, output)
    }
    fn process_with_midi(&self, input: &[f32], output: &mut [f32], events: &[(usize, [u8; 3])]) {
        RtStageEntry::process_with_midi(self, input, output, events)
    }
    fn process_with_sc(&self, input: &[f32], sc: &[f32], output: &mut [f32]) {
        RtStageEntry::process_sc(self, input, sc, output)
    }
    fn set_transport(&self, t: &HostTransport) {
        if !t.valid() {
            return;
        }
        // SAFETY: audio-thread-only access to `state` (see `flush`).
        let s = unsafe { &mut *self.state.get() };
        s.tp = Some(*t);
    }
    fn note_tuning(&self) -> bool {
        self.note_tuning
    }
    fn emits_notes(&self) -> bool {
        self.emits_notes
    }
    fn take_notes(&self, block_n: usize, out: &mut Vec<NoteEv>) -> bool {
        // SAFETY: audio-thread-only access to `state` (see `flush`).
        let s = unsafe { &mut *self.state.get() };
        let shown = s.shown();
        s.notes.take(shown, block_n, out)
    }
    fn drop_notes(&self) {
        // SAFETY: audio-thread-only access to `state` (see `flush`).
        unsafe { &mut *self.state.get() }.notes.clear();
    }
    fn all_notes_off(&self) {
        RtStageEntry::all_notes_off(self)
    }
    fn flush(&self) {
        RtStageEntry::flush(self)
    }
    fn midi_drops(&self) -> u64 {
        RtStageEntry::midi_drops(self)
    }
    fn set_bend_range(&self, st: u8) {
        // Control thread (UI bind / params window). The RT thread adopts
        // the new value at the top of its next block (bend_seen diff).
        let st = st.min(24);
        self.bend_range.store(st, Ordering::Relaxed);
        // v297 (card t_3ae5cef9): if the plugin ships its OWN bend-range
        // control, drive it to the same range RPN0 announces — a plugin
        // that ignores RPN0 (Ultra) otherwise scales its wheel by its own
        // value and lands every curve on the wrong note. Control-plane
        // write through the normal param path (mirror + plugin push).
        if let Some(cell) = self.bend_cell {
            let norm = cell.norm_for(st as f32);
            self.set_param(cell.index, norm);
        }
    }
    fn bend_range(&self) -> u8 {
        self.bend_range.load(Ordering::Relaxed)
    }
    fn bend_range_limit(&self) -> Option<u8> {
        // v297: the plugin's own full-scale bend range (None = it has no
        // detectable bend-range control, so the track range is the limit).
        self.bend_cell
            .map(|c| c.full_scale_st().round().clamp(0.0, 24.0) as u8)
    }
    fn chunk(&self) -> Option<Vec<u8>> {
        self.editor_state.lock().unwrap().clone()
    }
    fn live_patch(&self) -> (Vec<f32>, Option<VstPatch>) {
        let Some(h) = self.vst2.filter(|_| !self.is_dead()) else {
            let patch = self.chunk().map(|chunk| VstPatch { chunk, ..Default::default() });
            return (self.params.values(), patch);
        };
        let unsent = self.params.unsent();
        let n = self.descs.len();
        let asked = on_gui_thread(move || {
            crate::ffiguard::guarded(|| {
                let program = (h.program_count() > 0)
                    .then(|| h.dispatch(3, 0, 0, std::ptr::null_mut(), 0.0) as i32);
                let chunk = h.chunk().unwrap_or_default();
                let values: Vec<f32> = (0..n).map(|k| h.get_param(k as i32)).collect();
                (VstPatch { chunk, program, ..Default::default() }, values)
            })
        });
        match asked.and_then(|r| r) {
            Ok((patch, now)) => (self.params.merged(&unsent, &now), Some(patch)),
            Err(e) => {
                eprintln!("[slooper] \u{201c}{}\u{201d} did not hand over its patch: {e}", self.name);
                (self.params.values(), None)
            }
        }
    }
    fn vst2_handle(&self) -> Option<Vst2Handle> {
        RtStageEntry::vst2_handle(self)
    }
    fn editor_open(&self) -> bool {
        self.editor_open.load(Ordering::Relaxed)
    }
    fn open_vst3_editor(
        &self,
        sample_rate: u32,
        title: &str,
    ) -> Result<crate::vstedit::EditorWindow, String> {
        RtStageEntry::open_vst3_editor(self, sample_rate, title)
    }
}

/// One plugin found while scanning the VST folders.
#[derive(Clone, Debug)]
pub struct VstEntry {
    pub path: PathBuf,
    pub kind: VstKind,
    pub name: String,
    pub vendor: String,
    /// Plugin takes no audio inputs (VST2 `inputs == 0`, VST3 empty input
    /// buses): it generates sound from MIDI, so the UI offers it in the
    /// per-track synthesizer slot as well as the effects chain.
    pub instrument: bool,
    /// The concrete plugin inside a multi-plugin file: the CLAP descriptor
    /// id, or the class id of a VST3 suite (v1570). None for a file holding
    /// one VST2/VST3 plugin.
    pub plugin_id: Option<String>,
    /// Set when the file looked like a plugin but failed to probe; the
    /// picker shows it greyed out instead of silently hiding broken files.
    pub error: Option<String>,
}

/// 0-based MIDI channel index -> vst3-host channel enum (no `from_index` there).
const MIDI_CHANNELS: [vst3_host::midi::MidiChannel; 16] = [
    vst3_host::midi::MidiChannel::Ch1,
    vst3_host::midi::MidiChannel::Ch2,
    vst3_host::midi::MidiChannel::Ch3,
    vst3_host::midi::MidiChannel::Ch4,
    vst3_host::midi::MidiChannel::Ch5,
    vst3_host::midi::MidiChannel::Ch6,
    vst3_host::midi::MidiChannel::Ch7,
    vst3_host::midi::MidiChannel::Ch8,
    vst3_host::midi::MidiChannel::Ch9,
    vst3_host::midi::MidiChannel::Ch10,
    vst3_host::midi::MidiChannel::Ch11,
    vst3_host::midi::MidiChannel::Ch12,
    vst3_host::midi::MidiChannel::Ch13,
    vst3_host::midi::MidiChannel::Ch14,
    vst3_host::midi::MidiChannel::Ch15,
    vst3_host::midi::MidiChannel::Ch16,
];

/// Default VST search folders (the usual Linux conventions), existing ones
/// only. Users may add their own folders in the VST window.
pub fn default_vst_dirs() -> Vec<PathBuf> {
    // W6: Windows has its own convention set (see `windows_vst_dirs`); the
    // Linux list below is byte-identical to its pre-W6 form.
    if cfg!(windows) {
        return windows_vst_dirs();
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(home) = std::env::var("HOME") {
        dirs.push(PathBuf::from(&home).join(".vst3"));
        dirs.push(PathBuf::from(&home).join(".vst"));
        // Wine prefixes: the folders common Windows installers drop
        // plugins into, so a .dll placed there is found (and yabridged)
        // with zero configuration.
        let win = [
            "drive_c/Program Files/Steinberg/VSTPlugins",
            "drive_c/Program Files/Common Files/VSTPlugins",
            "drive_c/Program Files/VSTPlugins",
            "drive_c/VSTPlugins",
        ];
        for base in ["wine", ".wine"] {
            for w in win {
                dirs.push(PathBuf::from(&home).join(base).join(w));
            }
        }
    }
    dirs.push(PathBuf::from("/usr/lib/vst3"));
    dirs.push(PathBuf::from("/usr/lib/vst"));
    dirs.push(PathBuf::from("/usr/lib64/vst3"));
    dirs.push(PathBuf::from("/usr/local/lib/vst3"));
    dirs.push(PathBuf::from("/usr/local/lib/vst"));
    // CLAP standard search paths (entry.h): ~/.clap, /usr/lib/clap, plus
    // CLAP_PATH (colon list). Same directory walk; extension dispatch.
    if let Ok(home) = std::env::var("HOME") {
        dirs.push(PathBuf::from(&home).join(".clap"));
    }
    dirs.push(PathBuf::from("/usr/lib/clap"));
    dirs.push(PathBuf::from("/usr/local/lib/clap"));
    if let Ok(extra) = std::env::var("VST_PATH") {
        for p in extra.split(':') {
            if !p.is_empty() {
                dirs.push(PathBuf::from(p));
            }
        }
    }
    if let Ok(extra) = std::env::var("CLAP_PATH") {
        for p in extra.split(':') {
            if !p.is_empty() {
                dirs.push(PathBuf::from(p));
            }
        }
    }
    dirs.retain(|d| d.is_dir());
    dirs
}

/// W6: the standard Windows plugin folders (existing ones only). VST2 has
/// no official directory — this is the de-facto set installers actually
/// write to; VST3 (`Common Files\\VST3`) and CLAP (`%COMMONPROGRAMFILES%\\CLAP`
/// system, `%LOCALAPPDATA%\\CLAP` user) follow their SDK defaults. `VST_PATH`
/// / `CLAP_PATH` work on both OSes; the `;` path-list separator is handled
/// by [`std::env::split_paths`].
fn windows_vst_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let add = |dirs: &mut Vec<PathBuf>, p: PathBuf| {
        if !dirs.contains(&p) {
            dirs.push(p);
        }
    };
    if let Ok(pf) = std::env::var("ProgramFiles") {
        for sub in [
            r"Steinberg\VstPlugins",
            r"Common Files\VST",
            r"Common Files\VSTPlugins",
            r"Common Files\Steinberg\vstplugins",
            r"Common Files\VST3",
            r"VSTPlugins",
        ] {
            add(&mut dirs, PathBuf::from(&pf).join(sub));
        }
    }
    if let Ok(cf) = std::env::var("COMMONPROGRAMFILES") {
        add(&mut dirs, PathBuf::from(cf).join("CLAP"));
    }
    if let Ok(la) = std::env::var("LOCALAPPDATA") {
        add(&mut dirs, PathBuf::from(la).join("CLAP"));
    }
    for var in ["VST_PATH", "CLAP_PATH"] {
        if let Ok(extra) = std::env::var(var) {
            for p in std::env::split_paths(&extra) {
                if !p.as_os_str().is_empty() {
                    add(&mut dirs, p);
                }
            }
        }
    }
    dirs.retain(|d| d.is_dir());
    dirs
}

/// W6: which path to hand the VST3 probe for a `.vst3` entry. Linux: the
/// entry itself — `vst3_host::discovery::get_plugin_info` resolves
/// `Contents/x86_64-linux/*.so` bundles internally, exactly as before.
/// Windows: real bundles ship the module as `Contents/<arch>-win/<name>.vst3dll`,
/// which that resolver (looking for `*.vst3` only) would miss, so resolve a
/// concrete module file here; anything else passes through unchanged.
fn vst3_probe_target(p: &Path) -> PathBuf {
    #[cfg(windows)]
    if p.is_dir() {
        if let Some(bin) = windows_vst3_binary(p) {
            return bin;
        }
    }
    p.to_path_buf()
}

/// The loadable module inside a Windows VST3 bundle, preferring this
/// architecture's folder and the canonical `.vst3dll` extension (the SDK
/// convention that avoids Windows treating the module as a plain DLL).
#[cfg(windows)]
fn windows_vst3_binary(dir: &Path) -> Option<PathBuf> {
    let contents = dir.join("Contents");
    for folder in ["x86_64-win", "arm64ec-win", "arm64x-win", "arm64-win"] {
        let Ok(entries) = std::fs::read_dir(contents.join(folder)) else {
            continue;
        };
        let files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        for ext in ["vst3dll", "vst3"] {
            if let Some(hit) = files
                .iter()
                .find(|q| q.is_file() && q.extension().map(|x| x == ext).unwrap_or(false))
            {
                return Some(hit.clone());
            }
        }
    }
    None
}

/// Scan the given folders for VST2/VST3 plugins. Each folder is searched
/// directly plus one level of subdirectories (the "label pack" layout).
/// VST2 and single-plugin VST3 probes start the plugin once, in a child
/// process: besides the metadata, that finds the ones that crash on start.
pub fn scan(dirs: &[PathBuf]) -> Vec<VstEntry> {
    // Production default: honour the wine-free-scan switch if set.
    scan_with(dirs, std::env::var("SLOOPER_SKIP_BRIDGED").is_ok())
}

/// `scan` with the yabridge-skip decision made explicit (unit tests pass
/// `skip_bridged = true` for local scans — instantiating a Wine wrapper
/// from a unit test risks aborting the process, see below — and `false`
/// for fixtures that must prove sidecar discovery works).
fn scan_with(dirs: &[PathBuf], skip_bridged: bool) -> Vec<VstEntry> {
    // v37: CRASH-ISOLATED SCAN. One hostile vendor module killed EVERY
    // user-facing scan of this machine (OB-Xf's probe SIGSEGVs the whole
    // process — and because ~/.clap sorts after ~/.vst3, one bad VST3
    // silently deleted every CLAP from the picker; the same crash killed
    // in-app Rescans and the v36 smokes). Every dlopen probe now runs in a
    // forked child that writes its rows through a pipe and `_exit`s; a
    // crashing child costs one greyed row, nothing else. The loader lock is
    // held across every fork+collect so a child can never race a parent
    // dlopen for glibc's loader lock (the one fork-unsafe lock in play).
    let _loader = vst_loader_lock();
    scan_inner(dirs, skip_bridged)
}

/// v310: the scan's identity key for a path — `canonicalize` (resolves
/// symlinked scan roots), verbatim fallback when the path cannot resolve.
/// Same recipe as the editor-probe `probe_key`.
fn scan_canon_key(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

fn scan_inner(dirs: &[PathBuf], skip_bridged: bool) -> Vec<VstEntry> {
    // One slot per file in walk order; `jobs` names the slots still to fill.
    let mut out: Vec<Vec<VstEntry>> = Vec::new();
    let mut jobs: Vec<ProbeJob> = Vec::new();
    // v310: de-duplicate by CANONICAL path (symlinked scan roots such as
    // `/usr/lib64 -> lib` reach one bundle through several verbatim paths);
    // the entry keeps the FIRST-seen verbatim path (scan-root order wins).
    let mut seen: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    let mut seen_roots: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    for root in dirs {
        if !root.is_dir() {
            continue;
        }
        // A root that canonicalizes onto an already-walked root adds nothing.
        if !seen_roots.insert(scan_canon_key(root)) {
            continue;
        }
        let subdirs = std::fs::read_dir(root)
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_dir());
        for dir in std::iter::once(root.clone()).chain(subdirs) {
            let entries = match std::fs::read_dir(&dir) {
                Ok(rd) => rd,
                Err(_) => continue,
            };
            for e in entries.flatten() {
                let p = e.path();
                let key = scan_canon_key(&p);
                if seen.contains(&key) {
                    continue;
                }
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                // W6: Windows file systems are case-insensitive and real
                // plugins end in `.dll`/`.DLL`/anything — match extensions on
                // a lowercased copy there. Linux keeps the byte-exact name
                // (an uppercase `.SO` stays invisible, as always).
                let lower;
                let match_name: &str = if cfg!(windows) {
                    lower = name.to_ascii_lowercase();
                    lower.as_str()
                } else {
                    name
                };
                // v37: every probe dispatches through `probe_isolated` —
                // one crash-prone file (see `scan_with`) must cost one
                // greyed row, never the whole registry.
                let target: Option<(PathBuf, VstKind)> =
                    if crate::claphost::is_clap_file(match_name) && !p.is_dir() {
                        // One entry PER plugin descriptor (a .clap can host
                        // several). Probe never instantiates, so unlike VST2
                        // this is safe on any file, but keep the same
                        // error-as-greyed-row contract.
                        Some((p.clone(), VstKind::Clap))
                    } else if match_name.ends_with(".vst3") {
                        // W6: on Windows this resolves the real bundle module
                        // (`vst3_probe_target`); Linux passes through.
                        Some((vst3_probe_target(&p), VstKind::V3))
                    } else if match_name.ends_with(".vst") && p.is_dir() {
                        // VST2 bundle layout (`Foo.vst/Contents/<arch>.so`) —
                        // what yabridge writes for Windows plugins and what
                        // many Linux packs ship. Probe the real library inside.
                        bundle_so(&p).map(|so| (so, VstKind::V2))
                    } else if match_name.ends_with(".so") && !p.is_dir() {
                        Some((p.clone(), VstKind::V2))
                    } else if cfg!(windows) && match_name.ends_with(".dll") && !p.is_dir() {
                        // W6: native Windows VST2 — the `.so` of this OS.
                        // (On Linux raw `.dll`s stay never-probed: they are
                        // yabridge companions, not loadables — v10/w6 pins.)
                        Some((p.clone(), VstKind::V2))
                    } else {
                        None
                    };
                // v17: an already-instantiated, unchanged file is NOT probed
                // again — creating (and worse, dropping) a second instance of
                // a live library tears down the toolkit singletons the live
                // instance still uses (the Vitalium crash). Reuse its identity.
                // v2990: looked up by `target`, the file the probe and `open`
                // save under. For a plugin folder that is not `p`.
                if let Some(cached) = target.as_ref().and_then(|(lib, _)| cached_entries(lib)) {
                    seen.insert(key.clone());
                    out.push(cached);
                    continue;
                }
                // yabridge wrappers dlopen straight into a Wine-host probe;
                // when the Wine side cannot come up, yabridge's chainloader
                // calls abort() INSIDE this process — unrecoverable.
                // W6: a Linux-only concept (yabridge does not exist on
                // Windows, where `.dll` names are the plugins themselves).
                if cfg!(unix)
                    && skip_bridged
                    && (name.contains(".dll.") || is_yabridge_output(&dir))
                {
                    continue;
                }
                // v19.1: a real chainloader wrapper is guarded even in
                // production — if the probe says Wine cannot host, the entry
                // gets an error note instead of aborting the process.
                // Only for formats scan would actually dlopen: raw `.dll`s
                // inside yabridge folders stay invisible, as always.
                let probeable = name.ends_with(".vst3")
                    || (name.ends_with(".vst") && p.is_dir())
                    || (name.ends_with(".so") && !p.is_dir());
                let wine = probeable && is_wine_bridged(&p);
                if wine {
                    // v22: heal a self-referencing companion symlink BEFORE
                    // probing — yabridge itself only answers with an ELOOP
                    // toast and a dead instance (the user's Delay Lama
                    // report), and it does that on EVERY scan/open.
                    if bridge_companion_dll(&p).is_none() {
                        repair_looped_companion(&p, dirs);
                    }
                    if let Err(why) = bridge_ok(bridge_needs32(&p)) {
                        seen.insert(key.clone());
                        out.push(vec![bridge_error_entry(&p, why)]);
                        continue;
                    }
                }
                if let Some((lib, kind)) = target {
                    seen.insert(key.clone());
                    // yabridge wraps CLAPs too; only the check above skips them.
                    let wine = wine || (kind == VstKind::Clap && is_wine_bridged(&p));
                    jobs.push(ProbeJob { slot: out.len(), lib, kind, wine });
                    out.push(Vec::new());
                }
            }
        }
    }
    let limit = std::thread::available_parallelism().map_or(1, |n| n.get()).min(4);
    run_probes(jobs, limit, probe_isolated, |slot, rows| out[slot] = rows);
    let mut out: Vec<VstEntry> = out.into_iter().flatten().collect();
    out.sort_by_key(|e| e.name.to_lowercase());
    out
}

/// Locate the loadable library inside a `Foo.vst` bundle directory.
fn bundle_so(dir: &Path) -> Option<PathBuf> {
    let c = dir.join("Contents");
    for name in ["x86-64.so", "x86_64-linux.so", "x86_64.so", "x86-linux.so"] {
        let p = c.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    // Unknown arch spelling: take the only .so if there is exactly one.
    let oks: Vec<PathBuf> = std::fs::read_dir(&c)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().map(|x| x == "so").unwrap_or(false))
        .collect();
    if oks.len() == 1 {
        Some(oks.into_iter().next().unwrap())
    } else {
        None
    }
}

/// True when the yabridge control tool is installed (Windows VST support).
pub fn yabridge_available() -> bool {
    // W6: yabridge is the Linux Wine bridge — on Windows plugins are native,
    // so the UI must never offer it.
    if cfg!(windows) {
        return false;
    }
    yabridgectl_path().is_some()
}

fn yabridgectl_path() -> Option<PathBuf> {
    let mut cands: Vec<PathBuf> = Vec::new();
    if let Ok(home) = std::env::var("HOME") {
        cands.push(PathBuf::from(&home).join(".local/bin/yabridgectl"));
    }
    cands.push(PathBuf::from("/usr/bin/yabridgectl"));
    cands.push(PathBuf::from("/usr/local/bin/yabridgectl"));
    cands.into_iter().find(|p| p.is_file())
}

/// v0.10 drop-in Windows VST support (yabridge + Wine), no configuration.
///
/// Scans the plugin folders for `.dll` files — Windows plugins the user
/// simply dropped in — registers each containing folder with yabridgectl
/// and runs `sync`, which writes native `.so` wrappers into `~/.vst` and
/// `~/.vst3` (the folders we already scan). Returns a one-line summary
/// when any wrapping happened, `None` when there was nothing to do or
/// yabridge is not installed. Never fails the caller's native scan.
pub fn yabridge_sync(roots: &[PathBuf]) -> Option<String> {
    // W6: no Wine, no yabridge, nothing to sync on Windows.
    if cfg!(windows) {
        return None;
    }
    let exe = yabridgectl_path()?;
    let dll_dirs = dll_source_dirs(roots);
    if dll_dirs.is_empty() {
        return None;
    }
    let mut added = 0usize;
    for d in &dll_dirs {
        // `yabridgectl add` on an already-registered folder succeeds with no
        // output (verified 2026-12-14, two adds against a fresh config), so
        // the result is deliberately not inspected; `sync` below reports.
        let _ = std::process::Command::new(&exe)
            .arg("add")
            .arg(d)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        added += 1;
    }
    let out = std::process::Command::new(&exe)
        .arg("sync")
        .env("PATH", format!("{}:/usr/bin:/bin", exe.parent()?.display()))
        .output()
        .ok()?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let line = text
        .lines()
        .rev()
        .find(|l| l.contains("Finished setting up"))
        .unwrap_or("yabridge sync done")
        .trim()
        .to_string();
    Some(format!(
        "yabridge: {added} Windows plugin folder(s) processed — {line}"
    ))
}

// ---------------------------------------------------------------------------
// v19.1 Wine-bridge guard. A yabridge chainloader calls abort() INSIDE this
// process when its Wine host cannot start (reproduced on the release install:
// desktop session without WINELOADER → WoW64-only Wine 11 → the 32-bit host
// dies `c000007b` → chainloader prints "The Wine host process has exited
// unexpectedly" and aborts the app). dlopen of the wrapper IS the abort —
// there is no error path after it. The only defense that works is asking
// Wine, BEFORE any dlopen, whether it can run its own host binary at all.
// ---------------------------------------------------------------------------

/// Fingerprint yabridge embeds in every chainloader wrapper it copies into
/// the plugin folders (its own debug/source path, survives stripping).
const CHAINLOADER_MAGIC: &[u8] = b"libyabridge-chainloader";

/// True when `p` contains yabridge chainloader magic bytes. Only the first
/// 512 KiB of small files is read — wrappers are ~89 KiB, real plugin
/// binaries are usually larger and never touched.
fn is_chainloader_file(p: &Path) -> bool {
    if p.metadata().map(|m| m.len() > 512 * 1024).unwrap_or(true) {
        return false;
    }
    std::fs::File::open(p)
        .and_then(|mut f| {
            use std::io::Read;
            let mut buf = vec![0u8; 512 * 1024];
            let n = f.read(&mut buf)?;
            buf.truncate(n);
            Ok(buf
                .windows(CHAINLOADER_MAGIC.len())
                .any(|w| w == CHAINLOADER_MAGIC))
        })
        .unwrap_or(false)
}

/// Every `.so` inside a bundle's `Contents/` (directly or one arch subdir
/// down) — covers both the VST3 `Contents/x86_64-linux/` and VST2
/// `Contents/x86-64.so` layouts. Used for the chainloader magic check only.
fn bundle_inner_libs(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir.join("Contents")) else {
        return out;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Ok(rd2) = std::fs::read_dir(&p) {
                out.extend(
                    rd2.flatten()
                        .map(|e2| e2.path())
                        .filter(|q| q.extension().map(|x| x == "so").unwrap_or(false)),
                );
            }
        } else if p.extension().map(|x| x == "so").unwrap_or(false) {
            out.push(p);
        }
    }
    out
}

/// The folders `yabridge_sync` registers: scan roots + one sub-level that
/// directly contain Windows plugin files.
///
/// v22 NEVER a yabridge output folder. yabridge's centralized layout writes
/// wrapper + companion `.dll` symlink into `<vstdir>/yabridge/`; the
/// companion is a SYMLINK, so registering that folder as a plugin source
/// teaches yabridgectl to record its own symlink as the DLL's source — the
/// next sync then regenerates the companion pointing AT ITSELF and every
/// load dies ELOOP ("Too many levels of symbolic links", the Delay Lama
/// toast). The scan guard uses the same `/yabridge/` marker for 5 years of
/// releases; this closes the sync side.
fn dll_source_dirs(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut dll_dirs: Vec<PathBuf> = Vec::new();
    for root in roots {
        let subdirs = std::fs::read_dir(root)
            .ok()
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_dir());
        for dir in std::iter::once(root.clone()).chain(subdirs) {
            if is_yabridge_output(&dir) {
                continue;
            }
            let has = std::fs::read_dir(&dir)
                .ok()
                .into_iter()
                .flatten()
                .filter_map(|e| e.ok())
                .any(|e| {
                    e.path()
                        .extension()
                        .map(|x| x.eq_ignore_ascii_case("dll"))
                        .unwrap_or(false)
                });
            if has && !dll_dirs.contains(&dir) {
                dll_dirs.push(dir);
            }
        }
    }
    dll_dirs
}

/// True for yabridge's own generated-output folders (`<scan dir>/yabridge`):
/// they contain wrappers and companion symlinks, never the source DLLs.
fn is_yabridge_output(dir: &Path) -> bool {
    let s = dir.to_string_lossy();
    s.contains("/yabridge/") || s.ends_with("/yabridge")
}

/// v22 self-repair for the self-referencing companion symlink left behind by
/// the historical mistake above: `X.dll -> …/yabridge/X.dll` (ELOOP). When a
/// wrapper's companion exists as a symlink that does not resolve, hunt the
/// real same-named DLL (scan roots + yabridgectl's registered plugin dirs,
/// one sub-level deep) and re-point the link. `None` when nothing is broken
/// or nothing real was found — the bridge guard then reports honestly.
fn repair_looped_companion(wrapper: &Path, scan_dirs: &[PathBuf]) -> Option<PathBuf> {
    let name = wrapper.file_name()?.to_str()?;
    let stem = name
        .strip_suffix(".so")
        .or_else(|| name.strip_suffix(".vst3"))
        .unwrap_or(name);
    let dll_name = if stem.ends_with(".dll") {
        stem.to_string()
    } else {
        format!("{stem}.dll")
    };
    let link = wrapper.parent()?.join(&dll_name);
    // Only a link that EXISTS (as a symlink) but does not resolve is broken;
    // a missing companion is yabridgectl's business (sync recreates it).
    let raw = std::fs::symlink_metadata(&link).ok()?;
    if !raw.file_type().is_symlink() {
        return None;
    }
    if std::fs::File::open(&link).is_ok() {
        return None; // resolves fine
    }
    // Candidate homes for the real file: the scan dirs, plus every folder
    // yabridgectl itself knows about (its config records where it found
    // the DLL originally — the same information the loop corrupted).
    let mut cand_dirs: Vec<PathBuf> = scan_dirs.to_vec();
    if let Ok(home) = std::env::var("HOME") {
        let cfgp = std::path::Path::new(&home).join(".config/yabridgectl/config.toml");
        if let Ok(txt) = std::fs::read_to_string(&cfgp) {
            // `plugin_dirs = [ 'a', 'b', ... ]` — single-quoted TOML strings.
            for seg in txt.split('\'') {
                let p = PathBuf::from(seg);
                if p.is_absolute() && p.is_dir() {
                    cand_dirs.push(p);
                }
            }
        }
    }
    for base in cand_dirs {
        let subs = std::fs::read_dir(&base)
            .ok()
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_dir());
        for dir in std::iter::once(base).chain(subs) {
            let cand = dir.join(&dll_name);
            // Real Windows binary = proof; a symlink that resolves to one
            // proves nothing about the ORIGINAL (it may be the loop).
            if dir.join(&dll_name) == link {
                continue;
            }
            if matches!(std::fs::symlink_metadata(&cand), Ok(m) if !m.file_type().is_symlink())
                && pe_machine(&cand).is_some()
            {
                std::fs::remove_file(&link).ok()?;
                // W6: symlinks are the Unix mechanism and the ONLY compile-level
                // Unix dependency in this region; on Windows the whole yabridge
                // repair path is unreachable (`is_wine_bridged` returns false).
                #[cfg(unix)]
                std::os::unix::fs::symlink(&cand, &link).ok()?;
                if std::fs::File::open(&link).is_ok() {
                    eprintln!(
                        "[vsthost] repaired looped companion link {} -> {}",
                        link.display(),
                        cand.display()
                    );
                    return Some(cand);
                }
                return None;
            }
        }
    }
    None
}

/// The Windows `.dll` a wrapper sits next to: yabridge keeps `X.so`/
/// `X.dll.so`/`X.vst3` and `X.dll` side by side.
fn bridge_companion_dll(p: &Path) -> Option<PathBuf> {
    let name = p.file_name()?.to_str()?;
    let stem = name
        .strip_suffix(".so")
        .or_else(|| name.strip_suffix(".vst3"))
        .unwrap_or(name);
    let dll = if stem.ends_with(".dll") {
        stem.to_string()
    } else {
        format!("{stem}.dll")
    };
    let p = p.parent()?.join(dll);
    p.is_file().then_some(p)
}

/// PE `Machine` field of a Windows DLL (`None` when not a parseable PE):
/// 0x014c = i386, 0x8664 = x86-64.
fn pe_machine(dll: &Path) -> Option<u16> {
    let b = std::fs::read(dll).ok()?;
    if b.len() < 0x40 || &b[0..2] != b"MZ" {
        return None;
    }
    let off = u32::from_le_bytes([b[0x3c], b[0x3d], b[0x3e], b[0x3f]]) as usize;
    if off + 6 > b.len() || &b[off..off + 4] != b"PE\0\0" {
        return None;
    }
    Some(u16::from_le_bytes([b[off + 4], b[off + 5]]))
}

/// Whether this wrapper needs a 32-bit-capable Wine host. Unknown PE → true:
/// guessing 64 wrongly means an in-process abort, guessing 32 wrongly means
/// a false "unavailable" note. The asymmetry decides.
fn bridge_needs32(p: &Path) -> bool {
    !matches!(
        bridge_companion_dll(p).as_deref().and_then(pe_machine),
        Some(0x8664)
    )
}

/// True when probing/loading `p` would dlopen a yabridge chainloader —
/// i.e. drag Wine into THIS process.
fn is_wine_bridged(p: &Path) -> bool {
    // W6: yabridge is a Linux-only mechanism — on Windows nothing is ever
    // Wine-bridged, which keeps every bridge path in scan/open inert.
    if cfg!(windows) {
        return false;
    }
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if p.to_string_lossy().contains("/yabridge/") {
        return true;
    }
    if name.ends_with(".vst3") || name.ends_with(".vst") {
        let libs = bundle_inner_libs(p);
        return libs.iter().any(|so| is_chainloader_file(so))
            || (name.contains(".dll.") && bridge_companion_dll(p).is_some());
    }
    if is_chainloader_file(p) {
        return true;
    }
    // Sidecar naming ALONE is not proof (the v10 fixture renames a real
    // Linux plugin that way): it only guards when the companion `.dll`
    // actually parses as a Windows binary.
    name.contains(".dll.")
        && bridge_companion_dll(p)
            .map(|d| pe_machine(&d).is_some())
            .unwrap_or(false)
}

/// The Wine loader the chainloader child would pick (yabridge honours
/// `WINELOADER`, else `wine` on PATH): probe THAT one, not some other wine.
/// `SLOOPER_WINE` overrides everything (test seam).
fn bridge_wine_loader() -> Option<PathBuf> {
    for var in ["SLOOPER_WINE", "WINELOADER"] {
        if let Ok(v) = std::env::var(var) {
            let v = v.trim();
            if !v.is_empty() {
                return Some(PathBuf::from(v));
            }
        }
    }
    if let Ok(path) = std::env::var("PATH") {
        for dir in path.split(':') {
            let c = Path::new(dir).join("wine");
            if c.is_file() {
                return Some(c);
            }
        }
    }
    ["/usr/bin/wine", "/usr/local/bin/wine"]
        .into_iter()
        .map(PathBuf::from)
        .find(|c| c.is_file())
}

/// Where yabridge installed its host binaries (the wrappers exec these
/// under Wine). `SLOOPER_YABRIDGE_DIR` overrides (test seam).
fn bridge_host_exe(need32: bool) -> Option<PathBuf> {
    let names: [&str; 2] = if need32 {
        ["yabridge-host-32.exe.so", "yabridge-host-32.exe"]
    } else {
        ["yabridge-host.exe.so", "yabridge-host.exe"]
    };
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(v) = std::env::var("SLOOPER_YABRIDGE_DIR") {
        dirs.push(PathBuf::from(v));
    }
    if let Ok(x) = std::env::var("XDG_DATA_HOME") {
        dirs.push(PathBuf::from(x).join("yabridge"));
    }
    if let Ok(home) = std::env::var("HOME") {
        dirs.push(PathBuf::from(home).join(".local/share/yabridge"));
    }
    dirs.extend(["/usr/share/yabridge", "/usr/lib/yabridge"].map(PathBuf::from));
    dirs.iter().find_map(|d| {
        names.iter().find_map(|n| {
            let p = d.join(n);
            p.is_file().then_some(p)
        })
    })
}

/// Run the Wine host once, argument-free, and judge the loader from its
/// output. Success markers: the host banner/usage (Wine RAN the PE — the
/// host then exits with a usage error or keeps running on its socket, and
/// a still-alive host at the deadline counts too). A silent, quick death is
/// treated as broken: a loader that cannot even produce the host's banner
/// has no business hosting plugins.
fn bridge_probe(loader: &Path, exe: &Path, need32: bool) -> Result<(), String> {
    let out_path = std::env::temp_dir().join(format!(
        "slooper-wine-probe-{}-{}.log",
        std::process::id(),
        if need32 { "32" } else { "64" }
    ));
    let f = std::fs::File::create(&out_path).map_err(|e| format!("probe temp file: {e}"))?;
    let f2 = f.try_clone().ok();
    let mut child = std::process::Command::new(loader)
        .arg(exe)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(f))
        .stderr(
            f2.map(std::process::Stdio::from)
                .unwrap_or(std::process::Stdio::null()),
        )
        .spawn()
        .map_err(|e| {
            format!(
                "Wine loader '{}' could not be started: {e}",
                loader.display()
            )
        })?;
    let start = std::time::Instant::now();
    let mut alive_at_deadline = false;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if start.elapsed().as_millis() >= 20_000 {
                    let _ = child.kill();
                    let _ = child.wait();
                    alive_at_deadline = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(_) => break,
        }
    }
    let txt = std::fs::read_to_string(&out_path).unwrap_or_default();
    let _ = std::fs::remove_file(&out_path);
    if txt.contains("host version") || txt.contains("Usage: yabridge-host") {
        return Ok(()); // Wine ran the host — the banner is the host itself talking
    }
    if alive_at_deadline {
        return Ok(()); // host process alive = Wine works, host waits on its socket
    }
    let why = if txt.contains("c000007b") {
        if need32 {
            "this Wine cannot run 32-bit Windows code (c000007b)"
        } else {
            "Wine cannot load its host binary (c000007b)"
        }
    } else if txt.contains("wineserver") {
        // Mixed Wine versions sharing one prefix: another build's wineserver
        // owns it right now. The REAL host load would hit the same wall —
        // surface it with the cure instead of a generic "cannot start".
        "a wineserver from a different Wine build holds the prefix — close all Windows-audio programs and retry"
    } else if txt.contains("failed to start") {
        "Wine failed to start its plugin host"
    } else {
        "Wine could not start its plugin host"
    };
    let tail: String = txt
        .lines()
        .filter(|l| !l.trim().is_empty())
        .rev()
        .take(2)
        .collect::<Vec<_>>()
        .join(" / ")
        .chars()
        .take(160)
        .collect();
    Err(if tail.is_empty() {
        why.to_string()
    } else {
        format!("{why} — last output: {tail}")
    })
}

/// Cached outcome of the two bitness probes; the env fingerprint invalidates
/// it, so tests (and fixed environments) re-probe instead of inheriting.
/// v21: a FAILURE is only sticky for [`bridge_retry_gap`] — one transient
/// wineserver race (mixed Wine builds draining) must never grey out every
/// bridged plugin for the whole process ("VST2 plugins never initialize").
struct BridgeProbeResult {
    key: String,
    ok32: Result<(), String>,
    ok64: Result<(), String>,
    /// When at least one side failed: the moment the pair was probed.
    failed_at: Option<std::time::Instant>,
}

/// How long a failed probe pair stays cached before the next open re-probes.
/// `SLOOPER_BRIDGE_RETRY_SECS` overrides (tests use 0; opens are rare and a
/// failed probe exits fast, so a short cooldown cannot be spammed).
fn bridge_retry_gap() -> std::time::Duration {
    std::env::var("SLOOPER_BRIDGE_RETRY_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(std::time::Duration::from_secs)
        .unwrap_or(std::time::Duration::from_secs(8))
}

fn bridge_probes() -> std::sync::MutexGuard<'static, Option<BridgeProbeResult>> {
    static CACHE: std::sync::OnceLock<Mutex<Option<BridgeProbeResult>>> =
        std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Ask Wine — once per process, once per bitness — whether it can host
/// Windows plugins. `SLOOPER_BRIDGE_PROBE=0` trusts wrappers blindly
/// (power-user escape hatch), `SLOOPER_SKIP_BRIDGED=1` never touches them.
fn bridge_ok(need32: bool) -> Result<(), String> {
    if std::env::var("SLOOPER_BRIDGE_PROBE")
        .map(|v| v == "0")
        .unwrap_or(false)
    {
        return Ok(());
    }
    let key = [
        std::env::var("SLOOPER_WINE").unwrap_or_default(),
        std::env::var("WINELOADER").unwrap_or_default(),
        std::env::var("SLOOPER_YABRIDGE_DIR").unwrap_or_default(),
        std::env::var("PATH").unwrap_or_default(),
    ]
    .join("\u{1}");
    let mut slot = bridge_probes();
    let needs_probe = slot
        .as_ref()
        .map(|c| {
            if c.key != key {
                return true; // environment changed — always re-probe
            }
            // v21: a dead-Wine verdict is a snapshot, not a life sentence.
            match (c.ok32.is_err() || c.ok64.is_err(), c.failed_at) {
                (true, Some(t)) => t.elapsed() >= bridge_retry_gap(),
                (true, None) => true,
                _ => false,
            }
        })
        .unwrap_or(true);
    if needs_probe {
        let probe = |n32: bool| match (bridge_wine_loader(), bridge_host_exe(n32)) {
            (None, _) => Err("Wine not found (install Wine or set WINELOADER)".to_string()),
            (_, None) => {
                Err("yabridge host binaries not found (run `yabridgectl sync`)".to_string())
            }
            (Some(w), Some(h)) => bridge_probe(&w, &h, n32),
        };
        let ok32 = probe(true);
        let ok64 = probe(false);
        let failed = ok32.is_err() || ok64.is_err();
        *slot = Some(BridgeProbeResult {
            key,
            ok32,
            ok64,
            failed_at: failed.then(std::time::Instant::now),
        });
    }
    let c = slot.as_ref().expect("bridge probe cache just filled");
    if need32 {
        c.ok32.clone()
    } else {
        c.ok64.clone()
    }
}

/// Scan result for a bridged plugin the probe refused: a greyed "not
/// loaded" row naming what to do, never a crashed app.
fn bridge_error_entry(p: &Path, why: String) -> VstEntry {
    let name = base_label(p).trim_end_matches(".dll").to_string();
    let kind = if p.to_string_lossy().contains(".vst3") {
        VstKind::V3
    } else {
        VstKind::V2
    };
    VstEntry {
        path: p.to_path_buf(),
        kind,
        name: format!("{name} (Windows)"),
        vendor: "Wine".to_string(),
        instrument: false,
        plugin_id: None,
        error: Some(format!(
            "Wine bridge unavailable: {why}. Set WINELOADER to a Wine build that runs {}-bit plugins, then rescan",
            if bridge_needs32(p) { "32" } else { "64" }
        )),
    }
}

fn base_label(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("?")
        .trim_end_matches(".vst3")
        .trim_end_matches(".so")
        .to_string()
}

/// v42: shared error row for probes that threw (a crashing bridge during
/// scan must grey out one row, not kill the scan or the app).
fn probe_threw(path: &Path, kind: VstKind, e: &str) -> VstEntry {
    VstEntry {
        path: path.to_path_buf(),
        kind,
        name: base_label(path),
        vendor: String::new(),
        instrument: false,
        plugin_id: None,
        error: Some(format!("threw during probe: {e}")),
    }
}

fn probe_vst3(path: &Path) -> Vec<VstEntry> {
    match crate::ffiguard::guarded(|| probe_vst3_inner(path)) {
        Ok(entries) => entries,
        Err(e) => vec![probe_threw(path, VstKind::V3, &e)],
    }
}

/// What a VST3 class says it is: `Some(true)` = instrument, `Some(false)` =
/// effect, `None` = undeclared. Trust this before the bus shape: synths with
/// a feedback/side-chain bus (JS80P) declare `Instrument|Synth` yet HAVE an
/// audio input bus.
fn v3_declared_instrument(category: &str) -> Option<bool> {
    let cat = category.to_ascii_lowercase();
    if cat.contains("instrument") || cat.contains("synth") {
        Some(true)
    } else if cat.contains("fx") || cat.contains("effect") {
        Some(false)
    } else {
        None
    }
}

/// v1570: one row per plugin of a multi-plugin VST3 bundle, straight from the
/// factory. `undeclared` answers "instrument?" for a class that does not say.
fn v3_class_rows(
    path: &Path,
    classes: &[vst3_host::discovery::AudioClass],
    mut undeclared: impl FnMut(&str) -> bool,
) -> Vec<VstEntry> {
    classes
        .iter()
        .map(|c| VstEntry {
            path: path.to_path_buf(),
            kind: VstKind::V3,
            name: if c.name.trim().is_empty() { base_label(path) } else { c.name.clone() },
            vendor: c.vendor.clone(),
            instrument: v3_declared_instrument(&c.category)
                .unwrap_or_else(|| undeclared(&c.class_id)),
            plugin_id: Some(c.class_id.clone()),
            error: None,
        })
        .collect()
}

/// Load one plugin of a VST3 file: the class `class_id`, or the first one.
fn load_v3(
    path: &Path,
    class_id: Option<&str>,
    sample_rate: u32,
) -> vst3_host::Result<vst3_host::Plugin> {
    match class_id {
        None => vst3_host::simple::load_plugin_with_settings(path, sample_rate as f64, VST_BLOCK),
        Some(id) => vst3_host::Vst3Host::builder()
            .sample_rate(sample_rate as f64)
            .block_size(VST_BLOCK)
            .build()?
            .load_plugin_class(path, id),
    }
}

fn probe_vst3_inner(path: &Path) -> Vec<VstEntry> {
    // Never re-instantiate a live/unchanged library (see `cached_entries`).
    if let Some(cached) = cached_entries(path) {
        return cached;
    }
    let found = vst3_host::discovery::get_audio_classes(path).and_then(|classes| {
        // A module without an audio class still lists under its first class.
        match classes.first() {
            Some(c) => Ok((c.name.clone(), c.vendor.clone(), classes)),
            None => vst3_host::discovery::get_plugin_info(path)
                .map(|info| (info.name, info.vendor, classes)),
        }
    });
    let (name, vendor, classes) = match found {
        Ok(found) => found,
        Err(err) => {
            return vec![VstEntry {
                path: path.to_path_buf(),
                kind: VstKind::V3,
                name: base_label(path),
                vendor: String::new(),
                instrument: false,
                plugin_id: None,
                error: Some(err.to_string()),
            }]
        }
    };
    if classes.len() > 1 {
        // Only a class that hides its type is instantiated, and at most eight
        // per bundle: a suite can hold hundreds.
        let mut probes_left = 8;
        let rows = v3_class_rows(path, &classes, |id| {
            if probes_left == 0 {
                return false;
            }
            probes_left -= 1;
            let Ok(p) = load_v3(path, Some(id), 44_100) else { return false };
            let no_inputs = p.bus_arrangements().map(|b| b.inputs.is_empty()).unwrap_or(false);
            std::mem::forget(p); // leaked like the single-plugin probe below
            no_inputs
        });
        cache_entries(path, rows.clone());
        return rows;
    }
    let name = if name.trim().is_empty() { base_label(path) } else { name };
    // Instrument or effect? Instantiate once (UI thread, scan only)
    // and look at the audio buses: a synth has no audio inputs.
    // v17: the probe instance is LEAKED, exactly like the VST2
    // probe's documented rule — dropping it fires `deleteInstance`
    // /terminate into the binary, and the one-shot process globals
    // it tears down (JUCE singletons, DPF connection points) belong
    // to every other instance of this plugin in the process: the
    // Vitalium crash (delete-while-active warnings, then SEGV).
    let mut instrument = false;
    if let Ok(p) = vst3_host::simple::load_plugin(path) {
        instrument = v3_declared_instrument(&p.info().category).unwrap_or_else(|| {
            p.bus_arrangements().map(|b| b.inputs.is_empty()).unwrap_or(false)
        });
        note_instantiated(path, VstKind::V3, name.clone(), vendor.clone(), instrument);
        std::mem::forget(p);
    }
    vec![VstEntry {
        path: path.to_path_buf(),
        kind: VstKind::V3,
        name,
        vendor,
        instrument,
        plugin_id: None,
        error: None,
    }]
}

/// VST2 instrument classification. `PluginFlags::IS_SYNTH` (bit 8 of
/// AEffect.flags — NOT bit 0, that is HAS_EDITOR) is the spec answer,
/// but several bridges/vendors leave it clear, so a plugin with NO audio
/// inputs still counts (a synth takes notes, not audio). A synth that
/// ALSO declares an audio input (Analog Lab V: external audio through
/// its engine) is only caught by the flag — the old `inputs == 0` rule
/// shelved it as an effect and hid it from the synth picker.
fn vst2_is_instrument(flags: i32, inputs: i32) -> bool {
    (flags & (1 << 8)) != 0 || inputs == 0
}

/// Picker name and instrument flag of a VST2, for the scan probe and for a
/// load: both save the row a rescan reuses. `flags` is the raw AEffect field
/// (the loader's `plugin::Info` drops it).
fn vst2_identity(path: &Path, flags: i32, info: &vst2::plugin::Info) -> (String, bool) {
    // Some bridges (yabridge + Arturia) hand back a blank AEffect name until
    // their Wine side finishes loading — a blank row in the synth picker is
    // never acceptable: fall back to the file stem, which yabridge names
    // after the real product.
    let name = if info.name.trim().is_empty() {
        base_label(path)
    } else {
        info.name.clone()
    };
    (name, vst2_is_instrument(flags, info.inputs))
}

fn probe_vst2(path: &Path) -> VstEntry {
    match crate::ffiguard::guarded(|| probe_vst2_inner(path)) {
        Ok(entry) => entry,
        Err(e) => probe_threw(path, VstKind::V2, &e),
    }
}

fn probe_vst2_inner(path: &Path) -> VstEntry {
    use vst2::plugin::Plugin;
    // Never re-instantiate a live/unchanged library (see `cached_entries`).
    if let Some(cached) = cached_entries(path).and_then(|rows| rows.into_iter().next()) {
        return cached;
    }
    let probed = vst2::host::PluginLoader::load(
        path,
        Arc::new(Mutex::new(StubHost {
            time: Arc::new(V2Time::default()),
            reports: Arc::default(),
        })),
    )
        .map(|mut l| l.instance());
    match probed {
        Ok(Ok(inst)) => {
            let info = inst.get_info();
            // NEVER drop the probe instance: PluginInstance::drop dispatches
            // Shutdown — VSTPluginMain(terminate) — into the plugin binary,
            // and toolkits with one-shot process globals (VSTGUI et al.) tear
            // down editor machinery every LATER instance still uses: the next
            // effEditOpen dereferences freed C++ statics and dies (SIGSEGV
            // mid-editor-open). Read the metadata, then leak the instance.
            let (name, instrument) = vst2_identity(path, inst.raw_flags(), &info);
            note_instantiated(
                path,
                VstKind::V2,
                name.clone(),
                info.vendor.clone(),
                instrument,
            );
            std::mem::forget(inst);
            VstEntry {
                path: path.to_path_buf(),
                kind: VstKind::V2,
                name,
                vendor: info.vendor,
                instrument,
                plugin_id: None,
                error: None,
            }
        }
        Ok(Err(err)) | Err(err) => VstEntry {
            path: path.to_path_buf(),
            kind: VstKind::V2,
            name: base_label(path),
            vendor: String::new(),
            instrument: false,
            plugin_id: None,
            error: Some(err.to_string()),
        },
    }
}

// =========================== v37: crash-isolated probes ====================
//
// WHY: dlopening a vendor library can SIGSEGV/abort the whole process
// (measured on this host: OB-Xf.vst3's probe segfaults outright, killing
// the app's Rescan and every plugin row scanned AFTER it — which is how
// "the CLAP plugin doesn't load at all" manifested: ~/.clap is scanned
// last). The probe body therefore runs in a forked child that talks back
// through a pipe and `_exit`s (no destructors, no atexit, no Rust
// teardown — the child may hold half-initialized plugin globals and that
// dies with it). Fork-safety: the child must NOT acquire any lock another
// thread could have held at fork time — `scan_with` holds the loader lock
// across the whole walk (so no parent dlopen runs concurrently), and the
// child only calls lock-free bodies: probe_vst3/probe_vst2 take no lock,
// and CLAP goes through `claphost::probe_unlocked`.

/// Pipe transfer form of a scan row (parent <-> child).
#[derive(serde::Serialize, serde::Deserialize)]
struct ProbeRow {
    kind: u8,
    name: String,
    vendor: String,
    instrument: bool,
    plugin_id: Option<String>,
    error: Option<String>,
}

fn kind_code(k: VstKind) -> u8 {
    match k {
        VstKind::V2 => 0,
        VstKind::V3 => 1,
        VstKind::Clap => 2,
    }
}

fn kind_of(c: u8) -> VstKind {
    match c {
        0 => VstKind::V2,
        1 => VstKind::V3,
        _ => VstKind::Clap,
    }
}

impl ProbeRow {
    fn of(e: &VstEntry) -> Self {
        ProbeRow {
            kind: kind_code(e.kind),
            name: e.name.clone(),
            vendor: e.vendor.clone(),
            instrument: e.instrument,
            plugin_id: e.plugin_id.clone(),
            error: e.error.clone(),
        }
    }
    fn into_entry(self, path: PathBuf) -> VstEntry {
        VstEntry {
            path,
            kind: kind_of(self.kind),
            name: self.name,
            vendor: self.vendor,
            instrument: self.instrument,
            plugin_id: self.plugin_id,
            error: self.error,
        }
    }
}

/// THE probe body — identical in the inline path and the child. NOTHING
/// here may take a process-wide lock (see the module note above).
fn probe_rows(lib: &Path, kind: VstKind) -> Vec<ProbeRow> {
    match kind {
        VstKind::Clap => match crate::claphost::probe_unlocked(lib) {
            Ok(probes) => probes
                .into_iter()
                .map(|pr| ProbeRow {
                    kind: kind_code(VstKind::Clap),
                    name: pr.name,
                    vendor: pr.vendor,
                    instrument: pr.instrument,
                    plugin_id: Some(pr.plugin_id),
                    error: None,
                })
                .collect(),
            Err(err) => vec![ProbeRow {
                kind: kind_code(VstKind::Clap),
                name: base_label(lib),
                vendor: String::new(),
                instrument: false,
                plugin_id: None,
                error: Some(err),
            }],
        },
        VstKind::V3 => probe_vst3(lib).iter().map(ProbeRow::of).collect(),
        VstKind::V2 => vec![ProbeRow::of(&probe_vst2(lib))],
    }
}

/// Per-probe child deadline. A cold Wine bridge legitimately needs tens of
/// seconds; a HUNG probe (deadlock, wineserver wait) must not hang the scan
/// forever. `SLOOPER_PROBE_TIMEOUT_SECS` overrides (tests use short ones).
fn probe_timeout_secs() -> u64 {
    std::env::var("SLOOPER_PROBE_TIMEOUT_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(90)
}

/// True while running INSIDE an isolated probe child (belt-and-braces:
/// nothing in the child re-forks, but plugins sometimes spawn helpers).
static PROBE_CHILD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// W7: hidden re-exec flag of the Windows probe child, matched FIRST ARG
/// only by `main` (`--slooper-probe <kind> <path>`). Kind is `kind_code`.
pub const PROBE_FLAG: &str = "--slooper-probe";

/// W7: CHILD side of the re-exec probe protocol (Windows isolation; the
/// hidden flag is inert on Linux, whose twin keeps fork). Runs THE probe
/// body (`probe_rows`) in a fresh process, prints the `Vec<ProbeRow>`
/// reply as one JSON line on stdout, and lets `main` exit immediately —
/// no atexit runs, no static destructors: the child may hold
/// half-initialized vendor runtime and that dies with it, exactly like
/// the unix fork child's `_exit`. Always "succeeds" (0): the reply (or
/// its absence) is the verdict; a hard crash surfaces to the parent as
/// the exception exit code instead.
pub fn probe_child_main(kind: u8, lib: &Path) -> i32 {
    PROBE_CHILD.store(true, Ordering::Relaxed);
    let rows = std::panic::catch_unwind(|| probe_rows(lib, kind_of(kind))).unwrap_or_default();
    let mut line = serde_json::to_vec(&rows).unwrap_or_default();
    line.push(b'\n');
    {
        use std::io::Write;
        let out = std::io::stdout();
        let mut out = out.lock();
        let _ = out.write_all(&line).and_then(|()| out.flush());
    }
    0
}

fn probe_inline(lib: &Path, kind: VstKind) -> Vec<VstEntry> {
    probe_rows(lib, kind)
        .into_iter()
        .map(|r| r.into_entry(lib.to_path_buf()))
        .collect()
}

/// A file the scan still has to probe, and the result slot it fills.
struct ProbeJob {
    slot: usize,
    lib: PathBuf,
    kind: VstKind,
    wine: bool,
}

/// Waits for one isolated probe and returns its rows. `None` = no child could
/// run it, so the scan thread probes the file itself.
type ProbeWait = Box<dyn FnOnce() -> Option<Vec<VstEntry>> + Send>;

/// v3000: probe up to `limit` files at once, one child process each. Wine
/// bridges run one at a time: they share one wineserver.
///
/// `start` (which forks), the scan cache and in-process probes stay on the
/// calling thread; the helper threads only wait. So no helper can hold the
/// cache lock when a fork copies it.
fn run_probes(
    mut jobs: Vec<ProbeJob>,
    limit: usize,
    start: impl Fn(&Path, VstKind) -> ProbeWait,
    mut done: impl FnMut(usize, Vec<VstEntry>),
) {
    jobs.sort_by_key(|j| !j.wine); // the one-at-a-time lane starts first
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::scope(|s| {
        let (mut running, mut wine_running) = (0usize, false);
        loop {
            while running < limit {
                let Some(i) = jobs.iter().position(|j| !(j.wine && wine_running)) else { break };
                let job = jobs.remove(i);
                let wait = start(&job.lib, job.kind);
                running += 1;
                wine_running |= job.wine;
                let tx = tx.clone();
                s.spawn(move || {
                    let rows = wait();
                    let _ = tx.send((job, rows));
                });
            }
            if running == 0 {
                break;
            }
            let Ok((job, rows)) = rx.recv() else { break };
            running -= 1;
            wine_running &= !job.wine;
            let rows = match rows {
                Some(rows) => {
                    // Mirror what an inline probe registers: a SUCCESSFUL probe
                    // marks the library instantiated (identity cache — never
                    // re-probe it while it is live and unchanged).
                    note_probed(&job.lib, &rows);
                    rows
                }
                None => probe_inline(&job.lib, job.kind),
            };
            done(job.slot, rows);
        }
    });
}

/// Probe one library file/descriptor set in a forked child: forks now, and
/// the returned [`ProbeWait`] collects the reply. Any abnormal
/// child death, timeout, or unparsable reply becomes a single greyed error
/// row — the scan ALWAYS completes.
///
/// W6: this fork protocol is Unix-only (it is the entirety of vsthost's
/// libc dependency); Windows runs the W7 re-exec twin below, which shares
/// this function's exit discipline (lock-free probe body, raw-exiting
/// child, one greyed error row on death/hang/garbage).
#[cfg(unix)]
fn probe_isolated(lib: &Path, kind: VstKind) -> ProbeWait {
    #[cfg(test)]
    v2990_tests::PROBES.set(v2990_tests::PROBES.get() + 1);
    // Escape hatch / unit-test path: historical inline probes.
    if std::env::var("SLOOPER_SCAN_INLINE").is_ok() {
        return Box::new(|| None);
    }
    let mut fds = [0i32; 2];
    // SAFETY: plain pipe(2); fds valid afterwards on success.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Box::new(|| None);
    }
    // SAFETY: fork(2) of a scan-only child; the child only writes to the
    // pipe and _exit()s (no destructors, no host locks taken — see note).
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        unsafe {
            libc::close(fds[0]);
            libc::close(fds[1]);
        }
        return Box::new(|| None);
    }
    if pid == 0 {
        PROBE_CHILD.store(true, Ordering::Relaxed);
        let rows = std::panic::catch_unwind(|| probe_rows(lib, kind)).unwrap_or_default();
        let json = serde_json::to_vec(&rows).unwrap_or_default();
        let mut done = 0usize;
        while done < json.len() {
            // SAFETY: plain write(2) to the pipe fd.
            let w = unsafe {
                libc::write(
                    fds[1],
                    json[done..].as_ptr() as *const libc::c_void,
                    json.len() - done,
                )
            };
            if w <= 0 {
                break;
            }
            done += w as usize;
        }
        unsafe {
            libc::close(fds[0]);
            libc::close(fds[1]);
        }
        // _exit: no atexit handlers, no static destructors — the child may
        // hold half-initialized vendor runtimes and that dies with it.
        unsafe { libc::_exit(0) }
    }
    // Close the write end before the next fork can inherit it: a copy in a
    // sibling child would hold back this child's EOF.
    unsafe { libc::close(fds[1]) };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(probe_timeout_secs());
    let lib = lib.to_path_buf();
    Box::new(move || Some(collect_probe(pid, fds[0], deadline, &lib, kind)))
}

/// Parent half of the fork probe: the reply, then the reaped child.
#[cfg(unix)]
fn collect_probe(
    pid: libc::pid_t,
    fd: i32,
    deadline: std::time::Instant,
    lib: &Path,
    kind: VstKind,
) -> Vec<VstEntry> {
    // ---- parent: read the pipe until EOF with a deadline ----
    let mut buf: Vec<u8> = Vec::new();
    let mut eof = false;
    let mut chunk = [0u8; 8192];
    while !eof {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            break;
        }
        let slice = left.min(std::time::Duration::from_millis(200));
        let pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let r = poll_retry_eintr(&pfd, (slice.as_millis().max(1)) as i32);
        if r < 0 {
            break; // a real poll error (EINTR is retried inside the helper)
        }
        if r == 0 {
            continue;
        }
        // SAFETY: read(2) into a stack buffer.
        let n = unsafe { libc::read(fd, chunk.as_mut_ptr() as *mut libc::c_void, chunk.len()) };
        if n < 0 {
            break;
        }
        if n == 0 {
            eof = true;
        } else {
            buf.extend_from_slice(&chunk[..n as usize]);
        }
    }
    unsafe { libc::close(fd) };
    // Reap the child (kill past the deadline).
    let mut status = 0i32;
    loop {
        // SAFETY: waitpid(2) on our own child.
        let w = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        if w != 0 {
            break;
        }
        if std::time::Instant::now() >= deadline {
            unsafe {
                libc::kill(pid, libc::SIGKILL);
                libc::waitpid(pid, &mut status, 0);
            }
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    if let Ok(rows) = serde_json::from_slice::<Vec<ProbeRow>>(&buf) {
        if !rows.is_empty() {
            return rows
                .into_iter()
                .map(|r| r.into_entry(lib.to_path_buf()))
                .collect();
        }
    }
    // Child died, hung, or produced garbage: greyed row, scan continues.
    let why = if buf.is_empty() {
        format!(
            "crashed or timed out while loading (isolated probe exit {}) — file skipped to keep the scan alive",
            if libc::WIFSIGNALED(status) {
                format!("signal {}", libc::WTERMSIG(status))
            } else {
                format!("code {}", libc::WEXITSTATUS(status))
            }
        )
    } else {
        "probe returned unreadable data".to_string()
    };
    vec![VstEntry {
        path: lib.to_path_buf(),
        kind,
        name: base_label(lib),
        vendor: String::new(),
        instrument: false,
        plugin_id: None,
        error: Some(why),
    }]
}

/// v503: `poll(2)` over one fd that RETRIES on EINTR. The host process loads
/// third-party plugins and Wine bridges that install signal handlers; a
/// signal landing on the scan thread made the parent read loop treat
/// EINTR as fatal, discard the child's rows and report a healthy probe as
/// "crashed or timed out" (repro: v503_poll_retry_eintr_survives_a_signal;
/// the old comment called this race "fine"). Each retry re-polls only one
/// `timeout_ms` slice, and the caller re-checks its deadline every slice.
#[cfg(unix)]
fn poll_retry_eintr(pfd: &libc::pollfd, timeout_ms: i32) -> i32 {
    loop {
        // SAFETY: poll(2) over one fd; timeout in ms (>0, < i32::MAX).
        let r = unsafe { libc::poll(pfd as *const libc::pollfd as *mut libc::pollfd, 1, timeout_ms) };
        if r < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
            continue;
        }
        return r;
    }
}

#[cfg(windows)]
fn probe_isolated(lib: &Path, kind: VstKind) -> ProbeWait {
    #[cfg(test)]
    v2990_tests::PROBES.set(v2990_tests::PROBES.get() + 1);
    // W7: fork(2) has no Windows twin, so the probe re-executes this
    // executable as `slooper --slooper-probe <kind> <path>` (std Command
    // == CreateProcessW underneath). Same exit discipline as the unix
    // fork twin: reply on stdout, greyed row on death/hang/garbage, the
    // scan always completes. `ffiguard` still catches C++ throws INSIDE
    // the child as the softer second layer.
    if std::env::var("SLOOPER_SCAN_INLINE").is_ok() {
        return Box::new(|| None);
    }
    let lib = lib.to_path_buf();
    Box::new(move || match probe_child::spawn_probe(&lib, kind) {
        probe_child::ProbeOutcome::Rows(rows) => {
            Some(rows.into_iter().map(|r| r.into_entry(lib.clone())).collect())
        }
        probe_child::ProbeOutcome::Failed(reason) => Some(vec![VstEntry {
            path: lib.clone(),
            kind,
            name: base_label(&lib),
            vendor: String::new(),
            instrument: false,
            plugin_id: None,
            error: Some(reason),
        }]),
        // The child could not even start (blocked execution policy,
        // missing exe): degrade to an inline probe rather than losing
        // the row — exactly what the unix twin does when pipe/fork fail.
        probe_child::ProbeOutcome::Unspawnable => None,
    })
}

// =================== W7: re-exec probe child (Windows isolation) ==========
//
// The parent half of the `--slooper-probe` protocol. Windows builds run it
// in production (the twin above); every OS compiles it under `cfg(test)`
// so the Linux pins exercise the exact parent machinery today — spawn,
// stdout pipe, deadline kill, exit-code labels, JSON parsing — without
// touching the proven fork path.
//
// Deliberate choices:
// - NO job objects. A child is spawned, awaited, and killed by handle;
//   no kernel object could make a crashing child *less* fatal, and job
//   trees would add kill-on-close semantics the editor probes never had.
// - The child inherits the parent's environment (v45 GL policy included),
//   so a plugin loading GL sees the same software-GL posture as the DAW.
// - CREATE_NO_WINDOW (Windows): a scan may spawn dozens of children; none
//   may flash a console at the user.
#[cfg(any(windows, test))]
mod probe_child {
    use super::{kind_code, ProbeRow, VstKind};

    /// Parent-side verdict of one probe-child run.
    pub enum ProbeOutcome {
        /// The child answered with rows (rows may still carry plugin-level
        /// errors — those are plugin verdicts, not probe deaths).
        Rows(Vec<ProbeRow>),
        /// Died / timed out / garbage reply: one greyed row, scan lives.
        Failed(String),
        /// The child process could not be spawned at all.
        Unspawnable,
    }

    /// Which executable acts as the probe child. `SLOOPER_PROBE_EXE`
    /// overrides (empty = unset, the W2 env rule). Unit tests link into
    /// the harness binary, which cannot re-exec itself (libtest would
    /// reject the hidden flag), so the next preference is the slooper
    /// executable THIS build produced, baked by build.rs; `current_exe()`
    /// (the real app at runtime) is the last resort.
    pub fn probe_child_exe() -> std::path::PathBuf {
        if let Some(p) = std::env::var_os("SLOOPER_PROBE_EXE") {
            if !p.is_empty() {
                return std::path::PathBuf::from(p);
            }
        }
        #[cfg(test)]
        {
            let built = std::path::PathBuf::from(env!("SLOOPER_EXE_PATH"));
            if built.is_file() {
                return built;
            }
        }
        std::env::current_exe().unwrap_or_default()
    }

    /// THE spawn shape, factored out so pins can assert it verbatim:
    /// `--slooper-probe <kind-code> <path>` (path may contain spaces —
    /// Command/CreateProcess quoting is not our concern).
    pub fn probe_child_args(kind: VstKind, lib: &std::path::Path) -> Vec<std::ffi::OsString> {
        vec![
            std::ffi::OsString::from(super::PROBE_FLAG),
            std::ffi::OsString::from(kind_code(kind).to_string()),
            lib.as_os_str().to_os_string(),
        ]
    }

    /// Abnormal-exit label. Windows reports crash exits as NTSTATUS
    /// exception codes (top two severity bits set: 0xC0000005 access
    /// violation, 0xC0000409 stack-buffer-overrun) — the moral equivalent
    /// of the unix wait status a *signal* encodes there. std hands them
    /// back through `ExitStatus::code()` as i32; widen back to the raw
    /// 32-bit value before labeling.
    pub fn probe_status_label(raw: u32) -> String {
        if raw >> 30 != 0 {
            format!("exception 0x{raw:08X}")
        } else {
            format!("code {raw}")
        }
    }

    /// stdout bytes -> rows. None = empty/whitespace reply, unparsable
    /// JSON, or an empty list (a surviving child ALWAYS answers >=1 row —
    /// the `catch_unwind` in `probe_child_main` guarantees it).
    pub fn probe_reply_rows(buf: &[u8]) -> Option<Vec<ProbeRow>> {
        let trimmed = buf.trim_ascii();
        if trimmed.is_empty() {
            return None;
        }
        serde_json::from_slice::<Vec<ProbeRow>>(trimmed)
            .ok()
            .filter(|rows| !rows.is_empty())
    }

    /// Spawn, await with the shared probe deadline, read stdout to EOF.
    /// Mirrors the fork twin's parent loop: deadline applies to BOTH the
    /// read and the reap; past it the child is killed and reaped, so no
    /// zombie ever outlives the probe.
    pub fn spawn_probe(lib: &std::path::Path, kind: VstKind) -> ProbeOutcome {
        let mut cmd = std::process::Command::new(probe_child_exe());
        cmd.args(probe_child_args(kind, lib))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(_) => return ProbeOutcome::Unspawnable,
        };
        // Reader thread: the analogue of the fork twin's poll loop. A
        // dead/hanging child closes (or never fills) the pipe; EOF or
        // handle death releases the read and the parent decides.
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        if let Some(mut pipe) = child.stdout.take() {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = std::io::Read::read_to_end(&mut pipe, &mut buf);
                let _ = tx.send(buf);
            });
        }
        let deadline =
            std::time::Instant::now() + std::time::Duration::from_secs(super::probe_timeout_secs());
        let mut buf: Vec<u8> = Vec::new();
        let mut exited: Option<std::process::ExitStatus> = None;
        let mut eof = false;
        while !eof || exited.is_none() {
            if std::time::Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            if exited.is_none() {
                if let Ok(Some(st)) = child.try_wait() {
                    exited = Some(st);
                    // Give the pipe one bounded drain: the bytes a fast
                    // child wrote are usually still buffered, not lost.
                    if let Ok(b) = rx.recv_timeout(std::time::Duration::from_millis(500)) {
                        buf = b;
                    }
                    break;
                }
            }
            match rx.recv_timeout(std::time::Duration::from_millis(20)) {
                Ok(b) => {
                    buf = b;
                    eof = true;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => eof = true,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        if let Some(rows) = probe_reply_rows(&buf) {
            return ProbeOutcome::Rows(rows);
        }
        let why = if buf.is_empty() {
            let label = match exited {
                // `as u32` IS the W64 exit & 0xFFFFFFFF the protocol calls
                // for: it restores the NTSTATUS a signed i32 carried.
                Some(st) => probe_status_label(st.code().unwrap_or(0) as u32),
                None => "killed at deadline".to_string(),
            };
            format!(
                "crashed or timed out while loading (isolated probe exit {label}) — file skipped to keep the scan alive"
            )
        } else {
            "probe returned unreadable data".to_string()
        };
        ProbeOutcome::Failed(why)
    }
}

// -------------------------------------------------------------- params ---

/// Slider metadata captured at load time (read from the plugin).
#[derive(Clone, Debug)]
pub struct VstParamDesc {
    /// VST3 parameter id, or VST2 parameter index.
    pub id: u32,
    pub name: String,
    /// Normalized (0..=1) default value.
    pub default: f32,
    /// False for VST3 read-only meters — the UI hides them.
    pub writable: bool,
    /// v66: VST3 `kIsProgramChange` parameter — the factory-program combo
    /// OWNS this parameter (its row drives the same cell), so every generic
    /// knob list filters it out. It stays in the mirror/descs so the shadow
    /// editor's own program edits stay index-aligned and the runtime
    /// selection write has a slot to push through the RT ring.
    pub program_change: bool,
    /// v74: display unit as a bridge-kit `SLOOPER_UNIT_*` code (0 = plain
    /// number). Mapped from the plugin's own unit report; the row renderer
    /// (fxgui::param_row) formats the readout through the same formatter
    /// the stock v70 kit uses, so stock and hosted rows read identically.
    pub unit: u32,
    /// v74: raw unit text as the plugin reports it (VST3
    /// `ParameterInfo::unit`). Kept verbatim for the hover tip when the
    /// text maps to no known code — never invented by the host.
    pub unit_text: String,
    /// v74: engineering range the readout maps the normalized cell into
    /// (0.0..=1.0 = identity). Only backends whose ABI guarantees the
    /// linear norm↔plain default fill this — CLAP today; VST3 keeps the
    /// plain range private inside the plugin, so it honestly stays 0..=1.
    pub plain_min: f32,
    /// v74: see `plain_min`.
    pub plain_max: f32,
    /// v74: declared discrete VALUE count (2 = toggle, 3 = three-way …);
    /// 0 = continuous knob. VST3 `stepCount` counts the gaps between the
    /// values, so reported `n` becomes `n + 1` here. Renderers snap the
    /// knob to equally spaced points and pick a picker when labels exist.
    pub steps: u32,
    /// v74: choice labels SAMPLED FROM THE PLUGIN at load (VST3
    /// `format_parameter` at the step centers, CLAP `value_to_text` at
    /// each step). Empty = no sampled labels (continuous knob, or the
    /// plugin refused to format). Never host-invented except the documented
    /// VST3 two-state Off/On fallback.
    pub enum_labels: Vec<String>,
}

/// v74: identity defaults so backend/test literals state only what they
/// actually know (`..Default::default()`).
impl Default for VstParamDesc {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            default: 0.0,
            writable: true,
            program_change: false,
            unit: 0,
            unit_text: String::new(),
            plain_min: 0.0,
            plain_max: 1.0,
            steps: 0,
            enum_labels: Vec::new(),
        }
    }
}

/// v74: map a plugin-reported unit string to the kit's `SLOOPER_UNIT_*`
/// code. Exact-ish text match (case-insensitive, trimmed); anything the
/// kit cannot render stays 0 and rides through as raw `unit_text`.
fn unit_code_from_text(text: &str) -> u32 {
    use crate::fx::{
        SLOOPER_UNIT_BEATS, SLOOPER_UNIT_DB, SLOOPER_UNIT_HZ, SLOOPER_UNIT_MS,
        SLOOPER_UNIT_PERCENT, SLOOPER_UNIT_SAMPLES, SLOOPER_UNIT_SEMITONES,
        SLOOPER_UNIT_SECONDS, SLOOPER_UNIT_TIMES,
    };
    let t = text.trim().to_ascii_lowercase();
    match t.as_str() {
        "%" | "percent" => SLOOPER_UNIT_PERCENT,
        "db" => SLOOPER_UNIT_DB,
        "hz" => SLOOPER_UNIT_HZ,
        "ms" | "millis" | "milliseconds" => SLOOPER_UNIT_MS,
        "s" | "sec" | "secs" | "seconds" => SLOOPER_UNIT_SECONDS,
        "st" | "st." | "semitone" | "semitones" => SLOOPER_UNIT_SEMITONES,
        "x" | "times" | "ratio" => SLOOPER_UNIT_TIMES,
        "beats" => SLOOPER_UNIT_BEATS,
        "samples" | "smp" => SLOOPER_UNIT_SAMPLES,
        _ => 0,
    }
}

/// v74: VST3 `ParameterInfo::stepCount` counts the GAPS between discrete
/// values (crate docs: 0 = continuous, 1 = toggle, n = n+1 values).
/// Saturate at the picker cap so a runaway plugin cannot build a giant
/// combo; above the cap the knob still snaps by `steps` minus sampling.
fn vst3_steps_from_report(step_count: i32) -> u32 {
    if step_count < 1 {
        return 0;
    }
    (step_count as u64 + 1).min(64) as u32
}

/// v74: sample one label per discrete position. `sample(i)` must return
/// the PLUGIN's own text for position `i` (None = refusal/error, which
/// abandons sampling — half a label set is worse than a snapped knob).
/// A failed two-state read falls back to the industry Off/On pair.
pub(crate) fn sample_step_labels(
    steps: u32,
    fallback_on_off: bool,
    mut sample: impl FnMut(usize) -> Option<String>,
) -> Vec<String> {
    if !(2..=64).contains(&steps) {
        return Vec::new();
    }
    let mut labels = Vec::with_capacity(steps as usize);
    for i in 0..steps as usize {
        match sample(i) {
            Some(t) if !t.trim().is_empty() => labels.push(t.trim().to_string()),
            _ => {
                if fallback_on_off && steps == 2 {
                    return vec!["Off".into(), "On".into()];
                }
                return Vec::new();
            }
        }
    }
    labels
}

/// v74: normalized value at the CENTER of discrete position `i` of
/// `steps` — matches the vst3-host crate's `step_index` bucketing
/// (`norm*(n+1)` bucketed), whose bucket i spans [i/n, (i+1)/n).
fn step_center_norm(i: usize, steps: u32) -> f64 {
    if steps <= 1 {
        return 0.0;
    }
    (i as f64 + 0.5) / steps as f64
}

/// v74: the pure VST3 descriptor mapping (label sampling happens at the
/// call site — it is the only plugin round trip). `enum_labels` must come
/// from `sample_step_labels` with the plugin's own `format_parameter`.
fn desc_from_vst3_param(
    p: &vst3_host::parameters::Parameter,
    enum_labels: Vec<String>,
) -> VstParamDesc {
    let steps = vst3_steps_from_report(p.step_count);
    VstParamDesc {
        id: p.id,
        name: p.name.clone(),
        default: p.default as f32,
        writable: !p.is_read_only,
        program_change: p.flags & VST3_K_IS_PROGRAM_CHANGE != 0,
        unit: unit_code_from_text(&p.unit),
        unit_text: p.unit.clone(),
        plain_min: 0.0,
        plain_max: 1.0,
        steps,
        enum_labels,
    }
}

/// VST3 `ParameterInfo::kIsProgramChange` (ivsteditcontroller.h, 1 << 15).
pub(crate) const VST3_K_IS_PROGRAM_CHANGE: u32 = 1 << 15;

/// Normalized program-change value -> program index (the VST3 mapping both
/// this host and the v66 fixture use: `index / (count - 1)`, nearest).
///
/// v119 (t_9ffd5d49): this is the TOTAL inverse mapping — every
/// normalized->index program read in the host routes through here (the
/// open/snapshot probes AND `refresh_program`'s mirror read). `count < 2`
/// has exactly one valid program; a non-finite `v` (a NaN/inf cell a
/// misbehaving plugin pushes through the relay) maps to program 0 so no
/// caller ever feeds an FP-int cast a NaN — the pre-v119 inline f32 math
/// in `refresh_program` could reach `NaN as i32` (saturating to 0 on x64
/// today, unverified-by-construct on other codegen: the UB-cast class
/// this doctrine closes).
fn norm_to_program(v: f64, count: usize) -> i32 {
    if count <= 1 || !v.is_finite() {
        return 0;
    }
    ((v * (count - 1) as f64).round() as i32).clamp(0, count as i32 - 1)
}

/// Shared parameter cell: the UI writes, the audio thread reads (VST2) or
/// the UI additionally pushes through the runner ring (VST3). Values are
/// normalized 0..=1 for both plugin generations — the space both APIs use
/// for `setParameter`.
pub struct VstParams {
    pub(crate) presets: presets::Journal,
    slots: Vec<AtomicU32>,
    /// v2480: the value the user set, for slots a curve has written
    /// ([`Self::drive`]) since. Exports start from it.
    set: Vec<AtomicU32>,
    curved: Vec<AtomicBool>,
    /// v1890: the value the plugin itself last received per slot. A slot that
    /// differs is a host edit still on its way; otherwise the plugin's own
    /// value is the newer one.
    sent: Vec<AtomicU32>,
    generation: AtomicU64,
    /// v2270: what the plugin reports about edits in its own window, and the
    /// finished ones on their way to the undo history.
    reports: Arc<Reports>,
    gestures: Mutex<Vec<Gesture>>,
    gestures_ready: AtomicBool,
    /// Which slots are knobs: not a readout, not the program selector.
    knobs: Vec<bool>,
}

impl VstParams {
    pub fn new(descs: &[VstParamDesc]) -> Arc<Self> {
        Self::reporting(descs, Arc::default())
    }

    /// [`Self::new`] for a plugin whose host callback already fills `reports`.
    pub(crate) fn reporting(descs: &[VstParamDesc], reports: Arc<Reports>) -> Arc<Self> {
        Self::build(descs, |_, d| d.default, reports)
    }

    fn build(descs: &[VstParamDesc], value: impl Fn(usize, &VstParamDesc) -> f32, reports: Arc<Reports>) -> Arc<Self> {
        let cells = || descs.iter().enumerate().map(|(k, d)| AtomicU32::new(value(k, d).to_bits())).collect();
        Arc::new(Self {
            slots: cells(),
            set: cells(),
            curved: descs.iter().map(|_| AtomicBool::new(false)).collect(),
            sent: cells(),
            generation: AtomicU64::new(1),
            reports,
            presets: Default::default(),
            gestures: Mutex::default(),
            gestures_ready: AtomicBool::new(false),
            knobs: descs.iter().map(|d| d.writable && !d.program_change).collect(),
        })
    }

    /// Mirror seeded with explicit live values (clamped to the slots we have
    /// descriptors for). Used when the plugin's *current* state — not its
    /// reported defaults — is the correct baseline; see `open_v3`.
    pub fn with_values(descs: &[VstParamDesc], values: &[f32]) -> Arc<Self> {
        let value = |k: usize, d: &VstParamDesc| values.get(k).copied().unwrap_or(d.default).clamp(0.0, 1.0);
        Self::build(descs, value, Arc::default())
    }

    pub(crate) fn reports(&self) -> &Arc<Reports> {
        &self.reports
    }

    pub(crate) fn is_knob(&self, index: usize) -> bool {
        self.knobs.get(index).copied().unwrap_or(false)
    }

    /// Take over a value the plugin already has: it is not sent back.
    pub(crate) fn adopt(&self, index: usize, value: f32) {
        self.follow(index, value);
        self.mark_sent(index, self.get(index));
    }

    /// The user finished an edit in the plugin's own window.
    pub(crate) fn file_gesture(&self, g: Gesture) {
        for &(k, _, new) in &g.changes {
            if let Some(s) = self.set.get(k) {
                s.store(new.to_bits(), Ordering::Relaxed);
            }
        }
        let mut all = self.gestures.lock().unwrap_or_else(|p| p.into_inner());
        if !all.last_mut().is_some_and(|last| last.join(&g)) {
            all.push(g);
        }
        self.gestures_ready.store(true, Ordering::Release);
    }

    pub(crate) fn has_gestures(&self) -> bool {
        self.gestures_ready.load(Ordering::Acquire)
    }

    /// Finished edits, oldest first. A run of the wheel that may go on is
    /// held back unless `all`.
    pub(crate) fn take_gestures(&self, all: bool) -> Vec<Gesture> {
        if !self.has_gestures() {
            return Vec::new();
        }
        let mut held = self.gestures.lock().unwrap_or_else(|p| p.into_inner());
        let now = std::time::Instant::now();
        let n = if all { held.len() } else { held.iter().take_while(|g| g.settled(now)).count() };
        let out = held.drain(..n).collect();
        self.gestures_ready.store(!held.is_empty(), Ordering::Release);
        out
    }

    /// Every cell, in descriptor order.
    pub fn values(&self) -> Vec<f32> {
        (0..self.len()).map(|k| self.get(k)).collect()
    }

    /// The value of slot `index` if the plugin has not received it yet.
    pub(crate) fn pending(&self, index: usize) -> Option<f32> {
        let sent = f32::from_bits(self.sent.get(index)?.load(Ordering::Relaxed));
        let v = self.get(index);
        ((v - sent).abs() > f32::EPSILON).then_some(v)
    }

    /// The plugin has received `value`. Audio thread, or before it starts.
    pub(crate) fn mark_sent(&self, index: usize, value: f32) {
        if let Some(s) = self.sent.get(index) {
            s.store(value.to_bits(), Ordering::Relaxed);
        }
    }

    pub(crate) fn unsent(&self) -> Vec<Option<f32>> {
        (0..self.len()).map(|k| self.pending(k)).collect()
    }

    /// The plugin's own values `now` under the host edits it has not received
    /// (`unsent`, taken before `now` was read).
    pub(crate) fn merged(&self, unsent: &[Option<f32>], now: &[f32]) -> Vec<f32> {
        let own = now.iter().enumerate().map(|(k, v)| if v.is_finite() { *v } else { self.get(k) });
        own.zip(unsent).map(|(own, edit)| edit.unwrap_or(own)).collect()
    }

    /// UI side: store a normalized value and bump the generation counter.
    pub fn set(&self, index: usize, value: f32) {
        if let (Some(set), Some(curved)) = (self.set.get(index), self.curved.get(index)) {
            set.store(value.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
            curved.store(false, Ordering::Relaxed);
        }
        self.put(index, value);
    }

    /// v2480: a curve's write. What the user set stays beside it.
    pub(crate) fn drive(&self, index: usize, value: f32) {
        if let Some(c) = self.curved.get(index) {
            c.store(true, Ordering::Relaxed);
        }
        self.put(index, value);
    }

    /// v2480: the plugin's window shows `value`. On a slot a curve writes that
    /// can be the curve's own value coming back, so there only a finished user
    /// edit ([`Self::file_gesture`]) changes what the user set.
    pub(crate) fn follow(&self, index: usize, value: f32) {
        self.put(index, value);
        if !self.is_curved(index) {
            self.keep(index);
        }
    }

    fn is_curved(&self, index: usize) -> bool {
        self.curved.get(index).is_some_and(|c| c.load(Ordering::Relaxed))
    }

    /// v2480: the live value is the user's own.
    pub(crate) fn keep(&self, index: usize) {
        if let (Some(set), Some(curved)) = (self.set.get(index), self.curved.get(index)) {
            set.store(self.get(index).to_bits(), Ordering::Relaxed);
            curved.store(false, Ordering::Relaxed);
        }
    }

    /// v2480: a slot no curve is on (`driven` says no) keeps what the last one
    /// left there as the user's value.
    pub(crate) fn keep_params(&self, driven: impl Fn(usize) -> bool) {
        (0..self.len()).filter(|&k| !driven(k)).for_each(|k| self.keep(k));
    }

    /// v2480: put the user's value back wherever a curve wrote.
    pub(crate) fn restore_set(&self, values: &mut [f32]) {
        for (k, v) in values.iter_mut().enumerate().filter(|(k, _)| self.is_curved(*k)) {
            *v = f32::from_bits(self.set[k].load(Ordering::Relaxed));
        }
    }

    fn put(&self, index: usize, value: f32) {
        if let Some(slot) = self.slots.get(index) {
            let v = value.clamp(0.0, 1.0);
            if slot.swap(v.to_bits(), Ordering::Relaxed) != v.to_bits() {
                self.generation.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    pub fn get(&self, index: usize) -> f32 {
        self.slots
            .get(index)
            .map(|s| f32::from_bits(s.load(Ordering::Relaxed)))
            .unwrap_or(0.0)
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Relaxed)
    }
}

// -------------------------------------------------------------- backend ---

// Both backends wrap raw plugin handles (libloading instances, VST3 COM
// pointers), so neither auto-Sends. Ownership of a plugin moves
// create(vst2-gui) -> process(audio) -> teardown(vst2-gui) in a strictly
// happens-before chain: exactly one thread owns the plugin at any moment
// and every destroy/dtor runs on the vst2-gui thread. VST3's IAudioProcessor is
// specified for precisely this pattern (created on the control thread,
// process() called from the audio thread, teardown off the audio thread —
// the realtime runner hands its plugin back on drop rather than destroying
// it in place), and a VST2 host that calls the dispatcher from one thread
// at a time follows the same contract.
struct RtBackend<T>(T);
unsafe impl<T> Send for RtBackend<T> {}

// v401: the VST3 runner grew one thin pointer (the per-note tuned-voice table),
// tipping the V3/V2 size gap from exactly clippy's 200-byte threshold to 208 on
// the windows target. One Backend lives per loaded plugin (never in a hot
// collection), so boxing the runner buys nothing.
#[allow(clippy::large_enum_variant)]
enum Backend {
    V3(RtBackend<vst3_host::realtime::RealtimePluginRunner>),
    V2(RtBackend<vst2::host::PluginInstance>),
}

/// One queued channel-voice message with its position on the input sample
/// stream (the plugin receives it `pos - block_start` samples into the
/// internal block it lands in). v33: sample-exact event delivery.
/// v242 (card t_48ccb303): the SINGLE shared type — `claphost` imports it;
/// its `QueuedMsg` twin (Clone-only, partition paid `.clone()` per kept
/// message on the RT path) is gone.
#[derive(Clone, Copy)]
pub(crate) struct QueuedMidi {
    pub(crate) pos: i64,
    pub(crate) m: [u8; 3],
    fed_order: u16,
}

impl QueuedMidi {
    pub(crate) fn new(m: [u8; 3], pos: i64) -> Self {
        Self { pos, m, fed_order: 0 }
    }

    fn note_on(&self) -> bool {
        self.m[0] & 0xf0 == 0x90 && self.m[2] != 0
    }
}

/// Reserve enough room for the full reset (every MIDI channel/key, three
/// controller rests and two fallback CCs per channel, plus tuned panic).
pub(crate) const MIDI_RESET_CAP: usize = 16 * (128 + 5) + 1;
const _: () = assert!(MIDI_QUEUE_CAP <= u16::MAX as usize);

/// v1650: note and controller state at the *delivery* boundary, per
/// plugin instance, not per track or input queue. Seek discards staged
/// events but leaves this ledger intact: a dropped note-off didn't reach
/// the plugin, and neither did a note-on still waiting for a full block.
#[derive(Default)]
pub(crate) struct MidiRelease {
    pub(crate) armed: bool,
    keys: [u128; 16],
    sustain: u16,
    sostenuto: u16,
    bent: u16,
}

impl MidiRelease {
    pub(crate) fn observe(&mut self, [status, d1, d2]: [u8; 3]) {
        let ch = (status & 15) as usize;
        let bit = 1 << ch;
        let key = 1u128 << (d1 & 127);
        let set = |mask: &mut u16, on| {
            if on { *mask |= bit } else { *mask &= !bit }
        };
        match status & 0xf0 {
            0x90 if d2 != 0 => self.keys[ch] |= key,
            0x80 | 0x90 => self.keys[ch] &= !key,
            0xb0 if d1 == 64 => set(&mut self.sustain, d2 >= 64),
            0xb0 if d1 == 66 => set(&mut self.sostenuto, d2 >= 64),
            0xe0 => set(&mut self.bent, (d1, d2) != (0, 64)),
            // Do not forget held keys on CC120/123 — some synths ignore them.
            _ => {}
        }
    }

    /// Prefix the actual plugin block, after its complete due set is known.
    /// Rest events are already in plugin wire units, not BendMirror inputs.
    /// Reset precedes new events even when they share the same sample.
    pub(crate) fn prepend(&mut self, due: &mut Vec<QueuedMidi>, start: i64, tuned: bool) {
        if !std::mem::take(&mut self.armed) {
            return;
        }
        let tail = due.len();
        let fallback = !due.iter().any(QueuedMidi::note_on);
        let mut push = |m| due.push(QueuedMidi::new(m, start));
        if tuned {
            push([crate::audio::TUNE_PANIC, 0, 0]);
        }
        for ch in 0..16u8 {
            let mut keys = self.keys[ch as usize];
            while keys != 0 {
                push([0x80 | ch, keys.trailing_zeros() as u8, 0]);
                keys &= keys - 1;
            }
            let bit = 1 << ch;
            if self.sustain & bit != 0 { push([0xb0 | ch, 64, 0]); }
            if self.sostenuto & bit != 0 { push([0xb0 | ch, 66, 0]); }
            if self.bent & bit != 0 { push([0xe0 | ch, 0, 64]); }
            if fallback {
                push([0xb0 | ch, 123, 0]);
                push([0xb0 | ch, 120, 0]);
            }
        }
        due.rotate_left(tail);
    }
}

/// Soft cap of the pending-MIDI queue. Sized far above the worst case the
/// RT path can stage in one cycle (JACK full-rate merged MIDI is ~10 msgs
/// per 512-sample block; this is ~800 blocks' worth) — reaching it means
/// the plugin stopped consuming, and the overflow is COUNTED, never silent.
pub(crate) const MIDI_QUEUE_CAP: usize = 8192;
/// Maximum due MIDI including the transport-reset prefix. Allocated at open.
const MIDI_DELIVER_CAP: usize = MIDI_QUEUE_CAP + MIDI_RESET_CAP;

/// v227 (card t_4a538e7e): how many consecutive blocks `deliver_midi` may
/// defer a due run while the VST3 command-ring producer end is contended
/// before the run is COUNTED into `midi_drops`. The run is deferred for up
/// to this many blocks: at `VST_BLOCK` 512 and 48 kHz one block is 10.7 ms,
/// so the budget is ~43 ms — far more than the µs-long ring pushes the UI
/// holds for (worst case one preemption timeslice), yet bounded, so a
/// poisoned or retired control can never pin stale events onto the RT
/// queue (pins: v227_retry_budget_counts_drops / _resets_after_success).
pub(crate) const MIDI_RETRY_MAX: u32 = 4;

// ------------------------------------------------------------ rt state ---

/// VST2 takes a pointer per pin, even for unconnected outputs. Allocate
/// independent blocks and the pointer tables together, never in process().
struct V2Buffers {
    host: vst2::host::HostBuffer<f32>,
    inputs: Vec<[f32; VST_BLOCK]>,
    outputs: Vec<[f32; VST_BLOCK]>,
}

impl V2Buffers {
    fn new(inputs: i32, outputs: i32) -> Result<Self, String> {
        // Bound untrusted AEffect counts as in the VST3 host, but never
        // truncate: processReplacing would still write the advertised pins.
        const MAX_PINS: i32 = 256;
        if !(0..=MAX_PINS).contains(&inputs) || !(0..=MAX_PINS).contains(&outputs) {
            return Err(format!("invalid VST2 channel counts: {inputs} in, {outputs} out"));
        }
        // Keep a valid input pair for legacy synths even when they report
        // zero inputs. A MIDI-only plugin still gets a silent output block.
        let inputs = inputs.max(2) as usize;
        let outputs = outputs.max(1) as usize;
        Ok(Self {
            host: vst2::host::HostBuffer::new(inputs, outputs),
            inputs: vec![[0.0; VST_BLOCK]; inputs],
            outputs: vec![[0.0; VST_BLOCK]; outputs],
        })
    }

    fn process(
        &mut self,
        input: &[f32],
        output: &mut [f32],
        render: impl FnOnce(&mut vst2::buffer::AudioBuffer<'_, f32>),
    ) {
        // VST2 has no standard side-chain bus: leave auxiliary inputs silent.
        for ch in self.inputs.iter_mut().take(2) {
            ch.copy_from_slice(input);
        }
        self.outputs.fill([0.0; VST_BLOCK]);
        render(&mut self.host.bind(&self.inputs, &mut self.outputs));
        match self.outputs.as_slice() {
            [left, right, ..] => {
                for i in 0..VST_BLOCK {
                    output[i] = (left[i] + right[i]) * 0.5;
                }
            }
            [mono] => output.copy_from_slice(mono),
            [] => output.fill(0.0),
        }
    }
}

/// A generated note as the engine stages it: `(offset, kind, ch, key, vel)`.
pub type NoteEv = (usize, u8, u8, u8, u8);

/// Generated notes waiting for the audio they belong to. Allocated at open.
const NOTE_OUT_CAP: usize = 4096;

/// v1670: notes a VST3 plugin emitted, at absolute plugin sample positions.
/// A backend block shorter than `VST_BLOCK` returns the plugin's audio late;
/// the notes wait here so they keep the same delay instead of jittering.
struct NotesOut {
    rx: Option<vst3_host::plugin::OutputEventConsumer>,
    queue: Vec<QueuedMidi>,
    lost: bool,
}

impl NotesOut {
    fn new(rx: Option<vst3_host::plugin::OutputEventConsumer>) -> Self {
        let cap = if rx.is_some() { NOTE_OUT_CAP } else { 0 };
        Self { rx, queue: Vec::with_capacity(cap), lost: false }
    }

    /// Collect what the plugin block that began at `start` emitted.
    fn collect(&mut self, start: i64) {
        use vst3_host::midi::PluginEventData::{NoteOff, NoteOn};
        while let Some(e) = self.rx.as_ref().and_then(|rx| rx.pop()) {
            let (on, ch, key, vel) = match e.data {
                NoteOn { channel, pitch, velocity, .. } => (velocity > 0.0, channel, pitch, velocity),
                NoteOff { channel, pitch, .. } => (false, channel, pitch, 0.0),
                _ => continue,
            };
            if !(0..16).contains(&ch) || !(0..128).contains(&key) {
                continue;
            }
            let (ch, key) = (ch as u8, key as u8);
            let mut pos = start + e.sample_offset.clamp(0, VST_BLOCK as i32 - 1) as i64;
            // Staging puts offs before ons at one sample: an off that ends a
            // zero-length note must land after its on, or the note hangs.
            let same = |q: &&QueuedMidi| q.pos >= pos;
            if !on && self.queue.iter().rev().take_while(same).any(|q| q.m[..2] == [0x90 | ch, key]) {
                pos += 1;
            }
            if self.queue.len() == NOTE_OUT_CAP {
                self.clear();
            }
            let m = if on {
                [0x90 | ch, key, (vel * 127.0).round().clamp(1.0, 127.0) as u8]
            } else {
                [0x80 | ch, key, 0]
            };
            self.queue.push(QueuedMidi::new(m, pos));
        }
    }

    /// Forget everything queued; the next take reports the loss.
    fn clear(&mut self) {
        while self.rx.as_ref().and_then(|rx| rx.pop()).is_some() {}
        self.queue.clear();
        self.lost = true;
    }

    /// Before a new call: notes of the previous one that nobody took.
    fn drop_untaken(&mut self, shown: i64) {
        let had = self.queue.len();
        self.queue.retain(|q| q.pos >= shown);
        self.lost |= self.queue.len() != had;
    }

    /// `shown` = plugin samples returned to the engine so far, the last
    /// `block_n` of them by the current call.
    fn take(&mut self, shown: i64, block_n: usize, out: &mut Vec<NoteEv>) -> bool {
        let first = shown - block_n as i64;
        self.queue.retain(|q| {
            if q.pos >= shown || out.len() == out.capacity() {
                return true;
            }
            let kind = if q.note_on() { 3 } else { 0 };
            out.push(((q.pos - first).max(0) as usize, kind, q.m[0] & 15, q.m[1], q.m[2]));
            false
        });
        out.sort_unstable();
        std::mem::take(&mut self.lost)
    }
}

impl RtState {
    /// Plugin samples handed to the engine since the last flush.
    fn shown(&self) -> i64 {
        self.abs_processed - self.out_ring.len() as i64
    }
}

/// Mutable audio-thread state of a stage entry. Touched exclusively by
/// `process`/`flush` on the audio thread; wrapped in `UnsafeCell` so the
/// entry can live in an `Arc` shared with the engine table.
struct RtState {
    backend: Backend,
    v2_bufs: Option<V2Buffers>,
    /// VST2-only: parameter object (`Sync`; called from the audio thread
    /// while polling — the VST2 `setParameter` contract).
    params_obj: Option<Arc<dyn vst2::plugin::PluginParameters>>,
    /// VST3-only: fixed-size runner buffers.
    v3_bufs: Option<vst3_host::audio::AudioBuffers>,
    /// v261 (card t_4f016777): count of extra VST3 INPUT channels that
    /// belong to a detected+activated SideChain bus (0 = no SC bus:
    /// every input channel keeps the historic all-channels=mono law).
    sc_channels: usize,
    seen_gen: u64,
    // staging (all exactly VST_BLOCK frames, allocated at load)
    stage_l: Vec<f32>,
    stage_ol: Vec<f32>,
    /// v261: this internal block's side-chain window (mono, duplicated
    /// onto every SC-bus channel at fill time).
    stage_sc: Vec<f32>,
    in_ring: FxRing,
    out_ring: FxRing,
    /// Dry echo filling the startup window until the plugin (plus any
    /// latency it adds) produces its first samples.
    echo: FxRing,
    /// Channel voice messages fed for instrument use (audio-thread
    /// contract, like `process`). v33: each carries the ABSOLUTE input
    /// sample index it belongs to — delivery hands the plugin a true
    /// `delta_frames` instead of dumping the whole block's events at
    /// sample 0, which is what turned fast retriggers into mush.
    pending_midi: Vec<QueuedMidi>,
    /// Scratch: this internal block's due events, sorted by position.
    deliver: Vec<QueuedMidi>,
    release: MidiRelease,
    /// v227: consecutive control-lock contentions that deferred the due
    /// run (see `deliver_contention`). RT thread only.
    midi_retries: u32,
    /// Input samples fed / plugin-rendered since load (the MIDI clock).
    abs_fed: i64,
    abs_processed: i64,
    /// v520: engine transport pushed for the current call (None until the
    /// engine first pushes one — then plugins see no time info, as before).
    tp: Option<HostTransport>,
    /// v520: VST2 `getTime` cell shared with the loader's StubHost.
    v2_time: Option<Arc<V2Time>>,
    /// v520: what the VST3 runner has already been told.
    v3_sent: V3Sent,
    /// Messages discarded because the queue was full (never silent again:
    /// surfaced through `RtStageEntry::midi_drops`).
    midi_drops: Arc<AtomicU64>,
    /// VST2-only: fixed raw event slots and flexible-array pointer batch.
    /// The slots never move once opened; the first two pointer slots hold
    /// the `api::Events` header.
    ev_pool: Vec<vst2::api::Event>,
    ev_batch: Vec<*mut vst2::api::Event>,
    /// v103+v242 (card t_48ccb303): the bend-currency law state — the single
    /// home [`BendMirror`] (control writes the shared range via
    /// set_bend_range; the RT adopts per block — see BendMirror::seen).
    bend: BendMirror,
    errors: u32,
    /// v1670: notes the plugin generated.
    notes: NotesOut,
}

// --------------------------------------------------------- stage entry ---

/// One live plugin shared between the UI (parameters, metadata) and the
/// audio thread (processing).
pub struct RtStageEntry {
    /// Taken by `Drop`, which hands it to the vst2-gui thread.
    core: std::mem::ManuallyDrop<Box<EntryCore>>,
}

impl std::ops::Deref for RtStageEntry {
    type Target = EntryCore;
    fn deref(&self) -> &EntryCore {
        &self.core
    }
}

impl Drop for RtStageEntry {
    /// Runs wherever the last reference dies, the audio thread included, so
    /// it must not block, allocate or call the plugin (v1580).
    fn drop(&mut self) {
        // SAFETY: `core` is never touched again.
        let core = unsafe { std::mem::ManuallyDrop::take(&mut self.core) };
        TEARDOWN.retire(core);
    }
}

/// Everything a [`RtStageEntry`] owns. Field order is load-bearing for drops:
/// `state` (whose VST3 runner hands the plugin to the control end) must
/// drop before `control`.
pub struct EntryCore {
    /// VST3 only: the sounding instance's editor handle, taken before the
    /// runner took the plugin and lent to the GUI thread while a window is
    /// open. MUST stay the first field: dropping `control` tears the plugin
    /// down, so these COM references go first.
    live_editor: Mutex<Option<vst3_host::LiveEditor>>,
    // Independent references to the SAME component, even while the window
    // has borrowed live_editor. Only touched by the vst2-gui thread.
    preset_ctl: Option<vst3_host::LiveEditor>,
    /// True while that window holds the handle (read by the RT thread).
    editor_open: AtomicBool,
    /// Self-reference for the editor window, which keeps its instance alive.
    me: std::sync::Weak<RtStageEntry>,
    state: UnsafeCell<RtState>,
    /// VST3-only: UI-thread producer end of the runner's command ring.
    /// Audio-thread callers take it with `try_lock` ONLY (v227):
    /// `poll_params`, `set_param_rt`, `deliver_midi` — losing the race
    /// defers the write, it never blocks the RT thread.
    control: Mutex<Option<vst3_host::realtime::RtControl>>,
    params: Arc<VstParams>,
    descs: Vec<VstParamDesc>,
    /// v60: factory program names snapshotted at open. VST2 via the
    /// dispatcher; VST3 via `IUnitInfo` program lists + the
    /// `kIsProgramChange` parameter (v66). CLAP factory presets
    /// (`clap.presets` factory) remain unhosted — it reports empty and the
    /// UI hides the row (docs/WINDOWS-PORT.md rule: additive gaps, never
    /// half-wired chrome).
    programs: Vec<String>,
    /// v60: last known current program (-1 = never reported / unsupported).
    program: std::sync::atomic::AtomicI32,
    /// v66: desc index of the wired VST3 program-change parameter (see
    /// `RtParts::program_param`). select_program writes this mirror slot
    /// (poll_params relays it to the processor on the next RT block);
    /// refresh_program reads it back, which is also how the VST3 shadow
    /// editor's own program edits (relayed into the mirror) reach the
    /// combo. None for VST2 (dispatcher path) and unwired formats.
    program_param: Option<usize>,
    name: String,
    /// Where this plugin was loaded from (re-opens offline render copies).
    spec: (PathBuf, VstKind),
    /// See [`StageEntry::plugin_id`]; set only for a multi-plugin VST3 bundle.
    plugin_id: Option<String>,
    /// Whether the plugin advertises a custom editor window (VST2
    /// `effFlagsHasEditor`, VST3 `IComponent` view). Drives the "GUI"
    /// button; the slider panel remains the fallback for GUI-less plugins.
    has_editor: bool,
    /// v435: the open activated a SideChain input bus (`RtParts::sc_channels > 0`).
    sc_bus: bool,
    /// VST2 only: raw `AEffect` dispatcher for editor hosting (see
    /// `src/vstedit/`). VST3 editors use [`Self::open_vst3_editor`].
    vst2: Option<Vst2Handle>,

    /// v20: the VST3 state chunk this instance was (re)opened from, or the
    /// one its editor window last harvested (`set_chunk`).
    editor_state: Mutex<Option<Vec<u8>>>,
    /// v33: messages dropped because the pending queue or the VST3 command
    /// ring was full. Nonzero means the HOST lost notes; compare against
    /// `RtState.midi_drops` being identical (same Arc).
    midi_drops: Arc<AtomicU64>,
    /// v42: set once a C++ exception thrown by this plugin (dead wine
    /// bridge, dying toolkit) is caught by the FFI firewall. The entry is
    /// then PARKED: `process` becomes a dry passthrough, MIDI is dropped,
    /// and nothing calls into that library again. Never cleared — the user
    /// removes/reloads the plugin to get sound back.
    dead: AtomicBool,
    /// v103 (card t_62c5a14e): per-track pitch-bend range shared with the
    /// RT state (control thread writes via set_bend_range; the RT adopts
    /// it per block — see BendMirror::seen).
    bend_range: Arc<AtomicU8>,
    /// v297 (card t_3ae5cef9): the plugin's OWN pitch-bend-range control,
    /// calibrated at open (None = the plugin has none / it could not be
    /// confidently identified — the RPN0-only path). When present,
    /// `set_bend_range` DRIVES this cell to the track range so a plugin
    /// that ignores RPN0 (Ultra) still scales its wheel by the range every
    /// curve is encoded against. Control-plane data only; the RT thread
    /// never reads it.
    bend_cell: Option<BendRangeCell>,
    /// v401 (card t_8497ae2e): the plugin advertises VST3 `kTuningTypeID`
    /// note expression (detected once at open) — see [`StageEntry::note_tuning`].
    note_tuning: bool,
    /// v1670: VST3 with a note output bus — see [`StageEntry::emits_notes`].
    emits_notes: bool,
    /// v710: reported processing latency (samples) — read once at open.
    latency: u32,
    /// v1580: link of the [`Teardown`] list, unused while the plugin is live.
    retired_next: AtomicPtr<EntryCore>,
}

/// v1580 (card t_1627cb0a): plugins nobody references any more, waiting for
/// the vst2-gui thread to destroy them. A plugin's destructor can be slow and
/// is bound to the thread that created it, while the last reference may die
/// on the UI, audio or render thread. The list is intrusive, so retiring is
/// one pointer swap.
pub(crate) struct Teardown {
    head: AtomicPtr<EntryCore>,
    quitting: AtomicBool,
    /// Held while plugin destructors run.
    busy: Mutex<()>,
}

pub(crate) static TEARDOWN: Teardown = Teardown {
    head: AtomicPtr::new(std::ptr::null_mut()),
    quitting: AtomicBool::new(false),
    busy: Mutex::new(()),
};

impl Teardown {
    fn retire(&self, core: Box<EntryCore>) {
        // A parked plugin threw once; its library is never called again.
        if core.dead.load(Ordering::Relaxed) {
            std::mem::forget(core);
            return;
        }
        if self.quitting.load(Ordering::SeqCst) {
            // As before v1580: VST2 closes right here, a VST3 stays loaded
            // (main.rs hushes the trap some of them raise at exit).
            if core.spec.1 == VstKind::V2 {
                destroy_plugin(core);
            } else {
                std::mem::forget(core);
            }
            return;
        }
        let node = Box::into_raw(core);
        let mut head = self.head.load(Ordering::Relaxed);
        loop {
            // SAFETY: `node` is ours until the exchange publishes it.
            unsafe { (*node).retired_next.store(head, Ordering::Relaxed) };
            match self.head.compare_exchange_weak(head, node, Ordering::Release, Ordering::Relaxed) {
                Ok(_) => return,
                Err(now) => head = now,
            }
        }
    }

    /// Destroy everything retired so far. vst2-gui thread only, with the
    /// loader lock free.
    fn reap(&self) {
        if self.head.load(Ordering::Relaxed).is_null() {
            return;
        }
        let mut node = self.head.swap(std::ptr::null_mut(), Ordering::Acquire);
        while !node.is_null() {
            // Per plugin, so an open waits for one destructor at most.
            let _loader = vst_loader_lock();
            let _busy = self.busy.lock().unwrap_or_else(|e| e.into_inner());
            if self.quitting.load(Ordering::SeqCst) {
                return; // the rest stays loaded, like every plugin at exit
            }
            // SAFETY: the swap made this thread the list's only owner.
            let core = unsafe { Box::from_raw(node) };
            node = core.retired_next.load(Ordering::Relaxed);
            destroy_plugin(core);
        }
    }

    /// The app is exiting: start no more destructors on the vst2-gui thread
    /// (they would race the process's own exit) and let a running one finish,
    /// within the bound the audio backend's shutdown also uses.
    pub(crate) fn quit(&self) {
        self.quitting.store(true, Ordering::SeqCst);
        let t0 = std::time::Instant::now();
        while matches!(self.busy.try_lock(), Err(std::sync::TryLockError::WouldBlock))
            && t0.elapsed() < std::time::Duration::from_secs(2)
        {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// Did `quit` run? Also takes it back: a test process plays on.
    #[cfg(test)]
    pub(crate) fn undo_quit(&self) -> bool {
        self.quitting.swap(false, Ordering::SeqCst)
    }
}

/// v42: a plugin destructor can throw (a dying bridge); it must not take the
/// app down.
fn destroy_plugin(core: Box<EntryCore>) {
    if let Err(err) = crate::ffiguard::guarded(move || drop(core)) {
        eprintln!("[slooper] plugin destructor threw (ignored): {err}");
    }
}

/// Raw editor-dispatch handle for a loaded VST2 plugin: just the
/// `AEffect` address, so it can cross into the editor GUI thread.
/// Callers must close any editor before the plugin instance is dropped.
#[derive(Clone, Copy)]
pub struct Vst2Handle(*mut vst2::api::AEffect);
unsafe impl Send for Vst2Handle {}
unsafe impl Sync for Vst2Handle {}

impl Vst2Handle {
    fn from_instance(inst: &vst2::host::PluginInstance) -> Self {
        Self(inst.raw_effect())
    }
    /// v36: the `AEffect` address as a key for the vendored crate's
    /// `audioMasterSizeWindow` side channel (`take_size_request`).
    pub fn as_usize(&self) -> usize {
        self.0 as usize
    }
    /// v60: rebuild a handle from [`Self::as_usize`] so a program select
    /// can carry the address into an `on_gui_thread` job.
    pub(crate) fn from_addr(addr: usize) -> Self {
        Self(addr as *mut vst2::api::AEffect)
    }
    /// Raw `AEffect::dispatcher` call with a VST2 opcode number.
    ///
    /// v60 ABI FOLD: the vendored crate declares the return as `isize`,
    /// but a real VST2 plugin (the C ABI) returns a C `long` — 32-bit on
    /// Windows. x86-64 zero-extends the 32-bit write, so a plugin's `-1`
    /// ("refused", e.g. effSetProgram out-of-range) arrives as
    /// 4294967295 = TRUE on Windows (found by the v60 pins on the real
    /// runner: -1 asserted, huge positive observed). Every C plugin is
    /// on the honor system of the 32-bit VST2 return; fold back to the
    /// signed 32-bit domain. Linux: `long == isize`, fold is a no-op.
    pub fn dispatch(
        &self,
        opcode: i32,
        index: i32,
        value: isize,
        ptr: *mut std::ffi::c_void,
        opt: f32,
    ) -> isize {
        let r = unsafe {
            let ae = self.0;
            ((*ae).dispatcher)(ae, opcode, index, value, ptr, opt)
        };
        if cfg!(windows) {
            r as u32 as i32 as isize
        } else {
            r
        }
    }
    /// Declared programs. `RtStageEntry::programs` can be empty all the same:
    /// Delay Lama has programs but never names them.
    fn program_count(&self) -> usize {
        unsafe { (*self.0).numPrograms }.clamp(0, 1024) as usize
    }
    /// v1890: the plugin's whole state (`effGetChunk`, bank: what other hosts
    /// save). `None` = it has no chunks. The memory belongs to the plugin.
    fn chunk(&self) -> Option<Vec<u8>> {
        if unsafe { (*self.0).flags } & vst2::api::PluginFlags::PROGRAM_CHUNKS.bits() == 0 {
            return None;
        }
        let mut data: *mut std::ffi::c_void = std::ptr::null_mut();
        let n = self.dispatch(23, 0, 0, &mut data as *mut _ as *mut std::ffi::c_void, 0.0);
        if n <= 0 || data.is_null() {
            return None;
        }
        Some(unsafe { std::slice::from_raw_parts(data as *const u8, n as usize) }.to_vec())
    }
    /// v22: current parameter value straight through `AEffect::getParameter`
    /// (the vendor crate's own read path; `dispatch` would launder the
    /// float return through `isize`). Used by the editor's live readback so
    /// plugin-GUI edits reach the host's cell mirror.
    pub fn get_param(&self, index: i32) -> f32 {
        unsafe { ((*self.0).getParameter)(self.0, index) }
    }
    /// v2270: for a host write no audio block is going to deliver.
    pub(crate) fn set_param(&self, index: i32, value: f32) {
        unsafe { ((*self.0).setParameter)(self.0, index, value) }
    }
}

unsafe impl Send for RtStageEntry {}
unsafe impl Sync for RtStageEntry {}

/// What [`open`] hands back: the shared entry plus the UI-facing metadata
/// (also reachable through the entry).
pub struct VstLoad {
    pub entry: Arc<dyn StageEntry>,
}

/// v23: a full patch harvested from a closed VST3 shadow editor — the
/// component state chunk PLUS the shadow's own (parameter id, normalized
/// value) list. The chunk alone is NOT enough to restore sound: the VST3
/// spec keeps normalized parameter values out of the state streams, so
/// vendors differ — the v23 full-host sweep found 15+ plugins whose chunk
/// silently omits them, and a chunk-only rebuild therefore REVERTED every
/// knob the user had just moved (the reported Ultramaster KR-106
/// "closing the window loses all changes"). Rebuilding applies the chunk
/// first, then this list, so both chunk carriers and chunk omitters land
/// on exactly what the plugin window showed.
#[derive(Clone, Debug, Default)]
pub struct VstPatch {
    pub chunk: Vec<u8>,
    pub params: Vec<(u32, f32)>,
    /// v62: selected VST2 factory program (None / negative = leave the
    /// plugin's own program alone). Loaded before the chunk.
    pub program: Option<i32>,
}

/// Process-wide plugin instantiation lock. dlopen-ing plugin code and
/// running a plugin's factory/editor bootstrap touch PROCESS-GLOBAL state
/// inside the plugin binary (toolkit singletons, lazy statics). A per-frame
/// VST scan instantiating plugins on the UI thread raced an editor thread's
/// effEditOpen on those statics and produced calls through garbage pointers
/// (SIGSEGV inside Dragonfly's editor open). Every entry point that creates
/// plugin instances or opens/closes plugin editors serializes on this lock.
static VST_LOADER: Mutex<()> = Mutex::new(());

/// Take the loader lock (poison-tolerant: a failed `open` must not
/// permanently deadlock plugin loading).
pub fn vst_loader_lock() -> std::sync::MutexGuard<'static, ()> {
    VST_LOADER.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------- loaded libs
//
// v17 (the Vitalium crash): plugin binaries carry one-shot PROCESS-GLOBAL
// state (JUCE singletons, DPF connection points). Two host habits made that
// state fatal:
//   * `probe_vst3` DROPPED its probe instance on every scan —
//     `deleteInstance`/terminate while other instances of the same library
//     were live ("asked to delete component while audio processor still
//     active") and tore down singletons the live instance still used;
//   * `scan()` re-instantiated libraries that were ALREADY live (the bound
//     synth), hitting `juce_Singleton` on the second creation (one Rescan
//     with Vitalium bound printed ~57 000 JUCE assertion failures before
//     the first use-after-free).
// Fix: every successful instantiation records the file's identity here, and
// a scan that finds an unchanged, already-instantiated file REUSES the
// cached metadata instead of touching the library again. Probes never drop
// what they create (the VST2 rule, extended to VST3).

/// One already-instantiated library file.
struct CachedLib {
    mtime: std::time::SystemTime,
    len: u64,
    /// One row per plugin in the file (VST3 suites hold many).
    entries: Vec<VstEntry>,
}

fn lib_cache() -> &'static Mutex<std::collections::BTreeMap<PathBuf, CachedLib>> {
    static CACHE: std::sync::OnceLock<Mutex<std::collections::BTreeMap<PathBuf, CachedLib>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Instantiations performed by this process (pin v17: a re-scan of a
/// live/unchanged library must NOT add one).
static INSTANTIATIONS: AtomicU64 = AtomicU64::new(0);

/// Instantiations performed so far — observability + test hook.
#[cfg(test)] // the v17 scan-cache pin reads it (v345: was pub; v595: test-only)
fn instantiation_count() -> u64 {
    INSTANTIATIONS.load(Ordering::Relaxed)
}

/// The real library file behind a scan target: a `.so` for itself, and for
/// a bundle directory (`.vst3` or `Foo.vst`) the plugin `.so` inside it —
/// a replaced plugin build rewrites THAT file, and only its identity tells
/// us the cached entry went stale.
fn lib_file_of(path: &Path) -> PathBuf {
    if path.is_file() {
        return path.to_path_buf();
    }
    let mut best: Option<(PathBuf, u64)> = None;
    let c = path.join("Contents");
    if c.is_dir() {
        for arch in std::fs::read_dir(&c).into_iter().flatten().flatten() {
            let p = arch.path();
            let cands: Vec<PathBuf> = if p.is_dir() {
                std::fs::read_dir(&p)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.path())
                    .filter(|f| f.extension().map(|x| x == "so").unwrap_or(false))
                    .collect()
            } else if p.extension().map(|x| x == "so").unwrap_or(false) {
                vec![p]
            } else {
                vec![]
            };
            for f in cands {
                let len = std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0);
                if best.as_ref().map(|(_, l)| len > *l).unwrap_or(true) {
                    best = Some((f, len));
                }
            }
        }
    }
    best.map(|(f, _)| f).unwrap_or_else(|| path.to_path_buf())
}

/// File identity: a replaced build must be probed again.
fn file_sig(path: &Path) -> Option<(std::time::SystemTime, u64)> {
    let md = std::fs::metadata(lib_file_of(path)).ok()?;
    Some((
        md.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH),
        md.len(),
    ))
}

/// Record a SUCCESSFUL instantiation (both opens, both probes). Failed
/// loads are NOT recorded: a broken file is probed again at the next Rescan.
fn note_instantiated(path: &Path, kind: VstKind, name: String, vendor: String, instrument: bool) {
    INSTANTIATIONS.fetch_add(1, Ordering::Relaxed);
    cache_entries(
        path,
        vec![VstEntry {
            path: path.to_path_buf(),
            kind,
            name,
            vendor,
            instrument,
            plugin_id: None,
            error: None,
        }],
    );
}

/// Remember the rows of a file this process has loaded.
fn cache_entries(path: &Path, entries: Vec<VstEntry>) {
    let Some((mtime, len)) = file_sig(path) else {
        return;
    };
    if let Ok(mut c) = lib_cache().lock() {
        c.insert(path.to_path_buf(), CachedLib { mtime, len, entries });
    }
}

/// Parent side of an isolated probe: remember what the child reported. CLAP
/// is not cached (its probe never instantiates and re-reads cheaply).
fn note_probed(lib: &Path, entries: &[VstEntry]) {
    match entries {
        [e] if e.error.is_none() && e.kind != VstKind::Clap => {
            note_instantiated(lib, e.kind, e.name.clone(), e.vendor.clone(), e.instrument);
        }
        [e, _, ..] if e.kind == VstKind::V3 => cache_entries(lib, entries.to_vec()),
        _ => {}
    }
}

/// The rows of a file already instantiated in this process, unchanged
/// since. `scan()` reuses them instead of instantiating the library again.
fn cached_entries(path: &Path) -> Option<Vec<VstEntry>> {
    let (mtime, len) = file_sig(path)?;
    let c = lib_cache().lock().ok()?;
    let hit = c.get(path).filter(|c| c.mtime == mtime && c.len == len)?;
    Some(hit.entries.clone())
}

// ---------------------------------------------------------------- GUI thread
//
// ONE thread owns every plugin *control-plane* call: instantiation,
// editor open/idle/close, and editor teardown. Why this exists: plugin
// GUI toolkits bind their global event loop to the thread that first
// touches the plugin (JUCE's `MessageManager`, FLTK). When instantiating
// ran on the UI thread but `effEditOpen` ran on a per-editor thread,
// JUCE deferred every editor operation onto the (idle) load thread
// forever: the child window appeared created-and-sized but never mapped,
// and no VST2 GUI ever showed (the v10.2 "plugin GUIs don't work"
// report — verified on this machine for wolf-shaper and Dragonfly:
// the identical open becomes painted-at-first-idle when load
// and editOpen share a thread). Serializing instantiation AND all editor
// dispatch on this thread makes every toolkit's affinity assumption
// true by construction.
//
// CADENCE (v16 responsiveness pass): the loop's tick is ADAPTIVE. With
// editors open every tick dispatches one idle step, so the tick IS the
// plugin UI's input/framerate — the fixed 30 ms tick was measured at
// 27-33 Hz and reads as delayed mouse input and low editor framerate
// (JUCE and VST3 message queues want 4-10 ms service; Steinberg's own
// VST3 host runs its message loop continuously). With no editors open,
// the 30 ms idle tick (IDLE_TICK_MS) costs nothing.
type GuiJob = Box<dyn FnOnce() + Send + 'static>;

/// Pump tick while at least one plugin editor is open (ms): every tick is
/// one `effEditIdle` / `service_run_loop` step, so plugin UIs run at
/// ~1/this-rate input latency and repaint.
const EDITOR_TICK_MS: u64 = 6;
/// Pump tick with no editors open (ms): keeps the historical idle cost.
const IDLE_TICK_MS: u64 = 30;

/// Loop iterations completed by the GUI pump thread (observability pin:
/// sample the rate to verify the adaptive tick).
static GUI_HEARTBEAT: AtomicU64 = AtomicU64::new(0);

/// GUI-thread iterations so far; increases once per pump tick.
#[cfg(test)] // the v16 pump-rate pin reads it (v345: was pub; v595: test-only)
fn gui_heartbeat() -> u64 {
    GUI_HEARTBEAT.load(Ordering::Relaxed)
}

fn gui_tx() -> &'static std::sync::mpsc::Sender<GuiJob> {
    static TX: std::sync::OnceLock<std::sync::mpsc::Sender<GuiJob>> = std::sync::OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<GuiJob>();
        std::thread::Builder::new()
            .name("vst2-gui".into())
            .spawn(move || {
                let stats = std::env::var_os("SLOOPER_VST_STATS").is_some();
                let mut window = 0u32;
                let mut pump_ms = 0.0f64;
                let mut t_window = std::time::Instant::now();
                loop {
                    let tick = if crate::vstedit::editors_active() > 0 {
                        EDITOR_TICK_MS
                    } else {
                        IDLE_TICK_MS
                    };
                    match rx.recv_timeout(std::time::Duration::from_millis(tick)) {
                        Ok(job) => {
                            // v42: plugin control/editor calls run as jobs
                            // on THIS thread. A C++ throw through wine used
                            // to hit std::terminate (measured 2026-11-06,
                            // dying Arturia bridge); the firewall catches it
                            // per job, so one dead library can no longer
                            // take the session down.
                            if let Err(e) = crate::ffiguard::guarded(job) {
                                eprintln!("[slooper] plugin job threw on vst2-gui thread: {e}");
                            }
                            while let Ok(job) = rx.try_recv() {
                                if let Err(e) = crate::ffiguard::guarded(job) {
                                    eprintln!("[slooper] plugin job threw on vst2-gui thread: {e}");
                                }
                            }
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                    // Editor idle pump for every open editor. Toolkits
                    // expect a steady effEditIdle; the fast tick only
                    // exists while editors are actually open.
                    let t0 = std::time::Instant::now();
                    if let Err(e) = crate::ffiguard::guarded(crate::vstedit::pump_editors) {
                        eprintln!("[slooper] editor idle pump threw: {e}");
                    }
                    // After the pump: a closing editor may have held the
                    // last reference. Costs one load while nothing waits.
                    TEARDOWN.reap();
                    GUI_HEARTBEAT.fetch_add(1, Ordering::Relaxed);
                    if stats {
                        window += 1;
                        pump_ms += t0.elapsed().as_secs_f64() * 1000.0;
                        if window.is_multiple_of(100) {
                            let dt = t_window.elapsed().as_secs_f64().max(0.001);
                            eprintln!(
                                "[vst-stats] tick={tick}ms avg={:.2}ms rate={:.1}Hz editors={}",
                                pump_ms / 100.0,
                                100.0 / dt,
                                crate::vstedit::editors_active()
                            );
                            pump_ms = 0.0;
                            t_window = std::time::Instant::now();
                        }
                    }
                }
            })
            .expect("spawn vst2-gui thread");
        tx
    })
}

/// Run `f` on the VST GUI thread and block the caller for its result.
/// Never call from a GUI job (deadlock). No src/ caller does: GUI-lane code
/// uses `post` (pin: ui::tests::v270_no_blocking_open_on_gui_lane).
pub fn on_gui_thread<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let (rtx, rrx) = std::sync::mpsc::sync_channel(1);
    gui_tx()
        .send(Box::new(move || {
            let _ = rtx.send(f());
        }))
        .map_err(|_| "vst gui thread gone".to_string())?;
    rrx.recv().map_err(|_| "vst gui thread gone".to_string())
}

/// Queue `f` on the VST GUI thread WITHOUT waiting (v16: wakes the loop
/// immediately even mid-sleep; used for close hand-offs and async loads).
pub fn post(f: impl FnOnce() + Send + 'static) {
    let _ = gui_tx().send(Box::new(f));
}

/// v16/v176: start a plugin load on the GUI thread and return immediately.
/// The caller polls the receiver (the UI thread must never block on an
/// instantiation: a Vitalium-class load measured 180 ms of frozen app).
/// v176: the thin `open_async`/`open_async_with_state` wrappers (no
/// plugin_id argument) lost their last caller in the v23/v60 opener
/// unification — this is the one body; `patch: Some(..)` is the old
/// with-state spelling (see [`open_with_state`] for the sync variant).
pub fn open_async_pid(
    path: &Path,
    kind: VstKind,
    plugin_id: Option<&str>,
    sample_rate: u32,
    saved: Option<&[f32]>,
    patch: Option<&VstPatch>,
) -> std::sync::mpsc::Receiver<Result<Arc<dyn StageEntry>, String>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let path = path.to_path_buf();
    let saved = saved.map(|s| s.to_vec());
    let patch = patch.cloned();
    let plugin_id = plugin_id.map(|s| s.to_string());
    // Own thread, then the normal `open_pid` dispatch: VST2/3 proxy their
    // body onto the GUI thread from here (same as an UI-thread open), CLAP
    // loads inline under the loader lock. (Running `open_inner` on the GUI
    // thread directly — the old shape — made CLAP deadlocks permanent; see
    // `open_pid`.)
    std::thread::spawn(move || {
        let r = open_pid(
            &path,
            kind,
            plugin_id.as_deref(),
            sample_rate,
            saved.as_deref(),
            patch.as_ref(),
        );
        let _ = tx.send(r.map(|l| l.entry));
        // v251-wake-ping: the finished load must wake poll_vst_opens
        // (v251: the UI heartbeat is a 1 s safety net, not a 10 Hz pump).
        crate::wake::ping();
    });
    rx
}

/// v16: run [`scan`] on the GUI thread, returning immediately. Loading
/// every plugin for metadata can take seconds; doing it on the UI thread
/// froze the app on the first chain-window open.
pub fn scan_async(dirs: Vec<PathBuf>) -> std::sync::mpsc::Receiver<Vec<VstEntry>> {
    let (tx, rx) = std::sync::mpsc::channel();
    post(move || {
        let _ = tx.send(scan(&dirs));
        // v251-wake-ping: folder-scan results wake the chain-window
        // poller instead of waiting for the backstop heartbeat.
        crate::wake::ping();
    });
    rx
}

/// Load a plugin (UI/manager/render thread entry point) — the actual
/// instantiation is proxied onto the shared VST GUI thread so toolkit
/// thread affinity binds there, where the editors also run. `saved`
/// (normalized, in `descs` order) overrides defaults.
pub fn open(
    path: &Path,
    kind: VstKind,
    sample_rate: u32,
    saved: Option<&[f32]>,
) -> Result<VstLoad, String> {
    open_with_state(path, kind, sample_rate, saved, None)
}

/// [`open`] addressing one plugin inside a multi-plugin file (a CLAP
/// descriptor id or a VST3 class id). `None` = the file's first plugin.
pub fn open_pid(
    path: &Path,
    kind: VstKind,
    plugin_id: Option<&str>,
    sample_rate: u32,
    saved: Option<&[f32]>,
    patch: Option<&VstPatch>,
) -> Result<VstLoad, String> {
    // Test builds only: arm the vendor-teardown exit hush (see
    // `test_hush_vendor_exit_trap`). Every plugin open funnels here.
    #[cfg(test)]
    crate::test_hush_vendor_exit_trap();
    // CLAP NEVER runs on the vst2-gui thread: a JUCE-based CLAP's init
    // (inside our dlopen, under glibc's loader lock) spawns helper threads
    // that dlopen themselves — deadlock: the helper blocks on the loader
    // lock while the GUI thread blocks joining the helper, and every later
    // proxied control call queues behind the stuck GUI thread (observed as
    // a "hanging" vst3 test three suites downstream). CLAP carries no
    // toolkit thread-affinity requirement (no hosted editors, `clap.gui`
    // unimplemented), so the caller thread + loader lock is enough.
    if kind == VstKind::Clap {
        // v266 (card t_f7c0d075): dlopen + instantiate runs on the ONE
        // persistent CLAP owner thread — that thread must be the plugin's
        // first JUCE touch (MM thread identity is permanent), because the
        // editor's `guiCreate` later takes `MessageManagerLock`, and a
        // cross-thread wait on it never returns (gdb stack of the frozen
        // app: `ClapJuceWrapper::guiCreate -> WaitableEvent::wait`). The
        // loader lock travels with the job; the caller gets the same
        // result back. Sync-from-UI callers (project restore) block only
        // as long as the queue takes — the queue itself can no longer
        // hang on a stranded-message-thread wait.
        let path = path.to_path_buf();
        let plugin_id = plugin_id.map(|s| s.to_string());
        let saved = saved.map(|s| s.to_vec());
        let chunk = patch.map(|x| x.chunk.clone());
        let entry = crate::claphost::clap_call(move || {
            let _loader = vst_loader_lock();
            crate::claphost::open_unlocked(
                &path,
                plugin_id.as_deref(),
                sample_rate,
                saved.as_deref(),
                chunk.as_deref(),
            )
        })?;
        return Ok(VstLoad { entry });
    }
    let path = path.to_path_buf();
    let plugin_id = plugin_id.map(|s| s.to_string());
    let saved = saved.map(|s| s.to_vec());
    let patch = patch.cloned();
    on_gui_thread(move || {
        open_inner(
            &path,
            kind,
            plugin_id.as_deref(),
            sample_rate,
            saved.as_deref(),
            patch.as_ref(),
        )
    })?
}

/// v20 (`open` + a VST3 patch): the chunk is applied to the fresh
/// instance FIRST, then the patch's (id, value) parameter list (v23) —
/// descriptors, cells, and the plugin's own patch all come up in the
/// state the editor window showed. This is how a preset or knob move
/// made inside a VST3 editor (whose editor is a shadow instance, never
/// the one making sound) reaches the live instance on rebuild.
/// A VST2 patch comes from [`StageEntry::live_patch`]: program, then chunk.
fn open_with_state(
    path: &Path,
    kind: VstKind,
    sample_rate: u32,
    saved: Option<&[f32]>,
    patch: Option<&VstPatch>,
) -> Result<VstLoad, String> {
    open_pid(path, kind, None, sample_rate, saved, patch)
}

/// [`open`]'s body. Runs ON the VST GUI thread (the proxy above, or a
/// GUI-thread job). NEVER call the proxying [`open`] from a GUI job —
/// it would wait for a result posted to the blocked thread itself.
/// v270 (card t_36d000e8 AC-5): the per-plugin open-time stamp seam —
/// every VST2/VST3 load funnels through here (the CLAP backend stamps
/// its own handshakes in `claphost::open_unlocked`). The log line is
/// the measurement for slooper-side load latency: anything on top of
/// the plugin's own init cost is ours to shrink.
fn open_inner(
    path: &Path,
    kind: VstKind,
    plugin_id: Option<&str>,
    sample_rate: u32,
    saved: Option<&[f32]>,
    patch: Option<&VstPatch>,
) -> Result<VstLoad, String> {
    let t0 = std::time::Instant::now();
    let out = open_inner_raw(path, kind, plugin_id, sample_rate, saved, patch);
    let name = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let ms = t0.elapsed().as_millis();
    match &out {
        Ok(_) => eprintln!("[slooper:load] {name} ({kind:?}) opened in {ms} ms"),
        Err(e) => eprintln!("[slooper:load] {name} ({kind:?}) FAILED after {ms} ms: {e}"),
    }
    out
}

fn open_inner_raw(
    path: &Path,
    kind: VstKind,
    plugin_id: Option<&str>,
    sample_rate: u32,
    saved: Option<&[f32]>,
    patch: Option<&VstPatch>,
) -> Result<VstLoad, String> {
    // v19.1: never dlopen a chainloader wrapper whose Wine probe failed —
    // the dlopen itself is the abort(). Covers lazily (re)opened chain rows
    // saved in a project/config on a machine whose Wine since broke.
    if is_wine_bridged(path) {
        bridge_ok(bridge_needs32(path))
            .map_err(|w| format!("Windows plugin '{}' unavailable: {w}", path.display()))?;
    }
    let _loader = vst_loader_lock();
    if kind == VstKind::Clap {
        // CLAP is a fully separate backend (src/claphost.rs); the VST
        // loader lock covers it too — dlopen/factory bootstrap are just as
        // process-global here. The chunk patch (project persistence) rides
        // `clap.state`; parameters land as events on the first RT block.
        let entry = crate::claphost::open_unlocked(
            path,
            plugin_id,
            sample_rate,
            saved,
            patch.map(|x| x.chunk.as_slice()),
        )?;
        return Ok(VstLoad { entry });
    }
    let entry = match kind {
        VstKind::V3 => open_v3(path, plugin_id, sample_rate, saved, patch)?,
        VstKind::V2 => open_v2(path, sample_rate, saved, patch)?,
        VstKind::Clap => unreachable!(),
    };
    let entry = Arc::new_cyclic(|me| RtStageEntry {
        core: std::mem::ManuallyDrop::new(Box::new(EntryCore {
            me: me.clone(),
            ..entry
        })),
    });
    entry.params.presets.bind(entry.clone());
    Ok(VstLoad { entry })
}

fn stage_buf() -> Vec<f32> {
    vec![0.0f32; VST_BLOCK]
}

// ---------------------------------------------------------------- editor probe
//
// v23 (user report: "opening ADLplug shows a blue window, then the whole
// program crashes"): plugin editor windows run IN-PROCESS, inside the
// plugin's own GUI toolkit, and some vendors' UI code dies on particular
// X servers. Proven on this host: ADLplug/OPNplug (JUCE 6) SIGSEGV inside
// `juce::Displays::findDisplays` on Xwayland's zero-CRTC RandR table —
// under a vanilla X server the very same editor paints and closes fine.
// Vendor code we cannot patch must never take the app down, so the FIRST
// time a plugin's window is requested it is opened in a disposable child
// slooper process first (see `vstedit::probe_child`). Clean child exit =
// safe; crash, abort or hang = the editor is BANNED: the plugin still
// loads and sounds, and the parameter-sliders window stands in for the
// dead window. Results are cached in config keyed by the file's mtime, so
// a plugin binary change re-arms the probe automatically.
//
// Exit-code protocol of the probe child (`vstedit::probe_child`):
// 0 = editor opened, painted (or refused cleanly) and closed — safe;
// 2 = the plugin itself failed to load in the child (not an editor
// verdict — the real open will surface the honest load error).
// Anything else (signal, abort, timeout) = banned.

/// Verdict of [`probe_editor`].
#[derive(Debug)]
pub enum EditorProbe {
    /// Opening this editor in a child survived; open it for real.
    Safe,
    /// The editor crashed / hung the child. `persist` false means the
    /// failure smells transient (Wine bridge) and must not be cached.
    Banned { why: String, persist: bool },
    /// The probe cannot run here (no current exe, no X11, spawn error):
    /// proceed without a verdict — NEVER ban on a skip.
    Skip,
}

fn probe_banned(path: &Path, why: String, persist: bool) -> EditorProbe {
    EditorProbe::Banned {
        why: format!("{}: {why}", path.display()),
        persist,
    }
}

/// Run the child-process editor probe. BLOCKS (up to ~45 s: Surge XT's
/// factory alone takes seconds) — call from a worker thread, never the UI
/// or GUI thread.
pub fn probe_editor(path: &Path, kind: VstKind, plugin_id: Option<&str>) -> EditorProbe {
    if !crate::vstedit::x11_available() {
        // No X display: editors cannot open at all here; the regular open
        // path reports that honestly. Not an editor verdict.
        return EditorProbe::Skip;
    }
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(_) => return EditorProbe::Skip,
    };
    // The probe child re-enters OUR main(); only the real application
    // binary has that dispatch. Under `cargo test` current_exe is the
    // libtest harness — spawning it would recursively run the suite.
    let real_app = exe.file_name().is_some_and(|n| {
        matches!(
            n.to_str(),
            Some("slooper") | Some("slooper-bin") | Some("slooper.exe")
        )
    });
    if !real_app {
        return EditorProbe::Skip;
    }
    let child = std::process::Command::new(exe)
        .env(
            "SLOOPER_EDITOR_PROBE",
            match kind {
                VstKind::V3 => "V3",
                // v259 (card t_de9809a4): CLAP boot-probe lane — the
                // descriptor id rides a separate env var (multi-plugin
                // files; the spec token must stay a clean single word).
                VstKind::Clap => "CLAP",
                VstKind::V2 => "V2",
            },
        )
        .env("SLOOPER_EDITOR_PROBE_PATH", path)
        .env(
            "SLOOPER_EDITOR_PROBE_ID",
            plugin_id.unwrap_or_default(),
        )
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(_) => return EditorProbe::Skip,
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(45);
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                if st.success() {
                    return EditorProbe::Safe;
                }
                #[cfg(unix)]
                {
                    use std::os::unix::process::ExitStatusExt;
                    if let Some(sig) = st.signal() {
                        // A Wine-bridged plugin aborting in a child can be
                        // the documented transient "wrong wineserver" race
                        // — v21 rule: never a life sentence without retry.
                        let transient = is_wine_bridged(path);
                        return probe_banned(
                            path,
                            format!("its plugin window crashed the test process (signal {sig})"),
                            !transient,
                        );
                    }
                }
                if st.code() == Some(2) {
                    return EditorProbe::Safe; // load failure, not an editor verdict
                }
                return probe_banned(
                    path,
                    format!("its plugin window failed the test (exit {:?})", st.code()),
                    true,
                );
            }
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return probe_banned(
                        path,
                        "its plugin window never finished opening (hung)".into(),
                        true,
                    );
                }
                std::thread::sleep(std::time::Duration::from_millis(80));
            }
            Err(_) => return EditorProbe::Skip,
        }
    }
}

pub(crate) fn apply_saved(params: &VstParams, descs: &[VstParamDesc], saved: Option<&[f32]>) {
    if let Some(vals) = saved {
        for (k, v) in vals.iter().enumerate() {
            if k < descs.len() && descs[k].writable {
                params.set(k, *v);
            }
        }
    }
}

/// The audio-thread half of a load, bundled so `assemble` stays readable.
struct RtParts {
    spec: (PathBuf, VstKind),
    /// v1570: class id inside a multi-plugin VST3 bundle.
    plugin_id: Option<String>,
    backend: Backend,
    v2_bufs: Option<V2Buffers>,
    params_obj: Option<Arc<dyn vst2::plugin::PluginParameters>>,
    v3_bufs: Option<vst3_host::audio::AudioBuffers>,
    control: Option<vst3_host::realtime::RtControl>,
    /// VST3 only: see `RtStageEntry::live_editor`.
    live_editor: Option<vst3_host::LiveEditor>,
    preset_ctl: Option<vst3_host::LiveEditor>,
    /// v261: extra input channels fed to a SideChain bus (VST3 only).
    sc_channels: usize,
    /// v60: factory programs snapshotted at open (empty + -1 = none).
    programs: Vec<String>,
    program0: i32,
    /// v66: desc index of the wired VST3 program-change parameter (None =
    /// no runtime select path: VST2 uses the dispatcher, CLAP has no
    /// factory presets, and a VST3 whose probe found no settable cell per
    /// unit-0 stays open-time restore only — see the v78 probe in
    /// `open_v3`). v78: multi-program-param plugins resolve through it
    /// too — the probe identifies the enumerated unit's own cell.
    program_param: Option<usize>,
    /// v401: VST3 plugin advertises `kTuningTypeID` per-note tuning.
    note_tuning: bool,
    /// v1670: VST3 with an event output bus: the notes it emits.
    notes_rx: Option<vst3_host::plugin::OutputEventConsumer>,
    /// v520: VST2 only — the cell the loader's StubHost answers `getTime` from.
    v2_time: Option<Arc<V2Time>>,
    /// v710: reported processing latency in samples (see
    /// `StageEntry::latency_samples`).
    latency: u32,
}

#[allow(clippy::too_many_arguments)]
fn assemble(
    name: String,
    parts: RtParts,
    params: Arc<VstParams>,
    descs: Vec<VstParamDesc>,
    has_editor: bool,
    vst2: Option<Vst2Handle>,
    editor_state: Option<Vec<u8>>,
    bend_cell: Option<BendRangeCell>,
) -> EntryCore {
    for k in 0..descs.len() {
        params.mark_sent(k, params.get(k)); // the open delivered them
    }
    let seen_gen = params.generation();
    // Reserve the bounded queue AND the largest reset burst at open. VST2
    // takes the entire due batch in one processEvents call, never in chunks.
    let (v2_ev_pool, v2_ev_batch) = if matches!(parts.backend, Backend::V2(_)) {
        (
            // A zeroed api::Event is the benign null record, overwritten before use.
            (0..MIDI_DELIVER_CAP).map(|_| unsafe { std::mem::zeroed() }).collect(),
            vec![std::ptr::null_mut(); 2 + MIDI_DELIVER_CAP],
        )
    } else {
        (Vec::new(), Vec::new())
    };
    let midi_drops = Arc::new(AtomicU64::new(0));
    let bend_range = Arc::new(AtomicU8::new(DEFAULT_BEND_RANGE));
    let state = RtState {
        backend: parts.backend,
        v2_bufs: parts.v2_bufs,
        params_obj: parts.params_obj,
        v3_bufs: parts.v3_bufs,
        sc_channels: parts.sc_channels,
        seen_gen,
        stage_l: stage_buf(),
        stage_ol: stage_buf(),
        stage_sc: stage_buf(),
        in_ring: FxRing::with_capacity(RING_CAP),
        out_ring: FxRing::with_capacity(RING_CAP),
        echo: FxRing::with_capacity(RING_CAP),
        // Both queues can serve as `pending` after the v227 retry swap.
        pending_midi: Vec::with_capacity(MIDI_DELIVER_CAP),
        deliver: Vec::with_capacity(MIDI_DELIVER_CAP),
        release: MidiRelease::default(),
        midi_retries: 0,
        abs_fed: 0,
        abs_processed: 0,
        tp: None,
        v2_time: parts.v2_time,
        v3_sent: V3Sent::default(),
        midi_drops: midi_drops.clone(),
        ev_pool: v2_ev_pool,
        ev_batch: v2_ev_batch,
        bend: BendMirror::new(bend_range.clone()),
        errors: 0,
        notes: NotesOut::new(parts.notes_rx),
    };
    let emits_notes = state.notes.rx.is_some();
    let sc_bus = parts.sc_channels > 0;
    let latency = parts.latency;
    EntryCore {
        live_editor: Mutex::new(parts.live_editor),
        preset_ctl: parts.preset_ctl,
        me: std::sync::Weak::new(),
        editor_open: AtomicBool::new(false),
        state: UnsafeCell::new(state),
        control: Mutex::new(parts.control),
        params,
        descs,
        programs: parts.programs,
        program: std::sync::atomic::AtomicI32::new(parts.program0),
        program_param: parts.program_param,
        name,
        spec: parts.spec,
        plugin_id: parts.plugin_id,
        has_editor,
        sc_bus,
        vst2,
        editor_state: Mutex::new(editor_state),
        midi_drops,
        bend_range,
        bend_cell,
        note_tuning: parts.note_tuning,
        emits_notes,
        latency,
        dead: AtomicBool::new(false),
        retired_next: AtomicPtr::new(std::ptr::null_mut()),
    }
}

/// Opt-in per-phase VST3 open timings (`SLOOPER_OPEN_TRACE=1`).
/// eprintln only; free when the variable is unset.
struct OpenTrace {
    on: bool,
    last: std::time::Instant,
}

impl OpenTrace {
    fn new() -> Self {
        Self {
            on: std::env::var_os("SLOOPER_OPEN_TRACE").is_some(),
            last: std::time::Instant::now(),
        }
    }

    fn lap(&mut self, label: &str) {
        let now = std::time::Instant::now();
        if self.on {
            eprintln!("[open-trace] {label}: {} ms", (now - self.last).as_millis());
        }
        self.last = now;
    }
}

fn open_v3(
    path: &Path,
    class_id: Option<&str>,
    sample_rate: u32,
    saved: Option<&[f32]>,
    patch: Option<&VstPatch>,
) -> Result<EntryCore, String> {
    use vst3_host::{
        audio::{AudioBuffers, BusDirection, MediaType},
        realtime::RealtimePluginRunner,
    };
    let mut lap = OpenTrace::new();
    let mut plugin = load_v3(path, class_id, sample_rate).map_err(|e| format!("load: {e}"))?;
    lap.lap("load (dlopen+init+activate)");
    // v20: apply a carried state chunk FIRST (the preset a VST3 shadow
    // editor's user picked): everything measured below — buses, cells,
    // descriptors — then reflects the plugin's real saved state. A failed
    // restore must not kill the row: fall back to the plugin's defaults.
    // v23: then re-apply the shadow's (id, value) parameter list. VST3
    // state chunks legitimately omit normalized parameter values (the
    // sweep proved 15+ plugins here omit them), so a chunk-only rebuild
    // reverted exactly the knob moves the user had just made. Applying the
    // shadow's values on top makes the rebuild equal the closed window for
    // BOTH vendor families (carriers re-receive their own values).
    if let Some(p) = patch {
        if !p.chunk.is_empty() {
            if let Err(e) = plugin.load_state(&p.chunk) {
                if std::env::var_os("SLOOPER_VSTEDIT_DEBUG").is_some() {
                    eprintln!("[vsthost] {path:?}: load_state refused ({e}) — defaults");
                }
            }
        }
        for (id, v) in &p.params {
            let _ = plugin.set_parameter(*id, *v as f64);
        }
    }
    // JUCE-wrapper plugins (Vitalium, SwankyAmp — distrho-ports builds) advertise
    // their buses with `active = 0` in `getBusInfo`, and the loader honours that.
    // An unactivated output bus renders NOTHING: `output_channel_count` collapses
    // to 0 and the plugin "loads fine" but is permanently silent. If we see zero
    // active output channels, activate every output bus and re-measure. Only in
    // that broken case — plugins that advertise correctly (Geonkick with its 16
    // auxiliary out buses!) keep their activation and channel accounting intact.
    if plugin.output_channel_count() == 0 {
        if let Ok(layout) = plugin.audio_bus_layout() {
            for i in 0..layout.outputs.len() as i32 {
                let _ = plugin.set_bus_active(MediaType::Audio, BusDirection::Output, i, true);
            }
        }
    }
    lap.lap("state+buses");
    // v66: factory-program surface (S3 VST3 parity with v60/v62 VST2).
    // Query IUnitInfo + the kIsProgramChange parameter HERE — on the
    // exclusive handle, before the RT runner takes the plugin — and apply
    // a saved program through the plugin's OWN select path (which drives
    // controller and processor). The parameter snapshot taken below then
    // already reflects the restored state, so the fresh-open doctrine
    // (write nothing back) holds and mirror/plugin cannot disagree.
    let units = plugin.get_units().unwrap_or_default();
    let program_unit = units
        .iter()
        .find(|u| u.id == 0 && !u.programs.is_empty())
        .or_else(|| units.iter().find(|u| !u.programs.is_empty()));
    let programs: Vec<String> = program_unit.map(|u| u.programs.clone()).unwrap_or_default();
    let pcand: Vec<u32> = plugin
        .get_parameters()
        .map(|ps| {
            ps.iter()
                .filter(|p| p.flags & VST3_K_IS_PROGRAM_CHANGE != 0)
                .map(|p| p.id)
                .collect()
        })
        .unwrap_or_default();
    // Runtime selection writes the ONE program-change cell through the
    // mirror. v66 refused multi-part plugins (several kIsProgramChange
    // params) because the cell for the enumerated unit looked ambiguous;
    // v78 resolves it anyway WITHOUT the `unitId` the crate's param
    // report hides, by probing the plugin's OWN select path (its internal
    // ProgramChangeMapping already knows param.unitId -> unit -> list):
    // `select_program(unit, t)` writes exactly that unit's cell to
    // norm(t), so the one candidate that MOVED to t IS the unit's cell.
    // A program cannot rest at two distinct indices, so the second probe
    // index lands on any cell the first one left alone — no movement
    // through BOTH probes proves this unit has no settable cell, and the
    // entry keeps v66's behavior then (no runtime wiring, "(unknown)"
    // combo; plugins that ignore program changes are a chunk-rebuild
    // story, and a live entry's save_state is exclusive-access only).
    let mut program_param_id: Option<u32> = if pcand.len() == 1 { Some(pcand[0]) } else { None };
    let mut program_resolved: Option<i32> = None; // v78: multi-part read-back
    let saved_program = patch
        .and_then(|p| p.program)
        .filter(|p| *p >= 0)
        .map(|p| p as usize)
        .filter(|p| *p < programs.len());
    if !programs.is_empty() && pcand.len() > 1 {
        let count = programs.len();
        let unit_id = program_unit.map(|u| u.id).unwrap_or(0);
        if count == 1 {
            // One entry in the list: nothing to probe — index 0 is the
            // truth for any cell, wired or not.
            program_resolved = Some(0);
        } else {
            let snap: Vec<(u32, f64)> = plugin
                .get_parameters()
                .map(|ps| {
                    ps.iter()
                        .filter(|p| pcand.contains(&p.id))
                        .map(|p| (p.id, p.value))
                        .collect()
                })
                .unwrap_or_default();
            let mut cell: Option<u32> = None;
            for t in 0..2i32 {
                if plugin.select_program(unit_id, t).is_err() {
                    break;
                }
                if let Ok(ps) = plugin.get_parameters() {
                    // Exactly one candidate must have moved, and TO t.
                    // Zero moved = rest try at the other index; more than
                    // one = a relayed multi-write we refuse to guess.
                    let moved: Vec<u32> = ps
                        .iter()
                        .filter(|p| pcand.contains(&p.id))
                        .filter(|p| {
                            let orig = snap.iter().find(|(id, _)| *id == p.id).map(|(_, v)| *v);
                            let shifted =
                                !matches!(orig, Some(v) if (v - p.value).abs() < f64::EPSILON);
                            shifted && norm_to_program(p.value, count) == t
                        })
                        .map(|p| p.id)
                        .collect();
                    if moved.len() == 1 {
                        cell = Some(moved[0]);
                        break;
                    }
                    if moved.len() > 1 {
                        break;
                    }
                }
            }
            if let Some(cid) = cell {
                let orig_norm = snap
                    .iter()
                    .find(|(id, _)| *id == cid)
                    .map(|(_, v)| *v)
                    .unwrap_or(0.0);
                let orig_idx = norm_to_program(orig_norm, count).max(0) as usize;
                // The final write rides the same crate path (controller
                // AND processor): either the project's saved program, or
                // the plugin's own boot program the probe snapshot
                // revealed — a fresh open must land where it started.
                let target = saved_program.unwrap_or(orig_idx);
                if plugin.select_program(unit_id, target as i32).is_ok() {
                    program_param_id = Some(cid);
                    program_resolved = plugin
                        .get_parameters()
                        .ok()
                        .and_then(|ps| {
                            ps.iter()
                                .find(|p| p.id == cid)
                                .map(|p| norm_to_program(p.value, count))
                        })
                        .or(Some(target as i32));
                }
            }
        }
    }
    if !programs.is_empty() && pcand.len() <= 1 {
        // v66 open-time restore for the single-candidate (and zero-cell)
        // cases — byte-identical path; multi-part entries were finalized
        // by the probe above.
        if let Some(sp) = saved_program {
            let _ = plugin.select_program(program_unit.map(|u| u.id).unwrap_or(0), sp as i32);
        }
    }
    lap.lap("units+programs");
    let ps = plugin
        .get_parameters()
        .map_err(|e| format!("params: {e}"))?;
    // v74: bridge-kit metadata. Stepped params get the plugin's OWN
    // labels sampled once at load (format_parameter at each step
    // center — process-isolated IPC, so kept to <=64 calls on stepped
    // params only); the unit text maps onto the kit's unit codes when
    // the kit can render it.
    let descs: Vec<VstParamDesc> = ps
        .iter()
        .take(VST_MAX_PARAMS)
        .map(|p| {
            let steps = vst3_steps_from_report(p.step_count);
            let enum_labels = sample_step_labels(steps, true, |i| {
                plugin
                    .format_parameter(p.id, step_center_norm(i, steps))
                    .ok()
            });
            desc_from_vst3_param(p, enum_labels)
        })
        .collect();
    lap.lap("param report+step labels");
    // v66 snapshot: read the wired program cell back. v78: the multi-part
    // probe already read its mapped cell back after the final select —
    // that resolved index wins. Only a plugin whose probe found NO cell
    // still reports -1 ("(unknown)" in the combo); a foreign unit's cell
    // is never guessed from.
    let program0: i32 = if programs.is_empty() {
        -1
    } else if let Some(idx) = program_resolved {
        idx
    } else if let Some(pid) = program_param_id {
        ps.iter()
            .find(|p| p.id == pid)
            .map(|p| norm_to_program(p.value, programs.len()))
            .unwrap_or(-1)
    } else {
        -1
    };
    // Seed the mirror from the plugin's CURRENT values, not its reported
    // defaults. Several synths (Dexed, JS80P) initialize from patch/program
    // data and advertise bogus `default_value` metadata (Output = 0.0): a
    // host that seeds from defaults and writes every param back silences
    // them the instant they load. Fresh open => write nothing; the plugin
    // already holds its own init state. Only a RESTORE (saved Some) pushes
    // values into the plugin, and only the saved ones.
    let current: Vec<f32> = ps
        .iter()
        .take(VST_MAX_PARAMS)
        .map(|p| p.value as f32)
        .collect();
    let params = VstParams::with_values(&descs, &current);
    apply_saved(&params, &descs, saved);
    if let Some(vals) = saved {
        for (k, d) in descs.iter().enumerate().take(vals.len()) {
            // v1670: a restored state already holds its program; selecting it
            // again would load the factory version over the user's edits.
            let same_program =
                patch.is_some() && d.program_change && (params.get(k) - current[k]).abs() < 1e-6;
            if d.writable && !same_program {
                let _ = plugin.set_parameter(d.id, params.get(k) as f64);
            }
        }
    }
    let out_ch = plugin.output_channel_count().max(1);
    // Checked before the plugin moves into the realtime runner.
    let has_editor = plugin.has_editor();
    lap.lap("mirror+restore");
    // v17: record this instantiation for the scan cache (see `cached_entries`).
    // v1540: identity comes from the instance already loaded. Asking
    // `discovery::get_plugin_info` loaded the module a second time and built
    // (then terminated) a second component, about half of a repeat open.
    // v1570: a bundle with several plugins keeps ALL its rows, whichever one
    // was opened, and the entry carries its own class id and name.
    let (name, plugin_id) = if plugin.audio_classes().len() > 1 {
        INSTANTIATIONS.fetch_add(1, Ordering::Relaxed);
        // A class that hides its type is left for the scan to probe.
        let classes = plugin.audio_classes();
        if classes.iter().all(|c| v3_declared_instrument(&c.category).is_some()) {
            cache_entries(path, v3_class_rows(path, classes, |_| false));
        }
        let info = plugin.info();
        (info.name.clone(), Some(info.uid.clone()))
    } else {
        let info = plugin.info();
        let instrument = v3_declared_instrument(&info.category).unwrap_or_else(|| {
            plugin.audio_bus_layout().map(|l| l.inputs.is_empty()).unwrap_or(false)
        });
        // The saved row names what the scan names (the factory class, else the
        // file); the loaded slot keeps the file name.
        let (row_name, vendor) = match plugin.audio_classes().first() {
            Some(c) => (c.name.clone(), c.vendor.clone()),
            None => (info.name.clone(), info.vendor.clone()),
        };
        let row_name = if row_name.trim().is_empty() { base_label(path) } else { row_name };
        note_instantiated(path, VstKind::V3, row_name, vendor, instrument);
        (plugin_name(path), None)
    };
    lap.lap("scan-cache identity");
    // v261 (card t_4f016777, docs/SIDECHAIN.md § Hosted plugin side-chain bus): detect a
    // SideChain INPUT bus (official busType 1) and OPT INTO it — real SC
    // plugins ship the bus inactive; the key signal must be requested.
    // Activation happens BEFORE the runner takes the plugin (setup-time
    // only, like the output-bus activation above). The extra flat
    // channels sit AFTER the main-bus ones: the vendored crate flattens
    // bus buffers in bus-index order, so input channels
    // [out_ch .. out_ch+sc_ch) belong to the SC bus.
    let mut sc_ch = 0usize;
    {
        let types = plugin.audio_input_bus_types();
        if let Some((idx, &(_, ch))) =
            types.iter().enumerate().find(|(_, (bt, _))| *bt == 1)
        {
            if ch > 0
                && plugin
                    .set_bus_active(MediaType::Audio,
                        BusDirection::Input, idx as i32, true)
                    .is_ok()
            {
                sc_ch = ch as usize;
            }
        }
    }
    plugin
        .start_processing()
        .map_err(|e| format!("start: {e}"))?;
    lap.lap("side-chain+start");
    // v297 (card t_3ae5cef9): calibrate the plugin's OWN bend-range control
    // (if it has one) from its label formatter BEFORE `plugin`/`descs` move
    // into the runner / assemble. Ultra-scale plugins that ignore RPN0 get
    // their wheel scale driven to the track range from here on.
    let bend_cell = detect_bend_range_cell(&descs, |k, norm| {
        plugin.format_parameter(descs[k].id, norm).ok()
    });
    lap.lap("bend-range cell");
    // v401 (card t_8497ae2e): per-note tuning capability, read ONCE on the
    // control thread before the runner takes the plugin. A plugin that
    // advertises `kTuningTypeID` note expression gets every EDO note as its
    // own voice + exact tuning (see `StageEntry::note_tuning`).
    let note_tuning = plugin
        .note_expressions()
        .map(|v| {
            v.iter()
                .any(|i| i.kind == vst3_host::midi::NoteExpressionType::Tuning)
        })
        .unwrap_or(false)
        && probe_note_tuning(&mut plugin, out_ch, sc_ch, sample_rate as f64);
    lap.lap("note-tuning probe");
    // v710: IAudioProcessor::getLatencySamples, read ONCE on the control
    // thread before the runner takes the plugin.
    let latency = plugin.latency_samples();
    let live_editor = plugin.live_editor();
    let preset_ctl = plugin.live_editor();
    // v1670: taken before the runner owns the plugin. Whatever the probes
    // above made it emit is not part of any performance.
    let notes_rx = plugin.info().has_midi_output.then(|| plugin.output_event_handle()).flatten();
    if let Some(rx) = &notes_rx {
        rx.drain();
    }
    let (mut runner, control) = RealtimePluginRunner::new(plugin, 4096);
    runner.start().map_err(|e| format!("run: {e}"))?;
    let bufs = AudioBuffers::new(out_ch + sc_ch, out_ch, VST_BLOCK, sample_rate as f64);
    lap.lap("latency+runner");
    Ok(assemble(
        name,
        RtParts {
            spec: (path.to_path_buf(), VstKind::V3),
            plugin_id,
            backend: Backend::V3(RtBackend(runner)),
            v2_bufs: None,
            params_obj: None,
            v3_bufs: Some(bufs),
            control: Some(control),
            live_editor,
            preset_ctl,
            sc_channels: sc_ch,
            // v60 gap CLOSED in v66: programs ride IUnitInfo + the
            // program-change parameter (wired via the mirror below).
            programs,
            program0,
            program_param: program_param_id
                .and_then(|pid| descs.iter().position(|d| d.id == pid)),
            note_tuning,
            notes_rx,
            v2_time: None,
            latency,
        },
        params,
        descs,
        has_editor,
        None,
        patch.map(|p| p.chunk.clone()).filter(|v| !v.is_empty()),
        bend_cell,
    ))
}

/// v401 (card t_8497ae2e): BEHAVIOURAL check that a plugin advertising
/// `kTuningTypeID` actually MOVES its pitch with it. Advertising is not
/// honouring: OneTrick CHONK (the only hosted VST3 here that advertises it)
/// ignores the expression entirely, and routing its EDO notes per-note would
/// leave every non-12 note on the nearest 12-EDO key — worse than the bend
/// path it replaces. Plays note 69 untuned and +12 st (norm 0.55; VST3
/// plain tuning = 240 * (norm - 0.5) st) and requires the sounding
/// frequency ratio to read an octave (1.7..2.3 by zero-crossing). A silent,
/// deaf or erroring plugin reports `false` => today's bend path, unchanged.
/// Control thread, before the runner takes the plugin (setup-time only).
fn probe_note_tuning(
    plugin: &mut vst3_host::Plugin,
    out_ch: usize,
    sc_ch: usize,
    sample_rate: f64,
) -> bool {
    use vst3_host::{
        audio::AudioBuffers,
        midi::{MidiChannel, NoteExpressionType},
    };
    let mut bufs = AudioBuffers::new(out_ch + sc_ch, out_ch, VST_BLOCK, sample_rate);
    let mut hz = [0.0f64; 2];
    for (slot, norm) in [0.5f64, 0.55].into_iter().enumerate() {
        let Ok(id) = plugin.note_on_at(MidiChannel::Ch1, 69, 100, 0) else {
            return false;
        };
        if plugin
            .send_note_expression_at(id, NoteExpressionType::Tuning, norm, 0)
            .is_err()
        {
            return false;
        }
        let mut seg: Vec<f32> = Vec::new();
        let blocks = (0.5 * sample_rate / VST_BLOCK as f64) as usize + 1;
        for b in 0..blocks {
            if plugin.process_audio(&mut bufs).is_err() {
                return false;
            }
            if b >= blocks / 3 {
                seg.extend_from_slice(&bufs.outputs[0][..VST_BLOCK.min(bufs.outputs[0].len())]);
            }
        }
        let _ = plugin.note_off_at(id, 0);
        for _ in 0..((0.25 * sample_rate / VST_BLOCK as f64) as usize + 1) {
            if plugin.process_audio(&mut bufs).is_err() {
                return false;
            }
        }
        let peak = seg.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        if peak < 1e-3 {
            return false; // silent: cannot verify, keep the safe path
        }
        let (mut crossings, mut prev) = (0u32, 0.0f32);
        for &v in &seg {
            if prev <= 0.0 && v > 0.0 {
                crossings += 1;
            }
            prev = v;
        }
        hz[slot] = crossings as f64 / (seg.len() as f64 / sample_rate);
    }
    let _ = plugin.midi_panic();
    hz[0] > 20.0 && (1.7..=2.3).contains(&(hz[1] / hz[0]))
}

fn open_v2(
    path: &Path,
    sample_rate: u32,
    saved: Option<&[f32]>,
    patch: Option<&VstPatch>,
) -> Result<EntryCore, String> {
    use vst2::{
        host::PluginLoader,
        plugin::{Plugin, PluginParameters},
    };
    // v33: opt-in phase trace (`SLOOPER_OPEN_TRACE=1`) — load-time work
    // is invisible without it, and "plugins take ages" reports need a
    // number per handshake step, not a vibe. eprintln only; harmless.
    let trace = std::env::var_os("SLOOPER_OPEN_TRACE").is_some();
    let t0 = std::time::Instant::now();
    let mut last = t0;
    let lap = |label: &str, last: &mut std::time::Instant| {
        let now = std::time::Instant::now();
        if trace {
            eprintln!("[open-trace] {label}: {} ms", (now - *last).as_millis());
        }
        *last = now;
    };
    // v520: the loader's host answers getTime from this cell; the entry's
    // RtState holds the other end (the engine pushes via set_transport).
    let v2_time = Arc::new(V2Time::default());
    let reports = Arc::<Reports>::default();
    let mut loader = PluginLoader::load(
        path,
        Arc::new(Mutex::new(StubHost {
            time: v2_time.clone(),
            reports: reports.clone(),
        })),
    )
    .map_err(|e| format!("load: {e}"))?;
    lap("dlopen", &mut last);
    let mut inst = loader.instance().map_err(|e| format!("instance: {e}"))?;
    lap("createInstance", &mut last);
    let info = inst.get_info();
    let bufs = V2Buffers::new(info.inputs, info.outputs)?;
    // effOpen (opcode 0) — THE VST2 init handshake. The vendored loader
    // never sends it, and EFFECT plugins (distortion, reverb, ...) keep
    // their audio path closed until it arrives: every VST2 effect came back
    // as pure silence, muting whatever track it sat on. Instruments tolerate
    // its absence (that is why VST2 synths seemed fine). Verified against
    // wolf-shaper (0 → 0.5 peak) and Dragonfly.
    inst.init();
    lap("effOpen", &mut last);
    inst.set_sample_rate(sample_rate as f32);
    inst.set_block_size(VST_BLOCK as i64);
    inst.resume();
    lap("config+resume", &mut last);
    // v17: record this instantiation for the scan cache (see `cached_entries`).
    let (row_name, instrument) = vst2_identity(path, inst.raw_flags(), &info);
    note_instantiated(path, VstKind::V2, row_name, info.vendor.to_string(), instrument);
    // v62: editor handle + factory-program snapshot moved BEFORE the
    // descriptor scan (was after it): a restored program must land in the
    // plugin before its parameter values are seeded into the mirror, or
    // the knobs come up showing values the plugin no longer plays.
    // Editor hosting: grab the raw effect handle + has-editor flag before
    // the instance moves into the realtime backend.
    let has_editor = unsafe { ((*inst.raw_effect()).flags & 1) != 0 };
    let h = Vst2Handle::from_instance(&inst);
    let vst2 = Some(h);
    // v60: snapshot the factory programs ("presets" in the vendored
    // crate's dialect: ChangePreset=2, GetCurrentPresetNum=3,
    // GetCurrentPresetName=5). open_v2 runs ON the vst2-gui thread
    // (open_inner's contract), so this dispatch is already on the
    // sanctioned control thread — no on_gui_thread nest, no RT contact.
    // numPrograms<=0 = the plugin implements no programs (VST2.4 rule).
    let (programs, program0) = {
        let n = h.program_count();
        let mut names = Vec::with_capacity(n);
        for i in 0..n {
            let mut buf = [0 as std::ffi::c_char; 64];
            let ok = h.dispatch(5, i as i32, 0, buf.as_mut_ptr() as *mut std::ffi::c_void, 0.0);
            if ok != 0 {
                let s = unsafe {
                    buf[63] = 0;
                    std::ffi::CStr::from_ptr(buf.as_ptr())
                }
                .to_string_lossy()
                .trim_end()
                .to_string();
                if !s.is_empty() {
                    names.push(s);
                }
            }
        }
        let cur = if names.is_empty() {
            -1
        } else {
            h.dispatch(3, 0, 0, std::ptr::null_mut(), 0.0) as i32
        };
        (names, cur)
    };
    // v62: apply the saved program on the FRESH instance, before any
    // parameter seeding. The plugin says where it landed: a refusal keeps its
    // own program. (v1890: asked, because effSetProgram may answer 0.)
    let saved_program = patch.and_then(|p| usize::try_from(p.program?).ok());
    let program0 = match saved_program.filter(|w| *w < h.program_count()) {
        Some(want) => {
            h.dispatch(2, 0, want as isize, std::ptr::null_mut(), 0.0);
            if programs.is_empty() { -1 } else { h.dispatch(3, 0, 0, std::ptr::null_mut(), 0.0) as i32 }
        }
        None => program0,
    };
    if let Some(p) = patch.filter(|p| !p.chunk.is_empty()) {
        inst.set_chunk(false, &p.chunk); // the answer means nothing: JUCE says 0
    }
    let params_obj: Arc<dyn PluginParameters> = inst.get_parameter_object();
    let n = (info.parameters.max(0) as usize).min(VST_MAX_PARAMS);
    let descs: Vec<VstParamDesc> = (0..n)
        .map(|i| {
            let name = params_obj.get_parameter_name(i as i32);
            VstParamDesc {
                id: i as u32,
                name: if name.trim().is_empty() {
                    format!("Param {}", i + 1)
                } else {
                    name
                },
                default: params_obj.get_parameter(i as i32),
                writable: true,
                program_change: false,
                // v74: VST2 declares no units/steps in the vendored
                // wrapper — honest plain knob via identity defaults.
                ..Default::default()
            }
        })
        .collect();
    let params = VstParams::reporting(&descs, reports);
    lap("descs scan", &mut last);
    apply_saved(&params, &descs, saved);
    // v33: a FRESH open writes NOTHING back — the mirror above is seeded
    // from the plugin's own current values (the v17 doctrine VST3 already
    // follows: seed from state, never re-plug the plugin's own face). The
    // write-back loop only runs on a RESTORE, and only for saved values:
    // for yabridge plugins every setParameter crosses the Wine boundary,
    // so the unconditional pass was pure open-time tax (and a silence trap
    // for plugins whose "current value" readouts are lies).
    if saved.is_some() {
        for (k, d) in descs.iter().enumerate() {
            // v1890: a restored patch already holds its values; writing a preset
            // selector again would load the factory version over it.
            let held = patch.is_some() && (params.get(k) - d.default).abs() < 1e-6;
            if d.writable && !held {
                params_obj.set_parameter(d.id as i32, params.get(k));
            }
        }
    }
    lap("handle+assemble", &mut last);
    if trace {
        eprintln!(
            "[open-trace] TOTAL VST2 {} : {} ms",
            info.name,
            t0.elapsed().as_millis()
        );
    }
    Ok(assemble(
        info.name,
        RtParts {
            spec: (path.to_path_buf(), VstKind::V2),
            plugin_id: None,
            backend: Backend::V2(RtBackend(inst)),
            v2_bufs: Some(bufs),
            params_obj: Some(params_obj),
            v3_bufs: None,
            control: None,
            live_editor: None,
            preset_ctl: None,
            sc_channels: 0, // v261: VST2 has no standardized SC bus model
            programs,
            program0,
            program_param: None,
            note_tuning: false,
            notes_rx: None,
            v2_time: Some(v2_time),
            // v710: AEffect.initialDelay (the VST2 latency report).
            latency: info.initial_delay.max(0) as u32,
        },
        params,
        descs,
        has_editor,
        vst2,
        None,
        // v297: VST2 has no norm-addressable label formatter (effGetParam-
        // Display reads the CURRENT value only), so no bend-cell detection.
        None,
    ))
}

fn plugin_name(path: &Path) -> String {
    base_label(path)
}

impl RtStageEntry {
    /// Plugin display name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether the plugin advertises a custom editor GUI.
    pub fn has_editor(&self) -> bool {
        self.has_editor
    }

    /// VST2 editor dispatch handle (`None` for VST3 — see docs/PLUGINS.md).
    pub fn vst2_handle(&self) -> Option<Vst2Handle> {
        self.vst2
    }

    /// v60: switch the LIVE instance to factory program `index`. VST2:
    /// the `ChangePreset` dispatch rides the vst2-gui thread, the same
    /// thread (and same call shape) the plugin's own editor uses, so no
    /// new thread-affinity class is opened. v66 VST3: writes the
    /// program-change cell through the parameter mirror (relayed by
    /// poll_params to the processor; see `program_param`). Every other
    /// format and every dead/parked entry (v42 firewall) returns false
    /// without touching the library.
    pub fn select_program(&self, index: usize) -> bool {
        if self.dead.load(Ordering::Relaxed) || index >= self.programs.len() {
            return false;
        }
        // v66: VST3 — the program-change parameter rides the EXISTING
        // parameter mirror: this write bumps its generation, and
        // poll_params relays it into the runner's ring as a
        // ProcessData.inputParameterChanges point on the next RT block.
        // No new thread-affinity class (params.set is the ordinary UI
        // param path), and the mirror is also what refresh_program reads
        // and where the shadow editor's own program edits land.
        if let Some(k) = self.program_param {
            let n = (self.programs.len() - 1).max(1) as f32;
            self.params.set(k, index as f32 / n);
            self.program.store(index as i32, Ordering::Relaxed);
            return true;
        }
        let Some(h) = self.vst2 else {
            return false;
        };
        let addr = h.as_usize();
        // Never call from a GUI job (would wait on the blocked thread);
        // UI/pins only — the same contract as every `on_gui_thread` user.
        match on_gui_thread(move || Vst2Handle::from_addr(addr).dispatch(2, 0, index as isize, std::ptr::null_mut(), 0.0))
        {
            // Plugins answer with the program they actually switched to
            // (>= 0); -1 / Err = refused. Adopt the plugin's verdict.
            Ok(r) if r >= 0 => {
                self.program.store(r as i32, Ordering::Relaxed);
                true
            }
            _ => false,
        }
    }

    /// v62: re-read the plugin's CURRENT program into the snapshot (VST2
    /// only: dispatch #3 on the vst2-gui thread). This is how a program
    /// the plugin changed inside its own editor reaches the host combo —
    /// and what the save-time capture then persists. Blocking on the
    /// GUI-thread hop like [`Self::select_program`]; UI/pins only, and
    /// the PARAMETERS window throttles it (~1 s) while it is open.
    pub fn refresh_program(&self) {
        if self.dead.load(Ordering::Relaxed) || self.programs.is_empty() {
            return;
        }
        // v66: VST3 — read the wired mirror cell. That cell is written by
        // the combo (select_program) AND by the shadow editor's relay
        // (route_param_edits3 → VstParams::set → apply_snapshot), so this
        // read adopts editor-side program changes exactly like the v62
        // VST2 dispatch read adopts plugin-editor changes.
        if let Some(k) = self.program_param {
            // v119: read through the SHARED guarded mapping instead of
            // inline f32 math. The old code scaled by (len-1) unguarded:
            // a single-program plugin made the clamp chain degenerate,
            // and a NaN mirror cell (VstParams::set's clamp is
            // NaN-preserving) turned the expression into `NaN as i32` —
            // a UB-class FP-int cast. norm_to_program maps count<2 and
            // non-finite input to program 0 and is what the open/
            // snapshot path already uses, so this read now agrees with
            // its writers in every case (pins v119_*).
            let idx = norm_to_program(self.params.get(k) as f64, self.programs.len());
            self.program.store(idx, Ordering::Relaxed);
            return;
        }
        let Some(h) = self.vst2 else {
            return;
        };
        let addr = h.as_usize();
        match on_gui_thread(move || {
            Vst2Handle::from_addr(addr).dispatch(3, 0, 0, std::ptr::null_mut(), 0.0)
        }) {
            // Same doctrine as select_program: adopt only a real answer.
            Ok(r) if r >= 0 => self.program.store(r as i32, Ordering::Relaxed),
            _ => {}
        }
    }

    /// Plugin file path this entry was loaded from.
    pub fn path(&self) -> &std::path::Path {
        &self.spec.0
    }

    /// (Path, kind) this entry was loaded from.
    pub fn spec(&self) -> &(PathBuf, VstKind) {
        &self.spec
    }

    /// Slider descriptors (UI).
    pub fn descs(&self) -> &[VstParamDesc] {
        &self.descs
    }

    /// Shared parameter cell (slider positions read from here).
    pub fn params(&self) -> &Arc<VstParams> {
        &self.params
    }

    /// Which plugin generation this entry hosts.
    pub fn kind(&self) -> VstKind {
        self.spec.1
    }

    /// Open this VST3 plugin's own editor window on the SOUNDING instance
    /// (v1530): sample previews, on-screen keyboards and preset loads inside
    /// the window are heard on the track. Knob edits also land in the
    /// parameter cells, the same path a slider move takes.
    pub fn open_vst3_editor(
        &self,
        _sample_rate: u32,
        title: &str,
    ) -> Result<crate::vstedit::EditorWindow, String> {
        if !matches!(self.spec.1, VstKind::V3) {
            return Err("not a VST3 plugin".into());
        }
        if !self.has_editor {
            return Err("plugin advertises no editor window".into());
        }
        let path = self.spec.0.to_string_lossy().into_owned();
        let ids: Vec<u32> = self.descs.iter().map(|d| d.id).collect();
        // v24: cell-order writability, so the model-sync never pushes a
        // read-only readout (meter / gain-reduction) back into the sound.
        let writable: Vec<bool> = self.descs.iter().map(|d| d.writable).collect();
        // v85: the caller's composed identity names the container (was
        // the bare plugin name — the same plugin on two tracks produced
        // two identically-titled windows).
        let title = if title.is_empty() {
            self.name.clone()
        } else {
            title.to_string()
        };
        let me = self.me.upgrade().ok_or("plugin is shutting down")?;
        crate::vstedit::open_vst3_editor(&path, &title, me, ids, writable, self.params.clone())
    }

    /// Lend the editor handle to the GUI thread (one window per instance).
    pub(crate) fn take_live_editor(&self) -> Option<vst3_host::LiveEditor> {
        let editor = self.live_editor.lock().unwrap().take();
        if editor.is_some() {
            self.editor_open.store(true, Ordering::Relaxed);
        }
        editor
    }

    pub(crate) fn return_live_editor(&self, editor: vst3_host::LiveEditor) {
        self.editor_open.store(false, Ordering::Relaxed);
        *self.live_editor.lock().unwrap() = Some(editor);
    }

    /// The editor window harvested a newer state of THIS instance.
    pub(crate) fn set_chunk(&self, chunk: Option<Vec<u8>>) {
        *self.editor_state.lock().unwrap() = chunk;
    }

    /// UI side: update one parameter (normalized) and push it to the
    /// plugin (VST3 via the command ring; VST2 via the atomics the audio
    /// thread polls).
    pub fn set_param(&self, index: usize, value: f32) {
        self.params.set(index, value);
        if let Some(d) = self.descs.get(index) {
            let mut guard = self.control.lock().unwrap();
            if let Some(c) = guard.as_mut() {
                c.set_parameter(d.id, value.clamp(0.0, 1.0) as f64);
            }
        }
    }

    /// v0.11 R5 automation write: same effect as [`Self::set_param`] but
    /// NEVER blocks -- safe to call from the realtime thread. The atomic
    /// param mirror (which VST2's audio path polls directly) always takes
    /// the value; the VST3 controller push rides `try_lock`, and a lock
    /// contention just means the next write wins.
    pub fn set_param_rt(&self, index: usize, value: f32) {
        self.params.drive(index, value);
        if let Some(d) = self.descs.get(index) {
            if let Ok(mut guard) = self.control.try_lock() {
                if let Some(c) = guard.as_mut() {
                    c.set_parameter(d.id, value.clamp(0.0, 1.0) as f64);
                }
            }
        }
    }

    /// Feed one channel voice message (raw status byte with channel low
    /// nibble). Audio thread only — same contract as [`Self::process`];
    /// the message lands at the CURRENT input edge: the exact sample the
    /// next fed audio reaches it (v33; used to be "start of the next
    /// internal block", which smeared fast retriggers).
    fn feed_midi(&self, msg: [u8; 3]) {
        // v42: parked bridge — stop queueing messages into a dead library.
        if self.dead.load(Ordering::Relaxed) {
            return;
        }
        // SAFETY: audio-thread-only access to `state` (see `flush`).
        let s = unsafe { &mut *self.state.get() };
        Self::queue(s, msg, s.abs_fed);
    }

    /// Queue one message, counting (never silently swallowing) overflow.
    fn queue(s: &mut RtState, msg: [u8; 3], pos: i64) {
        // v103: ONE choke point for every feed (feed_midi, process_with_midi
        // — pattern render, live port, audition copies, offline export), so
        // the bend-currency translation cannot drift per call site. v242
        // (card t_48ccb303): the law ITSELF has one home too — BendMirror::
        // apply (see the law docs on the struct), shared with
        // claphost::queue_msg; the false-return below keeps this twin's
        // historic counted-then-stop burst behavior exactly.
        let RtState {
            bend,
            pending_midi,
            midi_drops,
            ..
        } = s;
        bend.apply(msg, |m| {
            if pending_midi.len() >= MIDI_QUEUE_CAP {
                midi_drops.fetch_add(1, Ordering::Relaxed);
                false
            } else {
                pending_midi.push(QueuedMidi::new(m, pos));
                true
            }
        });
    }

    /// Note on (channel 0-15). Audio thread only.
    pub fn note_on(&self, ch: u8, note: u8, vel: u8) {
        self.feed_midi([0x90 | ch & 0x0F, note & 0x7F, vel.clamp(1, 127)]);
    }

    /// Note off (channel 0-15). Audio thread only.
    pub fn note_off(&self, ch: u8, note: u8) {
        self.feed_midi([0x80 | ch & 0x0F, note & 0x7F, 0]);
    }

    /// Control change (channel 0-15). Audio thread only.
    pub fn cc(&self, ch: u8, ctl: u8, val: u8) {
        self.feed_midi([0xB0 | ch & 0x0F, ctl & 0x7F, val & 0x7F]);
    }

    /// Channel pressure (0-127) — the pattern's expression lane. VST3
    /// delivery maps it to ChannelAftertouch; VST2 plugins take the raw
    /// 0xD0 message directly.
    pub fn press(&self, ch: u8, val: u8) {
        self.feed_midi([0xD0 | ch & 0x0F, val & 0x7F, 0]);
    }

    /// Arm an instance release. Don't queue panic CCs before we know the
    /// note-ons sharing the next actual plugin block.
    pub fn all_notes_off(&self) {
        let s = unsafe { &mut *self.state.get() };
        s.release.armed = true;
    }

    /// Drop all buffered audio. Audio thread only (called from the engine's
    /// seek handling).
    pub fn flush(&self) {
        // SAFETY: `process`/`flush` are only ever called from the audio
        // thread, so no other thread holds a reference into `state`.
        let s = unsafe { &mut *self.state.get() };
        s.in_ring.clear();
        s.out_ring.clear();
        s.echo.clear();
        s.pending_midi.clear();
        s.deliver.clear();
        s.notes.clear();
        s.midi_retries = 0;
        // v297: the queued wheel values never reached the plugin, so its
        // per-channel wheel state is unknown — drop the dedup memory.
        s.bend.reset_wheel();
        // The sample clock restarts with the audio: pending positions were
        // relative to it, and there are none left.
        s.abs_fed = 0;
        s.abs_processed = 0;
    }

    /// Process one engine block: mono in, mono out, internally chunked to
    /// [`VST_BLOCK`]. Audio thread only.
    ///
    /// v42: this is the firewall boundary for the RT thread. A plugin that
    /// throws (dead bridge) is caught here, PARKED, and bypassed from the
    /// next block on — the DAW never dies with the user's session because a
    /// wine host hiccupped.
    pub fn process(&self, input: &[f32], output: &mut [f32]) {
        self.process_sc(input, &[], output);
    }

    /// v261: `process` with a side-chain feed (docs/SIDECHAIN.md §
    /// Hosted plugin side-chain bus). `sc` is the mono key aligned to `input`'s block window;
    /// entries whose open() detected NO side-chain bus ignore it.
    pub fn process_sc(&self, input: &[f32], sc: &[f32], output: &mut [f32]) {
        use crate::ffiguard;
        if self.dead.load(Ordering::Relaxed) {
            let n = input.len().min(output.len());
            output[..n].copy_from_slice(&input[..n]);
            return;
        }
        if let Err(e) = ffiguard::guarded(|| self.process_inner(input, output, sc)) {
            self.dead.store(true, Ordering::Relaxed);
            eprintln!(
                "[slooper] plugin threw during process (bridge lost?): {e} — \u{201c}{}\u{201d} bypassed; remove and re-add it to restore sound",
                self.name
            );
            output.fill(0.0);
        }
    }

    /// Test-only: read the plugin's OWN state stream (VST3). Same
    /// exclusive-access contract as `process` — the caller must be the
    /// sole driver of this entry (fixture pins are; the fresh-open path
    /// has no RT thread). This is what lets a pin prove a program change
    /// reached the LIBRARY rather than only the host mirror: the fixture
    /// encodes its program in getState.
    /// Test-only (v103): raw dispatcher call on a VST2 entry — the w6
    /// fixture's private probe opcodes (9000..) read its MIDI observer.
    #[cfg(test)]
    pub(crate) fn v2_probe(&self, opcode: i32) -> isize {
        match self.vst2 {
            Some(h) => h.dispatch(opcode, 0, 0, std::ptr::null_mut(), 0.0),
            None => -1,
        }
    }

    #[cfg(test)]
    pub fn save_state(&self) -> Result<Vec<u8>, String> {
        // SAFETY: `#[cfg(test)]` + caller-owns-entry contract (above);
        // identical discipline to `process_inner`'s borrow.
        let s = unsafe { &mut *self.state.get() };
        match &mut s.backend {
            Backend::V3(rt) => rt.0.plugin().save_state().map_err(|e| e.to_string()),
            Backend::V2(_) => Err("save_state probe is VST3-only".into()),
        }
    }

    fn process_inner(&self, input: &[f32], output: &mut [f32], sc: &[f32]) {
        // SAFETY: audio-thread-only access to `state` (see `flush`).
        let s = unsafe { &mut *self.state.get() };
        let n = input.len().min(output.len());

        self.poll_params(s);
        let shown = s.shown();
        s.notes.drop_untaken(shown);

        // Whole-block ring moves (v16 pipeline pass): no per-sample
        // push/pop/unwrap on the audio thread anymore.
        let dropped = s.in_ring.push_slice(&input[..n]);
        s.echo.push_slice(&input[..n]);
        s.abs_fed += n as i64;
        if dropped > 0 {
            // History-consistent echo trim: the old code popped the echo in
            // lockstep with in-ring overflow.
            s.echo.drop_front(dropped);
        }

        while s.in_ring.len() >= VST_BLOCK {
            s.in_ring.drain_into(&mut s.stage_l);
            // v261: stage this block's side-chain window: the sc slice is
            // aligned to THIS call's input at positions
            // [abs_fed - n, abs_fed), so the block starting at
            // abs_processed reads sc[abs_processed - fed_start ..]. Ring
            // startup (rel < 0) or exhaustion feeds silence — never stale.
            if s.sc_channels > 0 {
                let rel = s.abs_processed - (s.abs_fed - n as i64);
                for (i, v) in s.stage_sc[..VST_BLOCK].iter_mut().enumerate() {
                    let k = rel + i as i64;
                    *v = if k >= 0 && (k as usize) < sc.len() {
                        sc[k as usize]
                    } else {
                        0.0
                    };
                }
            }
            s.stage_ol.fill(0.0);
            // v103: adopt a control-thread range change and announce it
            // eagerly on ch0 at the block head (first block after load =
            // the "on init" burst; later diffs = the "on change" burst).
            // Other channels re-announce reactively on their next bend
            // (queue hook — the mask reset here is what arms that). v242
            // (card t_48ccb303): the law is the single home BendMirror::
            // adopt; the false-return keeps this twin's historic stop-with-
            // out-counting overflow behavior.
            let bpos = s.abs_processed;
            let adopted: Option<u8>;
            {
                let RtState {
                    bend,
                    pending_midi,
                    ..
                } = s;
                adopted = bend.adopt(|m| {
                    if pending_midi.len() >= MIDI_QUEUE_CAP {
                        false
                    } else {
                        pending_midi.push(QueuedMidi::new(m, bpos));
                        true
                    }
                });
            }
            // v297: drive the plugin's own bend-range cell with the range
            // just adopted (RT-safe: atomic mirror + try_lock push).
            if let (Some(r), Some(cell)) = (adopted, self.bend_cell) {
                self.set_param_rt(cell.index, cell.norm_for(r as f32));
            }
            // v33: deliver this block's due events FIRST — with their true
            // offset inside this block (see `deliver_midi`) — then render.
            self.deliver_midi(s);
            // v520: this internal block's host transport (the call's pushed
            // snapshot advanced to the block start — same alignment law as
            // the side-chain window above).
            self.apply_transport(s, s.abs_processed - (s.abs_fed - n as i64));
            self.process_block(s);
            s.notes.collect(s.abs_processed);
            s.abs_processed += VST_BLOCK as i64;
            let got = s.stage_ol.len().min(VST_BLOCK);
            s.out_ring.push_slice(&s.stage_ol[..got]);
        }

        // Drain output; while the plugin has produced nothing (startup,
        // seek, latency window) the echo carries the dry signal through —
        // exactly the old per-sample rule, now per chunk.
        let mut off = 0usize;
        while off < n {
            let got = s.out_ring.drain_into(&mut output[off..n]);
            if got > 0 {
                off += got;
                continue;
            }
            let got = s.echo.drain_into(&mut output[off..n]);
            if got == 0 {
                break;
            }
            off += got;
        }
        if off < n {
            output[off..n].fill(0.0);
        }
    }

    /// Process one engine block, stamping `events` (per-slice sample
    /// offsets, ascending) into the same sample-accurate queue — one call
    /// per engine block replaces the old per-event split across tiny
    /// `process` slices, and every message reaches the plugin with its
    /// true `delta_frames`. Audio thread only.
    pub fn process_with_midi(
        &self,
        input: &[f32],
        output: &mut [f32],
        events: &[(usize, [u8; 3])],
    ) {
        // SAFETY: audio-thread-only access to `state` (see `flush`).
        {
            let s = unsafe { &mut *self.state.get() };
            let base = s.abs_fed;
            for (off, m) in events {
                Self::queue(s, *m, base + *off as i64);
            }
        }
        self.process(input, output);
    }

    /// Messages dropped on queue/ring overflow since load. The RT path is
    /// structurally drop-free below `MIDI_QUEUE_CAP` while the control ring
    /// stays reachable; v227 adds one more COUNTED case — a re-queued run
    /// whose retry budget (`MIDI_RETRY_MAX`) expired. This counter exists
    /// so a regression can never hide.
    pub fn midi_drops(&self) -> u64 {
        self.midi_drops.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Hand this internal block's due channel-voice messages to the plugin,
    /// each with its true offset (`delta_frames` / `send_midi_at`) inside
    /// the block about to render. VST2 gets raw `api::Events` — ONE call
    /// per block whose flexible pointer array spans EVERY due event
    /// (v115); VST3 goes through the runner's command ring (pushes never
    /// block; a full ring is COUNTED).
    fn deliver_midi(&self, s: &mut RtState) {
        if s.pending_midi.is_empty() && !s.release.armed {
            return;
        }
        let start = s.abs_processed;
        let end = start + VST_BLOCK as i64;
        // v242 (card t_48ccb303): the one-pass partition (due → `deliver`,
        // fed order; rest stays queued, fed order) plus the stable position
        // sort live in the SINGLE home `partition_due`, shared with
        // claphost::fill_events — no alloc, no realloc on the RT thread
        // (the field is cleared, never destroyed: v141 no-churn law).
        partition_due(&mut s.pending_midi, &mut s.deliver, end);
        if s.deliver.is_empty() && !s.release.armed {
            return;
        }
        // Destructure so the delivery loops below may touch `deliver`,
        // `ev_pool`, `ev_batch` and `backend` as disjoint fields at once.
        let RtState {
            deliver,
            pending_midi,
            ev_pool,
            ev_batch,
            backend,
            midi_drops,
            midi_retries,
            release,
            ..
        } = s;
        if matches!(backend, Backend::V3(_)) {
            // v227 (card t_4a538e7e): NEVER block here — this is the RT audio
            // thread. Every other RT-side site on this mutex already rides
            // try_lock (`poll_params`, `set_param_rt`); the old blocking wait
            // stayed µs-long only while the UI holder was never preempted
            // mid-hold — under SCHED_FIFO a single priority inversion parked
            // the audio callback for a full timeslice. Losing the race
            // re-queues this block's due run (absolute positions kept — the
            // send loop's delta clamp lands it at sample 0 of the NEXT
            // block: one block late, never lost) under the bounded retry
            // budget of `deliver_contention`; drops are counted only when
            // that budget expires. Covers WouldBlock AND Poisoned — a
            // poisoned ring gets the same bounded, counted treatment.
            if let Ok(mut g) = self.control.try_lock() {
                *midi_retries = 0;
                if let Some(c) = g.as_mut() {
                    use vst3_host::midi::MidiEvent;
                    release.prepend(deliver, start, self.note_tuning);
                    // v401 (card t_8497ae2e): per-note tuning prefix state. The
                    // EDO pass places a kind-8 carrier `[0xF5, lsb, msb]`
                    // (residual) / `[TUNE_KEY]` (physical key) immediately
                    // before the note message they belong to; they are
                    // consumed here and never reach the plugin as MIDI.
                    let mut tune_pend: Option<f32> = None;
                    let mut key_pend: Option<u8> = None;
                    for q in deliver.iter() {
                        let delta = (q.pos - start).clamp(0, VST_BLOCK as i64 - 1) as i32;
                        match q.m[0] {
                            0xF5 => {
                                tune_pend = Some(crate::audio::tune_st(q.m[1], q.m[2]) as f32);
                                continue;
                            }
                            crate::audio::TUNE_KEY => {
                                key_pend = Some(q.m[1] & 0x7F);
                                continue;
                            }
                            crate::audio::TUNE_PANIC => {
                                if !c.note_off_all_tuned() {
                                    midi_drops.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                }
                                continue;
                            }
                            _ => {}
                        }
                        let ch = MIDI_CHANNELS[(q.m[0] & 0x0F) as usize];
                        let (d1, d2) = (q.m[1], q.m[2]);
                        let slot = |key: u8| ((q.m[0] & 0x0F) as u16) * 128 + key as u16;
                        // Tuned voices are tracked by exact note id in the
                        // runner. Do not also track their remapped wire key.
                        let ordinary = key_pend.is_none();
                        let ok = match q.m[0] & 0xF0 {
                            0x90 if d2 > 0 => match key_pend.take() {
                                // Tuned voice: note-on + its own tuning expression.
                                Some(key) => c.note_on_tuned_at(
                                    ch,
                                    d1,
                                    d2,
                                    slot(key),
                                    0.5 + (tune_pend.take().unwrap_or(0.0) / 240.0) as f64,
                                    delta,
                                ),
                                None => c.send_midi_at(
                                    MidiEvent::NoteOn {
                                        channel: ch,
                                        note: d1,
                                        velocity: d2,
                                    },
                                    delta,
                                ),
                            },
                            0x80 | 0x90 => match key_pend.take() {
                                Some(key) => c.note_off_tuned_at(slot(key), delta),
                                // Unmarked off (12-EDO passthrough): a voice
                                // started tuned under an earlier N releases by
                                // its physical key (== sounded key at N=12);
                                // an empty token is ignored by the runner.
                                None => {
                                    let t = !self.note_tuning
                                        || c.note_off_tuned_at(slot(d1), delta);
                                    c.send_midi_at(
                                        MidiEvent::NoteOff {
                                            channel: ch,
                                            note: d1,
                                            velocity: d2,
                                        },
                                        delta,
                                    ) && t
                                }
                            },
                            0xB0 => c.send_midi_at(
                                MidiEvent::ControlChange {
                                    channel: ch,
                                    controller: d1,
                                    value: d2,
                                },
                                delta,
                            ),
                            0xC0 => c.send_midi_at(
                                MidiEvent::ProgramChange {
                                    channel: ch,
                                    program: d1,
                                },
                                delta,
                            ),
                            0xD0 => c.send_midi_at(
                                MidiEvent::ChannelAftertouch {
                                    channel: ch,
                                    pressure: d1,
                                },
                                delta,
                            ),
                            0xA0 => c.send_midi_at(
                                MidiEvent::PolyAftertouch {
                                    note: d1,
                                    pressure: d2,
                                    channel: ch,
                                },
                                delta,
                            ),
                            0xE0 => c.send_midi_at(
                                MidiEvent::PitchBend {
                                    channel: ch,
                                    value: ((d2 as u16) << 7) | (d1 as u16),
                                },
                                delta,
                            ),
                            _ => true,
                        };
                        if !ok {
                            midi_drops.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        } else if ordinary {
                            release.observe(q.m);
                        }
                    }
                }
            } else {
                Self::deliver_contention(
                    pending_midi,
                    deliver,
                    midi_drops,
                    midi_retries,
                );
            }
            return;
        }
        // VST2: ONE `processEvents` call per audio block carrying EVERY due
        // event (v37 R4). The old path looped the fixed 2-slot `api::Events`
        // and called processEvents multiple times per block; the VST2 spec
        // allows exactly one, and plugins that REPLACE the queue on each
        // call silently dropped the first batch — losing a note-on left a
        // dead note, losing a note-off left one ringing forever ("no
        // sustain, every note the same short blip"). The VST2 flexible
        // array pattern: header + N pointers laid out like `api::Events`.
        // v115: deliver the ENTIRE due batch in a single flexible array.
        if let Backend::V2(inst) = backend {
            use vst2::{api, plugin::Plugin};
            release.prepend(deliver, start, false);
            let n = deliver.len();
            if n == 0 {
                return;
            }
            // Header mirror: layout-identical to `api::Events`' prefix
            // (num_events i32 + C pad + isize reserved = 16 bytes, 8-
            // aligned — i.e. exactly two pointer slots of the buffer).
            #[repr(C)]
            struct EvHead {
                num_events: i32,
                _pad: [u8; 4],
                _reserved: isize,
            }
            const _: () = assert!(
                std::mem::size_of::<EvHead>() == 2 * std::mem::size_of::<*mut ()>()
                    && std::mem::align_of::<EvHead>() == std::mem::align_of::<*mut ()>()
            );
            let base = ev_batch.as_mut_ptr();
            {
                // SAFETY: `base` is 8-aligned with >= 4 slots; EvHead is
                // asserted to be exactly two aligned pointer slots wide.
                let head = unsafe { &mut *(base as *mut EvHead) };
                head.num_events = n as i32;
                head._pad = [0; 4];
                head._reserved = 0;
            }
            for (k, q) in deliver.iter().enumerate() {
                let delta = (q.pos - start).clamp(0, VST_BLOCK as i64 - 1);
                let me = api::MidiEvent {
                    event_type: api::EventType::Midi,
                    byte_size: std::mem::size_of::<api::MidiEvent>() as i32,
                    delta_frames: delta as i32,
                    flags: 0,
                    note_length: 0,
                    note_offset: 0,
                    midi_data: [q.m[0], q.m[1], q.m[2]],
                    _midi_reserved: 0,
                    detune: 0,
                    note_off_velocity: 0,
                    _reserved1: 0,
                    _reserved2: 0,
                };
                // Identical layout — the crate's own transmute idiom.
                let mut raw: api::Event = unsafe { std::mem::transmute(me) };
                raw.event_type = api::EventType::Midi;
                ev_pool[k] = raw;
                // SAFETY: the fixed buffer holds >= 2 + n slots.
                unsafe { std::ptr::write(base.add(2 + k), &mut ev_pool[k]) }
                release.observe(q.m);
            }
            // `ev_batch`'s prefix is layout-identical to `api::Events`
            // with the trailing pointer array enlarged to n — exactly
            // what the VST2 spec prescribes for >2 events.
            let events = unsafe { &*(base as *const api::Events) };
            inst.0.process_events(events);
        }
    }

    /// v227 (card t_4a538e7e): contention policy for the VST3 command-ring
    /// producer end — `deliver_midi` tried try_lock, lost, and hands us this
    /// block's due run. Push it back at the HEAD of `pending` with its
    /// ABSOLUTE positions intact: order-safe by construction, because every
    /// delivered pos is below the block end and every kept pos is at or
    /// above it, so deliver+kept stays non-decreasing (the feed-order
    /// invariant the partition and the stable sort rely on). The send loop's
    /// delta clamp lands the deferred run at sample 0 of the next block —
    /// one block late, never lost. Inside the budget `midi_drops` stays
    /// untouched (a preempted UI holder clears within a block or two); past
    /// `MIDI_RETRY_MAX` the run is COUNTED and cleared, so a permanently
    /// poisoned/retired lock cannot pin stale events onto the RT queue
    /// forever. swap+append keeps both Vec fields alive across the re-queue
    /// (v141 no-churn law: a staging field is never destroyed; growth
    /// amortizes to the watermark exactly like `push_q`).
    fn deliver_contention(
        pending: &mut Vec<QueuedMidi>,
        deliver: &mut Vec<QueuedMidi>,
        drops: &AtomicU64,
        retries: &mut u32,
    ) {
        *retries += 1;
        if *retries > MIDI_RETRY_MAX {
            for _ in deliver.iter() {
                drops.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            deliver.clear();
            *retries = 0;
        } else {
            std::mem::swap(pending, deliver);
            pending.append(deliver);
        }
    }

    /// v520: hand the plugin this internal block's host transport. VST2:
    /// publish to the `getTime` cell. VST3: diff-push through the runner's
    /// command ring (`try_lock` ONLY — the v227 RT rule; a lost race just
    /// retries next block). No pushed transport = untouched historic path.
    fn apply_transport(&self, s: &mut RtState, rel: i64) {
        let Some(base) = s.tp else {
            return;
        };
        let t = base.at_rel(rel);
        match &s.backend {
            Backend::V2(_) => {
                if let Some(cell) = &s.v2_time {
                    cell.store(&t);
                }
            }
            Backend::V3(_) => {
                if let Ok(mut g) = self.control.try_lock() {
                    if let Some(ctl) = g.as_mut() {
                        s.v3_sent.push(ctl, &t);
                    }
                }
            }
        }
    }

    /// One VST_BLOCK-sized plugin call; the mono result lands in
    /// `stage_ol` (downmixed from the plugin's output bus). On error the
    /// block passes silence (and `errors` accumulates for diagnostics).
    /// v33: event delivery moved to `process` — the due-events pass runs
    /// against the block's start position, before this call.
    fn process_block(&self, s: &mut RtState) {
        match &mut s.backend {
            Backend::V3(runner) => {
                let mut ok = false;
                if let Some(bufs) = s.v3_bufs.as_mut() {
                    // v261: with a SideChain bus, input channels are
                    // [main.. | sc..]: mains keep the historic mono
                    // fan-out, SC channels take the staged key (mono
                    // duplicated across the SC bus's channels).
                    let base = (bufs.inputs.len() - s.sc_channels)
                        .min(bufs.inputs.len());
                    for (j, ch) in bufs.inputs.iter_mut().enumerate() {
                        if j < base {
                            ch.copy_from_slice(&s.stage_l);
                        } else {
                            let n = ch.len().min(VST_BLOCK);
                            ch.copy_from_slice(&s.stage_sc[..n]);
                        }
                    }
                    if runner.0.process(bufs).is_ok() && !bufs.outputs.is_empty() {
                        let n = VST_BLOCK;
                        if bufs.outputs.len() == 1 {
                            s.stage_ol.copy_from_slice(&bufs.outputs[0][..n]);
                        } else {
                            for i in 0..n {
                                s.stage_ol[i] = (bufs.outputs[0][i] + bufs.outputs[1][i]) * 0.5;
                            }
                        }
                        ok = true;
                    }
                }
                if !ok {
                    s.errors += 1;
                    s.stage_ol.fill(0.0);
                }
            }
            Backend::V2(inst) => {
                use vst2::plugin::Plugin;
                if let Some(bufs) = s.v2_bufs.as_mut() {
                    bufs.process(&s.stage_l, &mut s.stage_ol, |ab| inst.0.process(ab));
                } else {
                    s.errors += 1;
                    s.stage_ol.fill(0.0);
                }
            }
        }
    }

    /// VST2 pulls parameter changes on the audio thread through its
    /// parameter object; VST3 cell writes (the shadow-editor drain lands
    /// here, `vstedit::route_param_edits3` → `VstParams::set`) are RELAYED
    /// into the runner's command ring on this same thread — pre-v20 this
    /// function silently ignored VST3, so every editor gesture died at the
    /// mirror and the plugin GUI changed nothing audible. The ring mutex is
    /// `try_lock`ed (RT rule): the UI holds it for µs-long pushes, and on
    /// contention `seen_gen` stays stale so the NEXT block retries the diff
    /// (drops are impossible in steady state, and a full ring retries too).
    fn poll_params(&self, s: &mut RtState) {
        let gen = self.params.generation();
        if gen == s.seen_gen {
            return;
        }
        if let Some(po) = &s.params_obj {
            s.seen_gen = gen;
            for (k, desc) in self.descs.iter().enumerate() {
                if let Some(v) = self.params.pending(k) {
                    po.set_parameter(desc.id as i32, v);
                    self.params.mark_sent(k, v);
                }
            }
            return;
        }
        if matches!(s.backend, Backend::V3(_)) {
            if let Ok(mut g) = self.control.try_lock() {
                if let Some(c) = g.as_mut() {
                    let mut retry = false;
                    for (k, desc) in self.descs.iter().enumerate() {
                        if let Some(v) = self.params.pending(k) {
                            if c.set_parameter(desc.id, v as f64) {
                                self.params.mark_sent(k, v);
                            } else {
                                retry = true; // ring full: resend next block
                            }
                        }
                    }
                    if !retry {
                        s.seen_gen = gen;
                    }
                } else {
                    s.seen_gen = gen; // control retired: nothing to relay to
                }
            }
        } else {
            s.seen_gen = gen;
        }
    }
}

/// Minimal VST2 host: answers identity and (v520, card t_d2de8ad2) time
/// info from the engine's pushed transport (`V2Time`) — before v520 the
/// trait default (None) left every hosted VST2 at a fixed 120 BPM.
/// v2270: edits the plugin reports go to its open window's pump.
struct StubHost {
    time: Arc<V2Time>,
    reports: Arc<Reports>,
}

impl vst2::host::Host for StubHost {
    fn begin_edit(&self, index: i32) {
        self.reports.push(Report::Begin(index as u32));
    }

    fn automate(&self, index: i32, value: f32) {
        self.reports.push(Report::Value(index as u32, value as f64));
    }

    fn end_edit(&self, index: i32) {
        self.reports.push(Report::End(index as u32));
    }

    fn get_time_info(&self, _mask: i32) -> Option<vst2::api::TimeInfo> {
        self.time.read()
    }

    fn get_info(&self) -> (isize, String, String) {
        (
            1,
            String::from("slooper"),
            String::from(env!("CARGO_PKG_VERSION")),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// v74 (TS-002 R4): the pure VST3 metadata mapping. Steps come from
    /// the crate's gap-count convention, units from the kit's text table,
    /// and the label sampler abandons on ANY plugin refusal (half a label
    /// set is worse than a snapped knob) — with the single documented
    /// host-invented fallback, the two-state Off/On pair.
    #[test]
    fn v74_vst3_metadata_mapping() {
        use crate::fx::{SLOOPER_UNIT_DB, SLOOPER_UNIT_HZ, SLOOPER_UNIT_SECONDS};
        assert_eq!(unit_code_from_text(" Hz "), SLOOPER_UNIT_HZ);
        assert_eq!(unit_code_from_text("dB"), SLOOPER_UNIT_DB);
        assert_eq!(unit_code_from_text("seconds"), SLOOPER_UNIT_SECONDS);
        assert_eq!(unit_code_from_text("RoomSize"), 0, "unknown text stays 0");
        assert_eq!(vst3_steps_from_report(0), 0, "continuous");
        assert_eq!(vst3_steps_from_report(1), 2, "toggle: 1 gap = 2 values");
        assert_eq!(vst3_steps_from_report(2), 3, "three-way: 2 gaps");
        assert_eq!(v74_steps_cap_check(), (i32::MAX, 64), "runaway cap");
        let ok = sample_step_labels(3, false, |i| Some(format!(" l{i} ")));
        assert_eq!(ok, vec!["l0", "l1", "l2"], "labels trimmed");
        let bad = sample_step_labels(3, false, |i| {
            if i == 1 {
                None
            } else {
                Some("x".into())
            }
        });
        assert!(bad.is_empty(), "one refusal abandons sampling");
        let blank = sample_step_labels(2, false, |_| Some("   ".into()));
        assert!(blank.is_empty(), "whitespace-only text is a refusal");
        let tog = sample_step_labels(2, true, |_| None);
        assert_eq!(tog, vec!["Off", "On"], "toggle fallback");
        assert!(
            sample_step_labels(3, true, |_| None).is_empty(),
            "no invented labels beyond the toggle"
        );
        assert!(
            sample_step_labels(65, true, |_| Some("x".into())).is_empty(),
            "above the picker cap: no labels"
        );
        let mut p = vst3_host::parameters::Parameter {
            id: 41,
            name: "Cutoff".into(),
            value: 0.5,
            min: 0.0,
            max: 1.0,
            default: 0.5,
            unit: "Hz".into(),
            step_count: 3,
            can_automate: true,
            is_read_only: true,
            is_bypass: false,
            flags: VST3_K_IS_PROGRAM_CHANGE,
        };
        let d = desc_from_vst3_param(&p, vec![]);
        assert_eq!(d.unit, SLOOPER_UNIT_HZ);
        assert_eq!(d.unit_text, "Hz");
        assert_eq!(d.steps, 4, "3 gaps = 4 values");
        assert!(d.program_change);
        assert!(!d.writable, "read-only stays read-only");
        assert_eq!(
            (d.plain_min, d.plain_max),
            (0.0, 1.0),
            "VST3 keeps the plain range private — no invented engineering values"
        );
        p.is_read_only = false;
        p.flags = 0;
        let d2 = desc_from_vst3_param(&p, vec!["a".into(), "b".into()]);
        assert!(d2.writable && !d2.program_change);
        assert_eq!(d2.enum_labels, vec!["a", "b"], "labels ride through");
        assert!((step_center_norm(0, 4) - 0.125).abs() < 1e-6);
        assert!((step_center_norm(3, 4) - 0.875).abs() < 1e-6);
    }

    fn v74_steps_cap_check() -> (i32, u32) {
        (i32::MAX, vst3_steps_from_report(i32::MAX))
    }

    /// Test entries open as concrete VST stage entries; several tests
    /// (measure/note_on/field access) need the concrete type.
    fn rt(e: &Arc<dyn StageEntry>) -> &RtStageEntry {
        e.as_any()
            .downcast_ref::<RtStageEntry>()
            .expect("VST stage entry")
    }

    /// v17 regression: `open_v3` must NOT seed from reported `default_value`
    /// metadata or write params back on a fresh (unsaved) open. Dexed and
    /// JS80P advertise `Output`/level defaults of 0.0 while carrying their
    /// real init state in patch data — writing defaults into them silences
    /// the plugin at load. The mirror seeds from CURRENT values instead;
    /// this pins the constructor that makes that possible. (The audible
    /// half of the regression is guarded by `every_local_instrument_makes_sound`.)
    #[test]
    fn v17_with_values_seeds_live_state_not_defaults() {
        let descs = vec![
            VstParamDesc {
                id: 0,
                name: "Output".into(),
                default: 0.0, // the bogus metadata Dexed reports
                writable: true,
                program_change: false,
                ..Default::default()
            },
            VstParamDesc {
                id: 1,
                name: "Cutoff".into(),
                default: 0.0,
                writable: true,
                program_change: false,
                ..Default::default()
            },
        ];
        // Plugin's actual state on fresh load: full output, filter open.
        let p = VstParams::with_values(&descs, &[1.0, 0.8, 0.5]);
        assert_eq!(p.get(0), 1.0, "live value beats reported default");
        assert_eq!(p.get(1), 0.8);
        // Missing trailing values fall back to the descriptor default,
        // and out-of-range values clamp like `set` does.
        let q = VstParams::with_values(&descs, &[2.0]);
        assert_eq!(q.get(0), 1.0, "clamped");
        assert_eq!(q.get(1), 0.0, "falls back to default");
    }

    #[test]
    fn params_store_and_signal() {
        let descs = vec![
            VstParamDesc {
                id: 0,
                name: "a".into(),
                default: 0.25,
                writable: true,
                program_change: false,
                ..Default::default()
            },
            VstParamDesc {
                id: 1,
                name: "b".into(),
                default: 0.75,
                writable: true,
                program_change: false,
                ..Default::default()
            },
        ];
        let p = VstParams::new(&descs);
        assert_eq!(p.get(0), 0.25);
        assert_eq!(p.len(), 2);
        let g = p.generation();
        p.set(0, 0.5);
        assert_eq!(p.get(0), 0.5);
        assert_eq!(p.generation(), g + 1);
        p.set(0, 0.5); // no-op does not bump
        assert_eq!(p.generation(), g + 1);
        p.set(1, 9.0); // clamped
        assert_eq!(p.get(1), 1.0);
    }

    #[test]
    fn kinds_round_trip() {
        for k in [VstKind::V2, VstKind::V3] {
            assert_eq!(VstKind::parse(k.tag()), Some(k));
        }
        assert_eq!(VstKind::parse("LV2"), None);
    }

    /// v310 fixture dir: `<tmp>/sp-v310-<tag>-<pid>`; chained
    /// single-component joins (Windows mixed-separator rule).
    fn v310_fixture_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("sp-v310-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The committed CLAP fixture copied to `<dir>/v310fx.clap`.
    fn v310_put_clap(dir: &std::path::Path) -> std::path::PathBuf {
        let src = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("v270")
            .join(if cfg!(windows) { "v270-slow-win.clap" } else { "v270-slow.clap" });
        std::fs::create_dir_all(dir).unwrap();
        let dst = dir.join("v310fx.clap");
        std::fs::copy(&src, &dst).unwrap();
        dst
    }

    /// v310 (card t_5a939624): the SAME bundle reached through two scan
    /// roots (`/usr/lib64 -> lib` on the user's host) lists ONCE; the first
    /// root's verbatim path wins. Pre-fix: 2 rows for 1 plugin.
    #[cfg(unix)]
    #[test]
    fn v310_scan_symlinked_root_lists_bundle_once() {
        let base = v310_fixture_dir("sym");
        let real = base.join("lib").join("clap");
        v310_put_clap(&real);
        std::os::unix::fs::symlink(base.join("lib"), base.join("lib64")).unwrap();
        let alias = base.join("lib64").join("clap");
        // alias root listed FIRST: its verbatim path must be the one kept.
        let got = scan_with(&[alias.clone(), real.clone()], true);
        assert_eq!(got.len(), 1, "one bundle, two roots -> one row: {got:?}");
        assert!(got[0].path.starts_with(&alias), "first root wins: {:?}", got[0].path);
        // And a symlinked ENTRY inside a second root collapses onto its target.
        let linkdir = base.join("links");
        std::fs::create_dir_all(&linkdir).unwrap();
        std::os::unix::fs::symlink(real.join("v310fx.clap"), linkdir.join("alias.clap")).unwrap();
        let got2 = scan_with(&[real.clone(), linkdir.clone()], true);
        assert_eq!(got2.len(), 1, "symlinked entry collapses onto its target: {got2:?}");
        assert!(got2[0].path.starts_with(&real));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// v310, cross-OS twin (no symlink privilege needed): a root reached
    /// through a `sub/..` alias is the same directory — one row.
    #[test]
    fn v310_scan_aliased_root_lists_bundle_once() {
        let base = v310_fixture_dir("alias");
        let real = base.join("clap");
        v310_put_clap(&real);
        std::fs::create_dir_all(real.join("sub")).unwrap();
        let alias = real.join("sub").join("..");
        let got = scan_with(&[real.clone(), alias], true);
        assert_eq!(got.len(), 1, "aliased root must not double-list: {got:?}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// v310: GENUINELY distinct copies (different files) both stay listed.
    #[test]
    fn v310_scan_distinct_copies_both_kept() {
        let base = v310_fixture_dir("dist");
        v310_put_clap(&base.join("a"));
        v310_put_clap(&base.join("b"));
        let got = scan_with(&[base.join("a"), base.join("b")], true);
        assert_eq!(got.len(), 2, "two real copies stay distinguishable: {got:?}");
        assert_ne!(got[0].path, got[1].path);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn v990_scan_tolerates_junk_dirs() {
        // The scanner walks one level down. Give it only our own junk,
        // not the test runner's temp root, which may contain real plugins.
        let dir = w6_temp_dir("junk-scan");
        let nested = dir.join("notes");
        std::fs::create_dir(&nested).unwrap();
        std::fs::write(dir.join("README.txt"), b"not a plugin").unwrap();
        std::fs::write(nested.join("metadata.json"), b"{}").unwrap();

        let entries = scan(std::slice::from_ref(&dir));
        std::fs::remove_dir_all(dir).unwrap();
        assert!(entries.is_empty(), "junk-only scan returned plugins: {entries:?}");
    }

    /// v17 pin (Vitalium crash, host side): a `scan()` must NEVER create a
    /// second instance of a library this process already instantiated —
    /// the shared toolkit singletons (JUCE/DPF) do not survive it, and the
    /// old probe additionally DROPPED its instance (delete-while-active →
    /// use-after-free: 57 000 assertion failures per Rescan with Vitalium
    /// bound, then SIGSEGV). A re-scan of an unchanged, already-instantiated
    /// file must reuse the cached identity with ZERO new instantiations.
    #[test]
    fn v17_rescan_never_reinstantiate_live_library() {
        let home = crate::test_real_home();
        let src = std::path::PathBuf::from(format!("{home}/.vst/wolf-shaper-vst.so"));
        if !src.is_file() {
            eprintln!("skip: {} is not installed", src.display());
            return;
        }
        let dir = std::env::temp_dir().join(format!("sp-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let so = dir.join("wolf-shaper-vst.so");
        std::fs::copy(&src, &so).unwrap();

        let n0 = instantiation_count();
        let first = scan(std::slice::from_ref(&dir));
        assert_eq!(instantiation_count(), n0 + 1, "first scan probes once");
        let second = scan(std::slice::from_ref(&dir));
        assert_eq!(
            instantiation_count(),
            n0 + 1,
            "RE-scan of an unchanged, already-probed library must not instantiate again"
        );
        assert_eq!(first.len(), 1);
        assert_eq!(second.len(), 1);
        assert_eq!(first[0].name, second[0].name);
        assert_eq!(first[0].instrument, second[0].instrument);
        assert!(!second[0].instrument, "wolf-shaper is an effect");

        // The user's crash sequence: BIND (a live instance now exists),
        // then re-scan the folder. Before the fix the re-scan re-probed the
        // live library and dropped the probe mid-flight.
        let load = open(&so, VstKind::V2, 48_000, None).expect("open wolf-shaper");
        assert_eq!(instantiation_count(), n0 + 2, "the open instantiates once");
        let third = scan(std::slice::from_ref(&dir));
        assert_eq!(
            instantiation_count(),
            n0 + 2,
            "re-scan while the library is BOUND must not instantiate at all"
        );
        assert_eq!(third[0].name, first[0].name);
        std::mem::forget(load.entry); // probe rule: never drop plugin instances
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v17 pin (the exact user symptom): a Vitalium instance bound to a
    /// track keeps making sound ACROSS a folder re-scan. Pre-fix the scan
    /// deleted shared plugin state under the live instance (delete-while-
    /// active warnings, then death). Skips without the plugin.
    #[test]
    #[ignore = "slow-tier: plugin dlopen (hang class)"]
    fn v17_bound_instrument_survives_rescan() {
        let bundle = std::path::PathBuf::from(crate::test_real_home()).join(".vst3/vitalium.vst3");
        if !bundle.is_dir() {
            eprintln!("skip: {} is not installed", bundle.display());
            return;
        }
        let load = open(&bundle, VstKind::V3, 48_000, None).expect("open vitalium");
        let entry = rt(&load.entry);
        let parent = bundle.parent().unwrap();
        // The crash window: scan the folder WHILE this instance is live.
        let entries = scan(&[parent.to_path_buf()]);
        let me = entries.iter().find(|e| e.path == bundle);
        assert!(me.is_some(), "the live plugin must still be listed");
        assert!(me.unwrap().instrument, "cached identity: instrument");
        // And it must STILL make sound.
        entry.note_on(0, 60, 110);
        let mut peak = 0.0f32;
        let mut out = vec![0f32; 512];
        let silence = [0f32; 512];
        for _ in 0..120 {
            entry.process(&silence, &mut out);
            for x in out.iter() {
                peak = peak.max(x.abs());
            }
        }
        assert!(
            peak > 1e-4,
            "bound vitalium alive after re-scan, peak {peak}"
        );
    }

    /// v20 (user report "VST plugins don't apply changes — synths AND EQs,
    /// e.g. Surge XT Effects"): the VST3 editor hosts a SHADOW instance,
    /// and its drain (`vstedit::route_param_edits3`) deposits every
    /// performEdit into the shared cell mirror with a generation bump —
    /// it NEVER touches the runner's command ring. Pre-v20 `poll_params`
    /// applied the cells only for VST2 (`params_obj`), so every shadow-
    /// editor gesture died at the mirror: knobs and preset broadcasts
    /// changed nothing audible, while VST2 editors (editing the LIVE
    /// instance) worked — exactly the reported split. Pin: replay the
    /// drain call with Post Gain → 0 and require the processed output to
    /// go silent. (RED on HEAD.)
    #[test]
    #[ignore = "slow-tier: plugin dlopen (hang class)"]
    fn v20_vst3_cell_write_reaches_sound() {
        let wolf = std::path::PathBuf::from(crate::test_real_home()).join(".vst3/wolf-shaper.vst3");
        if !wolf.is_dir() {
            eprintln!("skip: {} is not installed", wolf.display());
            return;
        }
        let load = match open(&wolf, VstKind::V3, 48_000, None) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("skip: wolf-shaper VST3 would not open ({e})");
                return;
            }
        };
        let entry = rt(&load.entry);
        // Pre Gain has the strongest clean response on this build (probe:
        // norm 0→1 swings the noise peak ~2.2×); Post Gain 0 was disproven
        // as a mute control (bottoms out near −1 dB on this build).
        let pre = match entry
            .descs()
            .iter()
            .position(|d| d.writable && d.name == "Pre Gain")
        {
            Some(k) => k,
            None => {
                eprintln!("skip: no writable \"Pre Gain\" param");
                return;
            }
        };
        // Deterministic noise (LCG — no rand dependency, reproducible).
        let mut st = 0x2545_F491_u32;
        let mut noise = vec![0f32; 512];
        for x in noise.iter_mut() {
            st = st.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *x = ((st >> 8) as f32 / (1 << 24) as f32) * 2.0 - 1.0;
        }
        let measure = |e: &super::RtStageEntry, blocks: usize| -> f32 {
            let mut peak = 0f32;
            let mut out = [0f32; 512];
            for _ in 0..blocks {
                e.process(&noise, &mut out);
                peak = peak.max(out.iter().fold(0f32, |m, x| m.max(x.abs())));
            }
            peak
        };
        // Let the plugin (and its latency) settle before measuring.
        let before = measure(entry, 24);
        assert!(
            before > 1e-3,
            "baseline noise through wolf-shaper is silent"
        );
        // THE exact editor-drain call shape: (id, normalized) → cell — and
        // NOTHING else. Both directions must move the audio: on HEAD both
        // peaks sat equal (measured 1.0341 vs 1.0453 on the old assertion).
        let ids: Vec<u32> = entry.descs().iter().map(|d| d.id).collect();
        let id_cells = crate::vstedit::id_cell_index(&ids);
        let pid = entry.descs()[pre].id;
        crate::vstedit::route_param_edits3(vec![(pid, 0.0)], &id_cells, &entry.params);
        assert_eq!(entry.params.get(pre), 0.0, "drain wrote the cell");
        let p_lo = measure(entry, 24);
        crate::vstedit::route_param_edits3(vec![(pid, 1.0)], &id_cells, &entry.params);
        let p_hi = measure(entry, 24);
        assert!(
            p_hi > p_lo * 1.5,
            "cell-only writes (the shadow-editor drain path) never reached \
             the live VST3 runner: peak(lo) {p_lo:.4} vs peak(hi) {p_hi:.4} \
             (baseline {before:.4})"
        );
    }

    /// v20 (user report: presets picked in a plugin window never reached
    /// the sound): `open_with_state` must restore a saved state chunk into
    /// the fresh instance AND seed the parameter cells from the restored
    /// patch — the harvest/rebuild path runs through exactly this call.
    #[test]
    #[ignore = "slow-tier: plugin dlopen (hang class)"]
    fn v20_vst3_open_with_state_restores() {
        let wolf = std::path::PathBuf::from(crate::test_real_home()).join(".vst3/wolf-shaper.vst3");
        if !wolf.is_dir() {
            eprintln!("skip: {} is not installed", wolf.display());
            return;
        }
        // Capture a chunk from a raw crate instance: one distinctive edit,
        // then serialize (what a shadow editor's teardown hands over).
        let mut p = match vst3_host::simple::load_plugin_with_settings(
            &wolf,
            48000.0,
            crate::vsthost::VST_BLOCK,
        ) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("skip: wolf-shaper raw load failed ({e})");
                return;
            }
        };
        // Capture a chunk the way the shadow editor's teardown does: set
        // the component parameter, RUN the plugin (host-set values only
        // enter the serializable state after processing — probe fact, see
        // `examples/v20_chunkdiff.rs`), then serialize.
        let pre_id = match p
            .get_parameters()
            .ok()
            .and_then(|ps| ps.into_iter().find(|x| x.name == "Pre Gain").map(|x| x.id))
        {
            Some(id) => id,
            None => {
                eprintln!("skip: wolf-shaper has no \"Pre Gain\"");
                return;
            }
        };
        if p.set_parameter(pre_id, 0.25).is_err() {
            eprintln!("skip: set_parameter(Pre Gain) failed");
            return;
        }
        if p.start_processing().is_ok() {
            let ch = p.output_channel_count().max(1) as usize;
            let mut bufs = vst3_host::audio::AudioBuffers::new(ch, ch, super::VST_BLOCK, 48000.0);
            for _ in 0..4 {
                if p.process_audio(&mut bufs).is_err() {
                    break;
                }
            }
            let _ = p.stop_processing();
        }
        let bytes = match p.save_state() {
            Ok(b) => b,
            Err(e) => {
                eprintln!("skip: save_state failed ({e})");
                return;
            }
        };
        assert!(bytes.len() > 64, "wolf-shaper chunk suspiciously small");
        drop(p);

        let load = match open_with_state(
            &wolf,
            VstKind::V3,
            48_000,
            None,
            Some(&VstPatch {
                chunk: bytes.clone(),
                params: Vec::new(),
                program: None,
            }),
        ) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("skip: open_with_state failed ({e})");
                return;
            }
        };
        let entry = rt(&load.entry);
        let pre = match entry.descs().iter().position(|d| d.name == "Pre Gain") {
            Some(k) => k,
            None => {
                eprintln!("skip: no \"Pre Gain\" cell");
                return;
            }
        };
        let got = entry.params.get(pre);
        assert!(
            (got - 0.25).abs() < 0.02,
            "open_with_state restored the chunk but the cells disagree: \
             Pre Gain cell {got:.3}, chunk asked 0.250"
        );
    }

    /// End-to-end against the local plugin folders when present: every
    /// backend contract — open, ring processing across block sizes,
    /// parameter push — runs for real. Silently skips when no plugins are
    /// installed (CI).
    /// Local-audio-test filter. Two classes of installed plugin must not be
    /// driven by the unit suite:
    ///  * yabridge wrappers (`…/yabridge/…`): instantiating one spawns a
    ///    Wine host — slow, and it ABORTS the whole test process when no
    ///    usable wine loader is configured. Windows plugins are covered by
    ///    `examples/plugin_audit`, not by unit tests.
    ///  * Modular/patchless bundles (Cardinal family, Stochas): they are
    ///    silent until the user loads a patch/sequence — silence is their
    ///    correct default state, not a dead output bus.
    fn local_audio_test_drivable(e: &super::VstEntry) -> bool {
        if e.path.to_string_lossy().contains("/yabridge/") {
            return false;
        }
        const PATCHLESS: &[&str] = &[
            "Cardinal.vst3",
            "CardinalSynth.vst3",
            "CardinalFX.vst3",
            "Stochas.vst3",
        ];
        !PATCHLESS.contains(&e.path.file_name().and_then(|s| s.to_str()).unwrap_or(""))
    }

    #[test]
    #[ignore = "slow-tier: plugin dlopen (hang class)"]
    fn smoke_local_plugins_if_present() {
        let found = scan_with(&default_vst_dirs(), true);
        let mut ran = 0;
        for e in found
            .iter()
            .filter(|e| e.error.is_none() && local_audio_test_drivable(e))
            .take(3)
        {
            for kind in [VstKind::V2, VstKind::V3] {
                let Ok(load) = open(&e.path, kind, 48_000, None) else {
                    continue;
                };
                // Deliberately ragged block sizes: exercises the rings.
                for size in [512usize, 1000, 100, 512] {
                    let input = vec![0.1f32; size];
                    let mut output = vec![0.0f32; size];
                    load.entry.process(&input, &mut output);
                    assert_eq!(output.len(), size);
                    assert!(output.iter().all(|v| v.is_finite()));
                }
                load.entry.set_param(0, 0.33);
                let input = vec![0.0f32; 512];
                let mut output = vec![0.0f32; 512];
                for _ in 0..8 {
                    load.entry.process(&input, &mut output);
                }
                assert!(output.iter().all(|v| v.is_finite()));
                drop(load); // held-reap teardown path
                ran += 1;
            }
        }
        // Informational, not an assertion: CI has no plugins installed.
        let _ = ran;
    }

    /// Instruments whose sound legitimately ends before the sustain
    /// window (plucked/one-shot tails) — exempt from the hold check.
    /// Geonkick's factory-default patch is a decaying FM electric-piano:
    /// audible at 0.1 s, inaudible by 1.4 s while the key is held
    /// (measured via examples/plugin_sustain — no host event involved).
    const NO_SUSTAIN_EXPECTED: &[&str] = &["Geonkick"];

    /// Every installed instrument VST3 must actually SOUND when fed a
    /// note. Regression pin for the JUCE-wrapper silent-bus bug:
    /// distrho-ports builds (Vitalium et al.) advertise their buses with
    /// `active = 0`; a host that honours that renders nothing, and the
    /// plugin silently never plays as a track instrument. `open` must leave
    /// every loadable instrument on an activated output bus.
    #[test]
    #[ignore = "slow-tier: plugin dlopen (hang class)"]
    fn every_local_instrument_makes_sound() {
        let found = scan_with(&default_vst_dirs(), true);
        let mut checked = 0;
        for e in found
            .iter()
            .filter(|e| e.error.is_none() && e.instrument && local_audio_test_drivable(e))
        {
            if !e.path.extension().is_some_and(|x| x == "vst3") {
                continue; // VST2 instruments are covered by the smoke test
            }
            let Ok(load) = open(&e.path, VstKind::V3, 48_000, None) else {
                continue;
            };
            rt(&load.entry).note_on(0, 60, 110);
            let mut peak = 0.0f32;
            // v37 R4: hold the note ~2 s and sample the SUSTAIN window
            // (1.4-1.8 s in). A host that shortens every hold to a blip
            // passed the old 1 s peak test — the "long and short notes
            // sound identical" regression. Instruments with a legitimate
            // dead tail before 1.4 s are listed in NO_SUSTAIN_EXPECTED.
            const SUSTAIN_FROM: usize = 1_400; // ms into the hold
            const SUSTAIN_TO: usize = 1_800;
            let mut sustain_peak = 0.0f32;
            for i in 0..192usize {
                let mut out = [0.0f32; 512];
                load.entry.process(&[0.0f32; 512], &mut out);
                let t_ms = i * 512 * 1000 / 48_000;
                let p = out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
                peak = peak.max(p);
                if (SUSTAIN_FROM..SUSTAIN_TO).contains(&t_ms) {
                    sustain_peak = sustain_peak.max(p);
                }
            }
            load.entry.all_notes_off();
            assert!(
                peak > 1e-4,
                "{}: instrument VST3 produced silence from a held note \
                 (unactivated output bus?)",
                e.path.display()
            );
            if !NO_SUSTAIN_EXPECTED
                .iter()
                .any(|p| e.path.to_string_lossy().contains(p))
            {
                assert!(
                    sustain_peak > 1e-4,
                    "{}: note died before 1.4 s — holds are being shortened \
                     (add to NO_SUSTAIN_EXPECTED only if the instrument \
                     genuinely has a plucked/dead tail)",
                    e.path.display()
                );
            }
            checked += 1;
        }
        // Informational: CI has no instruments installed.
        let _ = checked;
    }

    /// v0.12 coverage hole: `every_local_instrument_makes_sound` pins the
    /// instrument path, but NO test ever fed audio through an installed
    /// VST3 EFFECT — the user's "silence in my effect chain" report had no
    /// matrix behind it. Feed noise through every local VST3 effect; a
    /// plugin that swallows all input (dead output bus, failed activate)
    /// fails here with the path named.
    #[test]
    #[ignore = "slow-tier: plugin dlopen (hang class)"]
    fn v12_local_vst3_effects_pass_audio() {
        let found = scan_with(&default_vst_dirs(), true);
        let mut checked = 0;
        for e in found
            .iter()
            .filter(|e| e.error.is_none() && !e.instrument && local_audio_test_drivable(e))
        {
            if !e.path.extension().is_some_and(|x| x == "vst3") {
                continue; // VST2 effects are pinned by v10_local_vst2_effect_passes_audio
            }
            let Ok(load) = open(&e.path, VstKind::V3, 48_000, None) else {
                continue;
            };
            let mut rng = 12345u32;
            let mut peak = 0.0f32;
            for _ in 0..60 {
                let mut input = [0.0f32; 512];
                for x in input.iter_mut() {
                    rng = rng.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    *x = (((rng >> 16) as f32) / 32768.0 - 1.0) * 0.25;
                }
                let mut out = [0.0f32; 512];
                load.entry.process(&input, &mut out);
                peak = peak.max(out.iter().fold(0.0f32, |m, x| m.max(x.abs())));
            }
            assert!(
                peak > 1e-4,
                "{}: VST3 effect swallowed all input (silent output bus?)",
                e.path.display()
            );
            checked += 1;
        }
        // Informational: CI has no effects installed.
        let _ = checked;
    }

    // ===================== v0.10 acceptance pins =====================

    /// AC2.4: drop-in install layout. A folder may contain loose `.so`
    /// plugins, `.vst` / `.vst3` bundles, and yabridge sidecars (the
    /// `foo.dll.so` wrappers yabridgectl generates for Windows `.dll`s —
    /// they are ordinary Linux `.so`s to the loader). scan() must find
    /// every native-loadable form; the raw `.dll` itself is registered
    /// with yabridgectl (yabridge_sync), never dlopen'd.
    #[cfg(unix)] // W6: yabridge/Wine/fork fixture semantics are Linux-only
    #[test]
    fn v10_scan_finds_yabridge_wrappers_and_dlls() {
        let dir = std::env::temp_dir().join(format!("sp-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let home = crate::test_real_home();
        let src = std::path::PathBuf::from(&home).join(".vst/wolf-shaper-vst.so");
        if !src.is_file() {
            eprintln!("skip: {} is not installed", src.display());
            return;
        }
        // Loose .so
        std::fs::copy(&src, dir.join("loose.so")).unwrap();
        // yabridge sidecar naming for a Windows plugin + the .dll it wraps
        std::fs::copy(&src, dir.join("synth.dll.so")).unwrap();
        std::fs::write(dir.join("synth.dll"), b"MZ not really").unwrap();
        // macOS-style bundle directory (what yabridge also emits)
        std::fs::create_dir_all(dir.join("Nested.vst/Contents")).unwrap();
        std::fs::copy(&src, dir.join("Nested.vst/Contents/wolf.so")).unwrap();

        let found = scan(std::slice::from_ref(&dir));
        let names: Vec<&str> = found.iter().map(|e| e.name.as_str()).collect();
        // All three native forms enumerated, sidecar included; the raw .dll
        // is NOT probed (that would dlopen PE bytes and always fail).
        assert!(
            found
                .iter()
                .any(|e| e.path.extension().and_then(|x| x.to_str()) == Some("so")),
            "loose .so missing: {names:?}"
        );
        assert!(
            found
                .iter()
                .any(|e| e.path.to_string_lossy().contains("synth.dll.so")),
            "yabridge sidecar not scanned: {names:?}"
        );
        assert!(
            found
                .iter()
                .any(|e| e.path.to_string_lossy().contains("Nested.vst")),
            "bundle dir layout not scanned: {names:?}"
        );
        assert!(
            !found
                .iter()
                .any(|e| e.path.extension().and_then(|x| x.to_str()) == Some("dll")),
            "raw .dll must never be dlopen'd by scan"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ===================== v0.19.1 Wine-bridge guard pins =====================

    /// Synthetic Windows DLL: MZ + PE header with the given `Machine` field.
    fn v191_fake_dll(path: &Path, machine: u16) {
        let mut b = vec![0u8; 512];
        b[0..2].copy_from_slice(b"MZ");
        b[0x3c..0x40].copy_from_slice(&64u32.to_le_bytes());
        b[64..68].copy_from_slice(b"PE\0\0");
        b[68..70].copy_from_slice(&machine.to_le_bytes());
        std::fs::write(path, b).unwrap();
    }

    /// Fixture: a plugins folder holding a yabridge-magic wrapper with an
    /// i386 companion `.dll`, plus fake yabridge host binaries and a fake
    /// Wine loader whose BEHAVIOUR is `wine_body` (executed as a /bin/sh
    /// script by the probe). Sets the probe env seams; caller must tear down.
    #[cfg(unix)] // W6: /bin/sh fake wine loaders are a Linux fixture
    fn v191_bridge_fixture(tag: &str, wine_body: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("sp-bridge-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("plugins")).unwrap();
        std::fs::create_dir_all(root.join("yabridge")).unwrap();
        for h in ["yabridge-host-32.exe.so", "yabridge-host.exe.so"] {
            std::fs::write(root.join("yabridge").join(h), "#!/bin/sh\n").unwrap();
        }
        let wine = root.join("wine");
        std::fs::write(&wine, format!("#!/bin/sh\n{wine_body}\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&wine, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::fs::write(
            root.join("plugins/Monk.dll.so"),
            b"MZ\x90\x00 libyabridge-chainloader-vst2.so (synthetic fixture)",
        )
        .unwrap();
        v191_fake_dll(&root.join("plugins/Monk.dll"), 0x014c);
        std::env::set_var("SLOOPER_WINE", &wine);
        std::env::set_var("SLOOPER_YABRIDGE_DIR", root.join("yabridge"));
        root
    }

    #[cfg(unix)] // W6: teardown of the Linux-only bridge fixture
    fn v191_bridge_teardown(root: &Path) {
        std::env::remove_var("SLOOPER_WINE");
        std::env::remove_var("SLOOPER_YABRIDGE_DIR");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn v191_pe_machine_reads_both_bitnesses() {
        let dir = std::env::temp_dir().join(format!("sp-pe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        v191_fake_dll(&dir.join("m32.dll"), 0x014c);
        v191_fake_dll(&dir.join("m64.dll"), 0x8664);
        std::fs::write(dir.join("junk.dll"), b"MZ junk").unwrap();
        assert_eq!(pe_machine(&dir.join("m32.dll")), Some(0x014c));
        assert_eq!(pe_machine(&dir.join("m64.dll")), Some(0x8664));
        assert_eq!(pe_machine(&dir.join("junk.dll")), None);
        // The bitness decision for a wrapper follows its companion dll.
        std::fs::copy(dir.join("junk.dll"), dir.join("mystery.dll")).unwrap();
        std::fs::write(dir.join("mystery.dll.so"), b"#!/bin/sh\n").unwrap();
        assert!(
            bridge_needs32(&dir.join("mystery.dll.so")),
            "unparseable PE must assume 32-bit"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)] // W6: yabridge/Wine/fork fixture semantics are Linux-only
    #[test]
    fn v191_scan_marks_dead_wine_bridge_without_crash() {
        let root = v191_bridge_fixture(
            "dead",
            "echo 'wine: failed to start L\"yabridge-host-32.exe.so\": c000007b' >&2\nexit 1",
        );
        let found = scan_with(std::slice::from_ref(&root.join("plugins")), false);
        let e = found
            .iter()
            .find(|e| e.path.to_string_lossy().contains("Monk.dll.so"))
            .expect("bridged wrapper must still be listed (greyed), never hidden");
        let err = e.error.as_deref().unwrap_or_default();
        assert!(
            err.contains("32-bit"),
            "error must name the bitness gap: {err}"
        );
        assert!(
            err.contains("WINELOADER"),
            "error must name the remedy: {err}"
        );
        // The raw `.dll` companion stays invisible — scan never probes PE.
        assert!(
            !found
                .iter()
                .any(|e| e.path.extension().and_then(|x| x.to_str()) == Some("dll")),
            "raw .dll must never become an entry"
        );
        v191_bridge_teardown(&root);
    }

    #[cfg(unix)] // W6: yabridge/Wine/fork fixture semantics are Linux-only
    #[test]
    fn v191_scan_passes_bridge_when_wine_probe_passes() {
        // Probe success (the host's own banner) must take the NORMAL load
        // path: the synthetic wrapper then fails as a plain dlopen error —
        // proof the guard did not refuse it.
        let root = v191_bridge_fixture(
            "live",
            "echo 'yabridge host version 5.1.1 (32-bit compatibility mode)'\necho 'Usage: yabridge-host-32.exe a b c d'\nexit 1",
        );
        let found = scan_with(std::slice::from_ref(&root.join("plugins")), false);
        let e = found
            .iter()
            .find(|e| e.path.to_string_lossy().contains("Monk.dll.so"))
            .expect("wrapper entry present");
        let err = e.error.clone().unwrap_or_default();
        assert!(
            !err.contains("bridge unavailable"),
            "guard must not refuse when the probe passes: {err}"
        );
        assert!(
            !err.is_empty(),
            "junk wrapper must still fail the real load: {e:?}"
        );
        v191_bridge_teardown(&root);
    }

    #[cfg(unix)] // W6: yabridge/Wine/fork fixture semantics are Linux-only
    #[test]
    fn v191_open_inner_refuses_bridge_with_dead_wine() {
        let root = v191_bridge_fixture(
            "open",
            "echo 'wine: failed to start L\"x\": c000007b' >&2\nexit 1",
        );
        let p = root.join("plugins/Monk.dll.so");
        assert!(is_wine_bridged(&p));
        let err = open_inner(&p, VstKind::V2, None, 48_000, None, None)
            .err()
            .expect("dead Wine must be refused BEFORE any dlopen");
        assert!(err.contains("unavailable"), "{err}");
        v191_bridge_teardown(&root);
    }

    /// v21: one transient Wine failure (the documented "wineserver draining"
    /// race) must not poison the whole process — the next open re-probes, and
    /// once Wine answers again the bridge path proceeds. A permanently cached
    /// failure was the mechanism behind "VST2 plugins fail to initialize
    /// entirely" for the rest of a session.
    #[cfg(unix)] // W6: yabridge/Wine/fork fixture semantics are Linux-only
    #[test]
    #[ignore = "slow-tier: plugin dlopen/probe (hang class)"]
    fn v21_bridge_probe_recovers_after_transient_failure() {
        // Fake Wine: first probe dies like a cold/draining wineserver; every
        // later probe answers with the host banner (= works).
        let root = v191_bridge_fixture(
            "recov",
            "d=$(dirname \"$0\")\n\
             if [ ! -f \"$d/probed-ok\" ]; then touch \"$d/probed-ok\"; \
             echo 'wine: failed to start L\"x\": c000007b' >&2; exit 1; fi\n\
             echo 'yabridge host version 5.1.1 (32-bit compatibility mode)'\n\
             echo 'Usage: yabridge-host-32.exe a b c d'\nexit 1",
        );
        std::env::set_var("SLOOPER_BRIDGE_RETRY_SECS", "0");
        let p = root.join("plugins/Monk.dll.so");
        let err = open_inner(&p, VstKind::V2, None, 48_000, None, None)
            .err()
            .expect("first attempt refused while the probe sees a dead Wine");
        assert!(err.contains("unavailable"), "first refusal: {err}");
        let err2 = open_inner(&p, VstKind::V2, None, 48_000, None, None)
            .err()
            .expect("the synthetic wrapper still fails the REAL load");
        assert!(
            !err2.contains("unavailable"),
            "recovered Wine must reach the real load path, not a cached \
             bridge refusal: {err2}"
        );
        std::env::remove_var("SLOOPER_BRIDGE_RETRY_SECS");
        v191_bridge_teardown(&root);
    }

    /// AC3.1: opening a local VST2 EFFECT goes through the full handshake
    /// (effOpen + resume) without error and yields a live, parameterised
    /// instance. The audible proof (track not silenced) is pinned by the
    /// e2e test `e2e_vst2_effect_not_silent` under real JACK.
    #[test]
    fn v10_local_vst2_effect_passes_audio() {
        let home = crate::test_real_home();
        let p = std::path::PathBuf::from(&home).join(".vst/wolf-shaper-vst.so");
        if !p.is_file() {
            eprintln!("skip: {} is not installed", p.display());
            return;
        }
        let load = open(&p, VstKind::V2, 48_000, None).expect("open wolf-shaper effect");
        assert_eq!(load.entry.spec().1, VstKind::V2);
        assert!(
            !load.entry.descs().is_empty(),
            "effect exposes its parameters"
        );
        assert!(load.entry.vst2_handle().is_some(), "editor-capable handle");
    }

    // ================= v16 responsiveness pass pins ======================
    // (requirements list: scratch slooper-v16/REQUIREMENTS.md)

    /// v16 helper: a local plugin for the RT pins — VST3 wolf-shaper
    /// preferred (waveshaper, no internal latency), else VST2 Dragonfly.
    /// `None` when nothing is installed (CI skip).
    fn v16_test_plugin() -> Option<(PathBuf, VstKind)> {
        let home = PathBuf::from(crate::test_real_home());
        [(".vst3/wolf-shaper.vst3", VstKind::V3), (".vst/wolf-shaper-vst.so", VstKind::V2)]
            .into_iter()
            .map(|(file, kind)| (home.join(file), kind))
            .find(|(path, _)| path.exists())
    }

    /// v16 helper: GUI-pump iterations per second over a sampling window
    /// (the pump thread ticks once per loop; `gui_heartbeat` counts them).
    fn v16_pump_rate(sample_ms: u64) -> f64 {
        let t0 = std::time::Instant::now();
        let h0 = gui_heartbeat();
        std::thread::sleep(std::time::Duration::from_millis(sample_ms));
        let dt = t0.elapsed().as_secs_f64().max(0.001);
        (gui_heartbeat() - h0) as f64 / dt
    }

    /// AC1 pin (SMOKE, real editor on X11): the pump tick IS the plugin
    /// UI's input/framerate — idle stays on the cheap 30 ms tick, and a
    /// painted editor switches the loop to the fast EDITOR_TICK cadence
    /// (measured ≥100 Hz, target ~150). The old fixed 30 ms tick measured
    /// 27–33 Hz: exactly the "inputs are delayed, framerate is low" report.
    #[test]
    fn v16_vsthost_fast_pump_when_editors() {
        if std::env::var("SLOOPER_VST_SMOKE").unwrap_or_default() != "1"
            || !crate::vstedit::x11_available()
        {
            eprintln!("skip AC1: SLOOPER_VST_SMOKE=1 + X11 required");
            return;
        }
        let idle = v16_pump_rate(700);
        assert!(
            idle <= 40.0,
            "idle pump must stay on the cheap 30 ms tick (≤40 Hz), got {idle:.1} Hz"
        );
        let home = crate::test_real_home();
        let path = std::path::Path::new(&home).join(".vst/DragonflyHallReverb-vst.so");
        if !path.is_file() {
            eprintln!("skip: {} is not installed", path.display());
            return;
        }
        let load = open(&path, VstKind::V2, 48_000, None).expect("open dragonfly");
        let h = load.entry.vst2_handle().expect("vst2 handle");
        let mut editor = crate::vstedit::open_editor(
            &h,
            &path.to_string_lossy(),
            "v16-ac1",
            crate::vsthost::VstParams::new(&[]),
            0,
        )
        .expect("editor");
        let t0 = std::time::Instant::now();
        while !editor.painted() && !editor.open_failed() && !editor.is_closed() {
            assert!(
                t0.elapsed() < std::time::Duration::from_secs(12),
                "editor never painted"
            );
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(
            editor.painted(),
            "AC1 needs a PAINTED editor to measure the fast tick"
        );
        let fast = v16_pump_rate(1000);
        assert!(
            fast >= 100.0,
            "with a painted editor the pump must run ≥100 Hz (EDITOR_TICK_MS = {EDITOR_TICK_MS}), got {fast:.1} Hz"
        );
        editor.close();
        drop(editor);
        let after = v16_pump_rate(700);
        assert!(
            after <= 40.0,
            "pump must fall back to the idle tick once the editor closes, got {after:.1} Hz"
        );
        drop(load);
    }

    /// AC6 pin: the v16 bulk ring is a transparent, allocation-free
    /// sample pipe, and `flush()` truly empties the live pipeline. The
    /// ring itself is pinned directly (deterministic, plugin-free); the
    /// plugin-backed part pins finite passthrough and the post-flush
    /// echo-carry reset. (Deliberately no cross-instance / cross-schedule
    /// byte equality: plugin cores are stateful and carry process-global
    /// JUCE singletons — that is plugin behaviour, not ring behaviour.)
    #[test]
    #[ignore = "slow-tier: plugin dlopen (hang class)"]
    fn v16_vst_rt_ring_determinism() {
        // -- FxRing: exact FIFO under arbitrary push/drain patterns.
        let mut r = FxRing::with_capacity(1000);
        let stream: Vec<f32> = (0..5000).map(|i| i as f32 * 0.001).collect();
        let mut out: Vec<f32> = Vec::new();
        let mut off = 0usize;
        let mut n = 0usize;
        let pattern = [137usize, 3, 999, 512, 1000, 1, 777, 250, 512, 64];
        while off < stream.len() {
            let take = pattern[n % pattern.len()].min(stream.len() - off);
            // never overfill: fully drain first when a push might overflow
            if r.len() + take > 1000 {
                let mut d = vec![0.0f32; 512];
                loop {
                    let got = r.drain_into(&mut d[..512.min(r.len())]);
                    if got == 0 {
                        break;
                    }
                    out.extend_from_slice(&d[..got]);
                }
            }
            r.push_slice(&stream[off..off + take]);
            off += take;
            n += 1;
            let mut d = vec![0.0f32; 300];
            loop {
                let got = r.drain_into(&mut d);
                if got == 0 {
                    break;
                }
                out.extend_from_slice(&d[..got]);
            }
        }
        assert_eq!(out.len(), stream.len(), "no samples lost or duplicated");
        assert!(
            out.iter().zip(stream.iter()).all(|(a, b)| a == b),
            "ring stream must be byte-exact"
        );

        // Overflow keeps the newest window, in order.
        let mut r = FxRing::with_capacity(16);
        let big: Vec<f32> = (0..40).map(|i| i as f32).collect();
        r.push_slice(&big);
        assert_eq!(r.len(), 16);
        let mut tail = vec![0.0f32; 16];
        r.drain_into(&mut tail);
        assert_eq!(&tail[..], &big[24..], "overflow keeps the newest window");
        r.push_slice(&[1.0, 2.0, 3.0]);
        r.clear();
        assert_eq!(r.len(), 0, "clear empties");

        // -- Plugin-backed: finite passthrough + post-flush echo reset.
        let Some((path, kind)) = v16_test_plugin() else {
            let home = crate::test_real_home();
            eprintln!("skip: {home}/.vst3/wolf-shaper.vst3 or {home}/.vst/wolf-shaper-vst.so is not installed");
            return;
        };
        const N: usize = 512 * 24;
        let sig: Vec<f32> = (0..N)
            .map(|i| (i as f32 * 0.037).sin() * 0.4 + (i as f32 * 0.011).cos() * 0.2)
            .collect();
        let load = open(&path, kind, 48_000, None).expect("open test plugin");
        let mut out = vec![0.0f32; N];
        {
            let mut o = vec![0.0f32; 512];
            for (k, w) in sig.chunks(512).enumerate() {
                load.entry.process(w, &mut o);
                out[k * 512..k * 512 + 512].copy_from_slice(&o);
            }
        }
        assert!(out.iter().all(|v| v.is_finite()), "output must stay finite");
        assert!(
            out.iter().any(|v| *v != 0.0),
            "signal must actually pass through"
        );

        // Ragged feed must stay finite too (ring must not glitch shapes).
        let cycle = [
            100usize, 700, 37, 1000, 512, 40, 903, 256, 640, 512, 96, 2000,
        ];
        let mut off = 0usize;
        let mut ci = 0usize;
        let mut left = N;
        while left > 0 {
            let n = cycle[ci % cycle.len()].min(left);
            let mut o = vec![0.0f32; n];
            load.entry.process(&sig[off..off + n], &mut o);
            assert!(
                o.iter().all(|v| v.is_finite()),
                "ragged block {ci} produced non-finite"
            );
            off += n;
            left -= n;
            ci += 1;
        }

        // flush() empties every ring: the very next (sub-block) call is
        // answered by the echo carry — the exact input samples.
        load.entry.flush();
        let probe = vec![0.125f32; 100];
        let mut po = vec![9.0f32; 100];
        load.entry.process(&probe, &mut po);
        assert!(
            po.iter().all(|v| (*v - 0.125).abs() < 1e-9),
            "after flush the pipeline is empty: the echo carry must return the input at once"
        );
        drop(load);
    }
    /// v22 pin (VST2 load failure): yabridge's own generated output must
    /// never be handed back as DLL SOURCE — a self-referencing scan made
    /// `X.dll -> .../yabridge/X.dll` loops and every bridge load died with
    /// ELOOP. `dll_source_dirs` skips any `.../yabridge` directory.
    #[cfg(unix)] // W6: yabridge/Wine/fork fixture semantics are Linux-only
    #[test]
    fn v22_dll_source_dirs_skip_yabridge_output() {
        let root = std::env::temp_dir().join(format!("sp-v22yab-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("commercial")).unwrap();
        std::fs::create_dir_all(root.join("yabridge")).unwrap();
        std::fs::write(root.join("commercial/one.dll"), b"MZ").unwrap();
        std::fs::write(root.join("yabridge/two.dll"), b"MZ").unwrap();
        std::fs::write(root.join("top.dll"), b"MZ").unwrap();
        let got = dll_source_dirs(std::slice::from_ref(&root));
        assert!(got.contains(&root), "top-level dll dir scans: {got:?}");
        assert!(
            got.contains(&root.join("commercial")),
            "subdir scans: {got:?}"
        );
        assert!(
            !got.contains(&root.join("yabridge")),
            "yabridge output dir must NEVER scan as source: {got:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// v22 pin: the ELOOP companion symlink is re-pointed at the real DLL
    /// (self-heal at scan time — the reported "invalid DLL file format"
    /// for every yabridged plugin); a link that resolves is left alone.
    #[cfg(unix)] // W6: yabridge/Wine/fork fixture semantics are Linux-only
    #[test]
    fn v22_repair_looped_companion_repoints_to_real_dll() {
        let root = std::env::temp_dir().join(format!("sp-v22rep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        // Sandbox HOME so yabridgectl's config cannot pull the machine's
        // real plugin dirs into candidate ranking (suite is single-
        // threaded; every HOME swap restores below).
        let real_home = std::env::var("HOME").unwrap_or_default();
        std::env::set_var("HOME", &root);
        let src = root.join("win32");
        let wrp = root.join("out");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(wrp.join("yabridge")).unwrap();
        // A real Windows binary is proof for the repair hunt.
        let mut pe = vec![0u8; 0x90];
        pe[0] = b'M';
        pe[1] = b'Z';
        pe[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        pe[0x80..0x84].copy_from_slice(b"PE\0\0");
        pe[0x84..0x86].copy_from_slice(&0x014cu16.to_le_bytes());
        std::fs::write(src.join("Delay Lama.dll"), &pe).unwrap();
        let wrapper = wrp.join("Delay Lama.so");
        std::fs::write(&wrapper, b"bridge").unwrap();
        // The historical corruption: companion points into the yabridge
        // dir, whose entry points back at the companion. ELOOP.
        std::os::unix::fs::symlink(
            wrp.join("yabridge/Delay Lama.dll"),
            wrp.join("Delay Lama.dll"),
        )
        .unwrap();
        std::os::unix::fs::symlink(
            wrp.join("Delay Lama.dll"),
            wrp.join("yabridge/Delay Lama.dll"),
        )
        .unwrap();
        assert!(
            std::fs::File::open(wrp.join("Delay Lama.dll")).is_err(),
            "fixture: the loop must fail to open"
        );
        let fixed =
            repair_looped_companion(&wrapper, std::slice::from_ref(&src)).expect("loop repaired");
        assert_eq!(fixed, src.join("Delay Lama.dll"));
        assert_eq!(
            std::fs::canonicalize(wrp.join("Delay Lama.dll")).unwrap(),
            std::fs::canonicalize(src.join("Delay Lama.dll")).unwrap(),
            "companion now resolves to the real file"
        );
        assert!(
            repair_looped_companion(&wrapper, &[src]).is_none(),
            "a healthy companion is not touched"
        );
        std::env::set_var("HOME", real_home);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// v23 (user report: "changing values in Overtonium and Surge XT
    /// only actually updates after the user closes the GUI"): the host
    /// parameter table was capped at 64, but these plugins publish ~2.9 k
    /// parameters (sweep, `examples/v23_sweep.rs`: Surge XT 2855,
    /// Overtonium 2931, KR-106 2138). Every `performEdit` id past the cap
    /// mapped to no cell and died silently; only the editor teardown's
    /// harvest made the move appear. The cap must exceed reality, and a
    /// high-index cell write must round-trip.
    #[test]
    #[ignore = "slow-tier: plugin dlopen/probe (hang class)"]
    fn v23_param_table_covers_huge_plugins() {
        // Compile-time: the whole point of the constant is to stay ahead
        // of reality; a shrink does not compile, which is the pin.
        const _: () = assert!(VST_MAX_PARAMS >= 8192, "param cap regressed");
        let home = crate::test_real_home();
        let mut checked = 0;
        for name in [
            "Surge XT.vst3",
            "Overtonium.vst3",
            "Ultramaster KR-106.vst3",
        ] {
            let p = std::path::Path::new(&home).join(".vst3").join(name);
            if !p.is_dir() {
                continue;
            }
            let load = match open(&p, VstKind::V3, 48_000, None) {
                Ok(l) => l,
                Err(e) => {
                    eprintln!("skip {name}: {e}");
                    continue;
                }
            };
            let n = load.entry.descs().len();
            eprintln!("v23 cap pin: {name} publishes {n} params");
            assert!(
                n > 100,
                "{name}: only {n} params enumerated — table still truncated?"
            );
            let k = n / 2;
            load.entry.set_param(k, 0.25);
            assert_eq!(
                load.entry.params().get(k),
                0.25,
                "{name}: high-index cell {k} lost the write"
            );
            std::mem::forget(load.entry); // plugin teardown off this thread
            checked += 1;
        }
        if checked == 0 {
            eprintln!(
                "skip: {home}/.vst3/Surge XT.vst3 or {home}/.vst3/Overtonium.vst3 or {home}/.vst3/Ultramaster KR-106.vst3 is not installed"
            );
        }
    }

    /// v23 (user report: "changing values in Ultramaster KR-106 work
    /// fine, but once the GUI closes, all changes are lost"): the plugin
    /// DOES answer `setState` — with its factory preset. The sweep: its
    /// chunk is 336 bytes for 2138 parameters; the values a rebuild needs
    /// are simply not in there. A `VstPatch` carries both chunk and the
    /// shadow's parameter values, applied chunk-first, values second.
    /// RED on chunk-only rebuild, GREEN with the patch path.
    #[test]
    #[ignore = "slow-tier: plugin dlopen/probe (hang class)"]
    fn v23_patch_reopen_keeps_params_a_chunk_omits() {
        let home = crate::test_real_home();
        let kr = std::path::Path::new(&home)
            .join(".vst3")
            .join("Ultramaster KR-106.vst3");
        if !kr.is_dir() {
            eprintln!("skip: {} is not installed", kr.display());
            return;
        }
        // The REAL vendor chunk: raw-load, save_state immediately (the
        // sweep proved a fresh save_state already reverts live values —
        // this is exactly what a chunk-only rebuild replays).
        // On the GUI thread, like every app load: JUCE binds its message
        // thread to the first thread that loads the plugin, and after an
        // earlier test opened KR-106 there, a raw load on this thread waited
        // forever for that message loop (the old lib-slow stall).
        let kr_raw = kr.clone();
        let raw = on_gui_thread(move || {
            let raw = vst3_host::simple::load_plugin_with_settings(
                &kr_raw,
                48000.0,
                crate::vsthost::VST_BLOCK,
            )
            .map_err(|e| format!("raw load failed ({e})"))?;
            let ids: Vec<(u32, f32)> = raw
                .get_parameters()
                .map_err(|e| format!("no parameters ({e})"))?
                .into_iter()
                .filter(|x| x.flags & 0x2 == 0) // skip readonly (canEdit)
                .take(8)
                .map(|x| (x.id, 0.613f32))
                .collect();
            let chunk = raw.save_state().map_err(|e| format!("no state ({e})"))?;
            Ok::<_, String>((ids, chunk))
        })
        .and_then(|r| r);
        let (params_ids, chunk) = match raw {
            Ok(v) => v,
            Err(e) => {
                eprintln!("skip: KR-106 {e}");
                return;
            }
        };
        if params_ids.len() < 4 {
            eprintln!("skip: KR-106 exposed too few writable params");
            return;
        }

        // Chunk alone must NOT reproduce the values (that is the bug);
        // if a future vendor build carries them, the pin is vacuous — skip.
        let bare = match open_with_state(
            &kr,
            VstKind::V3,
            48_000,
            None,
            Some(&VstPatch {
                chunk: chunk.clone(),
                params: Vec::new(),
                program: None,
            }),
        ) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("skip: KR-106 would not reopen from its state ({e})");
                return;
            }
        };
        let descs = bare.entry.descs();
        let id2idx: std::collections::HashMap<u32, usize> =
            descs.iter().enumerate().map(|(i, d)| (d.id, i)).collect();
        let got: Vec<f32> = params_ids
            .iter()
            .filter_map(|(id, _)| id2idx.get(id).map(|i| bare.entry.params().get(*i)))
            .collect();
        std::mem::forget(bare.entry);
        if got.iter().all(|v| (*v - 0.613).abs() < 1e-3) {
            eprintln!("skip: this KR-106 build already carries params in its chunk");
            return;
        }

        // With the patch, every value survives the reopen.
        let fixed = open_with_state(
            &kr,
            VstKind::V3,
            48_000,
            None,
            Some(&VstPatch {
                chunk,
                params: params_ids.clone(),
                program: None,
            }),
        )
        .expect("KR-106 reopen with patch");
        for (id, want) in &params_ids {
            let i = match id2idx.get(id) {
                Some(i) => *i,
                None => continue,
            };
            assert_eq!(
                fixed.entry.params().get(i),
                *want,
                "KR-106: patched param id {id} reverted after reopen"
            );
        }
        std::mem::forget(fixed.entry);
    }

    /// v23 (user report: "opening ADLplug briefly shows a solid blue
    /// window, then crash the entire program"): JUCE display
    /// enumeration SIGSEGVs on this Xwayland. The crash guard probes the
    /// editor in a throwaway child FIRST. This is the parent-side pin
    /// for the VERDICT TYPE; the full child round-trip (a real vendor
    /// SIGSEGV the host survives) lives in `tests/e2e.rs`, because the
    /// probe child must be the real binary (`probe_editor` refuses to
    /// spawn a test harness).
    #[test]
    fn v23_probe_refuses_to_spawn_a_test_harness() {
        if !crate::vstedit::x11_available() {
            eprintln!("skip: no X display");
            return;
        }
        // current_exe here is the libtest binary → the guard must Skip
        // (never ban, never spawn ourselves).
        let home = crate::test_real_home();
        let adl = std::path::Path::new(&home).join(".vst/ADLplug.so");
        if !adl.is_file() {
            eprintln!("skip: {} is not installed", adl.display());
            return;
        }
        match probe_editor(&adl, VstKind::V2, None) {
            EditorProbe::Skip => {}
            other => panic!("probe must refuse inside a test harness, got {other:?}"),
        }
    }

    #[test]
    fn v31_vst2_instrument_flag_rule() {
        // Synth flag (bit 8 = effFlagsSynth) wins even when the plugin
        // also takes audio (Analog Lab V). HAS_EDITOR (bit 0) must NOT
        // classify — wolf-shaper has an editor and is an effect.
        assert!(vst2_is_instrument(1 << 8, 1));
        assert!(!vst2_is_instrument(1, 1), "HAS_EDITOR is not IS_SYNTH");
        // Legacy: no audio inputs = instrument regardless of flags.
        assert!(vst2_is_instrument(0, 0));
        // Plain effect: flag clear, inputs present.
        assert!(!vst2_is_instrument(0, 1));
    }

    /// v37 R1: a vendor library that SIGSEGVs (or hangs) on dlopen may
    /// never take the scan down again (measured in the field: OB-Xf.vst3
    /// killed the whole process, and since ~/.clap scans AFTER ~/.vst3,
    /// every CLAP silently vanished from the picker). Every probe is
    /// fork-isolated: the killer becomes ONE greyed row and the rows
    /// scanned before AND after it still arrive.
    #[cfg(unix)] // W6: yabridge/Wine/fork fixture semantics are Linux-only
    #[test]
    #[ignore = "slow-tier: plugin dlopen/probe (hang class)"]
    fn v37_scan_survives_crashing_probe() {
        let Some(fixture) = crate::claphost::tests::fixture_clap() else {
            eprintln!("skip: no C compiler for the CLAP fixture");
            return;
        };
        let dir = std::env::temp_dir().join(format!("v37-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Compile OUTSIDE the scanned folder: a killer built inside it is
        // scanned a second time, and each hang costs the full timeout.
        let build = std::env::temp_dir().join(format!("v37-build-{}", std::process::id()));
        std::fs::create_dir_all(&build).unwrap();
        // Killer 1: dies during dlopen (constructor trap). It opts out of
        // core dumps first (4 = PR_SET_DUMPABLE): the parent cannot reap it
        // until the dump of the whole test process has been written.
        std::fs::write(
            dir.join("crash-vst2.so"),
            compile_probe_fixture(
                &build,
                "crash",
                "extern int prctl(int, ...); prctl(4, 0L, 0L, 0L, 0L); __builtin_trap();",
            ),
        )
        .unwrap();
        // Killer 2: hangs inside dlopen forever (constructor spins).
        std::fs::write(
            dir.join("hang-vst2.so"),
            compile_probe_fixture(&build, "hang", "for(;;){ volatile int k=0; k++; }"),
        )
        .unwrap();
        // Innocent: the CLAP fixture (v259 grew it to THREE descriptors —
        // gain + gui + sine; proves rows AFTER the killers still land,
        // multi-descriptor CLAPs survive the pipe, and the new gui-bearing
        // descriptor scans like the others).
        std::fs::copy(&fixture, dir.join("good.clap")).unwrap();

        // The hang always runs to this limit; a healthy probe takes ~5 ms.
        std::env::set_var("SLOOPER_PROBE_TIMEOUT_SECS", "2");
        let found = scan_with(std::slice::from_ref(&dir), true);
        std::env::remove_var("SLOOPER_PROBE_TIMEOUT_SECS");

        let crash = found
            .iter()
            .find(|e| e.path.to_string_lossy().contains("crash-vst2"))
            .expect("crasher still aborts the scan (no row returned)");
        assert!(crash.error.is_some(), "crashing file must be a greyed row");
        let hang = found
            .iter()
            .find(|e| e.path.to_string_lossy().contains("hang-vst2"))
            .expect("hanging file missing");
        assert!(hang.error.is_some(), "hanging probe must time out greyed");
        let goods: Vec<_> = found
            .iter()
            .filter(|e| e.path.to_string_lossy().ends_with("good.clap"))
            .collect();
        assert_eq!(
            goods.len(),
            3, // v259: Fixture Gui joined the fixture's descriptor list
            "multi-descriptor CLAP must survive the isolated probe: {found:?}"
        );
        assert!(goods.iter().all(|e| e.error.is_none()));
        // One row per killer: no stray fixture was probed (and waited for).
        assert_eq!(found.len(), 5, "unexpected extra rows: {found:?}");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&build);
    }

    #[cfg(unix)] // W6: builds .so killers with cc; only the v37 unix pin uses it
    fn compile_probe_fixture(dir: &std::path::Path, tag: &str, boom: &str) -> Vec<u8> {
        // A constructor that dies (or never returns) takes dlopen with it —
        // exactly the vendor failure mode the isolation must survive.
        compile_so(
            dir,
            tag,
            &format!(
                "__attribute__((constructor)) static void boom_ctor(void){{ {boom} }}\nint VSTPluginMain(void* f){{ (void)f; return 0; }}\n"
            ),
        )
    }

    #[cfg(unix)]
    fn compile_so(dir: &std::path::Path, tag: &str, source: &str) -> Vec<u8> {
        let src = dir.join(format!("{tag}.c"));
        std::fs::write(&src, source).unwrap();
        let out = dir.join(format!("{tag}.so"));
        let cc = std::env::var("CC").unwrap_or_else(|_| "cc".into());
        let ok = std::process::Command::new(cc)
            .args(["-shared", "-fPIC", "-O0"])
            .arg(&src)
            .arg("-o")
            .arg(&out)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            panic!("fixture compile failed for {tag}");
        }
        std::fs::read(&out).unwrap()
    }

    /// v3000 (card t_d1adc2a6): the scan probes several files at once. Each
    /// library waits in its constructor until it sees the other one loading,
    /// which a one-at-a-time scan never shows the first of them.
    #[cfg(unix)] // builds its fixtures with cc
    #[test]
    fn v3000_scan_probes_files_side_by_side() {
        if std::thread::available_parallelism().map_or(1, |n| n.get()) < 2 {
            eprintln!("skip: one CPU, the scan stays one at a time");
            return;
        }
        let dir = w6_temp_dir("v3000-pair");
        let build = w6_temp_dir("v3000-pair-build");
        for (me, other) in [("a", "b"), ("b", "a")] {
            let at = |who: &str, what: &str| build.join(format!("{who}.{what}")).display().to_string();
            let (here, peer, met) = (at(me, "here"), at(other, "here"), at(me, "met"));
            let wait = format!(
                "extern int creat(const char*, int), access(const char*, int), usleep(unsigned); \
                 creat(\"{here}\", 0600); \
                 for (int i = 0; i < 500; i++) {{ \
                   if (!access(\"{peer}\", 0)) {{ creat(\"{met}\", 0600); break; }} usleep(10000); }}"
            );
            std::fs::write(dir.join(format!("{me}.so")), compile_probe_fixture(&build, me, &wait)).unwrap();
        }
        let rows = scan_with(std::slice::from_ref(&dir), true);
        assert_eq!(rows.len(), 2, "{rows:?}");
        for me in ["a", "b"] {
            assert!(build.join(format!("{me}.met")).is_file(), "{me}.so was probed alone");
        }
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&build);
    }

    /// v3000: a VST3 that says what it is and then crashes when started is
    /// greyed out. Listing it from its description alone would offer a plugin
    /// whose next start happens inside the app.
    #[cfg(unix)] // builds its fixture with cc
    #[test]
    fn v3000_vst3_crashing_on_start_stays_greyed() {
        let dir = w6_temp_dir("v3000-crash");
        let build = w6_temp_dir("v3000-crash-build");
        let suite = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("scripts/porting/v1570_vst3_fixture.c");
        // The v1570 suite cut down to its first plugin ("Fx|Tools"). 4 =
        // PR_SET_DUMPABLE: no core dump of the whole test process.
        let source = format!(
            "#include \"{}\"\n#include <signal.h>\nextern int prctl(int, ...);\n\
             static int32_t one(void* s) {{ (void)s; return 2; }}\n\
             static tresult die(void* s, const char* c, const char* i, void** o) {{ \
               (void)s; (void)c; (void)i; (void)o; prctl(4, 0L, 0L, 0L, 0L); \
               signal(SIGSEGV, SIG_DFL); raise(SIGSEGV); return kResultFalse; }}\n\
             __attribute__((constructor)) static void patch(void) {{ \
               VT_SUITE[4] = (void*)one; VT_SUITE[6] = (void*)die; }}\n",
            suite.display()
        );
        let bin = dir.join("Dies.vst3").join("Contents").join("x86_64-linux");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("Dies.so"), compile_so(&build, "dies", &source)).unwrap();
        let classes = vst3_host::discovery::get_audio_classes(&dir.join("Dies.vst3")).expect("describes itself");
        assert_eq!(classes.len(), 1);
        assert_eq!(v3_declared_instrument(&classes[0].category), Some(false));

        let rows = scan_with(std::slice::from_ref(&dir), true);
        assert_eq!(rows.len(), 1, "{rows:?}");
        let err = rows[0].error.as_deref().expect("a crashing plugin must not look usable");
        assert!(err.contains("signal 11"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&build);
    }

    /// v3000: what the scan learns side by side is remembered per file. A live
    /// plugin is not started again, an unchanged file is not probed again, and
    /// a replaced one is.
    #[test]
    fn v3000_side_by_side_scan_remembers_and_rechecks_files() {
        let dir = w6_temp_dir("v3000-cache");
        let ext = if cfg!(windows) { "dll" } else { "so" };
        let files = ["a", "b", "c"].map(|n| dir.join(format!("{n}.{ext}")));
        for f in &files {
            std::fs::copy(w6_fixture(&format!("w6-vst2.{ext}")), f).unwrap();
        }
        let live = open(&files[0], VstKind::V2, 48_000, None).expect("live plugin");
        let scan_adds = |want: u64, why: &str| {
            let n0 = instantiation_count();
            let rows = scan_with(std::slice::from_ref(&dir), true);
            assert_eq!(rows.len(), 3, "{rows:?}");
            assert!(rows.iter().all(|r| r.error.is_none()), "{rows:?}");
            assert_eq!(instantiation_count() - n0, want, "{why}");
        };
        scan_adds(2, "the live plugin is left alone");
        scan_adds(0, "nothing changed");
        let mut replaced = std::fs::read(&files[1]).unwrap();
        replaced.push(0);
        std::fs::write(&files[1], replaced).unwrap();
        scan_adds(1, "only the replaced file is probed again");
        drop(live);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v3000: never more than `limit` probes at once, never two Wine bridges
    /// together, every reply in its own slot, and a file no child could take
    /// is still probed.
    #[test]
    fn v3000_probe_lanes_keep_their_limits() {
        use std::sync::atomic::AtomicUsize;
        let job = |slot: usize| ProbeJob {
            slot,
            lib: PathBuf::from(format!("{}{slot}", if slot.is_multiple_of(2) { "wine" } else { "native" })),
            kind: VstKind::V2,
            wine: slot.is_multiple_of(2),
        };
        let (all, wine) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (peak, wine_peak) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let mut got: Vec<Option<Vec<VstEntry>>> = vec![None; 10];
        run_probes(
            (0..10).map(job).collect(),
            3,
            |lib, kind| {
                let bridged = lib.to_string_lossy().starts_with("wine");
                peak.fetch_max(all.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                if bridged {
                    wine_peak.fetch_max(wine.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                }
                let (all, wine, lib) = (all.clone(), wine.clone(), lib.to_path_buf());
                Box::new(move || {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    if bridged {
                        wine.fetch_sub(1, Ordering::SeqCst);
                    }
                    all.fetch_sub(1, Ordering::SeqCst);
                    (!lib.ends_with("native9")).then(|| vec![probe_threw(&lib, kind, "stub")])
                })
            },
            |slot, rows| got[slot] = Some(rows),
        );
        assert_eq!(peak.into_inner(), 3, "the limit is used and kept");
        assert_eq!(wine_peak.into_inner(), 1, "Wine bridges take turns");
        for (slot, rows) in got.into_iter().enumerate() {
            let rows = rows.unwrap_or_else(|| panic!("slot {slot} never answered"));
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].path, job(slot).lib);
            let stub = rows[0].error.as_deref().is_some_and(|e| e.ends_with("stub"));
            assert_eq!(stub, slot != 9, "slot {slot}: {rows:?}");
        }
    }

    // ============ WINDOWS-PORT W6 pins: native Windows scan ==============
    //
    // Fixtures: tests/fixtures/w6/w6-vst2.{dll,so} (source + build script:
    // scripts/porting/w6_vst2_fixture.c) — the SAME minimal VST2 effect in
    // both OS binaries. Linux pins run live TODAY (probe the .so, never the
    // .dll); the #[cfg(windows)] pins assert the opposite truth on Windows
    // CI (W10). One fixture, two OSes, each asserts its own semantics.

    #[test]
    fn v1561_vst2_mono_stereo_and_aux_routing() {
        let input = [0.25; VST_BLOCK];
        let mut output = [0.0; VST_BLOCK];
        for (ins, outs, expected) in [(1, 1, 0.25), (2, 2, 0.5), (4, 3, 0.5)] {
            let mut bufs = V2Buffers::new(ins, outs).unwrap();
            bufs.process(&input, &mut output, |ab| {
                let (inputs, mut outputs) = ab.split();
                assert_eq!(outputs.len(), outs as usize);
                outputs[0].copy_from_slice(&inputs[0]);
                if outs > 1 {
                    assert_eq!(&inputs[1], &input);
                    outputs[1].fill(0.75);
                }
                if ins > 2 {
                    assert_eq!(inputs.len(), 4);
                    assert!(inputs.into_iter().skip(2).flatten().all(|&x| x == 0.0));
                    outputs[2].fill(1.0);
                }
            });
            assert_eq!(output, [expected; VST_BLOCK]);
            // A plugin leaving channels unwritten must not replay the last block.
            bufs.process(&input, &mut output, |_| {});
            assert_eq!(output, [0.0; VST_BLOCK]);
        }
    }

    #[test]
    fn v1561_vst2_rejects_invalid_pin_counts_before_allocation() {
        for (ins, outs) in [(-1, 2), (0, -1), (257, 2), (2, 257)] {
            assert!(V2Buffers::new(ins, outs).is_err());
        }
    }

    #[test]
    fn v1561_vst2_multiout_renders_only_the_main_pair() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests").join("fixtures").join("v1561")
            .join(if cfg!(windows) { "multiout.dll" } else { "multiout.so" });
        let load = open(&path, VstKind::V2, 48_000, None).expect("eight-output VST2 opens");
        let input = [0.0; 2 * VST_BLOCK];
        let mut out = [0.0; 2 * VST_BLOCK];
        let allocations = crate::testing_alloc::allocs_during(|| {
            load.entry.process_with_midi(&input, &mut out, &[(0, [0x90, 60, 100])]);
        });
        assert_eq!(allocations, 0, "no RT channel allocation, even on the first note");
        // The fixture writes 0.25, 0.5, ... 2.0 to separate channels on note-on.
        assert!(out.iter().all(|&x| x == 0.375), "main pair only: {} .. {}", out[0], out[out.len() - 1]);
    }

    /// v60 R1/R2: the w6 fixture's three factory programs must enumerate
    /// in order, and selection must round-trip through the LIVE instance.
    /// Out-of-range selection is refused HOST-side (never touching the
    /// library, so a stale cache cannot provoke a bogus call) — and the
    /// raw plugin-side refusal (-1) the guard mirrors is asserted too.
    /// Quick tier: pure-C fixture dlopen, the same class as the w6 probe
    /// pins (the hang class is C++ toolkits, not this file).
    #[test]
    fn v60_vst2_programs_enumerated_and_selected() {
        let file = if cfg!(windows) { "w6-vst2.dll" } else { "w6-vst2.so" };
        // OWN copy of the fixture: the program counter is a static INSIDE
        // the library, so every open of the same file path would share
        // one live plugin across tests (the UI combo pin moves programs
        // too). The unique temp copy is the same trick the w6-live pin
        // uses — and the never-dlclosed entry pins the ORIGINAL file's
        // statics for every other test, keeping them pristine.
        let dir = w6_temp_dir("v60host");
        let fixture = dir.join(file);
        std::fs::copy(w6_fixture(file), &fixture).unwrap();
        let load =
            open(&fixture, VstKind::V2, 48_000, None).unwrap_or_else(|e| panic!("{file} opens: {e}"));
        let e = &load.entry;
        assert_eq!(e.programs(), vec!["Init", "Fat", "Thin"], "names, in order");
        assert_eq!(e.current_program(), Some(0), "fixture boots at program 0");
        assert!(e.select_program(2), "valid select is accepted");
        assert_eq!(e.current_program(), Some(2), "selection is reported back");
        assert!(e.select_program(1));
        assert_eq!(e.current_program(), Some(1));
        assert!(!e.select_program(99), "out-of-range is refused");
        assert_eq!(e.current_program(), Some(1), "a refusal leaves state alone");
        // The plugin-side contract the guard mirrors: the same request
        // straight through the dispatcher must NOT move the plugin, and
        // at OUR seam the answer is exactly -1 — the fixture's refusal
        // answer arrives sign-folded by Vst2Handle::dispatch (without
        // the v60 ABI fold this assert is what goes red on the Windows
        // runner: x64 delivers the C 32-bit -1 zero-extended as
        // 4294967295; found by exactly this pin on 2026-11-15).
        let rt = rt(e);
        let h = rt.vst2_handle().expect("VST2 handle");
        let addr = h.as_usize();
        let raw = on_gui_thread(move || {
            Vst2Handle::from_addr(addr).dispatch(2, 0, 99, std::ptr::null_mut(), 0.0)
        })
        .expect("gui thread");
        assert_eq!(raw, -1, "out-of-range ChangePreset refused (-1, folded)");
        let read = on_gui_thread(move || {
            Vst2Handle::from_addr(addr).dispatch(3, 0, 0, std::ptr::null_mut(), 0.0)
        })
        .expect("gui thread");
        assert_eq!(read, 1, "the refused dispatch left the plugin on program 1");
    }

    /// v60 R6: the program surface DEFAULTS to inert — every backend that
    /// does not implement programs (CLAP today, any future format) must
    /// answer empty/None/false without any library contact.
    #[test]
    fn v60_trait_program_defaults_are_inert() {
        struct Dummy;
        impl StageEntry for Dummy {
            fn name(&self) -> &str {
                "dummy"
            }
            fn path(&self) -> &std::path::Path {
                std::path::Path::new("/")
            }
            fn spec(&self) -> &(std::path::PathBuf, VstKind) {
                static S: std::sync::OnceLock<(std::path::PathBuf, VstKind)> =
                    std::sync::OnceLock::new();
                S.get_or_init(|| (std::path::PathBuf::from("/"), VstKind::V2))
            }
            fn kind(&self) -> VstKind {
                VstKind::V2
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn descs(&self) -> &[VstParamDesc] {
                &[]
            }
            fn params(&self) -> &std::sync::Arc<VstParams> {
                static P: std::sync::OnceLock<std::sync::Arc<VstParams>> =
                    std::sync::OnceLock::new();
                P.get_or_init(|| VstParams::new(&[]))
            }
            fn has_editor(&self) -> bool {
                false
            }
            fn set_param(&self, _i: usize, _v: f32) {}
            fn set_param_rt(&self, _i: usize, _v: f32) {}
            fn process(&self, _i: &[f32], _o: &mut [f32]) {}
            fn process_with_midi(&self, _i: &[f32], _o: &mut [f32], _e: &[(usize, [u8; 3])]) {}
            fn all_notes_off(&self) {}
            fn flush(&self) {}
            fn midi_drops(&self) -> u64 {
                0
            }
        }
        let d = Dummy;
        let e: &dyn StageEntry = &d;
        assert!(e.programs().is_empty());
        assert_eq!(e.current_program(), None);
        assert!(!e.select_program(0));
    }

    /// v60 follow-up (bit for real on 2026-11-15): the program counter
    /// lives INSIDE the fixture library, so every open of one FILE is
    /// one live plugin across the whole test process. A second open must
    /// still boot at program 0 (VSTPluginMain resets its statics) — and
    /// a program change must never bleed into a copy's next open. This
    /// is the contract that makes unique-temp-copy pins hermetic.
    #[test]
    fn v60_vst2_open_resets_program() {
        let (_file, fixture) = w6_vst2_copy("v60reset");
        let a = open(&fixture, VstKind::V2, 48_000, None)
            .unwrap_or_else(|e| panic!("first open: {e}"))
            .entry;
        assert_eq!(a.current_program(), Some(0));
        assert!(a.select_program(2));
        // Same file, second instance: must boot at 0, not inherit 2.
        let b = open(&fixture, VstKind::V2, 48_000, None)
            .unwrap_or_else(|e| panic!("second open: {e}"))
            .entry;
        assert_eq!(
            b.current_program(),
            Some(0),
            "VSTPluginMain must reset the program static (two entries, one library)"
        );
        // And the host-side view of instance 1 was not retroactively
        // changed by opening instance 2 (its snapshot stays 2).
        assert_eq!(a.current_program(), Some(2), "instance 1 keeps its program");
    }

    fn w6_fixture(name: &str) -> PathBuf {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/w6")
            .join(name);
        assert!(
            p.is_file(),
            "W6 fixture missing: {} (run scripts/porting/w6_build_fixtures.sh)",
            p.display()
        );
        p
    }

    fn w6_temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("w6-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The v66 VST3 fixture's library file name for this OS.
    fn v66_lib() -> &'static str {
        if cfg!(windows) {
            "v66-vst3.dll"
        } else {
            "v66-vst3.so"
        }
    }

    /// Hermetic temp copy of the w6 VST2 fixture (the library keeps
    /// per-path statics, so each pin opens its OWN copy): `(file name,
    /// copied path)`.
    fn w6_vst2_copy(tag: &str) -> (&'static str, PathBuf) {
        let file = if cfg!(windows) { "w6-vst2.dll" } else { "w6-vst2.so" };
        let fixture = w6_temp_dir(tag).join(file);
        std::fs::copy(w6_fixture(file), &fixture).unwrap();
        (file, fixture)
    }

    /// A successfully probed fixture is exactly ONE clean effect row whose
    /// name/vendor came back through the vendored crate's dispatcher
    /// opcodes (48/47 — NOT the SDK eff* numbers; see the fixture header).
    fn w6_assert_clean_effect(entries: &[VstEntry], file: &str) {
        let hits: Vec<&VstEntry> = entries
            .iter()
            .filter(|e| e.path.to_string_lossy().contains(file))
            .collect();
        assert_eq!(
            hits.len(),
            1,
            "expected exactly one entry for {file}: {entries:?}"
        );
        let e = hits[0];
        assert!(e.error.is_none(), "probe must be clean, got {:?}", e.error);
        assert_eq!(
            e.name, "W6 VST Fixture",
            "product name via vendored opcode 48"
        );
        assert_eq!(e.vendor, "slooper W6", "vendor via vendored opcode 47");
        assert!(!e.instrument, "numInputs=1, flags=0 => effect");
    }

    // Exercise the isolated scan reply and the GUI-thread open path. A missing
    // file (e.g. removed after discovery) cannot be found by a directory walk.
    fn v2870_errors(path: &Path) -> String {
        let rows = {
            let _loader = vst_loader_lock();
            // Same as the scan: if no child could start, probe in this process.
            probe_isolated(path, VstKind::V2)().unwrap_or_else(|| probe_inline(path, VstKind::V2))
        };
        assert_eq!(rows.len(), 1);
        let reason = rows[0].error.as_deref().expect("failed VST2 probe");
        let direct = open(path, VstKind::V2, 48_000, None).err().expect("failed VST2 open");
        assert_eq!(direct, format!("load: {reason}"));
        reason.to_owned()
    }

    #[test]
    fn v2870_vst2_unsupported_file_names_native_format() {
        let dir = w6_temp_dir("unsupported");
        let file = dir.join("junk").with_extension(std::env::consts::DLL_EXTENSION);
        std::fs::write(&file, b"not a library").unwrap();
        let why = v2870_errors(&file);
        let _ = std::fs::remove_dir_all(dir);
        assert!(why.contains("Unsupported") && why.contains("VST2")
            && why.contains(std::env::consts::DLL_SUFFIX), "{why}");
    }

    #[test]
    fn v2870_vst2_loader_keeps_os_reason() {
        let dir = w6_temp_dir("missing");
        let file = dir.join("gone").with_extension(std::env::consts::DLL_EXTENSION);
        let why = v2870_errors(&file);
        let _ = std::fs::remove_dir_all(dir);
        assert!(why.contains("VST2") && why.contains("dependencies"), "{why}");
        // dlerror names the missing library. libloading puts the Win32
        // error code in Error::source(), NOT its Display string.
        #[cfg(unix)]
        assert!(why.contains(&format!("{}:", file.display())), "{why}");
        #[cfg(windows)]
        assert!(why.contains("os error 126"), "{why}");
    }

    #[test]
    fn v2870_vst2_missing_entry_names_both_exports() {
        // A loadable native module, but it exports only the VST3 factory.
        let dir = w6_temp_dir("no-entry");
        let file = dir.join(v66_lib());
        std::fs::copy(v66_fixture(v66_lib()), &file).unwrap();
        let why = v2870_errors(&file);
        let _ = std::fs::remove_dir_all(dir);
        assert!(why.contains("VST2 entry point") && why.contains("VSTPluginMain")
            && why.contains("main"), "{why}");
    }

    #[test]
    fn v2870_vst2_valid_fixture_probes_and_opens() {
        let (file, path) = w6_vst2_copy("valid");
        let rows = scan_with(&[path.parent().unwrap().to_owned()], false);
        w6_assert_clean_effect(&rows, file);
        let load = open(&path, VstKind::V2, 48_000, None).unwrap();
        assert_eq!(load.entry.current_program(), Some(0));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// v3030 (card t_8f1f280b): a VST2 DLL may import a private DLL shipped in
    /// its own folder. Windows does not search there by default (error 126).
    /// The lookup must cover this one load only, not the whole process.
    #[cfg(windows)]
    #[test]
    fn v3030_vst2_loads_private_dll_beside_plugin() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v3030");
        let dir = w6_temp_dir("sibling");
        let file = "v3030-sibling-vst2.dll";
        for (from, to) in [
            (file, file),
            ("v3030-dep.dll", "v3030-dep.dll"),
            ("v3030-dep.dll", "v3030-unused.dll"),
        ] {
            std::fs::copy(fixtures.join(from), dir.join(to)).unwrap();
        }
        // SAFETY: the fixture DLL has no initialisation of its own.
        let found_by_name = || unsafe { libloading::Library::new("v3030-unused.dll") }.is_ok();
        assert!(!found_by_name(), "the plugin folder must start outside the search path");

        // Isolated child process, then the live open in this process.
        let rows = scan_with(std::slice::from_ref(&dir), false);
        w6_assert_clean_effect(&rows, file);
        let load = open(&dir.join(file), VstKind::V2, 48_000, None).expect("live open");
        let mut out = [0.0f32; 512];
        for _ in 0..4 {
            load.entry.process(&[0.25; 512], &mut out);
        }
        assert!(out.iter().all(|s| (s - 0.25).abs() < 1e-4), "no audio: {:?}", &out[..4]);

        assert!(!found_by_name(), "the plugin folder leaked into the process search path");
        drop(load);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// THE live proof of the whole W6 dispatch chain on Linux: the committed
    /// fixture `.so` is scanned, fork-probed, and reads back its name.
    #[cfg(unix)] // loads the Linux .so fixture through the fork probe
    #[test]
    fn w6_linux_fixture_vst2_probes_clean() {
        let dir = w6_temp_dir("lin");
        std::fs::copy(w6_fixture("w6-vst2.so"), dir.join("w6-live.so")).unwrap();
        let entries = scan_with(std::slice::from_ref(&dir), false);
        w6_assert_clean_effect(&entries, "w6-live.so");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v2980: `SLOOPER_SKIP_BRIDGED=1` also covers wrappers sitting
    /// directly in `<scan dir>/yabridge`, yabridge's default output folder.
    #[cfg(unix)] // loads the Linux .so fixture through the fork probe
    #[test]
    fn v2980_skip_bridged_covers_the_default_yabridge_folder() {
        let dir = w6_temp_dir("v2980");
        std::fs::create_dir_all(dir.join("yabridge")).unwrap();
        std::fs::copy(w6_fixture("w6-vst2.so"), dir.join("yabridge/v2980.so")).unwrap();
        std::env::set_var("SLOOPER_BRIDGE_PROBE", "0");
        let skipped = scan_with(std::slice::from_ref(&dir), true);
        let scanned = scan_with(std::slice::from_ref(&dir), false);
        std::env::remove_var("SLOOPER_BRIDGE_PROBE");
        assert!(
            skipped.is_empty(),
            "skip on must not probe the wrapper: {skipped:?}"
        );
        w6_assert_clean_effect(&scanned, "v2980.so");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn w6_linux_scan_never_probes_windows_binaries() {
        let dir = w6_temp_dir("nope");
        // A REAL mingw PE, a junk `.dll`, and an uppercase `.SO` of the real
        // fixture: none of the three may be scanned on Linux (v10 covered
        // the yabridge-shape case; this covers real bytes + case rules).
        std::fs::copy(w6_fixture("w6-vst2.dll"), dir.join("w6.dll")).unwrap();
        std::fs::write(dir.join("FAKE.DLL"), b"MZ junk").unwrap();
        std::fs::copy(w6_fixture("w6-vst2.so"), dir.join("W6UP.SO")).unwrap();
        let entries = scan_with(std::slice::from_ref(&dir), false);
        assert!(
            entries.is_empty(),
            "Linux must scan neither `.dll`/`.DLL` nor uppercase `.SO`: {entries:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn w6_windows_scan_probes_native_dll() {
        let dir = w6_temp_dir("win");
        std::fs::copy(w6_fixture("w6-vst2.dll"), dir.join("w6.dll")).unwrap();
        std::fs::copy(w6_fixture("w6-vst2.dll"), dir.join("W6UP.DLL")).unwrap();
        let entries = scan_with(std::slice::from_ref(&dir), false);
        w6_assert_clean_effect(&entries, "w6.dll");
        assert!(
            entries.iter().any(|e| e
                .path
                .to_string_lossy()
                .to_ascii_lowercase()
                .ends_with("w6up.dll")),
            "uppercase `.DLL` must scan too (case-insensitive fs): {entries:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn w6_windows_vst3_bundle_resolves_inner_module() {
        let dir = w6_temp_dir("v3");
        let bundle = dir.join("W6Bundle.vst3");
        std::fs::create_dir_all(bundle.join("Contents/x86_64-win")).unwrap();
        // A VST2-factored module wearing the real-world `.vst3dll` name: the
        // VST3 probe must FAIL (no GetPluginFactory) yet the entry must
        // survive greyed — and must point at the RESOLVED module, one entry
        // for the bundle (never Contents double-counts).
        std::fs::copy(
            w6_fixture("w6-vst2.dll"),
            bundle.join("Contents/x86_64-win/W6Bundle.vst3dll"),
        )
        .unwrap();
        let entries = scan_with(std::slice::from_ref(&dir), false);
        assert_eq!(entries.len(), 1, "bundle = exactly one row: {entries:?}");
        let e = &entries[0];
        assert_eq!(e.kind, VstKind::V3);
        assert_eq!(
            e.path.file_name().and_then(|n| n.to_str()),
            Some("W6Bundle.vst3dll"),
            "probe target must be the resolved module file"
        );
        assert!(
            e.error.is_some(),
            "bad module => greyed row, never silent drop"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn w6_windows_default_dirs_are_native_set() {
        let root = w6_temp_dir("dirs");
        let pf = root.join("pf");
        let cf = root.join("cf");
        let la = root.join("la");
        for d in [
            pf.join(r"Common Files\VST3"),
            pf.join(r"Common Files\VST"),
            pf.join(r"VSTPlugins"),
            cf.join("CLAP"),
            la.join("CLAP"),
            pf.join("pl1"),
            pf.join("pl2"),
        ] {
            std::fs::create_dir_all(d).unwrap();
        }
        let keys = [
            "ProgramFiles",
            "COMMONPROGRAMFILES",
            "LOCALAPPDATA",
            "VST_PATH",
            "CLAP_PATH",
        ];
        let saved: Vec<(&str, Option<String>)> =
            keys.iter().map(|k| (*k, std::env::var(k).ok())).collect();
        std::env::set_var("ProgramFiles", &pf);
        std::env::set_var("COMMONPROGRAMFILES", &cf);
        std::env::set_var("LOCALAPPDATA", &la);
        std::env::remove_var("VST_PATH");
        std::env::remove_var("CLAP_PATH");
        let dirs = default_vst_dirs();
        for want in [
            pf.join(r"Common Files\VST3"),
            pf.join(r"Common Files\VST"),
            pf.join(r"VSTPlugins"),
            cf.join("CLAP"),
            la.join("CLAP"),
        ] {
            assert!(dirs.contains(&want), "missing {}: {dirs:?}", want.display());
        }
        assert!(
            dirs.iter()
                .all(|d| !d.to_string_lossy().contains("drive_c")),
            "Wine-prefix dirs must never appear on Windows: {dirs:?}"
        );
        // Path-list splitting via `env::split_paths` (the `;` separator).
        std::env::set_var(
            "CLAP_PATH",
            format!("{};{}", pf.join("pl1").display(), pf.join("pl2").display()),
        );
        let dirs = default_vst_dirs();
        assert!(
            dirs.contains(&pf.join("pl1")) && dirs.contains(&pf.join("pl2")),
            "CLAP_PATH ';' entries missing: {dirs:?}"
        );
        for (k, v) in saved {
            match v {
                Some(x) => std::env::set_var(k, x),
                None => std::env::remove_var(k),
            }
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// t_e8e831b2 docs-drift pin: the scan-folder lists in docs/PLUGINS.md
    /// mirror the hard-coded defaults in `default_vst_dirs()` /
    /// `windows_vst_dirs()`. Change a default folder or the
    /// VST_PATH/CLAP_PATH contract here and this pin fails — update the
    /// doc in the same PR (docs-drift doctrine, t_4910331d). Pure file
    /// read: no env, no scan, no dlopen — quick tier, same verdict on
    /// both OSes (the doc is one language).
    #[test]
    fn docs_plugins_md_covers_scan_folder_table() {
        let doc = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/docs/PLUGINS.md"
        ))
        .expect("docs/PLUGINS.md readable from a test");
        for needle in [
            // Linux VST defaults (Installing plugins section). The
            // trailing-backtick needles keep `~/.vst` from being
            // substring-satisfied by `~/.vst3`.
            "`~/.vst`",
            "`~/.vst3`",
            "/usr/lib/vst",
            "/usr/local/lib/vst",
            "$VST_PATH",
            // Linux CLAP defaults (CLAP plugins section).
            "`~/.clap`",
            "/usr/lib/clap",
            "/usr/local/lib/clap",
            "$CLAP_PATH",
            // Windows CLAP SDK dirs (native scan section).
            "%COMMONPROGRAMFILES%\\CLAP",
            "%LOCALAPPDATA%\\CLAP",
        ] {
            assert!(
                doc.contains(needle),
                "PLUGINS.md no longer documents {needle:?} — \
                 update the scan-folder lists with the code change"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn w6_windows_yabridge_heuristics_inert() {
        // The exact shapes `is_wine_bridged` flags on Linux (sidecar naming
        // with a companion `.dll`) must read as plain files on Windows.
        let dir = w6_temp_dir("ybinert");
        std::fs::write(dir.join("Monk.vst3"), b"not really").unwrap();
        std::fs::write(dir.join("Monk.dll.so"), b"MZ fake chainloader bytes").unwrap();
        std::fs::write(dir.join("Monk.dll"), b"MZ\x90\x00").unwrap();
        assert!(!is_wine_bridged(&dir.join("Monk.vst3")));
        assert!(!is_wine_bridged(&dir.join("Monk.dll.so")));
        assert!(!yabridge_available());
        assert!(yabridge_sync(std::slice::from_ref(&dir)).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Source-consistency pin (w5 pattern, comment-stripped so this test's
    /// own text cannot self-match): every W6 OS seam must stay SEAMED.
    #[test]
    fn w6_seams_are_cfg_gated_in_source() {
        let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/vsthost.rs"))
            .expect("vsthost.rs readable from a test");
        let code: String = src
            .lines()
            .filter_map(|l| {
                if l.trim_start().starts_with("//") {
                    None // comment-only line: gone entirely (no blank-line drift)
                } else {
                    Some(match l.find("//") {
                        Some(i) => &l[..i],
                        None => l,
                    })
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let code = code.split("\n#[cfg(test)]").next().unwrap().to_string();
        assert!(
            code.contains("fn default_vst_dirs() -> Vec<PathBuf> {\n    if cfg!(windows) {"),
            "default_vst_dirs must keep its W6 Windows branch"
        );
        assert!(
            code.contains(r#"cfg!(windows) && match_name.ends_with(".dll")"#),
            "native `.dll` dispatch must stay Windows-gated"
        );
        assert!(
            code.contains("#[cfg(unix)]\nfn probe_isolated(")
                && code.contains("#[cfg(windows)]\nfn probe_isolated("),
            "probe_isolated must keep the W6 unix/windows split (W7 replaces the twin)"
        );
        // The fork body is the ONLY libc user in the shipped module, and the
        // only unix symlink stays behind its cfg attribute.
        let unix_body = code
            .split("#[cfg(unix)]\nfn probe_isolated(")
            .nth(1)
            .and_then(|s| s.split("#[cfg(windows)]\nfn probe_isolated(").next())
            .expect("unix probe_isolated region");
        assert!(
            unix_body.contains("libc::fork"),
            "unix twin must hold the fork"
        );
        let rest = code.replace(unix_body, "");
        assert!(
            !rest.contains("libc::"),
            "libc leaked outside the unix fork body"
        );
        let sym = rest
            .find("std::os::unix::fs::symlink(")
            .expect("symlink call present");
        assert!(
            rest[..sym].contains("#[cfg(unix)]"),
            "the yabridge repair symlink must stay cfg(unix)-gated"
        );
    }

    /// v503 (card t_45d680fc, comment sweep): the isolated-probe parent
    /// loop used to treat a signal-interrupted `poll(2)` (EINTR) as fatal —
    /// its comment called that "fine" — discarding the child's rows and
    /// greying a healthy plugin as "crashed or timed out". The helper must
    /// ride through a signal that lands mid-wait and still report the fd
    /// ready. Real signal (SIGUSR1 to the polling thread), real pipe.
    #[cfg(unix)]
    #[test]
    fn v503_poll_retry_eintr_survives_a_signal() {
        extern "C" fn noop(_: libc::c_int) {}
        let mut fds = [0i32; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        // SAFETY: install a no-op SIGUSR1 handler WITHOUT SA_RESTART so a
        // delivered signal interrupts poll(2) with EINTR.
        unsafe {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = noop as extern "C" fn(libc::c_int) as usize;
            sa.sa_flags = 0;
            libc::sigemptyset(&mut sa.sa_mask);
            assert_eq!(libc::sigaction(libc::SIGUSR1, &sa, std::ptr::null_mut()), 0);
        }
        let me = unsafe { libc::pthread_self() } as usize;
        let w = fds[1];
        let t = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(80));
            unsafe { libc::pthread_kill(me as libc::pthread_t, libc::SIGUSR1) };
            std::thread::sleep(std::time::Duration::from_millis(120));
            unsafe {
                libc::write(w, b"x".as_ptr() as *const libc::c_void, 1);
                libc::close(w);
            }
        });
        let pfd = libc::pollfd {
            fd: fds[0],
            events: libc::POLLIN,
            revents: 0,
        };
        let r = poll_retry_eintr(&pfd, 2000);
        t.join().unwrap();
        unsafe { libc::close(fds[0]) };
        assert_eq!(r, 1, "a signal mid-wait must not abort the poll (got {r})");
        // The probe parent loop must route through the helper, not raw poll.
        let code = include_str!("vsthost.rs");
        let unix_body = code
            .split(concat!("#[cfg(unix)]\n", "fn probe_isolated("))
            .nth(1)
            .and_then(|s| s.split(concat!("#[cfg(windows)]\n", "fn probe_isolated(")).next())
            .expect("unix probe_isolated region");
        let parent_loop = unix_body
            .split(concat!("parent: read the pipe", " until EOF"))
            .nth(1)
            .and_then(|s| s.split(concat!("Reap the", " child")).next())
            .expect("parent read loop region");
        let active: String = parent_loop
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(active.contains(concat!("poll_retry_", "eintr(&pfd")));
        assert!(!active.contains(concat!("libc::", "poll(")), "raw poll(2) crept back");
    }

    // ================= W7: probe child process (re-exec protocol) =========
    //
    // The Windows twin re-executes the app as `slooper --slooper-probe
    // <kind> <path>`; the parent machinery compiles on every OS under
    // `cfg(test)`, so the Linux pins drive the SAME spawn/pipe/deadline/
    // parse code Windows ships — without touching the fork path (that
    // invariance is `w7_fork_path_untouched`).

    const W7_ENV_KEYS: [&str; 3] = [
        "SLOOPER_PROBE_EXE",
        "SLOOPER_PROBE_TIMEOUT_SECS",
        "SLOOPER_SCAN_INLINE",
    ];

    fn w7_save_env() -> Vec<(&'static str, Option<std::ffi::OsString>)> {
        W7_ENV_KEYS
            .into_iter()
            .map(|k| (k, std::env::var_os(k)))
            .collect()
    }

    fn w7_restore_env(saved: &[(&str, Option<std::ffi::OsString>)]) {
        for (k, v) in saved {
            match v {
                Some(x) => std::env::set_var(k, x),
                None => std::env::remove_var(k),
            }
        }
    }

    #[test]
    fn w7_child_protocol_pure() {
        // THE spawn shape, verbatim (flag, kind code, path-with-spaces).
        let args =
            probe_child::probe_child_args(VstKind::V3, std::path::Path::new("/x y/Plug.vst3"));
        assert_eq!(args.len(), 3);
        assert_eq!(args[0], std::ffi::OsString::from(PROBE_FLAG));
        assert_eq!(args[1], std::ffi::OsString::from("1"));
        assert_eq!(args[2], std::ffi::OsString::from("/x y/Plug.vst3"));
        assert_eq!(
            probe_child::probe_child_args(VstKind::V2, std::path::Path::new("a"))[1],
            std::ffi::OsString::from("0")
        );
        assert_eq!(
            probe_child::probe_child_args(VstKind::Clap, std::path::Path::new("a"))[1],
            std::ffi::OsString::from("2")
        );
        // Exit labels: raw u32; Windows NTSTATUS exceptions are the
        // signal equivalent the unix wait status encodes there.
        assert_eq!(probe_child::probe_status_label(0), "code 0");
        assert_eq!(probe_child::probe_status_label(1), "code 1");
        assert_eq!(
            probe_child::probe_status_label(0xC000_0005),
            "exception 0xC0000005"
        );
        assert_eq!(
            probe_child::probe_status_label(0xC000_0409),
            "exception 0xC0000409"
        );
        assert_eq!(
            probe_child::probe_status_label(0x8000_0003),
            "exception 0x80000003"
        );
        // Replies: empty/whitespace/empty-list/garbage all = no verdict;
        // one valid row parses.
        assert!(probe_child::probe_reply_rows(b"").is_none());
        assert!(probe_child::probe_reply_rows(b"  \n ").is_none());
        assert!(probe_child::probe_reply_rows(b"[]").is_none());
        assert!(probe_child::probe_reply_rows(b"[{oops").is_none());
        let good = serde_json::to_vec(&vec![ProbeRow {
            kind: 0,
            name: "N".into(),
            vendor: "V".into(),
            instrument: false,
            plugin_id: None,
            error: None,
        }])
        .unwrap();
        let rows = probe_child::probe_reply_rows(&good).expect("valid one-row reply");
        assert_eq!((rows.len(), rows[0].name.as_str()), (1, "N"));
    }

    #[test]
    fn w7_child_exe_precedence() {
        let saved = w7_save_env();
        std::env::set_var("SLOOPER_PROBE_EXE", "/custom/probe");
        assert_eq!(
            probe_child::probe_child_exe(),
            std::path::PathBuf::from("/custom/probe")
        );
        // Empty override = UNSET (the W2 env rule), not a spawn attempt
        // on "".
        std::env::set_var("SLOOPER_PROBE_EXE", "");
        let baked = std::path::PathBuf::from(env!("SLOOPER_EXE_PATH"));
        std::env::remove_var("SLOOPER_PROBE_EXE");
        let want = if baked.is_file() {
            baked
        } else {
            std::env::current_exe().unwrap()
        };
        assert_eq!(probe_child::probe_child_exe(), want);
        w7_restore_env(&saved);
    }

    #[test]
    fn w7_child_spawn_failure() {
        // Missing helper exe => Unspawnable (the Windows twin degrades to
        // inline, mirroring pipe/fork failure on unix).
        let saved = w7_save_env();
        std::env::set_var(
            "SLOOPER_PROBE_EXE",
            if cfg!(windows) {
                "C:\\nope\\slooper.exe"
            } else {
                "/definitely-not-here/slooper"
            },
        );
        let out = probe_child::spawn_probe(std::path::Path::new("/any/where.so"), VstKind::V2);
        w7_restore_env(&saved);
        assert!(matches!(out, probe_child::ProbeOutcome::Unspawnable));
    }

    #[cfg(unix)]
    #[test]
    fn w7_child_dead_child() {
        // A helper that dies instantly (exit 1, no stdout) becomes a
        // greyed-row reason carrying the exit code — promptly, not at the
        // deadline.
        let saved = w7_save_env();
        std::env::set_var("SLOOPER_PROBE_EXE", "/bin/false");
        std::env::set_var("SLOOPER_PROBE_TIMEOUT_SECS", "15");
        let t = std::time::Instant::now();
        let out = probe_child::spawn_probe(std::path::Path::new("/any/where.so"), VstKind::V2);
        w7_restore_env(&saved);
        let probe_child::ProbeOutcome::Failed(why) = out else {
            panic!("dead child => Failed");
        };
        assert!(
            t.elapsed().as_secs() < 10,
            "dead child must return promptly: {:?}",
            t.elapsed()
        );
        assert!(why.contains("isolated probe exit code 1"), "{why}");
        assert!(why.contains("file skipped to keep the scan alive"), "{why}");
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "slow-tier: plugin dlopen/probe (hang class)"]
    fn w7_child_timeout_kills_helper() {
        // A hung helper is KILLED at the deadline and reaped (exec keeps
        // it the DIRECT child — no grandchild escapes the kill).
        let dir = w6_temp_dir("w7hang");
        let script = dir.join("hang.sh");
        std::fs::write(&script, "#!/bin/sh\nexec sleep 60\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let saved = w7_save_env();
        std::env::set_var("SLOOPER_PROBE_EXE", &script);
        std::env::set_var("SLOOPER_PROBE_TIMEOUT_SECS", "1");
        let t = std::time::Instant::now();
        let out = probe_child::spawn_probe(std::path::Path::new("/any/where.so"), VstKind::V2);
        w7_restore_env(&saved);
        let probe_child::ProbeOutcome::Failed(why) = out else {
            panic!("hung helper => Failed");
        };
        let el = t.elapsed();
        assert!(el.as_millis() >= 900, "deadline honored? {el:?}");
        assert!(el.as_secs() < 20, "kill at deadline: {el:?}");
        assert!(why.contains("timed out"), "{why}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "slow-tier: spawns the app as a probe child"]
    fn w7_child_real_exe_probes_fixture() {
        // End-to-end proof of the re-exec protocol against the REAL
        // binary: `--slooper-probe` interception in main, probe body in a
        // fresh process, JSON line on stdout — the same child Windows CI
        // will run against native `.dll` files.
        let exe = crate::test_app_exe()
            .expect("no app binary: run `cargo build --bins` in this profile first");
        let saved = w7_save_env();
        std::env::set_var("SLOOPER_PROBE_EXE", exe);
        std::env::remove_var("SLOOPER_SCAN_INLINE");
        let out = probe_child::spawn_probe(&w6_fixture("w6-vst2.so"), VstKind::V2);
        w7_restore_env(&saved);
        let probe_child::ProbeOutcome::Rows(rows) = out else {
            panic!("clean fixture => Rows, got non-Rows outcome");
        };
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "W6 VST Fixture");
        assert_eq!(rows[0].vendor, "slooper W6");
        assert!(!rows[0].instrument);
        assert!(rows[0].error.is_none(), "{:?}", rows[0].error);
    }

    /// Source-consistency pin: W7 may have touched ONLY the Windows twin,
    /// the new module, and main's hidden-flag interception — the unix fork
    /// protocol (the proven v19/v27/v37 loader-lock family) stays intact,
    /// and the interception runs before any audio backend can start.
    #[test]
    fn w7_fork_path_untouched() {
        let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/vsthost.rs"))
            .expect("vsthost.rs readable from a test");
        let code: String = src
            .lines()
            .filter_map(|l| {
                if l.trim_start().starts_with("//") {
                    None
                } else {
                    Some(match l.find("//") {
                        Some(i) => &l[..i],
                        None => l,
                    })
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let code = code.split("\n#[cfg(test)]").next().unwrap().to_string();
        let unix_body = code
            .split("#[cfg(unix)]\nfn probe_isolated(")
            .nth(1)
            .and_then(|s| s.split("#[cfg(windows)]\nfn probe_isolated(").next())
            .expect("unix probe_isolated region");
        for want in [
            "libc::fork(",
            "libc::pipe(",
            "libc::poll(",
            "libc::waitpid(",
            "libc::_exit(",
            "SLOOPER_SCAN_INLINE",
        ] {
            assert!(unix_body.contains(want), "fork twin lost {want}");
        }
        let win_body = code
            .split("#[cfg(windows)]\nfn probe_isolated(")
            .nth(1)
            .and_then(|s| s.split("\n#[derive(Clone, Debug)]").next())
            .expect("windows probe_isolated region");
        assert!(
            win_body.contains("probe_child::spawn_probe("),
            "windows twin must use the re-exec child"
        );
        assert!(
            win_body.contains("SLOOPER_SCAN_INLINE"),
            "escape hatch must survive on Windows too"
        );
        assert!(
            !win_body.contains("libc::"),
            "libc must never return to the windows twin"
        );
        // main.rs: interception exists and precedes the audio backend.
        let main_src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/main.rs"))
            .expect("main.rs readable from a test");
        let hit = main_src
            .find("slooper_probe_invocation(")
            .expect("interception present");
        let backend = main_src
            .find("slooper::audio::Backend::start")
            .expect("backend start present");
        assert!(
            hit < backend,
            "probe child must be intercepted before the backend"
        );
        assert!(main_src.contains("vsthost::probe_child_main"));
    }

    #[cfg(windows)]
    #[test]
    fn w7_windows_native_dll_probe_survives_isolation() {
        // THE acceptance line: the W6 fixture chain still probes CLEAN
        // through the new isolation — and isolation must be REALLY on
        // (helper = a real app exe, never the test harness itself).
        // SLOOPER_PROBE_EXE is HONORED, not removed: CI stages the app exe
        // there because `cargo test` rebuilds/claims target/<p>/slooper.exe
        // for the bin harness and may prune it mid-step. The env > baked >
        // current_exe ORDER is pinned by the protocol pins.
        let saved = w7_save_env();
        std::env::remove_var("SLOOPER_SCAN_INLINE");
        let helper = probe_child::probe_child_exe();
        assert!(
            helper.is_file(),
            "probe helper missing: {}",
            helper.display()
        );
        assert_ne!(
            helper,
            std::env::current_exe().unwrap(),
            "isolation must be real: helper is the app, not the test harness"
        );
        let dir = w6_temp_dir("w7iso");
        std::fs::copy(w6_fixture("w6-vst2.dll"), dir.join("w6.dll")).unwrap();
        let entries = scan_with(std::slice::from_ref(&dir), false);
        w7_restore_env(&saved);
        w6_assert_clean_effect(&entries, "w6.dll");
        let _ = std::fs::remove_dir_all(&dir);
    }

/// v62 R1/R5: a fresh open carrying a patch program boots the plugin
    /// (and the host snapshot) ON that program; an out-of-range saved
    /// value is ignored (the plugin's own program stands); and
    /// `refresh_program` adopts the plugin's truth when the host cache
    /// is stale — the exact shape of a program the plugin changed
    /// inside its own editor. Unique fixture copies: the program counter
    /// is a per-file static (the v60 hermeticity contract).
    #[test]
    fn v62_program_open_restores_and_refresh() {
        let (file, fixture) = w6_vst2_copy("v62restore");
        let load = open_with_state(
            &fixture,
            VstKind::V2,
            48_000,
            None,
            Some(&VstPatch {
                chunk: Vec::new(),
                params: Vec::new(),
                program: Some(2),
            }),
        )
        .expect("restored open");
        assert_eq!(
            load.entry.current_program(),
            Some(2),
            "the saved program lands on the fresh instance"
        );
        // Refresh adopts plugin truth: dispatch ChangePreset behind the
        // host's back (what the plugin's own editor does), stale cache,
        // then refresh_program() must follow the plugin.
        let rt = rt(&load.entry);
        let addr = rt.vst2_handle().expect("VST2 handle").as_usize();
        on_gui_thread(move || {
            Vst2Handle::from_addr(addr).dispatch(2, 0, 1, std::ptr::null_mut(), 0.0)
        })
        .expect("gui thread");
        rt.program.store(0, std::sync::atomic::Ordering::Relaxed); // stale
        load.entry.refresh_program();
        assert_eq!(load.entry.current_program(), Some(1), "refresh adopts the plugin\u{2019}s truth");
        // Out-of-range restore is IGNORED on a fresh copy (a stale config
        // from a different plugin build must not provoke library calls).
        let dir2 = w6_temp_dir("v62range");
        let fixture2 = dir2.join(file);
        std::fs::copy(w6_fixture(file), &fixture2).unwrap();
        let load2 = open_with_state(
            &fixture2,
            VstKind::V2,
            48_000,
            None,
            Some(&VstPatch {
                chunk: Vec::new(),
                params: Vec::new(),
                program: Some(99),
            }),
        )
        .expect("out-of-range open");
        assert_eq!(
            load2.entry.current_program(),
            Some(0),
            "out-of-range saved program leaves the plugin at its own program"
        );
    }

    // ---- v66: VST3 factory programs (S3 gap closed) --------------------
    //
    // Fixture: scripts/porting/v66_vst3_fixture.c — raw C, one component
    // ("V66 Prog") implementing IComponent + IEditController +
    // IAudioProcessor + IUnitInfo: unit 0 "root" carries a 4-entry program
    // list (init/pluck/bass/lead), params are id 100 "level" and id 1000
    // "program" (kIsProgramChange|kIsList|kIsHidden). Program state is
    // PER INSTANCE (no library statics) and both apply routes —
    // setParamNormalized and the process-cycle inputParameterChanges pull
    // — converge on one variable. getState writes [i32 program, f64 level]
    // (12 bytes), so save_state is direct evidence of what the LIBRARY
    // holds, not just the host cache.

    fn v66_fixture(name: &str) -> PathBuf {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/v66")
            .join(name);
        assert!(
            p.is_file(),
            "V66 fixture missing: {} (run scripts/porting/v66_build_fixtures.sh)",
            p.display()
        );
        p
    }

    /// v1540 (card t_ab268133): an open builds ONE component (it used to
    /// load the plugin twice), and only the first open of a class builds a
    /// throwaway editor view. Counted by the fixture itself.
    #[test]
    fn v1540_vst3_open_creates_one_component_and_probes_the_view_once() {
        let file = if cfg!(windows) {
            "v1540-vst3.dll"
        } else {
            "v1540-vst3.so"
        };
        // A private copy: its own counters and no earlier view answer.
        let dir = std::env::temp_dir().join(format!("slooper-v1540-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("fixture dir");
        let path = dir.join(file);
        std::fs::copy(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests")
                .join("fixtures")
                .join("v1540")
                .join(file),
            &path,
        )
        .expect("v1540 fixture (scripts/porting/v66_build_fixtures.sh)");
        // Held open (and never closed) so the counters outlive each load.
        let lib = std::mem::ManuallyDrop::new(
            unsafe { libloading::Library::new(&path) }.expect("dlopen"),
        );
        type Count = unsafe extern "C" fn() -> i32;
        let creates = unsafe { lib.get::<Count>(b"FixtureCreateCount") }.expect("creates");
        let views = unsafe { lib.get::<Count>(b"FixtureViewCount") }.expect("views");

        let first = open(&path, VstKind::V3, 48_000, None).expect("first open");
        assert_eq!(unsafe { creates() }, 1, "one open builds one component");
        assert_eq!(unsafe { views() }, 1, "first open asks for a view");
        assert!(first.entry.has_editor());
        let cached = cached_entries(&path).expect("identity recorded");
        assert_eq!(cached.len(), 1);
        assert_eq!(cached[0].vendor, "Slooper Fixture");

        let second = open(&path, VstKind::V3, 48_000, None).expect("second open");
        assert_eq!(unsafe { creates() }, 2);
        assert_eq!(unsafe { views() }, 1, "the view answer is remembered");
        assert!(second.entry.has_editor());
    }

    /// v1570 (card t_73e482d2): a private copy of the three-plugin suite in a
    /// real bundle, with a moduleinfo.json that (like lsp-plugins') lists no
    /// classes. Returns the bundle and the fixture's per-plugin counters.
    fn v1570_suite(tag: &str) -> (PathBuf, impl Fn(&[u8]) -> [i32; 3]) {
        let (src, arch, bin) = if cfg!(windows) {
            ("v1570-suite.dll", "x86_64-win", "Suite.vst3")
        } else {
            ("v1570-suite.so", "x86_64-linux", "Suite.so")
        };
        let bundle = std::env::temp_dir()
            .join(format!("slooper-v1570-{tag}-{}", std::process::id()))
            .join("Suite.vst3");
        let contents = bundle.join("Contents");
        std::fs::create_dir_all(contents.join(arch)).expect("bundle dir");
        std::fs::create_dir_all(contents.join("Resources")).expect("resources dir");
        let module = contents.join(arch).join(bin);
        std::fs::copy(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests")
                .join("fixtures")
                .join("v1570")
                .join(src),
            &module,
        )
        .expect("v1570 fixture (scripts/porting/v66_build_fixtures.sh)");
        std::fs::write(
            contents.join("Resources").join("moduleinfo.json"),
            r#"{"Name":"Suite","Version":"1.0","Factory Info":{"Vendor":"Slooper Fixture","URL":"","E-Mail":"","Flags":{"Unicode":true}}}"#,
        )
        .expect("moduleinfo");
        // Held open (and never closed) so the counters outlive each load.
        let lib = std::mem::ManuallyDrop::new(
            unsafe { libloading::Library::new(&module) }.expect("dlopen"),
        );
        let counts = move |symbol: &[u8]| {
            type Count = unsafe extern "C" fn(i32) -> i32;
            let f = unsafe { lib.get::<Count>(symbol) }.expect("counter");
            [0, 1, 2].map(|i| unsafe { f(i) })
        };
        (bundle, counts)
    }

    fn v1570_level(entry: &dyn StageEntry) -> f32 {
        let mut out = vec![0.0; VST_BLOCK];
        for _ in 0..4 {
            entry.process(&vec![0.0; VST_BLOCK], &mut out);
        }
        out[VST_BLOCK - 1]
    }

    /// v1570: the scan names every plugin of a suite and builds none of them.
    #[test]
    fn v1570_suite_lists_every_plugin_without_instantiating_any() {
        let (bundle, counts) = v1570_suite("scan");
        let rows = probe_inline(&bundle, VstKind::V3);
        let got: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.instrument)).collect();
        assert_eq!(got, [("Suite Quiet", false), ("Suite Loud", false), ("Suite Synth", true)]);
        assert!(rows.iter().all(|r| r.error.is_none() && r.path == bundle && r.vendor == "Slooper Fixture"));
        let ids: std::collections::BTreeSet<_> = rows.iter().filter_map(|r| r.plugin_id.clone()).collect();
        assert_eq!(ids.len(), 3, "each row has its own class id");
        assert_eq!(counts(b"FixtureCreateCount"), [0, 0, 0], "listing instantiates nothing");

        // A bundle with one plugin lists as it always did.
        let file = if cfg!(windows) { "v66-vst3.dll" } else { "v66-vst3.so" };
        let single = probe_inline(&v66_fixture(file), VstKind::V3);
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].plugin_id, None);
    }

    /// v1570: opening a row opens THAT plugin (heard, not just named), asks
    /// that plugin for its editor, and never shrinks the list on Rescan.
    #[test]
    fn v1570_suite_opens_the_requested_plugin() {
        let (bundle, counts) = v1570_suite("open");
        let rows = probe_inline(&bundle, VstKind::V3);
        let open_row = |id: Option<&str>| open_pid(&bundle, VstKind::V3, id, 48_000, None, None);
        for (i, level) in [(1, 0.5), (2, 0.25), (0, 0.125)] {
            let id = rows[i].plugin_id.as_deref();
            let e = open_row(id).unwrap_or_else(|e| panic!("{}: {e}", rows[i].name)).entry;
            assert_eq!((e.name(), e.plugin_id()), (rows[i].name.as_str(), id));
            assert_eq!(v1570_level(&*e), level, "{} is what sounds", rows[i].name);
            assert!(e.has_editor());
            assert_eq!(counts(b"FixtureViewCount")[i], 1, "{} was asked for its editor", rows[i].name);
            let relisted: Vec<_> = probe_inline(&bundle, VstKind::V3).into_iter().map(|r| r.name).collect();
            assert_eq!(relisted, ["Suite Quiet", "Suite Loud", "Suite Synth"]);
        }
        assert_eq!(counts(b"FixtureCreateCount"), [1, 1, 1]);
        // No id (a save from before v1570) is the first plugin.
        let first = open_row(None).expect("first plugin").entry;
        assert_eq!((first.name(), first.plugin_id()), ("Suite Quiet", rows[0].plugin_id.as_deref()));
        assert_eq!(v1570_level(&*first), 0.125);
        // An id the bundle does not have fails; it must not play another plugin.
        assert!(open_row(Some("00000000000000000000000000000001")).is_err());
    }

    /// Parse the saved stream. vst3-host wraps the plugin's bytes in its
    /// documented envelope (magic | u32 version | u32 component_len |
    /// u32 controller_len | payload...) — unwrap it, then parse the
    /// fixture payload. v165 appended the MIDI observer block after the
    /// original [i32 program, f64 level] (payload now 64 bytes; the first
    /// 12 keep their offsets). Every shape guard is explicit so a foreign
    /// or truncated stream can never false-pass a program assert.
    fn v66_state(save: &[u8]) -> Option<i32> {
        if save.len() < 92 || &save[0..16] != b"VST3HOST_STATE\0\0" {
            return None;
        }
        if u32::from_le_bytes(save[16..20].try_into().ok()?) != 1 {
            return None;
        }
        if u32::from_le_bytes(save[20..24].try_into().ok()?) != 64 {
            return None;
        }
        // save[24..28] = controller-state length (u32::MAX = absent; this
        // fixture's controller IS the component, so whatever the crate
        // captures there is the same payload — not our evidence).
        let level = f64::from_le_bytes(save[32..40].try_into().ok()?);
        if (level - 0.5).abs() > f64::EPSILON {
            return None;
        }
        Some(i32::from_le_bytes(save[28..32].try_into().ok()?))
    }

    // ================= v261 (card t_4f016777): hosted SC bus =================

    fn v261_fixture(name: &str) -> PathBuf {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/v261")
            .join(name);
        assert!(
            p.is_file(),
            "v261 fixture missing: {} (run scripts/porting/v261_build_fixtures.sh)",
            p.display()
        );
        p
    }

    /// Parse the v261 SC fixture's observer payload (its own envelope
    /// layout: component_len == 32, then [i64 in_sum, i64 sc_sum,
    /// i64 blocks, i64 sc_blocks] — see v261_sc_vst3_fixture.c).
    fn v261_state(save: &[u8]) -> Option<(i64, i64, i64, i64)> {
        if save.len() < 60 || &save[0..16] != b"VST3HOST_STATE\0\0" {
            return None;
        }
        if u32::from_le_bytes(save[20..24].try_into().ok()?) != 32 {
            return None;
        }
        let g = |o: usize| -> Option<i64> {
            Some(i64::from_le_bytes(save[o..o + 8].try_into().ok()?))
        };
        Some((g(28)?, g(36)?, g(44)?, g(52)?))
    }

    /// The engine seam in one pin: opening a plugin with a SideChain
    /// bus must (a) OPT INTO the bus (activateBus — otherwise the
    /// fixture never sees a non-null SC buffer) and (b) route
    /// `process_with_sc`'s feed there: the fixture echoes IN + 0.5*SC
    /// sample-exactly, and its state observers count the received key.
    #[test]
    fn v261_sc_vst3_bus_activated_and_fed() {
        let file = if cfg!(windows) { "v261-sc-vst3.dll" } else { "v261-sc-vst3.so" };
        let load = open(v261_fixture(file).as_path(), VstKind::V3, 48_000, None)
            .expect("v261 SC fixture opens");
        let e = &load.entry;
        let n = VST_BLOCK;
        let inp: Vec<f32> = (0..n).map(|i| ((i as f32) * 0.05).sin()).collect();
        let sc = vec![0.2f32; n];
        let mut outp = vec![-999.0f32; n];
        e.process_with_sc(&inp, &sc, &mut outp);
        let mut worst = 0f32;
        for i in 0..n {
            let want = inp[i] + 0.1; // IN + 0.5 * 0.2
            worst = worst.max((outp[i] - want).abs());
        }
        assert!(worst < 1e-5, "OUT != IN + 0.5*SC per-sample (worst {worst})");
        let save = rt(e)
            .save_state()
            .expect("fixture state save");
        let (in_sum, sc_sum, blocks, sc_blocks) = v261_state(&save).expect("observer payload");
        assert!(blocks >= 1 && in_sum > 0, "main bus was fed (blocks {blocks})");
        assert!(sc_blocks >= 1, "the SC bus saw a NON-ZERO feed — activateBus ran");
        assert!(sc_sum > 0, "sc_sum {sc_sum}");
    }

    /// Plain `process` on the SAME SC-capable plugin keeps the historic
    /// law: every input channel carries the mono signal, the (activated
    /// but un-fed) SC bus reads silence — the fixture's key observers
    /// stay at zero and the output is pure echo. Negative control: if
    /// stage_sc leaked stale or dry audio into the SC channels, sc_sum
    /// would be non-zero here.
    #[test]
    fn v261_sc_vst3_unfed_key_stays_silent() {
        let file = if cfg!(windows) { "v261-sc-vst3.dll" } else { "v261-sc-vst3.so" };
        let load = open(v261_fixture(file).as_path(), VstKind::V3, 48_000, None)
            .expect("v261 SC fixture opens");
        let e = &load.entry;
        let n = VST_BLOCK;
        let inp: Vec<f32> = (0..n).map(|i| ((i as f32) * 0.07).sin()).collect();
        let mut outp = vec![-999.0f32; n];
        e.process(&inp, &mut outp);
        let mut worst = 0f32;
        for i in 0..n {
            worst = worst.max((outp[i] - inp[i]).abs());
        }
        assert!(worst < 1e-5, "un-fed SC must leave a pure echo (worst {worst})");
        let save = rt(e)
            .save_state()
            .expect("fixture state save");
        let (in_sum, sc_sum, blocks, sc_blocks) = v261_state(&save).expect("observer payload");
        assert!(blocks >= 1 && in_sum > 0);
        assert_eq!(sc_blocks, 0, "no key presented");
        assert_eq!(sc_sum, 0, "SC channels must be exactly silent");
    }

    /// Entries WITHOUT a side-chain bus (the v66 fixture) must be
    /// bit-identical through the new seam: `process_with_sc` with a
    /// screaming key changes nothing (RtStageEntry's process_sc takes
    /// the sc_channels==0 path; the extra arguments are inert).
    #[test]
    fn v261_sc_entry_without_bus_is_unchanged() {
        let file = v66_lib();
        let a = open(v66_fixture(file).as_path(), VstKind::V3, 48_000, None)
            .expect("v66 fixture A");
        let b = open(v66_fixture(file).as_path(), VstKind::V3, 48_000, None)
            .expect("v66 fixture B");
        let n = VST_BLOCK;
        let inp: Vec<f32> = (0..n).map(|i| ((i as f32) * 0.13).sin()).collect();
        let sc = vec![4.0f32; n];
        let mut oa = vec![0.0f32; n];
        let mut ob = vec![0.0f32; n];
        a.entry.process(&inp, &mut oa);
        b.entry.process_with_sc(&inp, &sc, &mut ob);
        let mut worst = 0f32;
        for i in 0..n {
            worst = worst.max((oa[i] - ob[i]).abs());
        }
        assert_eq!(worst.to_bits(), 0, "no-SC entry diverged through the seam (worst {worst})");
    }

    /// v435 (card t_6aad5b7c): `StageEntry::has_sc_bus` mirrors the
    /// activated SideChain bus - true on the SC fixture, false on the
    /// bus-less v66 fixture (negative control).
    #[test]
    fn v435_vst3_has_sc_bus_follows_the_activated_bus() {
        let sc = if cfg!(windows) { "v261-sc-vst3.dll" } else { "v261-sc-vst3.so" };
        let plain = v66_lib();
        let a = open(v261_fixture(sc).as_path(), VstKind::V3, 48_000, None).expect("sc fixture");
        let b = open(v66_fixture(plain).as_path(), VstKind::V3, 48_000, None).expect("plain fixture");
        assert!(StageEntry::has_sc_bus(&*a.entry), "SC bus plugin reports a bus");
        assert!(!StageEntry::has_sc_bus(&*b.entry), "bus-less plugin reports none");
    }

    /// REAL-WORLD rig (card t_4f016777, slow tier): the host-set's
    /// Surge XT Effects VST3 declares a `Sidechain` (busType 1) input
    /// bus on its FIRST class — the exact topology open() must detect,
    /// activate, and feed without destabilising a heavyweight plugin.
    /// Skips gracefully when the rig isn't installed (CI runners).
    #[test]
    #[ignore = "slow-tier: dlopen real-world plugin (~2s)"]
    fn v261_sc_real_surge_effects_opens_with_sc_bus() {
        let rig = std::path::PathBuf::from(crate::test_real_home())
            .join("AudioFOSS")
            .join("vst3")
            .join("Surge XT Effects.vst3");
        // Linux .vst3 is a BUNDLE DIRECTORY; open() resolves the
        // Contents/x86_64-linux module internally (vst3-host's loader).
        if !rig.is_dir() {
            eprintln!("skip: {} is not installed", rig.display());
            return;
        }
        let load = match open(rig.as_path(), VstKind::V3, 48_000, None) {
            Ok(l) => l,
            Err(e) => panic!("Surge XT Effects must open through the v261 path: {e}"),
        };
        let e = &load.entry;
        assert!(!e.is_dead(), "SC activation must not park the entry");
        // Feed a hard key + a hard main signal for a few blocks: the
        // side-chain channel must be accepted by the plugin every block
        // (a mis-sized buffer shows up as a process error / parked
        // entry), and the plugin must still produce its own output.
        let n = VST_BLOCK;
        let inp: Vec<f32> = (0..n).map(|i| if i % 997 == 0 { 0.9 } else { 0.3 * ((i as f32) * 0.05).sin() }).collect();
        let sc: Vec<f32> = (0..n).map(|i| if i % 131 == 0 { 1.0 } else { 0.0 }).collect();
        let mut outp = vec![0.0f32; n];
        for _ in 0..8 {
            StageEntry::process_with_sc(&**e, &inp, &sc, &mut outp);
        }
        assert!(!e.is_dead(), "plugin survived the SC feed");
        // Deterministic contrast: the SAME main input with a silent key
        // must produce the SAME bytes iff the effect ignores SC by
        // default (no SC-routed FX loaded) — either outcome is legal
        // plugin behavior; entry health is the pin.
        let mut plain = vec![0.0f32; n];
        for _ in 0..8 {
            StageEntry::process_with_sc(&**e, &inp, &vec![0.0f32; n][..], &mut plain);
        }
        let _ = (outp, plain); // comparison is informational, not asserted
    }

    /// The host must SEE the program surface: unit-0 list names in order,
    /// the initial program, and the flag that keeps the program-change
    /// cell OUT of the generic knob grid while the mirror still carries
    /// it (writable — the editor relay and the runtime write need it; the
    /// fixture sets kIsHidden, so this also pins that the crate does NOT
    /// filter hidden params out of the mirror).
    #[test]
    fn v66_vst3_program_surface_enumerated() {
        let file = v66_lib();
        let load = open(v66_fixture(file).as_path(), VstKind::V3, 48_000, None)
            .expect("v66 fixture opens");
        let e = &load.entry;
        assert_eq!(
            e.programs(),
            vec!["init", "pluck", "bass", "lead"],
            "names, in order"
        );
        assert_eq!(e.current_program(), Some(0), "fixture boots at program 0");
        let prog = e
            .descs()
            .iter()
            .find(|d| d.program_change)
            .expect("program-change param visible in the mirror");
        assert_eq!(prog.id, 1000, "the fixture's kIsProgramChange id");
        assert!(prog.writable, "relay + runtime write need the cell writable");
        assert_eq!(e.descs().iter().filter(|d| d.program_change).count(), 1);
        let level = e.descs().iter().find(|d| d.id == 100).expect("level param");
        assert!(!level.program_change, "plain param must not carry the flag");
    }

    /// The combo must reach the LIBRARY, not just the host cache: select
    /// pushes through the parameter mirror, `process` relays it as a
    /// parameter point (the crate pulls it into the controller inside the
    /// process cycle), and the fixture's own saveState reports the moved
    /// program — the same evidence chain as the v62 VST2 dispatcher pin.
    #[test]
    fn v66_vst3_select_program_reaches_library() {
        let file = v66_lib();
        let load = open(v66_fixture(file).as_path(), VstKind::V3, 48_000, None)
            .expect("v66 fixture opens");
        let e = &load.entry;
        assert!(e.select_program(3), "valid select accepted");
        assert_eq!(e.current_program(), Some(3));
        assert!(!e.select_program(9), "out-of-range refused host-side");
        assert_eq!(e.current_program(), Some(3), "refusal leaves state alone");
        // Relay: drive the process pump so the pending mirror change is
        // handed to the plugin (this is the RT block loop offline).
        let inp = vec![0.0f32; 8192];
        let mut outp = vec![0.0f32; 8192];
        for _ in 0..4 {
            e.process(&inp, &mut outp);
        }
        let save = rt(e)
            .save_state()
            .expect("fixture state save");
        assert_eq!(
            v66_state(&save),
            Some(3),
            "the LIBRARY holds program 3 after the relay (state stream = {save:?})"
        );
    }

    /// Save/load (goal 5): a project's saved program must be LIVE on the
    /// reopened instance — applied through the plugin's own select path
    /// before the parameter snapshot is taken, so plugin and host cache
    /// cannot disagree. Out-of-range values leave the plugin's own choice.
    #[test]
    fn v66_vst3_saved_program_restored_at_open() {
        let file = v66_lib();
        let load = open_with_state(
            v66_fixture(file).as_path(),
            VstKind::V3,
            48_000,
            None,
            Some(&VstPatch {
                chunk: Vec::new(),
                params: Vec::new(),
                program: Some(2),
            }),
        )
        .expect("restore open");
        assert_eq!(load.entry.current_program(), Some(2), "cache reflects restore");
        let save = rt(&load.entry)
            .save_state()
            .expect("state save");
        assert_eq!(
            v66_state(&save),
            Some(2),
            "the program-change param really moved inside the plugin"
        );
        // Out-of-range: ignored, plugin keeps its own boot program.
        let load2 = open_with_state(
            v66_fixture(file).as_path(),
            VstKind::V3,
            48_000,
            None,
            Some(&VstPatch {
                chunk: Vec::new(),
                params: Vec::new(),
                program: Some(99),
            }),
        )
        .expect("out-of-range restore open");
        assert_eq!(load2.entry.current_program(), Some(0), "bogus value ignored");
    }

    // ---- v119 (t_9ffd5d49): total program-index mapping ----------------
    //
    // Pre-v119, refresh_program kept its OWN inline copy of the
    // normalized->index mapping: `let n = (len-1) as f32;
    // (get(k)*n).round().clamp(0.0, n) as i32` — no count<2 guard (the
    // sibling select_program guards `.max(1)`; norm_to_program guards
    // `count <= 1`), so a single-program plugin got a degenerate clamp
    // chain, and — the real class — a NaN mirror cell produced
    // `NaN as i32`: an FP-int cast on NaN. (VstParams::set's
    // clamp(0.0,1.0) is NaN-preserving, so a relayed NaN survives to
    // the cell; ±inf is normalized to finite by that same clamp —
    // both facts asserted by the fixture pin below.) Today x64
    // saturates the cast to 0; by construct nothing guaranteed it.
    // v119 makes norm_to_program the single TOTAL source
    // and routes every program-index read through it.

    /// The shared mapping must be TOTAL: count<2 and non-finite input
    /// resolve to program 0 before any FP-int cast; the finite mapping
    /// (nearest, clamp to [0, count-1]) is unchanged from pre-fix.
    #[test]
    fn v119_norm_to_program_is_total() {
        for &v in &[0.0f64, 1.0, 0.5, -3.0, 1e30] {
            assert_eq!(norm_to_program(v, 1), 0, "single program: v={v} must land on 0");
            assert_eq!(norm_to_program(v, 0), 0, "no programs: v={v} must land on 0");
        }
        for &count in &[0usize, 1, 2, 4] {
            assert_eq!(norm_to_program(f64::NAN, count), 0, "NaN never reaches the cast");
            assert_eq!(norm_to_program(f64::INFINITY, count), 0, "+inf likewise");
            assert_eq!(norm_to_program(f64::NEG_INFINITY, count), 0, "-inf likewise");
        }
        assert_eq!(norm_to_program(0.0, 4), 0);
        assert_eq!(norm_to_program(1.0 / 3.0, 4), 1);
        assert_eq!(norm_to_program(0.5, 5), 2, "nearest, ties away from zero");
        assert_eq!(norm_to_program(1.0, 4), 3);
        assert_eq!(norm_to_program(2.0, 4), 3, "clamped high");
        assert_eq!(norm_to_program(-0.5, 4), 0, "clamped low");
        assert_eq!(norm_to_program(f32::MAX as f64, 4), 3, "huge finite stays defined");
    }

    /// Anti-drift invariant: the program-index mapping is SINGLE-SOURCE.
    /// refresh_program must route through norm_to_program (no inline
    /// (len-1) f32 math), and norm_to_program must keep its totality
    /// guard. Sabotage-proven both polarities: restoring the old inline
    /// line trips the negative needle; deleting the call or the guard
    /// trips a positive one.
    #[test]
    fn v119_program_mapping_single_source() {
        let src = include_str!("./vsthost.rs");
        // Extract a function body by brace matching from its signature.
        fn body_of<'a>(src: &'a str, sig: &str) -> &'a str {
            let start = src.find(sig).unwrap_or_else(|| panic!("no {sig:?} in source"));
            let open = start + src[start..].find('{').expect("opening brace");
            let mut depth = 0usize;
            for (i, ch) in src[open..].char_indices() {
                match ch {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            return &src[open..open + i + 1];
                        }
                    }
                    _ => {}
                }
            }
            panic!("unbalanced body for {sig:?}");
        }
        // concat! splits every needle so no polarity can pass vacuously
        // off this pin's own literals (same-file source-scan doctrine).
        let refresh = body_of(src, "pub fn refresh_program(&self)");
        assert!(
            refresh.contains(concat!("norm_to_program(self.", "params.get(k) as f64")),
            "refresh_program must route the program read through the shared mapping"
        );
        assert!(
            !refresh.contains(concat!("(self.programs.len()", " - 1) as f32")),
            "no inline (len-1) mapping may return to refresh_program"
        );
        let shared = body_of(src, "fn norm_to_program");
        assert!(
            shared.contains(concat!("count <= 1 || ", "!v.is_finite()")),
            "norm_to_program must keep the count<2 + non-finite guard"
        );
    }

    /// Behavior through the REAL v66 VST3 fixture (4 programs): finite
    /// mirror edits (a hosted editor relaying a program change, or the
    /// combo) adopt on the next refresh and not before it, a
    /// non-finite cell resolves to a DEFINED program 0 (no poison, no
    /// panic), and the select -> mirror -> refresh round-trip holds for
    /// every program — writer and reader agree.
    #[test]
    fn v119_refresh_program_vst3_mirror() {
        let file = v66_lib();
        let load = open(v66_fixture(file).as_path(), VstKind::V3, 48_000, None)
            .expect("v66 fixture opens");
        let e = &load.entry;
        let k = e
            .descs()
            .iter()
            .position(|d| d.program_change)
            .expect("program cell");
        // A relayed editor edit waits for the refresh tick.
        e.params().set(k, 1.0 / 3.0);
        assert_eq!(e.current_program(), Some(0), "not adopted before a refresh tick");
        for &(v, want) in &[
            (0.0f32, 0usize),
            (1.0 / 3.0, 1),
            (0.5, 2),
            (1.0, 3),
            (2.0, 3),
            (-0.5, 0),
        ] {
            e.params().set(k, v);
            e.refresh_program();
            assert_eq!(
                e.current_program(),
                Some(want),
                "mirror {v} adopts as program {want}"
            );
        }
        // Non-finite mirror cells stay DEFINED, each via the boundary
        // that actually holds (measured, not assumed): VstParams::set
        // clamps ±inf to finite 1.0/0.0 AT THE WRITE (Rust clamp passes
        // NaN through — NaN vs bounds compares false), so NaN is the
        // only non-finite value that ever reaches the mapping, and the
        // shared guard resolves it to program 0 before any FP-int cast.
        e.params().set(k, f32::NAN);
        e.refresh_program();
        assert_eq!(e.current_program(), Some(0), "NaN cell: guard resolves program 0");
        e.params().set(k, f32::INFINITY);
        e.refresh_program();
        assert_eq!(
            e.current_program(),
            Some(e.programs().len() - 1),
            "+inf: set() clamps the cell to 1.0 -> last program"
        );
        e.params().set(k, f32::NEG_INFINITY);
        e.refresh_program();
        assert_eq!(e.current_program(), Some(0), "-inf: set() clamps the cell to 0.0 -> first program");
        // Writer/read round-trip through the mirror, every program.
        for i in 0..e.programs().len() {
            assert!(e.select_program(i), "select {i}");
            e.refresh_program();
            assert_eq!(e.current_program(), Some(i), "select->refresh round-trip {i}");
        }
    }

    // ---- v78 (TS-015): multi-part runtime program change ----------------
    //
    // Fixture: scripts/porting/v78_multi_fixture.c — TWO units, each with
    // its OWN program list + kIsProgramChange parameter (unit 0 "drums"
    // param 1000: kit-a/kit-b/kit-c; unit 1 "synth" param 1001:
    // warm/bright). The state stream is [i32 kit, i32 patch, f64 level],
    // so save_state proves WHICH unit's cell moved: a host that wired the
    // foreign unit's cell (or skipped the probe restore) fails the
    // `patch == 0` half or the boot-program asserts, loudly.

    fn v78_fixture() -> PathBuf {
        let file = if cfg!(windows) {
            "v78-vst3-multi.dll"
        } else {
            "v78-vst3-multi.so"
        };
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/v78")
            .join(file);
        assert!(
            p.is_file(),
            "V78 fixture missing: {} (run scripts/porting/v78_build_fixtures.sh)",
            p.display()
        );
        p
    }

    /// Envelope unwrap identical to v66_state, then parse the v78 payload
    /// [i32 kit, i32 patch, f64 level] (16 bytes). Same explicit shape
    /// guards — a foreign or truncated stream can never false-pass.
    fn v78_programs(save: &[u8]) -> Option<(i32, i32)> {
        if save.len() < 44 || &save[0..16] != b"VST3HOST_STATE\0\0" {
            return None;
        }
        if u32::from_le_bytes(save[16..20].try_into().ok()?) != 1 {
            return None;
        }
        if u32::from_le_bytes(save[20..24].try_into().ok()?) != 16 {
            return None;
        }
        let level = f64::from_le_bytes(save[36..44].try_into().ok()?);
        if (level - 0.5).abs() > f64::EPSILON {
            return None;
        }
        Some((
            i32::from_le_bytes(save[28..32].try_into().ok()?),
            i32::from_le_bytes(save[32..36].try_into().ok()?),
        ))
    }

    /// Acceptance 3 (entry half): a multi-part plugin's program surface
    /// resolves — the unit-0 list names, a RESOLVED current program (not
    /// the v66 -1/"(unknown)"), and both program-change cells present in
    /// the descriptor list (the UI hides them from the knob grid; the
    /// mapped one drives the mirror).
    #[test]
    fn v78_vst3_multi_unit_programs_resolved() {
        let load = open(v78_fixture().as_path(), VstKind::V3, 48_000, None)
            .expect("v78 fixture opens");
        let e = &load.entry;
        assert_eq!(
            e.programs(),
            vec!["kit-a", "kit-b", "kit-c"],
            "the enumerated unit is the unit-0 (drums) list — never the foreign unit's"
        );
        assert_eq!(
            e.current_program(),
            Some(0),
            "the combo resolves a name for a multi-part plugin (v66 reported None / \"(unknown)\")"
        );
        let pc: Vec<u32> = e
            .descs()
            .iter()
            .filter(|d| d.program_change)
            .map(|d| d.id)
            .collect();
        assert_eq!(pc, vec![1000, 1001], "both units' cells are in the mirror");
        assert!(e.select_program(2), "runtime select is ACCEPTED for the mapped unit");
        assert_eq!(e.current_program(), Some(2));
        assert!(!e.select_program(3), "out-of-range stays refused host-side");
        assert_eq!(e.current_program(), Some(2), "a refusal leaves state alone");
        e.refresh_program();
        assert_eq!(e.current_program(), Some(2), "refresh re-reads the mapped cell");
    }

    /// Acceptance 2: the runtime change must land INSIDE the LIBRARY on
    /// the unit whose list the combo shows — and must NOT touch the
    /// foreign unit's program (that half is the foreign-cell sabotage
    /// tripwire: wire param 1001 instead of 1000 and `patch` moves).
    #[test]
    fn v78_vst3_multi_unit_select_reaches_own_unit() {
        let load = open(v78_fixture().as_path(), VstKind::V3, 48_000, None)
            .expect("v78 fixture opens");
        let e = &load.entry;
        assert!(e.select_program(2));
        // Drive the process pump so the mirror change relays through the
        // runner ring (offline shape of the RT block loop, v66 doctrine).
        let inp = vec![0.0f32; 8192];
        let mut outp = vec![0.0f32; 8192];
        for _ in 0..4 {
            e.process(&inp, &mut outp);
        }
        let save = rt(e)
            .save_state()
            .expect("fixture state save");
        assert_eq!(
            v78_programs(&save),
            Some((2, 0)),
            "kit 2 landed in the library; the synth unit's cell stayed put (state = {save:?})"
        );
    }

    /// The probe must leave NOTHING behind on a fresh open: it moves the
    /// mapped cell to discover it, learns the boot program from the value
    /// snapshot, and re-selects that program before the snapshot is taken
    /// (fresh-open doctrine: the plugin ends where it started). Strip the
    /// final restore write and `kit` stays at the probe index — red.
    #[test]
    fn v78_vst3_multi_unit_probe_restores_boot_program() {
        let load = open(v78_fixture().as_path(), VstKind::V3, 48_000, None)
            .expect("v78 fixture opens");
        let save = rt(&load.entry)
            .save_state()
            .expect("state save");
        assert_eq!(
            v78_programs(&save),
            Some((0, 0)),
            "no probe residue: both units rest on their boot program (state = {save:?})"
        );
        assert_eq!(load.entry.current_program(), Some(0));
    }

    /// Save/load round-trip on a multi-part entry: the project's saved
    /// program is applied through the plugin's own select path during the
    /// open (after the probe mapped the cell) and read back; an
    /// out-of-range value leaves the plugin on its boot program.
    #[test]
    fn v78_vst3_multi_unit_saved_program_restored() {
        let load = open_with_state(
            v78_fixture().as_path(),
            VstKind::V3,
            48_000,
            None,
            Some(&VstPatch {
                chunk: Vec::new(),
                params: Vec::new(),
                program: Some(1),
            }),
        )
        .expect("restore open");
        assert_eq!(load.entry.current_program(), Some(1), "cache reflects restore");
        let save = rt(&load.entry)
            .save_state()
            .expect("state save");
        assert_eq!(
            v78_programs(&save),
            Some((1, 0)),
            "the kit cell really moved inside the plugin; foreign unit untouched"
        );
        let load2 = open_with_state(
            v78_fixture().as_path(),
            VstKind::V3,
            48_000,
            None,
            Some(&VstPatch {
                chunk: Vec::new(),
                params: Vec::new(),
                program: Some(99),
            }),
        )
        .expect("out-of-range restore open");
        assert_eq!(load2.entry.current_program(), Some(0), "bogus value ignored");
    }

    /// v73 (S8) end-to-end verdict pin: an editor probe of a plugin
    /// whose TEARDOWN traps must come back Safe. sfizz 1.2.3 — the S8
    /// rig — opens its editor perfectly, then `__builtin_trap()`s at
    /// process exit (LeakDetector.h:60); pre-v73 the parent read that
    /// SIGTRAP as an editor crash (exit 133 measured on the user rig)
    /// and BANNED the healthy editor forever. Spawns the real app
    /// binary as the probe child: production build, so the suite-side
    /// hush is NOT armed there — the child survives ONLY on the v73
    /// `_exit`-at-the-milestone path. Skips without sfizz or without
    /// an X display (CI-safe; Windows-safe via cfg).
    #[cfg(unix)]
    #[test]
    #[ignore = "slow-tier: spawns an app probe child that dlopens sfizz against a live X server"]
    fn v73_sfizz_probe_survives_vendor_teardown() {
        use std::process::{Command, Stdio};
        const SFIZZ: &str = "/usr/lib/vst3/sfizz.vst3";
        if !std::path::Path::new(SFIZZ).exists() {
            eprintln!("skip: {SFIZZ} is not installed");
            return;
        }
        if std::env::var_os("DISPLAY").is_none() {
            eprintln!("skip: no X display");
            return;
        }
        let exe = crate::test_app_exe()
            .expect("no app binary: run `cargo build --bins` in this profile first");
        let mut child = Command::new(&exe)
            .env("SLOOPER_EDITOR_PROBE", "V3")
            .env("SLOOPER_EDITOR_PROBE_PATH", SFIZZ)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn probe child");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(90);
        let st = loop {
            match child.try_wait().expect("try_wait") {
                Some(st) => break st,
                None if std::time::Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("probe child exceeded 90 s (hang class)");
                }
                None => std::thread::sleep(std::time::Duration::from_millis(250)),
            }
        };
        // Pre-fix this was None(signal SIGTRAP). Exit 0 is the ONLY
        // survivable success (2 = load failure would also dodge the
        // trap without proving anything — it must be 0: editor opened).
        assert_eq!(
            st.code(),
            Some(0),
            "sfizz editor probe must be Safe despite the teardown trap (v73); \
             status = {st:?}"
        );
    }

    // ---- v103 (card t_62c5a14e): per-track pitch-bend range ----

    /// The rescale LAW, independent of any plugin: roll-space bends
    /// (full scale ±12 st, midipat law) keep their written semitone depth
    /// inside the track range and WALL at the range beyond it. R=0 parks
    /// the wheel (bend off). These numbers are hand-derived from the
    /// midipat law, NOT from `bend_rescale` itself.
    #[test]
    fn v103_bend_rescale_law() {
        assert_eq!(DEFAULT_BEND_RANGE, 2, "industry-default ±2 st");
        assert_eq!(bend_rescale(8192, 5), 8192, "center stays center");
        assert_eq!(bend_rescale(16383, 0), 8192, "range 0 disables (up)");
        assert_eq!(bend_rescale(0, 0), 8192, "range 0 disables (down)");
        // +3 st roll bend (midipat: 8192 + round(3/12*8191) = 10240).
        let up3 = 10240u16;
        // R=12: identity-ish (full scale already ±12).
        assert_eq!(bend_rescale(up3, 12), 10240, "±12 preserves the roll law");
        // R=6: 3 st of a 6 st wheel = half deflection = 8192 + round(3/6*8191) = 12288.
        assert_eq!(bend_rescale(up3, 6), 12288, "depth preserved within range");
        // R=1: 3 st demands 24576 counts — clamps to the wheel top.
        assert_eq!(bend_rescale(up3, 1), 16383, "deeper bends clamp up");
        // -4 st roll bend (8192 - round(4/12*8191) = 5462), R=2: walls low.
        assert_eq!(bend_rescale(5462, 2), 1, "deeper bends clamp down");
        // -4 st with R=8: quarter deflection = 8192 - round(4/8*8191) = 4097.
        assert_eq!(bend_rescale(5462, 8), 4097, "negative depth preserved");
        // The user-visible ceiling: audible depth is min(|st|, range), and
        // roll space itself ends at ±12 st. (Z-drawn curves are not on this
        // ladder: see v167_curve_hosted_full_range.)
        let st = crate::midipat::st_to_bend;
        assert_eq!(bend_rescale(st(12.0), 12), 16383, "range 12: wheel top = plugin full");
        assert_eq!(bend_rescale(st(-12.0), 12), 1, "range 12: wheel bottom = plugin floor");
        assert_eq!(bend_rescale(st(6.0), 12), 12288, "range 12: +6 st is half deflection");
        assert_eq!(bend_rescale(st(12.0), 2), 16383, "range 2: wheel saturates");
        assert_eq!(st(13.0), st(12.0), "roll space ends at ±12 st");
    }

    /// RPN0 must REACH THE LIBRARY, not just the host: the w6 fixture
    /// parses every effProcessEvents block and counts CC6 writes that
    /// land while RPN slot 0/0 is selected (opcode 9000), the last MSB
    /// (9001) / LSB (9002), and the last 14-bit bend (9003, +1-coded).
    /// Expected per first block with a ch2 bend: EXACTLY two CC6 writes
    /// — the eager init burst on ch0 (block head) + the reactive burst
    /// immediately before the ch2 bend (its channel had not announced).
    /// A second bend on the SAME channel must add no burst.
    #[test]
    fn v103_vst2_rpn0_observed_at_plugin() {
        let (file, fixture) = w6_vst2_copy("v103rpn");
        let load = open(&fixture, VstKind::V2, 48_000, None)
            .unwrap_or_else(|e| panic!("{file} opens: {e}"));
        let e = &load.entry;
        e.set_bend_range(7);
        let rt = rt(e);
        assert_eq!(rt.v2_probe(9000), 0, "fresh instance has seen no CC6 yet");
        let inp = vec![0.0f32; 1024]; // two VST_BLOCKs
        let mut outp = vec![0.0f32; 1024];
        // +3 st on channel 2 (midipat law: raw 10240).
        let raw = 10240u16;
        let lo = (raw & 0x7F) as u8;
        let hi = ((raw >> 7) & 0x7F) as u8;
        e.process_with_midi(&inp, &mut outp, &[(16, [0xE2, lo, hi])]);
        assert_eq!(rt.v2_probe(9000), 2, "eager ch0 burst + reactive ch2 burst");
        assert_eq!(rt.v2_probe(9001), 7, "RPN0 data-MSB = the track range (st)");
        assert_eq!(rt.v2_probe(9002), 0, "RPN0 data-LSB = 0 cents");
        let got = rt.v2_probe(9003);
        assert_ne!(got, 0, "a pitch bend reached the plugin");
        assert_eq!(
            got - 1,
            bend_rescale(raw, 7) as isize,
            "bend rescaled to the ±7 st wheel the plugin was told about"
        );
        // Same channel again: range already announced — no re-burst.
        e.process_with_midi(&inp, &mut outp, &[(8, [0xE2, lo, hi])]);
        assert_eq!(rt.v2_probe(9000), 2, "no RPN0 re-burst per bend");
        // A NEW channel gets its own burst (RPN state is per-channel).
        e.process_with_midi(&inp, &mut outp, &[(8, [0xE3, lo, hi])]);
        assert_eq!(rt.v2_probe(9000), 3, "per-channel announce on ch3");
        assert_eq!(e.midi_drops(), 0, "the burst never overflows the queue");
    }

    /// v520 (card t_d2de8ad2): the transport the engine pushes through
    /// `StageEntry::set_transport` for a given tempo / signature.
    fn v520_tp(playing: bool, bpm: f64, num: u32, den: u32) -> HostTransport {
        HostTransport {
            playing,
            bpm,
            num,
            den,
            sample_rate: 48_000.0,
            pos_samples: 0,
            pos_q: 0.0,
            bar_start_q: 0.0,
            bar_number: 0,
        }
    }

    fn v520_open_vst2(tag: &str) -> VstLoad {
        let file = if cfg!(windows) { "w6-vst2.dll" } else { "w6-vst2.so" };
        let dir = w6_temp_dir(tag);
        let fixture = dir.join(file);
        std::fs::copy(w6_fixture(file), &fixture).unwrap();
        open(&fixture, VstKind::V2, 48_000, None).unwrap_or_else(|e| panic!("{file} opens: {e}"))
    }

    /// Parse the v520 transport fixture's state payload (envelope as v261:
    /// component_len == 64, then 8 x i64 at offset 28): [tempo_milli,
    /// sig_num, sig_den, playing, ppq_milli, blocks, null_ctx, state].
    fn v520_state(save: &[u8]) -> Option<[i64; 8]> {
        if save.len() < 92 || &save[0..16] != b"VST3HOST_STATE\0\0" {
            return None;
        }
        if u32::from_le_bytes(save[20..24].try_into().ok()?) != 64 {
            return None;
        }
        let mut o = [0i64; 8];
        for (k, v) in o.iter_mut().enumerate() {
            *v = i64::from_le_bytes(save[28 + 8 * k..36 + 8 * k].try_into().ok()?);
        }
        Some(o)
    }

    fn v520_vst3_obs(e: &Arc<dyn StageEntry>) -> [i64; 8] {
        let save = rt(e)
            .save_state()
            .expect("fixture state save");
        v520_state(&save).expect("v520 observer payload")
    }

    /// v520 VST3: the runner's `ProcessContext` kept AudioConfig's 120 BPM
    /// 4/4 (RtControl::set_tempo / set_time_signature / set_playing had
    /// ZERO callers). Pushed transport must land in the plugin's context:
    /// tempo, signature, playing, and a ppq that advances per block.
    /// Negative control first: before any push the plugin sees the vendor
    /// default (120 BPM 4/4) — the exact bug.
    #[test]
    fn v520_vst3_host_tempo_reaches_plugin() {
        let file = if cfg!(windows) { "v520-tp-vst3.dll" } else { "v520-tp-vst3.so" };
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v520").join(file);
        assert!(p.is_file(), "v520 fixture missing: {} (run scripts/porting/v520_build_fixtures.sh)", p.display());
        let load = open(p.as_path(), VstKind::V3, 48_000, None).expect("v520 fixture opens");
        let e = &load.entry;
        let inp = vec![0.0f32; 1024]; // two VST_BLOCKs
        let mut outp = vec![0.0f32; 1024];
        e.process(&inp, &mut outp);
        let o = v520_vst3_obs(e);
        assert!(o[5] >= 2, "fixture processed blocks (vacuity guard) {o:?}");
        assert_eq!(o[0], 120_000, "no push = the vendor default 120 BPM (the bug)");
        assert_eq!((o[1], o[2]), (4, 4), "no push = 4/4");
        // Push 90 BPM 3/4 playing from timeline 0.
        e.set_transport(&v520_tp(true, 90.0, 3, 4));
        e.process(&inp, &mut outp);
        let o = v520_vst3_obs(e);
        assert_eq!(o[0], 90_000, "tempo 90 BPM reached the plugin (not 120) {o:?}");
        assert_eq!((o[1], o[2]), (3, 4), "signature reached the plugin");
        assert_eq!(o[3], 1, "playing flag");
        assert_eq!(o[4], 16, "ppq at the 2nd internal block = 512 samples @ 90 BPM");
        // A tempo + signature change + stop reaches the plugin next call.
        e.set_transport(&v520_tp(false, 137.0, 7, 8));
        e.process(&inp, &mut outp);
        let o = v520_vst3_obs(e);
        assert_eq!(o[0], 137_000, "tempo change reached the plugin {o:?}");
        assert_eq!((o[1], o[2]), (7, 8));
        assert_eq!(o[3], 0, "stopped transport reads not-playing");
        // Idle placeholder is refused: tempo unchanged.
        e.set_transport(&HostTransport::idle());
        e.process(&inp, &mut outp);
        assert_eq!(v520_vst3_obs(e)[0], 137_000, "idle never overwrites a real tempo");
    }

    /// v520 VST2: a hosted plugin asking `getTime` must read the PROJECT
    /// tempo / signature / playing flag the engine pushed — not the
    /// pre-v520 null (every plugin fell back to 120 BPM). Negative
    /// control first: with NO push the fixture's getTime answers null.
    #[test]
    fn v520_vst2_host_tempo_reaches_plugin() {
        let load = v520_open_vst2("v520v2");
        let e = &load.entry;
        let rt = rt(e);
        let inp = vec![0.0f32; 1024]; // two VST_BLOCKs
        let mut outp = vec![0.0f32; 1024];
        e.process(&inp, &mut outp);
        assert!(rt.v2_probe(9015) >= 2, "fixture processed blocks (vacuity guard)");
        assert!(rt.v2_probe(9014) >= 2, "unpushed transport = getTime null (historic)");
        assert_eq!(rt.v2_probe(9009), 0, "no tempo ever observed before a push");
        // Push 90 BPM 3/4 playing: the plugin must see exactly that.
        e.set_transport(&v520_tp(true, 90.0, 3, 4));
        e.process(&inp, &mut outp);
        assert_eq!(rt.v2_probe(9009), 90_000, "tempo 90 BPM reached the plugin (not 120)");
        assert_eq!(rt.v2_probe(9010), 3, "signature numerator");
        assert_eq!(rt.v2_probe(9011), 4, "signature denominator");
        assert_eq!(rt.v2_probe(9012), 1, "playing flag");
        // Second internal block starts 512 samples in: 512*90/(60*48000) q.
        assert_eq!(rt.v2_probe(9013), 16, "ppq advanced to the internal block start");
        // A tempo change reaches the plugin on the next call.
        e.set_transport(&v520_tp(false, 137.0, 7, 8));
        e.process(&inp, &mut outp);
        assert_eq!(rt.v2_probe(9009), 137_000, "tempo change reached the plugin");
        assert_eq!(rt.v2_probe(9010), 7);
        assert_eq!(rt.v2_probe(9011), 8);
        assert_eq!(rt.v2_probe(9012), 0, "stopped transport reads not-playing");
        // The idle snapshot (bpm 0) is refused: tempo stays 137.
        e.set_transport(&HostTransport::idle());
        e.process(&inp, &mut outp);
        assert_eq!(rt.v2_probe(9009), 137_000, "idle placeholder never overwrites a real tempo");
    }

    /// Range changes must RE-ANNOUNCE: eager ch0 burst at the next block
    /// head, and the per-channel mask reset means every channel's NEXT
    /// bend carries the new value first (race-free for channels 1..15).
    #[test]
    fn v103_vst2_rpn_resent_after_range_change() {
        let (file, fixture) = w6_vst2_copy("v103chg");
        let load = open(&fixture, VstKind::V2, 48_000, None)
            .unwrap_or_else(|e| panic!("{file} opens: {e}"));
        let e = &load.entry;
        let rt = rt(e);
        let inp = vec![0.0f32; 1024];
        let mut outp = vec![0.0f32; 1024];
        // Block 1, untouched range: the default ±2 is announced on init.
        e.process(&inp, &mut outp);
        assert_eq!(rt.v2_probe(9000), 1, "init burst");
        assert_eq!(rt.v2_probe(9001), 2, "default range announced");
        // UI moves the track to 5 st: next block head re-bursts eagerly.
        e.set_bend_range(5);
        e.process(&inp, &mut outp);
        assert_eq!(rt.v2_probe(9000), 2, "change burst at block head");
        assert_eq!(rt.v2_probe(9001), 5, "new range announced");
        // ch1's mask bit was cleared with the change → its next bend is
        // preceded by its own burst, and the bend rides the NEW scale.
        let raw = 10240u16;
        let lo = (raw & 0x7F) as u8;
        let hi = ((raw >> 7) & 0x7F) as u8;
        e.process_with_midi(&inp, &mut outp, &[(4, [0xE1, lo, hi])]);
        assert_eq!(rt.v2_probe(9000), 3, "ch1 re-announces after the change");
        assert_eq!(rt.v2_probe(9001), 5, "the re-burst carries 5, not 2");
        assert_eq!(
            rt.v2_probe(9003) - 1,
            bend_rescale(raw, 5) as isize,
            "rescale adopts the changed range"
        );
    }

    /// v104 (card t_0ab25d9a): poly aftertouch (0xA0) must REACH VST2
    /// plugins — the w6 fixture counts 0xA0 messages (opcode 9004) and
    /// records the last `(channel << 8) | note` (9005) and pressure
    /// (9006). VST2 forwarded every raw status byte since v37, so this
    /// pin is the REGRESSION GUARD for the status class whose sibling
    /// (CLAP) silently dropped it; sabotage = filtering 0xA0 out of the
    /// one-call-per-block event batch (process_inner's VST2 arm).
    #[test]
    fn v104_vst2_poly_at_observed_at_plugin() {
        let (file, fixture) = w6_vst2_copy("v104poly");
        let load = open(&fixture, VstKind::V2, 48_000, None)
            .unwrap_or_else(|e| panic!("{file} opens: {e}"));
        let e = &load.entry;
        let rt = rt(e);
        assert_eq!(rt.v2_probe(9004), 0, "fresh instance has seen no 0xA0");
        assert_eq!(rt.v2_probe(9005), -1, "no poly-AT note recorded yet");
        assert_eq!(rt.v2_probe(9006), -1, "no poly-AT pressure yet");
        let inp = vec![0.0f32; 1024]; // two VST_BLOCKs
        let mut outp = vec![0.0f32; 1024];
        // ch2, note 64, pressure 100 — one message mid-span.
        e.process_with_midi(&inp, &mut outp, &[(32, [0xA2, 64, 100])]);
        assert_eq!(rt.v2_probe(9004), 1, "the 0xA0 reached processEvents");
        assert_eq!(rt.v2_probe(9005), (2 << 8) | 64, "channel + note verbatim");
        assert_eq!(rt.v2_probe(9006), 100, "pressure verbatim");
        // A second message replaces the "last" record, count accumulates.
        e.process_with_midi(&inp, &mut outp, &[(8, [0xA5, 36, 7])]);
        assert_eq!(rt.v2_probe(9004), 2, "count accumulates across blocks");
        assert_eq!(rt.v2_probe(9005), (5 << 8) | 36, "last message wins");
        assert_eq!(rt.v2_probe(9006), 7, "and its pressure");
        assert_eq!(e.midi_drops(), 0, "the queue never overflowed");
    }

    /// v115 (card t_056d6714): the VST2 per-block `processEvents` batch
    /// must carry EVERY due event, whatever the count. The old
    /// `EV_BATCH_MAX = 64` clamp was a SILENT DROP: the partition had
    /// already drained all due events out of `pending_midi` this block,
    /// so events 65+ were neither delivered, nor deferred, nor counted
    /// into `midi_drops`. The w6 fixture counts note-ons (9007) and the
    /// largest `num_events` ever seen in ONE `processEvents` call (9008)
    /// — the latter also pins the v37 R4 rule that a single call per
    /// block carries them all (multiple calls let queue-REPLACING
    /// plugins drop earlier batches).
    #[test]
    fn v115_vst2_burst_beyond_old_cap_delivers_every_event() {
        let (file, fixture) = w6_vst2_copy("v115burst");
        let load = open(&fixture, VstKind::V2, 48_000, None)
            .unwrap_or_else(|e| panic!("{file} opens: {e}"));
        let e = &load.entry;
        let rt = rt(e);
        let inp = vec![0.0f32; VST_BLOCK * 2];
        let mut outp = vec![0.0f32; VST_BLOCK * 2];
        // Fresh-instance reset (req 5): BOTH probes read 0 right after
        // open — the counters are per-instance, never cross-test.
        assert_eq!(rt.v2_probe(9007), 0, "fresh instance has seen no note-ons");
        assert_eq!(rt.v2_probe(9008), 0, "fresh instance has seen no MIDI batch");
        // Clean block first: absorbs the v103 ch0-init RPN burst — a
        // legitimate early batch of CCs (the note-on counter stays 0).
        e.process(&inp, &mut outp);
        assert_eq!(rt.v2_probe(9007), 0, "the init RPN burst carries no note-ons");
        // 200 ch0 note-ons at the SAME sample in one block: 3x the cap.
        let evs: Vec<(usize, [u8; 3])> = (0..200)
            .map(|k| (7, [0x90u8, (k % 128) as u8, (k % 120 + 1) as u8]))
            .collect();
        e.process_with_midi(&inp, &mut outp, &evs);
        assert_eq!(rt.v2_probe(9007), 200, "every due note-on reaches the plugin (the old cap lost 136 of 200)");
        assert_eq!(rt.v2_probe(9008), 200, "ONE call per block carries them all (v37 R4)");
        assert_eq!(e.midi_drops(), 0, "drop-free below the queue cap — and the counter tells the truth");
    }

    /// v115: the partition stays correct beyond the old cap — every event
    /// in ITS OWN block. 300 note-ons across two internal blocks (150
    /// due, 150 future): the first block delivers exactly its own 150
    /// (batch 150 — not 64, not 300), the next block the remainder.
    #[test]
    fn v115_vst2_beyond_cap_partition_stays_time_ordered() {
        let (file, fixture) = w6_vst2_copy("v115span");
        let load = open(&fixture, VstKind::V2, 48_000, None)
            .unwrap_or_else(|e| panic!("{file} opens: {e}"));
        let e = &load.entry;
        let rt = rt(e);
        let inp = vec![0.0f32; VST_BLOCK];
        let mut outp = vec![0.0f32; VST_BLOCK];
        e.process(&inp, &mut outp); // absorb the init RPN burst
        let mut evs: Vec<(usize, [u8; 3])> =
            (0..150).map(|k| (3, [0x90u8, (k % 128) as u8, 90])).collect();
        evs.extend((0..150).map(|k| (600, [0x90u8, (k % 128) as u8, 100])));
        e.process_with_midi(&inp, &mut outp, &evs);
        assert_eq!(rt.v2_probe(9007), 150, "first block carries ONLY its own due events: no early drain");
        assert_eq!(rt.v2_probe(9008), 150, "batch size = the block's 150 due: not clamped to 64, no spillover");
        e.process(&inp, &mut outp);
        assert_eq!(rt.v2_probe(9007), 300, "the future-due half lands in its own block: deferred, never dropped");
        assert_eq!(rt.v2_probe(9008), 150, "and in one batch of its own, still correctly sized");
        assert_eq!(e.midi_drops(), 0, "the drop-free invariant holds above 64 events/block");
    }

    // ---- v165: raw MIDI reaches raw-MIDI VST3 plugins (card t_8d4e7e7a) ----
    // Before the vendored-crate patch (vendor/vst3-host, SLOOPER-PATCH.md
    // v1), vst3-host's send_midi_event_at routed CC/PitchBend/ChannelAT/
    // ProgramChange ONLY through the IMidiMapping parameter table; a plugin
    // that maps nothing (Nekobi/JS80P class — they parse raw bytes from the
    // input EventList) answered Ok(()) and the event vanished: no bytes,
    // no error, no counter. The fixture below implements NO IMidiMapping,
    // so EVERY legacy counter sits at zero on the unpatched crate — the
    // pins' RED polarity — while NoteOn/Off/PolyAT (native events) pass.

    /// Parse the v165 MIDI observer block appended to the v66 fixture's
    /// getState: 13 x i32 after [i32 program, f64 level] (payload 64 B,
    /// envelope total 28 + 64 = 92). Field order MUST match c_getState in
    /// scripts/porting/v66_vst3_fixture.c.
    fn v165_midi_state(save: &[u8]) -> Option<[i32; 13]> {
        if save.len() < 92 || &save[0..16] != b"VST3HOST_STATE\0\0" {
            return None;
        }
        if u32::from_le_bytes(save[16..20].try_into().ok()?) != 1 {
            return None;
        }
        if u32::from_le_bytes(save[20..24].try_into().ok()?) != 64 {
            return None;
        }
        let level = f64::from_le_bytes(save[32..40].try_into().ok()?);
        if (level - 0.5).abs() > f64::EPSILON {
            return None;
        }
        let mut obs = [0i32; 13];
        for (k, v) in obs.iter_mut().enumerate() {
            *v = i32::from_le_bytes(save[40 + k * 4..44 + k * 4].try_into().ok()?);
        }
        Some(obs)
    }

    /// THE acceptance pin: CC + pitch bend + channel-AT + the v103 RPN0
    /// bursts arrive at the plugin's input event list as raw
    /// kLegacyMIDICCOutEvent bytes — exact counts, exact sums, exact last
    /// event. On the UNPATCHED crate every legacy counter reads 0 (RED),
    /// while the native note count stays correct (the pin's own
    /// plumbing-control).
    #[test]
    fn v165_vst3_unmapped_bend_cc_at_arrive_as_raw_midi() {
        let file = v66_lib();
        let load = open(v66_fixture(file).as_path(), VstKind::V3, 48_000, None)
            .expect("v66 fixture opens");
        let e = &load.entry;
        let rt = rt(e);
        // Fresh instance, before any block: the legacy program/level prefix
        // parses and nothing has been observed. Read later, a wrong start
        // could be hidden by the events below.
        let fresh = rt.save_state().expect("fixture state save");
        assert_eq!(v66_state(&fresh), Some(0), "program/level prefix intact");
        assert_eq!(
            v165_midi_state(&fresh),
            Some([0i32; 13]),
            "fresh instance has observed nothing"
        );
        let inp = vec![0.0f32; VST_BLOCK];
        let mut outp = vec![0.0f32; VST_BLOCK];
        // Block 0: bare process — the v103 wire's eager ch0 RPN0 burst
        // (6 CCs) must be delivered at the init block.
        e.process(&inp, &mut outp);
        // Block 1: note + CC7 + channel-AT + full-scale ch1 bend + note-off.
        // queue() rescales the bend to the track range and PRE-announces
        // RPN0 for ch1 (6 more CCs) before the bend itself.
        e.process_with_midi(
            &inp,
            &mut outp,
            &[
                (8, [0x91, 60, 100]), // note-on  ch1
                (16, [0xB1, 7, 99]),  // CC7 = 99 ch1
                (24, [0xD2, 77, 0]),  // channel-AT ch2, pressure 77
                (28, [0xE1, 127, 127]), // roll-space max bend ch1
                (32, [0x81, 60, 0]), // note-off  ch1
            ],
        );
        e.process(&inp, &mut outp); // quiet drain block
        let save = rt.save_state().expect("fixture state save");
        let Some([legacy, cc, bend, at, pc, native, num, ch, val, val2, cc_sum, blsb, bmsb]) =
            v165_midi_state(&save)
        else {
            panic!("observer block must parse (state stream = {save:?})");
        };
        // Legacy totals: burst ch0 (6) + CC7 + burst ch1 (6) + AT + bend.
        assert_eq!(legacy, 15, "every raw-MIDI message must reach the plugin");
        assert_eq!(cc, 13, "11 RPN0-burst CCs + the ch1 CC7");
        let br = DEFAULT_BEND_RANGE as i32;
        assert_eq!(cc_sum, 2 * (254 + br) + 99, "CC value bytes arrive intact");
        assert_eq!(bend, 1, "the rescaled bend must arrive");
        // Full scale (16383) at the default 2-st range maps to +2 st = the
        // very same 16383 wire value -> LSB 127, MSB 127.
        assert_eq!((blsb, bmsb), (127, 127), "14-bit bend bytes");
        assert_eq!(at, 1, "channel pressure must arrive as raw controlNumber 128");
        assert_eq!(pc, 0, "no program change was sent in this block");
        assert_eq!(native, 2, "note-on/off ride native events — unaffected control");
        assert_eq!(
            (num, ch, val, val2),
            (129, 1, 127, 127),
            "the LAST raw event is the ch1 bend (controlNumber 129)"
        );
        assert_eq!(e.midi_drops(), 0, "delivery must stay drop-free");
    }

    /// Patch v2 law: mapped-parameter routes STAY (library program moves
    /// via the IUnitInfo param mirror on this fixture) AND the raw legacy
    /// byte is delivered too — DPF-class plugins advertise mappings onto
    /// display-only params and consume PC only from raw events. Double
    /// delivery is same-value/idempotent.
    #[test]
    fn v165_vst3_program_change_keeps_the_parameter_route() {
        let file = v66_lib();
        let load = open(v66_fixture(file).as_path(), VstKind::V3, 48_000, None)
            .expect("v66 fixture opens");
        let e = &load.entry;
        let rt = rt(e);
        let inp = vec![0.0f32; VST_BLOCK];
        let mut outp = vec![0.0f32; VST_BLOCK];
        e.process_with_midi(&inp, &mut outp, &[(4, [0xC3, 2, 0])]); // PC ch3 prog 2
        e.process(&inp, &mut outp);
        let save = rt.save_state().expect("fixture state save");
        assert_eq!(v66_state(&save), Some(2), "PC reached the LIBRARY via the parameter mirror");
        let Some([_legacy, _cc, _bend, _at, pc, _native, ..]) = v165_midi_state(&save) else {
            panic!("observer block must parse (state stream = {save:?})");
        };
        assert_eq!(pc, 1, "the raw program-change byte is delivered ALONGSIDE the mapped route");
    }

    // ---- v167 (card t_879a77ef): hosted drawn-curve carrier ----

    /// "As far as they want" on the hosted path: a +-24 st drawn curve on
    /// a track with the UI bend range at 2 must AUTO-WIDEN the announced
    /// RPN0 range to 24, reach the top AND bottom of the widened wheel,
    /// land MID-WHEEL mid-sweep (no clamp — the roll law walls at +-12 st
    /// and must never touch the curve), and re-burst only on change.
    #[test]
    fn v167_curve_hosted_full_range() {
        let (file, fixture) = w6_vst2_copy("v167full");
        let load = open(&fixture, VstKind::V2, 48_000, None)
            .unwrap_or_else(|e| panic!("{file} opens: {e}"));
        let e = &load.entry;
        e.set_bend_range(2);
        let rt = rt(e);
        assert_eq!(rt.v2_probe(9000), 0, "fresh instance has seen no CC6 yet");
        let inp = vec![0.0f32; 1024]; // two VST_BLOCKs
        let mut outp = vec![0.0f32; 1024];
        // +24 st curve event (direct currency, ch2).
        e.process_with_midi(&inp, &mut outp, &[(16, crate::audio::curve_wire(2, 24.0))]);
        assert_eq!(rt.v2_probe(9000), 2, "eager ch0 burst + auto-widened ch2 burst");
        assert_eq!(rt.v2_probe(9001), 24, "RPN0 AUTO-WIDENED to the full curve range");
        assert_eq!(rt.v2_probe(9003), 16384, "+24 st hits the widened wheel top (+1-coded)");
        // Mid-sweep on the SAME channel: no re-burst, exact mid-wheel —
        // a ±12 st roll-law clamp would pin this at the top (16384).
        e.process_with_midi(&inp, &mut outp, &[(8, crate::audio::curve_wire(2, 12.0))]);
        assert_eq!(rt.v2_probe(9000), 2, "no RPN0 re-burst inside the same range");
        assert_eq!(
            rt.v2_probe(9003),
            8192 + 4096 + 1,
            "+12 st lands EXACTLY half-deflected on the +-24 wheel, no clamp"
        );
        // Bottom: -24 st reaches the floor.
        e.process_with_midi(&inp, &mut outp, &[(8, crate::audio::curve_wire(2, -24.0))]);
        assert_eq!(rt.v2_probe(9003), 2, "-24 st reaches the wheel bottom (+1-coded)");
        assert_eq!(e.midi_drops(), 0, "bursts never overflow the queue");
    }

    // ---- v227 (card t_4a538e7e): deliver_midi rides the try_lock doctrine ----
    // Source laws for the RT-thread control-ring policy. Needles are assembled
    // at RUN time (format!) so this module's own bytes never contain a
    // matchable needle (vacuity guard, same-file scan), and every scan STRIPS
    // `//`-comment lines (the fix comment documents the old blocking call —
    // prose must not poison a FORBID verdict). v141_fn_body semantics.

    /// Function body from `header` to the next 4-space `fn`, comments stripped.
    fn v227_fn_body(src: &str, header: &str) -> String {
        let at = src
            .find(header)
            .unwrap_or_else(|| panic!("missing fn header {header:?}"));
        let rest = &src[at..];
        let end = rest.find("\n    fn ").unwrap_or(rest.len());
        rest[..end]
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn v227_deliver_midi_uses_try_lock_only() {
        let vst = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/vsthost.rs"));
        let body = v227_fn_body(vst, "fn deliver_midi");
        let blocking = format!("self.control.{}ock()", "l");
        assert!(
            !body.contains(&blocking),
            "v227: deliver_midi runs on the RT audio thread (SCHED_FIFO) — a blocking \
             wait on the control ring parks the audio callback for a full timeslice on \
             one priority inversion; poll_params/set_param_rt doctrine is try_lock, \
             contention goes through the bounded re-queue seam"
        );
        let tryl = format!("self.control.{}ock()", "try_l");
        assert!(
            body.contains(&tryl),
            "v227: deliver_midi must take the control lock via try_lock"
        );
    }

    #[test]
    fn v227_contention_seam_law() {
        let vst = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/vsthost.rs"));
        // One seam call from deliver_midi — no inline re-queue policy.
        let body = v227_fn_body(vst, "fn deliver_midi");
        let call = format!("Self::deliver_{}(", "contention");
        assert_eq!(
            body.matches(call.as_str()).count(),
            1,
            "v227: deliver_midi must route contention through exactly one \
             bounded-seam call (the policy is unit-tested through that seam)"
        );
        // The seam: bounded retries, order-safe head re-queue, counted exhaustion.
        let seam = v227_fn_body(vst, "fn deliver_contention");
        assert!(
            seam.contains(&format!("std::mem::{}(pending, deliver)", "swap"))
                && seam.contains(&format!("pending.{}(deliver)", "append")),
            "v227: re-queue must be swap+append (both Vec fields stay alive — \
             v141 no-churn law: destroying/re-allocating a staging field per \
             block is the RT heap-churn class)"
        );
        assert!(
            seam.contains("MIDI_RETRY_MAX"),
            "v227: re-queue must be bounded by the retry budget (an unbounded \
             retry pins stale events to the RT queue forever)"
        );
        assert!(
            seam.contains(&format!("deliver.{}()", "clear")),
            "v227: budget exhaustion must COUNT the run into midi_drops and \
             clear it (never silently retry forever, never silently drop)"
        );
        assert!(
            !seam.contains("lock"),
            "v227: the contention seam is pure state — it must never touch \
             the mutex (the try_lock lives in the caller)"
        );
    }

    /// v227 behavior rig: the v66 VST3 fixture + the v165 event sequence.
    /// Contention is simulated by HOLDING the command-ring lock on the same
    /// thread before driving a block: `try_lock` on a held std Mutex
    /// deterministically returns WouldBlock (unlike `lock()` — which would
    /// self-deadlock, making this rig a live proof that the RT path no
    /// longer blocks: it COMPLETES while the lock is held).
    const V227_EVENTS: [(usize, [u8; 3]); 5] = [
        (8, [0x91, 60, 100]),   // note-on  ch1
        (16, [0xB1, 7, 99]),    // CC7      ch1
        (24, [0xD2, 77, 0]),    // ch-AT    ch2
        (28, [0xE1, 127, 127]), // full-scale bend ch1 (auto RPN0 burst)
        (32, [0x81, 60, 0]),    // note-off ch1
    ];

    struct V227Rig {
        load: VstLoad,
        inp: Vec<f32>,
        outp: Vec<f32>,
    }

    impl V227Rig {
        fn open() -> Self {
            let file = v66_lib();
            let load = open(v66_fixture(file).as_path(), VstKind::V3, 48_000, None)
                .expect("v66 fixture opens");
            Self {
                load,
                inp: vec![0.0; VST_BLOCK],
                outp: vec![0.0; VST_BLOCK],
            }
        }
        fn rt(&self) -> &RtStageEntry {
            rt(&self.load.entry)
        }
        fn block(&mut self) {
            let (i, o) = (&self.inp, &mut self.outp);
            self.load.entry.process(i, o);
        }
        fn eventful(&mut self) {
            let (i, o) = (&self.inp, &mut self.outp);
            self.load.entry.process_with_midi(i, o, &V227_EVENTS);
        }
        /// Fixture MIDI observer (v165's parser): [legacy, cc, bend, at, pc,
        /// native, num, ch, val, val2, cc_sum, blsb, bmsb].
        fn observe(&self) -> [i32; 13] {
            let save = self.rt().save_state().expect("fixture state save");
            v165_midi_state(&save).expect("observer block must parse")
        }
        /// Direct RTState read (test drives the entry alone — same contract
        /// as `save_state`): the pending queue as (abs pos, message).
        fn pending(&self) -> Vec<(i64, [u8; 3])> {
            let s = unsafe { &*self.rt().state.get() };
            s.pending_midi.iter().map(|q| (q.pos, q.m)).collect()
        }
    }

    #[test]
    fn v227_contention_requeues_then_delivers_intact() {
        // Baseline run: no contention at all.
        let mut a = V227Rig::open();
        a.block(); // block 0: v103 eager ch0 init burst delivered
        a.eventful();
        a.block();
        a.block();
        let base = a.observe();
        assert_eq!(a.rt().midi_drops(), 0, "baseline drop-free");
        assert!(base[0] > 0, "observer must have counted the init burst");

        // Contended run: lock held across the eventful block + one quiet
        // block (two deferred attempts, both inside the retry budget).
        let mut b = V227Rig::open();
        b.block();
        // The guard is anchored to a LOCAL Arc clone (not the rig), so the
        // rig stays drivable while the lock is held — that IS the contented
        // RT path completing instead of blocking.
        let hold_e = b.load.entry.clone();
        let hold_rt = rt(&hold_e);
        let hold = hold_rt.control.lock().unwrap();
        b.eventful();
        b.block();
        assert_eq!(
            b.rt().midi_drops(),
            0,
            "v227: deferral inside the budget must not count drops"
        );
        assert!(
            !b.pending().is_empty(),
            "v227: the lost run must be re-queued, not dropped on contention"
        );
        drop(hold);
        b.block(); // deferred run lands here (delta clamp -> sample 0)
        b.block();
        assert_eq!(
            b.observe(),
            base,
            "v227: deferred delivery must be INDISTINGUISHABLE from baseline — \
             same counts, same order, same last event (sample-exact, one block late)"
        );
        assert_eq!(
            b.rt().midi_drops(),
            0,
            "v227: contention inside the budget must end drop-free"
        );
    }

    #[test]
    fn v227_contention_order_preserved() {
        let mut r = V227Rig::open();
        r.block();
        assert!(
            r.pending().is_empty(),
            "init burst delivers in block 0 (lock free)"
        );
        let pend_len_base = 5 + 6; // 5 fed msgs + ch1 RPN0 burst (v165 counts)
        let hold_e = r.load.entry.clone();
        let hold_rt = rt(&hold_e);
        let hold = hold_rt.control.lock().unwrap();
        r.eventful();
        let pend = r.pending();
        assert_eq!(
            pend.len(),
            pend_len_base,
            "v227: the whole deferred run (bursts included) rides the queue"
        );
        assert!(
            pend.windows(2).all(|w| w[0].0 <= w[1].0),
            "v227: re-queued run must leave pending_midi non-decreasing \
             in ABSOLUTE position — due pos < block end <= kept pos"
        );
        assert_eq!(
            pend[0],
            (520, [0x91, 60, 100]),
            "v227: head-of-queue insert must preserve the earliest event \
             at its absolute position (512 base + offset 8)"
        );
        let bend = pend
            .iter()
            .position(|q| q.1[0] & 0xF0 == 0xE0)
            .expect("the bend is still queued");
        let offs = pend
            .iter()
            .position(|q| q.1[0] & 0xF0 == 0x80)
            .expect("the note-off is still queued");
        assert!(bend < offs, "v227: bend-before-note-off order survives");
        let rpn = pend
            .iter()
            .position(|q| q.1 == [0xB1, 7, 99])
            .expect("CC7 survives");
        assert!(rpn < bend, "v227: feed order preserved at equal-ish pos");
        assert_eq!(
            pend.last().expect("non-empty").1,
            [0x81, 60, 0],
            "v227: timeline tail stays the tail"
        );
        drop(hold);
        r.block();
        assert_eq!(r.rt().midi_drops(), 0, "within budget: drop-free");
        assert!(r.pending().is_empty(), "released queue fully drains");
    }

    #[test]
    fn v227_retry_budget_counts_drops() {
        let mut r = V227Rig::open();
        // Read before the first block: any uncontended block resets it.
        let retries = unsafe { &*r.rt().state.get() }.midi_retries;
        assert_eq!(retries, 0, "v227: a fresh entry has its whole retry budget");
        r.block();
        let init = r.observe();
        let hold_e = r.load.entry.clone();
        let hold_rt = rt(&hold_e);
        let hold = hold_rt.control.lock().unwrap();
        r.eventful();
        assert_eq!(r.rt().midi_drops(), 0, "first contention defers, never counts");
        let mut prev = r.pending().len();
        assert!(prev > 0, "the run is queued");
        let mut exhausted = false;
        for k in 0..6 {
            // Read the queue length BEFORE the block: on the exhaustion
            // block that is exactly the run that must get counted.
            let before = r.pending().len();
            r.block();
            let d = r.rt().midi_drops();
            if d > 0 {
                assert_eq!(
                    d, before as u64,
                    "v227: budget exhaustion must COUNT the whole deferred \
                     run exactly once (k={k})"
                );
                assert!(
                    r.pending().is_empty(),
                    "v227: an exhausted run must be cleared — no stale forever"
                );
                exhausted = true;
                break;
            }
            assert_eq!(before, prev, "deferred run stays intact while inside budget");
            prev = before;
        }
        assert!(
            exhausted,
            "v227: the retry budget must be finite — contention cannot \
             defer a run forever (a dead/poisoned controller must not pin \
             stale events onto the RT queue)"
        );
        let d_final = r.rt().midi_drops();
        for _ in 0..6 {
            r.block(); // still held, queue empty
        }
        assert_eq!(
            r.rt().midi_drops(),
            d_final,
            "v227: an empty queue cannot keep counting"
        );
        assert_eq!(
            r.observe()[0],
            init[0],
            "v227: the exhausted run must NOT arrive at the plugin"
        );
        drop(hold);
        r.eventful();
        r.block();
        assert_eq!(
            r.rt().midi_drops(),
            d_final,
            "v227: budget reset at exhaustion — a fresh run delivers clean"
        );
        assert!(
            r.observe()[0] > init[0],
            "v227: delivery resumes after the holder clears"
        );
    }

    #[test]
    fn v227_retry_budget_resets_after_success() {
        // The retry budget is PER EPISODE: successful deliveries must reset
        // it, else intermittent contention (a UI that blips every few bars)
        // drains a cumulative counter and starts dropping healthy runs.
        let mut r = V227Rig::open();
        r.block();
        // Episode 1: two contentions, then the holder clears and delivery
        // succeeds — the reset point.
        let hold_e = r.load.entry.clone();
        let hold_rt = rt(&hold_e);
        let hold = hold_rt.control.lock().unwrap();
        r.eventful();
        r.block();
        drop(hold);
        r.block(); // successful delivery — must zero the retry counter
        assert_eq!(r.rt().midi_drops(), 0, "episode 1 delivered clean");
        // Episode 2: fresh hold. A full budget means FOUR deferred blocks
        // before exhaustion (MIDI_RETRY_MAX=4); an unreset counter from
        // episode 1 (total 2) would exhaust TWO blocks early.
        let hold_e2 = r.load.entry.clone();
        let hold_rt2 = rt(&hold_e2);
        let _hold2 = hold_rt2.control.lock().unwrap();
        r.eventful();
        let n = r.pending().len();
        assert!(n > 0, "episode 2 run is queued");
        for k in 0..3 {
            r.block();
            assert_eq!(
                r.rt().midi_drops(),
                0,
                "v227: attempts 2..=4 of episode 2 must still be inside the \
                 budget — a counter that survived episode 1 exhausts early \
                 (k={k})"
            );
            assert_eq!(r.pending().len(), n, "deferred run intact at k={k}");
        }
        r.block(); // 5th attempt: exhaustion lands here (pin C proves the count)
        assert!(r.rt().midi_drops() > 0, "budget is finite in every episode");
    }

    // ---- v242 (card t_48ccb303): single-home tripwire laws --------------------
    //
    // Source laws for the two OPT-R2 dup classes (bend-currency law FOUR arms,
    // and the pending→deliver partition twin): each must have exactly ONE
    // implementation in this module, and BOTH hosts must route through it.
    // Needles are assembled at RUN time (format!) so this module's own bytes
    // never contain a matchable needle (vacuity guard, same-file scan), and
    // every scan runs over comment-stripped CODE (the law's doc comments
    // legitimately NAME the APIs).

    /// PROD code only (everything before this module's header), comments
    /// stripped. The header strings can only match at column 0 — comment
    /// prose is indented or `//`-prefixed, so it cannot collide.
    fn v242_prod_vst(src: &str) -> String {
        let at = src
            .find("\nmod tests {")
            .expect("vsthost tests mod header");
        src[..at]
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn v242_prod_clap(src: &str) -> String {
        let at = src
            .find("\npub(crate) mod tests {")
            .expect("claphost tests mod header");
        src[..at]
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn v242_bend_law_single_home() {
        let vst = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/vsthost.rs"));
        let clap = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/claphost.rs"));
        let vcode = v242_prod_vst(vst);
        let ccode = v242_prod_clap(clap);
        let cw = format!("curve_{}_st", "wire");
        let brs = format!("bend_{}", "rescale");
        let rpn = format!("rpn0_{}", "burst");
        // POSITIVE: the law primitives live in the shared home bodies.
        let apply = v227_fn_body(&vcode, "fn apply(");
        for needle in [&cw, &brs, &rpn] {
            assert!(
                apply.contains(needle),
                "v242: BendMirror::apply must hold {needle} — the queue-side currency \
                 law (v103 roll arm + v167 curve arm) has exactly ONE home"
            );
        }
        let adopt = v227_fn_body(&vcode, "fn adopt(");
        assert!(
            adopt.contains(&rpn),
            "v242: BendMirror::adopt must hold the block-head announce burst — the \
             adopt-and-announce loop was a per-host twin for 40 versions"
        );
        // POSITIVE: both hosts call the home (queue seam + process loop).
        assert_eq!(vcode.matches("bend.apply(").count(), 1, "v242: vsthost::queue must delegate exactly once");
        assert_eq!(vcode.matches("bend.adopt(").count(), 1, "v242: vsthost process loop must adopt exactly once per block via the home");
        assert_eq!(ccode.matches("bend.apply(").count(), 1, "v242: claphost::queue_msg must delegate exactly once");
        assert_eq!(ccode.matches("bend.adopt(").count(), 1, "v242: claphost process loop must adopt via the home");
        // NEGATIVE: no law primitive may return to a per-host seam.
        for (file, body) in [
            ("vsthost::queue", v227_fn_body(&vcode, "fn queue(")),
            ("vsthost::deliver_midi", v227_fn_body(&vcode, "fn deliver_midi")),
            ("claphost::queue_msg", v227_fn_body(&ccode, "fn queue_msg")),
            ("claphost::fill_events", v227_fn_body(&ccode, "fn fill_events")),
        ] {
            for needle in [&cw, &brs, &rpn] {
                assert!(
                    !body.contains(needle),
                    "v242: {file} must not contain {needle} — a re-inlined law copy \
                     here is exactly the drift class (v167 patched FOUR copies) this \
                     single home exists to end"
                );
            }
        }
        // NEGATIVE: the mirror STATE must never re-per-host either (was three
        // copied fields in each RtState).
        for (file, code) in [("vsthost", &vcode), ("claphost", &ccode)] {
            for field in ["bend_seen", "bend_announced"] {
                assert_eq!(
                    code.matches(field).count(),
                    0,
                    "v242: {file} prod code must not reference {field} — the mirror \
                     state lives only inside BendMirror"
                );
            }
        }
        // POSITIVE: both RtStates embed the mirror; one struct definition.
        assert!(vcode.contains("bend: BendMirror"), "v242: vsthost RtState must embed the mirror");
        assert!(ccode.contains("bend: BendMirror"), "v242: claphost RtState must embed the mirror");
        assert_eq!(
            vcode.matches("pub(crate) struct BendMirror").count(),
            1,
            "v242: exactly one BendMirror definition"
        );
        // NEGATIVE: claphost prod code must hold ZERO law primitives — it
        // rides the import (precedent: it already imported the primitives).
        for needle in [&cw, &brs, &rpn] {
            assert_eq!(
                ccode.matches(needle.as_str()).count(),
                0,
                "v242: claphost prod must not call {needle} directly anymore — \
                 BendMirror is the single home"
            );
        }
    }

    #[test]
    fn v242_partition_single_home() {
        let vst = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/vsthost.rs"));
        let clap = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/claphost.rs"));
        let vcode = v242_prod_vst(vst);
        let ccode = v242_prod_clap(clap);
        let pd = format!("partition_{}", "due");
        // POSITIVE: each caller calls the home exactly once, on its own
        // persistent fields (v141 churn law stays with the fields).
        let dm = v227_fn_body(&vcode, "fn deliver_midi");
        let fe = v227_fn_body(&ccode, "fn fill_events");
        assert_eq!(
            dm.matches(&format!("{}(&mut s.pending_midi", pd)).count(),
            1,
            "v242: deliver_midi must partition via the single home"
        );
        assert_eq!(
            fe.matches(&format!("{}(&mut s.pending", pd)).count(),
            1,
            "v242: fill_events must partition via the single home"
        );
        // NEGATIVE: no inline compaction survives in any caller.
        let keep = format!("keep {} 1", "+=");
        for (f, body) in [("deliver_midi", &dm), ("fill_events", &fe)] {
            assert!(
                !body.contains(&keep),
                "v242: {f} must not carry an inline keep-compaction loop — \
                 partition_due is the single home"
            );
        }
        // POSITIVE: the helper holds the whole law: clear, compaction,
        // truncate, stable sort.
        let help = v227_fn_body(&vcode, &format!("fn {}(", pd));
        assert!(help.contains(&format!("deliver.{}()", "clear")), "v242: the home must clear (not destroy) deliver — capacity persists");
        assert!(help.contains(&keep), "v242: the home must own the one-pass compaction");
        assert!(help.contains(&format!("pending.{}(keep)", "truncate")), "v242: the home must truncate the compaction tail");
        assert!(help.contains(concat!("deliver.sort_unstable", "_by_key(|q| (q.pos, q.fed_order))")),
            "v242: the home keeps fed order at equal positions without heap scratch");
        // NEGATIVE: the RT partition must never pay clones again (the CLAP
        // twin's regression class — QueuedMidi is Copy).
        assert!(
            !help.contains(&format!("{}.clone()", "pending")) && !help.contains(".clone()"),
            "v242: partition_due must COPY the Copy fields — an RT-path clone is \
             the exact regression the twin paid"
        );
        // POSITIVE: one queued-message type for both hosts.
        assert_eq!(
            vcode.matches("pub(crate) struct QueuedMidi").count(),
            1,
            "v242: exactly one queued-message struct"
        );
        assert!(
            !ccode.contains(&format!("struct Queued{}", "Msg")),
            "v242: the claphost twin struct must stay gone"
        );
        assert!(
            ccode.contains("QueuedMidi"),
            "v242: claphost must import the shared QueuedMidi"
        );
    }

    // ------------------------------------------------ v242 behavior pins ---

    #[test]
    fn v242_bend_mirror_roll_announce_once() {
        let mut bm = BendMirror::new(Arc::new(AtomicU8::new(2)));
        let mut got: Vec<[u8; 3]> = Vec::new();
        // Pre-first-block (seen == u8::MAX): the channel's FIRST bend
        // carries the announce (the mask is cold). v333 (card t_497ae33c):
        // later same-epoch bends do NOT re-burst — the old `seen == MAX ||`
        // term re-announced EVERY event and flooded the per-block pool.
        bm.apply([0xE0, 0x40, 0x41], |q| {
            got.push(q);
            true
        });
        assert_eq!(got.len(), 7, "RPN0 burst (6) + the bend");
        assert_eq!(&got[..6], &rpn0_burst(0, 2)[..]);
        // Block head adopt: seen = 2, ch0 armed.
        got.clear();
        bm.adopt(|q| {
            got.push(q);
            true
        });
        assert_eq!(&got[..], &rpn0_burst(0, 2)[..]);
        assert_eq!(bm.seen, 2);
        // ch0 bend after adopt: mask armed → bend only, roll-rescaled.
        got.clear();
        bm.apply([0xE0, 0x40, 0x41], |q| {
            got.push(q);
            true
        });
        let raw: u16 = (0x41 << 7) | 0x40;
        let v = bend_rescale(raw, 2);
        assert_eq!(&got[..], &[[0xE0u8, (v & 0x7F) as u8, ((v >> 7) & 0x7F) as u8]][..]);
        // ch1 first bend: new channel → its own burst precedes.
        got.clear();
        bm.apply([0xE1, 0x40, 0x41], |q| {
            got.push(q);
            true
        });
        assert_eq!(got.len(), 7);
        assert_eq!(&got[..6], &rpn0_burst(1, 2)[..]);
        // Non-bend messages travel untouched.
        got.clear();
        bm.apply([0x90, 60, 100], |q| {
            got.push(q);
            true
        });
        assert_eq!(&got[..], &[[0x90u8, 60, 100]][..]);
    }

    #[test]
    fn v242_bend_mirror_curve_widens_no_rescale() {
        let range = Arc::new(AtomicU8::new(2));
        let mut bm = BendMirror::new(range.clone());
        let mut got: Vec<[u8; 3]> = Vec::new();
        // Adopt first, so seen == 2 and the ch0 mask are ARMED — only the
        // v167 widen trigger may then fire another announcement.
        bm.adopt(|q| {
            got.push(q);
            true
        });
        assert_eq!(bm.announced, 1);
        got.clear();
        // Drawn +5.5 st: raw-8192 = 5.5/0.004 = 1375 → raw 9567 → d1 95,
        // d2 74 | bit-7 = 202.
        bm.apply([0xE0, 95, 202], |q| {
            got.push(q);
            true
        });
        assert_eq!(range.load(Ordering::Relaxed), 6, "curve auto-widens to ceil(|st|)");
        assert_eq!(got.len(), 7, "widen re-arms the channel: the burst must precede the bend");
        assert_eq!(&got[..6], &rpn0_burst(0, 6)[..]);
        // Plugin currency pushed VERBATIM: v = 8192 + round(5.5*8191/6) = 15700
        // (a roll rescale would wall at ±12 st and land elsewhere).
        assert_eq!(got[6], [0xE0, 84, 122]);
        // Shallower curve (+1.5 st, raw 8567 → d1 119, d2 66|0x80=194):
        // NO widen (bump-only), mask armed → NO burst, value in R=6 currency.
        got.clear();
        bm.apply([0xE0, 119, 194], |q| {
            got.push(q);
            true
        });
        assert_eq!(range.load(Ordering::Relaxed), 6, "bump-only: never shrinks");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0], [0xE0, 0, 80], "8192 + round(1.5*8191/6) = 10240");
        // Cap at 24: raw 16383 = +32.764 st → need = min(ceil, 24).
        got.clear();
        bm.apply([0xE0, 127, 255], |q| {
            got.push(q);
            true
        });
        assert_eq!(range.load(Ordering::Relaxed), 24, "widen caps at 24");
        assert_eq!(bm.announced & 1, 1, "the re-widen cleared and re-armed the channel mask");
        assert_eq!(got[0], [0xB0, 101, 0], "and re-fired the burst first");
    }

    #[test]
    fn v242_bend_mirror_adopt_resets_mask() {
        let range = Arc::new(AtomicU8::new(2));
        let mut bm = BendMirror::new(range.clone());
        let mut got: Vec<[u8; 3]> = Vec::new();
        bm.adopt(|q| {
            got.push(q);
            true
        });
        assert_eq!(&got[..], &rpn0_burst(0, 2)[..]);
        assert_eq!(bm.seen, 2);
        assert_eq!(bm.announced, 0b1);
        // ch3's bend arms its mask bit (burst precedes).
        got.clear();
        bm.apply([0xE3, 0x40, 0x41], |q| {
            got.push(q);
            true
        });
        assert_eq!(got.len(), 7);
        assert_eq!(bm.announced, 0b1001);
        // Control changes the range → next adopt re-announces ch0 and
        // re-arms every other channel (that reset is what arms the queue hook).
        range.store(5, Ordering::Relaxed);
        got.clear();
        bm.adopt(|q| {
            got.push(q);
            true
        });
        assert_eq!(&got[..], &rpn0_burst(0, 5)[..]);
        assert_eq!(bm.announced, 0b1, "every other channel re-arms after a range change");
        assert_eq!(bm.seen, 5);
        // Same range → NO-OP (no burst storm per block).
        got.clear();
        bm.adopt(|q| {
            got.push(q);
            true
        });
        assert!(got.is_empty());
    }

    #[test]
    fn v242_bend_mirror_push_stop() {
        // VST-host style burst stop: refuse everything after 3 accepted pushes.
        let mut bm = BendMirror::new(Arc::new(AtomicU8::new(2)));
        let mut n = 0u32;
        bm.apply([0xE0, 0x40, 0x41], |_| {
            n += 1;
            n < 4
        });
        assert_eq!(
            n, 5,
            "the burst must stop at the first refusal, but the final bend \
             attempt must STILL fire once (old push_q behavior for the bend itself)"
        );
        assert_ne!(
            bm.announced & 1,
            0,
            "a truncated burst must still arm the mask (old lockstep behavior)"
        );
        // CLAP-host style count-everything: always true → all 7 attempted.
        let mut bm2 = BendMirror::new(Arc::new(AtomicU8::new(2)));
        let mut n2 = 0u32;
        bm2.apply([0xE0, 0x40, 0x41], |_| {
            n2 += 1;
            true
        });
        assert_eq!(n2, 7);
    }

    // ---- v297 (card t_3ae5cef9): hosted bend wire rate + plugin-own range ----

    /// Decode a pushed pitch-bend message to a signed wheel offset.
    fn v297_wheel(m: [u8; 3]) -> i32 {
        ((((m[2] & 0x7F) as i32) << 7) | (m[1] & 0x7F) as i32) - 8192
    }

    /// Drive a 1 s, 0 -> `st` semitone linear curve (one kind-7 wire event per
    /// sample, exactly the generator's density) through a fresh BendMirror and
    /// return every bend message the plugin would receive.
    fn v297_run_curve(range: u8, st: f32) -> (Vec<[u8; 3]>, Arc<AtomicU8>) {
        let r = Arc::new(AtomicU8::new(range));
        let mut bm = BendMirror::new(r.clone());
        bm.adopt(|_| true);
        let mut bends: Vec<[u8; 3]> = Vec::new();
        for s in 0..48_000u32 {
            let t = s as f32 / 48_000.0;
            let msg = crate::audio::curve_wire(0, st * t);
            bm.apply(msg, |q| {
                if q[0] & 0xF0 == 0xE0 {
                    bends.push(q);
                }
                true
            });
        }
        (bends, r)
    }

    /// AC-1 (perf): a 2 st bend over 1 s is 48 000 generator events; the
    /// plugin must receive at most ONE per distinct wheel value — bounded by
    /// the wheel's own resolution, never by the sample rate.
    #[test]
    fn v297_hosted_curve_events_bounded_by_wheel_resolution() {
        for range in [2u8, 12, 24] {
            let (bends, _) = v297_run_curve(range, 2.0);
            let mut distinct: Vec<i32> = bends.iter().map(|m| v297_wheel(*m)).collect();
            distinct.dedup();
            assert_eq!(
                bends.len(),
                distinct.len(),
                "range {range}: no consecutive duplicate wheel value may reach the plugin"
            );
            // 2 st at range R spans 8191*2/R wheel steps (curve quantum is
            // 0.004 st -> at most 500 distinct source values).
            assert!(
                bends.len() <= 502,
                "range {range}: {} events for 48000 samples — must be bounded, not per-sample",
                bends.len()
            );
            assert!(!bends.is_empty(), "range {range}: the bend must still arrive");
        }
    }

    /// AC-1 (correctness): the final plugin-side pitch (wheel x range) equals
    /// the written curve within 1 cent for ranges 2/12/24. Replays the
    /// received stream as the plugin would: hold the last wheel value.
    #[test]
    fn v297_hosted_curve_pitch_matches_written_curve_within_a_cent() {
        for range in [2u8, 12, 24] {
            let (bends, _) = v297_run_curve(range, 2.0);
            for probe in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
                let s = ((probe * 47_999.0) as u32).min(47_999);
                // The curve value the generator wrote at sample s (0.004 st
                // wire quantum — same rounding the encoder applies).
                let written = crate::audio::curve_wire_st(crate::audio::curve_wire(
                    0,
                    2.0 * (s as f32 / 48_000.0),
                ));
                // Replay: plugin holds the last value delivered by sample s.
                let mut held = 0i32;
                let mut bm = BendMirror::new(Arc::new(AtomicU8::new(range)));
                bm.adopt(|_| true);
                for k in 0..=s {
                    let msg = crate::audio::curve_wire(0, 2.0 * (k as f32 / 48_000.0));
                    bm.apply(msg, |q| {
                        if q[0] & 0xF0 == 0xE0 {
                            held = v297_wheel(q);
                        }
                        true
                    });
                }
                let heard_st = held as f32 * range as f32 / 8191.0;
                let cents = (heard_st - written).abs() * 100.0;
                assert!(
                    cents <= 1.0,
                    "range {range} @ {probe}: heard {heard_st} st vs written {written} st = {cents} cents"
                );
            }
            let _ = bends;
        }
    }

    /// Dedup must NOT eat state-changing messages: a widen re-announces and
    /// re-pushes even when the new currency lands on the same raw wheel
    /// number, and a flush (queued messages dropped) forgets the memory.
    #[test]
    fn v297_dedup_never_suppresses_across_range_change_or_flush() {
        let range = Arc::new(AtomicU8::new(2));
        let mut bm = BendMirror::new(range.clone());
        bm.adopt(|_| true);
        let mut got: Vec<[u8; 3]> = Vec::new();
        let push = |bm: &mut BendMirror, msg: [u8; 3], got: &mut Vec<[u8; 3]>| {
            bm.apply(msg, |q| {
                got.push(q);
                true
            })
        };
        let m1 = crate::audio::curve_wire(0, 1.0);
        push(&mut bm, m1, &mut got);
        let n1 = got.len();
        assert_eq!(n1, 1, "first value goes out (channel already announced)");
        push(&mut bm, m1, &mut got);
        assert_eq!(got.len(), n1, "identical consecutive wheel value is suppressed");
        // Flush: the plugin never saw the queued messages -> re-push.
        bm.reset_wheel();
        push(&mut bm, m1, &mut got);
        assert_eq!(got.len(), n1 + 1, "after a flush the same value must go out again");
        // Range change via adopt: memory invalidated + ch0 burst re-fires.
        let before = got.len();
        range.store(12, Ordering::Relaxed);
        bm.adopt(|q| {
            got.push(q);
            true
        });
        assert_eq!(got.len(), before + 6, "adopt re-announces RPN0");
        push(&mut bm, m1, &mut got);
        assert_eq!(got.len(), before + 7, "same semitones, new range -> must be re-pushed");
        // A live roll-space wheel is never suppressed by the memory.
        let roll = [0xE0u8, 0x40, 0x41];
        push(&mut bm, roll, &mut got);
        push(&mut bm, roll, &mut got);
        assert_eq!(got.len(), before + 9, "live wheel keeps every message");
    }

    /// v333 (card t_497ae33c): the fresh-epoch announce law — while the
    /// range is unadopted (`seen == u8::MAX`), a channel's FIRST bend
    /// carries the RPN0 burst and later same-epoch bends on that channel
    /// do NOT re-burst. The retired `seen == u8::MAX` term re-announced
    /// EVERY event of the first block after each plugin load: a dense
    /// drawn curve (~1 event per moving sample, v167 law) multiplied 7×
    /// and overflowed the per-block event pool (CLAP EV_POOL_CAP 2048) —
    /// the drops ate the curve bends themselves ("pitch bend MIDI
    /// commands aren't being sent to plugins"). Post-adopt, widen and
    /// range-change re-arm semantics are unchanged (the v242 pins own
    /// those). RED pre-fix on every count below (7× the pushes).
    #[test]
    fn v333_fresh_epoch_bursts_once_per_channel() {
        let mut bm = BendMirror::new(Arc::new(AtomicU8::new(2)));
        let mut got: Vec<[u8; 3]> = Vec::new();
        // Curve arm: 10 events on ch0, all before any adopt. +1 st is
        // under the range 2 — no widen may fire (the pin owns the announce
        // law, not the widen law).
        let wire = crate::audio::curve_wire(0, 1.0);
        for _ in 0..10 {
            bm.apply(wire, |q| {
                got.push(q);
                true
            });
        }
        assert_eq!(got.len(), 6 + 10, "one RPN0 burst for the epoch, then bend-only");
        assert_eq!(&got[..6], &rpn0_burst(0, 2)[..]);
        assert!(
            got[6..].iter().all(|m| m[0] & 0xF0 == 0xE0),
            "everything after the burst is the bend itself"
        );
        // A SECOND channel in the same epoch carries its OWN burst.
        got.clear();
        let wire1 = crate::audio::curve_wire(1, 1.0);
        for _ in 0..3 {
            bm.apply(wire1, |q| {
                got.push(q);
                true
            });
        }
        assert_eq!(got.len(), 6 + 3, "ch1 announces once, then bend-only");
        assert_eq!(&got[..6], &rpn0_burst(1, 2)[..]);
        // Roll arm, fresh channel ch3: first bend bursts, repeats do not
        // — and every message still passes (the roll arm never dedups).
        got.clear();
        let roll3 = [0xE3u8, 0x40, 0x41];
        bm.apply(roll3, |q| {
            got.push(q);
            true
        });
        bm.apply(roll3, |q| {
            got.push(q);
            true
        });
        assert_eq!(got.len(), 6 + 2, "roll arm: one burst per epoch per channel");
        assert_eq!(&got[..6], &rpn0_burst(3, 2)[..]);
    }

    /// v333 (card t_497ae33c): the widen law is quantum-aware —
    /// `curve_wire_st` decodes the 0.004 st wire quantum in f32, landing
    /// 1 ULP above integer semitones (a +7 st curve reads 7.0000005); a
    /// bare `ceil()` then announced 8 st for a 7 st curve (the repro's
    /// RPN0-msb=8 observation). Half the quantum (0.002) absorbs the ULP;
    /// a genuinely deeper value (n + 0.004) still widens to n+1.
    /// RED pre-fix on the first assert (8 != 7).
    #[test]
    fn v333_curve_widen_no_ulp_overshoot() {
        let range = Arc::new(AtomicU8::new(2));
        let mut bm = BendMirror::new(range.clone());
        bm.adopt(|_| true);
        // Exactly +7 st on the wire: raw 9942 = 8192 + 1750 quanta
        // (d1 = 9942 & 0x7F = 86, d2 = (9942 >> 7) | 0x80 = 205).
        bm.apply([0xE0, 86, 205], |_| true);
        assert_eq!(
            range.load(Ordering::Relaxed),
            7,
            "+7.000 st announces EXACTLY 7 (the f32 ULP is absorbed)"
        );
        // One quantum deeper (raw 9943): genuinely beyond 7 st -> 8.
        bm.apply([0xE0, 87, 205], |_| true);
        assert_eq!(
            range.load(Ordering::Relaxed),
            8,
            "n + 0.004 st still widens to n+1"
        );
    }

    /// v333 (card t_497ae33c): host-level flood law on a real VST2 entry —
    /// 64 curve events in ONE block on a fresh instance announce ONCE per
    /// channel (the w6 fixture counts CC6 arrivals — one per RPN0 burst:
    /// probe 9000). Pre-fix the `seen == MAX` term re-burst per event:
    /// 64 feed bursts + the eager ch0 adopt burst = 65 CC6s; post-fix:
    /// the feed announce + the adopt announce = 2. The bends themselves
    /// all arrive (probe 9003), the range never spurious-widens (probe
    /// 9001), nothing drops.
    #[test]
    fn v333_fresh_instance_curve_block_announces_once() {
        let (file, fixture) = w6_vst2_copy("v333burst");
        let load = open(&fixture, VstKind::V2, 48_000, None)
            .unwrap_or_else(|e| panic!("{file} opens: {e}"));
        let e = &load.entry;
        e.set_bend_range(2);
        let rt = rt(e);
        assert_eq!(rt.v2_probe(9000), 0, "fresh instance has seen no CC6 yet");
        let inp = vec![0.0f32; VST_BLOCK];
        let mut outp = vec![0.0f32; VST_BLOCK];
        // 64 curve events on ch0, +1 st each (under the track range).
        let wire = crate::audio::curve_wire(0, 1.0);
        let evs: Vec<(usize, [u8; 3])> = (0..64).map(|i| (8 + i as usize, wire)).collect();
        e.process_with_midi(&inp, &mut outp, &evs);
        assert_eq!(
            rt.v2_probe(9000),
            2,
            "feed announce + eager ch0 adopt announce — ONCE per channel per epoch (pre-fix: 65)"
        );
        assert_eq!(rt.v2_probe(9001), 2, "range stays the track value — nothing spurious");
        assert_ne!(rt.v2_probe(9003), 0, "the curve bends reached the plugin");
        assert_eq!(e.midi_drops(), 0, "the block never overflows");
    }

    // ---- plugin-own bend-range cell detection ----

    fn v297_desc(name: &str) -> VstParamDesc {
        VstParamDesc {
            name: name.into(),
            ..Default::default()
        }
    }

    /// Ultra's real label law, measured live (norm 0..1 -> "0".."36").
    fn v297_ultra_label(norm: f64) -> Option<String> {
        Some(format!("{}", (norm * 36.0).round() as i32))
    }

    #[test]
    fn v297_detects_plugin_bend_range_cell_from_labels() {
        let descs = vec![
            v297_desc("Volume"),
            v297_desc("Dynamics Gate Range"), // 'range' but not 'bend'
            v297_desc("Bend Range"),
        ];
        let cell = detect_bend_range_cell(&descs, |k, n| {
            assert_eq!(k, 2, "only the bend+range cell may be sampled");
            v297_ultra_label(n)
        })
        .expect("Ultra-shaped cell must be detected");
        assert_eq!(cell.index, 2);
        assert!((cell.full_scale_st() - 36.0).abs() < 0.01, "full scale 36 st");
        // The cell drives the plugin's scale to the track range: Ultra's
        // measured law is 0.3333 -> 12 st.
        assert!((cell.norm_for(12.0) - 1.0 / 3.0).abs() < 1e-4);
        assert!((cell.norm_for(2.0) - 2.0 / 36.0).abs() < 1e-4);
        assert_eq!(cell.norm_for(99.0), 1.0, "deeper than full scale walls at 1.0");
        assert_eq!(cell.norm_for(0.0), 0.0);
    }

    #[test]
    fn v297_cell_detector_rejects_non_bend_lookalikes() {
        // Name matches but labels are not numbers (an enum like "Wide").
        let d = vec![v297_desc("Bend Range")];
        assert!(detect_bend_range_cell(&d, |_, n| Some(if n < 0.5 { "Narrow" } else { "Wide" }.into())).is_none());
        // Reversed knob (decreasing) — not a bend range we can drive.
        assert!(detect_bend_range_cell(&d, |_, n| Some(format!("{}", ((1.0 - n) * 12.0) as i32))).is_none());
        // Non-linear taper (the middle samples miss the end-to-end line).
        assert!(detect_bend_range_cell(&d, |_, n| Some(format!("{}", (n * n * 24.0).round() as i32))).is_none());
        // Absurd span.
        assert!(detect_bend_range_cell(&d, |_, n| Some(format!("{}", (n * 500.0) as i32))).is_none());
        // Plugin that refuses to format.
        assert!(detect_bend_range_cell(&d, |_, _| None).is_none());
        // Read-only / program-change cells are never driven.
        let mut ro = v297_desc("Bend Range");
        ro.writable = false;
        assert!(detect_bend_range_cell(&[ro], |_, n| v297_ultra_label(n)).is_none());
        // No bend cell at all.
        assert!(detect_bend_range_cell(&[v297_desc("Cutoff")], |_, n| v297_ultra_label(n)).is_none());
    }

    #[test]
    fn v297_label_parser_reads_spans_not_signs() {
        assert_eq!(parse_label_semitones("12"), Some(12.0));
        assert_eq!(parse_label_semitones("2 st"), Some(2.0));
        assert_eq!(parse_label_semitones("\u{b1}3.5 semitones"), Some(3.5));
        assert_eq!(parse_label_semitones("-7"), Some(7.0));
        assert_eq!(parse_label_semitones("off"), None);
        assert_eq!(parse_label_semitones(""), None);
    }

    /// A plugin that IGNORES RPN0 and scales its wheel by its own cell: with
    /// the cell driven to the announced range the heard pitch is right at
    /// every range; undriven (the pre-fix state) it is wrong. This is the
    /// Ultra failure expressed as arithmetic over the SAME wire the engine
    /// produces; the live-plugin check was a scratch rig (the example was
    /// removed under the hygiene rule that examples must be referenced).
    #[test]
    fn v297_driven_cell_makes_rpn0_ignoring_plugin_land_on_the_written_pitch() {
        let cell = detect_bend_range_cell(&[v297_desc("Bend Range")], |_, n| v297_ultra_label(n))
            .unwrap();
        // Plugin side: heard st = wheel/8191 * (plugin's OWN range).
        let plugin_scale = |norm: f32| cell.intercept + cell.slope * norm;
        for range in [2u8, 12, 24] {
            let (bends, _) = v297_run_curve(range, 2.0);
            let last = v297_wheel(*bends.last().unwrap());
            // Pre-fix: the plugin keeps its default cell (2 st) whatever we announce.
            let undriven = last as f32 / 8191.0 * plugin_scale(2.0 / 36.0);
            // Post-fix: the host drove the cell to `range`.
            let driven = last as f32 / 8191.0 * plugin_scale(cell.norm_for(range as f32));
            assert!(
                (driven - 2.0).abs() * 100.0 <= 1.0,
                "range {range}: driven plugin must read 2.0 st, got {driven}"
            );
            if range != 2 {
                assert!(
                    (undriven - 2.0).abs() > 0.5,
                    "range {range}: the pre-fix state must be audibly wrong ({undriven} st) — pin has teeth"
                );
            }
        }
    }

    /// Wiring pin (sabotage-provable, runtime-built needles): BOTH hosts must
    /// drive a detected plugin bend-range cell from (a) the control-thread
    /// `set_bend_range` and (b) the RT block-head adopt (which is where an
    /// auto-widen lands — no control-thread call ever sees it); the dedup
    /// memory must be reset by flush in both hosts.
    #[test]
    fn v297_hosts_drive_plugin_bend_cell_and_reset_wheel_on_flush() {
        let vst = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/vsthost.rs"));
        let clap = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/claphost.rs"));
        let vcode = v242_prod_vst(vst);
        let ccode = v242_prod_clap(clap);
        let nf = format!(".{}_for(", "norm");
        let sbr = "fn set_bend_range(&self, st: u8)";
        let vset = v227_fn_body(&vcode, sbr);
        assert!(vset.contains(&nf), "v297: vsthost set_bend_range must drive the plugin's own cell");
        let cset = v227_fn_body(&ccode, sbr);
        assert!(cset.contains(&nf), "v297: claphost set_bend_range must drive the plugin's own cell");
        // RT adopt: the adopted range is forwarded to the cell in BOTH hosts.
        assert_eq!(
            vcode.matches(&nf).count(),
            2,
            "v297: vsthost drives the cell from exactly two seams (set_bend_range + RT adopt)"
        );
        assert_eq!(
            ccode.matches(&nf).count(),
            2,
            "v297: claphost drives the cell from exactly two seams (set_bend_range + RT adopt)"
        );
        let adopted = format!("{} = bend.adopt(", "adopted");
        assert!(vcode.contains(&adopted), "v297: vsthost must keep the adopted range");
        assert!(ccode.contains(&adopted), "v297: claphost must keep the adopted range");
        // flush forgets the dedup memory (queued bends never reached the plugin).
        let rw = format!("bend.{}()", "reset_wheel");
        assert!(v227_fn_body(&vcode, "pub fn flush(&self)").contains(&rw), "v297: vsthost flush");
        assert!(v227_fn_body(&ccode, "fn flush(&self)").contains(&rw), "v297: claphost flush");
        // The limit accessor is wired through both hosts (UI echo, AC-3).
        let lim = "fn bend_range_limit(&self)";
        assert!(vcode.matches(lim).count() >= 2, "v297: trait default + RtStageEntry impl");
        assert_eq!(ccode.matches(lim).count(), 1, "v297: ClapStageEntry impl");
    }

    #[test]
    fn v242_partition_due_order() {
        let q = |tag: u8, pos: i64| QueuedMidi::new([tag, 1, 2], pos);
        let mut pending = vec![q(1, 5), q(2, 3), q(3, 3), q(4, 1), q(5, 7)];
        let mut deliver = vec![q(9, 9)]; // must be CLEARED, not appended to
        partition_due(&mut pending, &mut deliver, 4);
        // Due (pos < 4): tags 4(1), 2(3), 3(3) — STABLE: tag 2 before tag 3
        // (engine feeds offs before ons at the same sample).
        assert_eq!(
            deliver.iter().map(|x| x.m[0]).collect::<Vec<_>>(),
            vec![4, 2, 3],
            "stable position sort must preserve fed order at equal positions"
        );
        assert_eq!(
            pending.iter().map(|x| (x.m[0], x.pos)).collect::<Vec<_>>(),
            vec![(1, 5), (5, 7)],
            "kept messages compact in fed order"
        );
        // v141 no-churn: capacity persists across blocks (cleared, not destroyed).
        let cap = deliver.capacity();
        partition_due(&mut pending, &mut deliver, 4);
        assert!(deliver.is_empty());
        assert_eq!(deliver.capacity(), cap, "deliver is cleared, never destroyed");
        // Nothing due → pending untouched.
        partition_due(&mut pending, &mut deliver, 1);
        assert_eq!(pending.len(), 2);
        assert!(deliver.is_empty());
    }

    /// v595 (card t_43745ce4): the FIRST event-carrying block of a fresh
    /// entry allocates nothing on the RT thread. Measured before the fix
    /// (this same pin, asserting nothing): VST3 first block 3 allocs, VST2
    /// first block 18 allocs, steady state 0 — `deliver` / `ev_pool` /
    /// `ev_batch` were `Vec::new()` and grew lazily inside `process`.
    #[test]
    fn v595_first_event_block_is_alloc_free() {
        let inp = vec![0.0f32; VST_BLOCK];
        let mut outp = vec![0.0f32; VST_BLOCK];
        let evs = [(8usize, [0x90u8, 60, 100]), (16, [0xB0, 7, 99]), (24, [0x80, 60, 0])];
        let v3 = open(v66_fixture(v66_lib()).as_path(), VstKind::V3, 48_000, None).expect("v3");
        let n3 = crate::testing_alloc::allocs_during(|| {
            v3.entry.process_with_midi(&inp, &mut outp, &evs)
        });
        let (_f, fx) = w6_vst2_copy("v595first");
        let v2 = open(&fx, VstKind::V2, 48_000, None).expect("v2");
        let n2 = crate::testing_alloc::allocs_during(|| {
            v2.entry.process_with_midi(&inp, &mut outp, &evs)
        });
        assert_eq!(n3, 0, "VST3 first event block allocated {n3} time(s) on the RT thread");
        assert_eq!(n2, 0, "VST2 first event block allocated {n2} time(s) on the RT thread");
        assert_eq!(rt(&v2.entry).midi_drops(), 0);
    }

    /// v259 (card t_de9809a4): the probe spawn must carry the CLAP kind
    /// token (the child's main.rs dispatch arm exists ONLY for tokens it
    /// parses) and forward the descriptor id for multi-entry bundles.
    /// Split-literal scan: the pin's own needles must never re-form in
    /// the source (vacuity law).
    #[test]
    fn v259_probe_spawn_carries_clap_token_and_pid() {
        let src = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/vsthost.rs"));
        // REGION-scoped: the token mapping must live INSIDE probe_editor
        // (the battery taught us a global contains() passes off the
        // unrelated kind-decode arm at the top of the file).
        let from = src
            .find("pub fn probe_editor")
            .expect("probe_editor exists");
        let rel = src[from..]
            .find("\n    fn ")
            .or_else(|| src[from..].find("\n    pub fn \n"))
            .unwrap_or(4096);
        let region = &src[from..from + rel.min(4096)];
        let joined = format!("{} => \"{}\"", "VstKind::Clap", concat!("CLA", "P"));
        assert!(
            region.contains(&joined),
            "probe_editor itself must translate VstKind::Clap into the probe token"
        );
        let pid_env = format!("SLOOPER_EDITOR_{}", "PROBE_ID");
        assert!(
            region.contains(&pid_env),
            "probe spawn must forward the descriptor id (multi-plugin .clap files)"
        );
        // active_call polarity: the mapping must live on an ACTIVE line.
        for line in region.lines().filter(|l| l.contains(&joined)) {
            let t = line.trim_start();
            assert!(
                !t.starts_with("//") && !t.starts_with("///"),
                "the Clap token mapping sits on a COMMENT line (inactive)"
            );
        }
    }

    /// v345 (card t_096e194e) dead-pub-surface pin: `instantiation_count`
    /// (v17 scan-cache identity) and `gui_heartbeat` (v16 pump-rate) stay
    /// private test hooks; their counter fetch_adds SURVIVE because these
    /// readers survive. Needles concat!-split (vacuity doctrine).
    #[test]
    fn v345_dead_surface_vsthost() {
        let src = include_str!("vsthost.rs");
        assert!(
            !src.contains(concat!("pub fn ", "instantiation_count(")),
            "instantiation_count must stay private (v345)"
        );
        assert!(src.contains(concat!("fn ", "instantiation_count() -> u64")));
        assert!(
            !src.contains(concat!("pub fn ", "gui_heartbeat(")),
            "gui_heartbeat must stay private (v345)"
        );
        assert!(src.contains(concat!("fn ", "gui_heartbeat() -> u64")));
        assert!(
            src.contains(concat!("GUI_HEARTBEAT.fetch_add(1, Ordering::", "Relaxed);")),
            "the pump-loop heartbeat fetch_add must survive (its reader lives)"
        );
    }
}

// ======================================================================
// v401 (card t_8497ae2e): per-note VST3 tuning (kTuningTypeID) pins.
// Fixture: scripts/porting/v401_vst3_fixture.c — advertises the Tuning
// note expression and records every voice's note-on / expression / off.
// ======================================================================
#[cfg(test)]
mod v401_tests {
    use super::*;
    use crate::audio::{stage_edo, tune_raw, tune_st, TuneMode, TUNE_KEY, TUNE_PANIC};
    use std::path::PathBuf;

    fn fixture(dir: &str, stem: &str) -> PathBuf {
        let name = format!("{stem}.{}", if cfg!(windows) { "dll" } else { "so" });
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join(dir)
            .join(name);
        assert!(
            p.is_file(),
            "fixture missing: {} (scripts/porting/v401_build_fixtures.sh)",
            p.display()
        );
        p
    }

    #[derive(Debug, Clone, Copy, Default)]
    struct Vox {
        id: i32,
        pitch: i32,
        off_on: i32,
        off_tune: i32,
        tuning: f64,
        n_expr: i32,
    }
    #[derive(Debug, Default)]
    struct Obs {
        n_on: i32,
        n_off: i32,
        n_expr: i32,
        n_bend: i32,
        vox: Vec<Vox>,
        offs: Vec<(i32, i32)>, // (noteId, pitch)
    }

    /// Parse the v401 observer block (see the fixture header): envelope
    /// payload = [i32 program, f64 level] + 4 x i32 + 8 x 32 B + 8 x 16 B.
    fn parse(save: &[u8]) -> Obs {
        assert!(save.len() >= 28 + 444, "state too short: {}", save.len());
        assert_eq!(&save[0..16], b"VST3HOST_STATE\0\0");
        assert_eq!(
            u32::from_le_bytes(save[20..24].try_into().unwrap()),
            444,
            "payload length"
        );
        let i32_at = |o: usize| i32::from_le_bytes(save[o..o + 4].try_into().unwrap());
        let mut o = 40; // payload start 28 + program(4) + level(8)
        let (n_on, n_off, n_expr, n_bend) =
            (i32_at(o), i32_at(o + 4), i32_at(o + 8), i32_at(o + 12));
        o += 16;
        let mut vox = Vec::new();
        for _ in 0..8 {
            vox.push(Vox {
                id: i32_at(o),
                pitch: i32_at(o + 4),
                off_on: i32_at(o + 8),
                off_tune: i32_at(o + 12),
                tuning: f64::from_le_bytes(save[o + 16..o + 24].try_into().unwrap()),
                n_expr: i32_at(o + 24),
            });
            o += 32;
        }
        let mut offs = Vec::new();
        for _ in 0..8 {
            offs.push((i32_at(o), i32_at(o + 4)));
            o += 16;
        }
        Obs {
            n_on,
            n_off,
            n_expr,
            n_bend,
            vox,
            offs,
        }
    }

    impl Obs {
        /// Events recorded after `base` (counts subtracted, record tables
        /// shifted past the base's entries).
        fn since(self, base: &Obs) -> Obs {
            Obs {
                n_on: self.n_on - base.n_on,
                n_off: self.n_off - base.n_off,
                n_expr: self.n_expr - base.n_expr,
                n_bend: self.n_bend - base.n_bend,
                vox: self.vox.into_iter().skip(base.n_on as usize).collect(),
                offs: self.offs.into_iter().skip(base.n_off as usize).collect(),
            }
        }
    }

    /// Independent derivation of the EDO target (NOT `tune::residual`):
    /// exact semitone offset of physical key `k` vs the nearest 12-EDO key.
    fn want(n: f64, root: f64, k: f64) -> (u8, f64) {
        let semis = (k - root) * 12.0 / n; // semitones above the root key
        let nearest = semis.round();
        ((root + nearest) as u8, semis - nearest)
    }

    struct Tune(u32, u8);
    impl Tune {
        fn set(n: u32, root: u8) -> Self {
            let (bn, br) = crate::tune::get();
            crate::tune::set(n, root);
            Tune(bn, br)
        }
    }
    impl Drop for Tune {
        fn drop(&mut self) {
            crate::tune::set(self.0, self.1);
        }
    }

    fn run(entry: &dyn StageEntry, keys: &[u8], tuned: bool, off_keys: &[u8]) -> Obs {
        let rt = entry
            .as_any()
            .downcast_ref::<RtStageEntry>()
            .expect("RtStageEntry");
        let inp = vec![0.0f32; VST_BLOCK];
        let mut outp = vec![0.0f32; VST_BLOCK];
        entry.process(&inp, &mut outp); // init block (RPN0 burst etc.)
        // The open-time capability probe leaves its own 2 voices in the
        // fixture's recorder — every pin reads DELTAS against this base.
        let base = parse(&rt.save_state().expect("fixture state"));
        let mut evq: Vec<(usize, [u8; 3])> = Vec::new();
        let mut res = crate::audio::EdoRes::default();
        for &k in keys {
            stage_edo(&mut evq, 16, 3, 0, k, 100, &mut res, if tuned { TuneMode::Vst3 } else { TuneMode::Off });
        }
        entry.process_with_midi(&inp, &mut outp, &evq);
        entry.process(&inp, &mut outp);
        if !off_keys.is_empty() {
            evq.clear();
            for &k in off_keys {
                stage_edo(&mut evq, 8, 0, 0, k, 0, &mut res, if tuned { TuneMode::Vst3 } else { TuneMode::Off });
            }
            entry.process_with_midi(&inp, &mut outp, &evq);
            entry.process(&inp, &mut outp);
        }
        let after = parse(&rt.save_state().expect("fixture state"));
        after.since(&base)
    }

    /// THE acceptance pin: a 19-EDO chord on a plugin that advertises
    /// kTuningTypeID gives every note its own voice carrying ITS exact
    /// residual (cents error per note reported), and the channel wheel is
    /// never touched. Independent expectation, not `tune::residual`.
    #[test]
    fn v401_vst3_chord_at_19edo_gets_per_note_tuning() {
        let _t = Tune::set(19, 60);
        let load = open(
            fixture("v401", "v401-vst3").as_path(),
            VstKind::V3,
            48_000,
            None,
        )
        .expect("v401 fixture opens");
        let e = &load.entry;
        assert!(
            e.note_tuning(),
            "fixture advertises kTuningTypeID -> note_tuning()"
        );
        let keys = [61u8, 64, 67];
        let o = run(e.as_ref(), &keys, true, &[]);
        assert_eq!(o.n_on, 3, "one voice per chord note");
        assert_eq!(o.n_expr, 3, "one tuning expression per voice");
        assert_eq!(o.n_bend, 0, "NO shared channel bend on the per-note path");
        let mut ids: Vec<i32> = o.vox[..3].iter().map(|v| v.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 3, "distinct note ids");
        for (k, v) in keys.iter().zip(o.vox.iter()) {
            let (note, r) = want(19.0, 60.0, *k as f64);
            assert_eq!(v.pitch, note as i32, "key {k}: nearest 12-EDO key");
            assert_eq!(v.n_expr, 1, "key {k}: exactly one expression");
            assert_eq!(
                v.off_tune, v.off_on,
                "key {k}: tuning lands at the note-on sample"
            );
            let got_st = (v.tuning - 0.5) * 240.0;
            let cents = (got_st - r) * 100.0;
            println!(
                "v401 chord key {k}: note {note} want {r:+.4} st got {got_st:+.4} st -> error {cents:+.4} cents"
            );
            assert!(
                cents.abs() < 0.02,
                "key {k}: {cents} cents off the exact EDO pitch"
            );
        }
        // The three residuals differ: a shared bend could only carry one.
        assert!(o.vox[0].tuning != o.vox[1].tuning && o.vox[1].tuning != o.vox[2].tuning);
    }

    /// Note-off pairs by PHYSICAL key: at 24-EDO keys 60 and 61 sound the
    /// SAME nearest note (60, residuals 0 and +0.5) — releasing key 61 must
    /// release ITS voice, not the first one.
    #[test]
    fn v401_vst3_note_off_releases_its_own_voice() {
        let _t = Tune::set(24, 60);
        let load = open(
            fixture("v401", "v401-vst3").as_path(),
            VstKind::V3,
            48_000,
            None,
        )
        .expect("v401 fixture opens");
        let o = run(load.entry.as_ref(), &[60, 61], true, &[61]);
        assert_eq!((o.vox[0].pitch, o.vox[1].pitch), (60, 60), "same sounded key");
        assert_eq!(o.n_off, 1);
        assert_eq!(
            o.offs[0],
            (o.vox[1].id, 60),
            "off carries the SECOND voice's id"
        );
        assert!((o.vox[1].tuning - (0.5 + 0.5 / 240.0)).abs() < 1e-6);
    }

    /// Transport stop / seek: every tuned voice gets its note-off.
    #[test]
    fn v401_vst3_all_notes_off_releases_tuned_voices() {
        let _t = Tune::set(19, 60);
        let load = open(
            fixture("v401", "v401-vst3").as_path(),
            VstKind::V3,
            48_000,
            None,
        )
        .expect("v401 fixture opens");
        let e = &load.entry;
        let rt = e.as_any().downcast_ref::<RtStageEntry>().unwrap();
        let o0 = run(e.as_ref(), &[61, 64, 67], true, &[]);
        assert_eq!(o0.n_off, 0);
        let base = parse(&rt.save_state().unwrap());
        e.all_notes_off();
        let inp = vec![0.0f32; VST_BLOCK];
        let mut outp = vec![0.0f32; VST_BLOCK];
        e.process(&inp, &mut outp);
        e.process(&inp, &mut outp);
        let o = parse(&rt.save_state().unwrap()).since(&base);
        assert_eq!(o.n_off, 3, "panic released every tuned voice");
        let mut on: Vec<i32> = o0.vox[..3].iter().map(|v| v.id).collect();
        let mut off: Vec<i32> = o.offs[..3].iter().map(|x| x.0).collect();
        on.sort_unstable();
        off.sort_unstable();
        assert_eq!(on, off, "each off names the id its on minted");
    }

    /// A plugin WITHOUT the expression (the v66 fixture) keeps today's bend
    /// path: no markers, one shared bend per injected residual, plain notes.
    #[test]
    fn v401_vst3_without_expression_keeps_the_bend_path() {
        let _t = Tune::set(19, 60);
        let file = if cfg!(windows) {
            "v66-vst3.dll"
        } else {
            "v66-vst3.so"
        };
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("v66")
            .join(file);
        let load = open(p.as_path(), VstKind::V3, 48_000, None).expect("v66 fixture opens");
        assert!(
            !load.entry.note_tuning(),
            "no INoteExpressionController -> bend path"
        );
        let mut evq = Vec::new();
        let mut res = crate::audio::EdoRes::default();
        stage_edo(&mut evq, 16, 3, 0, 61, 100, &mut res, load.entry.tune_mode());
        assert!(
            evq.iter().all(|(_, m)| m[0] < 0xF0),
            "bend-path stream carries no private markers: {evq:?}"
        );
        assert_eq!(evq.len(), 2, "one bend + one note-on, exactly as v164");
    }

    /// 12-EDO is byte-identical whether or not the plugin tunes per note.
    #[test]
    fn v401_stage_n12_passthrough_with_tuned_flag() {
        let _t = Tune::set(12, 60);
        for (kind, ch, d1, d2) in [
            (3u8, 1u8, 60u8, 99u8),
            (0, 1, 61, 0),
            (5, 2, 5, 70),
            (1, 0, 7, 64),
        ] {
            let (mut a, mut b) = (Vec::new(), Vec::new());
            let mut res = crate::audio::EdoRes::default();
            stage_edo(&mut a, 7, kind, ch, d1, d2, &mut res, TuneMode::Off);
            stage_edo(&mut b, 7, kind, ch, d1, d2, &mut res, TuneMode::Vst3);
            assert_eq!(a, b, "kind {kind}: tuned flag must not change a 12-EDO stream");
            assert_eq!(a.len(), 1);
        }
    }

    /// Staging law (pure): tuned note-on = [mark, key, note-on]; no bend; the
    /// off names the physical key; marker codec round-trips; markers can never
    /// be mistaken for channel-voice bytes.
    #[test]
    fn v401_stage_tuned_stream_and_marker_codec() {
        let _t = Tune::set(24, 60);
        let mut evq = Vec::new();
        let mut res = crate::audio::EdoRes::default();
        stage_edo(&mut evq, 10, 3, 1, 61, 99, &mut res, TuneMode::Vst3);
        assert_eq!(evq.len(), 3, "mark + key + note-on, no bend: {evq:?}");
        assert_eq!(evq[0].1, [0xF5, (tune_raw(0.5) & 0x7F) as u8, (tune_raw(0.5) >> 7) as u8]);
        assert_eq!(evq[1].1, [TUNE_KEY, 61, 0]);
        assert_eq!(evq[2].1, [0x91, 60, 99]);
        assert_eq!(res[1], 0.0, "wheel residual stays zero on the per-note path");
        evq.clear();
        stage_edo(&mut evq, 4, 0, 1, 61, 0, &mut res, TuneMode::Vst3);
        assert_eq!(
            evq.iter().map(|x| x.1).collect::<Vec<_>>(),
            vec![[TUNE_KEY, 61, 0], [0x81, 60, 0]]
        );
        for st in [-0.5f32, -0.368, 0.0, 0.001, 0.5, 1.0] {
            let raw = tune_raw(st);
            let (lsb, msb) = ((raw & 0x7F) as u8, (raw >> 7) as u8);
            assert!(lsb < 0x80 && msb < 0x80, "7-bit data bytes");
            assert!((tune_st(lsb, msb) as f32 - st).abs() < 1.5e-4, "{st}");
        }
        // Marker statuses must sit in the system-common range no channel-
        // voice stream can carry (checked at compile time).
        const _: () = assert!(TUNE_KEY >= 0xF0 && TUNE_PANIC >= 0xF0);
    }

    /// Goertzel power (Hann) of `x` at `f` Hz, 48 kHz.
    fn g_pow(x: &[f32], f: f64) -> f64 {
        let n = x.len() as f64;
        let c = 2.0 * (2.0 * std::f64::consts::PI * f / 48_000.0).cos();
        let (mut s1, mut s2) = (0.0f64, 0.0f64);
        for (i, &v) in x.iter().enumerate() {
            let h = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n).cos();
            let s = v as f64 * h + c * s1 - s2;
            s2 = s1;
            s1 = s;
        }
        s1 * s1 + s2 * s2 - c * s1 * s2
    }

    /// Spectral peak offset in cents (0.25-cent scan, +-60 c) around `f0`.
    fn peak_cents(x: &[f32], f0: f64) -> f64 {
        let (mut best, mut bp) = (0.0f64, -1.0f64);
        for s in -240..=240 {
            let c = s as f64 / 4.0;
            let p = g_pow(x, f0 * 2f64.powf(c / 1200.0));
            if p > bp {
                bp = p;
                best = c;
            }
        }
        best
    }

    fn render_chord(entry: &dyn StageEntry, keys: &[u8], tuned: bool) -> Vec<f32> {
        let sil = vec![0.0f32; VST_BLOCK];
        let mut out = vec![0.0f32; VST_BLOCK];
        for _ in 0..4 {
            entry.process(&sil, &mut out);
        }
        let mut evq: Vec<(usize, [u8; 3])> = Vec::new();
        let mut res = crate::audio::EdoRes::default();
        for &k in keys {
            stage_edo(&mut evq, 8, 3, 0, k, 110, &mut res, if tuned { TuneMode::Vst3 } else { TuneMode::Off });
        }
        let mut all = Vec::new();
        for b in 0..90 {
            let ev: &[(usize, [u8; 3])] = if b == 0 { &evq } else { &[] };
            entry.process_with_midi(&sil, &mut out, ev);
            all.extend_from_slice(&out);
        }
        all[(0.5 * 48_000.0) as usize..].to_vec()
    }

    /// AUDIO acceptance (the user's complaint, end to end): a 19-EDO chord
    /// through the real host + a plugin that honours kTuningTypeID sounds
    /// EVERY note on its exact EDO pitch, measured spectrally per note.
    /// The same chord on the legacy shared-bend path (tuned=false) is the
    /// negative control: at least one note lands > 20 cents off.
    #[test]
    fn v401_vst3_chord_audio_is_in_tune_per_note_and_bend_path_is_not() {
        let _t = Tune::set(19, 60);
        let load = open(
            fixture("v401", "v401-vst3").as_path(),
            VstKind::V3,
            48_000,
            None,
        )
        .expect("v401 fixture opens");
        let e = &load.entry;
        let keys = [61u8, 64, 67];
        let hz = |k: u8| 440.0 * 2f64.powf((k as f64 - 60.0) * 12.0 / 19.0 / 12.0 - 9.0 / 12.0);
        let x = render_chord(e.as_ref(), &keys, true);
        for &k in &keys {
            let c = peak_cents(&x, hz(k));
            println!("v401 audio per-note key {k}: {:.3} Hz error {c:+.2} cents", hz(k));
            assert!(c.abs() <= 1.0, "key {k}: {c} cents off with per-note tuning");
        }
        // Negative control: the SAME fixture stream via the channel-bend
        // path (the fixture has no wheel handling, so any note whose
        // residual is non-zero reads off by that residual).
        let e2 = open(
            fixture("v401", "v401-vst3").as_path(),
            VstKind::V3,
            48_000,
            None,
        )
        .expect("reopen");
        let y = render_chord(e2.entry.as_ref(), &keys, false);
        let worst = keys
            .iter()
            .map(|&k| peak_cents(&y, hz(k)).abs())
            .fold(0.0f64, f64::max);
        assert!(worst > 20.0, "control must be audibly out of tune (worst {worst})");
    }

    /// A plugin that ADVERTISES kTuningTypeID but ignores it (the deaf
    /// fixture; OneTrick CHONK behaves exactly so on the dev host) must NOT
    /// take the per-note path — it would strand every non-12 note on its
    /// nearest 12-EDO key.
    #[test]
    fn v401_vst3_advertised_but_deaf_tuning_keeps_the_bend_path() {
        let load = open(
            fixture("v401", "v401-deaf-vst3").as_path(),
            VstKind::V3,
            48_000,
            None,
        )
        .expect("deaf fixture opens");
        assert!(
            !load.entry.note_tuning(),
            "advertises but never honours -> behavioural probe must say no"
        );
    }
}

#[cfg(all(test, windows))]
mod v3150_sibling_dll_tests;

#[cfg(test)]
mod v1580_tests {
    use super::*;
    include!("vsthost/v1580_teardown_tests.rs");
}

#[cfg(test)]
mod v2990_tests {
    use super::*;
    include!("vsthost/v2990_scan_folder_cache_tests.rs");
}
