//! CLAP 1.x plugin hosting (v34 R3).
//!
//! A third plugin backend alongside VST2 (vendor/vst2) and VST3 (vst3-host):
//! a small hand-written binding to the C ABI described by the vendored
//! headers in `vendor/clap-headers/` (CLAP 1.2.2, MIT). The ABI is a single
//! exported `clap_entry` struct: init → factory → create_plugin → per-plugin
//! extension interfaces (`clap.params`, `clap.audio-ports`, `clap.state`,
//! `clap.gui`, `clap.preset-load/2`, note-ports; the host answers `clap.log`,
//! `clap.gui`, `clap.preset-load/2`, `clap.timer-support`, `clap.posix-fd-support`).
//!
//! Hard rules inherited from the VST hosting experience (see the slooper-dev
//! skill + plugin-hosting.md):
//! - Plugin libraries are NEVER dlclosed and their instances are never
//!   destroyed (no Drop) — a JUCE/Steinberg toolkit teardown while another
//!   instance is alive is unrecoverable. Entries leak, on purpose.
//! - v116: EVERY call into the plugin (open/probe handshake, RT
//!   process/start_processing, chunk save, preset-load, discovery) runs
//!   inside `crate::ffiguard::guarded` — CLAP ecosystems are C++, and a
//!   throw reaching a Rust frame would std::terminate the DAW. The catch
//!   turns the fault into a load error, a bypassed (parked) entry, or an
//!   empty verdict, with a status echo on stderr. (VST doctrine, v42.)
//! - All instantiation happens on the persistent `clap-gui` owner thread
//!   (v266, `clap_owner_tx`) under `vst_loader_lock()` (plugin factories
//!   touch process-global state; JUCE binds its MessageManager to the first
//!   thread that touches the plugin).
//! - The audio thread allocates nothing and takes no locks: one
//!   `UnsafeCell<RtState>` per entry, same shape as the VST2 stage entry.
//! - Parameter cells ([`VstParams`], normalized 0..1) are the ONLY param
//!   surface the UI touches; the audio thread converts them to CLAP's PLAIN
//!   values and delivers them as sample-accurate `PARAM_VALUE` events.
//!
//! Scope notes (the v1 cuts, as amended since):
//! - ~~No CLAP GUI hosting~~ **AMENDED v259 (card t_de9809a4, user report
//!   2026-12-03): the `clap.gui` extension IS hosted.** An embedded native
//!   window (x11 on Linux, win32 on the parity lane) is created on the
//!   SOUNDING instance through `vstedit`'s shared editor pump — the same
//!   container/verify/harvest windowing a VST3 editor uses. `has_editor()`
//!   is true exactly when the plugin answers `clap.gui` AND
//!   `is_api_supported(native, embedded)`; the host parameter window is
//!   the fallback ONLY for plugins that truly ship no window (the v36
//!   fallback path). The old v34 "window-less, the slider window IS the
//!   editor" doctrine no longer governs.
//! - Floating-only gui (`is_floating` support without any embed api) is
//!   not hosted: such plugins keep the parameter-window fallback.
//! - Output events (plugin→host param echo, NOTE_END voice tracking) are
//!   ACCEPTED AND DROPPED (`cb_out_try_push` stores nothing: the v610 sweep
//!   found the 16 KiB per-entry ring behind it had no reader; v750 removed
//!   it); the editor pump instead POLLS `params.get_value` on its housekeeping beat (main-thread,
//!   spec-legal: the clap-gui owner thread IS the plugin main thread; the RT
//!   path never calls it).
//! - Latency (v710): `clap.latency` `get` is read ONCE after `activate` and
//!   exposed through `StageEntry::latency_samples`; offline renders
//!   compensate it (pre-roll + discard), the live path only REPORTS it
//!   (the echo ring still carries dry audio until the plugin produces
//!   output). A mid-session `host.latency.changed` is NOT tracked.
//! - A `.clap` file may contain several plugins; every descriptor is
//!   scanned and its id travels through `VstEntry`/`ChainSave`/`ChainRow`.

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{LazyLock, Mutex};

use crate::vsthost::{
    partition_due, vst_loader_lock, BendMirror, FxRing, MidiRelease, PresetLoadEvent, PresetLocation,
    QueuedMidi, StageEntry, VstKind, VstParamDesc, VstParams, MIDI_QUEUE_CAP, MIDI_RESET_CAP, PRESET_KIND_FILE,
    PRESET_KIND_PLUGIN, VST_BLOCK,
};

// ================================================================ FFI ====
//
// Layout-equivalent structs for the CLAP 1.2.2 C ABI (field order IS the
// contract; cross-checked against vendor/clap-headers/include/clap/*.h).

#[allow(non_camel_case_types)]
mod ffi {
    use super::*;

    pub const CLAP_EVENT_NOTE_ON: u16 = 0;
    pub const CLAP_EVENT_NOTE_OFF: u16 = 1;
    /// v400 (card t_fa75827a): `clap_event_note_expression` + its TUNING id
    /// (byte-exact vs vendor/clap-headers events.h; pinned by
    /// `v400_clap_note_expression_header_parity`).
    pub const CLAP_EVENT_NOTE_EXPRESSION: u16 = 4;
    pub const CLAP_NOTE_EXPRESSION_TUNING: i32 = 2;
    pub const CLAP_NOTE_DIALECT_CLAP: u32 = 1 << 0;
    pub const CLAP_EVENT_PARAM_VALUE: u16 = 5;
    pub const CLAP_EVENT_MIDI: u16 = 10;
    pub const CLAP_PARAM_IS_READONLY: u32 = 1 << 3;
    pub const CLAP_PARAM_IS_HIDDEN: u32 = 1 << 2;
    /// v74: `CLAP_PARAM_IS_ENUM` — the plugin declares an integer choice
    /// parameter spanning min..=max; the row renders as a picker.
    pub const CLAP_PARAM_IS_ENUM: u32 = 1 << 4;
    pub const CLAP_PROCESS_ERROR: i32 = 0;

    /// v155: the ext/log.h severity family (clap 1.2.2 order — the old
    /// gate comment claimed the draft-era reverse order, fatal first;
    /// the v155_ header-parity pin keeps these exact against the
    /// vendored authority).
    pub const CLAP_LOG_DEBUG: u32 = 0;
    pub const CLAP_LOG_INFO: u32 = 1;
    /// host_log_cb prints this severity and above unconditionally.
    pub const CLAP_LOG_WARNING: u32 = 2;
    pub const CLAP_LOG_ERROR: u32 = 3;
    pub const CLAP_LOG_FATAL: u32 = 4;
    pub const CLAP_LOG_HOST_MISBEHAVING: u32 = 5;
    pub const CLAP_LOG_PLUGIN_MISBEHAVING: u32 = 6;
    // Keep the full family referenced (only WARNING feeds the gate).
    const _: [(&str, u32); 7] = [
        ("DEBUG", CLAP_LOG_DEBUG),
        ("INFO", CLAP_LOG_INFO),
        ("WARNING", CLAP_LOG_WARNING),
        ("ERROR", CLAP_LOG_ERROR),
        ("FATAL", CLAP_LOG_FATAL),
        ("HOST_MISBEHAVING", CLAP_LOG_HOST_MISBEHAVING),
        ("PLUGIN_MISBEHAVING", CLAP_LOG_PLUGIN_MISBEHAVING),
    ];

    pub const CLAP_NAME_SIZE: usize = 256;
    pub const CLAP_PATH_SIZE: usize = 1024;

    pub static CLAP_PLUGIN_FACTORY_ID_C: &CStr = c"clap.plugin-factory";
    pub static CLAP_EXT_PARAMS_C: &CStr = c"clap.params";
    pub static CLAP_EXT_AUDIO_PORTS_C: &CStr = c"clap.audio-ports";
    pub static CLAP_EXT_STATE_C: &CStr = c"clap.state";
    /// v710: `clap.latency` — the plugin's reported processing latency.
    pub static CLAP_EXT_LATENCY_C: &CStr = c"clap.latency";
    pub static CLAP_EXT_NOTE_PORTS_C: &CStr = c"clap.note-ports";
    /// v67: plugin-side preset-load notification (CLAP v1 has no preset
    /// enumeration; this is the whole factory-preset story). The vendored
    /// 1.2.2 header ships primary + compat ids - answer both (the strings are
    /// pinned byte-exact by `v610_clap_ext_ids_match_vendored_headers`).
    pub static CLAP_EXT_PRESET_LOAD_C: &CStr = c"clap.preset-load/2";
    pub static CLAP_EXT_PRESET_LOAD_COMPAT_C: &CStr = c"clap.preset-load.draft/2";
    /// v79: entry-level preset-discovery factory ids (primary + compat).
    pub static CLAP_PRESET_DISCOVERY_FACTORY_ID_C: &CStr =
        c"clap.preset-discovery-factory/2";
    pub static CLAP_PRESET_DISCOVERY_FACTORY_ID_COMPAT_C: &CStr =
        c"clap.preset-discovery-factory/draft-2";
    /// v259 (overrides the v34 window-less doctrine): `clap.gui` hosting.
    /// Id + windowing API strings are byte-exact against the vendored
    /// `ext/gui.h` (pinned by `v610_clap_ext_ids_match_vendored_headers`).
    pub static CLAP_EXT_GUI_C: &CStr = c"clap.gui";
    /// v287 (card t_ac31c384): the two HOST service extensions the JUCE
    /// CLAP wrapper runs its Linux event loop through (byte-exact against
    /// vendor/clap-headers ext/timer-support.h + ext/posix-fd-support.h).
    pub static CLAP_EXT_TIMER_SUPPORT_C: &CStr = c"clap.timer-support";
    #[cfg(unix)]
    pub static CLAP_EXT_POSIX_FD_SUPPORT_C: &CStr = c"clap.posix-fd-support";
    /// The API this build embeds plugin windows with: x11 on the Linux/
    /// XWayland lane, win32 on the parity lane. Floating windows are never
    /// hosted (v259: embed-only; floating-only plugins keep the parameter
    /// window fallback).
    #[cfg(unix)]
    pub static CLAP_WINDOW_API_NATIVE_C: &CStr = c"x11";
    #[cfg(windows)]
    pub static CLAP_WINDOW_API_NATIVE_C: &CStr = c"win32";
    /// v79: `clap_preset_discovery_flags` (only what the crawl reads).
    pub const CLAP_PRESET_DISCOVERY_IS_FACTORY_CONTENT: u32 = 1 << 0;

    #[repr(C)]
    pub struct ClapVersion {
        pub major: u32,
        pub minor: u32,
        pub revision: u32,
    }

    #[repr(C)]
    pub struct ClapEntry {
        pub clap_version: ClapVersion,
        pub init: unsafe extern "C" fn(plugin_path: *const c_char) -> bool,
        pub deinit: unsafe extern "C" fn(),
        pub get_factory: unsafe extern "C" fn(factory_id: *const c_char) -> *const c_void,
    }

    #[repr(C)]
    pub struct ClapPluginDescriptor {
        pub clap_version: ClapVersion,
        pub id: *const c_char,
        pub name: *const c_char,
        pub vendor: *const c_char,
        pub url: *const c_char,
        pub manual_url: *const c_char,
        pub support_url: *const c_char,
        pub version: *const c_char,
        pub description: *const c_char,
        pub features: *const *const c_char,
    }

    // v117 (card t_a4175cb0): EVERY field below whose fn is implemented by
    // THIS file is `extern "C-unwind"`, and so are all Rust-implemented
    // callback fields in the other host-side vtables here (log, preset-load,
    // event lists, streams, discovery indexer/receiver). These fns run when
    // PLUGIN code calls back into the host; a plain "C" ABI frame carries a
    // `panic_cannot_unwind` guard, so a Rust panic inside one aborts (no
    // ffiguard catch can ever see it) and a C++ throw from the plugin cannot
    // unwind through it either. C-unwind keeps the vtable layout identical —
    // the callee just promises an unwindable frame. rustc E0308s across the
    // unwind ABI (no fn-pointer coercion between "C" and "C-unwind"), so
    // decl and impl can never drift apart silently. Plugin-IMPLEMENTED
    // vtables (entry/factory/plugin/provider) stay plain "C": we only call
    // those, and `crate::ffiguard::guarded` at the call site is their
    // firewall (v116). Do not add a new host-side callback on plain "C".
    #[repr(C)]
    pub struct ClapHost {
        pub clap_version: ClapVersion,
        pub host_data: *mut c_void,
        pub name: *const c_char,
        pub vendor: *const c_char,
        pub url: *const c_char,
        pub version: *const c_char,
        pub get_extension:
            unsafe extern "C-unwind" fn(host: *const ClapHost, id: *const c_char) -> *const c_void,
        pub request_restart: unsafe extern "C-unwind" fn(host: *const ClapHost),
        pub request_process: unsafe extern "C-unwind" fn(host: *const ClapHost),
        pub request_callback: unsafe extern "C-unwind" fn(host: *const ClapHost),
    }

    #[repr(C)]
    pub struct ClapHostLog {
        /// severity: clap 1.2.2 order — 0 debug, 1 info, 2 warning,
        /// 3 error, 4 fatal, 5 host-misbehaving, 6 plugin-misbehaving
        /// (ext/log.h; v155 corrected the draft-era reverse claim)
        pub log: unsafe extern "C-unwind" fn(host: *const ClapHost, severity: u32, message: *const c_char),
    }

    #[repr(C)]
    pub struct ClapPluginFactory {
        pub get_plugin_count: unsafe extern "C" fn(f: *const ClapPluginFactory) -> u32,
        pub get_plugin_descriptor: unsafe extern "C" fn(
            f: *const ClapPluginFactory,
            index: u32,
        ) -> *const ClapPluginDescriptor,
        pub create_plugin: unsafe extern "C" fn(
            f: *const ClapPluginFactory,
            host: *const ClapHost,
            plugin_id: *const c_char,
        ) -> *const ClapPlugin,
    }

    #[repr(C)]
    pub struct ClapPlugin {
        pub desc: *const ClapPluginDescriptor,
        pub plugin_data: *mut c_void,
        pub init: unsafe extern "C" fn(p: *const ClapPlugin) -> bool,
        pub destroy: unsafe extern "C" fn(p: *const ClapPlugin),
        pub activate: unsafe extern "C" fn(
            p: *const ClapPlugin,
            sr: f64,
            min_frames: u32,
            max_frames: u32,
        ) -> bool,
        pub deactivate: unsafe extern "C" fn(p: *const ClapPlugin),
        pub start_processing: unsafe extern "C" fn(p: *const ClapPlugin) -> bool,
        pub stop_processing: unsafe extern "C" fn(p: *const ClapPlugin),
        pub reset: unsafe extern "C" fn(p: *const ClapPlugin),
        pub process: unsafe extern "C" fn(p: *const ClapPlugin, proc: *const ClapProcess) -> i32,
        pub get_extension:
            unsafe extern "C" fn(p: *const ClapPlugin, id: *const c_char) -> *const c_void,
        pub on_main_thread: unsafe extern "C" fn(p: *const ClapPlugin),
    }

    #[repr(C)]
    pub struct ClapAudioBuffer {
        pub data32: *mut *mut f32,
        pub data64: *mut *mut f64,
        pub channel_count: u32,
        pub latency: u32,
        pub constant_mask: u64,
    }

    #[repr(C)]
    pub struct ClapEventHeader {
        pub size: u32,
        pub time: u32,
        pub space_id: u16,
        pub type_: u16,
        pub flags: u32,
    }

    #[repr(C)]
    pub struct ClapEventNote {
        pub header: ClapEventHeader,
        pub note_id: i32,
        pub port_index: i16,
        pub channel: i16,
        pub key: i16,
        pub velocity: f64,
    }

    #[repr(C)]
    pub struct ClapEventNoteExpression {
        pub header: ClapEventHeader,
        pub expression_id: i32,
        pub note_id: i32,
        pub port_index: i16,
        pub channel: i16,
        pub key: i16,
        pub value: f64,
    }

    #[repr(C)]
    pub struct ClapNotePortInfo {
        pub id: u32,
        pub supported_dialects: u32,
        pub preferred_dialect: u32,
        pub name: [c_char; CLAP_NAME_SIZE],
    }

    #[repr(C)]
    pub struct ClapPluginNotePorts {
        pub count: unsafe extern "C" fn(p: *const ClapPlugin, is_input: bool) -> u32,
        pub get: unsafe extern "C" fn(
            p: *const ClapPlugin,
            index: u32,
            is_input: bool,
            out: *mut ClapNotePortInfo,
        ) -> bool,
    }

    #[repr(C)]
    pub struct ClapEventParamValue {
        pub header: ClapEventHeader,
        pub param_id: u32,
        pub cookie: *mut c_void,
        pub note_id: i32,
        pub port_index: i16,
        pub channel: i16,
        pub key: i16,
        pub value: f64,
    }

    #[repr(C)]
    pub struct ClapEventMidi {
        pub header: ClapEventHeader,
        pub port_index: u16,
        pub data: [u8; 3],
    }

    /// v520 (card t_d2de8ad2): `clap_event_transport` (CLAP_EVENT_TRANSPORT
    /// = 9; byte-exact vs vendor/clap-headers events.h — pinned by
    /// `v520_clap_transport_event_layout`). Handed to the plugin as
    /// `clap_process.transport`.
    #[repr(C)]
    pub struct ClapEventTransport {
        pub header: ClapEventHeader,
        pub flags: u32,
        pub song_pos_beats: i64,
        pub song_pos_seconds: i64,
        pub tempo: f64,
        pub tempo_inc: f64,
        pub loop_start_beats: i64,
        pub loop_end_beats: i64,
        pub loop_start_seconds: i64,
        pub loop_end_seconds: i64,
        pub bar_start: i64,
        pub bar_number: i32,
        pub tsig_num: u16,
        pub tsig_denom: u16,
    }

    pub const CLAP_EVENT_TRANSPORT: u16 = 9;
    pub const CLAP_TRANSPORT_HAS_TEMPO: u32 = 1 << 0;
    pub const CLAP_TRANSPORT_HAS_BEATS_TIMELINE: u32 = 1 << 1;
    pub const CLAP_TRANSPORT_HAS_SECONDS_TIMELINE: u32 = 1 << 2;
    pub const CLAP_TRANSPORT_HAS_TIME_SIGNATURE: u32 = 1 << 3;
    pub const CLAP_TRANSPORT_IS_PLAYING: u32 = 1 << 4;
    /// `CLAP_BEATTIME_FACTOR` / `CLAP_SECTIME_FACTOR` (1 << 31 fixed point).
    pub const CLAP_TIME_FACTOR: f64 = (1u64 << 31) as f64;

    impl ClapEventTransport {
        pub const fn zeroed() -> Self {
            ClapEventTransport {
                header: ClapEventHeader {
                    size: std::mem::size_of::<ClapEventTransport>() as u32,
                    time: 0,
                    space_id: 0,
                    type_: CLAP_EVENT_TRANSPORT,
                    flags: 0,
                },
                flags: 0,
                song_pos_beats: 0,
                song_pos_seconds: 0,
                tempo: 0.0,
                tempo_inc: 0.0,
                loop_start_beats: 0,
                loop_end_beats: 0,
                loop_start_seconds: 0,
                loop_end_seconds: 0,
                bar_start: 0,
                bar_number: 0,
                tsig_num: 0,
                tsig_denom: 0,
            }
        }
    }

    /// Pure `HostTransport` -> `clap_event_transport` mapping.
    pub fn transport_event(t: &crate::vsthost::HostTransport) -> ClapEventTransport {
        let mut e = ClapEventTransport::zeroed();
        e.flags = CLAP_TRANSPORT_HAS_TEMPO
            | CLAP_TRANSPORT_HAS_BEATS_TIMELINE
            | CLAP_TRANSPORT_HAS_SECONDS_TIMELINE
            | CLAP_TRANSPORT_HAS_TIME_SIGNATURE
            | if t.playing { CLAP_TRANSPORT_IS_PLAYING } else { 0 };
        e.song_pos_beats = (t.pos_q * CLAP_TIME_FACTOR).round() as i64;
        e.song_pos_seconds =
            ((t.pos_samples.max(0) as f64 / t.sample_rate) * CLAP_TIME_FACTOR).round() as i64;
        e.tempo = t.bpm;
        e.bar_start = (t.bar_start_q * CLAP_TIME_FACTOR).round() as i64;
        e.bar_number = t.bar_number;
        e.tsig_num = t.num.min(u16::MAX as u32) as u16;
        e.tsig_denom = t.den as u16;
        e
    }

    /// Host -> plugin event list (the host implements size/get).
    #[repr(C)]
    pub struct ClapInputEvents {
        pub ctx: *mut c_void,
        pub size: unsafe extern "C-unwind" fn(list: *const ClapInputEvents) -> u32,
        pub get: unsafe extern "C-unwind" fn(
            list: *const ClapInputEvents,
            index: u32,
        ) -> *const ClapEventHeader,
    }

    /// Plugin -> host event list (the host implements try_push).
    #[repr(C)]
    pub struct ClapOutputEvents {
        pub ctx: *mut c_void,
        pub try_push: unsafe extern "C-unwind" fn(
            list: *const ClapOutputEvents,
            event: *const ClapEventHeader,
        ) -> bool,
    }

    /// v67: host sink for `clap.preset-load/2` (v67). The plugin reports a
    /// preset it loaded through its own machinery (`loaded`), or a failed
    /// load location (`on_error`).
    #[repr(C)]
    pub struct ClapHostPresetLoad {
        pub on_error: unsafe extern "C-unwind" fn(
            host: *const ClapHost,
            location_kind: u32,
            location: *const c_char,
            load_key: *const c_char,
            os_error: i32,
            msg: *const c_char,
        ),
        pub loaded: unsafe extern "C-unwind" fn(
            host: *const ClapHost,
            location_kind: u32,
            location: *const c_char,
            load_key: *const c_char,
        ),
    }

    /// v79: plugin side of `clap.preset-load/2` — host-commanded load
    /// ([`crate::vsthost::StageEntry::load_preset_location`]).
    #[repr(C)]
    pub struct ClapPluginPresetLoad {
        pub from_location: unsafe extern "C" fn(
            plugin: *const ClapPlugin,
            location_kind: u32,
            location: *const c_char,
            load_key: *const c_char,
        ) -> bool,
    }

    // ---- v259: gui family (ext/gui.h) ----

    /// `clap_window_t`: api tag + the handle union. ONE `usize` slot is
    /// layout-faithful on both hosted targets: the union's largest member
    /// is a pointer (8 bytes on x86-64 everywhere), x11's `clap_xwnd` is
    /// a 64-bit `unsigned long` under LP64, and win32's `clap_hwnd` is a
    /// `void*`. (v60 trap class: C `long` widths differ per target — the
    /// union never narrows below pointer size, so `usize` is exact.)
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct ClapWindow {
        pub api: *const c_char,
        pub handle: usize,
    }

    #[repr(C)]
    pub struct ClapGuiResizeHints {
        pub can_resize_horizontally: bool,
        pub can_resize_vertically: bool,
        pub preserve_aspect_ratio: bool,
        pub aspect_ratio_width: u32,
        pub aspect_ratio_height: u32,
    }

    /// v259: plugin side of `clap.gui` (host-implemented side is
    /// [`ClapHostGui`]). Plugin-IMPLEMENTED vtable ⇒ plain `"C"` (we call
    /// through it; `ffiguard::guarded` at the call site is the firewall —
    /// v116/v117 doctrine).
    #[allow(clippy::type_complexity)] // the ABI's own fn-pointer table; field order IS the contract
    #[repr(C)]
    pub struct ClapPluginGui {
        pub is_api_supported: unsafe extern "C" fn(
            p: *const ClapPlugin,
            api: *const c_char,
            is_floating: bool,
        ) -> bool,
        pub get_preferred_api: unsafe extern "C" fn(
            p: *const ClapPlugin,
            api: *const *const c_char,
            is_floating: *mut bool,
        ) -> bool,
        pub create: unsafe extern "C" fn(
            p: *const ClapPlugin,
            api: *const c_char,
            is_floating: bool,
        ) -> bool,
        pub destroy: unsafe extern "C" fn(p: *const ClapPlugin),
        pub set_scale: unsafe extern "C" fn(p: *const ClapPlugin, scale: f64) -> bool,
        pub get_size:
            unsafe extern "C" fn(p: *const ClapPlugin, w: *mut u32, h: *mut u32) -> bool,
        pub can_resize: unsafe extern "C" fn(p: *const ClapPlugin) -> bool,
        pub get_resize_hints:
            unsafe extern "C" fn(p: *const ClapPlugin, hints: *mut ClapGuiResizeHints) -> bool,
        pub adjust_size:
            unsafe extern "C" fn(p: *const ClapPlugin, w: *mut u32, h: *mut u32) -> bool,
        pub set_size: unsafe extern "C" fn(p: *const ClapPlugin, w: u32, h: u32) -> bool,
        pub set_parent:
            unsafe extern "C" fn(p: *const ClapPlugin, window: *const ClapWindow) -> bool,
        pub set_transient:
            unsafe extern "C" fn(p: *const ClapPlugin, window: *const ClapWindow) -> bool,
        pub suggest_title: unsafe extern "C" fn(p: *const ClapPlugin, title: *const c_char),
        pub show: unsafe extern "C" fn(p: *const ClapPlugin) -> bool,
        pub hide: unsafe extern "C" fn(p: *const ClapPlugin) -> bool,
    }

    /// v259: HOST side of `clap.gui` — the plugin's channel to ask for
    /// resize / show / hide / report-close. Host-implemented ⇒ C-unwind
    /// (v117 rule: plain "C" frames abort instead of letting ffiguard
    /// catch a plugin-side throw).
    #[repr(C)]
    pub struct ClapHostGui {
        pub resize_hints_changed: unsafe extern "C-unwind" fn(host: *const ClapHost),
        pub request_resize:
            unsafe extern "C-unwind" fn(host: *const ClapHost, w: u32, h: u32) -> bool,
        pub request_show: unsafe extern "C-unwind" fn(host: *const ClapHost) -> bool,
        pub request_hide: unsafe extern "C-unwind" fn(host: *const ClapHost) -> bool,
        pub closed: unsafe extern "C-unwind" fn(host: *const ClapHost, was_destroyed: bool),
    }

    /// v287: HOST side of `clap.timer-support` (host-implemented => C-unwind).
    #[repr(C)]
    pub struct ClapHostTimerSupport {
        pub register_timer:
            unsafe extern "C-unwind" fn(host: *const ClapHost, period_ms: u32, id: *mut u32) -> bool,
        pub unregister_timer: unsafe extern "C-unwind" fn(host: *const ClapHost, id: u32) -> bool,
    }

    /// v287: PLUGIN side of `clap.timer-support`.
    #[repr(C)]
    pub struct ClapPluginTimerSupport {
        pub on_timer: unsafe extern "C" fn(p: *const ClapPlugin, id: u32),
    }

    /// v287: HOST side of `clap.posix-fd-support`.
    #[cfg(unix)]
    #[repr(C)]
    pub struct ClapHostPosixFd {
        pub register_fd:
            unsafe extern "C-unwind" fn(host: *const ClapHost, fd: i32, flags: u32) -> bool,
        pub modify_fd:
            unsafe extern "C-unwind" fn(host: *const ClapHost, fd: i32, flags: u32) -> bool,
        pub unregister_fd: unsafe extern "C-unwind" fn(host: *const ClapHost, fd: i32) -> bool,
    }

    /// v287: PLUGIN side of `clap.posix-fd-support`.
    #[cfg(unix)]
    #[repr(C)]
    pub struct ClapPluginPosixFd {
        pub on_fd: unsafe extern "C" fn(p: *const ClapPlugin, fd: i32, flags: u32),
    }

    // ---- v79: preset-discovery family (factory/preset-discovery.h) ----
    // Entry-level factory ("clap.preset-discovery-factory/2"): the host
    // creates a provider, becomes its indexer (declare_* callbacks land
    // here), crawls the declared FILE locations and reads each file's
    // presets through a metadata receiver — then feeds the collected
    // (kind, location, load_key) triples into ClapPluginPresetLoad.

    #[repr(C)]
    pub struct ClapUniversalPluginId {
        pub abi: *const c_char,
        pub id: *const c_char,
    }

    #[repr(C)]
    pub struct ClapPresetDiscoveryProviderDescriptor {
        pub clap_version: ClapVersion,
        pub id: *const c_char,
        pub name: *const c_char,
        pub vendor: *const c_char,
    }

    #[repr(C)]
    pub struct ClapPresetDiscoveryFiletype {
        pub name: *const c_char,
        pub description: *const c_char,
        pub file_extension: *const c_char,
    }

    #[repr(C)]
    pub struct ClapPresetDiscoveryLocation {
        pub flags: u32,
        pub name: *const c_char,
        pub kind: u32,
        pub location: *const c_char,
    }

    #[repr(C)]
    pub struct ClapPresetDiscoverySoundpack {
        pub flags: u32,
        pub id: *const c_char,
        pub name: *const c_char,
        pub description: *const c_char,
        pub homepage_url: *const c_char,
        pub vendor: *const c_char,
        pub image_path: *const c_char,
        pub release_timestamp: u64,
    }

    #[repr(C)]
    pub struct ClapPresetDiscoveryMetadataReceiver {
        pub receiver_data: *mut c_void,
        pub on_error: unsafe extern "C-unwind" fn(
            receiver: *const ClapPresetDiscoveryMetadataReceiver,
            os_error: i32,
            error_message: *const c_char,
        ),
        pub begin_preset: unsafe extern "C-unwind" fn(
            receiver: *const ClapPresetDiscoveryMetadataReceiver,
            name: *const c_char,
            load_key: *const c_char,
        ) -> bool,
        pub add_plugin_id: unsafe extern "C-unwind" fn(
            receiver: *const ClapPresetDiscoveryMetadataReceiver,
            plugin_id: *const ClapUniversalPluginId,
        ),
        pub set_soundpack_id: unsafe extern "C-unwind" fn(
            receiver: *const ClapPresetDiscoveryMetadataReceiver,
            soundpack_id: *const c_char,
        ),
        pub add_creator: unsafe extern "C-unwind" fn(
            receiver: *const ClapPresetDiscoveryMetadataReceiver,
            creator: *const c_char,
        ),
        pub set_description: unsafe extern "C-unwind" fn(
            receiver: *const ClapPresetDiscoveryMetadataReceiver,
            description: *const c_char,
        ),
        pub set_timestamps: unsafe extern "C-unwind" fn(
            receiver: *const ClapPresetDiscoveryMetadataReceiver,
            creation_time: u64,
            modification_time: u64,
        ),
        pub add_feature: unsafe extern "C-unwind" fn(
            receiver: *const ClapPresetDiscoveryMetadataReceiver,
            feature: *const c_char,
        ),
        pub add_extra_info: unsafe extern "C-unwind" fn(
            receiver: *const ClapPresetDiscoveryMetadataReceiver,
            key: *const c_char,
            value: *const c_char,
        ),
    }

    #[repr(C)]
    pub struct ClapPresetDiscoveryProvider {
        pub desc: *const ClapPresetDiscoveryProviderDescriptor,
        pub provider_data: *mut c_void,
        pub init: unsafe extern "C" fn(provider: *const ClapPresetDiscoveryProvider) -> bool,
        pub destroy: unsafe extern "C" fn(provider: *const ClapPresetDiscoveryProvider),
        pub get_metadata: unsafe extern "C" fn(
            provider: *const ClapPresetDiscoveryProvider,
            location_kind: u32,
            location: *const c_char,
            metadata_receiver: *const ClapPresetDiscoveryMetadataReceiver,
        ) -> bool,
        pub get_extension: unsafe extern "C" fn(
            provider: *const ClapPresetDiscoveryProvider,
            extension_id: *const c_char,
        ) -> *const c_void,
    }

    #[repr(C)]
    pub struct ClapPresetDiscoveryIndexer {
        pub clap_version: ClapVersion,
        pub name: *const c_char,
        pub vendor: *const c_char,
        pub url: *const c_char,
        pub version: *const c_char,
        pub indexer_data: *mut c_void,
        pub declare_filetype: unsafe extern "C-unwind" fn(
            indexer: *const ClapPresetDiscoveryIndexer,
            filetype: *const ClapPresetDiscoveryFiletype,
        ) -> bool,
        pub declare_location: unsafe extern "C-unwind" fn(
            indexer: *const ClapPresetDiscoveryIndexer,
            location: *const ClapPresetDiscoveryLocation,
        ) -> bool,
        pub declare_soundpack: unsafe extern "C-unwind" fn(
            indexer: *const ClapPresetDiscoveryIndexer,
            soundpack: *const ClapPresetDiscoverySoundpack,
        ) -> bool,
        pub get_extension: unsafe extern "C-unwind" fn(
            indexer: *const ClapPresetDiscoveryIndexer,
            extension_id: *const c_char,
        ) -> *const c_void,
    }

    #[repr(C)]
    pub struct ClapPresetDiscoveryFactory {
        pub count: unsafe extern "C" fn(factory: *const ClapPresetDiscoveryFactory) -> u32,
        pub get_descriptor: unsafe extern "C" fn(
            factory: *const ClapPresetDiscoveryFactory,
            index: u32,
        ) -> *const ClapPresetDiscoveryProviderDescriptor,
        pub create: unsafe extern "C" fn(
            factory: *const ClapPresetDiscoveryFactory,
            indexer: *const ClapPresetDiscoveryIndexer,
            provider_id: *const c_char,
        ) -> *const ClapPresetDiscoveryProvider,
    }

    #[repr(C)]
    pub struct ClapProcess {
        pub steady_time: i64,
        pub frames_count: u32,
        pub transport: *const c_void,
        pub audio_inputs: *const ClapAudioBuffer,
        pub audio_outputs: *mut ClapAudioBuffer,
        pub audio_inputs_count: u32,
        pub audio_outputs_count: u32,
        pub in_events: *const ClapInputEvents,
        pub out_events: *const ClapOutputEvents,
    }

    #[repr(C)]
    pub struct ClapParamInfo {
        pub id: u32,
        pub flags: u32,
        pub cookie: *mut c_void,
        pub name: [c_char; CLAP_NAME_SIZE],
        pub module: [c_char; CLAP_PATH_SIZE],
        pub min_value: f64,
        pub max_value: f64,
        pub default_value: f64,
    }

    #[repr(C)]
    pub struct ClapPluginParams {
        pub count: unsafe extern "C" fn(p: *const ClapPlugin) -> u32,
        pub get_info:
            unsafe extern "C" fn(p: *const ClapPlugin, index: u32, out: *mut ClapParamInfo) -> bool,
        pub get_value: unsafe extern "C" fn(p: *const ClapPlugin, id: u32, out: *mut f64) -> bool,
        pub value_to_text: unsafe extern "C" fn(
            p: *const ClapPlugin,
            id: u32,
            value: f64,
            out_buffer: *mut c_char,
            capacity: u32,
        ) -> bool,
        pub text_to_value: unsafe extern "C" fn(
            p: *const ClapPlugin,
            id: u32,
            text: *const c_char,
            out: *mut f64,
        ) -> bool,
        pub flush: unsafe extern "C" fn(
            p: *const ClapPlugin,
            in_events: *const ClapInputEvents,
            out_events: *const ClapOutputEvents,
        ),
    }

    pub const CLAP_AUDIO_PORT_IS_MAIN: u32 = 1 << 0;

    #[repr(C)]
    pub struct ClapAudioPortInfo {
        pub id: u32,
        pub name: [c_char; CLAP_NAME_SIZE],
        pub flags: u32,
        pub channel_count: u32,
        pub port_type: *const c_char,
        pub in_place_pair: u32,
        // v261 (card t_4f016777): trailing fields added by later CLAP
        // 1.x minors (supports_double, is_cv, sidechain). We negotiate
        // 1.0 in the descriptor so a correct plugin stops at
        // in_place_pair, but declaring the tail keeps this struct >= the
        // largest upstream layout — a 1.2-era plugin writing its full
        // struct into our zeroed buffer cannot spill the stack.
        pub supports_double: bool,
        pub is_cv: bool,
        pub sidechain: bool,
    }

    #[repr(C)]
    pub struct ClapPluginAudioPorts {
        pub count: unsafe extern "C" fn(p: *const ClapPlugin, is_input: bool) -> u32,
        pub get: unsafe extern "C" fn(
            p: *const ClapPlugin,
            index: u32,
            is_input: bool,
            out: *mut ClapAudioPortInfo,
        ) -> bool,
    }

    #[repr(C)]
    pub struct ClapIStream {
        pub ctx: *mut c_void,
        pub read:
            unsafe extern "C-unwind" fn(s: *const ClapIStream, buffer: *mut c_void, size: u64) -> i64,
    }

    #[repr(C)]
    pub struct ClapOStream {
        pub ctx: *mut c_void,
        pub write:
            unsafe extern "C-unwind" fn(s: *const ClapOStream, buffer: *const c_void, size: u64) -> i64,
    }

    /// v710: `clap_plugin_latency` — `get` is main-thread, valid once the
    /// plugin is active.
    #[repr(C)]
    pub struct ClapPluginLatency {
        pub get: unsafe extern "C" fn(p: *const ClapPlugin) -> u32,
    }

    #[repr(C)]
    pub struct ClapPluginState {
        pub save: unsafe extern "C" fn(p: *const ClapPlugin, out: *const ClapOStream) -> bool,
        pub load: unsafe extern "C" fn(p: *const ClapPlugin, input: *const ClapIStream) -> bool,
    }

    /// Largest CLAP event we produce (param value with all fields): 56 B.
    pub const EVENT_SLOT: usize = 64;
}

