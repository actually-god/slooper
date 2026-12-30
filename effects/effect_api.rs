// ============================================================ slooper ==
// effect_api.rs — the slooper effect ABI, version 1.
//
// THIS FILE IS NOT AUTHORED BY HAND AS A STANDALONE PROGRAM. It is a shared
// contract, written once into every effects folder by slooper itself and
// embedded in the binary — the copy in the slooper source tree
// (effects/effect_api.rs) is the single source of truth. Effect
// scripts pull it in with:
//
//     include!("effect_api.rs");
//
// because that resolves next to the script, where slooper keeps a fresh
// copy. Never edit the copy inside your effects folder — if slooper
// rewrites it (or the version number below changes), your effect adapts.
//
// ---------------------------------------------------------------------------
// What an effect is
// ---------------------------------------------------------------------------
// An effect script is one standalone Rust file. slooper compiles each
// valid `*.rs` file in the effects folder with:
//
//     rustc --edition 2021 --crate-type cdylib <file>
//
// loads the result, and calls your functions per audio sample, on the audio
// thread, for every loop that has the effect enabled. Per loop, per effect
// slot, an independent *instance* is created via `create` and torn down via
// `destroy`; each instance owns whatever state it needs (counters, delay
// lines, filters …).
//
// ---------------------------------------------------------------------------
// REQUIRED pieces (an effect without these is not valid)
// ---------------------------------------------------------------------------
// 1. `pub static DESC: EffectInfoV1` — the description block below.
//    `name` is the only field you must give real text: it is what the GUI
//    shows next to the toggle and in the loop row.
// 2. `#[no_mangle] pub extern "C" fn slooper_effect_info() -> *const EffectInfoV1`
//    — the entry point slooper looks for. One line, see the template.
// 3. The three functions wired into DESC:
//    - `create`     (sample_rate) -> state pointer. Called once per enabled
//                   instance. Return core::ptr::null_mut() to signal failure
//                   (the effect then passes audio through).
//    - `destroy`    (state)       — free what `create` allocated.
//    - `process`    (state, input_sample, params) -> output_sample.
//                   Called once per sample on the audio thread. MUST be
//                   allocation-free, must never block (no locks, I/O, sleep),
//                   and must never panic. `params` points to `n_params`
//                   f32 values (the sliders; read them, never write).
//
// ---------------------------------------------------------------------------
// OPTIONAL pieces
// ---------------------------------------------------------------------------
// - `author`, `description`: shown as hover text in the effects window.
//   Use core::ptr::null() when you have nothing to show.
// - Parameters: up to SLOOPER_MAX_PARAMS entries in the `params` array.
//   Each one becomes a labelled slider in the effect's AUTO child window,
//   clamped to [min, max], seeded with `default`. To ADD a parameter:
//   append an `EffectParamV1` entry, raise `n_params`, and read
//   `*params.add(K)` in `process`.
//   To REMOVE one: delete the entry, lower `n_params`, drop its use.
//   Keep the array indices and the `process` reads in sync — slooper
//   validates `n_params <= SLOOPER_MAX_PARAMS` but cannot know which
//   index you meant. A slider with min == max renders inert; that is fine.
// - A CUSTOM child GUI (curve displays, drag handles, live meters): export
//   the optional `slooper_effect_gui` symbol — see the GUI contract at
//   the bottom of this file. Everything else stays exactly as-is, so old
//   scripts are untouched by it.
//
// ---------------------------------------------------------------------------
// How to check your effect is VALID
// ---------------------------------------------------------------------------
// Slooper marks a script valid only when ALL of this succeeds:
//   * it compiles with the command above (no `extern crate`s beyond std/core;
//     include! of effect_api.rs must resolve — keep the script in the folder),
//   * the library exports `slooper_effect_info`,
//   * DESC.abi == SLOOPER_EFFECT_ABI, name is non-null UTF-8 text,
//     n_params <= SLOOPER_MAX_PARAMS, and all three function pointers are
//     non-null.
// You can dry-run the compile yourself in the effects folder:
//     rustc --edition 2021 --crate-type cdylib my_effect.rs
// and see every rejection reason in the effects window (invalid files are
// listed with the compiler/loader error). Inside slooper, toggling the
// effect on a loop proves `create` + `process` run live.
// ---------------------------------------------------------------------------

/// ABI version. Bumped only when this struct layout or the callback contract
/// changes incompatibly; slooper refuses effects built for another version.
pub const SLOOPER_EFFECT_ABI: u32 = 1;

/// Hard cap on params per effect (keeps the realtime param snapshot fixed
/// size; the auto GUI will not show more). Effects with a CUSTOM child GUI
/// (see the GUI contract at the bottom of this file) lay params out however
/// they like — the cap is on param count, not on widgets.
pub const SLOOPER_MAX_PARAMS: usize = 32;

/// One slider the auto child window rides per param: label + range + default.
#[repr(C)]
pub struct EffectParamV1 {
    /// Display label (required, non-null).
    pub label: *const core::ffi::c_char,
    /// Lowest allowed value; also the floor passed to `process`.
    pub min: f32,
    /// Highest allowed value. Must be >= `min`.
    pub max: f32,
    /// Value used when the effect is first enabled on a loop.
    pub default: f32,
}

/// The whole effect, as a C-ABI vtable. Plain data + plain function pointers
/// only — nothing from outside core/std may cross this boundary.
#[repr(C)]
pub struct EffectInfoV1 {
    /// Must be [`SLOOPER_EFFECT_ABI`].
    pub abi: u32,
    /// Display name in the GUI (REQUIRED, non-null).
    pub name: *const core::ffi::c_char,
    /// Optional author line (or null).
    pub author: *const core::ffi::c_char,
    /// Optional one-paragraph description (or null).
    pub description: *const core::ffi::c_char,
    /// Number of valid entries in `params` (0..=SLOOPER_MAX_PARAMS).
    pub n_params: u32,
    /// Param descriptors — null exactly when `n_params == 0`.
    pub params: *const EffectParamV1,
    /// Per-instance constructor. `sample_rate` is the engine rate in Hz (may
    /// be 0.0 when the audio backend was not up yet — size state lazily or
    /// guard divisions). Return null to fail (effect then passes audio
    /// through and shows an error).
    pub create: extern "C" fn(sample_rate: f64) -> *mut core::ffi::c_void,
    /// Per-instance destructor. Always called once per successful `create`.
    pub destroy: extern "C" fn(state: *mut core::ffi::c_void),
    /// Per-sample processing on the audio thread: one mono sample in, one
    /// out. `params` holds `n_params` f32 values, updated lock-free by the
    /// GUI at audio-block boundaries. Keep it cheap: this runs at the full
    /// sample rate while the loop plays.
    pub process:
        extern "C" fn(state: *mut core::ffi::c_void, input: f32, params: *const f32) -> f32,
}

// ---------------------------------------------------------------------------
// ABI v2: sidechain input
// ---------------------------------------------------------------------------
// A v2 effect is a v1 effect that ALSO can consume a per-track sidechain
// signal (SC): the summed audio of other tracks the user routed to this
// track's strip (mixer: "sidechain in"). Sidechaining is how one track
// keys another's dynamics — a kick ducking a pad, a vocal keying a reverb.
//
// A v2 script exports ONE extra symbol alongside the usual v1 one:
//
//     #[no_mangle]
//     pub extern "C" fn slooper_effect_info_v2() -> *const EffectInfoV2 { &DESC2 }
//
// The loader tries that symbol first and falls back to
// `slooper_effect_info` (v1) forever — existing scripts never change.
// When the host has no SC feed routed to the track, `sc` is exactly 0.0.
//
// Feed rules (docs/SIDECHAIN.md has the full picture):
//   * `sc` is MONO — the key row for THIS SLOT, taken from the PREVIOUS
//     render block (one block of detection latency, ~21 ms at 1024/48k;
//     standard practice, inaudible on any envelope). Since v189/v207
//     the row is PER-CONSUMER: sources picked on the effect itself
//     (mixer SC popup, per-effect scope) feed it EXCLUSIVELY; with no pick on the
//     slot it is the strip's track-level sidechain sum (default law).
//   * SC never loops within a block, so mutual sends can never self-oscillate.
//   * Silence on the SC bus is a hard 0.0 — gate on `sc != 0.0` only if a
//     plugin-semantics "no key means bypass" is wanted; envelope followers
//     just see silence.
pub const SLOOPER_EFFECT_ABI_V2: u32 = 2;

/// A v1 layout with one extra entry point appended. The first fields are
/// bit-identical to [`EffectInfoV1`] (a v2 struct may be read by an older
/// host as valid v1 — the extra pointer at the end is never touched).
#[repr(C)]
pub struct EffectInfoV2 {
    /// Must be [`SLOOPER_EFFECT_ABI_V2`].
    pub abi: u32,
    pub name: *const core::ffi::c_char,
    pub author: *const core::ffi::c_char,
    pub description: *const core::ffi::c_char,
    pub n_params: u32,
    pub params: *const EffectParamV1,
    pub create: extern "C" fn(sample_rate: f64) -> *mut core::ffi::c_void,
    pub destroy: extern "C" fn(state: *mut core::ffi::c_void),
    pub process:
        extern "C" fn(state: *mut core::ffi::c_void, input: f32, params: *const f32) -> f32,
    /// Same as `process`, plus the sidechain sample for THIS output sample.
    /// A v2 effect MUST do its real work here; `process` is kept as the
    /// graceful fallback (return `input`) for hosts that predate v2.
    pub process_sc:
        extern "C" fn(state: *mut core::ffi::c_void, input: f32, params: *const f32, sc: f32) -> f32,
}

// ---------------------------------------------------------------------------
// ABI v3: stereo field
// ---------------------------------------------------------------------------
// A v3 effect is a v2 effect that ALSO processes a stereo pair. Export a
// third entry point beside the other two:
//
//     #[no_mangle]
//     pub extern "C" fn slooper_effect_info_v3() -> *const EffectInfoV3 { &DESC3 }
//
// The loader tries v3 first, then v2, then v1 — existing scripts never
// change. The v3 prefix is bit-identical to v2, so a v2 host still reads
// a v3 struct as a valid v2 one.
//
// What the host guarantees (tier-3 rule, mirror of the v2 contract):
//   * The chain bus turns STEREO only in the sense that `process_st`
//     receives a left and a right sample and returns a left plus a right
//     (through `out_r`). Sources upstream are MONO: the first slot of a
//     chain always sees l == r, and a mono stage is fed the mid
//     (l+r)*0.5 and has its output replace BOTH sides.
//   * The pair the effect emits survives to the track pan (dual-mono
//     law: l*pan_l into the mix left, r*pan_r into the mix right), so a
//     spreader/panner's image is real — but only in the LIVE mix.
//     Offline renders and preview bounces are mono: they feed the stereo
//     slot (mid, mid) and keep its LEFT output (documented fold).
//   * `sc` keeps its full v2 meaning (0.0 when no send is routed).
//   * A v3 effect MUST still export v1 `process` (return `input`) and,
//     in practice, a real `process_sc` too — every older entry stays a
//     valid graceful fallback.
//   * Time-based math stays SAMPLE-exact: block sizes run ~1 ms (RT) to
//     seconds (preview bounce).
pub const SLOOPER_EFFECT_ABI_V3: u32 = 3;

/// A v2 layout with one extra entry point appended (prefix bit-identical
/// to [`EffectInfoV2`]).
#[repr(C)]
pub struct EffectInfoV3 {
    /// Must be [`SLOOPER_EFFECT_ABI_V3`].
    pub abi: u32,
    pub name: *const core::ffi::c_char,
    pub author: *const core::ffi::c_char,
    pub description: *const core::ffi::c_char,
    pub n_params: u32,
    pub params: *const EffectParamV1,
    pub create: extern "C" fn(sample_rate: f64) -> *mut core::ffi::c_void,
    pub destroy: extern "C" fn(state: *mut core::ffi::c_void),
    pub process:
        extern "C" fn(state: *mut core::ffi::c_void, input: f32, params: *const f32) -> f32,
    pub process_sc:
        extern "C" fn(state: *mut core::ffi::c_void, input: f32, params: *const f32, sc: f32) -> f32,
    /// Stereo step. `l`/`r` are this sample's chain pair, `sc` the v2
    /// sidechain sample. Return the LEFT output; write the RIGHT through
    /// `out_r` (never null — the host passes a real address). Do not
    /// assume l == r: your own output pair feeds the NEXT slot's input.
    pub process_st: extern "C" fn(
        state: *mut core::ffi::c_void,
        l: f32,
        r: f32,
        params: *const f32,
        sc: f32,
        out_r: *mut f32,
    ) -> f32,
}

// ---------------------------------------------------------------------------
// ABI v4: transport sync + param display metadata
// ---------------------------------------------------------------------------
// A v4 effect is a v3 effect that ALSO receives transport/song position
// pushes and (optionally) publishes display metadata for its sliders.
// Export a fourth entry point beside the other three:
//
//     #[no_mangle]
//     pub extern "C" fn slooper_effect_info_v4() -> *const EffectInfoV4 { &DESC4 }
//
// The loader tries v4 first, then v3, v2, v1 — existing scripts never
// change. The v4 prefix is bit-identical to v3, so a v3 host still reads
// a v4 struct as a valid v3 one. Because the v3 prefix is REQUIRED, every
// v4 script implements all four entry points — a script that wants ONLY
// the metadata (no real stereo processing) implements `process_st` as the
// documented mono graceful fallback (process the mid, return it for both
// sides) and sets the appended `stereo` flag to 0.
//
// Transport sync (the scrub / retrigger-class capability):
//   * When `set_sync` is non-null the host calls it ONCE PER AUDIO BLOCK,
//     on the audio thread, before any `process`/`process_st` sample call
//     of that block, with a `SyncInfoV1` describing the block start.
//     Offline renders and preview bounces push it once per chain pass
//     with `playing = 1` and the pass's window origin as `pos_samples`.
//   * The push marks the block START only. Between pushes, a tempo-synced
//     script advances its own phase SAMPLE-EXACTLY:
//         beats_per_sample = bpm / (60.0 * sample_rate)
//     — at `set_sync` store `self.beats = s.pos_beats; self.in_block = 0`,
//     in process: `let b = self.beats + self.in_block as f64 * bps;
//     self.in_block += 1;`. Block sizes run ~1 ms (RT) to seconds
//     (offline passes), and the self-advance keeps every scheduling
//     sample-exact across the whole pass.
//   * `playing == 0` means the transport is stopped: freeze your phase
//     (do NOT self-advance), and re-anchor whenever a push arrives.
//     Positions are timeline samples from project origin; a loop wrap or
//     seek shows up as a jump in `pos_samples` on the next push.
//
// Param metadata: `param_meta` points at `n_params` `ParamMetaV1`
// entries (null = none, everything default). It changes ONLY how the
// host's AUTO slider window looks and snaps; scripted GUIs draw whatever
// they like, and `process` must still quantize mode params itself (the
// labels mirror the quantization, they do not create it).
pub const SLOOPER_EFFECT_ABI_V4: u32 = 4;

/// `SyncInfoV1::abi` value (versioned independently of the effect ABI).
pub const SLOOPER_SYNC_ABI: u32 = 1;