/// An aligned, address-stable event storage slot.
#[repr(C, align(8))]
struct EvSlot([u8; ffi::EVENT_SLOT]);

impl Default for EvSlot {
    fn default() -> Self {
        EvSlot([0u8; ffi::EVENT_SLOT])
    }
}

// ============================================================== host =====
//
/// v117 (card t_a4175cb0): the plugin->host direction firewall. Every
/// host-implemented CLAP callback body runs inside this. A Rust panic MUST
/// NOT unwind out of a callback frame: the catchers above are the plugin's
/// C++ frames — libstdc++ `catch(...)` treats the Rust panic as a foreign
/// object and `_Unwind_DeleteException` lands in std's `__rust_drop_panic`
/// = "Rust panics must be rethrown" ABORT (measured: ffiguard's own catch
/// cannot be the recoverable landing site for a Rust panic; and the
/// personality installs Rust `catch_unwind` landing pads for ANY class, so
/// a shim-level catch_unwind would break the C++ throw path instead).
/// Catching HERE, at the boundary, converts the panic into the callback's
/// safe default (null/false/0 — the same values a declining host returns)
/// and leaves the plugin's call intact. The C-unwind ABI on the callbacks
/// stays as the doctrine defense (a future callback that legitimately
/// propagates a foreign unwind cannot re-introduce the abort at its own
/// frame).
#[inline]
fn host_cb_guard<T: Default, F: FnOnce() -> T>(f: F) -> T {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(v) => v,
        Err(payload) => {
            let s = payload
                .downcast_ref::<&str>()
                .map(|s| (*s).to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic payload".to_string());
            eprintln!("[slooper] CLAP host callback panicked (degraded to default): {s}");
            T::default()
        }
    }
}

/// v117: counts how often the panic trap below `host_log_cb` fires, so the
/// pin can prove the plugin's re-entry COMPLETED (trap hit exactly N times)
/// rather than merely that the process is still up.
#[cfg(test)]
static V117_TRAP_HITS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

// The process-wide `clap_host_t` template handed to every plugin (each entry
// gets its own copy since v67). `get_extension` answers `clap.log`,
// `clap.preset-load/2` (+ draft id), `clap.gui`, `clap.timer-support` and
// (unix) `clap.posix-fd-support`; everything else answers NULL (optional per
// spec; plugins must tolerate it). `request_callback` is latched and run by
// `pump_services`. v1026 (card t_3f2da7be): `request_restart` is LATCHED
// (`HostSlot::restart_pending`) and honored by the same pump on the plugin
// main thread — park the RT thread, `stop_processing` + `deactivate`,
// re-scan audio-ports, `activate` with the open-time parameters, un-park
// (see [`service_restart`]). `request_process` stays a documented NO-OP:
// it asks the host to wake a SLEEPING plugin, and the RT loop already calls
// `process` on every block of every entry.

struct HostGlobals {
    log: ffi::ClapHostLog,
    // The `clap_host_t` itself is PER ENTRY since v67 (host_data routes
    // plugin-side preset-load reports back to their entry); these
    // strings are shared by all entries.
    name: CString,
    vendor: CString,
    url: CString,
    version: CString,
}

unsafe impl Sync for HostGlobals {}
unsafe impl Send for HostGlobals {}

static HOST: LazyLock<HostGlobals> = LazyLock::new(|| {
    let name = CString::new("slooper").unwrap();
    let vendor = CString::new("actually-god").unwrap();
    let url = CString::new("https://github.com/actually-god/slooper").unwrap();
    let version = CString::new(env!("CARGO_PKG_VERSION")).unwrap();
    let log = ffi::ClapHostLog { log: host_log_cb };
    HostGlobals {
        log,
        name,
        vendor,
        url,
        version,
    }
});

/// v67: per-entry sink for plugin→host callbacks — the ONLY thing a
/// plugin can reach through `clap_host_t::host_data` (both the Box and
/// the Arc clone inside are LEAKED - plugins are never unloaded and
/// entries are never destroyed). v67: the preset-load report slot;
/// v259 (card t_de9809a4): gained the `clap.gui` request slot, so the
/// one global `HOST_GUI` vtable can route every request to its entry.
#[derive(Default)]
pub(crate) struct HostSlot {
    report: std::sync::Mutex<Option<crate::vsthost::PresetLoadEvent>>,
    pub(crate) gui: GuiSlot,
    /// v287: the plugin instance this slot belongs to (set right after
    /// `create_plugin`, BEFORE `init` — plugins register timers/fds from
    /// init and from gui create) so the owner-thread service pump can
    /// call `on_timer` / `on_fd` / `on_main_thread` on it.
    plugin: std::sync::atomic::AtomicPtr<ffi::ClapPlugin>,
    /// v287: registered timers + fds (clap.timer-support / posix-fd).
    svc: std::sync::Mutex<Services>,
    /// v287: `request_callback` pending — the pump runs `on_main_thread`.
    cb_pending: AtomicBool,
    /// v1026 (card t_3f2da7be): `request_restart` latched by the plugin (any
    /// thread). The owner-thread pump (`pump_services`) consumes it and runs
    /// [`service_restart`] — NEVER the callback itself, NEVER the RT thread.
    restart_pending: AtomicBool,
    /// v1026: park gate. Non-false = the RT thread must NOT call into the
    /// plugin (`process_block` answers dry passthrough). Set by
    /// `service_restart` for the duration of stop → deactivate → activate.
    rt_gate: AtomicBool,
    /// v1026: the RT thread is between `process_block`'s entry handshake and
    /// its exit, i.e. may be inside plugin code. With `rt_gate` this is a
    /// SeqCst Dekker pair: the RT side stores `in_process` then re-checks
    /// the gate; the control side stores the gate then waits for
    /// `in_process == false` — so either the RT thread sees the gate and
    /// stays out, or the control thread sees it inside and waits.
    in_process: AtomicBool,
    /// v1026: the plugin is between `start_processing` and `stop_processing`
    /// (was RtState::started). Mutated only inside the RT `in_process`
    /// window, or by `service_restart` while the gate proves the RT thread
    /// is out of the plugin.
    processing: AtomicBool,
    /// v1026: `activate` succeeded and the plugin is currently active (a
    /// restart request against a never-activated plugin is dropped).
    active: AtomicBool,
    /// v1026: a restart could not be completed (audio-ports signature
    /// changed, activate refused, plugin threw) — the entry is PARKED dead;
    /// `ClapStageEntry::is_dead` and `process_block` mirror it.
    dead: AtomicBool,
    /// v1026: the sample rate `activate` was called with (f64 bits) — the
    /// restart re-activates with the SAME parameters as open.
    sr_bits: AtomicU64,
    /// v1026: hash of the audio-ports configuration at open
    /// ([`audio_ports_signature`]); a restart that finds a different one
    /// parks the entry instead of presenting stale port arrays (UB).
    ports_sig: AtomicU64,
}

/// v287: one entry's host-side event-loop registrations.
#[derive(Default)]
struct Services {
    next_id: u32,
    /// (timer id, period, next due).
    timers: Vec<(u32, std::time::Duration, std::time::Instant)>,
    /// (fd, interest flags: 1=READ 2=WRITE 4=ERROR).
    fds: Vec<(i32, u32)>,
}

/// v287: every entry's slot, for the owner-thread service pump (slots
/// are leaked per the never-unload policy, so entries live forever).
static SERVICE_SLOTS: std::sync::Mutex<Vec<std::sync::Arc<HostSlot>>> =
    std::sync::Mutex::new(Vec::new());

/// v259: the pending `clap_host_gui` requests for one entry. Plugin
/// threads write (the callbacks are documented thread-safe); the editor
/// pump on the GUI thread swaps them out. No locks: plain atomics.
#[derive(Default)]
pub(crate) struct GuiSlot {
    /// Packed (w << 32 | h) resize request from `request_resize`; 0 =
    /// none pending. The pump swaps it to 0 when it applies the size.
    pub req_resize: AtomicU64,
    pub req_show: AtomicBool,
    pub req_hide: AtomicBool,
    /// `closed(was_destroyed)` from the plugin. 0 = none, 1 = asked to
    /// close (host still owns the gui: pump must hide()+destroy()),
    /// 2 = the plugin ALREADY destroyed it (pump must NOT call destroy
    /// again — the double-destroy class that kills JUCE editors).
    pub closed: AtomicU8,
    /// `resize_hints_changed`: the pump re-queries `get_resize_hints`.
    pub hints_dirty: AtomicBool,
}

unsafe fn host_slot_of(host: *const ffi::ClapHost) -> Option<&'static HostSlot> {
    if host.is_null() {
        return None;
    }
    let data = unsafe { (*host).host_data };
    if data.is_null() {
        return None;
    }
    Some(unsafe { &*(data as *const HostSlot) })
}

static PRESET_LOAD: ffi::ClapHostPresetLoad = ffi::ClapHostPresetLoad {
    on_error: host_preset_error,
    loaded: host_preset_loaded,
};

// ---- v259: the HOST side of clap.gui (one global vtable, per-entry
// routing through host_data; every callback is thread-safe per spec, so
// they only touch atomics and return — plugin threads must never block
// on a Rust lock the GUI thread could hold). ----

static HOST_GUI: ffi::ClapHostGui = ffi::ClapHostGui {
    resize_hints_changed: host_gui_hints_changed,
    request_resize: host_gui_request_resize,
    request_show: host_gui_request_show,
    request_hide: host_gui_request_hide,
    closed: host_gui_closed,
};

unsafe extern "C-unwind" fn host_gui_hints_changed(host: *const ffi::ClapHost) {
    host_cb_guard(|| {
        if let Some(slot) = unsafe { host_slot_of(host) } {
            slot.gui.hints_dirty.store(true, Ordering::Relaxed);
        }
    })
}

unsafe extern "C-unwind" fn host_gui_request_resize(
    host: *const ffi::ClapHost,
    w: u32,
    h: u32,
) -> bool {
    host_cb_guard(|| {
        match unsafe { host_slot_of(host) } {
            // Accept async: the editor pump applies the size on the GUI
            // thread (spec: a true return means "acknowledged"; a host
            // that cannot honor it reverts with set_size — we clamp to
            // the plugin's own adjust_size instead). A window-less entry
            // (no editor open) drops the request honestly.
            Some(slot) if w >= 8 && h >= 8 => {
                slot.gui
                    .req_resize
                    .store(((w as u64) << 32) | h as u64, Ordering::SeqCst);
                true
            }
            _ => false,
        }
    })
}

unsafe extern "C-unwind" fn host_gui_request_show(host: *const ffi::ClapHost) -> bool {
    host_cb_guard(|| {
        if let Some(slot) = unsafe { host_slot_of(host) } {
            slot.gui.req_show.store(true, Ordering::SeqCst);
            return true;
        }
        false
    })
}

unsafe extern "C-unwind" fn host_gui_request_hide(host: *const ffi::ClapHost) -> bool {
    host_cb_guard(|| {
        if let Some(slot) = unsafe { host_slot_of(host) } {
            slot.gui.req_hide.store(true, Ordering::SeqCst);
            return true;
        }
        false
    })
}

unsafe extern "C-unwind" fn host_gui_closed(host: *const ffi::ClapHost, was_destroyed: bool) {
    host_cb_guard(|| {
        if let Some(slot) = unsafe { host_slot_of(host) } {
            slot.gui
                .closed
                .store(if was_destroyed { 2 } else { 1 }, Ordering::SeqCst);
        }
    })
}

unsafe extern "C-unwind" fn host_preset_loaded(
    host: *const ffi::ClapHost,
    _location_kind: u32,
    location: *const c_char,
    load_key: *const c_char,
) {
    host_cb_guard(|| {
        if let Some(slot) = unsafe { host_slot_of(host) } {
            let mut report = slot.report.lock().unwrap_or_else(|p| p.into_inner());
            *report = Some(crate::vsthost::PresetLoadEvent::Loaded {
                location: unsafe { cstr_to_string(location) },
                load_key: (!load_key.is_null()).then(|| unsafe { cstr_to_string(load_key) }),
            });
        }
    })
}

unsafe extern "C-unwind" fn host_preset_error(
    host: *const ffi::ClapHost,
    _location_kind: u32,
    location: *const c_char,
    load_key: *const c_char,
    _os_error: i32,
    msg: *const c_char,
) {
    host_cb_guard(|| {
        if let Some(slot) = unsafe { host_slot_of(host) } {
            let mut report = slot.report.lock().unwrap_or_else(|p| p.into_inner());
            *report = Some(crate::vsthost::PresetLoadEvent::Failed {
                location: unsafe { cstr_to_string(location) },
                load_key: (!load_key.is_null()).then(|| unsafe { cstr_to_string(load_key) }),
                message: if msg.is_null() {
                    "plugin reported no message".to_string()
                } else {
                    unsafe { cstr_to_string(msg) }
                },
            });
        }
    })
}

// ======================================== v79 preset discovery ======
//
// The host's INDEXER role for `clap.preset-discovery-factory/2`: record
// what each provider declares (filetypes + locations), crawl the FILE
// locations, and read each candidate file's presets through a per-file
// metadata receiver. Everything here runs on the control thread under
// `vst_loader_lock` (entered once by `preset_locations`), never against
// a processing plugin. Providers and indexers are NEVER destroyed — the
// indexer must outlive its provider, and the standing leak policy makes
// that cheap (entries are never destroyed either).

/// Per-provider recording context (lives as `indexer_data`).
#[derive(Default)]
struct IndexCtx {
    /// Declared filetype extensions, lowercased; `""` = match every file.
    filetypes: Mutex<Vec<String>>,
    /// `(kind, flags, location)` per declared clap_preset_discovery_location_t.
    locations: Mutex<Vec<(u32, u32, Option<String>)>>,
}

/// Per-file collection context (lives as `receiver_data`, stack-bound to
/// one `get_metadata` call).
struct RunCtx {
    kind: u32,
    location: Option<String>,
    factory: bool,
    out: Vec<PresetLocation>,
    errors: Vec<String>,
}

const DISCOVERY_MAX_PROVIDERS: u32 = 8;
const DISCOVERY_MAX_FILES: usize = 512;
const DISCOVERY_MAX_PRESETS: usize = 1024;

unsafe fn index_ctx_of(ix: *const ffi::ClapPresetDiscoveryIndexer) -> Option<&'static IndexCtx> {
    if ix.is_null() {
        return None;
    }
    let d = unsafe { (*ix).indexer_data };
    if d.is_null() {
        return None;
    }
    Some(unsafe { &*(d as *const IndexCtx) })
}

unsafe fn run_ctx_of<'a>(
    recv: *const ffi::ClapPresetDiscoveryMetadataReceiver,
) -> Option<&'a mut RunCtx> {
    if recv.is_null() {
        return None;
    }
    let d = unsafe { (*recv).receiver_data };
    if d.is_null() {
        return None;
    }
    Some(unsafe { &mut *(d as *mut RunCtx) })
}

unsafe extern "C-unwind" fn idx_declare_filetype(
    ix: *const ffi::ClapPresetDiscoveryIndexer,
    ft: *const ffi::ClapPresetDiscoveryFiletype,
) -> bool {
    host_cb_guard(|| {
        let Some(ctx) = (unsafe { index_ctx_of(ix) }) else {
            return false;
        };
        if ft.is_null() {
            return false;
        }
        let ext = unsafe { cstr_to_string((*ft).file_extension) }.to_lowercase();
        if let Ok(mut v) = ctx.filetypes.lock() {
            if v.len() < 64 {
                v.push(ext);
            }
        }
        true
    })
}

unsafe extern "C-unwind" fn idx_declare_location(
    ix: *const ffi::ClapPresetDiscoveryIndexer,
    loc: *const ffi::ClapPresetDiscoveryLocation,
) -> bool {
    host_cb_guard(|| {
        let Some(ctx) = (unsafe { index_ctx_of(ix) }) else {
            return false;
        };
        if loc.is_null() {
            return false;
        }
        let (kind, flags) = unsafe { ((*loc).kind, (*loc).flags) };
        let location = unsafe {
            if (*loc).location.is_null() {
                None
            } else {
                Some(cstr_to_string((*loc).location))
            }
        };
        if let Ok(mut v) = ctx.locations.lock() {
            if v.len() < 32 {
                v.push((kind, flags, location));
            }
        }
        true
    })
}

unsafe extern "C-unwind" fn idx_declare_soundpack(
    _ix: *const ffi::ClapPresetDiscoveryIndexer,
    _sp: *const ffi::ClapPresetDiscoverySoundpack,
) -> bool {
    host_cb_guard(|| {
        true // sound packs are display metadata; the crawl does not need them
    })
}

unsafe extern "C-unwind" fn idx_get_extension(
    _ix: *const ffi::ClapPresetDiscoveryIndexer,
    _id: *const c_char,
) -> *const c_void {
    host_cb_guard(|| {
        std::ptr::null() // no indexer extensions offered (invalidation etc. unhosted)
    })
}

unsafe extern "C-unwind" fn recv_on_error(
    recv: *const ffi::ClapPresetDiscoveryMetadataReceiver,
    _os_error: i32,
    msg: *const c_char,
) {
    host_cb_guard(|| {
        if let Some(ctx) = unsafe { run_ctx_of(recv) } {
            if ctx.errors.len() < 16 {
                ctx.errors.push(unsafe { cstr_to_string(msg) });
            }
        }
    })
}

unsafe extern "C-unwind" fn recv_begin_preset(
    recv: *const ffi::ClapPresetDiscoveryMetadataReceiver,
    name: *const c_char,
    load_key: *const c_char,
) -> bool {
    host_cb_guard(|| {
        let Some(ctx) = (unsafe { run_ctx_of(recv) }) else {
            return false;
        };
        if name.is_null() {
            // preset-discovery.h: name/load_key are mandatory ONLY for
            // container entries; a whole-file preset may legally publish
            // without one. The old code dropped every NULL name (measured
            // v610: begin_preset(NULL, NULL) on a FILE kind -> true, 0
            // recorded; card t_cce74322). Now a FILE-kind entry with no
            // load_key is KEPT under the file stem as display name; a NULL
            // name WITH a load_key is container-shaped (mandatory) and
            // still drops.
            if load_key.is_null() && ctx.kind == PRESET_KIND_FILE {
                if ctx.out.len() >= DISCOVERY_MAX_PRESETS {
                    return false; // tells the provider to stop calling back
                }
                let stem = ctx
                    .location
                    .as_deref()
                    .and_then(|l| Path::new(l).file_stem().and_then(|s| s.to_str()))
                    .unwrap_or("")
                    .to_string();
                ctx.out.push(PresetLocation {
                    name: stem,
                    load_key: None,
                    kind: ctx.kind,
                    location: ctx.location.clone(),
                    factory: ctx.factory,
                });
            }
            return true;
        }
        if ctx.out.len() >= DISCOVERY_MAX_PRESETS {
            return false; // tells the provider to stop calling back
        }
        ctx.out.push(PresetLocation {
            name: unsafe { cstr_to_string(name) },
            load_key: unsafe {
                if load_key.is_null() {
                    None
                } else {
                    Some(cstr_to_string(load_key))
                }
            },
            kind: ctx.kind,
            location: ctx.location.clone(),
            factory: ctx.factory,
        });
        true
    })
}

unsafe extern "C-unwind" fn recv_pid(
    _r: *const ffi::ClapPresetDiscoveryMetadataReceiver,
    _pid: *const ffi::ClapUniversalPluginId,
) {
    host_cb_guard(|| {
    })
}
unsafe extern "C-unwind" fn recv_str1(
    _r: *const ffi::ClapPresetDiscoveryMetadataReceiver,
    _s: *const c_char,
) {
    host_cb_guard(|| {
    })
}
unsafe extern "C-unwind" fn recv_ts(_r: *const ffi::ClapPresetDiscoveryMetadataReceiver, _a: u64, _b: u64) {
    host_cb_guard(|| {
    })
}
unsafe extern "C-unwind" fn recv_str2(
    _r: *const ffi::ClapPresetDiscoveryMetadataReceiver,
    _a: *const c_char,
    _b: *const c_char,
) {
    host_cb_guard(|| {
    })
}

/// One `get_metadata` call against one file (or the plugin container).
fn discovery_run(
    prov: *const ffi::ClapPresetDiscoveryProvider,
    kind: u32,
    location: Option<&str>,
    factory: bool,
    out: &mut Vec<PresetLocation>,
) {
    let mut run = RunCtx {
        kind,
        location: location.map(|s| s.to_string()),
        factory,
        out: Vec::new(),
        errors: Vec::new(),
    };
    let recv = ffi::ClapPresetDiscoveryMetadataReceiver {
        receiver_data: std::ptr::from_mut(&mut run).cast::<c_void>(),
        on_error: recv_on_error,
        begin_preset: recv_begin_preset,
        add_plugin_id: recv_pid,
        set_soundpack_id: recv_str1,
        add_creator: recv_str1,
        set_description: recv_str1,
        set_timestamps: recv_ts,
        add_feature: recv_str1,
        add_extra_info: recv_str2,
    };
    let loc_c = location.and_then(|s| CString::new(s).ok());
    let ok = unsafe {
        ((*prov).get_metadata)(
            prov,
            kind,
            loc_c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
            &recv,
        )
    };
    // A false verdict means "this file yielded nothing" — its on_error
    // (if any) is collected in run.errors; valid files still contribute.
    if run.out.is_empty() && (!ok || !run.errors.is_empty()) {
        eprintln!(
            "[clap:discovery] {} (\"{}\")",
            run.errors
                .first()
                .map(|s| s.as_str())
                .unwrap_or("provider declined the location"),
            location.unwrap_or("(plugin)")
        );
    }
    out.append(&mut run.out);
}

/// Declared filetype filter: no (or empty) declarations match anything.
fn filetype_match(exts: &[String], path: &Path) -> bool {
    if exts.is_empty() || exts.iter().any(|e| e.is_empty()) {
        return true;
    }
    match path.extension().and_then(|e| e.to_str()) {
        Some(ext) => exts.contains(&ext.to_lowercase()),
        None => false,
    }
}

unsafe extern "C-unwind" fn host_get_extension(
    _host: *const ffi::ClapHost,
    id: *const c_char,
) -> *const c_void {
    host_cb_guard(|| {
        if id.is_null() {
            return std::ptr::null();
        }
        let id = CStr::from_ptr(id);
        if id.to_bytes() == b"clap.log" {
            return &HOST.log as *const _ as *const c_void;
        }
        // v67: clap.preset-load - the plugin's notification channel for
        // presets IT loaded (the CLAP v1 ABI has no host-side enumeration).
        // Primary + compat ids both answered.
        if id == ffi::CLAP_EXT_PRESET_LOAD_C || id == ffi::CLAP_EXT_PRESET_LOAD_COMPAT_C {
            return &PRESET_LOAD as *const _ as *const c_void;
        }
        // v259: clap.gui HOST sink (request_resize/show/hide/closed) —
        // routed per entry through host_data (the GuiSlot above).
        if id == ffi::CLAP_EXT_GUI_C {
            return &HOST_GUI as *const _ as *const c_void;
        }
        // v287: event-loop services (see the block above host_request_process).
        if id == ffi::CLAP_EXT_TIMER_SUPPORT_C {
            return &HOST_TIMER as *const _ as *const c_void;
        }
        // posix-fd is a unix extension by name; the win32 lane answers null.
        #[cfg(unix)]
        if id == ffi::CLAP_EXT_POSIX_FD_SUPPORT_C {
            return &HOST_POSIX_FD as *const _ as *const c_void;
        }
        std::ptr::null()
    })
}

/// v1026: `clap_host.request_process` — "schedule a call to process even if
/// the plugin is sleeping". Deliberately a NO-OP: this host calls `process`
/// on every block of every live entry (there is no sleeping state to wake),
/// so the request is already satisfied by the RT loop. (Was the shared
/// `host_noop` before v1026; `request_restart` is `host_request_restart`.)
unsafe extern "C-unwind" fn host_request_process(_host: *const ffi::ClapHost) { host_cb_guard(|| {}) }

// ---- v287 (card t_ac31c384): the HOST event-loop services. A JUCE CLAP
// editor on Linux is driven ENTIRELY through these: `clap.timer-support`
// drains JUCE's async message queue (repaints) and `clap.posix-fd-support`
// wakes its X11 connection (Expose / mouse). A host that answers null maps
// the editor child and then never lets it draw (blue sentinel + black,
// forever). Callbacks only touch the per-entry registry; the owner-thread
// pump (`pump_services`, called from the clap-gui loop each tick)
// dispatches `on_timer` / `on_fd` / `on_main_thread` on the plugin's main
// thread — callbacks themselves never call back into the plugin. ----

static HOST_TIMER: ffi::ClapHostTimerSupport = ffi::ClapHostTimerSupport {
    register_timer: host_timer_register,
    unregister_timer: host_timer_unregister,
};

#[cfg(unix)]
static HOST_POSIX_FD: ffi::ClapHostPosixFd = ffi::ClapHostPosixFd {
    register_fd: host_fd_register,
    modify_fd: host_fd_modify,
    unregister_fd: host_fd_unregister,
};

/// Timer periods below this are raised (spec: the host may adjust; the
/// pump ticks at ~12 ms while editors are open).
fn min_timer_ms() -> u32 {
    10
}

unsafe extern "C-unwind" fn host_timer_register(
    host: *const ffi::ClapHost,
    period_ms: u32,
    id: *mut u32,
) -> bool {
    host_cb_guard(|| {
        let Some(slot) = (unsafe { host_slot_of(host) }) else {
            return false;
        };
        if id.is_null() {
            return false;
        }
        let period = std::time::Duration::from_millis(period_ms.max(min_timer_ms()) as u64);
        let mut svc = slot.svc.lock().unwrap_or_else(|e| e.into_inner());
        svc.next_id += 1;
        let tid = svc.next_id;
        svc.timers.push((tid, period, std::time::Instant::now() + period));
        unsafe { *id = tid };
        true
    })
}

unsafe extern "C-unwind" fn host_timer_unregister(host: *const ffi::ClapHost, id: u32) -> bool {
    host_cb_guard(|| {
        let Some(slot) = (unsafe { host_slot_of(host) }) else {
            return false;
        };
        let mut svc = slot.svc.lock().unwrap_or_else(|e| e.into_inner());
        let n = svc.timers.len();
        svc.timers.retain(|t| t.0 != id);
        svc.timers.len() != n
    })
}

#[cfg(unix)]
unsafe extern "C-unwind" fn host_fd_register(host: *const ffi::ClapHost, fd: i32, flags: u32) -> bool {
    host_cb_guard(|| {
        let Some(slot) = (unsafe { host_slot_of(host) }) else {
            return false;
        };
        if fd < 0 {
            return false;
        }
        let mut svc = slot.svc.lock().unwrap_or_else(|e| e.into_inner());
        svc.fds.retain(|f| f.0 != fd);
        svc.fds.push((fd, flags));
        true
    })
}

#[cfg(unix)]
unsafe extern "C-unwind" fn host_fd_modify(host: *const ffi::ClapHost, fd: i32, flags: u32) -> bool {
    host_cb_guard(|| {
        let Some(slot) = (unsafe { host_slot_of(host) }) else {
            return false;
        };
        let mut svc = slot.svc.lock().unwrap_or_else(|e| e.into_inner());
        match svc.fds.iter_mut().find(|f| f.0 == fd) {
            Some(f) => {
                f.1 = flags;
                true
            }
            None => false,
        }
    })
}

#[cfg(unix)]
unsafe extern "C-unwind" fn host_fd_unregister(host: *const ffi::ClapHost, fd: i32) -> bool {
    host_cb_guard(|| {
        let Some(slot) = (unsafe { host_slot_of(host) }) else {
            return false;
        };
        let mut svc = slot.svc.lock().unwrap_or_else(|e| e.into_inner());
        let n = svc.fds.len();
        svc.fds.retain(|f| f.0 != fd);
        svc.fds.len() != n
    })
}

unsafe extern "C-unwind" fn host_request_callback(host: *const ffi::ClapHost) {
    host_cb_guard(|| {
        if let Some(slot) = unsafe { host_slot_of(host) } {
            slot.cb_pending.store(true, Ordering::SeqCst);
        }
    })
}

/// v1026 (card t_3f2da7be): `clap_host.request_restart` — "deactivate and
/// reactivate the plugin" (after an audio-ports rescan / latency change).
/// Callable from ANY thread (host.h marks it [thread-safe]) and the plugin's
/// frames sit under it, so it does exactly one thing: LATCH. The owner-thread
/// pump (`pump_services` → [`service_restart`]) performs the restart; the RT
/// thread never deactivates anything.
unsafe extern "C-unwind" fn host_request_restart(host: *const ffi::ClapHost) {
    host_cb_guard(|| {
        if let Some(slot) = unsafe { host_slot_of(host) } {
            slot.restart_pending.store(true, Ordering::SeqCst);
        }
    })
}

/// v1026: a stable hash of the plugin's audio-ports configuration (port
/// counts + each port's id / flags / channel_count, inputs then outputs).
/// `open_inner` sizes every presented port array from this configuration; a
/// restart that finds a DIFFERENT one must not keep presenting the old arrays
/// (process.h: counts must equal `count()` — the v1021/v1023 UB class), so
/// the entry is parked instead. 0 = no audio-ports extension.
unsafe fn audio_ports_signature(
    plugin: *const ffi::ClapPlugin,
    ports_ext: *const ffi::ClapPluginAudioPorts,
) -> u64 {
    if ports_ext.is_null() {
        return 0;
    }
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |v: u64| {
        h ^= v;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    for is_input in [true, false] {
        let n = unsafe { ((*ports_ext).count)(plugin, is_input) };
        mix(0x100 | is_input as u64);
        mix(n as u64);
        for k in 0..n.min(64) {
            let mut info: ffi::ClapAudioPortInfo = unsafe { std::mem::zeroed() };
            if unsafe { ((*ports_ext).get)(plugin, k, is_input, &mut info) } {
                mix(info.id as u64);
                mix(info.flags as u64);
                mix(info.channel_count as u64);
            } else {
                mix(u64::MAX);
            }
        }
    }
    h
}

/// v1026 (card t_3f2da7be): honor a latched `request_restart` for one entry.
/// Runs on the plugin main thread (the clap-gui owner / inline-test thread —
/// the thread `activate`/`deactivate` belong to). Handshake with the RT
/// thread (`ClapStageEntry::process_block`):
///  1. close the gate (`rt_gate`): from now the RT thread never calls into
///     the plugin — it answers dry passthrough, and itself performs
///     `stop_processing` on the audio thread (spec: [audio-thread]) the first
///     block it sees the gate;
///  2. wait (bounded) until the RT thread is out of plugin code
///     (`in_process == false`); if the RT thread never gets out (a stuck
///     plugin) the gate re-opens and the request stays latched — never
///     deactivate under a running `process`;
///  3. if the RT loop is idle (no block arrived to ack) stop_processing here
///     — exactly once (`processing.swap`);
///  4. `deactivate`, re-scan audio-ports, compare to the open-time signature
///     (changed => the entry is PARKED dead: the presented buffers would
///     lie), `activate` with the open-time sample rate / block sizes;
///  5. re-open the gate; the RT thread re-runs `start_processing` on its
///     next block.
///
/// The registry lock is NOT held here (pump_services clones the slot list).
fn service_restart(slot: &HostSlot, plugin: *const ffi::ClapPlugin) {
    use std::time::{Duration, Instant};
    if slot.dead.load(Ordering::SeqCst) || !slot.active.load(Ordering::SeqCst) {
        return; // parked, or not activated yet (the latch survives until open completes)
    }
    if !slot.restart_pending.swap(false, Ordering::SeqCst) {
        return;
    }
    slot.rt_gate.store(true, Ordering::SeqCst);
    // Phase A: wait (bounded) until the RT thread is out of plugin code.
    // Dekker pair with `process_block`: after this returns true, any later
    // RT entry sees the gate and never calls `process`.
    let rt_out = |budget: Duration| {
        let by = Instant::now() + budget;
        while slot.in_process.load(Ordering::SeqCst) {
            if Instant::now() >= by {
                return false;
            }
            std::thread::sleep(Duration::from_micros(200));
        }
        true
    };
    if !rt_out(Duration::from_secs(2)) {
        // RT thread wedged inside the plugin: do NOT deactivate under it.
        slot.rt_gate.store(false, Ordering::SeqCst);
        slot.restart_pending.store(true, Ordering::SeqCst);
        return;
    }
    // Phase B: whoever swaps `processing` true->false owns the single
    // stop_processing call (the RT gate branch races us for it when a block
    // arrives; `swap` makes it exactly-once).
    if slot.processing.swap(false, Ordering::SeqCst) {
        let _ = crate::ffiguard::guarded(|| unsafe { ((*plugin).stop_processing)(plugin) });
    }
    // Phase C: a concurrent RT stop (it holds `in_process` while calling the
    // plugin) must be finished before `deactivate`.
    if !rt_out(Duration::from_secs(2)) {
        slot.rt_gate.store(false, Ordering::SeqCst);
        slot.restart_pending.store(true, Ordering::SeqCst);
        return;
    }
    let sr = f64::from_bits(slot.sr_bits.load(Ordering::SeqCst));
    let want_sig = slot.ports_sig.load(Ordering::SeqCst);
    let res = crate::ffiguard::guarded(|| unsafe {
        ((*plugin).deactivate)(plugin);
        slot.active.store(false, Ordering::SeqCst);
        let ports_ext = ((*plugin).get_extension)(plugin, ffi::CLAP_EXT_AUDIO_PORTS_C.as_ptr())
            as *const ffi::ClapPluginAudioPorts;
        if audio_ports_signature(plugin, ports_ext) != want_sig {
            return Err("audio-ports configuration changed across the restart");
        }
        if !((*plugin).activate)(plugin, sr, 1, VST_BLOCK as u32) {
            return Err("activate() refused after the restart");
        }
        slot.active.store(true, Ordering::SeqCst);
        Ok(())
    });
    match res {
        Ok(Ok(())) => {}
        Ok(Err(why)) => {
            // Park: the entry bypasses (silent) from the next block; gate
            // stays closed so the RT thread never touches the plugin again.
            slot.dead.store(true, Ordering::SeqCst);
            eprintln!("[slooper] CLAP request_restart: {why} - plugin bypassed; remove and re-add it to restore sound");
            return;
        }
        Err(e) => {
            slot.dead.store(true, Ordering::SeqCst);
            eprintln!("[slooper] CLAP plugin threw during request_restart: {e} - bypassed");
            return;
        }
    }
    slot.rt_gate.store(false, Ordering::SeqCst);
}

/// v287: dispatch every entry's due timers, ready fds and pending
/// `request_callback` ON THE CALLING (clap-gui owner / inline-test)
/// thread — the plugin's main thread. Cheap no-op when nothing is
/// registered. Plugin calls run under the ffiguard firewall; the
/// registry lock is NEVER held across a plugin call (on_timer routinely
/// re-registers timers).
pub(crate) fn pump_services() {
    let slots: Vec<std::sync::Arc<HostSlot>> = match SERVICE_SLOTS.lock() {
        Ok(g) => g.clone(),
        Err(e) => e.into_inner().clone(),
    };
    for slot in slots {
        let plugin = slot.plugin.load(Ordering::SeqCst) as *const ffi::ClapPlugin;
        if plugin.is_null() {
            continue;
        }
        let now = std::time::Instant::now();
        let (due, fds, cb): (Vec<u32>, Vec<(i32, u32)>, bool) = {
            let mut svc = slot.svc.lock().unwrap_or_else(|e| e.into_inner());
            let mut due = Vec::new();
            for t in svc.timers.iter_mut() {
                if t.2 <= now {
                    due.push(t.0);
                    // Re-arm from now (no catch-up burst after a stall).
                    t.2 = now + t.1;
                }
            }
            (due, svc.fds.clone(), slot.cb_pending.swap(false, Ordering::SeqCst))
        };
        if cb {
            let _ = crate::ffiguard::guarded(|| unsafe { ((*plugin).on_main_thread)(plugin) });
        }
        // v1026: a latched request_restart runs HERE (plugin main thread),
        // never from the callback or the RT thread. Plugin calls inside run
        // under the ffiguard firewall; the registry lock is not held.
        if slot.restart_pending.load(Ordering::SeqCst) {
            service_restart(&slot, plugin);
        }
        if !due.is_empty() {
            let ext = unsafe {
                ((*plugin).get_extension)(plugin, ffi::CLAP_EXT_TIMER_SUPPORT_C.as_ptr())
            } as *const ffi::ClapPluginTimerSupport;
            if !ext.is_null() {
                for id in due {
                    let _ = crate::ffiguard::guarded(|| unsafe { ((*ext).on_timer)(plugin, id) });
                }
            }
        }
        #[cfg(unix)]
        if !fds.is_empty() {
            let mut pfds: Vec<libc::pollfd> = fds
                .iter()
                .map(|&(fd, fl)| libc::pollfd {
                    fd,
                    events: (if fl & 1 != 0 { libc::POLLIN } else { 0 })
                        | (if fl & 2 != 0 { libc::POLLOUT } else { 0 }),
                    revents: 0,
                })
                .collect();
            let n = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, 0) };
            if n > 0 {
                let ext = unsafe {
                    ((*plugin).get_extension)(plugin, ffi::CLAP_EXT_POSIX_FD_SUPPORT_C.as_ptr())
                } as *const ffi::ClapPluginPosixFd;
                if !ext.is_null() {
                    for p in &pfds {
                        let mut fl = 0u32;
                        if p.revents & libc::POLLIN != 0 {
                            fl |= 1;
                        }
                        if p.revents & libc::POLLOUT != 0 {
                            fl |= 2;
                        }
                        if p.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                            fl |= 4;
                        }
                        if fl != 0 {
                            let fd = p.fd;
                            let _ =
                                crate::ffiguard::guarded(|| unsafe { ((*ext).on_fd)(plugin, fd, fl) });
                        }
                    }
                }
            }
        }
        #[cfg(not(unix))]
        let _ = fds;
    }
}