/// One transport/song position push. Plain data; valid only for the
/// duration of the `set_sync` call — COPY what you need into your state.
#[repr(C)]
pub struct SyncInfoV1 {
    /// Must be [`SLOOPER_SYNC_ABI`].
    pub abi: u32,
    /// 1 = the transport is running for this block; 0 = stopped (the
    /// host still pushes when stopped/seeking, so you can re-anchor).
    pub playing: u32,
    /// Engine sample rate in Hz (0.0 only before the backend is up).
    pub sample_rate: f64,
    /// Project tempo in BPM (the metro/automation tempo — automation
    /// tempo clips change it live).
    pub bpm: f64,
    /// Time-signature numerator (beats per bar, default 4).
    pub beats_per_bar: f64,
    /// Timeline position of THIS BLOCK'S FIRST SAMPLE, samples from
    /// project origin (never negative).
    pub pos_samples: i64,
    /// Same position in musical beats: pos_samples * bpm / (60 * sr).
    pub pos_beats: f64,
}

// `SyncInfoV1` unit conventions for `ParamMetaV1::unit`.
pub const SLOOPER_UNIT_NONE: u32 = 0;
pub const SLOOPER_UNIT_PERCENT: u32 = 1;
pub const SLOOPER_UNIT_DB: u32 = 2;
pub const SLOOPER_UNIT_HZ: u32 = 3;
pub const SLOOPER_UNIT_MS: u32 = 4;
pub const SLOOPER_UNIT_SEMITONES: u32 = 5;
pub const SLOOPER_UNIT_BEATS: u32 = 6;
pub const SLOOPER_UNIT_TIMES: u32 = 7; // multiplier, rendered "1.50x"
pub const SLOOPER_UNIT_SAMPLES: u32 = 8;
pub const SLOOPER_UNIT_SECONDS: u32 = 9;

/// `ParamMetaV1::flags`: `process` drops the fraction of this enum param
/// (`v as i32`) instead of rounding it. The host then shows the choice that
/// is playing for a value between two of them. Older hosts ignore the flag.
pub const SLOOPER_PARAM_FLOOR: u32 = 1;

/// Display metadata for ONE slider (the auto window only).
#[repr(C)]
pub struct ParamMetaV1 {
    /// One of the `SLOOPER_UNIT_*` constants (0 = plain number).
    pub unit: u32,
    /// 0, or [`SLOOPER_PARAM_FLOOR`]. Leave the other bits 0.
    pub flags: u32,
    /// Non-zero: the auto window snaps the slider to `min + k*step` and
    /// scripts MUST quantize identically inside `process`, since an auto
    /// window can never be the only quantizer.
    pub step: f32,
    /// Enum labels, or null. With `n_labels = N >= 1` the param is an
    /// enum of N equally spaced values across [min, max] (N = 1 or
    /// min == max pins one value); label `i` names value
    /// `min + i*(max-min)/(N-1)`. The auto window draws a picker and
    /// shows the label instead of a number.
    pub labels: *const *const core::ffi::c_char,
    /// Number of valid entries in `labels` (max 32).
    pub n_labels: u32,
}

/// A v3 layout with the sync/metadata entries appended (prefix
/// bit-identical to [`EffectInfoV3`]).
#[repr(C)]
pub struct EffectInfoV4 {
    /// Must be [`SLOOPER_EFFECT_ABI_V4`].
    pub abi: u32,
    pub name: *const core::ffi::c_char,
    pub author: *const core::ffi::c_char,
    pub description: *const core::ffi::c_char,
    pub n_params: u32,
    pub params: *const EffectParamV1,
    pub create: extern "C" fn(sample_rate: f64) -> *mut core::ffi::c_void,
    pub destroy: extern "C" fn(state: *mut core::ffi::c_void),
    pub process:
        extern "C" fn(state: *mut core::ffi::c_void, input: f32, params: *const f32) -> f32,
    /// v4: NULLABLE (v3 required both). null = the host's documented
    /// fallback — `process` on the mid sample — exactly what a v1/v2
    /// effect ran through before it grew a v4 table. An effect MUST NOT
    /// hand in a stub here to fake capability: declare the fn or null.
    pub process_sc:
        Option<extern "C" fn(state: *mut core::ffi::c_void, input: f32, params: *const f32, sc: f32) -> f32>,
    /// v4: NULLABLE, same rule. null keeps the slot on the mono path
    /// (`is_stereo()` stays false; the mix gets mid-in / both-sides-out).
    pub process_st: Option<
        extern "C" fn(
            state: *mut core::ffi::c_void,
            l: f32,
            r: f32,
            params: *const f32,
            sc: f32,
            out_r: *mut f32,
        ) -> f32,
    >,
    /// 1 = `process_st` really processes the pair (the mixer/UI shows
    /// the (ST) tag, the bundle gate checks decorrelation); 0 = the mono
    /// graceful fallback (no tag — do not claim stereo you do not do).
    /// v3-era effects promoted to v4 must declare 1: they already ran
    /// the stereo path through their v3 table.
    pub stereo: u32,
    /// Block-rate transport push, called on the audio thread BEFORE any
    /// sample call of the block (null = no sync; metadata-only v4 is a
    /// legal effect). See the v4 header for the self-advance contract.
    pub set_sync: Option<extern "C" fn(state: *mut core::ffi::c_void, sync: *const SyncInfoV1)>,
    /// Per-param display metadata, `n_params` entries, or null.
    pub param_meta: *const ParamMetaV1,
}

// ---------------------------------------------------------------------------
// OPTIONAL: the child GUI (editor window) contract
// ---------------------------------------------------------------------------
// By default slooper gives every effect a child window with one slider
// per param — effects window / loop-row button → window, no GUI code
// needed. An effect that wants a CUSTOM editor exports ONE extra symbol:
//
//     #[no_mangle]
//     pub extern "C" fn slooper_effect_gui() -> *const EffectGuiV1 { &GUI }
//
// with a `GUI: EffectGuiV1` static (its own version field:
// SLOOPER_EFFECT_GUI_ABI). A full custom editor replaces the auto controls.
//
// To keep the host's sliders, units, pickers and gestures, export an inline
// VISUALIZER instead (same table and callbacks; no audio ABI change):
//
//     #[no_mangle]
//     pub extern "C" fn slooper_effect_viz() -> *const EffectGuiV1 { &VIZ }
//
// The host draws it between the preset strip and the auto controls, in one
// scrollable body. `want_width` is an opening hint, not a minimum width;
// the canvas follows the viewport. Height stays at the preferred size
// (90–520 points; smaller or non-finite hints default to 320). Use the
// actual `frame.width` / `frame.height` to lay out the drawing. Keep the
// parameter controls in the host; the canvas can read `api.get_param`.
//
// If both symbols exist, only `slooper_effect_gui` is used. The selected
// symbol must return a non-null static table with the matching GUI ABI;
// an invalid export rejects the script. A null `create` return declines
// the canvas and leaves the auto controls. With neither export (or on an
// older host that does not know `slooper_effect_viz`), auto controls remain.
//
// The child GUI is IMMEDIATE MODE, like the primitives below suggest:
// slooper calls your `draw` once per frame while the window is open.
// You receive
//   * `gs`     — your own per-window state (from `gui_create`), and
//   * `state`  — the AUDIO instance state (the same pointer `create`
//                returned for this loop's instance), so you can show live
//                data `process` publishes, and
//   * `frame`  — window size, mouse, time — and a `GuiApiV1` vtable of
//                drawing/interaction calls. Call them at the coordinates
//                you want (origin = canvas top-left, y down, points).
// Interaction returns 1 the frame the user changed something; you then
// push new values with `api.set_param(k, v)` — the same params `process`
// reads, so audio follows automatically (and slooper persists them).
//
// Mouse wheel: `gui_wheel(frame, api)` returns `(notches, ctrl)` while the
// pointer is over your canvas. When you act on a notch, call
// `gui_use_wheel(api)` in the same draw, so the window does not scroll too.
//
// Named choices: `gui_picker(api, [x, y, w, h], label, names, index)` draws a
// dropdown and returns the new index when the user picks another entry. Use it
// for a param with a few fixed settings; sliders are for continuous values.
// In an inline visualizer it takes the place of the host's row for that param.
//
// GUI-thread rules (relaxed vs. process, but real):
//   * Allocation, format!, Vec are OK here (60 fps UI code).
//   * NEVER block, and NEVER free instance state from here.
//   * `state` is owned by the audio thread: read/write ONLY through
//     atomics you placed in it (levels for a spectrum, a "gui open" flag
//     …). The editor holds an instance reference for the whole window
//     lifetime, so the pointer stays valid until `gui_destroy` returns.
//   * Keep drawing inside 0..frame.width / 0..frame.height.
// ---------------------------------------------------------------------------