/// v155: log-severity gate for plugin output, in clap 1.2.2 order
/// (vendor/clap-headers/include/clap/ext/log.h): DEBUG=0, INFO=1,
/// WARNING=2, ERROR=3, FATAL=4, HOST_MISBEHAVING=5, PLUGIN_MISBEHAVING=6.
/// Warning-and-above — and out-of-range values, so an unknown severity
/// fails loud instead of vanishing — always print; DEBUG/INFO print only
/// when the host enables SLOOPER_CLAP_LOG. Pure so pins can table-test
/// it; host_log_cb supplies env_flag from a live `var_os` read.
fn clap_log_shown(severity: u32, env_flag: bool) -> bool {
    severity >= ffi::CLAP_LOG_WARNING || env_flag
}

unsafe extern "C-unwind" fn host_log_cb(_host: *const ffi::ClapHost, severity: u32, msg: *const c_char) {
    host_cb_guard(|| {
        if msg.is_null() {
            return;
        }
        let m = CStr::from_ptr(msg).to_string_lossy();
        // v117 test trap (pin v117_clap_host_log_panic_survives): panic the
        // host callback while plugin frames sit below it on the stack. The
        // host_cb_guard boundary catch must convert this into the default
        // return; remove the boundary catch and the SAME trap unwinds into
        // the plugin's C++ layer and ABORTS the process ("Rust panics must
        // be rethrown") — that is the bug class this pin holds shut.
        #[cfg(test)]
        if std::env::var_os("SLOOPER_TEST_PANIC_HOST_LOG").is_some() {
            V117_TRAP_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            panic!("v117 test trap: panic inside the CLAP host log callback");
        }
        // v155: clap 1.2.2 numbers DEBUG=0 .. PLUGIN_MISBEHAVING=6 — the
        // draft-era reverse order this gate once assumed inverted it
        // (DEBUG always printing, ERROR/FATAL hidden behind the flag).
        // Warning-and-above always print; DEBUG/INFO hide behind an env
        // flag so a chatty plugin cannot spam a release session.
        if clap_log_shown(severity, std::env::var_os("SLOOPER_CLAP_LOG").is_some()) {
            eprintln!("[clap:{severity}] {m}");
        }
    })
}

// ====================================================== lib/entry cache ===
//
// One dlopen per file, ONE init per file, never dlclosed (see module docs).

struct CachedLib {
    // Kept alive forever (leak policy); the entry pointer points into it.
    _lib: std::mem::ManuallyDrop<libloading::Library>,
    entry: *const ffi::ClapEntry,
    inited: bool,
}

unsafe impl Send for CachedLib {}

static LIBS: LazyLock<Mutex<HashMap<PathBuf, CachedLib>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Fetch (and lazily dlopen+init) the CLAP entry of `path`. Caller holds
/// `vst_loader_lock()` — dlopen + entry init touch process-global state.
fn entry_for(path: &Path) -> Result<&'static ffi::ClapEntry, String> {
    let mut libs = LIBS.lock().unwrap_or_else(|e| e.into_inner());
    let key = path.to_path_buf();
    if !libs.contains_key(&key) {
        // SAFETY: dlopen of a plugin file; the Library is never dropped.
        let lib = unsafe { libloading::Library::new(path) }
            .map_err(|e| format!("cannot open '{}' as CLAP: {e}", path.display()))?;
        let entry: libloading::Symbol<*const ffi::ClapEntry> = unsafe { lib.get(b"clap_entry\0") }
            .map_err(|_| {
                format!(
                    "'{}' exports no clap_entry (not a CLAP plugin?)",
                    path.display()
                )
            })?;
        let entry = *entry;
        libs.insert(
            key.clone(),
            CachedLib {
                _lib: std::mem::ManuallyDrop::new(lib),
                entry,
                inited: false,
            },
        );
    }
    let cl = libs.get_mut(&key).unwrap();
    // One init per file (entry.h 1.2: hosts make an "absolute best effort" to
    // call init once and deinit once, in matched pairs). DELIBERATE DEVIATION:
    // we never call deinit — entries and libraries leak on purpose (module doc,
    // never-dlclose policy), and a process-exit teardown of a toolkit plugin can
    // trap (sfizz LeakDetector, `v73_probe_child_exits_are_teardown_immune`).
    // No repro was run that calls deinit at exit; the spec text is the evidence.
    if !cl.inited {
        let cpath = CString::new(path.as_os_str().as_encoded_bytes())
            .map_err(|_| "plugin path contains a NUL".to_string())?;
        // SAFETY: first and only call; spec requires plugins to tolerate
        // repeats anyway.
        let ok = unsafe { ((*cl.entry).init)(cpath.as_ptr()) };
        if !ok {
            return Err(format!("CLAP init() refused '{}'", path.display()));
        }
        cl.inited = true;
    }
    let e = unsafe { &*cl.entry };
    if e.clap_version.major != 1 {
        return Err(format!(
            "CLAP ABI v{}.{} unsupported (this host implements v1)",
            e.clap_version.major, e.clap_version.minor
        ));
    }
    Ok(e)
}

/// The plugin factory of a file (empty if it offers none).
unsafe fn factory_of(entry: &'static ffi::ClapEntry) -> Option<&'static ffi::ClapPluginFactory> {
    let p = (entry.get_factory)(ffi::CLAP_PLUGIN_FACTORY_ID_C.as_ptr());
    (!p.is_null()).then(|| &*(p as *const ffi::ClapPluginFactory))
}

unsafe fn cstr_to_string(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    CStr::from_ptr(p).to_string_lossy().into_owned()
}

unsafe fn features_of(d: &ffi::ClapPluginDescriptor) -> Vec<String> {
    let mut out = Vec::new();
    if d.features.is_null() {
        return out;
    }
    let mut i = 0usize;
    loop {
        let f = *d.features.add(i);
        if f.is_null() {
            break;
        }
        out.push(cstr_to_string(f));
        i += 1;
    }
    out
}

/// True when the descriptor's feature list marks a note-consuming plugin —
/// the CLAP replacement for VST3's "Instrument" category (plugin-features.h).
fn features_say_instrument(feats: &[String]) -> bool {
    const INSTRUMENT_FEATURES: [&str; 6] = [
        "instrument",
        "note-effect",
        "synthesizer",
        "sampler",
        "drum",
        "drum-machine",
    ];
    feats
        .iter()
        .any(|f| INSTRUMENT_FEATURES.contains(&f.as_str()))
}

// ================================================================= scan ===

/// Probe one `.clap` file; one [`ScanProbe`] per plugin inside it. NEVER
/// instantiates: descriptors answer metadata without a plugin object
/// (the v17 "never touch a live library twice" rule at its safest).
#[derive(Debug)]
pub struct ScanProbe {
    pub plugin_id: String,
    pub name: String,
    pub vendor: String,
    pub instrument: bool,
}

pub fn probe(path: &Path) -> Result<Vec<ScanProbe>, String> {
    let _loader = vst_loader_lock();
    probe_unlocked(path)
}

/// `probe` WITHOUT the loader lock — v37: this is the body the forked
/// scan child runs (it inherits the lock as held-by-nobody and MUST NOT
/// re-take it; the parent holds it across the fork).
/// v116: guarded — a C++ throw from the factory calls must reach the scan
/// as a probe ERROR (file listed as unloadable), never as std::terminate.
pub(crate) fn probe_unlocked(path: &Path) -> Result<Vec<ScanProbe>, String> {
    match crate::ffiguard::guarded(|| probe_inner(path)) {
        Ok(r) => r,
        Err(e) => Err(format!("CLAP plugin threw during probe (bridge lost?): {e}")),
    }
}

fn probe_inner(path: &Path) -> Result<Vec<ScanProbe>, String> {
    let entry = entry_for(path)?;
    let factory =
        unsafe { factory_of(entry) }.ok_or_else(|| "no clap.plugin-factory".to_string())?;
    let count = unsafe { (factory.get_plugin_count)(factory) };
    let mut out = Vec::new();
    for i in 0..count.min(64) {
        let dptr = unsafe { (factory.get_plugin_descriptor)(factory, i) };
        if dptr.is_null() {
            continue;
        }
        let d = unsafe { &*dptr };
        let feats = unsafe { features_of(d) };
        out.push(ScanProbe {
            plugin_id: unsafe { cstr_to_string(d.id) },
            name: unsafe { cstr_to_string(d.name) },
            vendor: unsafe { cstr_to_string(d.vendor) },
            instrument: features_say_instrument(&feats),
        });
    }
    if out.is_empty() {
        return Err("CLAP factory lists no plugins".into());
    }
    Ok(out)
}

/// True for files the CLAP backend should probe.
pub fn is_clap_file(name: &str) -> bool {
    name.ends_with(".clap")
}

// ======================================================== RT event lists ==
//
// The host-side input list stores fixed 64-byte slots; the Vec is reserved
// to capacity at open and NEVER grows, so slot addresses stay stable while
// the plugin walks them through size()/get().

/// Data behind `ClapInputEvents::ctx`: stable pointers into the pool.
#[repr(C)]
struct InBuf {
    ptrs: Vec<*const ffi::ClapEventHeader>,
}

unsafe extern "C-unwind" fn cb_in_size(list: *const ffi::ClapInputEvents) -> u32 {
    host_cb_guard(|| {
        let b = unsafe { &*((*list).ctx as *const InBuf) };
        b.ptrs.len() as u32
    })
}

unsafe extern "C-unwind" fn cb_in_get(
    list: *const ffi::ClapInputEvents,
    index: u32,
) -> *const ffi::ClapEventHeader {
    host_cb_guard(|| {
        let b = unsafe { &*((*list).ctx as *const InBuf) };
        match b.ptrs.get(index as usize) {
            Some(p) => *p,
            None => std::ptr::null(),
        }
    })
}

/// Plugin -> host event list. Output events (param echo, NOTE_END) are
/// consumed by nothing in the host, so this stores nothing: it only keeps
/// the historic accept/refuse answer (a zero-size header or one larger than
/// an event slot is refused; everything else is accepted and dropped).
unsafe extern "C-unwind" fn cb_out_try_push(
    _list: *const ffi::ClapOutputEvents,
    event: *const ffi::ClapEventHeader,
) -> bool {
    host_cb_guard(|| {
        let n = unsafe { (*event).size as usize };
        n != 0 && n <= ffi::EVENT_SLOT
    })
}

// ============================================================ RT state ====

struct RtState {
    /// Mono input ring + dry-pass echo + output ring (same pipeline as the
    /// VST2 stage entry: whole-block FIFO moves, echo carries dry until the
    /// plugin produces).
    in_ring: FxRing,
    out_ring: FxRing,
    echo: FxRing,
    stage_l: Vec<f32>,
    stage_r: Vec<f32>,
    stage_ol: Vec<f32>,
    stage_or: Vec<f32>,
    /// Stable channel-pointer arrays for the audio buffers.
    in_chans: Vec<*mut f32>,
    out_chans: Vec<*mut f32>,
    in_buf: ffi::ClapAudioBuffer,
    /// v261 (docs/SIDECHAIN.md § HOST SC BUS): the side-chain feed port
    /// (input port 1 when the plugin declares EXACTLY two input ports and
    /// port 0 is main; sc_channels = 0 for every other topology). sc_data is the staged mono key per internal
    /// block; every SC channel aliases it (inputs are host-owned and
    /// plugin-read-only, so duplication is safe and allocation-free).
    sc_buf: ffi::ClapAudioBuffer,
    sc_data: Vec<f32>,
    sc_chans: Vec<*mut f32>,
    sc_channels: usize,
    /// v1021 (card t_ce8d56d8): the per-block input-port array the process
    /// call presents — length == the plugin's DECLARED input-port count
    /// (process.h: audio_inputs_count must equal audio-ports->count(true);
    /// pre-v1021 the host passed the FED count 1-2 and a 3+-port plugin
    /// indexing audio_inputs[k] for k >= count read past the host's array =
    /// UB). Sized ONCE at open, never reallocated: entry 0 = the main feed,
    /// entry 1 = the SC feed when the canonical v261 topology was detected,
    /// every other declared port is silence at its DECLARED channel count
    /// (v1570). RT-allocation-free: process_block only rewrites entries 0/1
    /// in place.
    in_ports_arr: Vec<ffi::ClapAudioBuffer>,
    /// v1570 (card t_122b9557): the one zero block every unfed input channel
    /// points at, and the pointer table (as wide as the widest declared
    /// port) every unfed port shares. The host never sums inputs, so one
    /// block serves any topology. Re-zeroed before each process call: a
    /// plugin that scribbles on its inputs must not hear itself next block.
    silence: Vec<f32>,
    silent_chans: Vec<*mut f32>,

    out_buf: ffi::ClapAudioBuffer,
    /// v1023 (card t_18c8b380): the per-block output-port array the process
    /// call presents — length == the plugin's DECLARED output-port count
    /// (process.h: "Audio buffers, they must have the same count as
    /// specified by clap_plugin_audio_ports->count()"; pre-v1023 the host
    /// passed count 1 + this one `out_buf` and a 2+-port plugin indexing
    /// audio_outputs[k] for k >= 1 read/wrote past the single entry = UB).
    /// Entry 0 = the main output (a copy of `out_buf`, wired once at open —
    /// nothing rewrites it); entries 1.. = the declared extra ports, each a
    /// pre-sized zero-filled silent buffer (the plugin WRITES outputs, so
    /// they are real memory, not null-data descriptors). EMPTY = the
    /// no-audio-ports-extension / zero-declared-outputs compat path (the
    /// historic single `out_buf`, count 1). Sized ONCE at open; the RT
    /// thread never grows, rewrites, or allocates it.
    out_ports_arr: Vec<ffi::ClapAudioBuffer>,
    /// v1023: sample memory for the silent extra-output buffers — one
    /// `chans × VST_BLOCK` zero block per extra port, owned here for the
    /// entry's lifetime. `out_ports_arr[k].data32` points into
    /// `extra_out_chans[k-1]`, whose heap the per-channel pointers index
    /// (all wired post-Arc, like in_chans/out_chans — the RtState never
    /// moves afterwards).
    extra_out_data: Vec<Vec<f32>>,
    extra_out_chans: Vec<Vec<*mut f32>>,
    /// Event pool: reserved to capacity at open, never reallocated.
    ev_pool: Vec<EvSlot>,
    /// Events staged for the current block (index into `ev_pool`).
    ev_count: usize,
    inbuf_data: InBuf,
    in_list: ffi::ClapInputEvents,
    out_list: ffi::ClapOutputEvents,
    /// Pending MIDI (raw 3-byte messages + absolute fed-sample position).
    /// v242 (card t_48ccb303): the SHARED `vsthost::QueuedMidi` (the local
    /// Clone-only `QueuedMsg` twin — whose partition paid a `.clone()` per
    /// kept message on the RT path — is gone).
    pending: Vec<QueuedMidi>,
    deliver: Vec<QueuedMidi>,
    abs_fed: i64,
    abs_processed: i64,
    /// v520: engine transport pushed for the current call (None until the
    /// engine first pushes one — `clap_process.transport` stays NULL, as
    /// before) and the stable event storage the plugin reads it from.
    tp: Option<crate::vsthost::HostTransport>,
    /// v520: length of the call in flight (`abs_fed - call_n` = the call's
    /// first input sample on the absolute clock).
    call_n: i64,
    transport_ev: ffi::ClapEventTransport,
    /// Param mirror: last delivered normalized values + param generation.
    last_vals: Vec<f32>,
    last_pg: u64,
    /// (v1026: the started/stopped flag moved to `HostSlot::processing` — a
    /// `request_restart` must stop + re-start processing across a
    /// deactivate/activate. `start_processing` is still deferred to the first
    /// process() call: that is the real audio thread; activation happens on
    /// the clap-gui owner thread.)
    /// Consecutive process() errors; a plugin that keeps failing is parked
    /// in passthrough rather than called forever.
    err_streak: u32,
    /// v116: parked (dead) — set on the audio thread by the RT guard or
    /// the error streak; AtomicBool + Relaxed so `StageEntry::is_dead`
    /// (UI/engine bypass display) reads it across threads, matching the
    /// `RtStageEntry::dead` contract.
    dead: AtomicBool,
    note_id: i32,
    /// v400: tuning (semitones) carried by the kind-8 (0xF5) message staged
    /// IMMEDIATELY before a note-on (0xF5 has no channel nibble, and the
    /// pair is adjacent at one position in the stable-sorted queue, so one
    /// scalar is exact); consumed by that note-on in `fill_events`, which
    /// emits the CLAP tuning expression bound to the note's own id.
    /// NaN = nothing stashed.
    tune_stash: f64,
    /// v103 (card t_62c5a14e): the bend-currency law state — the SINGLE
    /// home `vsthost::BendMirror` (v242, card t_48ccb303; was a three-field
    /// copy of the VST twin). Same law: apply rescales roll-space 0xE0 and
    /// re-wires drawn-curve bends; RPN0 rides the raw-MIDI arm of
    /// fill_events as plain CC events.
    bend: BendMirror,
    release: MidiRelease,
}

const RING_CAP: usize = 64 * 1024;
// Keep the normal event budget, plus room for every possible note-off
// and controller rest when a reset joins a dense block.
const EV_POOL_CAP: usize = 2 * 1024 + MIDI_RESET_CAP;

/// v1570: input layouts past these bounds are refused at open instead of
/// being presented wrongly. 64 ports is also what `audio_ports_signature`
/// covers; 256 channels is far past any real bus (7th-order ambisonics = 64).
const MAX_IN_PORTS: u32 = 64;
const MAX_IN_CHANNELS: u32 = 256;

/// v1570: the declared channel count of every input port, read once at open.
/// `None` = the plugin declared the port but could not describe it.
///
/// # Safety
/// `ports_ext` must be the live audio-ports extension of `plugin`, called on
/// the plugin main thread.
unsafe fn declared_input_channels(
    plugin: *const ffi::ClapPlugin,
    ports_ext: *const ffi::ClapPluginAudioPorts,
) -> Result<Vec<Option<u32>>, String> {
    let n = unsafe { ((*ports_ext).count)(plugin, true) };
    if n > MAX_IN_PORTS {
        return Err(format!(
            "CLAP plugin declares {n} audio input ports (at most {MAX_IN_PORTS} supported)"
        ));
    }
    let mut out = Vec::with_capacity(n as usize);
    for k in 0..n {
        let mut info: ffi::ClapAudioPortInfo = unsafe { std::mem::zeroed() };
        if !unsafe { ((*ports_ext).get)(plugin, k, true, &mut info) } {
            out.push(None);
            continue;
        }
        if info.channel_count > MAX_IN_CHANNELS {
            return Err(format!(
                "CLAP audio input port {k} declares {} channels (at most {MAX_IN_CHANNELS} supported)",
                info.channel_count
            ));
        }
        out.push(Some(info.channel_count));
    }
    Ok(out)
}

// =========================================================== the entry ====

/// One live CLAP plugin shared between the UI (params, state) and the audio
/// thread (process). Mirrors `vsthost::RtStageEntry`; see its docs.
pub struct ClapStageEntry {
    state: std::cell::UnsafeCell<RtState>,
    params: std::sync::Arc<VstParams>,
    descs: Vec<VstParamDesc>,
    /// (min, max) PLAIN range per parameter, for cell-normalized <-> plain
    /// conversion at the RT boundary.
    ranges: Vec<(f64, f64)>,
    /// Parameter ids in descriptor order (events address params by id).
    ids: Vec<u32>,
    name: String,
    spec: (PathBuf, VstKind),
    plugin_id: Option<String>,
    /// Raw plugin instance: audio thread uses it in process(); the control
    /// plane (state save/load) uses it under `vst_loader_lock()`. NEVER
    /// destroyed (leak policy).
    plugin: *const ffi::ClapPlugin,
    state_ext: *const ffi::ClapPluginState,
    /// v79: plugin side of `clap.preset-load/2` (null = unsupported —
    /// `supports_preset_load` answers false). Queried once at open.
    preset_load: *const ffi::ClapPluginPresetLoad,
    /// v79: entry-level preset-discovery factory (null = plugin ships
    /// none; the UI then offers only the file entry point).
    discovery_factory: *const ffi::ClapPresetDiscoveryFactory,
    /// v79: `preset_locations()` result, computed once per entry under
    /// `vst_loader_lock` (never plugin code per call afterwards).
    preset_cache: std::sync::Mutex<Option<Vec<PresetLocation>>>,
    /// 0 = plugin declares no audio input ports (an instrument).
    in_ports: u32,
    /// v710: `clap.latency.get` read once after activate (samples).
    latency: u32,
    /// v435: a non-main input port was found and is fed (RtState::sc_channels > 0).
    sc_bus: bool,
    /// v400: the plugin advertises the CLAP note dialect (see open).
    note_tuning: bool,
    midi_drops: std::sync::Arc<AtomicU64>,
    /// v67: plugin-side preset-load reports (CLAP `clap.preset-load`).
    /// v259: HostSlot also carries the `clap.gui` request sink.
    host_slot: std::sync::Arc<HostSlot>,
    /// v103: per-track pitch-bend range (see vsthost::StageEntry).
    bend_range: std::sync::Arc<AtomicU8>,
    /// v297 (card t_3ae5cef9): the plugin's OWN bend-range control,
    /// calibrated at open (None = none / not confidently identified). When
    /// present `set_bend_range` drives it to the track range so an
    /// RPN0-ignoring plugin still scales its wheel correctly. Control-plane
    /// only; the RT thread never reads it.
    bend_cell: Option<crate::vsthost::BendRangeCell>,
    /// v259 (amends v34): plugin side of `clap.gui` (null = the plugin
    /// ships no window at all). Captured once at open; `open_clap_editor`
    /// is the only consumer, always on the clap-gui owner thread.
    gui: *const ffi::ClapPluginGui,
    /// v259: cached `is_api_supported(CLAP_WINDOW_API_NATIVE, embedded)`
    /// probed ONCE at open (plugin code — has_editor() runs on the UI
    /// thread every frame and must stay lock-free and plugin-silent).
    gui_api_ok: AtomicBool,
    /// Read-back path to the params extension (fixture probe params and,
    /// since v259, the editor's housekeeping param pull — `params.get_value`
    /// is [main-thread] per ext/params.h: only the clap-gui owner thread and
    /// solo test drivers ever call it; the RT path never does).
    params_ext: *const ffi::ClapPluginParams,
}

unsafe impl Send for ClapStageEntry {}
unsafe impl Sync for ClapStageEntry {}

impl ClapStageEntry {
    /// Test-only (v103, card t_62c5a14e): read a PLAIN parameter value
    /// straight from the plugin (the fixture's probe params 4/5 record
    /// received pitch bend / RPN-0 data). Same caller-owns-the-plugin
    /// contract as a `process` driver — fixture pins are solo.
    #[cfg(test)]
    pub(crate) fn plug_value(&self, id: u32) -> Option<f64> {
        if self.params_ext.is_null() {
            return None;
        }
        let mut out = 0.0f64;
        let ok =
            unsafe { ((*self.params_ext).get_value)(self.plugin, id, &mut out) };
        if ok {
            Some(out)
        } else {
            None
        }
    }
}

impl std::fmt::Debug for ClapStageEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClapStageEntry")
            .field("name", &self.name)
            .field("spec", &self.spec)
            .field("plugin_id", &self.plugin_id)
            .finish()
    }
}

impl ClapStageEntry {
    /// Normalized cell value -> the plugin's PLAIN range (converted at the
    /// event boundary; CLAP params speak plain, slooper cells speak 0..1).
    fn norm_to_plain(&self, index: usize, norm: f32) -> f64 {
        let (mn, mx) = self.ranges[index];
        mn + (mx - mn) * norm as f64
    }

    /// UI side: record a normalized value. The audio thread converts and
    /// delivers it as a PARAM_VALUE event in its next block (never call
    /// params.flush() concurrently with process() — the spec forbids it).
    fn set_param_cell(&self, index: usize, value: f32) {
        self.params.set(index, value);
    }

    fn queue_msg(&self, s: &mut RtState, m: [u8; 3], pos: i64) {
        // v103: same currency seam as vsthost::RtStageEntry::queue — as of
        // v242 (card t_48ccb303) literally ONE home: both delegate to
        // BendMirror::apply. This twin's push closure keeps the historic
        // CLAP overflow behavior: count and KEEP COUNTING (never stop the
        // burst, unlike the VST twin's counted-then-stop).
        let RtState {
            bend, pending, ..
        } = s;
        bend.apply(m, |q| {
            if pending.len() >= MIDI_QUEUE_CAP {
                self.midi_drops.fetch_add(1, Ordering::Relaxed);
            } else {
                pending.push(QueuedMidi::new(q, pos));
            }
            true
        });
    }

    /// Convert due queued messages + dirty params into this block's event
    /// pool. Param events land at time 0; note/midi events at their exact
    /// in-block offset (v33 sample-exact discipline).
    fn fill_events(&self, s: &mut RtState, start: i64) {
        s.inbuf_data.ptrs.clear();
        s.ev_count = 0;

        // 1. Parameter mirror: emit anything that moved since last block.
        let gen = self.params.generation();
        if gen != s.last_pg {
            s.last_pg = gen;
            for i in 0..self.descs.len() {
                if !self.descs[i].writable {
                    continue;
                }
                let v = self.params.get(i);
                if (v - s.last_vals[i]).abs() <= f32::EPSILON {
                    continue;
                }
                s.last_vals[i] = v;
                let plain = self.norm_to_plain(i, v);
                let id = self.ids[i];
                self.push_param_value(s, id, plain);
            }
        }

        // 2. Due MIDI: v242 (card t_48ccb303): the one-pass partition and
        //    the stable position sort live in the SINGLE home
        //    `vsthost::partition_due`, shared with deliver_midi (was a
        //    hand-copied twin whose keep-compaction paid a `.clone()` per
        //    kept message).
        let end = start + VST_BLOCK as i64;
        partition_due(&mut s.pending, &mut s.deliver, end);
        s.release.prepend(&mut s.deliver, start, false);
        if s.deliver.is_empty() {
            return;
        }
        // v141 (card t_342d8563): stage from the PERSISTENT field. The old
        // code did `let deliver = std::mem::take(&mut s.deliver)` to release
        // the `&mut s` borrow before the push_* calls — but the take left the
        // field default-empty, so EVERY eventful block malloc'd a fresh Vec
        // in the partition loop above and freed it again when the local
        // dropped: RT heap churn exactly the class the module's "allocates
        // nothing" rule forbids. No snapshot is needed for the plugin
        // log-reentry aliasing that comment feared: push_* only write the
        // event pool, they never call plugin code — the plugin runs later,
        // in process_block, once this fn's borrow of `s` is dead. Iterate by
        // index and copy each (m, pos) pair out so no borrow of `s.deliver`
        // is live across a push (mirrors vsthost::deliver_midi, which has
        // always reused its field). `s.deliver` then keeps its capacity
        // across blocks: clear+push reallocates only while still growing.
        for k in 0..s.deliver.len() {
            let (m, pos) = (s.deliver[k].m, s.deliver[k].pos);
            let t = (pos - start).clamp(0, VST_BLOCK as i64 - 1) as u32;
            let before = s.ev_count;
            let status = m[0] & 0xF0;
            let ch = (m[0] & 0x0F) as i16;
            match status {
                0x90 if m[2] > 0 => {
                    self.push_note(
                        s,
                        t,
                        ffi::CLAP_EVENT_NOTE_ON,
                        ch,
                        m[1],
                        m[2] as f64 / 127.0,
                    );
                    // v400: the kind-8 carrier staged right before this
                    // note-on becomes its TUNING expression (same sample,
                    // after the NOTE_ON so the plugin can resolve the id).
                    let st = s.tune_stash;
                    if !st.is_nan() {
                        s.tune_stash = f64::NAN;
                        self.push_note_tuning(s, t, ch, m[1], st);
                    }
                }
                // v400: per-note tuning carrier (0xF5, see midi3_raw kind 8).
                0xF0 if m[0] == 0xF5 => {
                    s.tune_stash = crate::audio::tune_st(m[1], m[2]);
                }
                // 0x90 with velocity 0 is note off by the classic convention.
                0x80 | 0x90 => self.push_note(s, t, ffi::CLAP_EVENT_NOTE_OFF, ch, m[1], 0.0),
                // CC / program / pressure / pitch bend / poly AT travel as
                // raw bytes: spec says plugins should take both forms, and
                // every CLAP plugin on this host does. v103: pitch bend
                // (0xE0) was MISSING here — bends were silently dropped for
                // CLAP entirely. v104 (card t_0ab25d9a): poly aftertouch
                // (0xA0) was the same hole one status nibble over — the MPE
                // voice message vanished for CLAP while VST2/VST3 carried
                // it (VST2 raw batch; VST3 0xA0 => PolyAftertouch since
                // v42/MPE). Engine-side split CLOSED by v106 (card
                // t_a4df161f): scripted synths DO receive per-note
                // aftertouch once their script declares a SynthInfoV3
                // table (`slooper_synth_info_v3`) — all five engine
                // kind-4 dispatch arms route inst.poly_at (audio/mod.rs);
                // v1/v2 scripts keep the designed no-op (synth.rs
                // Instance::poly_at). Do not re-claim the old gap here —
                // guarded by the v143_poly_at_comment_block pins.
                0xA0 | 0xB0 | 0xC0 | 0xD0 | 0xE0 => self.push_midi(s, t, m),
                _ => {}
            }
            if s.ev_count != before {
                s.release.observe(m);
            }
        }
    }

    fn ev_place(s: &mut RtState, len: usize) -> Option<&mut EvSlot> {
        debug_assert!(len <= ffi::EVENT_SLOT);
        if s.ev_count >= EV_POOL_CAP || s.ev_count >= s.ev_pool.len() {
            return None;
        }
        let i = s.ev_count;
        s.ev_count += 1;
        Some(&mut s.ev_pool[i])
    }

    fn push_note(&self, s: &mut RtState, time: u32, type_: u16, channel: i16, key: u8, vel: f64) {
        // Bump the id BEFORE taking the slot borrow (ev_place holds &mut s).
        if type_ == ffi::CLAP_EVENT_NOTE_ON {
            s.note_id = s.note_id.wrapping_add(1);
        }
        let id = if type_ == ffi::CLAP_EVENT_NOTE_ON {
            s.note_id
        } else {
            -1
        };
        let slot = match Self::ev_place(s, std::mem::size_of::<ffi::ClapEventNote>()) {
            Some(x) => x,
            None => {
                self.midi_drops.fetch_add(1, Ordering::Relaxed);
                return;
            }
        };
        let ev = ffi::ClapEventNote {
            header: ffi::ClapEventHeader {
                size: std::mem::size_of::<ffi::ClapEventNote>() as u32,
                time,
                space_id: 0,
                type_,
                flags: 0,
            },
            note_id: id,
            // YANES (org.yanes.native) silently drops note events whose
            // port_index is -1 (spec-wildcard); we host exactly one note
            // port, and the raw-MIDI path uses port 0 too — send 0.
            port_index: 0,
            channel,
            key: key as i16,
            velocity: vel,
        };
        unsafe {
            std::ptr::write(slot.0.as_mut_ptr() as *mut ffi::ClapEventNote, ev);
            let p = slot.0.as_ptr() as *const ffi::ClapEventHeader;
            s.inbuf_data.ptrs.push(p);
        }
    }

    /// v400 (card t_fa75827a): `CLAP_EVENT_NOTE_EXPRESSION` /
    /// `CLAP_NOTE_EXPRESSION_TUNING` for the note-on JUST pushed (its id is
    /// `s.note_id`): relative tuning in semitones, exact (a double — no
    /// 14-bit wheel, no channel sharing).
    fn push_note_tuning(&self, s: &mut RtState, time: u32, channel: i16, key: u8, st: f64) {
        let id = s.note_id;
        let slot = match Self::ev_place(s, std::mem::size_of::<ffi::ClapEventNoteExpression>()) {
            Some(x) => x,
            None => {
                self.midi_drops.fetch_add(1, Ordering::Relaxed);
                return;
            }
        };
        let ev = ffi::ClapEventNoteExpression {
            header: ffi::ClapEventHeader {
                size: std::mem::size_of::<ffi::ClapEventNoteExpression>() as u32,
                time,
                space_id: 0,
                type_: ffi::CLAP_EVENT_NOTE_EXPRESSION,
                flags: 0,
            },
            expression_id: ffi::CLAP_NOTE_EXPRESSION_TUNING,
            note_id: id,
            port_index: 0,
            channel,
            key: key as i16,
            value: st,
        };
        unsafe {
            std::ptr::write(slot.0.as_mut_ptr() as *mut ffi::ClapEventNoteExpression, ev);
            let p = slot.0.as_ptr() as *const ffi::ClapEventHeader;
            s.inbuf_data.ptrs.push(p);
        }
    }

    fn push_midi(&self, s: &mut RtState, time: u32, m: [u8; 3]) {
        let slot = match Self::ev_place(s, std::mem::size_of::<ffi::ClapEventMidi>()) {
            Some(x) => x,
            None => {
                self.midi_drops.fetch_add(1, Ordering::Relaxed);
                return;
            }
        };
        let ev = ffi::ClapEventMidi {
            header: ffi::ClapEventHeader {
                size: std::mem::size_of::<ffi::ClapEventMidi>() as u32,
                time,
                space_id: 0,
                type_: ffi::CLAP_EVENT_MIDI,
                flags: 0,
            },
            port_index: 0,
            data: m,
        };
        unsafe {
            std::ptr::write(slot.0.as_mut_ptr() as *mut ffi::ClapEventMidi, ev);
            let p = slot.0.as_ptr() as *const ffi::ClapEventHeader;
            s.inbuf_data.ptrs.push(p);
        }
    }

    fn push_param_value(&self, s: &mut RtState, param_id: u32, value: f64) {
        let slot = match Self::ev_place(s, std::mem::size_of::<ffi::ClapEventParamValue>()) {
            Some(x) => x,
            None => return,
        };
        let ev = ffi::ClapEventParamValue {
            header: ffi::ClapEventHeader {
                size: std::mem::size_of::<ffi::ClapEventParamValue>() as u32,
                time: 0,
                space_id: 0,
                type_: ffi::CLAP_EVENT_PARAM_VALUE,
                flags: 0,
            },
            param_id,
            cookie: std::ptr::null_mut(),
            note_id: -1,
            port_index: -1,
            channel: -1,
            key: -1,
            value,
        };
        unsafe {
            std::ptr::write(slot.0.as_mut_ptr() as *mut ffi::ClapEventParamValue, ev);
            let p = slot.0.as_ptr() as *const ffi::ClapEventHeader;
            s.inbuf_data.ptrs.push(p);
        }
    }

    /// Process ONE internal 512-frame block on the audio thread.
    /// v116: the plugin vtable trips here run inside the [`guarded`] block
    /// loop in [`StageEntry::process`] — a C++ throw unwinds to the host
    /// catch, which PARKS the entry before the next call reaches this fn.
    unsafe fn process_block(&self, s: &mut RtState) {
        let slot = &*self.host_slot;
        if s.dead.load(Ordering::Relaxed) || slot.dead.load(Ordering::SeqCst) {
            s.stage_ol.fill(0.0);
            s.stage_or.fill(0.0);
            return;
        }
        // v1026 (card t_3f2da7be): the RT half of the restart handshake
        // (SeqCst Dekker pair with `service_restart`): announce "inside",
        // THEN re-check the park gate. Either this thread sees the gate and
        // stays out of the plugin (dry passthrough for the gap — no
        // dropout, no plugin call), or the control thread sees `in_process`
        // and waits for this block to finish before it deactivates. No
        // lock, no allocation, no syscall here.
        slot.in_process.store(true, Ordering::SeqCst);
        if slot.rt_gate.load(Ordering::SeqCst) {
            // stop_processing is an [audio-thread] call: if the plugin is
            // still processing, THIS thread ends it (the swap makes it
            // exactly-once against the control thread's own attempt).
            if slot.processing.swap(false, Ordering::SeqCst) {
                ((*self.plugin).stop_processing)(self.plugin);
            }
            slot.in_process.store(false, Ordering::SeqCst);
            let n = s.stage_ol.len().min(s.stage_l.len());
            s.stage_ol[..n].copy_from_slice(&s.stage_l[..n]);
            let n = s.stage_or.len().min(s.stage_r.len());
            s.stage_or[..n].copy_from_slice(&s.stage_r[..n]);
            return;
        }
        self.process_block_inner(s);
        slot.in_process.store(false, Ordering::SeqCst);
    }