/// Child-GUI ABI version (independent of the audio ABI above).
pub const SLOOPER_EFFECT_GUI_ABI: u32 = 1;

/// Host revision passed in [`GuiApiV1::abi`] from which the mouse wheel
/// reaches child GUIs. Older hosts pass 1, and their frame and api structs
/// end before the wheel fields: use [`gui_wheel`] and [`gui_use_wheel`],
/// which check this, instead of touching those fields directly.
pub const SLOOPER_GUI_HOST_WHEEL: u32 = 2;

/// Host revision from which [`GuiApiV1::picker`] exists. Call it through
/// [`gui_picker`], which checks this.
pub const SLOOPER_GUI_HOST_PICKER: u32 = 3;

/// Everything one `draw` call knows about the current frame. Plain data.
#[repr(C)]
pub struct GuiFrameV1 {
    /// Canvas size in points; lay out relative to these to stay resizable.
    pub width: f32,
    pub height: f32,
    /// Pointer position in canvas coordinates (valid when `mouse_inside`).
    pub mouse_x: f32,
    pub mouse_y: f32,
    /// 1 while the pointer is over the canvas / button pressed / pressed
    /// this frame / released this frame (left button).
    pub mouse_inside: u32,
    pub mouse_down: u32,
    pub mouse_pressed: u32,
    pub mouse_released: u32,
    /// Seconds since the window opened, and the previous frame's duration
    /// (clamped to sane values) — drive animations and envelope decays.
    pub time: f64,
    pub dt: f64,
    /// Frames drawn so far in this window.
    pub frame: u64,
    /// Audio engine sample rate in Hz (0.0 until the backend is up).
    pub sample_rate: f64,
    // ---- appended: host revision >= SLOOPER_GUI_HOST_WHEEL only ----
    /// Vertical wheel movement this frame in notches, positive = wheel up
    /// (touchpads report fractions). 0.0 unless the pointer is on the canvas.
    pub wheel: f32,
    /// 1 while Ctrl (Cmd) is held with the pointer on the canvas.
    pub ctrl: u32,
}

/// `(wheel notches, Ctrl held)` for this frame; `(0.0, false)` on a host
/// that does not deliver the wheel.
///
/// # Safety
/// `frame` and `api` must be the pointers this `draw` call received.
pub unsafe fn gui_wheel(frame: *const GuiFrameV1, api: *const GuiApiV1) -> (f32, bool) {
    if (*api).abi < SLOOPER_GUI_HOST_WHEEL {
        return (0.0, false);
    }
    ((*frame).wheel, (*frame).ctrl != 0)
}

/// Tell the host this frame's wheel movement was used, so the editor window
/// does not also scroll with it. Does nothing on an older host.
///
/// # Safety
/// `api` must be the pointer this `draw` call received.
pub unsafe fn gui_use_wheel(api: *const GuiApiV1) {
    if (*api).abi >= SLOOPER_GUI_HOST_WHEEL {
        ((*api).use_wheel)((*api).ctx);
    }
}

/// Dropdown for a param with a few named settings, in the slot `[x, y, w, h]`
/// (the one a slider would take). `names` are C strings that stay valid for
/// this call; `index` is the entry to show. Returns the new index the frame
/// the user picks another entry.
///
/// Work out `index` with the same rounding `process` uses, so that a value
/// between two settings shows the one that is playing. Pass the param's own
/// label: right-click automation finds the param by it.
///
/// An older host has no dropdown and shows a slider over the indices.
///
/// # Safety
/// `api` must be the pointer this `draw` call received, and every entry of
/// `names` null or a valid C string.
pub unsafe fn gui_picker(
    api: *const GuiApiV1,
    [x, y, w, h]: [f32; 4],
    label: &core::ffi::CStr,
    names: &[*const core::ffi::c_char],
    index: u32,
) -> Option<u32> {
    // Older tables are shorter: never form a reference to the entire table.
    let last = u32::try_from(names.len()).ok()?.checked_sub(1)?;
    let index = index.min(last);
    let mut picked = index;
    if (*api).abi >= SLOOPER_GUI_HOST_PICKER {
        ((*api).picker)((*api).ctx, x, y, w, h, label.as_ptr(), names.as_ptr(), last + 1, &mut picked);
    } else if last > 0 {
        let mut v = index as f32;
        ((*api).slider)((*api).ctx, x, y, w, h, label.as_ptr(), &mut v, 0.0, last as f32, 1.0);
        picked = v.round() as u32;
    }
    (picked != index).then_some(picked.min(last))
}