    /// The body of [`Self::process_block`], run INSIDE the `in_process`
    /// window (the plugin cannot be deactivated underneath it).
    unsafe fn process_block_inner(&self, s: &mut RtState) {
        let slot = &*self.host_slot;
        if !slot.processing.load(Ordering::SeqCst) {
            // First block on the REAL audio thread — or the first after a
            // v1026 restart re-activated the plugin: start processing.
            if !((*self.plugin).start_processing)(self.plugin) {
                s.dead.store(true, Ordering::Relaxed);
                s.stage_ol.fill(0.0);
                return;
            }
            slot.processing.store(true, Ordering::SeqCst);
        }
        self.fill_events(s, s.abs_processed);

        let frames = VST_BLOCK as u32;
        // v261/v1021 (card t_ce8d56d8): the inputs are the index-mapped
        // array in RtState::in_ports_arr — length == the plugin's DECLARED
        // input-port count (process.h requires audio_inputs_count ==
        // audio-ports->count(true); pre-v1021 the count lied — 1-2, the FED
        // ports — and a 3+-port plugin indexing audio_inputs[k] for a
        // declared port k >= count read past the host's array = UB). Entry
        // 0 = the main feed, entry 1 = the side-chain feed when the
        // canonical v261 topology was detected at open, every other
        // declared port is silence at its declared channel count (v1570: a
        // zero-channel entry is not a silent port — DPF plugins skip it and
        // then read the missing channels; the full Cardinal segfaulted).
        // Nothing allocates per block: only entries 0/1 are rewritten, in
        // place, from buffers that live in RtState.
        s.silence.fill(0.0);
        let ib = &s.in_buf;
        if !s.in_ports_arr.is_empty() {
            s.in_ports_arr[0] = ffi::ClapAudioBuffer {
                data32: ib.data32,
                data64: ib.data64,
                channel_count: ib.channel_count,
                latency: ib.latency,
                constant_mask: ib.constant_mask,
            };
            if s.sc_channels > 0 && s.in_ports_arr.len() > 1 {
                s.in_ports_arr[1] = ffi::ClapAudioBuffer {
                    data32: s.sc_buf.data32,
                    data64: std::ptr::null_mut(),
                    channel_count: s.sc_buf.channel_count,
                    latency: 0,
                    constant_mask: 0,
                };
            }
        }
        let ninputs = self.in_ports;
        // v520: this block's host transport (the call's pushed snapshot
        // advanced to the block start — the side-chain alignment law).
        // Unpushed = NULL, the historic "host has no transport" answer.
        let transport: *const std::ffi::c_void = match s.tp {
            Some(base) => {
                let rel = s.abs_processed - (s.abs_fed - s.call_n);
                s.transport_ev = ffi::transport_event(&base.at_rel(rel));
                &s.transport_ev as *const ffi::ClapEventTransport as *const std::ffi::c_void
            }
            None => std::ptr::null(),
        };
        // v1023 (card t_18c8b380): the outputs are the index-mapped array
        // in RtState::out_ports_arr — length == the plugin's DECLARED
        // output-port count (process.h requires audio_outputs_count ==
        // audio-ports->count(false); pre-v1023 the count lied — always 1 —
        // and a 2+-port plugin indexing audio_outputs[k] for a declared
        // port k >= count read/wrote past the host's single entry = UB).
        // Entry 0 is the main output (drained from stage_ol by the caller);
        // the extra entries are pre-sized silent buffers the plugin may
        // write and the host never drains. An EMPTY array = the
        // no-audio-ports-extension compat path: the historic single
        // buffer, count 1.
        let (out_ptr, out_count) = if s.out_ports_arr.is_empty() {
            (&mut s.out_buf as *mut ffi::ClapAudioBuffer, 1u32)
        } else {
            (s.out_ports_arr.as_mut_ptr(), s.out_ports_arr.len() as u32)
        };
        let mut proc = ffi::ClapProcess {
            steady_time: s.abs_processed,
            frames_count: frames,
            transport,
            audio_inputs: if ninputs > 0 { s.in_ports_arr.as_ptr() } else { std::ptr::null() },
            audio_outputs: out_ptr,
            audio_inputs_count: ninputs,
            audio_outputs_count: out_count,
            in_events: &s.in_list,
            out_events: &s.out_list,
        };
        let status = ((*self.plugin).process)(self.plugin, &mut proc);
        if status == ffi::CLAP_PROCESS_ERROR {
            s.err_streak += 1;
            if s.err_streak > 8 {
                // A plugin that fails block after block is broken or was
                // refused: park it in passthrough instead of spinning.
                s.dead.store(true, Ordering::Relaxed);
            }
            s.stage_ol.fill(0.0);
            s.stage_or.fill(0.0);
        } else {
            s.err_streak = 0;
        }
    }
}

// ====================================================== StageEntry impl ===

impl ClapStageEntry {
    /// v79: full discovery-provider handshake — provider create + init,
    /// declared-location crawl, per-file metadata reads. Caller MUST
    /// hold `vst_loader_lock` (via [`StageEntry::preset_locations`]).
    /// File locations are crawled ONE level (files only, sorted, capped)
    /// and filtered by the provider's declared filetypes.
    unsafe fn discover_unlocked(&self) -> Vec<PresetLocation> {
        let f = self.discovery_factory;
        if f.is_null() {
            return Vec::new();
        }
        let mut out: Vec<PresetLocation> = Vec::new();
        let n = std::cmp::min(unsafe { ((*f).count)(f) }, DISCOVERY_MAX_PROVIDERS);
        for i in 0..n {
            let d = unsafe { ((*f).get_descriptor)(f, i) };
            if d.is_null() || unsafe { (*d).id.is_null() } {
                continue;
            }
            let idc = match unsafe { CStr::from_ptr((*d).id).to_str() } {
                Ok(s) => match CString::new(s) {
                    Ok(c) => c,
                    Err(_) => continue,
                },
                Err(_) => continue,
            };
            let ctx = Box::leak(Box::new(IndexCtx::default()));
            let indexer = Box::leak(Box::new(ffi::ClapPresetDiscoveryIndexer {
                clap_version: ffi::ClapVersion {
                    major: 1,
                    minor: 2,
                    revision: 0,
                },
                name: HOST.name.as_ptr(),
                vendor: HOST.vendor.as_ptr(),
                url: HOST.url.as_ptr(),
                version: HOST.version.as_ptr(),
                indexer_data: ctx as *const IndexCtx as *mut c_void,
                declare_filetype: idx_declare_filetype,
                declare_location: idx_declare_location,
                declare_soundpack: idx_declare_soundpack,
                get_extension: idx_get_extension,
            }));
            let prov = unsafe { ((*f).create)(f, indexer, idc.as_ptr()) };
            if prov.is_null() {
                continue;
            }
            if !unsafe { ((*prov).init)(prov) } {
                continue;
            }
            let exts: Vec<String> = ctx.filetypes.lock().map(|v| v.clone()).unwrap_or_default();
            let locs: Vec<(u32, u32, Option<String>)> =
                ctx.locations.lock().map(|v| v.clone()).unwrap_or_default();
            for (kind, flags, loc) in locs {
                if out.len() >= DISCOVERY_MAX_PRESETS {
                    break;
                }
                let factory = flags & ffi::CLAP_PRESET_DISCOVERY_IS_FACTORY_CONTENT != 0;
                match kind {
                    PRESET_KIND_PLUGIN => {
                        discovery_run(prov, kind, None, factory, &mut out);
                    }
                    PRESET_KIND_FILE => {
                        let Some(l) = loc else { continue };
                        let p = PathBuf::from(&l);
                        if p.is_file() {
                            discovery_run(prov, kind, Some(&l), factory, &mut out);
                        } else if let Ok(rd) = std::fs::read_dir(&p) {
                            let mut files: Vec<PathBuf> = rd
                                .filter_map(|e| e.ok())
                                .map(|e| e.path())
                                .filter(|ep| ep.is_file())
                                .collect();
                            files.sort();
                            files.truncate(DISCOVERY_MAX_FILES);
                            for fp in files {
                                if !filetype_match(&exts, &fp) {
                                    continue;
                                }
                                let Some(s) = fp.to_str() else { continue };
                                discovery_run(prov, kind, Some(s), factory, &mut out);
                                if out.len() >= DISCOVERY_MAX_PRESETS {
                                    break;
                                }
                            }
                        }
                    }
                    _ => {} // unknown location kind: nothing safe to crawl
                }
            }
        }
        out
    }
}

impl StageEntry for ClapStageEntry {
    fn has_sc_bus(&self) -> bool {
        self.sc_bus
    }
    /// v116: an RT guard catch PARKS the entry — surface that through the
    /// v42 seam so engine/UI bypass display treats a dead CLAP exactly
    /// like a dead VST (Relaxed mirror, same discipline as RtStageEntry).
    fn is_dead(&self) -> bool {
        let rt_dead = unsafe { (*self.state.get()).dead.load(Ordering::Relaxed) };
        rt_dead || self.host_slot.dead.load(Ordering::Relaxed)
    }
    fn latency_samples(&self) -> u32 {
        self.latency
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn path(&self) -> &Path {
        &self.spec.0
    }
    fn spec(&self) -> &(PathBuf, VstKind) {
        &self.spec
    }
    fn kind(&self) -> VstKind {
        VstKind::Clap
    }
    fn plugin_id(&self) -> Option<&str> {
        self.plugin_id.as_deref()
    }
    fn descs(&self) -> &[VstParamDesc] {
        &self.descs
    }
    fn params(&self) -> &std::sync::Arc<VstParams> {
        &self.params
    }
    fn has_editor(&self) -> bool {
        // v259 (AMENDS the v34 "CLAP has no window of its own" doctrine —
        // see the module doc's amended scope-cuts section): true exactly
        // when the plugin answers `clap.gui` AND supports the native
        // EMBEDDED windowing api. Both facts were probed once at open on
        // the plugin main thread; the UI asks every frame, so this stays
        // a lock-free atomic read that never touches the plugin.
        !self.gui.is_null() && self.gui_api_ok.load(Ordering::Relaxed)
    }

    /// v259 (card t_de9809a4): open the plugin's own editor window ON THE
    /// SOUNDING INSTANCE (VST2 model — unlike the VST3 shadow: the CLAP
    /// spec hosts the gui on the live instance, its [main-thread] gui
    /// calls serializing with the plugin's own model, and the editor pump
    /// pulls `params.get_value` back into the shared cells so gestures in
    /// the plugin's UI move the sound exactly like sliders do). Returns
    /// the same `EditorWindow` handle every format uses: identity title,
    /// verified paint, WM close, shared pump.
    fn open_clap_editor(
        &self,
        _sample_rate: u32,
        title: &str,
    ) -> Result<crate::vstedit::EditorWindow, String> {
        if !self.has_editor() {
            return Err("CLAP plugin ships no embeddable gui window".into());
        }
        let pull_cells: Vec<(u32, f64, f64)> = self
            .descs
            .iter()
            .zip(self.ranges.iter())
            .map(|(d, (mn, mx))| (d.id, *mn, *mx))
            .collect();
        let gui = GuiCtl {
            plugin: self.plugin,
            gui: self.gui,
            params: self.params_ext,
            pull_cells,
        };
        crate::vstedit::open_clap_editor(crate::vstedit::ClapEditorReq {
            path: self.spec.0.to_string_lossy().into_owned(),
            title: if title.is_empty() {
                self.name.clone()
            } else {
                title.to_string()
            },
            gui,
            cells: self.params.clone(),
            host_slot: self.host_slot.clone(),
            ncell: self.descs.len(),
        })
    }
    fn set_param(&self, index: usize, value: f32) {
        self.set_param_cell(index, value);
    }
    fn set_param_rt(&self, index: usize, value: f32) {
        self.set_param_cell(index, value);
    }
    fn midi_drops(&self) -> u64 {
        self.midi_drops.load(Ordering::Relaxed)
    }
    fn per_note_tuning(&self) -> bool {
        self.note_tuning
    }
    fn set_bend_range(&self, st: u8) {
        let st = st.min(24);
        self.bend_range.store(st, Ordering::Relaxed);
        // v297 (card t_3ae5cef9): drive the plugin's OWN bend-range control
        // to the announced range (see the vsthost twin) — rides the normal
        // param mirror, which fill_events pushes at the next block head.
        if let Some(cell) = self.bend_cell {
            self.set_param_cell(cell.index, cell.norm_for(st as f32));
        }
    }
    fn bend_range(&self) -> u8 {
        self.bend_range.load(Ordering::Relaxed)
    }
    fn bend_range_limit(&self) -> Option<u8> {
        self.bend_cell
            .map(|c| c.full_scale_st().round().clamp(0.0, 24.0) as u8)
    }

    fn take_preset_report(&self) -> Option<crate::vsthost::PresetLoadEvent> {
        self.host_slot
            .report
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
    }

    /// v79: true for CLAP entries whose plugin hosts `clap_plugin_preset_load`.
    fn supports_preset_load(&self) -> bool {
        !self.preset_load.is_null()
    }

    /// v79: run the preset-discovery handshake once (provider create +
    /// init, declared-location crawl, per-file metadata), cache forever.
    /// The provider/indexer stay alive for the process lifetime — spec
    /// requires the indexer to outlive the provider and entries are
    /// never destroyed (standing leak policy). Takes `vst_loader_lock`
    /// itself, so callers (UI thread) hold nothing.
    fn preset_locations(&self) -> Vec<PresetLocation> {
        if self.preset_load.is_null() {
            return Vec::new();
        }
        let mut cache = self.preset_cache.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(v) = cache.as_ref() {
            return v.clone();
        }
        let _loader = vst_loader_lock();
        // v116: the discovery handshake (provider count/init/get_metadata)
        // is plugin code — guarded. A caught throw caches the EMPTY list:
        // retrying per UI refresh would only re-throw, and the parameters
        // window just shows no presets (echo on stderr).
        let v = match crate::ffiguard::guarded(|| unsafe { self.discover_unlocked() }) {
            Ok(v) => v,
            Err(e) => {
                eprintln!(
                    "[slooper] CLAP plugin threw during preset discovery (bridge lost?): {e} \u{201c}{}\u{201d} — no presets listed",
                    self.name
                );
                Vec::new()
            }
        };
        *cache = Some(v.clone());
        v
    }

    /// v79: command the LIVE instance — `from_location(kind, location,
    /// load_key)` under `vst_loader_lock` (control thread = the plugin's
    /// spec-defined main thread; same discipline class as the CLAP open
    /// and chunk paths). The report this command provokes is DRAINED
    /// here: our verdict is authoritative, and the PARAMETERS pump must
    /// not echo our own command back as a plugin-side change later.
    fn load_preset_location(
        &self,
        kind: u32,
        location: Option<&str>,
        load_key: Option<&str>,
    ) -> Result<(), String> {
        if self.preset_load.is_null() {
            return Err("plugin does not host clap_plugin_preset_load".into());
        }
        let loc_c = match location {
            Some(s) => Some(
                CString::new(s).map_err(|_| "preset location contains a NUL byte".to_string())?,
            ),
            None => None,
        };
        let key_c = match load_key {
            Some(s) => Some(
                CString::new(s).map_err(|_| "preset load_key contains a NUL byte".to_string())?,
            ),
            None => None,
        };
        let _loader = vst_loader_lock();
        // v116: from_location is plugin code — guarded. A caught throw
        // surfaces as a plain load ERROR (the PARAMETERS window echoes it);
        // the report slot is drained either way so a caught throw can
        // not leave a ghost report for the pump to echo later.
        let trip = crate::ffiguard::guarded(|| unsafe {
            ((*self.preset_load).from_location)(
                self.plugin,
                kind,
                loc_c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
                key_c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
            )
        });
        let report = self
            .host_slot
            .report
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        let ok = match trip {
            Ok(ok) => ok,
            Err(e) => {
                return Err(format!(
                    "CLAP plugin \u{201c}{}\u{201d} threw during preset load (bridge lost?): {e}",
                    self.name
                ))
            }
        };
        if ok {
            if let Some(PresetLoadEvent::Failed { message, .. }) = report {
                return Err(message); // accepted, then contradicted: error wins
            }
            Ok(())
        } else {
            Err(match report {
                Some(PresetLoadEvent::Failed { message, .. }) => message,
                _ => "the plugin refused the preset load".to_string(),
            })
        }
    }

    fn all_notes_off(&self) {
        // SAFETY: audio-thread-only (engine contract identical to VST).
        let s = unsafe { &mut *self.state.get() };
        s.release.armed = true;
    }

    fn flush(&self) {
        let s = unsafe { &mut *self.state.get() };
        s.in_ring.clear();
        s.out_ring.clear();
        s.echo.clear();
        s.pending.clear();
        s.deliver.clear();
        s.tune_stash = f64::NAN;
        // v297: queued wheel values never reached the plugin — drop the
        // dedup memory so the next bend always re-pushes.
        s.bend.reset_wheel();
        s.abs_fed = 0;
        s.abs_processed = 0;
    }

    fn chunk(&self) -> Option<Vec<u8>> {
        if self.state_ext.is_null() {
            return None;
        }
        let _loader = vst_loader_lock();
        let mut buf: Vec<u8> = Vec::new();
        unsafe extern "C-unwind" fn wr(
            stream: *const ffi::ClapOStream,
            data: *const c_void,
            n: u64,
        ) -> i64 {
            host_cb_guard(|| {
                let buf = unsafe { &mut *((*stream).ctx as *mut Vec<u8>) };
                let src = unsafe { std::slice::from_raw_parts(data as *const u8, n as usize) };
                buf.extend_from_slice(src);
                n as i64
                    })
        }
        let os = ffi::ClapOStream {
            ctx: &mut buf as *mut Vec<u8> as *mut c_void,
            write: wr,
        };
        let ok = match crate::ffiguard::guarded(|| unsafe {
            ((*self.state_ext).save)(self.plugin, &os)
        }) {
            Ok(ok) => ok,
            // v116: a save-time throw (dead bridge) degrades to "no state"
            // — the entry is NOT parked (GUI-side fault, RT may be fine).
            Err(e) => {
                eprintln!(
                    "[slooper] CLAP plugin threw during state save (bridge lost?): {e} \u{201c}{}\u{201d} — state not captured",
                    self.name
                );
                return None;
            }
        };
        ok.then_some(buf)
    }

    fn process(&self, input: &[f32], output: &mut [f32]) {
        self.process_sc(input, &[], output)
    }
    fn process_with_sc(&self, input: &[f32], sc: &[f32], output: &mut [f32]) {
        self.process_sc(input, sc, output)
    }
    fn set_transport(&self, t: &crate::vsthost::HostTransport) {
        if !t.valid() {
            return;
        }
        // SAFETY: audio-thread-only access to `state` (same contract as
        // `process`).
        let s = unsafe { &mut *self.state.get() };
        s.tp = Some(*t);
    }
    fn process_with_midi(&self, input: &[f32], output: &mut [f32], events: &[(usize, [u8; 3])]) {
        ClapStageEntry::process_with_midi(self, input, output, events)
    }
}

impl ClapStageEntry {

    /// v261: `process` with a side-chain feed (docs/SIDECHAIN.md § HOST
    /// SC BUS): `sc` is the mono key aligned to this call's input
    /// window; staged into `sc_data` per internal block with the same
    /// absolute-position law as the vsthost twin.
    fn process_sc(&self, input: &[f32], sc: &[f32], output: &mut [f32]) {
        // Mirrors RtStageEntry::process: mono-in/out, internal 512 blocks,
        // echo passthrough until the plugin produces.
        let s = unsafe { &mut *self.state.get() };
        let n = input.len().min(output.len());

        let dropped = s.in_ring.push_slice(&input[..n]);
        s.echo.push_slice(&input[..n]);
        s.abs_fed += n as i64;
        s.call_n = n as i64;
        if dropped > 0 {
            s.echo.drop_front(dropped);
        }

        // v116: FIREWALL BOUNDARY for the CLAP RT path — the twin of the
        // v42 guard at `RtStageEntry::process`. A plugin that throws
        // (dead wine bridge, hostile C++ internals) is caught here, PARKED,
        // and bypassed from the next block on; the DAW survives. The loop
        // region is deliberately destructor-free on the unwind path (all
        // buffers live in `RtState`), so the foreign exception only runs
        // drop glue on plugin frames on its way to the C++ catch.
        if let Err(e) = crate::ffiguard::guarded(|| {
            while s.in_ring.len() >= VST_BLOCK {
                s.in_ring.drain_into(&mut s.stage_l);
                if s.sc_channels > 0 {
                    // v261: stage this block's key window (see the
                    // vsthost process_inner twin for the alignment law).
                    let rel = s.abs_processed - (s.abs_fed - n as i64);
                    for (i, v) in s.sc_data[..VST_BLOCK].iter_mut().enumerate() {
                        let k = rel + i as i64;
                        *v = if k >= 0 && (k as usize) < sc.len() {
                            sc[k as usize]
                        } else {
                            0.0
                        };
                    }
                }
                s.stage_r.copy_from_slice(&s.stage_l);
                s.stage_ol.fill(0.0);
                s.stage_or.fill(0.0);
                // v103: adopt range change, announce eagerly on ch0 (see the
                // vsthost process_inner twin for the full contract). v242
                // (card t_48ccb303): the law is the single home
                // BendMirror::adopt; this twin's closure keeps the historic
                // count-every-message behavior (always returns true).
                let bpos = s.abs_processed;
                let adopted: Option<u8>;
                {
                    let RtState {
                        bend, pending, ..
                    } = s;
                    adopted = bend.adopt(|m| {
                        if pending.len() >= MIDI_QUEUE_CAP {
                            self.midi_drops.fetch_add(1, Ordering::Relaxed);
                        } else {
                            pending.push(QueuedMidi::new(m, bpos));
                        }
                        true
                    });
                }
                // v297: drive the plugin's own bend-range cell with the
                // adopted range (covers the RT auto-widen); the param
                // mirror is pushed by fill_events inside process_block.
                if let (Some(r), Some(cell)) = (adopted, self.bend_cell) {
                    self.set_param_cell(cell.index, cell.norm_for(r as f32));
                }
                // SAFETY: audio thread only; `s` is the single live RtState.
                unsafe { self.process_block(s) };
                s.abs_processed += VST_BLOCK as i64;
                let got = s.stage_ol.len().min(VST_BLOCK);
                s.out_ring.push_slice(&s.stage_ol[..got]);
            }
        }) {
            s.dead.store(true, Ordering::Relaxed);
            // A throw can interrupt `fill_events` mid-staging: drop the
            // staged list so the plugin is never handed stale event slots.
            s.ev_count = 0;
            s.inbuf_data.ptrs.clear();
            eprintln!(
                "[slooper] CLAP plugin threw during process (bridge lost?): {e} \u{201c}{}\u{201d} bypassed; remove and re-add it to restore sound",
                self.name
            );
            output[..n].fill(0.0);
            return;
        }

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
        // v141: `deliver` persists across blocks (no per-block take), so
        // this block's staged CONTENT is dropped here; capacity stays warm
        // for the next partition. Nothing reads it between process() calls.
        unsafe { (*self.state.get()).deliver.clear() };
    }

    fn process_with_midi(&self, input: &[f32], output: &mut [f32], events: &[(usize, [u8; 3])]) {
        {
            let s = unsafe { &mut *self.state.get() };
            let base = s.abs_fed;
            for (off, m) in events {
                self.queue_msg(s, *m, base + *off as i64);
            }
        }
        self.process(input, output);
    }
}

// ============================================================ open() ======

/// Instantiate and activate a CLAP plugin. MUST run on the plugin GUI
/// thread (same rule as VST2/VST3: toolkit thread affinity binds there).
/// `saved` = normalized cell values from a chain row (never written as a
/// blanket param dump — v17 fresh-open zero-write rule; the values seed the
/// CELLS, and the audio thread's first block delivers them as events).
pub fn open(
    path: &Path,
    plugin_id: Option<&str>,
    sample_rate: u32,
    saved: Option<&[f32]>,
    state: Option<&[u8]>,
) -> Result<std::sync::Arc<ClapStageEntry>, String> {
    let _loader = vst_loader_lock();
    open_unlocked(path, plugin_id, sample_rate, saved, state)
}

/// [`open`]'s body WITHOUT the loader lock: `vsthost::open_inner` calls
/// this while already holding it (the lock is not reentrant).
/// v116: guarded end-to-end — the WHOLE handshake is plugin code (factory
/// walk, create_plugin, init, get_extension, params, ports, activate,
/// state.load). Any throw becomes a load ERROR (chain row shows the
/// failure), never std::terminate. A half-built instance stays leaked
/// (standing policy — destroy semantics of a thrown init are plugin-defined).
pub(crate) fn open_unlocked(
    path: &Path,
    plugin_id: Option<&str>,
    sample_rate: u32,
    saved: Option<&[f32]>,
    state: Option<&[u8]>,
) -> Result<std::sync::Arc<ClapStageEntry>, String> {
    // v270 (card t_36d000e8 AC-5): the per-plugin open-time stamp seam —
    // every CLAP load funnels through here (twin of the VST stamp in
    // `vsthost::open_inner`). The whole handshake is plugin code; the
    // line is the measurement for slooper-side load latency.
    let t0 = std::time::Instant::now();
    let out = match crate::ffiguard::guarded(|| {
        open_inner(path, plugin_id, sample_rate, saved, state)
    }) {
        Ok(r) => r,
        Err(e) => Err(format!("CLAP plugin threw during open (bridge lost?): {e}")),
    };
    let name = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let ms = t0.elapsed().as_millis();
    match &out {
        Ok(_) => eprintln!("[slooper:load] {name} (CLAP) opened in {ms} ms"),
        Err(e) => eprintln!("[slooper:load] {name} (CLAP) FAILED after {ms} ms: {e}"),
    }
    out
}

fn open_inner(
    path: &Path,
    plugin_id: Option<&str>,
    sample_rate: u32,
    saved: Option<&[f32]>,
    state: Option<&[u8]>,
) -> Result<std::sync::Arc<ClapStageEntry>, String> {
    let entry = entry_for(path)?;
    let factory = unsafe { factory_of(entry) }.ok_or("no clap.plugin-factory")?;

    // Pick the descriptor: requested id, else the first plugin in the file.
    let count = unsafe { (factory.get_plugin_count)(factory) };
    let mut desc: *const ffi::ClapPluginDescriptor = std::ptr::null();
    for i in 0..count.min(64) {
        let d = unsafe { (factory.get_plugin_descriptor)(factory, i) };
        if d.is_null() {
            continue;
        }
        match plugin_id {
            Some(want) => {
                let id = unsafe { cstr_to_string((*d).id) };
                if id == want {
                    desc = d;
                    break;
                }
            }
            None => {
                desc = d;
                break;
            }
        }
    }
    if desc.is_null() {
        return Err(match plugin_id {
            Some(id) => format!("CLAP file does not contain plugin '{id}'"),
            None => "CLAP file has no plugin descriptors".into(),
        });
    }

    // v67: per-entry `clap_host_t` - `host_data` routes this plugin's
    // plugin→host callbacks (v67 preset-load reports; v259 clap.gui
    // requests) back to the owning entry (the vtables themselves stay
    // one global). The Box and the Arc clone inside host_data are
    // leaked on purpose: plugins are never unloaded, entries never
    // destroyed (standing leak policy).
    let host_slot = std::sync::Arc::new(HostSlot::default());
    let host = Box::leak(Box::new(ffi::ClapHost {
        clap_version: ffi::ClapVersion {
            major: 1,
            minor: 2,
            revision: 0,
        },
        host_data: std::sync::Arc::into_raw(host_slot.clone()) as *mut c_void,
        name: HOST.name.as_ptr(),
        vendor: HOST.vendor.as_ptr(),
        url: HOST.url.as_ptr(),
        version: HOST.version.as_ptr(),
        get_extension: host_get_extension,
        request_restart: host_request_restart,
        request_process: host_request_process,
        request_callback: host_request_callback,
    }));
    let plugin = unsafe {
        let id =
            CString::new(CStr::from_ptr((*desc).id).to_str().unwrap_or("")).unwrap_or_default();
        (factory.create_plugin)(factory, host, id.as_ptr())
    };
    if plugin.is_null() {
        return Err("CLAP create_plugin returned null".into());
    }
    // v287: publish the plugin to the owner-thread service pump BEFORE
    // init (plugins register timers/fds from init and gui create).
    host_slot
        .plugin
        .store(plugin as *mut ffi::ClapPlugin, Ordering::SeqCst);
    SERVICE_SLOTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(host_slot.clone());
    let ok = unsafe { ((*plugin).init)(plugin) };
    if !ok {
        // Leak the half-built instance (destroy semantics of a failed init
        // are plugin-defined; the library never unloads anyway).
        return Err("CLAP plugin init() refused".into());
    }

    let get_ext = |id: &CStr| unsafe { ((*plugin).get_extension)(plugin, id.as_ptr()) };
    let params_ext = get_ext(ffi::CLAP_EXT_PARAMS_C) as *const ffi::ClapPluginParams;
    let ports_ext = get_ext(ffi::CLAP_EXT_AUDIO_PORTS_C) as *const ffi::ClapPluginAudioPorts;
    let state_ext = get_ext(ffi::CLAP_EXT_STATE_C) as *const ffi::ClapPluginState;
    // v400 (card t_fa75827a): does the plugin take CLAP-dialect note events
    // (the dialect `clap_event_note_expression` belongs to) on an input
    // note port? Probed ONCE here, on the plugin main thread; the audio
    // thread only ever reads the cached bool.
    let note_ports_ext =
        get_ext(ffi::CLAP_EXT_NOTE_PORTS_C) as *const ffi::ClapPluginNotePorts;
    let mut note_tuning = false;
    if !note_ports_ext.is_null() {
        let n = unsafe { ((*note_ports_ext).count)(plugin, true) };
        for i in 0..n.min(8) {
            let mut info: ffi::ClapNotePortInfo = unsafe { std::mem::zeroed() };
            if unsafe { ((*note_ports_ext).get)(plugin, i, true, &mut info) }
                && info.supported_dialects & ffi::CLAP_NOTE_DIALECT_CLAP != 0
            {
                note_tuning = true;
                break;
            }
        }
    }
    // v79: plugin side of host-commanded preset load (primary id, compat
    // fallback for draft-era plugins). Null = plugin declines loads.
    let mut preset_load = get_ext(ffi::CLAP_EXT_PRESET_LOAD_C) as *const ffi::ClapPluginPresetLoad;
    if preset_load.is_null() {
        preset_load = get_ext(ffi::CLAP_EXT_PRESET_LOAD_COMPAT_C) as *const ffi::ClapPluginPresetLoad;
    }
    // v259 (amends the v34 window-less doctrine): plugin side of clap.gui
    // + the ONE probe of native embed support. This runs inside the
    // guarded handshake (open_unlocked), on the plugin's main thread —
    // the only place plugin code may answer the has_editor question.
    let gui_ext = get_ext(ffi::CLAP_EXT_GUI_C) as *const ffi::ClapPluginGui;
    let gui_api_ok = !gui_ext.is_null()
        && unsafe {
            ((*gui_ext).is_api_supported)(
                plugin,
                ffi::CLAP_WINDOW_API_NATIVE_C.as_ptr(),
                false,
            )
        };
    // v79: entry-level preset-discovery factory pointer probed under the
    // open lock; the handshake itself is LAZY (first `preset_locations()`).
    let get_factory = entry.get_factory;
    let mut discovery_factory =
        unsafe { get_factory(ffi::CLAP_PRESET_DISCOVERY_FACTORY_ID_C.as_ptr()) }
            as *const ffi::ClapPresetDiscoveryFactory;
    if discovery_factory.is_null() {
        discovery_factory =
            unsafe { get_factory(ffi::CLAP_PRESET_DISCOVERY_FACTORY_ID_COMPAT_C.as_ptr()) }
                as *const ffi::ClapPresetDiscoveryFactory;
    }

    // ---- parameter descriptors (PLAIN min/max; cells stay normalized) ----
    let mut descs = Vec::new();
    let mut ranges = Vec::new();
    let mut ids = Vec::new();
    let mut cur_vals = Vec::new();
    if !params_ext.is_null() {
        let n = unsafe { ((*params_ext).count)(plugin) };
        for i in 0..n.min(4096) {
            let mut info: ffi::ClapParamInfo = unsafe { std::mem::zeroed() };
            if !unsafe { ((*params_ext).get_info)(plugin, i, &mut info) } {
                continue;
            }
            let name = unsafe { CStr::from_ptr(info.name.as_ptr()) }
                .to_string_lossy()
                .into_owned();
            let writable =
                info.flags & (ffi::CLAP_PARAM_IS_READONLY | ffi::CLAP_PARAM_IS_HIDDEN) == 0;
            let span = info.max_value - info.min_value;
            let default = if span.abs() > f64::EPSILON {
                ((info.default_value - info.min_value) / span) as f32
            } else {
                0.0
            };
            // Honest current value (fresh instance == its own defaults;
            // NEVER write values into a fresh-opened plugin — v17).
            let mut cur = info.default_value;
            unsafe {
                ((*params_ext).get_value)(plugin, info.id, &mut cur);
            }
            ids.push(info.id);
            // v74: bridge-kit metadata. The ABI hands us the PLAIN range
            // (with the documented linear default normalization), and
            // IS_ENUM declares an integer picker; choice labels are
            // SAMPLED from the plugin's own value_to_text — at most 64
            // read-only calls at load, never during a drag.
            let steps = if info.flags & ffi::CLAP_PARAM_IS_ENUM != 0 {
                clap_enum_steps(info.min_value, info.max_value)
            } else {
                0
            };
            let enum_labels = if steps > 0 {
                crate::vsthost::sample_step_labels(steps, false, |i| {
                    let mut buf = [0 as c_char; 256];
                    let ok = unsafe {
                        ((*params_ext).value_to_text)(
                            plugin,
                            info.id,
                            info.min_value + i as f64,
                            buf.as_mut_ptr(),
                            buf.len() as u32,
                        )
                    };
                    if !ok {
                        return None;
                    }
                    let s = unsafe { CStr::from_ptr(buf.as_ptr()) }
                        .to_string_lossy()
                        .trim()
                        .to_string();
                    if s.is_empty() {
                        None
                    } else {
                        Some(s)
                    }
                })
            } else {
                Vec::new()
            };
            descs.push(VstParamDesc {
                id: info.id,
                name,
                default,
                writable,
                program_change: false,
                unit: 0,
                unit_text: String::new(),
                plain_min: info.min_value as f32,
                plain_max: info.max_value as f32,
                steps,
                enum_labels,
            });
            ranges.push((info.min_value, info.max_value));
            cur_vals.push(default_from_plain(cur, &info));
        }
    }

    // v297 (card t_3ae5cef9): calibrate the plugin's OWN bend-range control
    // (if any) from its own value_to_text — the same detector the VST3 path
    // uses. CLAP's plain↔norm map is the documented linear one, so a sample
    // at norm n asks the plugin about plain = min + n*(max-min). Plugin code
    // under the already-held loader lock, control thread, once at open.
    let bend_cell = if params_ext.is_null() {
        None
    } else {
        crate::vsthost::detect_bend_range_cell(&descs, |k, norm| {
            let (lo, hi) = ranges[k];
            let mut buf = [0 as c_char; 256];
            let ok = unsafe {
                ((*params_ext).value_to_text)(
                    plugin,
                    ids[k],
                    lo + norm * (hi - lo),
                    buf.as_mut_ptr(),
                    buf.len() as u32,
                )
            };
            if !ok {
                return None;
            }
            let s = unsafe { CStr::from_ptr(buf.as_ptr()) }
                .to_string_lossy()
                .trim()
                .to_string();
            (!s.is_empty()).then_some(s)
        })
    };

    // ---- audio ports: first input/output port shapes the buffers ----
    let mut in_ports = 0u32;
    // v261 (docs/SIDECHAIN.md § HOST SC BUS): the side-chain feed port
    // is the input port at index 1 when index 0 carries
    // CLAP_AUDIO_PORT_IS_MAIN — the canonical topology (lsp-plugins,
    // Surge XT). Anything else (3+ input ports, SC deeper than index 1, or no
    // main flag at 0) stays unfed: guessing port order would misroute audio.
    // v1021 (card t_ce8d56d8): "unfed" is now literal — the process call
    // still presents an entry for EVERY declared input port (count ==
    // declared, as process.h requires); the unfed ones carry silence at
    // their declared channel count (v1570). Pre-v1021 the count itself lied
    // (1-2, the fed ports), which a port-indexing plugin reads as UB.
    let mut in_channels: Vec<Option<u32>> = Vec::new();
    let mut sc_channels = 0usize;
    let mut out_channels = 2u32;
    // v1023 (card t_18c8b380): the DECLARED output-port count and the
    // extra ports' declared channel counts — read once here (the audio-ports
    // scan runs while the plugin is deactivated, per audio-ports.h; slooper
    // never deactivates in place, so the configuration is stable for the
    // entry's lifetime) so open can pre-size the presented output-port
    // array. process.h: the buffers must have the same count as
    // count(false); pre-v1023 the count itself was dropped and the process
    // call always passed 1 (UB for 2+-port plugins — card t_18c8b380).
    let mut out_ports_declared = 0u32;
    let mut out_extra_chans: Vec<u32> = Vec::new();
    if !ports_ext.is_null() {
        in_channels = unsafe { declared_input_channels(plugin, ports_ext) }?;
        in_ports = in_channels.len() as u32;
        if in_ports == 2 {
            let mut info: ffi::ClapAudioPortInfo = unsafe { std::mem::zeroed() };
            let main_at_0 = unsafe { ((*ports_ext).get)(plugin, 0, true, &mut info) }
                && (info.flags & ffi::CLAP_AUDIO_PORT_IS_MAIN) != 0;
            if main_at_0
                && unsafe { ((*ports_ext).get)(plugin, 1, true, &mut info) }
                && (info.flags & ffi::CLAP_AUDIO_PORT_IS_MAIN) == 0
            {
                // v1570: the declared width, not a stereo clamp (a wider
                // port would read past the pointer table).
                sc_channels = in_channels[1].unwrap_or(0) as usize;
            }
        }
        let nout = unsafe { ((*ports_ext).count)(plugin, false) };
        if nout > 0 {
            out_ports_declared = nout;
            let mut info: ffi::ClapAudioPortInfo = unsafe { std::mem::zeroed() };
            if unsafe { ((*ports_ext).get)(plugin, 0, false, &mut info) } {
                out_channels = info.channel_count.clamp(1, 2);
            }
            // v1023: the EXTRA ports (index 1..nout) — declared channel
            // counts for the silent-buffer staging; 0 = port unreadable
            // (its entry stays null-data, see the out_ports_arr wiring).
            for k in 1..nout {
                let mut info: ffi::ClapAudioPortInfo = unsafe { std::mem::zeroed() };
                out_extra_chans.push(
                    if unsafe { ((*ports_ext).get)(plugin, k, false, &mut info) } {
                        info.channel_count
                    } else {
                        0
                    },
                );
            }
        }
    }

    let sr = sample_rate.max(1) as f64;
    let active = unsafe { ((*plugin).activate)(plugin, sr, 1, VST_BLOCK as u32) };
    if !active {
        return Err("CLAP activate() refused".into());
    }
    // v1026 (card t_3f2da7be): record what a `request_restart` must replay
    // (same sample rate; the audio-ports signature the buffers were sized
    // from) and mark the plugin active so the pump may honor restarts.
    host_slot.sr_bits.store(sr.to_bits(), Ordering::SeqCst);
    host_slot.ports_sig.store(
        crate::ffiguard::guarded(|| unsafe { audio_ports_signature(plugin, ports_ext) })
            .unwrap_or(0),
        Ordering::SeqCst,
    );
    host_slot.active.store(true, Ordering::SeqCst);
    // v710: clap.latency.get — valid once active; read once, under the
    // same guard as every plugin call (a throw = "reports none").
    let latency: u32 = {
        let ext = get_ext(ffi::CLAP_EXT_LATENCY_C) as *const ffi::ClapPluginLatency;
        if ext.is_null() {
            0
        } else {
            crate::ffiguard::guarded(|| unsafe { ((*ext).get)(plugin) })
                .unwrap_or(0)
                .min(1 << 20)
        }
    };

    // State load AFTER activate (plugins commonly defer real state until
    // active; the chunk already carries parameter values).
    if let Some(bytes) = state {
        if !state_ext.is_null() {
            struct Cur {
                bytes: Vec<u8>,
                pos: usize,
            }
            unsafe extern "C-unwind" fn rd(
                stream: *const ffi::ClapIStream,
                buffer: *mut c_void,
                n: u64,
            ) -> i64 {
                host_cb_guard(|| {
                    let c = unsafe { &mut *((*stream).ctx as *mut Cur) };
                    let avail = (c.bytes.len() - c.pos).min(n as usize);
                    if avail == 0 {
                        return 0;
                    }
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            c.bytes.as_ptr().add(c.pos),
                            buffer as *mut u8,
                            avail,
                        );
                    }
                    c.pos += avail;
                    avail as i64
                            })
            }
            let mut cur = Cur {
                bytes: bytes.to_vec(),
                pos: 0,
            };
            let is = ffi::ClapIStream {
                ctx: &mut cur as *mut Cur as *mut c_void,
                read: rd,
            };
            unsafe {
                ((*state_ext).load)(plugin, &is);
            }
        }
    }

    // ---- seed cells: plugin-current values, chain-row values override ----
    let params = match saved {
        Some(v) => VstParams::with_values(&descs, v),
        None => VstParams::with_values(&descs, &cur_vals),
    };

    let name = unsafe { cstr_to_string((*desc).name) };
    let plugin_id = Some(unsafe { cstr_to_string((*desc).id) });

    let mut ev_pool = Vec::new();
    ev_pool.resize_with(EV_POOL_CAP, EvSlot::default);

    let bend_range = std::sync::Arc::new(AtomicU8::new(crate::vsthost::DEFAULT_BEND_RANGE));
    let st = RtState {
        in_ring: FxRing::with_capacity(RING_CAP),
        out_ring: FxRing::with_capacity(RING_CAP),
        echo: FxRing::with_capacity(RING_CAP),
        stage_l: vec![0.0; VST_BLOCK],
        stage_r: vec![0.0; VST_BLOCK],
        stage_ol: vec![0.0; VST_BLOCK],
        stage_or: vec![0.0; VST_BLOCK],
        in_chans: Vec::new(),
        out_chans: Vec::new(),
        in_buf: ffi::ClapAudioBuffer {
            data32: std::ptr::null_mut(),
            data64: std::ptr::null_mut(),
            channel_count: 0,
            latency: 0,
            constant_mask: 0,
        },
        sc_buf: ffi::ClapAudioBuffer {
            data32: std::ptr::null_mut(),
            data64: std::ptr::null_mut(),
            channel_count: 0,
            latency: 0,
            constant_mask: 0,
        },
        sc_data: vec![0.0; VST_BLOCK],
        sc_chans: Vec::new(),
        sc_channels,
        // v1021/v1570: wired post-Arc below (one entry per DECLARED input
        // port; the entries point into `silent_chans`).
        in_ports_arr: Vec::new(),
        silence: vec![0.0; VST_BLOCK],
        silent_chans: Vec::new(),

        out_buf: ffi::ClapAudioBuffer {
            data32: std::ptr::null_mut(),
            data64: std::ptr::null_mut(),
            channel_count: out_channels,
            latency: 0,
            constant_mask: 0,
        },
        // v1023: wired post-Arc below (the silent extra-output buffers
        // carry self-referential channel pointers).
        out_ports_arr: Vec::new(),
        extra_out_data: Vec::new(),
        extra_out_chans: Vec::new(),
        ev_pool,
        ev_count: 0,
        // v750: sized to the pool, which bounds it (`ev_count < EV_POOL_CAP`):
        // the staged-pointer list can never grow on the RT thread.
        inbuf_data: InBuf { ptrs: Vec::with_capacity(EV_POOL_CAP) },
        in_list: ffi::ClapInputEvents {
            ctx: std::ptr::null_mut(),
            size: cb_in_size,
            get: cb_in_get,
        },
        out_list: ffi::ClapOutputEvents {
            ctx: std::ptr::null_mut(),
            try_push: cb_out_try_push,
        },
        pending: Vec::with_capacity(MIDI_QUEUE_CAP),
        deliver: Vec::with_capacity(MIDI_QUEUE_CAP + MIDI_RESET_CAP),
        release: MidiRelease::default(),
        abs_fed: 0,
        abs_processed: 0,
        tp: None,
        call_n: 0,
        transport_ev: ffi::ClapEventTransport::zeroed(),
        last_vals: vec![0.0; descs.len()],
        last_pg: u64::MAX, // force first-block sync of every cell
        err_streak: 0,
        dead: AtomicBool::new(false),
        note_id: 0,
        tune_stash: f64::NAN,
        bend: BendMirror::new(bend_range.clone()),
    };
    // Wire the self-referential pointers now (RtState lives in an
    // UnsafeCell and is NEVER moved afterwards).
    let mut e = std::sync::Arc::new(ClapStageEntry {
        state: std::cell::UnsafeCell::new(st),
        params,
        descs,
        ranges,
        ids,
        name,
        spec: (path.to_path_buf(), VstKind::Clap),
        plugin_id,
        plugin,
        state_ext,
        preset_load,
        discovery_factory,
        preset_cache: std::sync::Mutex::new(None),
        in_ports,
        latency,
        sc_bus: sc_channels > 0,
        note_tuning,
        midi_drops: std::sync::Arc::new(AtomicU64::new(0)),
        host_slot,
        bend_range,
        bend_cell,
        gui: gui_ext,
        gui_api_ok: AtomicBool::new(gui_api_ok),
        params_ext,
    });
    unsafe {
        let s = &mut *std::sync::Arc::get_mut(&mut e).unwrap().state.get();
        // Mono pipeline: feed the plugin a stereo buffer (L=R) when it
        // declares an input port; take L back out.
        s.in_chans = vec![s.stage_l.as_mut_ptr(), s.stage_r.as_mut_ptr()];
        // v1570 (card t_122b9557): present every input port at its DECLARED
        // channel count. A port the plugin cannot describe gets stereo.
        let widest = in_channels.iter().map(|c| c.unwrap_or(2)).max().unwrap_or(0).max(2);
        s.silent_chans = vec![s.silence.as_mut_ptr(); widest as usize];
        let silent_table = s.silent_chans.as_mut_ptr();
        s.in_ports_arr = in_channels
            .iter()
            .map(|c| ffi::ClapAudioBuffer {
                data32: silent_table,
                data64: std::ptr::null_mut(),
                channel_count: c.unwrap_or(2),
                latency: 0,
                constant_mask: 0,
            })
            .collect();
        // The main port: L/R in the first two channels, silence in any
        // further one, L only for a mono port. (0 declared = the historic
        // stereo feed.)
        if let Some(&Some(main)) = in_channels.first() {
            if main > 0 {
                s.in_chans.resize(main as usize, s.silence.as_mut_ptr());
            }
        }
        s.out_chans = vec![s.stage_ol.as_mut_ptr(), s.stage_or.as_mut_ptr()];
        s.in_buf.data32 = s.in_chans.as_mut_ptr();
        s.in_buf.channel_count = s.in_chans.len() as u32;
        if s.sc_channels > 0 {
            // v261: every SC channel points at the one staged key
            // buffer (read-only duplication; see RtState::sc_data).
            s.sc_chans =
                vec![s.sc_data.as_mut_ptr(); s.sc_channels];
            s.sc_buf.data32 = s.sc_chans.as_mut_ptr();
            s.sc_buf.channel_count = s.sc_channels as u32;
        }
        s.out_buf.data32 = s.out_chans.as_mut_ptr();
        s.out_buf.channel_count = s.out_buf.channel_count.clamp(1, 2);
        // Single-channel plugins: only L is fed/drained.
        if s.out_buf.channel_count == 1 {
            s.out_chans.truncate(1);
            s.out_buf.data32 = s.out_chans.as_mut_ptr();
        }
        // v1023 (card t_18c8b380): build the presented output-port array —
        // one entry per DECLARED output port (process.h: the buffers must
        // have the same count as audio-ports->count(false); pre-v1023 the
        // process call passed count 1 + the single `out_buf` and a 2+-port
        // plugin indexing audio_outputs[k] for k >= 1 read/wrote past it =
        // UB). Entry 0 = the main output (the wired `out_buf`, unchanged —
        // the caller still drains stage_ol). Every extra declared port gets
        // a pre-sized ZERO-FILLED buffer: the plugin WRITES its outputs, so
        // a null-data descriptor would segfault every descriptor-trusting
        // plugin. Ports whose declared info was
        // unreadable (get() failed -> chans 0) or that exceed the 256 KiB
        // staging budget stay null-data: a plugin that
        // cannot describe its port cannot be staged for. The host drains
        // port 0 only; the extra buffers' contents are never consumed.
        // Sized ONCE here — process_block only reads the array (RT-alloc-
        // free, rewrite-free).
        if out_ports_declared > 0 {
            let null_entry = || ffi::ClapAudioBuffer {
                data32: std::ptr::null_mut(),
                data64: std::ptr::null_mut(),
                channel_count: 0,
                latency: 0,
                constant_mask: 0,
            };
            let mut arr: Vec<ffi::ClapAudioBuffer> =
                Vec::with_capacity(out_ports_declared as usize);
            // entry 0: the main output (wired above; field-wise copy —
            // ClapAudioBuffer is not Copy, the same shape every other
            // buffer literal in this module uses).
            arr.push(ffi::ClapAudioBuffer {
                data32: s.out_buf.data32,
                data64: s.out_buf.data64,
                channel_count: s.out_buf.channel_count,
                latency: s.out_buf.latency,
                constant_mask: s.out_buf.constant_mask,
            });
            let mut budget = 256 * 1024; // v1023: staging budget (bytes) — bounds a pathological port declaration's open-time allocation
            for &chans in out_extra_chans.iter() {
                let need = chans as usize * VST_BLOCK * std::mem::size_of::<f32>();
                if chans == 0 || need > budget {
                    arr.push(null_entry());
                    continue;
                }
                budget -= need;
                let mut data = vec![0.0f32; chans as usize * VST_BLOCK];
                let mut chans_ptr: Vec<*mut f32> = (0..chans as usize)
                    .map(|c| data.as_mut_ptr().add(c * VST_BLOCK))
                    .collect();
                let ptr = chans_ptr.as_mut_ptr();
                s.extra_out_data.push(data);
                s.extra_out_chans.push(chans_ptr);
                arr.push(ffi::ClapAudioBuffer {
                    data32: ptr,
                    data64: std::ptr::null_mut(),
                    channel_count: chans,
                    latency: 0,
                    constant_mask: 0,
                });
            }
            s.out_ports_arr = arr;
        }
        s.in_list.ctx = &mut s.inbuf_data as *mut InBuf as *mut c_void;
    }
    // NOTE: all self-referential pointers were written AFTER the RtState
    // reached its final home inside the Arc; the UnsafeCell contents never
    // move again for the entry's lifetime.
    Ok(e)
}