/// Immediate-mode canvas + param access. Every function takes the `ctx`
/// from [`GuiApiV1::ctx`] as its first argument — pass it through
/// untouched. Coordinates are canvas points (origin top-left, y down).
/// Colors are RGBA floats 0..1. The canvas background is a fixed dark fill
/// in both the light and dark app themes, so author colors for a dark ground.
#[repr(C)]
pub struct GuiApiV1 {
    /// Host GUI revision: [`SLOOPER_EFFECT_GUI_ABI`] or later (only ever
    /// grows by appending; see [`SLOOPER_GUI_HOST_WHEEL`] and
    /// [`SLOOPER_GUI_HOST_PICKER`]).
    pub abi: u32,
    /// Per-frame context token. Pass it as the first argument of EVERY
    /// call below: `(api.line)(api.ctx, …)`. Valid only during `draw`.
    pub ctx: *mut core::ffi::c_void,
    // ---- pure drawing (no interaction, drawn this frame only) ----
    /// One line segment.
    pub line: extern "C" fn(
        ctx: *mut core::ffi::c_void,
        x0: f32, y0: f32, x1: f32, y1: f32,
        width: f32, r: f32, g: f32, b: f32, a: f32,
    ),
    /// Polyline through `n` xy pairs (interleaved `[x0,y0,x1,y1,…]`);
    /// `closed` != 0 closes it (polygon outline).
    pub polyline: extern "C" fn(
        ctx: *mut core::ffi::c_void,
        xy: *const f32, n: u32, closed: u32,
        width: f32, r: f32, g: f32, b: f32, a: f32,
    ),
    /// Filled / outlined rectangle at (x, y) with size (w, h).
    pub rect_filled: extern "C" fn(
        ctx: *mut core::ffi::c_void,
        x: f32, y: f32, w: f32, h: f32, r: f32, g: f32, b: f32, a: f32,
    ),
    pub rect_stroke: extern "C" fn(
        ctx: *mut core::ffi::c_void,
        x: f32, y: f32, w: f32, h: f32,
        width: f32, r: f32, g: f32, b: f32, a: f32,
    ),
    /// Text at (x, y), `size` points tall; `align` 0=left 1=center 2=right
    /// around x, vertically centred on y. UTF-8.
    pub text: extern "C" fn(
        ctx: *mut core::ffi::c_void,
        x: f32, y: f32, size: f32, align: u32,
        r: f32, g: f32, b: f32, a: f32, s: *const core::ffi::c_char,
    ),
    /// Width of `s` in points at `size` — lay out labels without guessing.
    pub text_width: extern "C" fn(
        ctx: *mut core::ffi::c_void, size: f32, s: *const core::ffi::c_char,
    ) -> f32,
    // ---- interaction widgets (return 1 the frame the user changed) ----
    //
    // The host layers the standard feedback on every widget below, free for
    // every script: a hover tooltip with the current value, the full range
    // and the two click gestures (double-click = set value, right-click =
    // automation menu), and the pointing-hand / vertical-drag mouse cursor.
    // Do NOT reimplement hover hints in a script.
    /// Horizontal slider `w × h` at (x, y), label baked in. `curve`:
    /// 1.0 linear, 0.0 logarithmic (needs min > 0), else exponent.
    /// Writes the new value through `value` when it returns 1.
    pub slider: extern "C" fn(
        ctx: *mut core::ffi::c_void,
        x: f32, y: f32, w: f32, h: f32, label: *const core::ffi::c_char,
        value: *mut f32, min: f32, max: f32, curve: f32,
    ) -> u32,
    /// Round knob of diameter `size` at (x, y) (drag up/down to edit;
    /// label under it, and the host appends the live value behind the
    /// label, so keep `label` short). Same value mechanics as `slider`.
    pub knob: extern "C" fn(
        ctx: *mut core::ffi::c_void,
        x: f32, y: f32, size: f32, label: *const core::ffi::c_char,
        value: *mut f32, min: f32, max: f32, curve: f32,
    ) -> u32,
    /// Push button `w` wide (auto height) at (x, y). Returns 1 when clicked.
    pub button: extern "C" fn(
        ctx: *mut core::ffi::c_void,
        x: f32, y: f32, w: f32, label: *const core::ffi::c_char,
    ) -> u32,
    /// Checkbox at (x, y) — TOP-LEFT anchor like `button`: the box starts
    /// at x and the widget is centred inside a 20 px row band starting at
    /// y, so it lines up with buttons placed at the same y. `on` != 0
    /// draws checked, toggled writes 0/1.
    pub checkbox: extern "C" fn(
        ctx: *mut core::ffi::c_void,
        x: f32, y: f32, label: *const core::ffi::c_char, on: *mut f32,
    ) -> u32,
    // ---- audio param access (the ONLY channel to `process`) ----
    /// Current value of param `k` (0..`n_params`); 0.0 out of range.
    pub get_param: extern "C" fn(ctx: *mut core::ffi::c_void, k: u32) -> f32,
    /// Ride param `k` (clamped to its declared range by slooper;
    /// remembers the change for persistence).
    pub set_param: extern "C" fn(ctx: *mut core::ffi::c_void, k: u32, v: f32),
    /// How many params this effect has.
    pub n_params: u32,
    // ---- appended: host revision >= SLOOPER_GUI_HOST_WHEEL only ----
    /// Claim this frame's wheel movement; call through [`gui_use_wheel`].
    pub use_wheel: extern "C" fn(ctx: *mut core::ffi::c_void),
    // ---- appended: host revision >= SLOOPER_GUI_HOST_PICKER only ----
    /// Dropdown over `n` names; writes the choice through `index` when it
    /// returns 1. Call through [`gui_picker`].
    pub picker: extern "C" fn(
        ctx: *mut core::ffi::c_void,
        x: f32, y: f32, w: f32, h: f32, label: *const core::ffi::c_char,
        names: *const *const core::ffi::c_char, n: u32, index: *mut u32,
    ) -> u32,
}

/// The optional editor window, as a C-ABI vtable. Like `EffectInfoV1`:
/// plain data + plain function pointers, no Rust types cross the boundary.
#[repr(C)]
pub struct EffectGuiV1 {
    /// Must be [`SLOOPER_EFFECT_GUI_ABI`].
    pub abi: u32,
    /// Preferred canvas size in points (0 = let slooper choose ~480×320).
    pub want_width: f32,
    pub want_height: f32,
    /// Per-open-window constructor (called when the child window opens;
    /// NOT per loop — one editor window at a time). Null to fall back to
    /// the auto slider window. Return null to fail (auto window used).
    pub create: extern "C" fn(sample_rate: f64) -> *mut core::ffi::c_void,
    /// Draw one frame. `gs` is `create`'s state, `state` the audio
    /// instance state of the loop being edited (never free it here!),
    /// `frame` the frame info, `api` valid for this call only.
    pub draw: extern "C" fn(
        gs: *mut core::ffi::c_void,
        state: *mut core::ffi::c_void,
        frame: *const GuiFrameV1,
        api: *const GuiApiV1,
    ),
    /// Window closed. Free what `create` allocated. The audio instance is
    /// guaranteed alive until this returns.
    pub destroy: extern "C" fn(gs: *mut core::ffi::c_void),
}

// Compile-time prefix proof (this file is compiled into BOTH the host and
// every script — the offsets below are enforced on both sides, so a layout
// drift in any generation is a compile error, never a silent misread).
const _: () = assert!(core::mem::offset_of!(EffectInfoV2, process_sc) > core::mem::offset_of!(EffectInfoV2, process));
const _: () = assert!(core::mem::offset_of!(EffectInfoV3, process_st) > core::mem::offset_of!(EffectInfoV3, process_sc));
const _: () = assert!(core::mem::size_of::<EffectInfoV2>()
    == core::mem::offset_of!(EffectInfoV3, process_st));
const _: () = assert!(core::mem::offset_of!(EffectInfoV4, process_st)
    == core::mem::offset_of!(EffectInfoV3, process_st));
const _: () = assert!(core::mem::offset_of!(EffectInfoV4, stereo)
    == core::mem::size_of::<EffectInfoV3>());
const _: () = assert!(core::mem::offset_of!(EffectInfoV4, set_sync)
    == core::mem::offset_of!(EffectInfoV4, stereo) + 8);
const _: () = assert!(core::mem::offset_of!(EffectInfoV4, param_meta)
    == core::mem::offset_of!(EffectInfoV4, set_sync) + 8);
// The wheel fields sit past everything a script built before them reads.
const _: () = assert!(core::mem::offset_of!(GuiFrameV1, wheel)
    == core::mem::offset_of!(GuiFrameV1, sample_rate) + 8);
const _: () = assert!(core::mem::offset_of!(GuiApiV1, use_wheel)
    > core::mem::offset_of!(GuiApiV1, n_params));
const _: () = assert!(core::mem::offset_of!(GuiApiV1, picker)
    == core::mem::offset_of!(GuiApiV1, use_wheel) + core::mem::size_of::<usize>());

// The description blocks live in read-only statics and are only ever shared
// one way (effect -> loader); nothing in Rust mutates them after the library
// is loaded, so cross-thread sharing is exactly the contract.
unsafe impl Sync for EffectParamV1 {}
unsafe impl Sync for EffectInfoV1 {}
unsafe impl Sync for EffectInfoV2 {}
unsafe impl Sync for EffectInfoV3 {}
unsafe impl Sync for EffectInfoV4 {}
unsafe impl Sync for SyncInfoV1 {}
unsafe impl Sync for ParamMetaV1 {}
unsafe impl Sync for GuiApiV1 {}
unsafe impl Sync for EffectGuiV1 {}

// ---------------------------------------------------------------------------
// OPTIONAL DSP HELPERS (v352) — shared math for effect scripts.
// ---------------------------------------------------------------------------
// NOT part of the C ABI: nothing here crosses into the host, no struct
// layout or version changes, and a script that ignores this module is
// unaffected. It exists because the same one-pole / biquad / dB / allpass
// math was copy-pasted across the bundled scripts (compressor,
// sidechain_comp, vfilter, vocoder, gater, parametric_eq, multiband,
// shifter …) — a fix landing in one copy silently missed the other six.
// Everything is namespaced under `dsp::` so a script's own local helpers
// (`fn db`, `struct Biquad`, `fn tc` …) can never collide with these.
//
// The laws below are the EXACT expressions the bundled scripts already
// ran (same operand order, same rounding) — migrating a site to a helper
// is value-preserving, not a retune. Keep them that way: if you change a
// law, every script using it changes audibly, and the v230 fleet golden
// windows (src/fx.rs) will say so.
//
//   dsp::db(x)               amplitude -> dBFS, hard 1e-7 floor
//   dsp::one_pole_ms(ms,sr)  one-pole coeff from a time constant in ms
//   dsp::one_pole_tau(tau)   one-pole coeff from a time constant in SAMPLES
//   dsp::one_pole_hz(fc,sr)  one-pole coeff from a TRUE cutoff frequency
//                            (the `one_c` convention: exp(-2*pi*fc/sr))
//   dsp::rbj_alpha(sw,q)     RBJ biquad alpha = sin(w0)/(2Q)
//   dsp::DspBiquad           DF1 biquad + BYPASS + NaN-reset run()
//   dsp::DspAllpass1         first-order allpass H = (a + z^-1)/(1 + a z^-1)
//
// Per-site clamp policies (floor a ms before calling, clamp a coeff
// after, guard an exponent) stay AT THE CALL SITE — they are voice, not
// math. Compute coefficients only while the knob changes (the k_* guard
// idiom, see template.rs), never per sample.
// ---------------------------------------------------------------------------
#[allow(dead_code)]
pub mod dsp {
    /// Amplitude -> dBFS (20*log10) with a hard floor so silence can never
    /// produce -inf/NaN.
    ///
    /// The 8.685889638 literal is the scripts' historical f32 constant —
    /// truncating or re-deriving it (20/ln10) shifts the f32 bits and the
    /// audio, so the excessive-precision lint is allowed here on purpose.
    #[inline]
    #[allow(clippy::excessive_precision)]
    pub fn db(x: f32) -> f32 {
        (if x < 1.0e-7 { 1.0e-7 } else { x }).ln() * 8.685889638
    }

    /// One-pole smoothing coeff from a time constant in MILLISECONDS:
    /// `exp(-1 / (ms * 0.001 * sr))`. Clamp the ms value at the call site
    /// if your slider needs a floor.
    #[inline]
    pub fn one_pole_ms(ms: f64, sr: f64) -> f64 {
        (-(1.0 / (ms * 0.001 * sr))).exp()
    }

    /// One-pole smoothing coeff from a time constant in SAMPLES:
    /// `exp(-1 / tau)`.
    #[inline]
    pub fn one_pole_tau(tau: f64) -> f64 {
        (-(1.0 / tau)).exp()
    }

    /// One-pole lowpass coeff from a TRUE cutoff frequency (Hz):
    /// `exp(-2*pi*fc/sr)` — the bundled scripts' `one_c` convention.
    /// Clamp fc (or the exponent) at the call site as your slider needs.
    #[inline]
    pub fn one_pole_hz(fc: f64, sr: f64) -> f64 {
        (-(core::f64::consts::TAU * fc / sr)).exp()
    }

    /// RBJ biquad alpha: `sin(w0) / (2Q)`. Feed `sin_cos()`'s sine of
    /// `TAU * f0 / sr`.
    #[inline]
    pub fn rbj_alpha(sin_w0: f64, q: f64) -> f64 {
        sin_w0 / (2.0 * q)
    }

    /// Direct-form-I biquad with the shared NaN-containment law: a
    /// non-finite output zeroes the delay states and returns 0.0, so one
    /// bad sample never leaks into the loop buffer. Fields are pub so a
    /// script can glide/swap coefficients itself (see vocoder.rs).
    #[derive(Clone, Copy)]
    pub struct DspBiquad {
        pub b0: f64,
        pub b1: f64,
        pub b2: f64,
        pub a1: f64,
        pub a2: f64,
        pub x1: f64,
        pub x2: f64,
        pub y1: f64,
        pub y2: f64,
    }

    impl DspBiquad {
        /// Unity pass-through coefficients (y == x).
        pub const BYPASS: Self = Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        };

        #[inline]
        pub fn run(&mut self, x: f64) -> f64 {
            let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2
                - self.a1 * self.y1
                - self.a2 * self.y2;
            self.x2 = self.x1;
            self.x1 = x;
            self.y2 = self.y1;
            self.y1 = y;
            if !y.is_finite() {
                self.x1 = 0.0;
                self.x2 = 0.0;
                self.y1 = 0.0;
                self.y2 = 0.0;
                return 0.0;
            }
            y
        }
    }

    /// First-order allpass `H(z) = (a + z^-1) / (1 + a z^-1)` with the
    /// shared NaN-reset law. `a` stays a field so a sweeping script can
    /// retune it per sample (phaser-style) without reallocating state.
    #[derive(Clone, Copy)]
    pub struct DspAllpass1 {
        pub a: f64,
        pub x1: f64,
        pub y1: f64,
    }

    impl DspAllpass1 {
        #[inline]
        pub fn new(a: f64) -> Self {
            Self { a, x1: 0.0, y1: 0.0 }
        }

        #[inline]
        pub fn run(&mut self, x: f64) -> f64 {
            let y = self.a * (x - self.y1) + self.x1;
            self.x1 = x;
            self.y1 = y;
            if !y.is_finite() {
                self.x1 = 0.0;
                self.y1 = 0.0;
                return 0.0;
            }
            y
        }
    }
}

// ---------------------------------------------------------------------------
// OPTIONAL LEVEL HISTORY — read-only effect visualizers (not a C ABI).
// ---------------------------------------------------------------------------
#[allow(dead_code)]
pub mod level_history {
    //! Keep a [`History`] in each effect instance and a matching [`PeakCapture`]
    //! in its audio-thread-only state. In `process`, compute the audible output
    //! as usual, then call `capture.record(&history, || Peaks { ... })` for
    //! the already-computed levels. Never use metered data to drive DSP.
    //! For stereo, use the larger magnitude of the two finite samples.
    //!
    //! On the GUI thread, arm with `set_open(true)` once the instance pointer
    //! is available in `draw`, and disarm in `gui_destroy`. Borrow only the
    //! `History` field through the raw instance pointer; on the audio side take
    //! mutable references only to the separate DSP/producer fields, not to the
    //! entire instance while the GUI may be reading the shared field.
    //!
    //! `snapshot` and drawing are GUI work. Neither holds up the sole audio
    //! producer; history follows processed samples, not the paint rate. When
    //! no audio frames run the plot stays still. No state crosses the C ABI.

    use core::sync::atomic::{fence, AtomicU32, AtomicU64, Ordering::{Acquire, Relaxed, Release}};

    /// 20 ms per bucket, 3 seconds of audio history at any sample rate.
    pub const BUCKET_MS: u32 = 20;
    pub const CAPACITY: usize = 150;

    /// One frame of measurements on input; one bucket of maxima on output.
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct Peaks {
        pub input: f32,
        pub output: f32,
        /// External key amplitude, or zero if the effect has no key.
        pub key: f32,
        /// Positive attenuation in dB from the gain computer, before makeup
        /// and dry/wet mix. Pass zero if there is no gain reduction.
        pub gain_reduction_db: f32,
    }

    #[inline]
    fn finite_magnitude(sample: f32) -> f32 {
        if sample.is_finite() { sample.abs() } else { 0.0 }
    }

    struct Bucket<const N: usize> {
        stamp: AtomicU64,
        session: AtomicU64,
        values: [AtomicU32; N],
    }

    impl<const N: usize> Bucket<N> {
        const fn new() -> Self {
            Self { stamp: AtomicU64::new(0), session: AtomicU64::new(0), values: [const { AtomicU32::new(0) }; N] }
        }