/// v74: CLAP declared-enum → discrete value count. An enum is an integer
/// parameter spanning `min..=max`; the picker cap is 64 CHOICES (must
/// match `sample_step_labels`' accepted range) and both bounds must be
/// whole numbers, otherwise treat it as continuous (0).
fn clap_enum_steps(min: f64, max: f64) -> u32 {
    let span = max - min;
    if !(1.0..=63.0).contains(&span) {
        return 0;
    }
    if span.fract().abs() > 1e-6 || min.fract().abs() > 1e-6 || max.fract().abs() > 1e-6 {
        return 0;
    }
    span as u32 + 1
}

fn default_from_plain(cur: f64, info: &ffi::ClapParamInfo) -> f32 {
    let span = info.max_value - info.min_value;
    if span.abs() > f64::EPSILON {
        ((cur - info.min_value) / span) as f32
    } else {
        0.0
    }
}

// ================================================================= gui ===
//
// v259 (amends the v34 doctrine): `clap.gui` hosting. `GuiCtl` bundles
// the entry's plugin-side gui vtable with the plumbing the vstedit
// editor pump needs to poll the plugin's parameter model. The handle
// moves into the clap-gui owner thread (v266; vstedit `EditorClap`,
// thread-local registry) and is NEVER touched by the RT thread: CLAP's gui
// and `params.get_value` are [main-thread] calls, and that thread IS the
// plugin main thread (instantiation and all control-plane traffic
// already run there). Every call runs inside `ffiguard::guarded` — a
// throwing vendor gui becomes a refused open or a skipped poll, never a
// dead DAW (t_cb95ff24 doctrine, extended to the CLAP editor surface).
// Under `vst_loader_lock()` at create/teardown, per the VST hosting hard
// rule (toolkit GUI bootstrap touches process-global state).
// ---------------------------------------------------------------- v266 owner
//
/// ONE persistent thread owns the entire CLAP control plane: dlopen +
/// instantiate, editor create/embed/show, the per-frame editor pump, and
/// gui teardown. WHY (card t_f7c0d075, gdb-proven 2026-12-04): a
/// JUCE-family CLAP (`ClapJuceWrapper::guiCreate`) takes a
/// `juce::MessageManagerLock`, and JUCE's MessageManager is a PROCESS
/// SINGLETON permanently bound to the thread that first touched it —
/// which is the thread that ran the plugin's static init/instantiate
/// (inside our dlopen). The v176 per-open loader thread created the MM
/// there and then died; the v259 editor create ran on the UI thread and
/// its `WaitableEvent::wait` never returned: UI frame loop frozen
/// permanently, watchdog kill ~1 s later — the user's "remove a plugin
/// while it is opening → freeze then crash". The probe CHILD worked
/// because ONE thread did open AND create there. This thread keeps that
/// invariant for the whole process: first-toucher == caller == pump, so
/// the MM lock is always same-thread (JUCE allows that reentrantly).
/// VST2/VST3 are untouched (their twins stay on vst2-gui; VST3 editor
/// shadows never touch JUCE MM). A stuck plugin open now queues on THIS
/// thread only — the UI and the vst2-gui plane survive it.
fn clap_owner_tx() -> &'static std::sync::mpsc::Sender<Box<dyn FnOnce() + Send>> {
    static TX: std::sync::OnceLock<std::sync::mpsc::Sender<Box<dyn FnOnce() + Send>>> =
        std::sync::OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<Box<dyn FnOnce() + Send>>();
        std::thread::Builder::new()
            .name("clap-gui".into())
            .spawn(move || {
                CLAP_OWNER.set(true);
                loop {
                    // Editor windows tick at UI cadence; idle, a slow
                    // heartbeat costs nothing (no registry exists).
                    let tick = if crate::vstedit::clap_editors_active() > 0 {
                        12
                    } else {
                        50
                    };
                    match rx.recv_timeout(std::time::Duration::from_millis(tick)) {
                        Ok(job) => {
                            // Jobs call into plugin code: the firewall
                            // keeps a C++ throw from taking the thread —
                            // and every later CLAP call — down (v42 law).
                            if let Err(e) = crate::ffiguard::guarded(job) {
                                eprintln!("[slooper] CLAP job threw on clap-gui thread: {e}");
                            }
                            while let Ok(job) = rx.try_recv() {
                                if let Err(e) = crate::ffiguard::guarded(job) {
                                    eprintln!("[slooper] CLAP job threw on clap-gui thread: {e}");
                                }
                            }
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    }
                    // The editor state machines live here now (v266):
                    // created, verified, sized, and retired on THIS
                    // thread — `App::update` no longer pumps them.
                    crate::vstedit::pump_clap_editors();
                }
            })
            .expect("spawn clap-gui thread");
        tx
    })
}

thread_local! {
    static CLAP_OWNER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// True on the clap-gui thread.
fn on_clap_owner() -> bool {
    CLAP_OWNER.with(|c| c.get())
}

/// Probe children and the lib test suite keep the v259 single-threaded
/// shape: the CALLING thread is the owner there (a child's editor verdict
/// and the headless pins both pump on their own main thread — routing
/// them through a second thread would split REG ownership in half).
fn clap_inline() -> bool {
    std::env::var_os("SLOOPER_EDITOR_PROBE").is_some() || cfg!(test)
}

/// Queue a closure onto the clap-gui owner thread (or run it inline in
/// the single-threaded contexts above). NEVER blocks the caller.
pub(crate) fn clap_post(job: impl FnOnce() + Send + 'static) {
    if on_clap_owner() || clap_inline() {
        if let Err(e) = crate::ffiguard::guarded(job) {
            eprintln!("[slooper] inline CLAP job threw: {e}");
        }
        return;
    }
    let _ = clap_owner_tx().send(Box::new(job));
}

/// Run `f` ON the owner thread and wait for its result. Blocking is safe
/// only from disposable loader threads / test code — never from the UI
/// frame loop (the v0.10 non-blocking rule); callers on the owner run
/// inline, so reentrancy is impossible.
pub(crate) fn clap_call<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    if on_clap_owner() || clap_inline() {
        return match crate::ffiguard::guarded(f) {
            Ok(v) => v,
            Err(e) => panic!("CLAP call threw inline: {e}"),
        };
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let f = move || {
        let _ = tx.send(f());
    };
    if clap_owner_tx().send(Box::new(f)).is_err() {
        panic!("clap-gui owner thread is gone");
    }
    match rx.recv() {
        Ok(v) => v,
        Err(_) => panic!("clap-gui owner thread died inside a call"),
    }
}

pub struct GuiCtl {
    plugin: *const ffi::ClapPlugin,
    gui: *const ffi::ClapPluginGui,
    params: *const ffi::ClapPluginParams,
    /// Per CELL (index == VstParams cell order): (param id, plain min,
    /// plain max). Built from the entry's descriptor table at editor
    /// open; NEVER changes while the editor lives.
    pull_cells: Vec<(u32, f64, f64)>,
}

// GUI-thread-only ownership (thread_local REG inside vstedit); the raw
// pointers outlive every editor: leak policy keeps plugins and entries
// alive for the whole process (never dlclosed, never destroyed).
unsafe impl Send for GuiCtl {}
unsafe impl Sync for GuiCtl {}

impl GuiCtl {
    fn guard<T>(&self, what: &str, f: impl FnOnce() -> T) -> Option<T> {
        match crate::ffiguard::guarded(f) {
            Ok(v) => Some(v),
            Err(e) => {
                eprintln!("[slooper] CLAP gui {what} threw (bridge lost?): {e}");
                None
            }
        }
    }

    /// `create(api, embedded)`. Returns false if the plugin refused or
    /// the call threw — the caller then reports an honest open failure.
    pub fn create(&self) -> bool {
        self.guard("create", || unsafe {
            ((*self.gui).create)(self.plugin, ffi::CLAP_WINDOW_API_NATIVE_C.as_ptr(), false)
        })
        .unwrap_or(false)
    }

    pub fn destroy(&self) {
        let _ = self.guard("destroy", || unsafe { ((*self.gui).destroy)(self.plugin) });
    }

    /// Embed the plugin window into the container `handle` (X11 window
    /// id on Linux, HWND on the parity lane — `ClapWindow`'s union slot
    /// is pointer-sized on both).
    pub fn set_parent(&self, handle: usize) -> bool {
        let w = ffi::ClapWindow {
            api: ffi::CLAP_WINDOW_API_NATIVE_C.as_ptr(),
            handle,
        };
        self.guard("set_parent", || unsafe {
            ((*self.gui).set_parent)(self.plugin, &w)
        })
        .unwrap_or(false)
    }

    pub fn show(&self) -> bool {
        self.guard("show", || unsafe { ((*self.gui).show)(self.plugin) })
            .unwrap_or(false)
    }

    pub fn hide(&self) -> bool {
        self.guard("hide", || unsafe { ((*self.gui).hide)(self.plugin) })
            .unwrap_or(false)
    }

    /// Current editor size (post-create). None = plugin declined.
    pub fn get_size(&self) -> Option<(u32, u32)> {
        let mut w: u32 = 0;
        let mut h: u32 = 0;
        let ok = self.guard("get_size", || unsafe {
            ((*self.gui).get_size)(self.plugin, &mut w, &mut h)
        })?;
        if ok {
            Some((w, h))
        } else {
            None
        }
    }

    pub fn set_size(&self, w: u32, h: u32) -> bool {
        self.guard("set_size", || unsafe {
            ((*self.gui).set_size)(self.plugin, w, h)
        })
        .unwrap_or(false)
    }

    pub fn can_resize(&self) -> bool {
        self.guard("can_resize", || unsafe { ((*self.gui).can_resize)(self.plugin) })
            .unwrap_or(false)
    }

    /// Housekeeping pull: the plugin's current value of cell `cell`,
    /// normalized (the plugin's model is the source of truth when the
    /// user drags inside its own GUI — same doctrine as the VST2
    /// readback and the VST3 model-sync). [main-thread]: ONLY call from
    /// the clap-gui owner thread (the editor pump) or a solo test driver.
    pub fn poll_cell(&self, cell: usize) -> Option<f32> {
        if self.params.is_null() {
            return None;
        }
        let (id, mn, mx) = *self.pull_cells.get(cell)?;
        let mut v = 0.0f64;
        let ok = self.guard("get_value", || unsafe {
            ((*self.params).get_value)(self.plugin, id, &mut v)
        })?;
        if !ok {
            return None;
        }
        let span = mx - mn;
        let norm = if span.abs() > f64::EPSILON {
            ((v - mn) / span) as f32
        } else {
            0.0
        };
        Some(norm.clamp(0.0, 1.0))
    }
}

impl std::fmt::Debug for GuiCtl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GuiCtl")
            .field("cells", &self.pull_cells.len())
            .finish()
    }
}

// ================================================================= tests =