        fn write(&self, stamp: u64, session: u64, values: [f32; N]) {
            // A reader that sees *any* replacement data synchronizes with
            // this fence and cannot see the old stamp on its second read.
            self.stamp.store(0, Relaxed);
            fence(Release);
            self.session.store(session, Relaxed);
            for (dst, value) in self.values.iter().zip(values) {
                dst.store(value.to_bits(), Relaxed);
            }
            self.stamp.store(stamp, Release);
        }

        fn read(&self, stamp: u64, session: u64) -> Option<[f32; N]> {
            if self.stamp.load(Acquire) != stamp || self.session.load(Relaxed) != session {
                return None;
            }
            let values = self.values.each_ref().map(|v| f32::from_bits(v.load(Relaxed)));
            fence(Acquire);
            (self.stamp.load(Relaxed) == stamp).then_some(values)
        }
    }

    /// Fixed-width frames shared between a single GUI controller and the
    /// instance's single audio producer. Starts closed. The consumer never
    /// owns a slot. Use with [`PointCapture`] for native-unit traces.
    pub struct SampleHistory<const N: usize> {
        // Odd = open. Count both transitions so close/reopen is observable
        // even if there were no process calls while the window was closed.
        session: AtomicU64,
        head: AtomicU64,
        buckets: [Bucket<N>; CAPACITY],
    }

    /// Four level/reduction channels plus the optional detector envelope.
    pub type History = SampleHistory<5>;

    impl<const N: usize> Default for SampleHistory<N> {
        fn default() -> Self { Self::new() }
    }

    impl<const N: usize> SampleHistory<N> {
        pub const fn new() -> Self {
            Self {
                session: AtomicU64::new(0),
                head: AtomicU64::new(0),
                buckets: [const { Bucket::new() }; CAPACITY],
            }
        }

        /// GUI thread only. Repeating the current state does not reset it.
        pub fn set_open(&self, open: bool) {
            let session = self.session.load(Relaxed);
            if (session & 1 != 0) != open {
                self.session.store(session.wrapping_add(1), Relaxed);
            }
        }

        fn slot(&self, stamp: u64) -> &Bucket<N> {
            &self.buckets[(stamp % CAPACITY as u64) as usize]
        }

        fn publish(&self, session: u64, values: [f32; N]) {
            let stamp = self.head.load(Relaxed).wrapping_add(1);
            self.slot(stamp).write(stamp, session, values);
            self.head.store(stamp, Release);
        }

        /// GUI thread only. Completed frames, oldest first, no padding.
        /// Concurrent overwrites can shorten the snapshot, but not mix
        /// channels, reorder time or surface a frame from an old session.
        pub fn snapshot_points(&self) -> Vec<[f32; N]> {
            self.snapshot_with(|values| values)
        }

        fn snapshot_with<T>(&self, mut decode: impl FnMut([f32; N]) -> T) -> Vec<T> {
            let session = self.session.load(Relaxed);
            let mut frames = Vec::new();
            if session & 1 == 0 {
                return frames;
            }
            let head = self.head.load(Acquire);
            for stamp in ((head.saturating_sub(CAPACITY as u64 - 1)).max(1)..=head).rev() {
                let Some(values) = self.slot(stamp).read(stamp, session) else { break };
                frames.push(decode(values));
            }
            frames.reverse();
            frames
        }
    }

    impl History {
        /// GUI thread only. Completed peak buckets, oldest first.
        pub fn snapshot(&self) -> Vec<Peaks> {
            self.snapshot_with_detector().0
        }

        /// Also returns the detector envelope at the end of the newest
        /// completed bucket, if supplied. It is not a peak or an input/key
        /// meter. A new editor session cannot see a previous session's dot.
        pub fn snapshot_with_detector(&self) -> (Vec<Peaks>, Option<f32>) {
            let mut detector = None;
            let mut newest = true;
            let frames = self.snapshot_with_readback(|peaks, level| {
                if newest && level.is_finite() {
                    detector = Some(level);
                }
                newest = false;
                peaks
            });
            (frames, detector)
        }

        /// Decode the peaks and instantaneous end-of-bucket value together.
        /// `decode` visits newest first; the returned frames are oldest first.
        pub fn snapshot_with_readback<T>(&self, mut decode: impl FnMut(Peaks, f32) -> T) -> Vec<T> {
            self.snapshot_with(|[input, output, key, gain_reduction_db, level]| {
                decode(Peaks { input, output, key, gain_reduction_db }, level)
            })
        }
    }

    fn bucket_samples(sample_rate: f64) -> u32 {
        let sr = if sample_rate.is_finite() && sample_rate > 0.0 { sample_rate } else { 48_000.0 };
        ((sr * (f64::from(BUCKET_MS) / 1000.0)).round() as u32).max(1)
    }

    /// Audio-owned sampler for values such as delay lengths, where a peak
    /// would distort the curve. The callback runs only on publication ticks.
    pub struct PointCapture {
        session: u64,
        period: u32,
        remaining: u32,
    }

    impl PointCapture {
        pub fn new(sample_rate: f64) -> Self {
            let period = bucket_samples(sample_rate);
            Self { session: 0, period, remaining: period }
        }

        /// Call once per audio frame. A closed editor does just one atomic
        /// read; an open editor samples the last frame of each 20 ms bucket.
        #[inline]
        pub fn record<const N: usize>(&mut self, history: &SampleHistory<N>, sample: impl FnOnce() -> [f32; N]) {
            let session = history.session.load(Relaxed);
            if session & 1 == 0 { return }
            if self.session != session {
                self.session = session;
                self.remaining = self.period;
            }
            self.remaining -= 1;
            if self.remaining == 0 {
                self.remaining = self.period;
                if history.session.load(Relaxed) == session {
                    history.publish(session, sample());
                }
            }
        }
    }

    /// Per-instance, audio-thread-only peak accumulator. Create once at the
    /// same sample rate as the effect, and use with exactly one `History`.
    pub struct PeakCapture {
        session: u64,
        bucket_samples: u32,
        remaining: u32,
        peaks: Peaks,
    }

    impl PeakCapture {
        pub fn new(sample_rate: f64) -> Self {
            let bucket_samples = bucket_samples(sample_rate);
            Self { session: 0, bucket_samples, remaining: bucket_samples, peaks: Peaks::default() }
        }

        /// Call once per processed sample/frame, not once per stereo channel.
        /// `sample` runs only while open, so closed editors do not even
        /// compute meter-only values (e.g. stereo maxima or derived dB).
        /// Use an inline closure that only reads already-computed DSP data.
        #[inline]
        pub fn record(&mut self, history: &History, sample: impl FnOnce() -> Peaks) {
            self.record_with_detector(history, || (sample(), f32::NAN));
        }

        /// In addition to trace peaks, supply the current linear detector
        /// envelope. Only its value on the bucket's final sample is published.
        #[inline]
        pub fn record_with_detector(&mut self, history: &History, sample: impl FnOnce() -> (Peaks, f32)) {
            let session = history.session.load(Relaxed);
            if session & 1 == 0 { return }
            let (sample, detector) = sample();
            if self.session != session {
                self.session = session;
                self.remaining = self.bucket_samples;
                self.peaks = Peaks::default();
            }
            self.peaks.input = self.peaks.input.max(finite_magnitude(sample.input));
            self.peaks.output = self.peaks.output.max(finite_magnitude(sample.output));
            self.peaks.key = self.peaks.key.max(finite_magnitude(sample.key));
            if sample.gain_reduction_db.is_finite() {
                self.peaks.gain_reduction_db = self.peaks.gain_reduction_db.max(sample.gain_reduction_db);
            }
            self.remaining -= 1;
            if self.remaining == 0 {
                // A close racing this call may finish an in-flight write;
                // its session tag makes it invisible to the next editor.
                if history.session.load(Relaxed) == session {
                    let Peaks { input, output, key, gain_reduction_db } = self.peaks;
                    history.publish(session, [input, output, key, gain_reduction_db, detector]);
                }
                self.remaining = self.bucket_samples;
                self.peaks = Peaks::default();
            }
        }
    }

    use super::{dsp, GuiApiV1};

    /// Script-provided canvas color, in `GuiApiV1` RGBA order (0..=1).
    pub type Rgba = [f32; 4];

    /// Shared signal colors for the bundled history canvases. Contrast
    /// against KIT_BG / stock dark panel / stock light panel (WCAG):
    pub mod palette {
        use super::Rgba;

        pub const AXIS: Rgba = rgb(126, 133, 151);   // 4.86 / 4.67 / 3.48 : 1
        pub const INPUT: Rgba = rgb(93, 142, 192);   // 5.20 / 5.00 / 3.24 : 1
        pub const OUTPUT: Rgba = rgb(126, 149, 120); // 5.51 / 5.30 / 3.06 : 1
        pub const GRID: Rgba = rgb(104, 112, 129);   // 3.61 / 3.46 / 4.68 : 1

        pub const fn rgb(r: u8, g: u8, b: u8) -> Rgba {
            [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0]
        }
    }

    /// Shared canvas-space mapping for grid and traces. Uses the caller's
    /// units and colors, never allocating UI space or drawing chrome.
    pub struct LinearPlot {
        left: f32,
        top: f32,
        width: f32,
        height: f32,
        min: f32,
        span: f32,
    }

    /// For level/reduction meters and transfer curves in dB.
    pub type DbPlot = LinearPlot;

    impl LinearPlot {
        /// `[x, y, width, height]` in canvas points; `[min, max]`
        /// ascending. `None` for a degenerate plot.
        pub fn new([left, top, width, height]: [f32; 4], [min, max]: [f32; 2]) -> Option<Self> {
            let span = max - min;
            let right = left + width;
            let bottom = top + height;
            if !right.is_finite() || !bottom.is_finite() || !span.is_finite()
                || right <= left || bottom <= top || span <= 0.0
            {
                return None;
            }
            Some(Self { left, top, width, height, min, span })
        }

        fn x(&self, frac: f32) -> f32 { self.left + self.width * frac }
        fn y(&self, value: f32) -> f32 {
            let frac = ((value - self.min) / self.span).clamp(0.0, 1.0);
            self.top + self.height * (1.0 - frac)
        }

        /// Draw uniform grid subdivisions `[columns, rows]` and their
        /// edges. Grid strokes use the supplied color; zero omits an axis.
        pub fn draw_grid(&self, api: &GuiApiV1, [columns, rows]: [u32; 2], [r, g, b, a]: Rgba) {
            if columns > 0 {
                let columns = columns.min(32);
                for i in 0..=columns {
                    let x = self.x(i as f32 / columns as f32);
                    (api.line)(api.ctx, x, self.top, x, self.top + self.height, 1.0, r, g, b, a);
                }
            }
            if rows > 0 {
                let rows = rows.min(32);
                for i in 0..=rows {
                    let y = self.top + self.height * (i as f32 / rows as f32);
                    (api.line)(api.ctx, self.left, y, self.left + self.width, y, 1.0, r, g, b, a);
                }
            }
        }

        /// Plot completed buckets oldest-to-newest, with the latest at the
        /// right edge. A partly filled history leaves the left side empty.
        /// Trace colors are `[input, output, key, gain reduction]`; `None`
        /// hides a trace. The first three are dBFS; reduction shows as dB
        /// below unity (e.g. 6 dB reduction appears at -6 on the scale).
        pub fn draw_history(&self, api: &GuiApiV1, frames: &[Peaks], colors: [Option<Rgba>; 4]) {
            for (channel, color) in colors.into_iter().enumerate() {
                let Some(color) = color else { continue };
                self.draw_series(api, frames, color, |p| match channel {
                    0 => dsp::db(finite_magnitude(p.input)),
                    1 => dsp::db(finite_magnitude(p.output)),
                    2 => dsp::db(finite_magnitude(p.key)),
                    _ if p.gain_reduction_db.is_finite() => -p.gain_reduction_db.max(0.0),
                    _ => 0.0,
                });
            }
        }

        /// Plot one native-unit series (e.g. milliseconds), without a dB
        /// conversion. Non-finite values leave a gap, e.g. for inactive voices.
        pub fn draw_samples<const N: usize>(&self, api: &GuiApiV1, frames: &[[f32; N]], channel: usize, color: Rgba) {
            if channel < N {
                self.draw_series(api, frames, color, |frame| frame[channel]);
            }
        }

        fn draw_series<T>(&self, api: &GuiApiV1, frames: &[T], color: Rgba, value: impl Fn(&T) -> f32) {
            let frames = &frames[frames.len().saturating_sub(CAPACITY)..];
            let pad = CAPACITY - frames.len();
            let mut xy = [0.0; CAPACITY * 2];
            let mut len = 0;
            for (i, frame) in frames.iter().enumerate() {
                let value = value(frame);
                if !value.is_finite() {
                    trace(api, &xy[..len], color);
                    len = 0;
                    continue;
                }
                xy[len] = self.x((i + pad) as f32 / (CAPACITY - 1) as f32);
                xy[len + 1] = self.y(value);
                len += 2;
            }
            if frames.len() == 1 && len == 2 {
                // The ABI only draws paths with >=2 points. Give the
                // first bucket one tick of width, without padding silence.
                xy[2] = xy[0];
                xy[3] = xy[1];
                xy[0] = self.x((CAPACITY - 2) as f32 / (CAPACITY - 1) as f32);
                len = 4;
            }
            trace(api, &xy[..len], color);
        }

        /// The point for a transfer marker on the same axes as `draw_transfer`.
        pub fn transfer_point(&self, input_db: f32, output_db: f32) -> [f32; 2] {
            [self.x(((input_db - self.min) / self.span).clamp(0.0, 1.0)), self.y(output_db)]
        }

        /// Draw input dB (x) -> output dB (y), both on the plot's range.
        /// Pass the effect's own static transfer law (ratio, knee, etc.),
        /// not a duplicate approximation. Non-finite outputs break the line.
        pub fn draw_transfer(&self, api: &GuiApiV1, color: Rgba, mut output_db: impl FnMut(f32) -> f32) {
            self.draw_curve::<65>(api, color, |frac| output_db(self.min + self.span * frac));
        }

        /// Draw a dB curve over a caller-defined horizontal scale. The
        /// callback maps a normalized x (0..=1) to dB; for a logarithmic
        /// frequency axis, convert x to Hz inside it. Non-finite values
        /// break the line. Used on the GUI thread only.
        pub fn draw_curve<const POINTS: usize>(&self, api: &GuiApiV1, color: Rgba, mut db_at: impl FnMut(f32) -> f32) {
            if POINTS < 2 { return; }
            let mut xy = [[0.0; 2]; POINTS];
            let mut len = 0;
            for i in 0..POINTS {
                let frac = i as f32 / (POINTS - 1) as f32;
                let out = db_at(frac);
                if !out.is_finite() {
                    trace(api, xy[..len].as_flattened(), color);
                    len = 0;
                    continue;
                }
                xy[len] = [self.x(frac), self.y(out)];
                len += 1;
            }
            trace(api, xy[..len].as_flattened(), color);
        }
    }

    fn trace(api: &GuiApiV1, xy: &[f32], [r, g, b, a]: Rgba) {
        if xy.len() >= 4 {
            (api.polyline)(api.ctx, xy.as_ptr(), (xy.len() / 2) as u32, 0, 1.4, r, g, b, a);
        }
    }
}