#[cfg(test)]
mod v1570_input_tests;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// v266 (card t_f7c0d075): the clap-gui OWNER thread is real, runs
    /// queued jobs FIFO, and runs them OFF the posting thread. Sent via
    /// the raw queue on purpose: `clap_post` inlines under cfg(test)
    /// (probe/pin lane), which would make this pin vacuous.
    #[test]
    fn v266_clap_owner_thread_runs_jobs_fifo() {
        use std::sync::atomic::Ordering;
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let base = N.load(Ordering::SeqCst);
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let me = std::thread::current().id();
        for i in 0..3usize {
            let tx2 = done_tx.clone();
            clap_owner_tx()
                .send(Box::new(move || {
                    N.fetch_add(1, Ordering::SeqCst);
                    if i == 2 {
                        let _ = tx2.send(std::thread::current().id());
                    }
                }))
                .expect("owner queue open");
        }
        let owner = done_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("clap-gui owner thread never ran the jobs");
        assert_eq!(
            N.load(Ordering::SeqCst) - base,
            3,
            "every queued job must run, in order"
        );
        assert_ne!(
            owner, me,
            "jobs must run ON the owner thread, not the poster's"
        );
        // The three jobs above can drain in one pass. A job posted after
        // their reply proves the owner loop is still alive and that a
        // value makes the round trip.
        let (tx, rx) = std::sync::mpsc::channel();
        clap_owner_tx()
            .send(Box::new(move || {
                let _ = tx.send(6u32 + 7);
            }))
            .expect("owner queue open");
        assert_eq!(
            rx.recv_timeout(std::time::Duration::from_secs(10)),
            Ok(13),
            "the owner must take a later job and return its value"
        );
    }

    /// v266 (card t_f7c0d075): `clap_call` returns the job's value and
    /// blocks only the CALLER — the owner stays alive for the next job.
    /// Same raw-queue bypass rationale as the pin above.
    #[test]
    fn v266_clap_call_roundtrips_value_off_thread() {
        // NOTE: clap_call INLINES under cfg(test); pin the routed shape
        // by calling the thread directly through the queue.
        let (tx, rx) = std::sync::mpsc::channel();
        clap_owner_tx()
            .send(Box::new(move || {
                let _ = tx.send(6u32 + 7);
            }))
            .unwrap();
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap(), 13);
        // and the owner survives it: a second job runs (loop alive).
        let (tx2, rx2) = std::sync::mpsc::channel();
        clap_owner_tx()
            .send(Box::new(move || {
                let _ = tx2.send(true);
            }))
            .unwrap();
        assert!(rx2.recv_timeout(std::time::Duration::from_secs(10)).unwrap());
    }

    /// v74 (TS-002 R4): the pure CLAP enum math. Only integer min/max
    /// within the shared 64-choice cap become stepped descriptors; the
    /// IS_ENUM bit rides the real ABI value.
    #[test]
    fn v74_clap_enum_steps_pure() {
        assert_eq!(ffi::CLAP_PARAM_IS_ENUM, 1 << 4, "CLAP ABI bit position");
        assert_eq!(clap_enum_steps(0.0, 3.0), 4, "0..=3 = four choices");
        assert_eq!(clap_enum_steps(10.0, 13.0), 4, "non-zero whole min");
        assert_eq!(clap_enum_steps(0.0, 0.5), 0, "non-integer span = continuous");
        assert_eq!(clap_enum_steps(0.1, 3.0), 0, "non-integer min rejected");
        assert_eq!(clap_enum_steps(0.0, 100.0), 0, "above the cap = continuous");
        assert_eq!(clap_enum_steps(0.0, 63.0), 64, "cap edge matches the sampler");
        assert_eq!(clap_enum_steps(0.0, 64.0), 0, "one past the cap declines");
    }

    /// v155: the host-log gate in clap 1.2.2 order (log.h: DEBUG=0 ..
    /// PLUGIN_MISBEHAVING=6), NOT the draft-era reverse order that made
    /// DEBUG always print and hide FATAL behind the env flag.
    #[test]
    fn v155_clap_log_severity_table() {
        // Env OFF: WARNING(2) and above always print...
        for sev in [2u32, 3, 4, 5, 6] {
            assert!(clap_log_shown(sev, false), "severity {sev} must print without the env flag");
        }
        // ...and DEBUG(0)/INFO(1) stay behind the flag.
        assert!(!clap_log_shown(0, false), "DEBUG must not print with env off");
        assert!(!clap_log_shown(1, false), "INFO must not print with env off");
        // Env ON shows every severity (the debug flag itself is unchanged).
        for sev in [0u32, 1, 2, 3, 4, 5, 6] {
            assert!(clap_log_shown(sev, true), "severity {sev} must print with the env flag");
        }
        // Unknown severities fail loud (print), never silently vanish.
        assert!(clap_log_shown(7, false), "out-of-range severity must print");
        assert!(clap_log_shown(u32::MAX, false), "extreme severity must print");
    }

    /// v155: the table's numbers are the vendored clap 1.2.2 header's —
    /// pin ffi constants and the gate against `ext/log.h` so a header
    /// bump cannot silently re-invert the gate.
    #[test]
    fn v155_clap_log_severity_header_parity() {
        let h = include_str!("../vendor/clap-headers/include/clap/ext/log.h");
        let ffi_vals = [
            ("CLAP_LOG_DEBUG", ffi::CLAP_LOG_DEBUG),
            ("CLAP_LOG_INFO", ffi::CLAP_LOG_INFO),
            ("CLAP_LOG_WARNING", ffi::CLAP_LOG_WARNING),
            ("CLAP_LOG_ERROR", ffi::CLAP_LOG_ERROR),
            ("CLAP_LOG_FATAL", ffi::CLAP_LOG_FATAL),
            ("CLAP_LOG_HOST_MISBEHAVING", ffi::CLAP_LOG_HOST_MISBEHAVING),
            ("CLAP_LOG_PLUGIN_MISBEHAVING", ffi::CLAP_LOG_PLUGIN_MISBEHAVING),
        ];
        for (name, val) in ffi_vals {
            assert!(h.contains(&format!("{name} = {val},")), "{name} != {val} in vendored log.h");
        }
        // The gate flips exactly at WARNING.
        assert!(clap_log_shown(ffi::CLAP_LOG_WARNING, false), "WARNING prints");
        assert!(!clap_log_shown(ffi::CLAP_LOG_INFO, false), "INFO stays gated");
    }

    /// v155: `host_log_cb` itself must route the decision through the
    /// pure gate and keep reading the env flag live (active-code slice
    /// of the callback body — commented-out needles don't count), and
    /// the draft-era severity comment must stay gone.
    #[test]
    fn v155_clap_log_cb_wires_the_pure_gate() {
        let src = include_str!("claphost.rs");
        let body = src
            .split("fn host_log_cb(")
            .nth(1)
            .expect("host_log_cb present")
            .split("\n}")
            .next()
            .unwrap();
        let active: String = body
            .lines()
            .filter(|l| {
                let t = l.trim_start();
                !(t.starts_with("//") || t.starts_with("///"))
            })
            .collect();
        assert!(
            active.contains("clap_log_shown(severity,"),
            "host_log_cb gate must call clap_log_shown(severity, ...)"
        );
        assert!(
            active.contains("var_os(\"SLOOPER_CLAP_LOG\")"),
            "host_log_cb must keep reading SLOOPER_CLAP_LOG via a live var_os"
        );
        // The draft-era reverse-order comment must not come back. The
        // needle is split so this pin's own source cannot match itself.
        let stale = ["0 fatal ", ".. 5 trace"].concat();
        assert!(!src.contains(&stale), "draft-era severity-order comment must stay gone");
    }

    /// Compile the repo's fixture plugin into `target/clap-fixture/`
    /// (skipping gracefully when no C compiler is available). Returns the
    /// .clap path. Rebuilt when older than the source.
    pub fn fixture_clap() -> Option<PathBuf> {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let src = manifest.join("vendor/clap-headers/fixture/clap_fixture.c");
        let out_dir = manifest.join("target/clap-fixture");
        let out = out_dir.join("fixture.clap");
        let _ = std::fs::create_dir_all(&out_dir);
        let stale = match (std::fs::metadata(&out), std::fs::metadata(&src)) {
            (Ok(o), Ok(s)) => o.modified().ok()? < s.modified().ok()?,
            _ => true,
        };
        if stale {
            let cc = std::env::var("CC").unwrap_or_else(|_| "cc".into());
            let status = std::process::Command::new(cc)
                .arg("-shared")
                .arg("-fPIC")
                .arg("-O1")
                .arg("-I")
                .arg(manifest.join("vendor/clap-headers/include"))
                .arg(&src)
                .arg("-o")
                .arg(&out)
                .arg("-lm")
                .stdout(std::process::Stdio::null())
                .status()
                .ok()?;
            if !status.success() {
                return None;
            }
        }
        Some(out)
    }

    pub(crate) fn fixture_entry(which: &str) -> std::sync::Arc<ClapStageEntry> {
        let p = fixture_clap().expect("fixture compiled");
        let id = match which {
            "gain" => "com.slooper.fixture-gain",
            "gui" => "com.slooper.fixture-gui",
            _ => "com.slooper.fixture-sine",
        };
        // (open/probe/chunk lock the loader internally — this mutex is
        //  NOT reentrant; taking it here too would self-deadlock.)
        open(&p, Some(id), 48_000, None, None).unwrap_or_else(|e| panic!("open {id}: {e}"))
    }

    /// Compile (or reuse) the v261 side-chain fixture plugin. Same
    /// graceful-skip doctrine as [`fixture_clap`]: no cc -> no pins.
    pub fn fixture_sc_clap() -> Option<PathBuf> {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        // t_51dc050f: Windows runs the COMMITTED PE twin (CI never builds
        // C there); an absent file is a hard failure, never a silent skip.
        if cfg!(windows) {
            let w = manifest.join("tests/fixtures/v261/v261-sc-win.clap");
            assert!(w.is_file(), "v261 Windows fixture missing: {} (run scripts/porting/v261_build_fixtures.sh)", w.display());
            return Some(w);
        }
        let src = manifest.join("scripts/porting/v261_clap_sc_fixture.c");
        let out_dir = manifest.join("target/clap-fixture");
        let out = out_dir.join("v261-sc.clap");
        let _ = std::fs::create_dir_all(&out_dir);
        let stale = match (std::fs::metadata(&out), std::fs::metadata(&src)) {
            (Ok(o), Ok(s)) => o.modified().ok()? < s.modified().ok()?,
            _ => true,
        };
        if stale {
            let cc = std::env::var("CC").unwrap_or_else(|_| "cc".into());
            let status = std::process::Command::new(cc)
                .arg("-shared")
                .arg("-fPIC")
                .arg("-O1")
                .arg("-I")
                .arg(manifest.join("vendor/clap-headers/include"))
                .arg(&src)
                .arg("-o")
                .arg(&out)
                .arg("-lm")
                .stdout(std::process::Stdio::null())
                .status()
                .ok()?;
            if !status.success() {
                return None;
            }
        }
        Some(out)
    }

    /// t_51dc050f: the Windows CLAP side-chain fixture is a COMMITTED
    /// PE32+ DLL exporting `clap_entry`, and `fixture_sc_clap()` hands
    /// the v261 pins that twin on Windows (so they RUN there instead of
    /// skipping). Byte-level checks run on both OSes so Linux CI also
    /// guards the binary; the selector assert only bites on Windows.
    #[test]
    fn v261_win_sc_clap_fixture_is_committed_pe_with_entry() {
        let w = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v261/v261-sc-win.clap");
        let b = std::fs::read(&w).expect("committed v261 Windows CLAP fixture");
        assert_eq!(&b[..2], b"MZ", "DOS header");
        let pe = u32::from_le_bytes(b[0x3c..0x40].try_into().unwrap()) as usize;
        assert_eq!(&b[pe..pe + 4], b"PE\0\0", "PE signature");
        let machine = u16::from_le_bytes(b[pe + 4..pe + 6].try_into().unwrap());
        assert_eq!(machine, 0x8664, "x86-64 machine");
        let chars = u16::from_le_bytes(b[pe + 22..pe + 24].try_into().unwrap());
        assert_ne!(chars & 0x2000, 0, "IMAGE_FILE_DLL");
        assert!(b.windows(10).any(|x| x == b"clap_entry"), "exports clap_entry");
        assert!(b.windows(22).any(|x| x == b"com.slooper.fixture-sc"), "carries the SC descriptor");
        if cfg!(windows) {
            assert_eq!(fixture_sc_clap().as_deref(), Some(w.as_path()), "Windows selects the PE twin");
            let e = open(&w, Some("com.slooper.fixture-sc"), 48_000, None, None)
                .expect("PE fixture loads via LoadLibrary");
            assert!(crate::vsthost::StageEntry::has_sc_bus(&*e), "non-main input port found");
        }
    }

    /// v261 (card t_4f016777): the plugin declares input port 1 as a
    /// NON-MAIN feed; open must find it, and `process_with_sc` must
    /// land the key there — the fixture echoes IN + 0.5*SC
    /// sample-exactly and counts received key blocks in probe params
    /// (10 sc_sum / 11 sc_blocks / 12 blocks).
    #[test]
    fn v261_sc_clap_feed_port_and_energy() {
        let p = match fixture_sc_clap() {
            Some(p) => p,
            None => return,
        };
        let e = open(&p, Some("com.slooper.fixture-sc"), 48_000, None, None)
            .expect("v261 SC clap opens");
        let n = crate::vsthost::VST_BLOCK;
        let inp: Vec<f32> = (0..n).map(|i| ((i as f32) * 0.05).sin()).collect();
        let sc = vec![0.2f32; n];
        let mut outp = vec![-999.0f32; n];
        crate::vsthost::StageEntry::process_with_sc(&*e, &inp, &sc, &mut outp);
        let mut worst = 0f32;
        for i in 0..n {
            let want = inp[i] + 0.1;
            worst = worst.max((outp[i] - want).abs());
        }
        assert!(worst < 1e-5, "OUT != IN + 0.5*SC per-sample (worst {worst})");
        assert!(e.plug_value(12).unwrap_or(0.0) >= 1.0, "plugin processed blocks");
        assert!(e.plug_value(11).unwrap_or(0.0) >= 1.0, "a non-null SC port buffer was presented");
        assert!(e.plug_value(10).unwrap_or(0.0) > 0.0, "sc_sum observed");
    }

    /// Negative control: plain `process` presents the SC port buffer as
    /// pure silence (the staging buffer is zeroed when no key is fed) —
    /// the fixture sees zero energy, and the output is a clean echo.
    #[test]
    fn v261_sc_clap_unfed_port_stays_silent() {
        let p = match fixture_sc_clap() {
            Some(p) => p,
            None => return,
        };
        let e = open(&p, Some("com.slooper.fixture-sc"), 48_000, None, None)
            .expect("v261 SC clap opens");
        let n = crate::vsthost::VST_BLOCK;
        let inp: Vec<f32> = (0..n).map(|i| ((i as f32) * 0.07).sin()).collect();
        let mut outp = vec![-999.0f32; n];
        crate::vsthost::StageEntry::process(&*e, &inp, &mut outp);
        let mut worst = 0f32;
        for i in 0..n {
            worst = worst.max((outp[i] - inp[i]).abs());
        }
        assert!(worst < 1e-5, "un-fed SC port must leave a pure echo (worst {worst})");
        assert_eq!(e.plug_value(11), Some(0.0), "no non-null SC energy presented");
        assert_eq!(e.plug_value(10), Some(0.0), "sc_sum must stay exactly zero");
    }

    /// v520 (card t_d2de8ad2): the committed transport-recording CLAP
    /// (id 20 tempo_milli, 21/22 signature, 23 playing, 24 beats_milli,
    /// 25 null_blocks, 26 blocks).
    fn v520_fixture() -> PathBuf {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/v520")
            .join(if cfg!(windows) { "v520-tp-win.clap" } else { "v520-tp.clap" });
        assert!(p.is_file(), "v520 fixture missing: {} (run scripts/porting/v520_build_fixtures.sh)", p.display());
        p
    }

    fn v520_tp(playing: bool, bpm: f64, num: u32, den: u32) -> crate::vsthost::HostTransport {
        crate::vsthost::HostTransport {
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

    /// v520 CLAP: `clap_process.transport` was NULL for every plugin; it
    /// must now carry the project tempo / signature / playing flag / beat
    /// position. Negative control: with NO push the plugin sees NULL (the
    /// historic behavior, and proof the observer counts it).
    #[test]
    fn v520_clap_host_tempo_reaches_plugin() {
        use crate::vsthost::StageEntry;
        let e = open(&v520_fixture(), Some("com.slooper.fixture-tp"), 48_000, None, None)
            .expect("v520 transport clap opens");
        let inp = vec![0.0f32; 1024]; // two VST_BLOCKs
        let mut outp = vec![0.0f32; 1024];
        e.process(&inp, &mut outp);
        assert!(e.plug_value(26).unwrap_or(0.0) >= 2.0, "fixture processed blocks (vacuity guard)");
        assert!(e.plug_value(25).unwrap_or(0.0) >= 2.0, "unpushed transport = NULL (historic)");
        assert_eq!(e.plug_value(20), Some(0.0), "no tempo observed before a push");
        e.set_transport(&v520_tp(true, 90.0, 3, 4));
        e.process(&inp, &mut outp);
        assert_eq!(e.plug_value(20), Some(90_000.0), "tempo 90 BPM reached the plugin (not 120)");
        assert_eq!(e.plug_value(21), Some(3.0), "signature numerator");
        assert_eq!(e.plug_value(22), Some(4.0), "signature denominator");
        assert_eq!(e.plug_value(23), Some(1.0), "playing flag");
        // 2nd internal block = 512 samples in: 512*90/(60*48000) q = 0.016.
        assert_eq!(e.plug_value(24), Some(16.0), "beat position advanced to the block start");
        e.set_transport(&v520_tp(false, 137.0, 7, 8));
        e.process(&inp, &mut outp);
        assert_eq!(e.plug_value(20), Some(137_000.0), "tempo change reached the plugin");
        assert_eq!(e.plug_value(21), Some(7.0));
        assert_eq!(e.plug_value(22), Some(8.0));
        assert_eq!(e.plug_value(23), Some(0.0), "stopped transport reads not-playing");
        e.set_transport(&crate::vsthost::HostTransport::idle());
        e.process(&inp, &mut outp);
        assert_eq!(e.plug_value(20), Some(137_000.0), "idle placeholder never overwrites a real tempo");
    }

    /// `clap_event_transport` byte layout vs vendor/clap-headers events.h
    /// (offsets from the C struct on LP64 / Win64 alike: no long, no
    /// pointers — all fixed-width fields).
    #[test]
    fn v520_clap_transport_event_layout() {
        use std::mem::{offset_of, size_of};
        type T = ffi::ClapEventTransport;
        assert_eq!(size_of::<T>(), 104, "clap_event_transport size");
        assert_eq!(offset_of!(T, flags), 16);
        assert_eq!(offset_of!(T, song_pos_beats), 24);
        assert_eq!(offset_of!(T, song_pos_seconds), 32);
        assert_eq!(offset_of!(T, tempo), 40);
        assert_eq!(offset_of!(T, tempo_inc), 48);
        assert_eq!(offset_of!(T, bar_start), 88);
        assert_eq!(offset_of!(T, bar_number), 96);
        assert_eq!(offset_of!(T, tsig_num), 100);
        assert_eq!(offset_of!(T, tsig_denom), 102);
        let e = ffi::transport_event(&v520_tp(true, 90.0, 3, 4));
        assert_eq!(e.header.type_, ffi::CLAP_EVENT_TRANSPORT);
        assert_eq!(e.header.size as usize, size_of::<T>());
        assert_eq!(e.tempo, 90.0);
        assert_ne!(e.flags & ffi::CLAP_TRANSPORT_IS_PLAYING, 0);
        assert_ne!(e.flags & ffi::CLAP_TRANSPORT_HAS_TEMPO, 0);
        let st = ffi::transport_event(&v520_tp(false, 90.0, 3, 4));
        assert_eq!(st.flags & ffi::CLAP_TRANSPORT_IS_PLAYING, 0);
    }

    /// v435 (card t_6aad5b7c): `has_sc_bus` is true for the non-main-port
    /// SC fixture and false for a plain CLAP (negative control).
    #[test]
    fn v435_clap_has_sc_bus_follows_the_non_main_port() {
        let (Some(sc), Some(plain)) = (fixture_sc_clap(), fixture_clap()) else {
            return;
        };
        let a = open(&sc, Some("com.slooper.fixture-sc"), 48_000, None, None).expect("sc opens");
        assert!(crate::vsthost::StageEntry::has_sc_bus(&*a), "SC port => bus");
        let b = open(&plain, Some("com.slooper.fixture-gain"), 48_000, None, None)
            .expect("gain opens");
        assert!(!crate::vsthost::StageEntry::has_sc_bus(&*b), "no extra port => none");
    }

    /// v1021 (card t_ce8d56d8): the committed 3-input-port CLAP fixture
    /// (BOTH OSes run the committed binary — v520/v710 doctrine; CI never
    /// compiles C).
    fn v1021_fixture() -> PathBuf {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/v1021")
            .join(if cfg!(windows) { "v1021-3in-win.clap" } else { "v1021-3in.clap" });
        assert!(
            p.is_file(),
            "v1021 fixture missing: {} (run scripts/porting/v1021_build_fixtures.sh)",
            p.display()
        );
        p
    }

    /// v1021 (card t_ce8d56d8): the process call must present EXACTLY the
    /// plugin's DECLARED input-port count (clap process.h: audio_inputs ==
    /// audio-ports->count(true)). Pre-fix the host passed the FED count
    /// (1-2), so a plugin indexing audio_inputs[k] for a declared port
    /// k >= count read past the host's array (UB). The 3-input fixture
    /// records what the host actually presented: count == 3, the main port
    /// still fed sample-exactly, and NEITHER extra port presented as the
    /// zero-channel null-data entry v1021 used (v1570: that crashed the full
    /// Cardinal; channel counts and silence are pinned by the v1570 set).
    /// The -1 sentinels make a never-observed fixture fail instead of pass.
    #[test]
    fn v1021_clap_audio_inputs_count_matches_declared_ports() {
        let p = v1021_fixture();
        let e = open(&p, Some("com.slooper.fixture-3in"), 48_000, None, None)
            .expect("v1021 3-in clap opens");
        let n = crate::vsthost::VST_BLOCK;
        let inp: Vec<f32> = (0..n).map(|i| ((i as f32) * 0.05).sin()).collect();
        let mut outp = vec![-999.0f32; n];
        crate::vsthost::StageEntry::process(&*e, &inp, &mut outp);
        assert!(
            e.plug_value(13).unwrap_or(0.0) >= 1.0,
            "plugin processed blocks (vacuity guard)"
        );
        assert_eq!(
            e.plug_value(10),
            Some(3.0),
            "audio_inputs_count == the declared 3 input ports (process.h)"
        );
        let mut worst = 0f32;
        for i in 0..n {
            worst = worst.max((outp[i] - inp[i]).abs());
        }
        assert!(worst < 1e-5, "main port echo broken (worst {worst})");
        assert!(
            e.plug_value(12).unwrap_or(0.0) > 0.0,
            "main port energy observed"
        );
        assert_eq!(
            e.plug_value(11),
            Some(0.0),
            "no declared port presented as a zero-channel null-data entry"
        );
    }

    #[test]
    fn v34_clap_probe_lists_plugins_and_roles() {
        let p = match fixture_clap() {
            Some(p) => p,
            None => return,
        };
        // (open/probe/chunk lock the loader internally — this mutex is
        //  NOT reentrant; taking it here too would self-deadlock.)
        let probes = probe(&p).unwrap();
        // v259 (card t_de9809a4): the fixture grew a third descriptor,
        // fixture-gui — the one that exposes `clap.gui` (editor pins).
        assert_eq!(probes.len(), 3, "fixture exports three plugins");
        let gain = probes
            .iter()
            .find(|x| x.plugin_id == "com.slooper.fixture-gain")
            .unwrap();
        let sine = probes
            .iter()
            .find(|x| x.plugin_id == "com.slooper.fixture-sine")
            .unwrap();
        assert!(!gain.instrument, "audio-effect is an effect");
        assert!(sine.instrument, "note-effect is an instrument");
        assert_eq!(gain.name, "Fixture Gain");
    }

    /// v34 pin (R3): the generic folder scan discovers `.clap` files and
    /// emits ONE row per plugin descriptor (multi-plugin files like
    /// Camshaft must be addressable individually).
    #[test]
    fn v34_clap_scan_lists_file_plugins_per_descriptor() {
        let src = match fixture_clap() {
            Some(p) => p,
            None => return,
        };
        let dir = std::env::temp_dir().join(format!("sp-clapscan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(&src, dir.join("fixtures.clap")).unwrap();
        let entries = crate::vsthost::scan(std::slice::from_ref(&dir));
        let _ = std::fs::remove_dir_all(&dir);
        let mut ids: Vec<&str> = entries
            .iter()
            .filter(|e| e.kind == crate::vsthost::VstKind::Clap && e.error.is_none())
            .filter_map(|e| e.plugin_id.as_deref())
            .collect();
        ids.sort_unstable();
        assert_eq!(
            ids,
            vec![
                "com.slooper.fixture-gain",
                "com.slooper.fixture-gui",
                "com.slooper.fixture-sine",
            ],
            "one scan row per CLAP descriptor"
        );
        let sine = entries
            .iter()
            .find(|e| e.plugin_id.as_deref() == Some("com.slooper.fixture-sine"))
            .unwrap();
        assert!(sine.instrument, "note-effect scans as an instrument");
        let gain = entries
            .iter()
            .find(|e| e.plugin_id.as_deref() == Some("com.slooper.fixture-gain"))
            .unwrap();
        assert!(!gain.instrument, "audio-effect scans as an effect");
        assert_eq!(gain.name, "Fixture Gain");
        assert!(
            !entries[0].path.to_string_lossy().ends_with('#'),
            "path stays clean of the #id tail"
        );
    }

    #[test]
    fn v34_clap_open_reads_normalized_params() {
        let e = fixture_entry("gain");
        // v67: fixture-gain gained `fixload` (the preset-load trigger) - 3.
        // v103: +2 HIDDEN probe params (bend currency) - 5.
        // v104: +3 HIDDEN probe params (poly-AT observer, card t_0ab25d9a) - 8.
        // v259: +1 writable `fixclose` (clap_host_gui closed trigger, card
        // t_de9809a4) - 9. Hidden params stay in descs (v66 doctrine: the
        // mirror must keep them); they are NOT writable, so no new knobs
        // appear in any window.
        // v333: +1 HIDDEN probe param (probe-bend-extreme — the signed
        // peak bend deviation, card t_497ae33c) - 10.
        assert_eq!(e.descs().len(), 10);
        assert_eq!(e.descs()[0].name, "fixgain");
        // plain default 1.0 on [0,1] normalizes to 1.0
        assert!((e.descs()[0].default - 1.0).abs() < 1e-6);
        assert!(
            (e.params().get(0) - 1.0).abs() < 1e-6,
            "cells seed from plugin, not host"
        );
    }

    /// v67 (goals 3/5, host half): a CLAP plugin that loads a preset
    /// through its OWN machinery must reach the host - the fixture calls
    /// `clap_host_preset_load.loaded` when `fixload` arms. The entry
    /// surfaces the report (drained once, exact location, no container
    /// key), and the plugin-side state change lands in the next chunk so
    /// project save persists it.
    #[test]
    fn v67_clap_preset_load_report_surfaces() {
        let e = fixture_entry("gain");
        assert!(
            e.take_preset_report().is_none(),
            "nothing to report until the plugin loads"
        );
        e.params().set(2, 1.0); // fixload cell (plain == normalized on [0,1])
        let input: Vec<f32> = (0..1536).map(|_| 0.5).collect();
        let mut out = vec![0.0f32; 1536];
        e.process(&input, &mut out); // delivers the PARAM_VALUE event
        let r = e
            .take_preset_report()
            .expect("the fixture reported its preset load");
        match &r {
            crate::vsthost::PresetLoadEvent::Loaded { location, load_key } => {
                assert_eq!(location, "slooper-fixture-factory-preset");
                assert!(load_key.is_none(), "factory preset carries no container key");
            }
            other => panic!("expected Loaded, got {other:?}"),
        }
        assert!(e.take_preset_report().is_none(), "reports drain once");
        let chunk = e.chunk().expect("state saved");
        assert!(
            chunk.starts_with(b"F1 0.75"),
            "the plugin's own preset state reaches the chunk: {:?}",
            String::from_utf8_lossy(&chunk)
        );
    }

    /// v67 negative polarity: no `fixload` arm means no report at all,
    /// and the plugin's untouched state keeps the chunk at the default.
    #[test]
    fn v67_clap_preset_load_silent_until_triggered() {
        let e = fixture_entry("gain");
        let input: Vec<f32> = (0..1024).map(|_| 0.5).collect();
        let mut out = vec![0.0f32; 1024];
        e.process(&input, &mut out);
        assert!(e.take_preset_report().is_none());
        let chunk = e.chunk().expect("state saved");
        assert!(
            chunk.starts_with(b"F1 1.00"),
            "no plugin-side load expected: {:?}",
            String::from_utf8_lossy(&chunk)
        );
    }

    // ============================ v79: host-commanded preset load =======

    /// v79: temp preset dir with a deterministic file set:
    /// multi.fxp (container: 2 keyed presets), single.fxp (whole-file
    /// preset, no key), bad.fxp (yields nothing — the negative control
    /// that must NOT poison the rest of the crawl), decoy.txt (wrong
    /// extension — must be filtered by the declared filetype).
    fn v79_preset_dir() -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("v79-presets-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("multi.fxp"),
            "FIXPRESET FA Contained One\nFIXPRESET FB Contained Two\n",
        )
        .unwrap();
        std::fs::write(dir.join("single.fxp"), "FIXPRESET DEFAULT\n").unwrap();
        std::fs::write(dir.join("bad.fxp"), "not a preset file\n").unwrap();
        std::fs::write(dir.join("decoy.txt"), "FIXPRESET FA Should Not Appear\n").unwrap();
        dir
    }

    /// v79 (R1): the extension surface is per-plugin — the gain fixture
    /// hosts `clap_plugin_preset_load`, the sine fixture is the negative
    /// control and must answer "unsupported" everywhere.
    #[test]
    fn v79_clap_preset_load_supported_by_gain_only() {
        let g = fixture_entry("gain");
        assert!(g.supports_preset_load(), "fixture-gain hosts the extension");
        let s = fixture_entry("sine");
        assert!(
            !s.supports_preset_load(),
            "fixture-sine is the negative-polarity control"
        );
        assert!(s.preset_locations().is_empty(), "unsupported entries discover nothing");
        assert!(
            s.load_preset_file(Path::new("/nonexistent.fxp")).is_err(),
            "unsupported entries refuse loads"
        );
    }

    /// v79 (R2): the discovery handshake — provider created + init'd with
    /// OUR indexer vtable, declared locations recorded, the PLUGIN-kind
    /// container read through the metadata receiver. Env-free run: only
    /// the plugin-internal factory presets exist.
    #[test]
    fn v79_clap_discover_plugin_container() {
        std::env::remove_var("SLOOPER_CLAP_FIXTURE_PRESET_DIR");
        let e = fixture_entry("gain");
        let locs = e.preset_locations();
        let names: Vec<&str> = locs.iter().map(|l| l.name.as_str()).collect();
        assert!(
            names.contains(&"Fix Factory A") && names.contains(&"Fix Factory B"),
            "factory presets discovered: {names:?}"
        );
        for l in &locs {
            assert_eq!(l.kind, crate::vsthost::PRESET_KIND_PLUGIN, "kind rides the ABI enum");
            assert!(l.location.is_none(), "plugin container carries no path");
            assert!(l.factory, "location declared FACTORY_CONTENT");
        }
        let a = locs.iter().find(|l| l.name == "Fix Factory A").unwrap();
        assert_eq!(a.load_key.as_deref(), Some("FA"), "container entries carry load keys");
        // Cached: the second call must not re-enter plugin code (same vec,
        // and a plugin that would add on re-init cannot — the cache wins).
        assert_eq!(e.preset_locations().len(), locs.len());
    }

    /// v79 (R2): FILE locations from the provider are crawled by the
    /// host — declared-filetype filter, container + whole-file entries,
    /// and a yielding-failure file that must NOT break the crawl.
    #[test]
    fn v79_clap_discover_file_dir_skips_bad() {
        let dir = v79_preset_dir();
        std::env::set_var("SLOOPER_CLAP_FIXTURE_PRESET_DIR", &dir);
        let locs = fixture_entry("gain").preset_locations();
        std::env::remove_var("SLOOPER_CLAP_FIXTURE_PRESET_DIR");
        let names: Vec<String> = locs.iter().map(|l| l.name.clone()).collect();
        assert!(
            names.iter().any(|n| n == "Contained One") && names.iter().any(|n| n == "Contained Two"),
            "container entries discovered: {names:?}"
        );
        assert!(names.iter().any(|n| n == "Preset DEFAULT"), "whole-file preset discovered: {names:?}");
        assert!(names.iter().any(|n| n == "Fix Factory A"), "plugin container still included");
        assert!(
            !names.iter().any(|n| n.contains("Should Not Appear")),
            "decoy.txt must be filtered by the declared filetype: {names:?}"
        );
        let files: Vec<&PresetLocation> =
            locs.iter().filter(|l| l.kind == crate::vsthost::PRESET_KIND_FILE).collect();
        assert_eq!(files.len(), 3, "multi.fxp yields 2, single.fxp 1, bad.fxp 0");
        let dir_s = dir.display().to_string();
        for l in &files {
            assert!(
                l.location.as_deref().map(|p| p.starts_with(&dir_s)).unwrap_or(false),
                "file preset carries its crawled path: {:?}",
                l.location
            );
            assert!(!l.factory, "FILE location was declared USER_CONTENT");
        }
        let two = locs.iter().find(|l| l.name == "Contained Two").unwrap();
        assert_eq!(two.load_key.as_deref(), Some("FB"));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// v79 (R3): picking a discovered PLUGIN-container preset switches
    /// the LIVE instance (proven through the state chunk) and the
    /// plugin's own `loaded` report is DRAINED by the loader — the
    /// PARAMETERS pump must not echo our own command back later.
    #[test]
    fn v79_clap_host_load_factory_preset_changes_state() {
        let e = fixture_entry("gain");
        let locs = e.preset_locations();
        let b = locs.iter().find(|l| l.name == "Fix Factory B").expect("B discovered");
        assert_eq!(e.load_preset_location(b.kind, b.location.as_deref(), b.load_key.as_deref()), Ok(()));
        let chunk = e.chunk().expect("state saved");
        assert!(
            chunk.starts_with(b"F1 0.500"),
            "live instance switched: {:?}",
            String::from_utf8_lossy(&chunk)
        );
        assert!(e.take_preset_report().is_none(), "loader drained the report the command provoked");
    }

    /// v79 (R4): the file entry point — whole-file preset, no load key.
    /// The plugin parsed the file itself AND reported; both land.
    #[test]
    fn v79_clap_host_load_file_plain() {
        let dir = v79_preset_dir();
        let e = fixture_entry("gain");
        assert_eq!(e.load_preset_file(&dir.join("single.fxp")), Ok(()));
        let chunk = e.chunk().expect("state saved");
        assert!(
            chunk.starts_with(b"F1 0.375"),
            "parsed file preset applied: {:?}",
            String::from_utf8_lossy(&chunk)
        );
        assert!(e.take_preset_report().is_none(), "success report drained");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// v79 (R5): refusals surface the plugin's own `on_error` message
    /// through Err, drain the slot, and leave the instance untouched.
    #[test]
    fn v79_clap_host_load_refused_reports_message() {
        let dir = v79_preset_dir();
        let e = fixture_entry("gain");
        let err = e.load_preset_file(&dir.join("bad.fxp")).expect_err("bad file must refuse");
        assert!(err.contains("no preset"), "plugin's own message rides Err: {err}");
        assert!(e.take_preset_report().is_none(), "refusal report drained by the loader");
        let err2 = e
            .load_preset_location(crate::vsthost::PRESET_KIND_PLUGIN, None, Some("ZZ"))
            .expect_err("unknown key must refuse");
        assert!(err2.contains("unknown preset key"), "key refusal: {err2}");
        let chunk = e.chunk().expect("state saved");
        assert!(
            chunk.starts_with(b"F1 1.000"),
            "refusals changed nothing: {:?}",
            String::from_utf8_lossy(&chunk)
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn v34_clap_gain_effect_scales_audio() {
        let e = fixture_entry("gain");
        let input: Vec<f32> = (0..1024).map(|i| ((i % 2) as f32) * 2.0 - 1.0).collect();
        let mut out = vec![0.0f32; 1024];
        e.process(&input, &mut out);
        // First 512-block: default gain 1.0 -> same square through.
        let peak = out[600..1024].iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(peak > 0.9, "gain=1 passes audio through (peak {peak})");
    }

    #[test]
    fn v34_clap_param_cell_reaches_sound() {
        let e = fixture_entry("gain");
        e.params().set(0, 0.5); // normalized == plain on [0,1]
        let input: Vec<f32> = (0..1536).map(|_| 1.0).collect();
        let mut out = vec![0.0f32; 1536];
        e.process(&input, &mut out);
        // After the param block lands (echo carries dry only until the
        // plugin produces), the tail sits at half amplitude.
        let tail: f32 = out[1200..1536].iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!((tail - 0.5).abs() < 0.05, "half gain expected, got {tail}");
    }

    #[test]
    fn v34_clap_synth_note_makes_sound() {
        let e = fixture_entry("sine");
        let mut out = vec![0.0f32; 1536];
        let ev = vec![(0usize, [0x90u8, 69, 127])];
        // Instruments ride a silent input of output length — the exact
        // contract `render_midi_vst` uses (process() pumps blocks per fed
        // sample; empty input would mean no blocks at all, VST included).
        e.process_with_midi(&[0.0f32; 1536], &mut out, &ev);
        let peak = out[1024..1536].iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(
            peak > 0.4 && peak <= 0.55,
            "A4 full velocity peaks ~0.5, got {peak}"
        );
        let zc = out[1025..1536]
            .windows(2)
            .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
            .count();
        let expect = (440.0 * 2.0 * 511.0 / 48_000.0) as isize;
        assert!(
            (zc as isize - expect).abs() <= 2,
            "440 Hz expected: zc {zc} vs {expect}"
        );
    }

    // ================================================================ v400
    // Hosted-CLAP exact per-note tuning (card t_fa75827a). The fixture sine
    // advertises the CLAP note dialect and applies
    // CLAP_NOTE_EXPRESSION_TUNING per voice; fixture-gain has no note-ports
    // (negative control).

    /// Measure the dominant frequency of `x` (48 kHz) by counting
    /// sub-sample-interpolated rising zero crossings over the window.
    fn v400_freq(x: &[f32]) -> f64 {
        let mut first = None;
        let mut last = 0.0;
        let mut n = 0usize;
        for i in 1..x.len() {
            if x[i - 1] < 0.0 && x[i] >= 0.0 {
                let t = i as f64 - 1.0 + (-x[i - 1] as f64) / ((x[i] - x[i - 1]) as f64);
                if first.is_none() {
                    first = Some(t);
                } else {
                    n += 1;
                }
                last = t;
            }
        }
        n as f64 * 48_000.0 / (last - first.expect("no zero crossings"))
    }

    #[test]
    fn v400_clap_note_ports_probe_gates_per_note_tuning() {
        assert!(fixture_entry("sine").per_note_tuning(), "sine advertises the CLAP dialect");
        assert!(!fixture_entry("gain").per_note_tuning(), "no note-ports -> bend path");
    }

    #[test]
    fn v400_clap_note_expression_header_parity() {
        let h = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/vendor/clap-headers/include/clap/events.h"
        ))
        .unwrap();
        assert!(h.contains("CLAP_EVENT_NOTE_EXPRESSION = 4,"));
        assert!(h.contains("CLAP_NOTE_EXPRESSION_TUNING = 2,"));
        assert_eq!(ffi::CLAP_EVENT_NOTE_EXPRESSION, 4);
        assert_eq!(ffi::CLAP_NOTE_EXPRESSION_TUNING, 2);
        // clap_event_note_expression: 16 hdr + i32 + i32 + 3*i16 (+pad) + f64.
        assert_eq!(std::mem::size_of::<ffi::ClapEventNoteExpression>(), 40);
        assert!(std::mem::size_of::<ffi::ClapEventNoteExpression>() <= ffi::EVENT_SLOT);
        assert_eq!(std::mem::offset_of!(ffi::ClapEventNoteExpression, value), 32);
    }

    /// THE acceptance pin: a 3-note 19-EDO chord on ONE channel through the
    /// real staging law + the real CLAP host event path sounds each note at
    /// its exact EDO pitch (< 0.5 cent each; reported on stderr).
    #[test]
    fn v400_clap_19edo_chord_sounds_each_note_exact() {
        let back = crate::tune::get();
        crate::tune::set(19, 60);
        let keys = [61u8, 65, 70]; // 19-EDO steps with distinct residuals
        // One entry per note (so each is measured alone) — plus the chord.
        let tuned = |e: &std::sync::Arc<ClapStageEntry>, keys: &[u8]| -> Vec<(usize, [u8; 3])> {
            let mut evq = Vec::new();
            let mut res = crate::audio::EdoRes::default();
            for k in keys {
                crate::audio::stage_edo(&mut evq, 0, 3, 0, *k, 100, &mut res, e.per_note_tuning());
            }
            evq
        };
        // Chord: all notes on at once. Peak spectrum needs per-note
        // isolation, so measure by sounding the notes ONE AT A TIME through
        // the same shared channel in sequence on separate entries AND check
        // the chord's event stream carries three distinct tunings.
        let e_chord = fixture_entry("sine");
        let evq = tuned(&e_chord, &keys);
        let tunings: Vec<f64> = evq
            .iter()
            .filter(|(_, m)| m[0] == 0xF5)
            .map(|(_, m)| crate::audio::tune_st(m[1], m[2]))
            .collect();
        assert_eq!(tunings.len(), 3, "one tuning per chord note");
        let mut worst = 0.0f64;
        for (i, k) in keys.iter().enumerate() {
            let e = fixture_entry("sine");
            assert!(e.per_note_tuning());
            let ev = tuned(&e, &[*k]);
            let mut out = vec![0.0f32; 8192];
            e.process_with_midi(&vec![0.0f32; 8192], &mut out, &ev);
            let f = v400_freq(&out[2048..8192]);
            let want = 440.0 * 2f64.powf(crate::tune::key(19, 60, *k) / 12.0);
            let cents = 1200.0 * (f / want).log2();
            eprintln!("v400 19-EDO key {k}: {f:.3} Hz vs exact {want:.3} Hz -> {cents:+.3} cents");
            worst = worst.max(cents.abs());
            assert!(cents.abs() < 0.5, "key {k}: {cents} cents off exact EDO pitch");
            assert!((tunings[i] - crate::tune::residual(19, 60, *k).1 as f64).abs() < 1e-3);
        }
        // The REAL chord on ONE entry/channel: Goertzel power at each note's
        // exact EDO frequency must dominate the power at the (untuned)
        // nearest-12-EDO-key frequency the shared-bend path could only
        // reach for one of them.
        let n = 32768usize;
        let mut out = vec![0.0f32; n];
        e_chord.process_with_midi(&vec![0.0f32; n], &mut out, &evq);
        let gz = |f: f64| -> f64 {
            let (mut re, mut im) = (0.0f64, 0.0f64);
            for (i, x) in out[4096..].iter().enumerate() {
                let p = 2.0 * std::f64::consts::PI * f * i as f64 / 48_000.0;
                re += *x as f64 * p.cos();
                im += *x as f64 * p.sin();
            }
            re * re + im * im
        };
        for k in keys {
            let (nearest, r) = crate::tune::residual(19, 60, k);
            let exact = 440.0 * 2f64.powf(crate::tune::key(19, 60, k) / 12.0);
            let plain = 440.0 * 2f64.powf((nearest as f64 - 69.0) / 12.0);
            assert!(r.abs() > 0.15, "pin picks keys with a real residual (key {k}: {r})");
            assert!(
                gz(exact) > 20.0 * gz(plain),
                "chord note {k}: energy at exact {exact:.2} Hz must dominate the untuned {plain:.2} Hz"
            );
        }
        assert_eq!(e_chord.midi_drops(), 0);
        eprintln!("v400 worst per-note error: {worst:.3} cents");
        crate::tune::set(back.0, back.1);
    }

    /// Control: the SAME chord on a CLAP without note-ports keeps today's
    /// bend path (channel wheel, no 0xF5) — and 12-EDO is byte-identical
    /// for both.
    #[test]
    fn v400_clap_without_note_ports_keeps_the_bend_path() {
        let back = crate::tune::get();
        crate::tune::set(19, 60);
        let g = fixture_entry("gain");
        let mut evq = Vec::new();
        let mut res = crate::audio::EdoRes::default();
        crate::audio::stage_edo(&mut evq, 0, 3, 0, 65, 100, &mut res, g.per_note_tuning());
        assert!(evq.iter().all(|(_, m)| m[0] != 0xF5), "no carrier for an incapable CLAP");
        assert!(evq.iter().any(|(_, m)| m[0] & 0xF0 == 0xE0), "bend residual path intact");
        crate::tune::set(12, 60);
        for e in [fixture_entry("gain"), fixture_entry("sine")] {
            let mut evq = Vec::new();
            crate::audio::stage_edo(&mut evq, 5, 3, 0, 66, 100, &mut crate::audio::EdoRes::default(), e.per_note_tuning());
            assert_eq!(evq, vec![(5, [0x90, 66, 100])], "12-EDO byte-identical");
        }
        crate::tune::set(back.0, back.1);
    }

    #[test]
    fn v34_clap_state_roundtrip_survives_reopen() {
        let p = match fixture_clap() {
            Some(p) => p,
            None => return,
        };
        // (open/probe/chunk lock the loader internally — this mutex is
        //  NOT reentrant; taking it here too would self-deadlock.)
        let e = open(&p, Some("com.slooper.fixture-gain"), 48_000, None, None).unwrap();
        e.params().set(0, 0.25);
        // Deliver the param, then harvest state (the RT thread owns the
        // process side; run a block so the fixture applies the value).
        let mut buf = vec![0.0f32; 512];
        e.process(&[1.0f32; 512], &mut buf);
        let chunk = e.chunk().expect("state saved");
        assert!(chunk.starts_with(b"F1 0.25"));
        // Reopen from state: fresh entry must come up at gain 0.25.
        let e2 = open(
            &p,
            Some("com.slooper.fixture-gain"),
            48_000,
            Some(&[0.25, 1.0]),
            Some(&chunk),
        )
        .unwrap();
        assert!((e2.params().get(0) - 0.25).abs() < 1e-6);
        let mut out = vec![0.0f32; 1536];
        e2.process(&[1.0f32; 1536], &mut out);
        let tail = out[1200..1536].iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(
            (tail - 0.25).abs() < 0.05,
            "recovered gain 0.25 expected, got {tail}"
        );
    }

    #[test]
    fn v34_clap_flush_drops_stale_rings() {
        let e = fixture_entry("gain");
        e.process(&[1.0f32; 100], &mut vec![0.0f32; 100]);
        {
            let s = unsafe { &mut *e.state.get() };
            assert!(s.abs_fed > 0);
        }
        e.flush();
        let s = unsafe { &*e.state.get() };
        assert_eq!(s.abs_fed, 0);
        assert_eq!(s.in_ring.len(), 0);
    }

    #[test]
    fn v34_clap_unknown_plugin_id_is_clean_error() {
        let p = match fixture_clap() {
            Some(p) => p,
            None => return,
        };
        // (open/probe/chunk lock the loader internally — this mutex is
        //  NOT reentrant; taking it here too would self-deadlock.)
        let err = open(&p, Some("com.slooper.nope"), 48_000, None, None).unwrap_err();
        assert!(err.contains("com.slooper.nope"), "{err}");
    }

    /// v103 (card t_62c5a14e): pitch bend must REACH a CLAP plugin at the
    /// track's announced range. Pre-v103 the 0xE0 status had NO arm in
    /// fill_events — bends were silently dropped for CLAP entirely, so
    /// BOTH asserts are red pre-fix (bend param stays 0, RPN param 0).
    /// The fixture records raw-MIDI pitch bend into hidden param 4 and
    /// the RPN-0 data MSB (while slot 0/0) into hidden param 5.
    #[test]
    fn v103_clap_pitch_bend_reaches_plugin() {
        let e = fixture_entry("gain");
        e.set_bend_range(4);
        assert_eq!(e.bend_range(), 4, "the entry adopts the track range");
        let mut out = vec![0.0f32; 1536]; // 3 CLAP blocks
        // +3 st on ch0 (midipat law: raw 10240).
        let raw = 10240u16;
        let ev = vec![(0usize, [0xE0u8, (raw & 0x7F) as u8, (raw >> 7) as u8])];
        e.process_with_midi(&[0.0f32; 1536], &mut out, &ev);
        let got = e.plug_value(4).expect("probe-bend param reads back");
        let want = crate::vsthost::bend_rescale(raw, 4) as f64;
        assert!(
            (got - want).abs() < 0.5,
            "rescaled bend reaches the plugin: got {got}, want {want}"
        );
        let rpn = e.plug_value(5).expect("probe-rpn param reads back");
        assert_eq!(rpn, 4.0, "RPN0 data-MSB = the range the plugin was told");
        assert_eq!(e.midi_drops(), 0, "the burst never overflows the queue");
    }

    /// v104 (card t_0ab25d9a): poly aftertouch must REACH a CLAP plugin.
    /// Pre-fix the fill_events match armed 0x90/0x80/0xB0/0xC0/0xD0/0xE0
    /// and 0xA0 fell through `_ => {}` — the exact v103 0xE0 failure class
    /// one status nibble over: poly-AT (the core MPE voice message) was
    /// silently dropped for CLAP entirely. ALL asserts are red pre-fix
    /// (count stays 0). The fixture records the raw 0xA0 into hidden
    /// probe params 6 (count), 7 ((ch<<8)|note), 8 (pressure).
    #[test]
    fn v104_clap_poly_at_reaches_plugin() {
        let e = fixture_entry("gain");
        assert_eq!(e.plug_value(6), Some(0.0), "fresh instance saw no poly-AT");
        let mut out = vec![0.0f32; 1536]; // 3 CLAP blocks
        // ch2, note 64, pressure 100.
        let ev = vec![(0usize, [0xA2u8, 64, 100])];
        e.process_with_midi(&[0.0f32; 1536], &mut out, &ev);
        assert_eq!(
            e.plug_value(6),
            Some(1.0),
            "the 0xA0 reached the plugin's event list (pre-v104: dropped)"
        );
        assert_eq!(
            e.plug_value(7),
            Some(((2 << 8) | 64) as f64),
            "channel + note preserved"
        );
        assert_eq!(e.plug_value(8), Some(100.0), "pressure preserved");
        assert_eq!(e.midi_drops(), 0, "the queue never overflowed");
    }

    // ================================================================ v116
    // ffiguard coverage over the CLAP backend (card t_cb95ff24): a C++
    // throw from ANY plugin call site must be caught, surfaced, and
    // survived — never std::terminate. The fixtures are real C++ throws
    // (clap_fixture_throw.cpp), so pre-guard these pins don't fail soft:
    // they ABORT the test process (that IS the bug class). unix-only:
    // Windows builds compile the no-shim `guarded` fallback; what a native
    // Windows plugin throw does there is UNMEASURED (card t_a1ecf124).

    /// Compile the throw-class fixture (C++: `$CXX` || `c++`) into
    /// `target/clap-fixture/fixture-throw.clap`, mtime-stale like
    /// [`fixture_clap`]; None + silent skip when no C++ compiler exists.
    #[cfg(not(windows))]
    pub fn fixture_clap_throw() -> Option<PathBuf> {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let src = manifest.join("vendor/clap-headers/fixture/clap_fixture_throw.cpp");
        let out_dir = manifest.join("target/clap-fixture");
        let out = out_dir.join("fixture-throw.clap");
        let _ = std::fs::create_dir_all(&out_dir);
        let stale = match (std::fs::metadata(&out), std::fs::metadata(&src)) {
            (Ok(o), Ok(s)) => o.modified().ok()? < s.modified().ok()?,
            _ => true,
        };
        if stale {
            let cxx = std::env::var("CXX").unwrap_or_else(|_| "c++".into());
            let status = std::process::Command::new(cxx)
                .arg("-shared")
                .arg("-fPIC")
                .arg("-O1")
                .arg("-I")
                .arg(manifest.join("vendor/clap-headers/include"))
                .arg(&src)
                .arg("-o")
                .arg(&out)
                .stdout(std::process::Stdio::null())
                .status()
                .ok()?;
            if !status.success() {
                return None;
            }
        }
        Some(out)
    }

    #[cfg(not(windows))]
    fn throw_entry(which: &str) -> std::sync::Arc<ClapStageEntry> {
        let p = fixture_clap_throw().expect("throw fixture compiled");
        let id = format!("com.slooper.fixture-throw-{which}");
        open(&p, Some(&id), 48_000, None, None).unwrap_or_else(|e| panic!("open {id}: {e}"))
    }

    /// R1: a throw from `process()` on the audio thread must land in the
    /// guard, PARK the entry (visible through the v42 `is_dead` seam),
    /// emit silence, and keep the process ALIVE — the exact scenario that
    /// pre-v116 took the whole DAW down. Negative control: the park is
    /// per-entry; a healthy plugin still renders.
    #[cfg(not(windows))]
    #[test]
    fn v116_clap_process_throw_parks_and_survives() {
        let e = throw_entry("proc");
        assert!(!e.is_dead(), "fresh entry is not parked");
        let input = [1.0f32; 1024];
        let mut out = [0.0f32; 1024];
        e.process(&input, &mut out);
        assert!(e.is_dead(), "a process() throw must PARK the entry");
        assert!(
            out.iter().all(|s| *s == 0.0),
            "the throwing call must emit silence"
        );
        // Parked stays parked: no further plugin trips, permanent silence.
        let mut out2 = [0.0f32; 512];
        e.process(&input[..512], &mut out2);
        assert!(out2.iter().all(|s| *s == 0.0), "parked entry stays bypassed");
        assert!(e.is_dead());
        // Negative control: a healthy entry (different DSO) still produces.
        let g = fixture_entry("gain");
        let mut gout = [0.0f32; 512];
        g.process(&input[..512], &mut gout);
        assert!(
            gout[500].abs() > 0.5,
            "the gain fixture must still pass audio after the caught throw"
        );
        assert!(!g.is_dead());
    }

    /// R2: a throw from `init()` inside the open handshake must surface as
    /// a load ERROR — the caller (chain row / synth pick) reports failure,
    /// and the backend is usable afterwards.
    #[cfg(not(windows))]
    #[test]
    fn v116_clap_open_throw_init_returns_err() {
        let p = fixture_clap_throw().expect("throw fixture compiled");
        let r = open(&p, Some("com.slooper.fixture-throw-init"), 48_000, None, None);
        let e = r.expect_err("a throwing init() must surface as a load ERROR");
        assert!(e.contains("threw"), "error must name the fault class: {e}");
        // Negative polarity: the backend lives — other plugins still open.
        let g = fixture_entry("gain");
        assert!(!g.descs().is_empty(), "healthy plugin opened normally");
        assert!(!g.is_dead());
    }

    /// R3: a throw from a plugin-factory call during SCAN must reach the
    /// scan as a probe ERROR (the file is reported unloadable, the scan
    /// continues). Env-gated trap scopes the throw to the probe pin only.
    #[cfg(not(windows))]
    #[test]
    fn v116_clap_probe_throw_returns_err() {
        let p = fixture_clap_throw().expect("throw fixture compiled");
        std::env::set_var("SLOOPER_CLAP_FIXTURE_THROW_PROBE", "1");
        let r = probe(&p);
        std::env::remove_var("SLOOPER_CLAP_FIXTURE_THROW_PROBE");
        let e = r.expect_err("a throwing factory call must surface as a probe ERROR");
        assert!(e.contains("threw"), "error must name the fault class: {e}");
        // With the trap off the SAME file probes clean — 5 descriptors
        // (v117 added fixture-throw-hostcb: four -> five).
        let ok = probe(&p).expect("the DSO must probe fine after the caught throw");
        assert_eq!(ok.len(), 5, "all five throw descriptors listed");
    }

    /// R4: a throw during state SAVE (chunk harvest, GUI/save thread)
    /// degrades to "no state captured" — and does NOT park the RT entry
    /// (the audio thread may be perfectly healthy).
    #[cfg(not(windows))]
    #[test]
    fn v116_clap_chunk_throw_returns_none() {
        let e = throw_entry("state");
        assert!(e.chunk().is_none(), "a throwing save() must degrade to no-state");
        assert!(!e.is_dead(), "a GUI-side save fault must not park the RT entry");
        assert!(e.chunk().is_none(), "second save also survives as None");
        assert!(!e.is_dead(), "the entry is still alive for RT");
    }

    /// R5: a throw from `clap.preset-load/2` `from_location()` (host-
    /// commanded load, control thread) surfaces as a plain Err for the
    /// PARAMETERS window echo; the report slot is drained so no ghost
    /// plugin-side load echoes later.
    #[cfg(not(windows))]
    #[test]
    fn v116_clap_preset_load_throw_returns_err() {
        let e = throw_entry("load");
        assert!(e.supports_preset_load(), "the fixture vends the extension");
        let msg = e
            .load_preset_location(PRESET_KIND_PLUGIN, None, None)
            .expect_err("a throwing from_location must surface as Err");
        assert!(msg.contains("threw"), "error must name the fault class: {msg}");
        assert!(
            e.take_preset_report().is_none(),
            "the Err path must drain the report slot (no ghost echo)"
        );
        assert!(!e.is_dead(), "a control-thread load fault must not park RT");
    }

    /// R6: a throw from the LAZY preset-discovery handshake yields an
    /// EMPTY list, cached — a UI refresh must not re-enter the throwing
    /// provider every paint.
    #[cfg(not(windows))]
    #[test]
    fn v116_clap_discovery_throw_caches_empty() {
        let e = throw_entry("load");
        let v = e.preset_locations();
        assert!(v.is_empty(), "a throwing discovery provider must yield no locations");
        // Second call is served from the cache — no re-throw, still empty.
        let v2 = e.preset_locations();
        assert!(v2.is_empty(), "the empty verdict is CACHED (no throw storm)");
        assert!(!e.is_dead(), "discovery faults must not park the RT entry");
    }

    // ================================================================ v117
    // C-unwind ABI over the ENTIRE CLAP host-callback surface (card
    // t_a4175cb0): every fn WE implement that PLUGIN code calls must be
    // `extern "C-unwind"`, else a Rust panic inside it hits the
    // `panic_cannot_unwind` guard = std::abort (no ffiguard catch is ever
    // reached), and a C++ throw cannot unwind through it either. The ffiguard
    // rule from 2026-11-08, applied retroactively to the v34 backend.

    /// Compile-time ABI pin. Measured rustc behaviour: NO coercion exists
    /// between `extern "C"` and `extern "C-unwind"` fn pointers (E0308 in
    /// BOTH directions), so every binding and vtable literal below compiles
    /// ONLY while the callback item AND its vtable field carry the exact
    /// C-unwind type. Reverting either side — or forgetting one straggler —
    /// fails the whole test binary at compile time: that IS the pin firing
    /// (verify by hand-reverting one definition, `cargo test --lib
    /// v117_clap_host_cbs_are_cunwind` must then fail to COMPILE, restore,
    /// green again).
    #[test]
    fn v117_clap_host_cbs_are_cunwind() {
        use std::os::raw::{c_char, c_void};
        // --- item side: every nameable host-impl callback, exact signature
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapHost, u32, *const c_char, *const c_char) = host_preset_loaded;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapHost, u32, *const c_char, *const c_char, i32, *const c_char) = host_preset_error;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapHost, *const c_char) -> *const c_void = host_get_extension;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapHost) = host_request_process;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapHost, u32, *const c_char) = host_log_cb;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapInputEvents) -> u32 = cb_in_size;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapInputEvents, u32) -> *const ffi::ClapEventHeader = cb_in_get;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapOutputEvents, *const ffi::ClapEventHeader) -> bool = cb_out_try_push;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapPresetDiscoveryIndexer, *const ffi::ClapPresetDiscoveryFiletype) -> bool = idx_declare_filetype;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapPresetDiscoveryIndexer, *const ffi::ClapPresetDiscoveryLocation) -> bool = idx_declare_location;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapPresetDiscoveryIndexer, *const ffi::ClapPresetDiscoverySoundpack) -> bool = idx_declare_soundpack;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapPresetDiscoveryIndexer, *const c_char) -> *const c_void = idx_get_extension;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapPresetDiscoveryMetadataReceiver, i32, *const c_char) = recv_on_error;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapPresetDiscoveryMetadataReceiver, *const c_char, *const c_char) -> bool = recv_begin_preset;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapPresetDiscoveryMetadataReceiver, *const ffi::ClapUniversalPluginId) = recv_pid;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapPresetDiscoveryMetadataReceiver, *const c_char) = recv_str1;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapPresetDiscoveryMetadataReceiver, u64, u64) = recv_ts;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapPresetDiscoveryMetadataReceiver, *const c_char, *const c_char) = recv_str2;
        // --- vtable side: construct every HOST-IMPLEMENTED vtable exactly
        // as prod does (field decl types must match the items byte-for-byte)
        // and read each fn-pointer field back at the C-unwind type.
        let vt_log = ffi::ClapHostLog { log: host_log_cb };
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapHost, u32, *const c_char) = vt_log.log;
        let vt_pl = ffi::ClapHostPresetLoad { on_error: host_preset_error, loaded: host_preset_loaded };
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapHost, u32, *const c_char, *const c_char, i32, *const c_char) = vt_pl.on_error;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapHost, u32, *const c_char, *const c_char) = vt_pl.loaded;
        let vt_host = ffi::ClapHost {
            clap_version: ffi::ClapVersion { major: 1, minor: 2, revision: 0 },
            host_data: std::ptr::null_mut(),
            name: std::ptr::null(),
            vendor: std::ptr::null(),
            url: std::ptr::null(),
            version: std::ptr::null(),
            get_extension: host_get_extension,
            request_restart: host_request_restart,
            request_process: host_request_process,
            request_callback: host_request_callback,
        };
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapHost, *const c_char) -> *const c_void = vt_host.get_extension;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapHost) = vt_host.request_restart;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapHost) = vt_host.request_process;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapHost) = vt_host.request_callback;
        let vt_in = ffi::ClapInputEvents { ctx: std::ptr::null_mut(), size: cb_in_size, get: cb_in_get };
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapInputEvents) -> u32 = vt_in.size;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapInputEvents, u32) -> *const ffi::ClapEventHeader = vt_in.get;
        let vt_out = ffi::ClapOutputEvents { ctx: std::ptr::null_mut(), try_push: cb_out_try_push };
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapOutputEvents, *const ffi::ClapEventHeader) -> bool = vt_out.try_push;
        let vt_recv = ffi::ClapPresetDiscoveryMetadataReceiver {
            receiver_data: std::ptr::null_mut(),
            on_error: recv_on_error,
            begin_preset: recv_begin_preset,
            add_plugin_id: recv_pid,
            set_soundpack_id: recv_str1,
            add_creator: recv_str1,
            set_description: recv_str1,
            set_timestamps: recv_ts,
            add_feature: recv_str1,
            add_extra_info: recv_str2,
        };
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapPresetDiscoveryMetadataReceiver, i32, *const c_char) = vt_recv.on_error;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapPresetDiscoveryMetadataReceiver, *const c_char, *const c_char) -> bool = vt_recv.begin_preset;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapPresetDiscoveryMetadataReceiver, *const ffi::ClapUniversalPluginId) = vt_recv.add_plugin_id;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapPresetDiscoveryMetadataReceiver, *const c_char) = vt_recv.set_soundpack_id;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapPresetDiscoveryMetadataReceiver, *const c_char) = vt_recv.add_creator;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapPresetDiscoveryMetadataReceiver, *const c_char) = vt_recv.set_description;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapPresetDiscoveryMetadataReceiver, u64, u64) = vt_recv.set_timestamps;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapPresetDiscoveryMetadataReceiver, *const c_char) = vt_recv.add_feature;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapPresetDiscoveryMetadataReceiver, *const c_char, *const c_char) = vt_recv.add_extra_info;
        let vt_ix = ffi::ClapPresetDiscoveryIndexer {
            clap_version: ffi::ClapVersion { major: 1, minor: 2, revision: 0 },
            name: std::ptr::null(),
            vendor: std::ptr::null(),
            url: std::ptr::null(),
            version: std::ptr::null(),
            indexer_data: std::ptr::null_mut(),
            declare_filetype: idx_declare_filetype,
            declare_location: idx_declare_location,
            declare_soundpack: idx_declare_soundpack,
            get_extension: idx_get_extension,
        };
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapPresetDiscoveryIndexer, *const ffi::ClapPresetDiscoveryFiletype) -> bool = vt_ix.declare_filetype;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapPresetDiscoveryIndexer, *const ffi::ClapPresetDiscoveryLocation) -> bool = vt_ix.declare_location;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapPresetDiscoveryIndexer, *const ffi::ClapPresetDiscoverySoundpack) -> bool = vt_ix.declare_soundpack;
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapPresetDiscoveryIndexer, *const c_char) -> *const c_void = vt_ix.get_extension;
        // Stream callbacks: the prod `wr`/`rd` items are fn-LOCAL (not
        // nameable here); these dummies prove the FIELD types are C-unwind
        // (a plain-"C" field would E0308 on this very assignment).
        unsafe extern "C-unwind" fn v117_dummy_rd(_s: *const ffi::ClapIStream, _b: *mut c_void, _n: u64) -> i64 { 0 }
        unsafe extern "C-unwind" fn v117_dummy_wr(_s: *const ffi::ClapOStream, _b: *const c_void, _n: u64) -> i64 { 0 }
        let vt_is = ffi::ClapIStream { ctx: std::ptr::null_mut(), read: v117_dummy_rd };
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapIStream, *mut c_void, u64) -> i64 = vt_is.read;
        let vt_os = ffi::ClapOStream { ctx: std::ptr::null_mut(), write: v117_dummy_wr };
        let _: unsafe extern "C-unwind" fn(*const ffi::ClapOStream, *const c_void, u64) -> i64 = vt_os.write;
    }

    // ---- v1024 (card t_cce74322): begin_preset NULL-name polarity -------
    // preset-discovery.h begin_preset: "If the preset file is a preset
    // container then name and load_key are mandatory, otherwise they are
    // optional." Measured v610: begin_preset(NULL, NULL) on a FILE-kind
    // RunCtx returned true with 0 presets recorded — a spec-legal
    // whole-file preset was silently dropped. Both polarities below drive
    // the REAL recv_begin_preset with a real RunCtx receiver.
    fn v1024_begin_preset(
        kind: u32,
        location: Option<&str>,
        name: *const c_char,
        load_key: *const c_char,
    ) -> (bool, Vec<PresetLocation>) {
        let mut run = RunCtx {
            kind,
            location: location.map(|s| s.to_string()),
            factory: false,
            out: Vec::new(),
            errors: Vec::new(),
        };
        let recv = ffi::ClapPresetDiscoveryMetadataReceiver {
            receiver_data: std::ptr::from_mut(&mut run).cast::<c_void>(),
            on_error: recv_on_error,
            begin_preset: recv_begin_preset,
            add_plugin_id: recv_pid,
            set_soundpack_id: recv_str1,
            add_creator: recv_str1,
            set_description: recv_str1,
            set_timestamps: recv_ts,
            add_feature: recv_str1,
            add_extra_info: recv_str2,
        };
        let ok = unsafe { (recv.begin_preset)(&recv, name, load_key) };
        (ok, run.out)
    }

    #[test]
    fn v1024_discovery_wholefile_null_name_kept_with_stem() {
        // R1: FILE kind + name NULL + load_key NULL = spec-legal whole-file
        // preset -> KEPT under the file stem as display name.
        let (ok, out) = v1024_begin_preset(
            PRESET_KIND_FILE,
            Some("/presets/banks/Lead Strings.clap-preset"),
            std::ptr::null(),
            std::ptr::null(),
        );
        assert!(ok, "provider must not be told to stop");
        assert_eq!(out.len(), 1, "whole-file NULL-name preset was dropped");
        assert_eq!(out[0].name, "Lead Strings", "display name = file stem");
        assert_eq!(out[0].load_key, None);
        assert_eq!(out[0].kind, PRESET_KIND_FILE);
        assert_eq!(
            out[0].location.as_deref(),
            Some("/presets/banks/Lead Strings.clap-preset")
        );
        assert!(!out[0].factory);
    }

    #[test]
    fn v1024_discovery_container_null_name_dropped() {
        // R2: container-side (PLUGIN kind) entries: name is MANDATORY ->
        // NULL name stays dropped, with and without a load_key.
        let (ok, out) =
            v1024_begin_preset(PRESET_KIND_PLUGIN, None, std::ptr::null(), std::ptr::null());
        assert!(ok, "drop must not stop the provider");
        assert!(out.is_empty(), "container NULL-name entry must stay dropped");
        let key = CString::new("bank:lead").unwrap();
        let (ok2, out2) =
            v1024_begin_preset(PRESET_KIND_PLUGIN, None, std::ptr::null(), key.as_ptr());
        assert!(ok2);
        assert!(
            out2.is_empty(),
            "container NULL-name entry with load_key must stay dropped"
        );
    }

    #[test]
    fn v1024_discovery_file_null_name_with_load_key_dropped() {
        // R3: name NULL while load_key IS present = container-shaped entry
        // (mandatory-name rule) -> dropped even under a FILE kind.
        let key = CString::new("k1").unwrap();
        let (ok, out) = v1024_begin_preset(
            PRESET_KIND_FILE,
            Some("/p/x.clap-preset"),
            std::ptr::null(),
            key.as_ptr(),
        );
        assert!(ok);
        assert!(out.is_empty(), "NULL name + load_key must stay dropped");
    }

    /// Source-scan polarity (belt to the type pin's braces): every host-impl
    /// callback DEFINITION exists in C-unwind form, and NO plain-"C"
    /// definition of the class (host_/cb_/idx_/recv_ prefixes + the two
    /// fn-local stream callbacks) survives anywhere in the file. Needles are
    /// assembled at RUN time via format! — the pin's own text never contains
    /// a matchable needle (vacuity guard per the source-pin doctrine).
    #[test]
    fn v117_clap_host_cbs_plain_c_absent() {
        let src = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/claphost.rs"));
        for n in [
            "host_preset_loaded",
            "host_preset_error",
            "host_get_extension",
            "host_request_process",
            "host_request_restart",
            "host_log_cb",
            // v259 (card t_de9809a4): the clap_host_gui callbacks — same
            // class rule (plugin frames sit under them: C-unwind only).
            "host_gui_hints_changed",
            "host_gui_request_resize",
            "host_gui_request_show",
            "host_gui_request_hide",
            "host_gui_closed",
            // v287: event-loop service callbacks (timer-support / posix-fd /
            // request_callback) — same class rule.
            "host_timer_register",
            "host_timer_unregister",
            "host_fd_register",
            "host_fd_modify",
            "host_fd_unregister",
            "host_request_callback",
            "cb_in_size",
            "cb_in_get",
            "cb_out_try_push",
            "idx_declare_filetype",
            "idx_declare_location",
            "idx_declare_soundpack",
            "idx_get_extension",
            "recv_on_error",
            "recv_begin_preset",
            "recv_pid",
            "recv_str1",
            "recv_ts",
            "recv_str2",
        ] {
            let want = format!("extern \"C-unwind\" fn {n}");
            assert!(src.contains(&want), "host callback {n} must be defined extern C-unwind");
            let bad = format!("extern \"C\" fn {n}");
            assert!(!src.contains(&bad), "host callback {n} must NOT have a plain-\"C\" definition");
        }
        // fn-local stream callbacks (chunk save / state load):
        for n in ["wr(", "rd("] {
            let want = format!("unsafe extern \"C-unwind\" fn {n}");
            assert!(src.contains(&want), "stream callback {n} must be defined extern C-unwind");
            let bad = format!("unsafe extern \"C\" fn {n}");
            assert!(!src.contains(&bad), "stream callback {n} must NOT have a plain-\"C\" definition");
        }
        // Class straggler net: no plain-"C" definition of ANY host prefix.
        for pfx in ["host_", "cb_", "idx_", "recv_"] {
            let bad = format!("extern \"C\" fn {pfx}");
            assert!(!src.contains(&bad), "a plain-\"C\" callback survived with prefix {pfx}");
        }
        // Boundary firewall (the layer that makes a host-side panic
        // RECOVERABLE): every host-impl callback body runs inside
        // host_cb_guard — checked per name (window: fn head to the next
        // top-level item) plus a global count that no wrap can quietly
        // vanish or double up.
        let mut guarded_n = 0;
        for n in [
            "host_preset_loaded",
            "host_preset_error",
            "host_get_extension",
            "host_request_process",
            "host_request_restart",
            "host_log_cb",
            "host_gui_hints_changed",
            "host_gui_request_resize",
            "host_gui_request_show",
            "host_gui_request_hide",
            "host_gui_closed",
            // v287: event-loop service callbacks (timer-support / posix-fd /
            // request_callback) — same class rule.
            "host_timer_register",
            "host_timer_unregister",
            "host_fd_register",
            "host_fd_modify",
            "host_fd_unregister",
            "host_request_callback",
            "cb_in_size",
            "cb_in_get",
            "cb_out_try_push",
            "idx_declare_filetype",
            "idx_declare_location",
            "idx_declare_soundpack",
            "idx_get_extension",
            "recv_on_error",
            "recv_begin_preset",
            "recv_pid",
            "recv_str1",
            "recv_ts",
            "recv_str2",
            "wr",
            "rd",
        ] {
            let key = format!("fn {n}(");
            let i = src.find(&key).unwrap_or_else(|| panic!("host callback {n} vanished"));
            let rest = &src[i..];
            let mut end = ["\nunsafe extern", "\nfn ", "\nstatic ", "\n/// ", "\n// "]
                .iter()
                .filter_map(|m| rest.find(m))
                .min()
                .unwrap_or(rest.len());
            if n == "wr" || n == "rd" {
                // fn-LOCAL callbacks: the top-level markers sit far outside
                // their bodies — cap the window so a sibling's guard can
                // never stand in for their own.
                end = end.min(1200);
            }
            let body = &rest[..end];
            assert!(
                body.contains("host_cb_guard("),
                "host callback {n} body must run inside host_cb_guard"
            );
            guarded_n += 1;
        }
        assert_eq!(guarded_n, 32, "full class inventoried (v259: +5 clap_host_gui; v287: +6 service cbs; v1026: +1 request_restart)");
        // concat!-split needle: the raw source bytes of this very assert
        // must not match the pattern it counts (vacuity guard).
        let wraps = src.matches(concat!("host_cb_guard", "(|| ")).count();
        assert_eq!(wraps, 32, "every host-impl callback body must be wrapped (found {wraps})");
    }

    /// End-to-end proof of what the boundary catch buys: with the panic
    /// trap armed, the fixture plugin's re-entry into `host->log` panics
    /// INSIDE the host frame while plugin frames sit below it on the stack.
    /// The `host_cb_guard` boundary catch converts the panic into the
    /// callback's default return: the plugin's `process()` completes, the
    /// block renders (echo passthrough — the fixture never writes output),
    /// the entry is UNTOUCHED. Pre-v117 (plain-"C" frame) the panic aborted
    /// at the callback frame; with C-unwind but NO boundary catch it
    /// aborts in std's `__rust_drop_panic` after the plugin's catch-all
    /// swallows it ("Rust panics must be rethrown") — both sabotages make
    /// this pin SIGABRT (it cannot fail soft; that IS the bug class).
    #[cfg(not(windows))]
    #[test]
    fn v117_clap_host_log_panic_survives() {
        use std::sync::atomic::Ordering::Relaxed;
        let e = throw_entry("hostcb");
        let hits0 = V117_TRAP_HITS.load(Relaxed);
        assert!(!e.is_dead(), "fresh entry is not parked");
        std::env::set_var("SLOOPER_TEST_PANIC_HOST_LOG", "1");
        let input = [1.0f32; 1024];
        let mut out = [0.0f32; 1024];
        e.process(&input, &mut out);
        std::env::remove_var("SLOOPER_TEST_PANIC_HOST_LOG");
        // (a) The plugin re-entered host->log once per internal 512-frame
        // block (1024 fed = 2), every panic was caught, and process()
        // RETURNED — pre-fix the first trip never returned (SIGABRT).
        assert_eq!(
            V117_TRAP_HITS.load(Relaxed),
            hits0 + 2,
            "the fixture must re-enter the host log once per armed 512-block"
        );
        assert!(!e.is_dead(), "a caught host-side panic must not park the plugin entry");
        // (b) Entry fully healthy after the catches: trap-off trips run the
        // same callback without re-arming.
        let mut out2 = [0.0f32; 512];
        e.process(&input[..512], &mut out2);
        assert_eq!(V117_TRAP_HITS.load(Relaxed), hits0 + 2, "trap-off trips must not hit the trap");
        assert!(!e.is_dead());
        // (c) Negative control: a healthy entry (another DSO) renders.
        let g = fixture_entry("gain");
        let mut gout = [0.0f32; 512];
        g.process(&input[..512], &mut gout);
        assert!(gout[500].abs() > 0.5, "the gain fixture must still pass audio");
        assert!(!g.is_dead());
    }

    // ===================== v141 (card t_342d8563) RT deliver pool =====================
    //
    // fill_events used to `mem::take` its `deliver` field every block to
    // free the `&mut s` borrow for the push_* staging calls — leaving a
    // default Vec behind, so every eventful block malloc'd (partition
    // grows from 0) and freed (local drop) on the audio thread. v141
    // stages from the persistent field by index; these pins lock the
    // pattern, the capacity trajectory, and the carry semantics.

    /// Extract one method's source text: from `header` (a unique `fn NAME`
    /// span) up to the next 4-space-indented `fn ` header. Bounding the
    /// scan keeps a needle that legitimately appears elsewhere in the
    /// module (or in these very pins) out of the verdict.
    fn v141_fn_body(src: &str, header: &str) -> String {
        let at = src
            .find(header)
            .unwrap_or_else(|| panic!("missing fn header {header:?}"));
        let rest = &src[at..];
        let end = rest.find("\n    fn ").unwrap_or(rest.len());
        // Drop `//`-comment lines: prose may QUOTE the forbidden pattern
        // (the fix comment documents the old call) — scan CODE only.
        rest[..end]
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// v141 R1+R5, NEGATIVE polarity: neither RT backend may destroy its
    /// `deliver` field. The exact call string is assembled at RUN time
    /// (format!) so this pin's own bytes never contain a matchable needle
    /// (vacuity guard per the source-pin doctrine).
    #[test]
    fn v141_fill_events_no_take() {
        let clap = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/claphost.rs"));
        let vst = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/vsthost.rs"));
        let needle = format!("{}{}{}(&mut s.{})", "mem", "::", "take", "deliver");
        for (file, src, header) in [
            ("claphost.rs", clap, "fn fill_events"),
            ("vsthost.rs", vst, "fn deliver_midi"),
        ] {
            let body = v141_fn_body(src, header);
            assert!(
                !body.contains(&needle),
                "R1/R5: {file}::{header} must stage from the persistent field \u{2014} \
                 heap-destroying it per block re-introduces the RT churn bug"
            );
        }
    }

    /// v141 R1, POSITIVE polarity: fill_events iterates the FIELD itself
    /// (indexed copy-out), and the VST2 twin still sorts from its field —
    /// the symmetry both pins lock. Needles assembled at RUN time.
    #[test]
    fn v141_fill_events_indexes_field() {
        let clap = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/claphost.rs"));
        let vst = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/vsthost.rs"));
        let body = v141_fn_body(clap, "fn fill_events");
        let idx = format!("s.{}[k]", "deliver");
        assert!(
            body.contains(&idx),
            "R1: fill_events must index the persistent s.deliver field \
             (a rewrite that stages through a temp collection reddens this)"
        );
        let vbody = v141_fn_body(vst, "fn deliver_midi");
        // v242 (card t_48ccb303) RETARGET: the VST twin moved its partition
        // + stable sort into the shared home `partition_due` — the churn law
        // now reads: deliver_midi must call the home ON ITS OWN PERSISTENT
        // FIELDS, and the home must hold the stable sort. If the pattern
        // changes again, re-derive this pin, don't delete it.
        let part = format!(
            "partition_due(&mut s.{}_midi, &mut s.{}",
            "pending", "deliver"
        );
        assert!(
            vbody.contains(&part),
            "R5 (re-derived v242): vsthost deliver_midi must keep partitioning \
             and stably sorting its persistent fields via the single shared home"
        );
        let help = v141_fn_body(vst, "fn partition_due(");
        let sort = concat!("deliver.sort_unstable", "_by_key(|q| (q.pos, q.fed_order))");
        assert!(
            help.contains(sort),
            "R5 (re-derived v242): the shared partition_due must hold the STABLE \
             position sort (equal positions keep the engine's fed order)"
        );
    }

    /// v141 R2+R4, the churn measurement: drive repeated eventful blocks
    /// through the real fixture and watch `s.deliver`'s capacity. Old
    /// code: capacity is 0 after EVERY block (take → default field; the
    /// taken Vec drops) — assert (1) fails. New code: capacity stays > 0
    /// and flat (Vec::clear keeps it; push reuses it — no malloc/free at
    /// steady state), and staged CONTENT is gone after every process().
    #[test]
    fn v141_deliver_capacity_persists() {
        let e = fixture_entry("gain");
        let mut caps: Vec<usize> = Vec::new();
        for round in 0..4u8 {
            // One CC due per internal 512-frame block (3 blocks pumped).
            let ev = vec![
                (0usize, [0xB0u8, 7, 60 + round]),
                (512usize, [0xB0u8, 7, 90 - round]),
                (1024usize, [0xB0u8, 7, 100 + round]),
            ];
            let mut out = vec![0.0f32; 1536];
            e.process_with_midi(&[0.0f32; 1536], &mut out, &ev);
            let s = unsafe { &*e.state.get() };
            caps.push(s.deliver.capacity());
            assert_eq!(
                s.deliver.len(),
                0,
                "R4: no staged deliver content may survive process() (round {round})"
            );
            assert_eq!(s.pending.len(), 0, "round {round}: every due message was consumed");
        }
        assert!(
            caps[0] > 0,
            "R2: the partition buffer must persist IN THE FIELD across blocks \
             (per-block take/destroy leaves capacity 0 every round: {caps:?})"
        );
        for w in caps.windows(2) {
            assert_eq!(
                w[0], w[1],
                "R2: warm capacity must not move across eventful blocks ({caps:?})"
            );
        }
        assert_eq!(e.midi_drops(), 0, "the CC stream never overflowed the queue");
    }

    /// v141 R3: the index-loop rewrite must not disturb the carry window —
    /// a message past the current block stays pending, reaches the plugin
    /// EXACTLY when its block comes (fixture probe-param read-back), and
    /// never double-delivers (RPN0 burst precedes the bend it announces:
    /// probe-rpn sees the range BEFORE probe-bend sees the bend).
    #[test]
    fn v141_deliver_carry_across_blocks() {
        let e = fixture_entry("gain");
        e.set_bend_range(5);
        let raw = 10240u16; // +3 st in roll space
        let ev = vec![(1024usize, [0xE0u8, (raw & 0x7F) as u8, (raw >> 7) as u8])];
        // Pump ONE block (512 fed): the bend at base+1024 is NOT due yet.
        e.process_with_midi(&[0.0f32; 512], &mut vec![0.0f32; 512], &ev);
        {
            let s = unsafe { &*e.state.get() };
            assert_eq!(
                s.pending.len(),
                7,
                "the bend rides with its 6-message RPN0 announcement, all carried"
            );
        }
        assert_eq!(e.plug_value(4), Some(0.0), "the plugin saw NO bend yet");
        // Blocks 2..4: the bend becomes due inside block 3.
        e.process(&[0.0f32; 1536], &mut vec![0.0f32; 1536]);
        let want = crate::vsthost::bend_rescale(raw, e.bend_range()) as f64;
        let got = e.plug_value(4).expect("probe-bend param reads back");
        assert!(
            (got - want).abs() < 0.5,
            "carried bend lands exactly once its block arrives: got {got}, want {want}"
        );
        assert_eq!(
            e.plug_value(5),
            Some(5.0),
            "RPN0 range announcement preceded the carried bend"
        );
        {
            let s = unsafe { &*e.state.get() };
            assert_eq!(s.pending.len(), 0, "carry queue drained");
        }
        assert_eq!(e.midi_drops(), 0, "no overflow on the carry path");
    }

    // ---- v143 (t_fdaacd0d): the 0xA0-arm comment must tell the engine-side
    // truth. v104 closed the CLAP raw-MIDI hole and documented the THEN-live
    // engine gap ("decision (a)": scripted synths get no poly-AT). v106
    // (card t_a4df161f) CLOSED that gap: SynthInfoV3-stamped scripts receive
    // inst.poly_at on all five kind-4 dispatch arms (audio/mod.rs), and
    // v1/v2 scripts keep the designed no-op (synth.rs Instance::poly_at).
    // The stale wording made MPE auditors file duplicate feature cards.
    // These pins are comment-drift guards: NEGATIVE locks the closed-era
    // claims out of the block, POSITIVE requires it to cite the closure.
    // All needles are assembled at RUN time (format!) so no matchable
    // needle sits in these pins' own bytes (source-pin vacuity doctrine).

    /// The contiguous `//` comment block directly above fill_events'
    /// raw-MIDI match arm, as one space-joined string. The walk is
    /// bounded: it starts one full line above the arm and stops at the
    /// first non-comment line (the 0x80/0x90 note-off arm sits above the
    /// block), so the scan can never wander into the code or the tests.
    fn v143_a0_arm_comment(src: &str) -> String {
        let needle = format!("{} | 0xB0 | 0xC0 | 0xD0 | 0xE0", "0xA0");
        let at = src
            .find(needle.as_str())
            .unwrap_or_else(|| panic!("raw-MIDI match arm {needle:?} is gone from fill_events"));
        // head = everything strictly ABOVE the arm's line (drop the partial).
        let head = &src[..src[..at].rfind('\n').unwrap_or(0)];
        let block: Vec<String> = head
            .lines()
            .rev()
            .take_while(|l| l.trim_start().starts_with("//"))
            .map(|l| l.trim_start().trim_start_matches('/').trim().to_string())
            .collect();
        assert!(
            block.len() >= 8,
            "comment-block walk found only {} lines above the 0xA0 arm \u{2014} the pin's \
             region anchor broke, fix the pin before trusting its verdicts",
            block.len()
        );
        block.into_iter().rev().collect::<Vec<_>>().join(" ")
    }

    /// v143 NEGATIVE polarity: the two exact v104-era sentences that claimed
    /// the engine gap may never re-enter the block. If either appears, an
    /// editor is re-asserting the pre-v106 state as current.
    #[test]
    fn v143_poly_at_comment_block_no_stale_claim() {
        let src = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/claphost.rs"));
        let block = v143_a0_arm_comment(src);
        let stale1 = format!("still have no poly-{} callback", "AT");
        let stale2 = format!("follow-up feature card, not {}", "here");
        for stale in [stale1.as_str(), stale2.as_str()] {
            assert!(
                !block.contains(stale),
                "the fill_events 0xA0-arm comment re-claims a CLOSED gap ({stale:?}): \
                 v106 gave scripted synths poly-AT via SynthInfoV3 \u{2014} see synth.rs \
                 SynthFns.poly_at + the five kind-4 arms in audio/mod.rs; audit those \
                 before (re-)filing any poly-AT feature card"
            );
        }
    }

    /// v143 POSITIVE polarity: the block must document the v106 state —
    /// the closure cite, the engine callback name, and the ABI table that
    /// gates it. Also proves the region walk captured the block itself
    /// (an empty region would carry none of these), so the pair closes
    /// the vacuity loop on both polarities.
    #[test]
    fn v143_poly_at_comment_block_cites_v106_closure() {
        let src = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/claphost.rs"));
        let block = v143_a0_arm_comment(src);
        let v106 = format!("v10{}", "6");
        let pa = format!("poly_{}t", "a");
        let v3 = format!("{}InfoV3", "Synth");
        for want in [v106.as_str(), pa.as_str(), v3.as_str()] {
            assert!(
                block.contains(want),
                "the 0xA0-arm comment must document the engine-side split \u{2014} \
                 {want:?} missing (v106/card t_a4df161f state)"
            );
        }
        // The two v104-era sentences that called the gap open must not return.
        let stale1 = format!("still have no poly-{} callback", "AT");
        let stale2 = format!("follow-up feature card, not {}", "here");
        for stale in [stale1.as_str(), stale2.as_str()] {
            assert!(
                !block.contains(stale),
                "the fill_events 0xA0-arm comment re-claims a CLOSED gap ({stale:?}): \
                 v106 gave scripted synths poly-AT via SynthInfoV3"
            );
        }
    }

    // ---- v259 (card t_de9809a4): CLAP gui factory hosting ----

    /// The v34 "window-less CLAP" doctrine is AMENDED (docs/PLUGINS.md
    /// v259 section): a CLAP exposing `clap_plugin.gui` NOW has an
    /// editor. The gate must say yes ONLY for gui-bearing descriptors.
    #[test]
    fn v259_clap_gui_descriptor_has_editor() {
        let gui = fixture_entry("gui");
        assert!(
            gui.has_editor(),
            "fixture-gui exports the clap_plugin.gui descriptor - has_editor              must be true (v259 amendment of the v34 window-less rule)"
        );
        // Negative polarity: the same factory without the extension.
        for kind in ["gain", "sine"] {
            let e = fixture_entry(kind);
            assert!(
                !e.has_editor(),
                "{kind} carries no gui descriptor - has_editor must stay false                  (the fallback param window depends on this)"
            );
        }
    }


    // ---- v259 (card t_de9809a4): CLAP editor lifecycle (display-gated) ----
    //
    // The fixture gui writes one line per clap_plugin_gui call into
    // SLOOPER_CLAP_FIXTURE_GUI_LOG, so these pins assert the EXACT
    // handoff order the CLAP spec requires (create < set_parent < show,
    // hide < destroy) plus the host-side verdicts. REG4 is main-thread
    // owned; under cfg(test) `clap_inline` makes the libtest thread (single-
    // threaded, RUST_TEST_THREADS=1) the owner, which is exactly the ownership
    // the pump assumes.

    fn v259_pump_until(f: impl Fn() -> bool) -> bool {
        for _ in 0..80 {
            crate::vstedit::pump_clap_editors();
            if f() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        false
    }

    fn v259_gui_log(log: &std::path::Path) -> Vec<String> {
        std::fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .map(|s| s.to_string())
            .collect()
    }

    /// The full embed lifecycle through the shared pump: create ->
    /// set_parent(x11, container xid) -> show -> painted -> close ->
    /// hide -> destroy, with the plugin-declared size landing on the
    /// shared handle.
    #[test]
    fn v259_clap_editor_create_embed_paint_close() {
        if cfg!(windows) {
            eprintln!("skip: X11-twin lifecycle pins (fixture child window is X11); win32 twin covered by the source-parity pins + windows suite");
            return;
        }
        if !crate::vstedit::x11_available() {
            eprintln!("skip: no X display");
            return;
        }
        let dir = std::env::temp_dir().join("slooper-v259-gui1");
        let _ = std::fs::create_dir_all(&dir);
        let log = dir.join("gui.log");
        let _ = std::fs::remove_file(&log);
        std::env::set_var("SLOOPER_CLAP_FIXTURE_GUI_LOG", &log);
        let entry = fixture_entry("gui");
        assert!(entry.has_editor(), "fixture-gui must gate as editor-bearing");
        let mut win = entry
            .open_clap_editor(48_000, "Pin GUI")
            .expect("gui-bearing CLAP opens an editor");
        assert!(
            v259_pump_until(|| win.painted() || win.open_failed()),
            "no paint verdict within 4 s"
        );
        assert!(!win.open_failed(), "the fixture gui must not be refused");
        assert_eq!(win.width(), 320, "fixture declares 320 wide");
        assert_eq!(win.height(), 200, "fixture declares 200 tall");
        let g = v259_gui_log(&log);
        let idx = |needle: &str| g.iter().position(|l| l.starts_with(needle));
        let c = idx("create").expect("create() ran");
        let sp = idx("setparent").expect("set_parent() ran");
        let sh = idx("show").expect("show() ran");
        assert!(c < sp && sp < sh, "CLAP gui call order broken: {:?}", g);
        let xid = win.xid();
        assert_ne!(xid, 0, "container xid published");
        assert!(
            g[sp].contains(&format!("x11 {}", xid)),
            "set_parent must carry the x11 api + THIS container: {:?} (xid {xid:x})",
            g[sp]
        );
        win.close();
        assert!(
            v259_pump_until(|| win.is_closed()),
            "teardown must complete after close()"
        );
        let g2 = v259_gui_log(&log);
        let hi = g2.iter().rposition(|l| l.starts_with("hide")).expect("hide on teardown");
        let di = g2.iter().rposition(|l| l.starts_with("destroy")).expect("destroy on teardown");
        assert!(hi < di, "spec: hide() then destroy(): {:?}", g2);
        std::env::remove_var("SLOOPER_CLAP_FIXTURE_GUI_LOG");
    }

    /// Plugin-driven resize: the fixture calls clap_host_gui::
    /// request_resize(377,211) when its hidden trigger param is armed;
    /// the host sink parks it, the pump matches the container. Proves
    /// the callback firewall path for gui extensions end to end.
    #[test]
    fn v259_clap_editor_plugin_resize_round_trip() {
        if cfg!(windows) {
            eprintln!("skip: X11-twin lifecycle pins (fixture child window is X11); win32 twin covered by the source-parity pins + windows suite");
            return;
        }
        if !crate::vstedit::x11_available() {
            eprintln!("skip: no X display");
            return;
        }
        let dir = std::env::temp_dir().join("slooper-v259-gui2");
        let _ = std::fs::create_dir_all(&dir);
        let log = dir.join("gui.log");
        let _ = std::fs::remove_file(&log);
        std::env::set_var("SLOOPER_CLAP_FIXTURE_GUI_LOG", &log);
        let e = fixture_entry("gui");
        let mut win = e.open_clap_editor(48_000, "Pin R").expect("editor opens");
        assert!(v259_pump_until(|| win.painted()), "never painted");
        assert_eq!(win.width(), 320);
        e.params().set(2, 1.0); // fixload cell: arms the request_resize
        let input: Vec<f32> = (0..1536).map(|_| 0.5).collect();
        let mut out = vec![0.0f32; 1536];
        e.process(&input, &mut out); // delivers the PARAM_VALUE event
        assert!(
            v259_pump_until(|| win.width() == 377),
            "request_resize(377,211) must reach the container (got {}x{})",
            win.width(),
            win.height()
        );
        assert_eq!(win.height(), 211);
        win.close();
        v259_pump_until(|| win.is_closed());
        std::env::remove_var("SLOOPER_CLAP_FIXTURE_GUI_LOG");
    }

    /// closed(was_destroyed=false): the plugin asks to close while the
    /// HOST still owns the gui -> pump must hide()+destroy() exactly
    /// once, after the close request.
    #[test]
    fn v259_clap_editor_plugin_closed_destroys_once() {
        if cfg!(windows) {
            eprintln!("skip: X11-twin lifecycle pins (fixture child window is X11); win32 twin covered by the source-parity pins + windows suite");
            return;
        }
        if !crate::vstedit::x11_available() {
            eprintln!("skip: no X display");
            return;
        }
        let dir = std::env::temp_dir().join("slooper-v259-gui3");
        let _ = std::fs::create_dir_all(&dir);
        let log = dir.join("gui.log");
        let _ = std::fs::remove_file(&log);
        std::env::set_var("SLOOPER_CLAP_FIXTURE_GUI_LOG", &log);
        let e = fixture_entry("gui");
        let mut win = e.open_clap_editor(48_000, "Pin C").expect("editor opens");
        assert!(v259_pump_until(|| win.painted()), "never painted");
        e.params().set(8, 0.6); // fixclose (alive polarity)
        let input: Vec<f32> = (0..1536).map(|_| 0.5).collect();
        let mut out = vec![0.0f32; 1536];
        e.process(&input, &mut out);
        assert!(
            v259_pump_until(|| win.is_closed()),
            "closed() must retire the window"
        );
        let g = v259_gui_log(&log);
        let ci = g.iter().rposition(|l| l.starts_with("host-close 1")).expect("close request");
        let di = g.iter().rposition(|l| l.starts_with("destroy")).expect("host destroyed the gui");
        assert!(ci < di, "host must destroy only AFTER the request: {:?}", g);
        win.close(); // idempotent after plugin-initiated close
        std::env::remove_var("SLOOPER_CLAP_FIXTURE_GUI_LOG");
    }

    /// closed(was_destroyed=true): the plugin destroyed the gui itself.
    /// The host must NOT call hide()/destroy() again — the
    /// double-destroy class that kills real toolkits.
    #[test]
    fn v259_clap_editor_closed_destroyed_skips_host_destroy() {
        if cfg!(windows) {
            eprintln!("skip: X11-twin lifecycle pins (fixture child window is X11); win32 twin covered by the source-parity pins + windows suite");
            return;
        }
        if !crate::vstedit::x11_available() {
            eprintln!("skip: no X display");
            return;
        }
        let dir = std::env::temp_dir().join("slooper-v259-gui4");
        let _ = std::fs::create_dir_all(&dir);
        let log = dir.join("gui.log");
        let _ = std::fs::remove_file(&log);
        std::env::set_var("SLOOPER_CLAP_FIXTURE_GUI_LOG", &log);
        let e = fixture_entry("gui");
        let mut win = e.open_clap_editor(48_000, "Pin D").expect("editor opens");
        assert!(v259_pump_until(|| win.painted()), "never painted");
        e.params().set(8, 1.0); // fixclose >= 0.75: was_destroyed polarity
        let input: Vec<f32> = (0..1536).map(|_| 0.5).collect();
        let mut out = vec![0.0f32; 1536];
        e.process(&input, &mut out);
        assert!(
            v259_pump_until(|| win.is_closed()),
            "closed(true) must retire the window"
        );
        let g = v259_gui_log(&log);
        assert!(
            g.iter().any(|l| l.starts_with("host-close 2")),
            "the was_destroyed polarity must be used: {:?}",
            g
        );
        assert!(
            !g.iter().any(|l| l.starts_with("destroy")),
            "double-destroy: host called destroy() on an already-destroyed gui: {:?}",
            g
        );
        assert!(
            !g.iter().any(|l| l.starts_with("hide")),
            "host called hide() on an already-destroyed gui: {:?}",
            g
        );
        win.close();
        std::env::remove_var("SLOOPER_CLAP_FIXTURE_GUI_LOG");
    }

    /// v287 (card t_ac31c384): the host MUST answer the two service
    /// extensions the JUCE CLAP wrapper runs its event loop through:
    /// `clap.timer-support` (drains JUCE's async message queue — repaint
    /// calls) and `clap.posix-fd-support` (JUCE's X11 fd wakes the event
    /// loop — Expose/mouse). Answering neither leaves the editor mapped
    /// but never drawn (the blue-sentinel class). posix-fd is a unix
    /// extension by name; the win32 lane answers null there.
    #[test]
    fn v287_clap_host_answers_timer_and_posix_fd() {
        let mut host = std::mem::MaybeUninit::<ffi::ClapHost>::zeroed();
        let hp = host.as_mut_ptr();
        let f: unsafe extern "C-unwind" fn(*const ffi::ClapHost, *const c_char) -> *const c_void =
            host_get_extension;
        let timer = c"clap.timer-support";
        let posix = c"clap.posix-fd-support";
        let t = unsafe { f(hp, timer.as_ptr()) };
        let p = unsafe { f(hp, posix.as_ptr()) };
        assert!(
            !t.is_null(),
            "host_get_extension answers null for clap.timer-support — \
             JUCE CLAP editors never drain their message queue (blue sentinel)"
        );
        if cfg!(unix) {
            assert!(
                !p.is_null(),
                "host_get_extension answers null for clap.posix-fd-support — \
                 JUCE's X11 fd never wakes (no Expose, no mouse, no paint)"
            );
        } else {
            assert!(p.is_null(), "posix-fd-support is a unix extension");
        }
        // The pre-v287 answers must stay (no regression from the new arms).
        assert!(!unsafe { f(hp, c"clap.log".as_ptr()) }.is_null());
        assert!(!unsafe { f(hp, ffi::CLAP_EXT_GUI_C.as_ptr()) }.is_null());
        assert!(!unsafe { f(hp, ffi::CLAP_EXT_PRESET_LOAD_C.as_ptr()) }.is_null());
    }

    /// v287: sabotage-proof source scan — the `host_get_extension` body
    /// must carry ACTIVE lines answering both service ids (a commented-out
    /// arm passes nothing; a deleted arm passes nothing). Region-scanned
    /// per the v259 pin law (the ids live once per region).
    #[test]
    fn v287_host_get_extension_answers_service_ids_source() {
        let src = std::fs::read_to_string(format!(
            "{}/src/claphost.rs",
            std::env::var("CARGO_MANIFEST_DIR").unwrap()
        ))
        .unwrap();
        let from = "unsafe extern \"C-unwind\" fn host_get_extension";
        let to = "unsafe extern \"C-unwind\" fn host_request_process";
        let s0 = src.find(from).expect("host_get_extension fn");
        let s1 = src[s0..].find(to).map(|i| s0 + i).expect("next fn after host_get_extension");
        let region = &src[s0..s1];
        let active = |needle: &str| {
            region
                .lines()
                .any(|l| !l.trim_start().starts_with("//") && l.contains(needle))
        };
        assert!(
            active(concat!("CLAP_EXT_", "TIMER_SUPPORT_C")),
            "host_get_extension lost its clap.timer-support arm"
        );
        assert!(
            active(concat!("CLAP_EXT_", "POSIX_FD_SUPPORT_C")),
            "host_get_extension lost its clap.posix-fd-support arm"
        );
    }

    /// v287: timer/fd registry semantics through the REAL host vtables —
    /// ids are unique + non-zero, unregister is honest, periods are floored,
    /// bad fds refused. Uses a slot-only host (no plugin).
    #[test]
    fn v287_timer_and_fd_registry_semantics() {
        let slot: &'static HostSlot = Box::leak(Box::new(HostSlot::default()));
        // MaybeUninit (a zeroed fn-pointer struct is UB to materialize);
        // only host_data is ever read by the registry callbacks.
        let mut host = std::mem::MaybeUninit::<ffi::ClapHost>::zeroed();
        let hp = host.as_mut_ptr() as *const ffi::ClapHost;
        unsafe {
            std::ptr::addr_of_mut!((*host.as_mut_ptr()).host_data)
                .write(slot as *const HostSlot as *mut c_void);
        }
        let (mut a, mut b) = (0u32, 0u32);
        unsafe {
            assert!(host_timer_register(hp, 30, &mut a));
            assert!(host_timer_register(hp, 1, &mut b));
        }
        assert!(a != 0 && b != 0 && a != b, "timer ids unique and non-zero");
        {
            let svc = slot.svc.lock().unwrap();
            let floored = svc.timers.iter().find(|t| t.0 == b).unwrap().1;
            assert!(floored >= std::time::Duration::from_millis(min_timer_ms() as u64));
        }
        unsafe {
            assert!(host_timer_unregister(hp, a));
            assert!(!host_timer_unregister(hp, a), "double unregister is false");
            #[cfg(unix)]
            {
                assert!(!host_fd_register(hp, -1, 1), "negative fd refused");
                assert!(host_fd_register(hp, 5, 1));
                assert!(host_fd_modify(hp, 5, 3));
                assert!(!host_fd_modify(hp, 6, 3));
                assert!(host_fd_unregister(hp, 5));
                assert!(!host_fd_unregister(hp, 5));
            }
            host_request_callback(hp);
        }
        assert!(slot.cb_pending.load(Ordering::SeqCst), "request_callback latched");
    }

    /// v287: BOTH editor pumps (x11 + win32 twins) must call the service
    /// pump on an ACTIVE line — without it timers/fds register but nothing
    /// ever dispatches (the blue-sentinel class, silently).
    #[test]
    fn v287_editor_pumps_run_the_service_pump_source() {
        for f in ["src/vstedit/x11.rs", "src/vstedit/win32.rs"] {
            let src = std::fs::read_to_string(format!(
                "{}/{f}",
                std::env::var("CARGO_MANIFEST_DIR").unwrap()
            ))
            .unwrap();
            let s0 = src.find("pub(crate) fn pump_clap_editors() {").expect(f);
            let body = &src[s0..s0 + 700];
            assert!(
                body.lines().any(|l| !l.trim_start().starts_with("//")
                    && l.contains(concat!("claphost::pump_", "services();"))),
                "{f}: pump_clap_editors lost its pump_services call"
            );
        }
    }

    // ================================================================ v1026
    // Card t_3f2da7be: request_restart is honored (deactivate -> re-scan ->
    // activate on the owner thread, RT parked across the gap); request_process
    // stays a documented latched no-op. Fixture = scripts/porting/
    // v1026_clap_restart_fixture.c (committed ELF + PE twins).

    fn v1026_fixture() -> PathBuf {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/v1026")
            .join(if cfg!(windows) { "v1026-restart-win.clap" } else { "v1026-restart.clap" });
        assert!(
            p.is_file(),
            "v1026 fixture missing: {} (run scripts/porting/v1026_build_fixtures.sh)",
            p.display()
        );
        p
    }

    /// One internal block through the RT path; returns (input, output).
    fn v1026_block(e: &ClapStageEntry, phase: f32) -> (Vec<f32>, Vec<f32>) {
        let n = crate::vsthost::VST_BLOCK;
        let inp: Vec<f32> = (0..n).map(|i| (((i as f32) + phase) * 0.05).sin()).collect();
        let mut out = vec![-999.0f32; n];
        crate::vsthost::StageEntry::process(e, &inp, &mut out);
        (inp, out)
    }

    /// The pin: a plugin that calls host->request_restart ONCE (from its
    /// process(), i.e. the audio thread) sees exactly one deactivate and one
    /// re-activate (2 activates total: open + restart), one stop and a
    /// re-start, NEVER a process() while inactive/stopped, and audio keeps
    /// flowing sample-exactly across the whole sequence. The restart is
    /// LATCHED by the callback (deactivates still 0 until the owner pump
    /// runs). PRE-FIX: request_restart was a no-op -> deactivates == 0,
    /// activates == 1 forever.
    #[test]
    fn v1026_clap_request_restart_deactivates_and_reactivates_once() {
        let p = v1026_fixture();
        let e = open(&p, Some("com.slooper.fixture-restart"), 48_000, None, None)
            .expect("v1026 restart clap opens");
        assert_eq!(e.plug_value(10), Some(1.0), "open activates once");
        // Blocks 1-3: the plugin requests the restart from process() on #3.
        for k in 0..5 {
            let (i, o) = v1026_block(&e, k as f32 * 7.0);
            assert_eq!(i, o, "block {k}: pre-restart echo exact");
        }
        assert_eq!(e.plug_value(16), Some(1.0), "plugin asked for exactly one restart");
        // LATCHED, not performed from the callback / RT thread:
        assert_eq!(e.plug_value(11), Some(0.0), "no deactivate before the owner pump runs");
        assert!(e.host_slot.restart_pending.load(Ordering::SeqCst), "request latched on the slot");
        let blocks_before = e.plug_value(14).unwrap();
        // The owner-thread pump performs it.
        pump_services();
        assert!(!e.host_slot.restart_pending.load(Ordering::SeqCst), "latch consumed");
        assert_eq!(e.plug_value(11), Some(1.0), "exactly one deactivate");
        assert_eq!(e.plug_value(10), Some(2.0), "re-activated: open + restart = 2 activates");
        assert_eq!(e.plug_value(13), Some(1.0), "processing stopped once before deactivate");
        // Audio keeps flowing afterwards; processing re-starts on the RT thread.
        for k in 0..6 {
            let (i, o) = v1026_block(&e, 100.0 + k as f32 * 3.0);
            assert_eq!(i, o, "post-restart block {k}: echo exact (audio keeps flowing)");
        }
        assert_eq!(e.plug_value(12), Some(2.0), "start_processing re-run once after the restart");
        assert!(e.plug_value(14).unwrap() >= blocks_before + 6.0, "plugin processes again");
        assert_eq!(e.plug_value(15), Some(0.0), "never process() while inactive / not processing");
        assert_eq!(e.plug_value(16), Some(1.0), "no second restart request");
        assert!(!e.is_dead(), "a clean restart does not park the entry");
        // Idempotent: further pumps do nothing.
        pump_services();
        assert_eq!(e.plug_value(11), Some(1.0), "no spurious second deactivate");
    }

    /// A restart whose audio-ports configuration CHANGED while deactivated
    /// (the exact reason plugins request restarts) must not keep presenting
    /// the old-sized port arrays (process.h count rule — the v1021/v1023 UB
    /// class): the entry is PARKED dead, the plugin is never process()'d
    /// again, and the output stays finite instead of UB.
    #[test]
    fn v1026_clap_restart_with_changed_ports_parks_entry() {
        let p = v1026_fixture();
        let e = open(&p, Some("com.slooper.fixture-restart-grow"), 48_000, None, None)
            .expect("v1026 grow clap opens");
        for k in 0..4 {
            v1026_block(&e, k as f32);
        }
        assert!(!e.is_dead());
        pump_services();
        assert!(e.is_dead(), "ports changed across the restart -> parked dead");
        let blocks = e.plug_value(14).unwrap();
        for k in 0..3 {
            let (_i, o) = v1026_block(&e, 50.0 + k as f32);
            assert!(o.iter().all(|v| v.is_finite()), "parked output stays finite");
        }
        assert_eq!(e.plug_value(14), Some(blocks), "a parked plugin is never process()'d again");
        assert_eq!(e.plug_value(15), Some(0.0), "and never process()'d while inactive");
    }

    /// Source pin (unique-call-site needles, concat!-split so this block's
    /// own literals never satisfy them; comment lines skipped): the host
    /// vtable wires the real restart latch, the RT path never calls
    /// deactivate/activate, and exactly ONE production deactivate call site
    /// exists (service_restart, reached from the pump).
    #[test]
    fn v1026_request_restart_wired_and_rt_path_never_deactivates() {
        let src = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/claphost.rs"));
        let active = |region: &str, needle: &str| {
            region.lines().any(|l| !l.trim_start().starts_with("//") && l.contains(needle))
        };
        let o0 = src.find(concat!("fn open_", "inner(")).expect("open_inner");
        let open_region = &src[o0..o0 + 6000];
        assert!(active(open_region, concat!("request_restart: host_request_", "restart,")));
        assert!(active(open_region, concat!("request_process: host_request_", "process,")));
        assert!(!active(open_region, concat!("request_restart: host_", "noop")));
        let r0 = src
            .find(concat!("unsafe fn process_block(&self, s: &mut ", "RtState)"))
            .expect("process_block");
        let r1 = src[r0..]
            .find(concat!("// ====================================================== StageEntry", " impl"))
            .map(|i| r0 + i)
            .expect("end of process_block region");
        let rt = &src[r0..r1];
        assert!(!active(rt, concat!("(*self.plugin).", "deactivate")), "RT path must never deactivate");
        assert!(!active(rt, concat!("(*self.plugin).", "activate")), "RT path must never activate");
        let d = src.matches(concat!("((*plugin).", "deactivate)(plugin)")).count();
        assert_eq!(d, 1, "exactly one production deactivate call site (service_restart)");
        let ps = src.find(concat!("pub(crate) fn pump_", "services()")).expect("pump_services");
        let pump = &src[ps..ps + 4000];
        assert!(active(pump, concat!("service_", "restart(&slot, plugin)")), "pump must run the restart");
    }

    /// The committed Windows twin is a PE32+ DLL exporting clap_entry
    /// (byte checks on BOTH lanes; the selector bites on Windows) — v1023
    /// doctrine.
    #[test]
    fn v1026_win_restart_clap_fixture_is_committed_pe_with_entry() {
        let w = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v1026/v1026-restart-win.clap");
        let b = std::fs::read(&w).expect("committed v1026 Windows CLAP fixture");
        assert_eq!(&b[..2], b"MZ", "DOS header");
        let pe = u32::from_le_bytes(b[0x3c..0x40].try_into().unwrap()) as usize;
        assert_eq!(&b[pe..pe + 4], b"PE\0\0", "PE signature");
        assert!(b.windows(10).any(|w| w == b"clap_entry"), "exports clap_entry");
    }

    // ================================================================ v610
    // Comment-sweep pins (card t_4031462f). The sweep rewrote doc comments that
    // had drifted from the code; these pins keep the byte-exact id strings the
    // comments cite honest and keep the retired claims from coming back.

    fn v610_header(rel: &str) -> String {
        std::fs::read_to_string(format!(
            "{}/vendor/clap-headers/include/clap/{rel}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap_or_else(|e| panic!("read vendored header {rel}: {e}"))
    }

    /// Every extension / factory id and windowing-API string the host answers
    /// or passes is byte-exact against the vendored 1.2.2 headers (the comment
    /// at `CLAP_EXT_GUI_C` used to cite a pin, `v259_clap_gui_header_parity`,
    /// that never existed). Each assert pairs the Rust constant with the
    /// header line that DEFINES it, so a one-sided edit goes red.
    #[test]
    fn v610_clap_ext_ids_match_vendored_headers() {
        let gui = v610_header("ext/gui.h");
        let preset = v610_header("ext/preset-load.h");
        let disc = v610_header("factory/preset-discovery.h");
        let timer = v610_header("ext/timer-support.h");
        let fd = v610_header("ext/posix-fd-support.h");
        let q = |s: &str| format!("\"{s}\"");
        let pairs: [(&str, &CStr, &str); 7] = [
            ("clap.gui", ffi::CLAP_EXT_GUI_C, gui.as_str()),
            ("clap.preset-load/2", ffi::CLAP_EXT_PRESET_LOAD_C, preset.as_str()),
            ("clap.preset-load.draft/2", ffi::CLAP_EXT_PRESET_LOAD_COMPAT_C, preset.as_str()),
            ("clap.preset-discovery-factory/2", ffi::CLAP_PRESET_DISCOVERY_FACTORY_ID_C, disc.as_str()),
            ("clap.preset-discovery-factory/draft-2", ffi::CLAP_PRESET_DISCOVERY_FACTORY_ID_COMPAT_C, disc.as_str()),
            ("clap.timer-support", ffi::CLAP_EXT_TIMER_SUPPORT_C, timer.as_str()),
            #[cfg(unix)]
            ("clap.posix-fd-support", ffi::CLAP_EXT_POSIX_FD_SUPPORT_C, fd.as_str()),
            #[cfg(not(unix))]
            ("clap.posix-fd-support", c"clap.posix-fd-support", fd.as_str()),
        ];
        for (want, got, header) in pairs {
            assert_eq!(got.to_str().unwrap(), want, "host constant drifted from {want}");
            assert!(
                header.contains(&q(want)),
                "vendored header no longer defines {want:?} — the host would answer a dead id"
            );
        }
        // The native windowing API string the host creates the editor with.
        let (api, header_api) = if cfg!(unix) { ("x11", "CLAP_WINDOW_API_X11[] = \"x11\"") } else { ("win32", "CLAP_WINDOW_API_WIN32[] = \"win32\"") };
        assert_eq!(ffi::CLAP_WINDOW_API_NATIVE_C.to_str().unwrap(), api);
        assert!(gui.contains(header_api), "gui.h lost the {api} api string");
    }

    /// NEGATIVE polarity for the claims v610 retired from the doc comments of
    /// the three files in scope. Needles are concat-split so this pin cannot
    /// satisfy itself, and the source is read at RUN time (a comment edit that
    /// re-asserts the old state fails here, not on a reviewer's memory).
    /// v750 (card t_287c370c): the FIRST event-carrying block of a fresh
    /// CLAP entry allocates nothing on the RT thread. MEASURED before the
    /// fix (this same pin, asserting nothing): first event block 9 allocs,
    /// second 0, event-free 0 — `pending`/`deliver`/`inbuf_data.ptrs` were
    /// `Vec::new()` and grew lazily inside `process` (the VST twin's v595
    /// class).
    #[test]
    fn v750_first_event_block_is_alloc_free() {
        let e = fixture_entry("sine");
        let inp = vec![0.0f32; VST_BLOCK];
        let mut outp = vec![0.0f32; VST_BLOCK];
        let evs = [(8usize, [0x90u8, 60, 100]), (16, [0xB0, 7, 99]), (24, [0x80, 60, 0])];
        let n1 = crate::testing_alloc::allocs_during(|| e.process_with_midi(&inp, &mut outp, &evs));
        let n2 = crate::testing_alloc::allocs_during(|| e.process_with_midi(&inp, &mut outp, &evs));
        assert_eq!(n1, 0, "first event block allocated {n1} time(s) on the RT thread");
        assert_eq!(n2, 0, "steady-state event block allocated {n2} time(s)");
    }

    /// v750: the output-event list keeps its historic accept/refuse answer
    /// after the write-only ring behind it was removed (a refused event is
    /// the plugin's only feedback channel here), and tolerates a NULL ctx.
    #[test]
    fn v750_out_try_push_accept_refuse_contract() {
        let list = ffi::ClapOutputEvents { ctx: std::ptr::null_mut(), try_push: cb_out_try_push };
        let mut raw = [0u8; ffi::EVENT_SLOT + 8];
        let hdr = raw.as_mut_ptr() as *mut ffi::ClapEventHeader;
        let push = |size: u32| unsafe {
            (*hdr).size = size;
            cb_out_try_push(&list, hdr as *const ffi::ClapEventHeader)
        };
        assert!(!push(0), "a zero-size header is refused");
        assert!(push(std::mem::size_of::<ffi::ClapEventHeader>() as u32), "a header-only event is accepted");
        assert!(push(ffi::EVENT_SLOT as u32), "exactly one slot is accepted");
        assert!(!push(ffi::EVENT_SLOT as u32 + 1), "larger than a slot is refused");
    }

    /// v750: single-home / retired-item source pin. Source-scan with the
    /// needles assembled at run time (the pin's own text never contains
    /// them whole). Each polarity is sabotage-proven by hand-edit.
    #[test]
    fn v750_debt_sweep_items_stay_retired() {
        let root = env!("CARGO_MANIFEST_DIR");
        let rd = |f: &str| {
            let s = std::fs::read_to_string(format!("{root}/{f}")).unwrap_or_else(|e| panic!("read {f}: {e}"));
            // Whole file: vstedit/mod.rs carries an EARLIER #[cfg(test)] module,
            // so a first-cfg(test) tail cut would hide the new helper block.
            s.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n")
        };
        // 1. the write-only output ring is gone
        let c = rd("src/claphost.rs");
        for n in [["struct ", "OutBuf"].concat(), ["const ", "OUT_RING"].concat(), ["outbuf", "_data"].concat()] {
            assert!(!c.contains(&n), "retired output ring {n:?} is back in claphost.rs");
        }
        // 2. the VST2/VST3 twin helpers have exactly ONE home (vstedit/mod.rs)
        let m = rd("src/vstedit/mod.rs");
        for n in ["fn edit_rect(", "fn edit_rect_locked(", "fn id_cell_index(", "fn route_param_edits3(", "struct ERect"] {
            assert_eq!(m.matches(n).count(), 1, "{n} must have exactly one home in vstedit/mod.rs");
            for twin in ["src/vstedit/x11.rs", "src/vstedit/win32.rs"] {
                assert!(!rd(twin).contains(n), "{twin} re-forked {n}");
            }
        }
        // 3. ffiguard::GUARD (zero readers) stays gone
        let g = rd("src/ffiguard.rs");
        assert!(!g.contains(&["pub const ", "GUARD"].concat()), "ffiguard::GUARD is back");
    }

    #[test]
    fn v610_retired_comment_claims_stay_out() {
        let root = env!("CARGO_MANIFEST_DIR");
        let files = ["src/claphost.rs", "src/vstedit/x11.rs", "src/vstedit/win32.rs", "src/vstedit/mod.rs", "src/ffiguard.rs"];
        let retired: [(String, &str); 6] = [
            (format!("{} are ignored (same as", "Latency reports"), "latency IS unconsumed on every backend; the doc must say NO compensation (card t_473f1089)"),
            (format!("CLAP editors are {} state machines", "MAIN-thread"), "v266 moved CLAP editors onto the clap-gui owner thread"),
            (format!("{}`App::update`)", "thread ("), "App::update no longer pumps CLAP editors (v266)"),
            (format!("{}`v102_xattr_offsets_pinned`", "pinned by the "), "the pin is named v102_xattr_map_state_pin"),
            (format!("{}`v259_clap_gui_header_parity`", "pinned by "), "the pin is v610_clap_ext_ids_match_vendored_headers"),
            (format!("{} until the v47 dock integration", "via `SLOOPER_WIN_EMBED`"), "W8b p2 shipped; the Settings switch exists"),
        ];
        for f in files {
            // Production + test prose both: comments are the subject.
            let src = std::fs::read_to_string(format!("{root}/{f}")).unwrap_or_else(|e| panic!("read {f}: {e}"));
            for (needle, why) in &retired {
                // This test module's own table lives in claphost.rs; its needles
                // are runtime-assembled so the source never contains them whole.
                assert!(!src.contains(needle.as_str()), "{f}: retired claim {needle:?} is back — {why}");
            }
        }
        // And the positive side of the same sweep: the module doc names the real
        // owner thread and the no-compensation fact.
        let c = std::fs::read_to_string(format!("{root}/src/claphost.rs")).unwrap();
        for needle in ["clap-gui` owner thread", "NO plugin-delay compensation"] {
            assert!(c.contains(needle), "claphost module doc lost {needle:?}");
        }
    }

    /// v1023 (card t_18c8b380): the committed 3-output-port CLAP fixture
    /// (BOTH OSes run the committed binary — v520/v710 doctrine; CI never
    /// compiles C).
    fn v1023_fixture() -> PathBuf {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/v1023")
            .join(if cfg!(windows) { "v1023-3out-win.clap" } else { "v1023-3out.clap" });
        assert!(
            p.is_file(),
            "v1023 fixture missing: {} (run scripts/porting/v1023_build_fixtures.sh)",
            p.display()
        );
        p
    }

    /// v1023 (card t_18c8b380): the process call must present EXACTLY the
    /// plugin's DECLARED output-port count (clap process.h: "Audio buffers,
    /// they must have the same count as specified by
    /// clap_plugin_audio_ports->count()"), every extra entry must arrive as
    /// a REAL writable silent buffer (the plugin WRITES outputs — a
    /// null-data descriptor there segfaults every descriptor-trusting
    /// plugin), and the main output must still drain sample-exactly.
    /// PRE-FIX this is RED three ways: the host passed count 1 (id 10 reads
    /// 1.0, not 3.0), the extra entries were never presented (id 11 reads
    /// 0.0 writable, id 14 reads 0 aux writes), and the fixture's echo
    /// still drained (id 12 > 0 — the pre-fix path fed port 0 fine).
    #[test]
    fn v1023_clap_audio_outputs_count_matches_declared_ports() {
        let p = v1023_fixture();
        let e = open(&p, Some("com.slooper.fixture-3out"), 48_000, None, None)
            .expect("v1023 3-out clap opens");
        let n = crate::vsthost::VST_BLOCK;
        let inp: Vec<f32> = (0..n).map(|i| ((i as f32) * 0.05).sin()).collect();
        let mut outp = vec![-999.0f32; n];
        crate::vsthost::StageEntry::process(&*e, &inp, &mut outp);
        // Vacuity guard: the plugin actually ran.
        assert!(e.plug_value(13).unwrap_or(0.0) >= 1.0, "fixture processed a block");
        // THE fix: the presented count == the DECLARED port count (3).
        assert_eq!(
            e.plug_value(10),
            Some(3.0),
            "audio_outputs_count must equal the declared 3 output ports"
        );
        // Every extra declared port arrived as a real writable buffer...
        assert_eq!(e.plug_value(11), Some(2.0), "both extra ports presented writable");
        // ...and this fixture DID write them (non-vacuous)...
        assert!(e.plug_value(14).unwrap_or(0.0) > 0.0, "aux outputs were written");
        // ...no null-data descriptor among the declared ports.
        assert_eq!(e.plug_value(15), Some(0.0), "no null-data extra entry");
        // Main output drains sample-exactly (the echo); aux energy never leaks.
        let mut worst = 0f32;
        for i in 0..n {
            worst = worst.max((outp[i] - inp[i]).abs());
        }
        assert!(worst < 1e-5, "main output != sample-exact echo (worst {worst})");
        assert!(e.plug_value(12).unwrap_or(0.0) > 0.0, "main feed observed");
    }

    /// v1023: the committed Windows twin is a PE32+ DLL exporting
    /// clap_entry (byte-level checks run on BOTH lanes so Linux CI guards
    /// the binary; the selector assert only bites on Windows) — the v261
    /// t_51dc050f doctrine applied to the 3-out fixture.
    #[test]
    fn v1023_win_3out_clap_fixture_is_committed_pe_with_entry() {
        let w = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v1023/v1023-3out-win.clap");
        let b = std::fs::read(&w).expect("committed v1023 Windows CLAP fixture");
        assert_eq!(&b[..2], b"MZ", "DOS header");
        let pe = u32::from_le_bytes(b[0x3c..0x40].try_into().unwrap()) as usize;
        assert_eq!(&b[pe..pe + 4], b"PE\0\0", "PE signature");
        let machine = u16::from_le_bytes(b[pe + 4..pe + 6].try_into().unwrap());
        assert_eq!(machine, 0x8664, "x86-64 machine");
        let chars = u16::from_le_bytes(b[pe + 22..pe + 24].try_into().unwrap());
        assert_ne!(chars & 0x2000, 0, "IMAGE_FILE_DLL");
        assert!(b.windows(10).any(|x| x == b"clap_entry"), "exports clap_entry");
        assert!(
            b.windows(24).any(|x| x == b"com.slooper.fixture-3out"),
            "carries the 3-out descriptor"
        );
        if cfg!(windows) {
            assert_eq!(v1023_fixture(), w, "Windows selects the PE twin");
            let e = open(&w, Some("com.slooper.fixture-3out"), 48_000, None, None)
                .expect("PE fixture loads via LoadLibrary");
            let n = crate::vsthost::VST_BLOCK;
            crate::vsthost::StageEntry::process(&*e, &vec![0.0f32; n], &mut vec![0.0f32; n]);
            assert_eq!(
                e.plug_value(10),
                Some(3.0),
                "PE twin presents the declared 3 output ports too"
            );
        }
    }
}
