//! Hosting plugin custom editor windows — the OS seam (WINDOWS-PORT W8).
//!
//! One task per OS, one twin module, identical public surface:
//!
//! * `x11.rs` (`cfg(unix)`) — the X11 container path that has shipped since
//!   v0.2: an own-connection, initially BARE container window per editor,
//!   `effEditOpen(XID)` / VST3 `attached(X11EmbedWindowID)`, verified paint
//!   (live mapped child OR real pixels over a sentinel background), WM
//!   protocol close, XGetImage probes. This file is the frozen Linux truth:
//!   Windows work never edits it, so Linux behavior is byte-identical by
//!   construction (the WINDOWS-PORT ground rule).
//! * `win32.rs` (`cfg(windows)`) — the W8a twin: the SAME architecture
//!   rebuilt on Win32. Host-created top-level container window (own WNDCLASS,
//!   sentinel background brush), `effEditOpen(HWND)` / VST3
//!   `IPlugView::attached(HWND, kPlatformTypeHWND)`, verified paint (a
//!   visible sized child OR non-sentinel pixels on the container),
//!   `WM_CLOSE` as the close-button protocol, a Win32 message pump run on
//!   the shared vst2-gui thread — never the UI thread. W8b adds EMBED mode
//!   (Settings switch `win_editor_embed` or the `SLOOPER_WIN_EMBED` force-
//!   override): the container is a `WS_CHILD` under the winit HWND with
//!   slooper-drawn chrome; the X11 twin carries the inert seam.
//!
//! Everything the rest of the tree touches (`EditorWindow`, `open_editor`,
//! `pump_editors`, `probe_child`, the shadow-edit test hooks, …) resolves
//! through the glob re-export below, so no call site knows there are two.
//! The W8 source pins in `seam_tests` keep the twins' surface in lockstep
//! and forbid X symbols from leaking into the Win32 twin (and vice versa).
//!
//! THREADING (both twins): every plugin control-plane call — instantiation
//! included — runs on the ONE shared "vst2-gui" thread (`vsthost::open`);
//! GUI toolkits bind their event loop to the thread that first touches the
//! plugin. Editors are pumped there as state machines, never blocking loops.

pub(crate) mod edit_keys;
pub(crate) mod knobs;

#[cfg(unix)]
mod x11;
#[cfg(unix)]
pub use x11::*;

#[cfg(windows)]
mod win32;
#[cfg(windows)]
pub use win32::*;

// ------------------------------------------------ v364 shared twin scaffolds
//
// OS-neutral editor bookkeeping hoisted out of the x11/win32 twins (card
// t_71119dc7): each helper had a byte-identical body in both files, so a
// contract fix needed 2-6 edits. Only FFI leaf calls remain per twin.

/// Teardown hand-off of the editor-edited parameter values:
/// `(param id, normalized)`, harvested alongside the state chunk (see
/// `EditorWindow::take_patch`).
pub(crate) type SharedPatch = std::sync::Arc<std::sync::Mutex<Option<Vec<(u32, f32)>>>>;

/// v85 identity-title contract: every editor window (VST2/VST3/CLAP, both
/// OSes) is titled `slooper — <identity>`.
pub(crate) fn identity_title(title: &str) -> String {
    format!("slooper \u{2014} {title}")
}

/// v23 `take_patch`: chunk plus edited parameters.
pub(crate) fn assemble_patch(
    state: &std::sync::Mutex<Option<Vec<u8>>>,
    params: &SharedPatch,
) -> Option<crate::vsthost::VstPatch> {
    let chunk = state.lock().ok().and_then(|mut c| c.take()).unwrap_or_default();
    let params = params
        .lock()
        .ok()
        .and_then(|mut p| p.take())
        .unwrap_or_default();
    (!chunk.is_empty() || !params.is_empty()).then_some(crate::vsthost::VstPatch {
        chunk,
        params,
        program: None,
    })
}

/// Shared `EditorWindow::close` body: raise `stop`, wake the pump, wait
/// (bounded 5 s) for `closed`. Idempotent.
pub(crate) fn close_handshake(
    stop: &std::sync::atomic::AtomicBool,
    closed: &std::sync::atomic::AtomicBool,
    path: &str,
) {
    use std::sync::atomic::Ordering;
    stop.store(true, Ordering::SeqCst);
    // v16: wake the pump thread immediately instead of waiting a full idle
    // tick.
    crate::vsthost::post(move || ());
    for _ in 0..500 {
        if closed.load(Ordering::SeqCst) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    // Only reachable if the GUI thread is wedged inside plugin code.
    eprintln!("[vstedit] {path} close did not settle in 5 s");
}

/// How long a save waits for ALL open VST3 windows together. Below the MCP
/// bridge's 5 s answer limit, so `project.save` still reports its result.
pub(crate) const SNAPSHOT_PATIENCE: Duration = Duration::from_secs(3);

/// v1590: wait for the `EditorWindow::request_snapshot` answers, `patience`
/// for all of them together. Returns the names whose state may be old: the
/// plugin refused, threw, or its thread is busy past the deadline.
pub(crate) fn settle_snapshots(
    asked: Vec<(String, std::sync::mpsc::Receiver<bool>)>,
    patience: Duration,
) -> Vec<String> {
    let deadline = Instant::now() + patience;
    asked
        .into_iter()
        .filter(|(_, rx)| {
            let left = deadline.saturating_duration_since(Instant::now());
            !rx.recv_timeout(left).unwrap_or(false)
        })
        .map(|(name, _)| name)
        .collect()
}

/// v24 harvest commit: publish the chunk (when present) and ONLY the
/// params the editor saw edited. A whole-model snapshot replants resting
/// MIDI-CC/bender values, which can silence a synth.
pub(crate) fn commit_harvest(
    state: &std::sync::Mutex<Option<Vec<u8>>>,
    params: &SharedPatch,
    bytes: Option<Vec<u8>>,
    all: Option<impl Iterator<Item = (u32, f64)>>,
    edited: &std::collections::HashSet<u32>,
) {
    if let Some(all) = all {
        let psnap: Vec<(u32, f32)> = all
            .filter(|(id, _)| edited.contains(id))
            .map(|(id, v)| (id, v as f32))
            .collect();
        if let Ok(mut pcell) = params.lock() {
            *pcell = Some(psnap);
        }
    }
    if let (Some(bytes), Ok(mut cell)) = (bytes, state.lock()) {
        *cell = Some(bytes);
    }
}

#[cfg(test)]
mod v970_shadow_state_pins {
    // Keep source needles' braces escaped so the geometry audit's
    // lexical test-region scan sees only syntactic braces.
    #[test]
    fn v970_parameter_only_harvest_still_hands_off_edited_ids() {
        use super::{assemble_patch, commit_harvest, SharedPatch};
        use std::sync::{Arc, Mutex};

        let state = Mutex::new(None);
        let params: SharedPatch = Arc::new(Mutex::new(None));
        assert!(assemble_patch(&state, &params).is_none());
        let all = [(7, 0.25), (8, 0.75)];
        commit_harvest(&state, &params, None, Some(all.into_iter()), &[8].into_iter().collect());
        assert!(state.lock().unwrap().is_none());
        let patch = assemble_patch(&state, &params).expect("parameter-only patch");
        assert!(patch.chunk.is_empty());
        assert_eq!(patch.params, vec![(8, 0.75)]);
        assert!(assemble_patch(&state, &params).is_none(), "handoff is consumed once");
    }

    fn active_source(src: &str) -> String {
        src.split("\n#[cfg(test)]").next().unwrap()
            .lines().map(str::trim).filter(|l| !l.starts_with("//"))
            .collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn v1530_editor_twins_never_load_a_second_instance() {
        for os in ["x11", "win32"] {
            let path = format!("{}/src/vstedit/{os}.rs", env!("CARGO_MANIFEST_DIR"));
            let code = active_source(&std::fs::read_to_string(path).unwrap());
            let editor = code.split_once("struct Editor3 \x7b").unwrap().1
                .split_once("impl Drop for Editor3").unwrap().0;
            for needle in [
                concat!("load_", "plugin_with_settings"),
                concat!("load_", "state("),
                concat!("start_", "processing"),
            ] {
                assert!(!editor.contains(needle), "{os}: editor must use the sounding instance ({needle})");
            }
            assert!(editor.contains(concat!("take_", "live_editor()")), "{os}: live handle");
        }
    }

    #[test]
    fn v970_parameter_only_harvest_does_not_replace_ui_state() {
        let path = format!("{}/src/ui.rs", env!("CARGO_MANIFEST_DIR"));
        let ui = std::fs::read_to_string(path).unwrap();
        for name in ["harvest_chain_state", "harvest_synth_state"] {
            let scope = ui.split_once(&format!("fn {name}(")).unwrap().1
                .split_once("\n    \x7d\n").unwrap().0;
            let code = active_source(scope);
            assert!(code.contains(concat!("if !patch.chunk.", "is_empty() \x7b")),
                "{name}: a parameter-only patch must keep the saved chunk");
            assert!(code.contains(concat!("self.save_", "config();")), "{name}: persists");
        }
    }
}

#[cfg(test)]
mod v364_scaffold_tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn v364_identity_title_is_em_dash_contract() {
        assert_eq!(identity_title("Foo \u{2014} track 2"), "slooper \u{2014} Foo \u{2014} track 2");
    }

    #[test]
    fn v364_assemble_patch_chunk_first_then_params() {
        let state = Mutex::new(Some(vec![1, 2, 3]));
        let params: SharedPatch = Arc::new(Mutex::new(Some(vec![(7, 0.5)])));
        let p = assemble_patch(&state, &params).unwrap();
        assert_eq!(p.chunk, vec![1, 2, 3]);
        assert_eq!(p.params, vec![(7, 0.5)]);
        assert!(p.program.is_none());
        assert!(state.lock().unwrap().is_none() && params.lock().unwrap().is_none(), "taken");
    }

    #[test]
    fn v364_commit_harvest_keeps_only_edited_params() {
        let state = Mutex::new(None);
        let params: SharedPatch = Arc::new(Mutex::new(None));
        let edited: std::collections::HashSet<u32> = [2u32].into_iter().collect();
        let all = vec![(1u32, 0.25f64), (2, 0.75)];
        commit_harvest(&state, &params, Some(vec![9]), Some(all.into_iter()), &edited);
        assert_eq!(state.lock().unwrap().clone(), Some(vec![9]));
        assert_eq!(params.lock().unwrap().clone(), Some(vec![(2, 0.75)]));
        // failed get_parameters: chunk-only, params cell untouched
        let state2 = Mutex::new(None);
        let params2: SharedPatch = Arc::new(Mutex::new(None));
        commit_harvest(&state2, &params2, Some(vec![4]), None::<std::vec::IntoIter<(u32, f64)>>, &edited);
        assert_eq!(state2.lock().unwrap().clone(), Some(vec![4]));
        assert!(params2.lock().unwrap().is_none());
    }

    #[test]
    fn v364_close_handshake_settles_and_twins_use_shared_scaffolds() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let stop = AtomicBool::new(false);
        let closed = AtomicBool::new(true);
        close_handshake(&stop, &closed, "x");
        assert!(stop.load(Ordering::SeqCst));
        for os in ["x11", "win32"] {
            let path = format!("{}/src/vstedit/{}.rs", env!("CARGO_MANIFEST_DIR"), os);
            let src = std::fs::read_to_string(&path).unwrap();
            let body = src.split("\n#[cfg(test)]").next().unwrap();
            let code: String = body.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
            assert_eq!(code.matches("super::identity_title(&self.title)").count(), 3, "{os}: decorate x3");
            assert_eq!(code.matches("super::assemble_patch(").count(), 1, "{os}: take_patch");
            assert_eq!(code.matches("super::close_handshake(").count(), 1, "{os}: close");
            assert_eq!(code.matches("super::commit_harvest(").count(), 1, "{os}: teardown harvest");
            assert!(!code.contains("u{2014} {}\", self.title"), "{os}: inline title format regressed");
            assert!(!code.contains("close did not settle"), "{os}: close body re-inlined");
        }
    }
}

// ================================================================ clap (v259)

/// One CLAP editor hand-off (card t_de9809a4, v259). Built by
/// `claphost::ClapStageEntry::open_clap_editor`; the sounding instance is
/// ALREADY live (the CLAP spec hosts the gui on the live instance — there
/// is no CLAP shadow), so the req carries the `GuiCtl` control plane, the
/// per-entry plugin→host sink, and the chain's shared parameter cells.
pub(crate) struct ClapEditorReq {
    pub path: String,
    /// v85 naming rule: the editor title carries the plugin identity.
    pub title: String,
    pub gui: crate::claphost::GuiCtl,
    pub(crate) host_slot: std::sync::Arc<crate::claphost::HostSlot>,
    pub cells: std::sync::Arc<crate::vsthost::VstParams>,
    pub ncell: usize,
}

// ---------------------------------------------------------------- W12c dpi
//
/// The chrome slot of a plugin editor, in egui LOGICAL points.
///
/// A plugin's reported editor size (`effEditRect` / VST3 rect) is in
/// PHYSICAL pixels, and an embedded container keeps those pixels 1:1:
/// the container's PHYSICAL size is always the plugin's px (plugin
/// content is never bitmap-scaled — full rescale is explicitly
/// deferred, WS_CHILD live-paint). The chrome speaks points, so the
/// slot it reserves is `px / live pixels_per_point`, and the sync pass
/// lands the slot back in physical with the same live scale — the
/// pt round trip is px-exact after its `.round()`.
///
/// A degenerate scale (0 / negative / NaN — hand-built contexts only)
/// degrades to 1:1 instead of producing an infinite slot.
pub fn editor_slot_points(size_px: (i32, i32), ppp: f32) -> (f32, f32) {
    let ppp = if ppp.is_finite() && ppp > 0.0 {
        ppp
    } else {
        1.0
    };
    (size_px.0.max(8) as f32 / ppp, size_px.1.max(8) as f32 / ppp)
}

/// The physical rect `(x, y, w, h)` of an embedded container for a chrome
/// slot `[x, y, w, h]` in egui points. egui points are relative to the main
/// window's client area, and so is `SetWindowPos` on a child: only the scale
/// converts. Subtracting the window's screen origin here put every embedded
/// editor one title bar too high (v3070).
pub fn embed_container_px(slot: [f32; 4], ppp: f32) -> (i32, i32, i32, i32) {
    let px = |v: f32| (v * ppp).round();
    (
        px(slot[0]) as i32,
        px(slot[1]) as i32,
        px(slot[2]).max(8.0) as i32,
        px(slot[3]).max(8.0) as i32,
    )
}

/// v710: the VST3 content scale a window DPI maps to — `dpi / 96`, the
/// Windows convention (96 dpi = 1.0, 144 = 1.5, 192 = 2.0), handed to a
/// view's `IPlugViewContentScaleSupport`. A degenerate DPI (0 — the
/// `GetDpiForWindow` failure value — or anything absurd) degrades to
/// 1.0 / the clamp edges instead of an invalid factor the host library
/// would refuse outright.
pub fn dpi_scale_factor(dpi: u32) -> f32 {
    if dpi == 0 {
        return 1.0;
    }
    (dpi as f32 / 96.0).clamp(0.5, 8.0)
}

/// v710: the NEW DPI a `WM_DPICHANGED` carries — the X-axis DPI in the
/// LOW word of `wParam` (the Y word equals it for every real monitor).
pub fn dpi_from_wparam(wparam: usize) -> u32 {
    (wparam & 0xFFFF) as u32
}

/// v456: scroll geometry for a hosted editor whose plugin-owned area is
/// larger than the slot the chrome can offer. A native child cannot be
/// clipped by an egui ScrollArea, so the chrome scrolls the VIEWPORT:
/// the container stays pinned at the slot origin at viewport size and the
/// plugin's own child window is offset by `-offset` inside it.
/// `content`/`viewport` are in points; the result is the per-axis maximum
/// offset (0 = that axis fits, no scrollbar).
pub fn embed_scroll_extent(content: (f32, f32), viewport: (f32, f32)) -> (f32, f32) {
    let ax = |c: f32, v: f32| {
        if c.is_finite() && v.is_finite() && c > v + 0.5 {
            c - v
        } else {
            0.0
        }
    };
    (ax(content.0, viewport.0), ax(content.1, viewport.1))
}

/// v456: clamp a requested scroll offset into `[0, max]` per axis and
/// convert to the PHYSICAL child offset (non-negative integers; the
/// platform twin negates them).
pub fn embed_scroll_offset_px(offset: (f32, f32), max: (f32, f32), ppp: f32) -> (i32, i32) {
    let ppp = if ppp.is_finite() && ppp > 0.0 { ppp } else { 1.0 };
    let c = |o: f32, m: f32| {
        if o.is_finite() {
            (o.clamp(0.0, m.max(0.0)) * ppp).round() as i32
        } else {
            0
        }
    };
    (c(offset.0, max.0), c(offset.1, max.1))
}

// --------------------------------------- v750 shared VST2/VST3 twin helpers
//
// Byte-identical in both twins before v750 (the v364 hoist missed them):
// `edit_rect`/`ERect`/`edit_rect_locked` (VST2 `effEditGetRect` — pure
// `Vst2Handle::dispatch`, no OS call) and `id_cell_index`/
// `route_param_edits3` (VST3 id -> cell routing — plugin logic, no window
// logic). One home; the twins import them.

/// VST2 `effEditGetRect` opcode (aeff.h).
const EFF_EDIT_GET_RECT: i32 = 13;

/// `ERect` from the VST2 SDK: four 16-bit screen coordinates.
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct ERect {
    top: i16,
    left: i16,
    bottom: i16,
    right: i16,
}

/// Query the plugin's preferred editor size via `effEditGetRect`.
pub(crate) fn edit_rect(handle: &crate::vsthost::Vst2Handle) -> Option<(i32, i32)> {
    let mut rect: *mut ERect = std::ptr::null_mut();
    handle.dispatch(
        EFF_EDIT_GET_RECT,
        0,
        0,
        &mut rect as *mut *mut ERect as *mut std::ffi::c_void,
        0.0,
    );
    if rect.is_null() {
        return None;
    }
    let r = unsafe { *rect };
    let w = (r.right as i32 - r.left as i32).max(0);
    let h = (r.bottom as i32 - r.top as i32).max(0);
    if w > 0 && h > 0 {
        Some((w, h))
    } else {
        None
    }
}

/// `edit_rect` under the loader lock (every GUI-thread AEffect call
/// serializes with instantiation through it).
pub(crate) fn edit_rect_locked(handle: &crate::vsthost::Vst2Handle) -> Option<(i32, i32)> {
    let _loader = crate::vsthost::vst_loader_lock();
    edit_rect(handle)
}

/// v233 (OPT-R2 sweep #3): the `id → cell` index [`route_param_edits3`]
/// consults. Build ONCE per editor — `ids` never changes. Duplicate ids
/// keep `Vec::position` semantics (FIRST occurrence wins) so a buggy
/// plugin's repeated id never re-targets a later cell.
pub(crate) fn id_cell_index(ids: &[u32]) -> std::collections::HashMap<u32, usize> {
    let mut m = std::collections::HashMap::with_capacity(ids.len());
    for (cell, &id) in ids.iter().enumerate() {
        m.entry(id).or_insert(cell);
    }
    m
}

/// The host half of VST3 editor→sound sync: an edit reported as
/// (parameter id, normalized value) lands in the `VstParams` CELL with
/// that id; unknown ids are dropped. Ids and cells are separate spaces —
/// the plugin speaks ids, automation and sliders speak cell indices.
/// `id_cells` is the [`id_cell_index`] of the editor's `ids`: whole-model
/// edit dumps (the vendor-UI norm) route in O(batch), not O(batch×N).
pub(crate) fn route_param_edits3(
    changes: Vec<(u32, f64)>,
    id_cells: &std::collections::HashMap<u32, usize>,
    params: &crate::vsthost::VstParams,
) {
    for (id, value) in changes {
        if let Some(&cell) = id_cells.get(&id) {
            params.follow(cell, value as f32);
        }
    }
}

// ------------------------------------------------ v1530 live-editor sync
//
/// Two-way parameter sync between an open VST3 editor and the SOUNDING
/// instance's cell mirror (card t_1f167fa5). The window belongs to the
/// instance that makes the audio, so nothing is copied between instances;
/// this only keeps the host's cells and the editor's model telling the
/// same story.
pub(crate) struct LiveSync {
    /// VST3 parameter ids in `VstParams`-cell order.
    ids: Vec<u32>,
    /// v233: `id → cell` index, built once — `ids` never changes.
    id_cells: std::collections::HashMap<u32, usize>,
    /// Cell-order writability: read-only readouts are never synced.
    writable: Vec<bool>,
    params: std::sync::Arc<crate::vsthost::VstParams>,
    /// Last cell value seen per cell: a difference is a HOST write.
    seen_cell: Vec<f32>,
    /// Last editor-model value seen per cell: a difference is a PLUGIN
    /// write the plugin never reported (Surge XT, Overtonium).
    seen_model: Vec<f64>,
    generation: u64,
    /// v24: the ids this window has actually seen move.
    pub(crate) edited: std::collections::HashSet<u32>,
    /// v2270: finds the user's edits for the undo history.
    watch: knobs::KnobWatch,
}

impl LiveSync {
    /// Show the live cells in the editor model, then take that as the
    /// baseline for both directions.
    pub(crate) fn new(
        editor: &mut vst3_host::LiveEditor,
        ids: Vec<u32>,
        writable: Vec<bool>,
        params: std::sync::Arc<crate::vsthost::VstParams>,
    ) -> Self {
        editor.discard_stale_edits();
        let generation = params.generation();
        let mut seen_cell = Vec::with_capacity(ids.len());
        let mut seen_model = Vec::with_capacity(ids.len());
        for (k, &id) in ids.iter().enumerate() {
            let v = params.get(k);
            let mut m = editor.controller_value(id);
            // Only a real difference is written: re-selecting a program
            // parameter at its current value reloads the program.
            if writable.get(k).copied().unwrap_or(false) && (m as f32 - v).abs() > 1.0 / 8192.0 {
                editor.set_controller_value(id, v as f64);
                m = editor.controller_value(id);
            }
            seen_cell.push(v);
            seen_model.push(m);
        }
        Self {
            id_cells: id_cell_index(&ids),
            ids,
            writable,
            watch: knobs::KnobWatch::new(params.clone(), false),
            params,
            seen_cell,
            seen_model,
            generation,
            edited: std::collections::HashSet::new(),
        }
    }

    /// v2270: look for finished edits. Runs before [`Self::drain_edits`], which
    /// overwrites the values the knobs had. True when a finished edit changed a
    /// cell: its plugin named the knob but not the value.
    pub(crate) fn watch_edits(&mut self, editor: &mut vst3_host::LiveEditor, mouse: impl Fn() -> knobs::Mouse) -> bool {
        use knobs::Report;
        use vst3_host::plugin::ParameterEditKind as Kind;
        let mut told = editor.take_gestures().into_iter();
        let (id_cells, ids) = (&self.id_cells, &self.ids);
        let next = || loop {
            let e = told.next()?;
            let Some(&cell) = id_cells.get(&e.id) else { continue };
            return Some(match (e.kind, e.value) {
                (Kind::BeginGesture, _) => Report::Begin(cell as u32),
                (Kind::EndGesture, _) => Report::End(cell as u32),
                (Kind::ValueChange, v) => Report::Value(cell as u32, v.unwrap_or(f64::NAN)),
            });
        };
        let mut asked = Vec::new();
        self.watch.step(Instant::now(), next, mouse, |k| {
            let v = editor.controller_value(ids[k]);
            asked.push((k, v));
            Some(v as f32)
        });
        let mut touched = false;
        for (k, v) in asked {
            if v.is_finite() && v != self.seen_model[k] && self.writable.get(k).copied().unwrap_or(false) {
                self.seen_model[k] = v;
                self.params.follow(k, v as f32);
                self.seen_cell[k] = self.params.get(k);
                self.watch.wrote(k);
                self.edited.insert(self.ids[k]);
                touched = true;
            }
        }
        touched
    }

    /// v2380: see [`knobs::KnobWatch::send_keys`].
    pub(crate) fn send_keys(&self, window: u64) {
        self.watch.send_keys(window);
    }

    /// Edits the plugin's own UI reported, routed into the cells. True
    /// when there were any.
    pub(crate) fn drain_edits(&mut self, editor: &mut vst3_host::LiveEditor) -> bool {
        let Self { id_cells, seen_model, .. } = self;
        let edits = editor.take_edits(|id, value| {
            if let Some(&cell) = id_cells.get(&id) {
                seen_model[cell] = value;
            }
        });
        if edits.is_empty() {
            return false;
        }
        for &(id, value) in &edits {
            if let Some(&cell) = self.id_cells.get(&id) {
                self.seen_cell[cell] = value as f32;
                self.seen_model[cell] = value;
            }
            self.edited.insert(id);
        }
        let cells: Vec<usize> = edits.iter().filter_map(|(id, _)| self.id_cells.get(id).copied()).collect();
        route_param_edits3(edits, &self.id_cells, &self.params);
        for k in cells {
            self.watch.wrote(k);
        }
        true
    }

    /// Host writes (sliders, automation) shown in the open editor.
    pub(crate) fn push_host(&mut self, editor: &mut vst3_host::LiveEditor) {
        let generation = self.params.generation();
        if generation == self.generation {
            return;
        }
        self.generation = generation;
        for (k, &id) in self.ids.iter().enumerate() {
            let v = self.params.get(k);
            if v != self.seen_cell[k] && self.writable.get(k).copied().unwrap_or(false) {
                editor.forget_queued_edits(id);
                // A preset restore may already have set this controller.
                // Re-selecting the same program would lose unsaved tweaks.
                if (editor.controller_value(id) as f32 - v).abs() > f32::EPSILON {
                    editor.set_controller_value(id, v as f64);
                }
                self.seen_cell[k] = v;
                self.seen_model[k] = editor.controller_value(id);
            }
        }
    }

    /// v24 model-sync: values the plugin changed without reporting. True
    /// when a writable one moved.
    pub(crate) fn pull_model(&mut self, editor: &mut vst3_host::LiveEditor) -> bool {
        let mut touched = false;
        for (k, &id) in self.ids.iter().enumerate() {
            let m = editor.controller_value(id);
            if (m - self.seen_model[k]).abs() <= 1.0 / 8192.0 {
                continue;
            }
            self.seen_model[k] = m;
            if self.writable.get(k).copied().unwrap_or(false) {
                self.edited.insert(id);
                let old = self.seen_cell[k];
                self.params.follow(k, m as f32);
                self.seen_cell[k] = self.params.get(k);
                self.watch.wrote(k);
                self.watch.moved(Instant::now(), k, old);
                touched = true;
            }
        }
        self.watch.pulled(self.ids.len());
        touched
    }

    /// Test hook backing: move one cell the way the plugin's UI would.
    pub(crate) fn inject(&mut self, editor: &mut vst3_host::LiveEditor, cell: usize, v: f32) -> bool {
        let Some(id) = self.ids.get(cell).copied() else {
            return false;
        };
        editor.set_controller_value(id, v as f64);
        self.edited.insert(id);
        self.params.set(cell, v);
        self.watch.wrote(cell);
        self.seen_cell[cell] = self.params.get(cell);
        self.seen_model[cell] = editor.controller_value(id);
        true
    }

    /// Test hook backing: change the editor model and write nothing else.
    pub(crate) fn mutate_model(&self, editor: &mut vst3_host::LiveEditor, cell: usize, v: f32) {
        if let Some(&id) = self.ids.get(cell) {
            editor.set_controller_value(id, v as f64);
        }
    }

    /// `(id, value)` of everything edited, for the teardown patch.
    pub(crate) fn edited_values(&self, editor: &vst3_host::LiveEditor) -> Vec<(u32, f64)> {
        self.edited
            .iter()
            .map(|&id| (id, editor.controller_value(id)))
            .collect()
    }
}

// ------------------------------------------------------ v221 harvest gate
//
use std::time::{Duration, Instant};

/// v221: harvest bookkeeping shared by both editor twins (`x11.rs`,
/// `win32.rs`). The periodic housekeeping `save_state` and the teardown
/// harvest need DIFFERENT triggers and must never share one flag:
///
/// * [`is_changed`](Self::is_changed) — the sticky "something behind this
///   shadow changed" verdict (v20 semantics). It gates the teardown
///   harvest, which is MORE than `save_state`: the v20 silent-block flush
///   and the param-snapshot (`pcell`) run ONLY there, so resetting this
///   flag after a periodic save would silently drop host-set values from
///   the chunk (the v20 PROBE FACT).
/// * [`due`](Self::due) → [`commit`](Self::commit) — the periodic gate:
///   edge-triggered and quiescence-gated. Before v221 the flag behind it
///   was the sticky one, so the FIRST parameter touch — or a single idle
///   model-sync jitter — serialized the FULL plugin state on EVERY 500 ms
///   housekeeping beat for the editor's entire open lifetime, with a
///   fresh Vec per beat, on the one vst2-gui pump thread that services
///   all editors (HIGH finding, opt-sweep-20261130-host). Now: at most
///   one serialization per change-quiet-period; a continuous drag or
///   jitter defers serialization until quiescence instead of storming
///   the pump; the teardown harvest still guarantees the final state.
#[derive(Clone, Copy)]
pub(crate) struct HarvestGate {
    changed: bool,
    pending: bool,
    last_change: Instant,
}

impl HarvestGate {
    /// No new change may have arrived for this long before a periodic
    /// `save_state` runs. The crash-loss window grows from one beat
    /// (500 ms) to `QUIESCE + one beat` (~2.5 s) — the accepted cost
    /// (card t_6e3b3bfe); every non-crash close is covered by the
    /// teardown harvest regardless.
    pub(crate) const QUIESCE: Duration = Duration::from_millis(2000);

    pub(crate) fn new() -> Self {
        Self {
            changed: false,
            pending: false,
            last_change: Instant::now(),
        }
    }

    /// A demonstrable state change (plugin-UI edit, model-sync diff,
    /// restartComponent announcement, host injection): arms the periodic
    /// harvest and restarts the quiescence timer. ALL edit sites route
    /// through here.
    pub(crate) fn mark_edit(&mut self) {
        self.changed = true;
        self.pending = true;
        self.last_change = Instant::now();
    }

    /// The sticky teardown-harvest gate (v20). Never reset while open.
    pub(crate) fn is_changed(&self) -> bool {
        self.changed
    }

    /// A periodic `save_state` is due: harvest armed, and nothing new
    /// arrived for [`QUIESCE`](Self::QUIESCE).
    pub(crate) fn due(&self) -> bool {
        self.pending_at(Instant::now())
    }

    /// [`due`](Self::due) against an explicit clock — deterministic hook
    /// for the beat-simulating pins; production calls [`due`](Self::due).
    pub(crate) fn pending_at(&self, now: Instant) -> bool {
        self.pending && now.saturating_duration_since(self.last_change) >= Self::QUIESCE
    }

    /// A chunk landed in the shared cell: disarm until the next change.
    /// A FAILED save does not commit — the next beat retries.
    pub(crate) fn commit(&mut self) {
        self.pending = false;
    }
}

impl Default for HarvestGate {
    fn default() -> Self {
        Self::new()
    }
}

// ------------------------------------------------ v238 parameter pull budget

/// v238: parameter-readback scheduler shared by both editor twins
/// (`x11.rs`, `win32.rs`). The 500 ms housekeeping beat used to pull
/// ALL `ncell` parameters one-by-one through `effGetParam` — every
/// dispatch a full socket RPC on a yabridge-bridged VST2, so a
/// 1000-param bridged plugin ran ~1000 serial round-trips per beat on
/// the one vst2-gui pump thread that services every editor (MED
/// finding #4, opt-sweep-20261130-host). The beat now pulls ONE
/// budgeted window per beat behind a rotating cursor: per-beat cost
/// is capped at [`BUDGET`](Self::BUDGET) dispatches and the mirror
/// still converges within `ceil(ncell / BUDGET)` beats. Plugins with
/// at most BUDGET params — effectively every plugin — pull the FULL
/// set every beat exactly as before, so no slider-mirror freshness
/// regresses; the teardown sync stays full, so persistence stays
/// exact regardless of where the cursor sits.
#[derive(Clone, Copy)]
pub(crate) struct PullBudget {
    next: usize,
}

impl PullBudget {
    /// Max `effGetParam` dispatches per housekeeping beat. 64 keeps a
    /// worst-case beat to a few ms of RPC even on a pathological
    /// vendor param dump (v233's O(N²) finding proves those exist at
    /// 1000+), converging a 1000-param plugin in 16 beats (~8 s) —
    /// and normal-size plugins fit entirely, unchanged.
    pub(crate) const BUDGET: usize = 64;

    pub(crate) fn new() -> Self {
        Self { next: 0 }
    }

    /// Run one beat's pull: invokes `pull(k)` for at most
    /// [`BUDGET`](Self::BUDGET) parameter indices — all of
    /// `0..ncell` when they fit — starting at the rotating cursor,
    /// wrapping around `ncell`, then advances the cursor. Returns the
    /// number of indices pulled; `ncell == 0` is a no-op.
    pub(crate) fn beat(&mut self, ncell: usize, mut pull: impl FnMut(usize)) -> usize {
        if ncell == 0 {
            return 0;
        }
        let n = Self::BUDGET.min(ncell);
        let start = self.next % ncell;
        for i in 0..n {
            pull((start + i) % ncell);
        }
        self.next = (start + n) % ncell;
        n
    }
}

/// v263 (card t_b71497b9): the CLAP embed-refusal LAW, one home for both
/// twins. A `show()` returning `false` right after a SUCCESSFUL
/// `set_parent()` is a plugin-side lie, not a refusal: the nice-plug 0.1.10
/// CLAP wrapper (Bus-Channel-Strip and the whole vizia/baseview plugin
/// class) embeds AND maps its window inside `set_parent` (their
/// `ext_gui_show` is hardcoded `false` — "wouldn't make any sense for
/// embedded editors", their TODO) which contradicts clap `ext/gui.h`
/// step 12: the embedded flow still ends with `show()`. Refusing on that
/// verdict destroys a fully-mapped, painting editor. Only a failed
/// `set_parent` is a refusal; a lying `show()` falls through to the Verify
/// phase, which retires honestly when NO live child window or painted
/// pixel appears within VERIFY_PATIENCE (the existing both-OS watchdog).
pub(crate) fn clap_embed_refused(parented: bool, shown: bool) -> bool {
    let _ = shown;
    !parented
}

// ------------------------------------------------------------------ seam
//
// Source-consistency pins for the twin split (slooper-dev standing order:
// every seam carries sabotage-verifiable pins). These run on the PRIMARY
// OS (Linux) today and assert the STRUCTURE both twins must keep; the
// `#[cfg(windows)]` half executes in the W10 Windows CI job.
#[cfg(test)]
mod seam_tests {
    /// Strip `//` comment lines so doc prose cannot satisfy (or poison) a
    /// source-scan pin, and cut the `#[cfg(test)]` tail so the pins' OWN
    /// match-strings can never self-satisfy (the w5/w6/w7 pattern).
    fn code_lines(path: &str) -> String {
        code_text(&std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {path}: {e}")))
    }

    fn code_text(src: &str) -> String {
        let body = src.split("\n#[cfg(test)]").next().unwrap_or("");
        body.lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn twin_path(os: &str) -> String {
        format!("{}/src/vstedit/{}.rs", env!("CARGO_MANIFEST_DIR"), os)
    }

    /// Every `pub`/`pub(crate)` item name the twin exports (top-level fns,
    /// types — not their methods).
    fn surface(code: &str) -> std::collections::BTreeSet<String> {
        let mut out = std::collections::BTreeSet::new();
        for l in code.lines() {
            let t = l.trim_start();
            for pre in [
                "pub fn ",
                "pub(crate) fn ",
                "pub struct ",
                "pub enum ",
                "pub type ",
            ] {
                if let Some(rest) = t.strip_prefix(pre) {
                    let name: String = rest
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_')
                        .collect();
                    if !name.is_empty() {
                        out.insert(name);
                    }
                }
            }
        }
        out
    }

    /// The two twins must export the SAME public surface, and it must be
    /// the whole surface the tree calls (this list is the historical
    /// vstedit.rs surface — adding a twin item without the other, or
    /// dropping either, goes red).
    #[test]
    fn w8_twins_export_the_same_surface() {
        let a = surface(&code_lines(&twin_path("x11")));
        let b = surface(&code_lines(&twin_path("win32")));
        let required: std::collections::BTreeSet<String> = [
            "editors_active",
            "enter_probe_mode",
            "set_probe_mode",
            "container_is_viewable",
            "request_wm_delete",
            "EditorWindow",
            "open_editor",
            "pump_editors",
            "open_vst3_editor",
            "inject_shadow_edit",
            "mutate_shadow_model",
            "x11_available",
            "probe_child",
            // W8b embed seam (win32 = machinery, x11 = documented inert).
            "embed_requested",
            "set_embed_parent",
            "set_container_rect",
            "main_thread_hwnd",
            // W8b p2-b: hide policy for the v47 dock integration.
            "set_container_visible",
            // W8b p2-c: detach/re-dock toggle (win32 = the SetParent dance,
            // x11 = documented inert; the live window style is the state).
            "detach_to_toplevel",
            "redock_to_embed",
            "container_is_detached",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        for r in &required {
            assert!(a.contains(r), "x11 twin lost {r}");
            assert!(b.contains(r), "win32 twin lost {r}");
        }
        assert_eq!(a, b, "vstedit twin surfaces drifted apart");
    }

    /// The X11 FFI stays sealed inside the cfg(unix) twin, and the Win32
    /// twin never grows X or libc-fork code. The `from_x11` call (the sole
    /// W1-triaged gnullvm error) must exist ONLY in x11.rs.
    #[test]
    fn w8_x11_ffi_sealed_to_the_unix_twin() {
        let w = code_lines(&twin_path("win32"));
        for forbidden in [
            "XOpenDisplay",
            "X11",
            "from_x11",
            "libc::",
            "fork(",
            "XGetImage",
            "os::unix",
        ] {
            assert!(
                !w.contains(forbidden),
                "win32 twin references {forbidden} — X/POSIX leaked across the seam"
            );
        }
        // mod.rs gates each twin by OS, and the x11 twin keeps the Linux
        // machinery it shipped with (split-day markers).
        let mc = code_lines(&format!(
            "{}/src/vstedit/mod.rs",
            env!("CARGO_MANIFEST_DIR")
        ));
        assert!(mc.contains("#[cfg(unix)]\nmod x11;"), "x11 twin ungated!");
        assert!(
            mc.contains("#[cfg(windows)]\nmod win32;"),
            "win32 twin ungated!"
        );
        let x = code_lines(&twin_path("x11"));
        for marker in [
            "install_x_error_handler",
            "drain_events",
            "XGetImage",
            "from_x11",
        ] {
            assert!(x.contains(marker), "x11 twin lost {marker}");
        }
    }

    /// Each OS asserts its own backend-availability truth. On Linux the
    /// gate is DISPLAY-env-only (never opens a probe display next to the
    /// GUI thread's connections); on Windows the Win32 window station is
    /// simply there.
    #[cfg(unix)] // DISPLAY-only gate is the LINUX truth (win32 stub answers always-on)
    #[test]
    fn w8_linux_backend_gate() {
        let want = std::env::var_os("DISPLAY").is_some();
        assert_eq!(crate::vstedit::x11_available(), want);
    }

    #[cfg(windows)]
    #[test]
    fn w8_windows_backend_gate_and_shape() {
        // Win32 is always available; the name stays so shared call sites
        // (ui.rs / vsthost.rs editor gates) remain untouched.
        assert!(crate::vstedit::x11_available());
        // Handle-shape pins on the null HWND: honest refusals, no panics.
        assert_eq!(crate::vstedit::container_is_viewable(0), None);
        assert!(!crate::vstedit::request_wm_delete(0));
        // v84 (t_dc8d6666): the "no path env = nothing-to-test verdict"
        // assertion used to call probe_child IN-PROCESS. That was legal
        // pre-v73 (plain `return 0`), but v73's d4b836c made every probe
        // verdict announce itself by IMMEDIATE process death (probe_exit
        // -> TerminateProcess(0) on the Win32 twin) — so since Nov 16 the
        // call here KILLED THE HARNESS mid-suite with exit code 0 on
        // every windows-native run, and the whole suite tail (vstedit's
        // rest, all of vsthost) silently never ran while the step stayed
        // green. Found because the v84 CI log-guard reddened the missing
        // `test result:` line. probe_child's contract lives in a CHILD
        // now — the only sanctioned host (W12e rule: CI-staged
        // SLOOPER_PROBE_EXE, never the harness), bounded wait so a guard
        // that never fires FAILS instead of hanging.
        let exe = std::env::var_os("SLOOPER_PROBE_EXE").filter(|p| !p.is_empty());
        let Some(exe) = exe else {
            eprintln!(
                "SKIP: SLOOPER_PROBE_EXE unset (CI sets it) — gate/shape \
                 asserts above still ran; the probe verdict needs the child"
            );
            return;
        };
        let mut child = std::process::Command::new(&exe)
            .env("SLOOPER_EDITOR_PROBE", "V2")
            .env_remove("SLOOPER_EDITOR_PROBE_PATH")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn vstedit probe child");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let st = loop {
            match child.try_wait().expect("try_wait") {
                Some(st) => break st,
                None if std::time::Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("probe child exceeded 60 s (a guard that never fires must FAIL)");
                }
                None => std::thread::sleep(std::time::Duration::from_millis(100)),
            }
        };
        assert_eq!(
            st.code(),
            Some(0),
            "no-path editor-probe verdict must be exit 0 (TerminateProcess(0) \
             per the v73 milestone-exit contract); status = {st:?}"
        );
    }

    // ------------------------------------------------------------ W8b embed
    //
    // The embed seam: Windows grows the machinery, Linux stays the frozen
    // documented inert — each OS asserts its own truth (standing rule).

    /// Linux: embedding is structurally impossible — every embed entry
    /// point answers inert, EVEN with the Windows env flag set, so no
    /// stray environment can ever route the shipped X11 path down a
    /// half-implemented embed road.
    #[cfg(unix)]
    #[test]
    fn w8b_x11_embed_api_inert() {
        let had = std::env::var_os("SLOOPER_WIN_EMBED");
        std::env::set_var("SLOOPER_WIN_EMBED", "1");
        assert!(!crate::vstedit::embed_requested(), "Linux must never embed");
        assert_eq!(crate::vstedit::main_thread_hwnd(), None);
        // Inert calls never panic, always refuse.
        crate::vstedit::set_embed_parent(0x1234);
        assert!(!crate::vstedit::set_container_rect(0x1234, 0, 0, 10, 10));
        crate::vstedit::set_embed_parent(0);
        // W8b p2-b additions answer inert too (the sync pass that calls
        // them never runs on Linux, and even if it did: no-ops).
        assert!(!crate::vstedit::set_container_visible(0x1234, false));
        // W8b p2-c: the detach toggle is equally inert — there is no embed
        // machinery here, so nothing detaches, nothing re-docks, and
        // nothing ever reads as detached.
        assert!(!crate::vstedit::detach_to_toplevel(0x1234));
        assert!(!crate::vstedit::redock_to_embed(0x1234));
        assert!(!crate::vstedit::container_is_detached(0x1234));
        match had {
            Some(v) => std::env::set_var("SLOOPER_WIN_EMBED", v),
            None => std::env::remove_var("SLOOPER_WIN_EMBED"),
        }
    }

    /// Windows: the env gate reads live (empty = unset, the paths rule),
    /// and the null handle still answers honestly.
    #[cfg(windows)]
    #[test]
    fn w8b_windows_embed_gate_reads_env() {
        let had = std::env::var_os("SLOOPER_WIN_EMBED");
        std::env::remove_var("SLOOPER_WIN_EMBED");
        assert!(!crate::vstedit::embed_requested());
        std::env::set_var("SLOOPER_WIN_EMBED", "");
        assert!(!crate::vstedit::embed_requested(), "empty = unset");
        std::env::set_var("SLOOPER_WIN_EMBED", "1");
        assert!(crate::vstedit::embed_requested());
        std::env::set_var("SLOOPER_WIN_EMBED", "0");
        assert!(
            crate::vstedit::embed_requested(),
            "any non-empty value enables (parity with SLOOPER_SCAN_INLINE)"
        );
        assert!(!crate::vstedit::set_container_rect(0, 1, 2, 3, 4));
        // W8b p2-b honest refusals on the null HWND.
        assert!(!crate::vstedit::set_container_visible(0, true));
        // W8b p2-c honest refusals on the null HWND (the full round trip
        // lives in the win32 `w8c_*` functional pins).
        assert!(!crate::vstedit::detach_to_toplevel(0));
        assert!(!crate::vstedit::redock_to_embed(0));
        assert!(!crate::vstedit::container_is_detached(0));
        match had {
            Some(v) => std::env::set_var("SLOOPER_WIN_EMBED", v),
            None => std::env::remove_var("SLOOPER_WIN_EMBED"),
        }
    }

    /// A chrome slot is already relative to the main window: the container
    /// rect is the slot times the live scale and nothing else.
    #[test]
    fn v3070_embed_slot_maps_to_client_pixels() {
        use crate::vstedit::embed_container_px;
        assert_eq!(embed_container_px([820.0, 57.0, 480.0, 256.0], 1.0), (820, 57, 480, 256));
        assert_eq!(embed_container_px([100.0, 40.0, 320.0, 170.0], 1.5), (150, 60, 480, 255));
        assert_eq!(embed_container_px([0.0, 0.0, 2.0, 0.0], 1.0), (0, 0, 8, 8), "never degenerate");
    }

    /// Source pins for the embed wiring:
    /// * win32 creates containers through the ONE embed-aware helper, in
    ///   BOTH generations, and its child mode really uses `WS_CHILD`;
    /// * ui.rs gates the pass on `embed_requested`, grabs the parent via
    ///   `main_thread_hwnd`, wraps opens with `set_embed_parent`, and
    ///   NEVER calls `set_container_rect` outside a `vsthost::post`
    ///   closure (direct cross-thread `SetWindowPos` is the deadlock the
    ///   module docs forbid).
    #[test]
    fn w8b_embed_wiring_is_seamed() {
        let w = code_lines(&twin_path("win32"));
        assert!(
            w.contains("fn create_container"),
            "win32 lost create_container"
        );
        assert!(w.contains("WS_CHILD"), "child mode lost WS_CHILD");
        assert!(
            w.matches("create_container(").count() >= 3,
            "create_container must serve both generations + its definition"
        );
        // v270 (card t_36d000e8): the production open paths no longer
        // block — the embed parent is CAPTURED on the UI lane at open
        // time and carried into the queued creation job through the
        // explicit-parent helper (a job-time global read would race the
        // set_embed_parent(0) clear). Definition + both VST generations
        // + the CLAP twin = 4 call shapes; the test wrapper adds one.
        assert!(
            w.contains("fn create_container_at"),
            "win32 lost the explicit-parent container helper (v270 law)"
        );
        assert!(
            w.matches("create_container_at(").count() >= 4,
            "create_container_at must serve both VST generations + CLAP (v270 law)"
        );
        assert!(
            w.matches("embed_parent().map(").count() >= 3,
            "every production open path must CAPTURE the embed parent at open time (v270 law)"
        );

        let ui = code_text(crate::ui::ui_src());
        assert!(ui.contains("embed_wanted()"), "ui lost the embed predicate");
        assert!(
            ui.contains("fn embed_wanted") && ui.contains("self.win_embed"),
            "the predicate must ride the Config-backed switch"
        );
        assert!(ui.contains("embed_requested()"), "ui lost the env override");
        assert!(
            ui.contains("main_thread_hwnd()"),
            "ui lost the embed parent grab"
        );
        assert!(ui.contains("set_embed_parent(p)"), "ui lost the open wrap");
        // W8b p2-a: the Config switch is persisted and offered (the
        // settings row is Windows-gated, but the seam lives cross-OS).
        assert!(
            ui.contains("win_editor_embed: self.win_embed"),
            "the Settings switch must persist into Config"
        );
        let cfg = code_lines(&format!("{}/src/config.rs", env!("CARGO_MANIFEST_DIR")));
        assert!(
            cfg.contains("pub win_editor_embed: bool"),
            "Config lost the win_editor_embed field"
        );
        let pos = ui
            .find("set_container_rect(")
            .expect("ui must sync embed rects");
        let window = &ui[pos.saturating_sub(240)..pos];
        assert!(
            window.contains("vsthost::post"),
            "set_container_rect must run on the vst2-gui thread via vsthost::post"
        );
        // W8b p2-b: dock integration + hide policy wiring.
        assert!(
            ui.contains("fn embed_sync_pass"),
            "the geometry/visibility sync must be its own pass"
        );
        let sf = ui
            .find("side_frames(ui, self);")
            .expect("side_frames call site");
        let after_sf = &ui[sf..];
        let cp = after_sf
            .find("central_panels(ui, self);")
            .expect("central_panels call site");
        assert!(
            after_sf[..cp].contains("embed_sync_pass("),
            "embed_sync_pass must land between side_frames and central_panels \
             (docked bodies record their slot in side_frames)"
        );
        assert!(
            ui.contains("vstedit::embed_container_px(*r, ppp)"),
            "the sync pass must place containers through the one slot mapping"
        );
        let vis = ui
            .find("set_container_visible(")
            .expect("hide policy must call set_container_visible");
        let visw = &ui[vis.saturating_sub(240)..vis];
        assert!(
            visw.contains("vsthost::post"),
            "set_container_visible must run on the vst2-gui thread via vsthost::post"
        );
        // Dock membership: BOTH chrome kinds registered as dock members and
        // dispatched to the shared body. Assert the BODY-CALL marker (not a
        // bare "DynKind::Vst(t) =>", which the key()/from_key() match arms
        // also contain and would satisfy the check vacuously).
        assert!(
            ui.contains("DynKind::Vst(t),") && ui.contains("DynKind::VstFx(k.0, k.1),"),
            "embed pass must register Vst/VstFx dock members"
        );
        assert!(
            ui.matches("app.embed_body(ui, xid, size, painted)").count() >= 2,
            "dyn_body must dispatch both native-editor kinds through embed_body"
        );
        // The chrome's own float + close suppression wiring.
        assert!(
            ui.contains("self.embed_chrome(ctx, idx, kind, xid, size, painted)")
                && ui.contains("self.dyn_dock_skip(idx)"),
            "embed pass must skip the float chrome when docked and draw it otherwise"
        );
        assert!(
            ui.contains("fn chrome_closing_close") && ui.contains("chrome_closing.contains(&xid)"),
            "close-in-flight suppression must gate both the float and dock paths"
        );
        // Hide policy inputs (v1): any open menu/popup area or a carry.
        assert!(
            ui.contains("egui::Order::Foreground") && ui.contains("free_drag.is_some()"),
            "hide policy must consider open popups and window carries"
        );
        // W8b p2-c: the detach toggle. Placeholder body gates on the LIVE
        // style and posts the re-dock; the slot menu row goes through the
        // kind filter; the sync pass must keep both hands off detached
        // containers. As in p2-b, assert CALLS (thread-rule window
        // included), not patterns a definition could satisfy vacuously.
        let eb = ui.find("fn embed_body").expect("embed body");
        let ebw = &ui[eb..(eb + 1800).min(ui.len())];
        assert!(
            ebw.contains("crate::vstedit::container_is_detached(xid)"),
            "embed_body must read the live style for the placeholder"
        );
        let rd = ebw
            .find("redock_to_embed(")
            .expect("placeholder must offer the way back");
        assert!(
            ebw[..rd].contains("vsthost::post"),
            "redock_to_embed must run on the vst2-gui thread via vsthost::post"
        );
        assert!(
            ebw[..rd].contains("dock back into slooper"),
            "the placeholder must carry its own label"
        );
        let sm = ui.find("fn window_slot_menu").expect("slot menu");
        let smw = &ui[sm..(sm + 3600).min(ui.len())];
        assert!(
            smw.contains("native_member_container(app, idx)"),
            "slot menu must offer detach through the kind filter"
        );
        let dt = smw
            .find("detach_to_toplevel(")
            .expect("slot menu must detach through the seam");
        assert!(
            smw[..dt].contains("vsthost::post"),
            "detach_to_toplevel must run on the vst2-gui thread via vsthost::post"
        );
        assert!(
            smw.contains("detach to native window"),
            "the detach row must carry its own label"
        );
        let sp = ui.find("fn embed_sync_pass").expect("sync pass");
        let spw = &ui[sp..(sp + 2600).min(ui.len())];
        assert!(
            spw.matches("container_is_detached(").count() >= 2,
            "sync pass must skip detached containers for BOTH geometry and \
             visibility (a parent-client coord would teleport a top-level)"
        );
        assert!(
            spw.contains("self.embed_sync.remove(&xid)"),
            "detaching must drop the geometry-diff entry so re-dock re-lands the slot rect"
        );
    }

    // ---------------------------------------------------------------- W12c
    //
    // DPI battery, chrome side: a plugin's effEditRect is PHYSICAL px,
    // the container keeps those px 1:1 at ANY live scale, and only the
    // chrome slot divides through `pixels_per_point`. The pins split the
    // contract: pure math here (runs on every OS / every CI job), exact
    // chrome call literals as a source scan (the W8b idiom — sync-pass
    // geometry can't be feature-driven on Linux, embed early-returns).

    #[test]
    fn w12c_slot_points_round_trips_to_plugin_px() {
        // THE contract of the task: pt = px / ppp (chrome) and physical
        // = (pt * ppp).round().max(8) (sync pass) is the plugin's px at
        // every common scale, including odd sizes no scale factor
        // divides evenly.
        for ppp in [1.0f32, 1.25, 1.5, 1.75, 2.0, 0.75] {
            for (w, h) in [(900i32, 480), (913, 487), (8, 8), (1920, 1), (37, 1080)] {
                let (sw, sh) = crate::vstedit::editor_slot_points((w, h), ppp);
                // The mapping embed_sync_pass lands the slot with.
                let (_, _, pw, ph) = crate::vstedit::embed_container_px([0.0, 0.0, sw, sh], ppp);
                assert_eq!(
                    (pw, ph),
                    (w.max(8), h.max(8)),
                    "round trip lost px at ppp {ppp} for {w}x{h}"
                );
            }
        }
    }

    #[test]
    fn w12c_slot_points_degrades_honestly() {
        // A degenerate scale never produces an infinite/NaN slot — it
        // means 1:1, the honest pre-DPI reading.
        for bad in [0.0f32, -1.0, f32::NAN, f32::INFINITY] {
            let got = crate::vstedit::editor_slot_points((900, 480), bad);
            assert!(
                got.0.is_finite() && got.1.is_finite(),
                "slot went non-finite at ppp {bad}"
            );
            assert_eq!(got, (900.0, 480.0), "degenerate ppp must mean 1:1");
        }
        // And the 8 px floor survives the smallest nonsense.
        assert_eq!(
            crate::vstedit::editor_slot_points((0, -100), 1.0),
            (8.0, 8.0)
        );
    }

    #[test]
    fn w12c_chrome_treats_plugin_px_as_physical() {
        let ui = code_text(crate::ui::ui_src());
        // The px->pt conversion rides the LIVE scale in the two chrome
        // places that consume the plugin size. EXACT call literals: a
        // hand-edited `1.0` or a cached scale at either call site goes
        // red here (comments are stripped, so pin prose cannot help).
        assert!(
            ui.contains("crate::vstedit::editor_slot_points(size, ui.ctx().pixels_per_point())"),
            "embed_body must reserve the slot as plugin px / LIVE ppp"
        );
        assert!(
            ui.contains("crate::vstedit::editor_slot_points(size, ctx.pixels_per_point())"),
            "embed_chrome must default-size the float from plugin px / LIVE ppp"
        );
        assert_eq!(
            ui.matches("editor_slot_points(").count(),
            2,
            "the conversion lives in exactly the two chrome sites (slot + float default)"
        );
        // The sync pass still lands points at the LIVE ppp — the W12c
        // contract is the ROUND TRIP, so both halves must stay live.
        let sp = ui.find("fn embed_sync_pass").expect("sync pass");
        let spw = &ui[sp..(sp + 2600).min(ui.len())];
        assert!(
            spw.contains("let ppp = ctx.pixels_per_point();")
                && spw.contains("vstedit::embed_container_px(*r, ppp)"),
            "embed_sync_pass must multiply the slot by the live pixels_per_point"
        );
        // Linux inertness gate untouched (the W8b p1 contract).
        assert!(
            ui.contains("fn embed_wanted") && ui.contains("embed_hwnd.is_none()"),
            "the embed passes must keep their Linux early-return"
        );
    }

    /// v73 (S8): the editor-probe child must announce EVERY verdict by a
    /// teardown-immune process exit. sfizz 1.2.3's LeakDetector
    /// `__builtin_trap()`s from a static destructor at process exit after
    /// a perfectly healthy editor session; if the child RETURNS from
    /// probe_child, that trap lands in process teardown, the parent reads
    /// SIGTRAP as "editor crashes", and the crash guard caches a BAN
    /// forever (mtime key). Pinned twin invariant: zero plain returns
    /// left inside probe_child, a fixed milestone-exit count, and the
    /// helper itself bypasses teardown (`_exit` / `TerminateProcess`).
    /// code_lines() already cuts comment lines and the test tail.
    #[test]
    fn v73_probe_child_exits_are_teardown_immune() {
        for os in ["x11", "win32"] {
            let code = code_lines(&twin_path(os));
            let helper_start = code
                .find("fn probe_exit")
                .unwrap_or_else(|| panic!("{os}: probe_exit helper missing (v73)"));
            let helper_end = code[helper_start..]
                .find("\n}\n")
                .expect("probe_exit close")
                + helper_start
                + 3;
            let helper = &code[helper_start..helper_end];
            let start = code
                .find("pub fn probe_child")
                .expect("probe_child twin");
            let end = code[start..].find("\n}\n").expect("probe_child close") + start + 3;
            let body = &code[start..end];
            assert_eq!(
                body.matches("return 0").count() + body.matches("return 2").count(),
                0,
                "{os}: probe_child leaked a plain return — vendor teardown \
                 (sfizz LeakDetector class) would speak before process exit"
            );
            // v259 added the CLAP refusal exit: 7 zero-exits per twin.
            assert_eq!(
                body.matches("probe_exit(0)").count(),
                7,
                "{os}: probe_exit(0) milestone count drifted (8 exits, one non-zero)"
            );
            assert_eq!(
                body.matches("probe_exit(2)").count(),
                1,
                "{os}: load-failure milestone (probe_exit(2)) missing"
            );
            // The helper itself must bypass the teardown window, per OS.
            if os == "x11" {
                assert!(
                    helper.contains("libc::_exit"),
                    "x11: probe_exit is not _exit-based (atexit/static dtors reachable)"
                );
            } else {
                assert!(
                    helper.contains("TerminateProcess"),
                    "win32: probe_exit is not TerminateProcess-based \
                     (CRT atexit/DLL detach reachable)"
                );
            }
        }
    }

    /// v85 (TS-007): the decorate beat raises the proven editor to the
    /// front (floating-window parity: kwin's focus-steal prevention can
    /// otherwise map the container behind the main window) — exactly once
    /// per decorate, per twin — and NONE of the decorate work may leak
    /// into the pre-effEditOpen creation path (the bare-container rule:
    /// any window property before effEditOpen breaks plugin mapping).
    #[test]
    fn v85_decorate_raises_front_after_proof() {
        let x = code_lines(&twin_path("x11"));
        // VST2 + VST3 + CLAP decorate = 3, plus the CLAP req_show
        // re-raise (v259 plugin-driven bring-to-front) = 4.
        assert_eq!(
            x.matches("XRaiseWindow(self.d, self.win)").count(),
            4,
            "all three decorate fns (VST2 + VST3 + CLAP) must raise the front"
        );
        // v259: declaration + 3 decorate sites + the XEmbed _XEMBED_INFO
        // write = 5; v1290 adds the rename retitle = 6.
        assert_eq!(
            x.matches("XChangeProperty").count(),
            6,
            "FFI declaration + all three decorate sites publish _NET_WM_NAME"
        );
        assert_eq!(
            x.matches("c\"_NET_WM_NAME\"").count(),
            4,
            "all three decorates and the retitle carry the UTF-8 identity title"
        );
        let w = code_lines(&twin_path("win32"));
        // 3 decorate raises + the CLAP req_show re-raise (v259) = 4.
        assert_eq!(
            w.matches("bring_to_front(self.win);").count(),
            4,
            "all Win32 decorate fns raise (front-on-open twin parity)"
        );
        // The creation path stays BARE: make_editor/make_editor3 may not
        // raise, title, or touch properties before effEditOpen proves.
        for twin in ["x11", "win32"] {
            let c = code_lines(&twin_path(twin));
            for maker in ["unsafe fn make_editor(", "unsafe fn make_editor3("] {
                let start = c.find(maker).unwrap_or_else(|| panic!("{twin}: {maker} gone"));
                let body = &c[start..start + c[start..].find("\n}\n").unwrap()];
                for forbidden in ["XRaiseWindow", "XChangeProperty", "XStoreName"] {
                    assert!(
                        !body.contains(forbidden),
                        "{twin} {maker} grew a pre-effEditOpen window property: {forbidden}"
                    );
                }
            }
        }
    }

    /// v3390: on Windows a raise alone leaves the editor behind the main
    /// window, so the one raise helper also takes the foreground. Not for
    /// probe windows, and never by making the main window the owner. What the
    /// user sees is pinned by `v3390_editor_opens_in_front_of_the_main_window`.
    #[test]
    fn v3390_win32_raise_takes_the_foreground() {
        let w = code_lines(&twin_path("win32"));
        let start = w.find("unsafe fn bring_to_front(").expect("the shared raise");
        let body = &w[start..start + w[start..].find("\n}\n").unwrap()];
        let at = |needle: &str| body.find(needle).unwrap_or_else(|| panic!("the raise lost `{needle}`"));
        let order = [
            at("if probe_mode() {\n        return;"),
            at("SetWindowPos(win, None,"),
            at("if container_is_detached("),
            at("SetForegroundWindow(win)"),
        ];
        assert!(order.is_sorted(), "probe windows are left alone, docked ones only raised: {order:?}");
        for forbidden in ["GWLP_HWNDPARENT", "AttachThreadInput"] {
            assert!(!w.contains(forbidden), "win32 editors must not share the UI thread's input: {forbidden}");
        }
    }

    /// v85 (TS-007): both twins' EditorWindow carries the identity the
    /// window was opened with, at BOTH open paths (VST2 + VST3), with the
    /// accessor that ui.rs echoes use as their subject.
    #[test]
    fn v85_identity_field_is_carried_by_both_twins() {
        for os in ["x11", "win32"] {
            let c = code_lines(&twin_path(os));
            assert_eq!(c.matches("pub fn identity(&self) -> &str").count(), 1, "{os}: identity accessor");
            // v259: three open paths (VST2, VST3, CLAP) — all carry it.
            assert_eq!(c.matches("\n        identity,").count(), 3, "{os}: every constructor sets it");
            assert!(c.contains("let identity = title.clone();"), "{os}: handle must keep its own copy (title moves into the GUI-thread closure)");
        }
    }

    /// v263 (card t_b71497b9): the CLAP embed-refusal law — truth table.
    /// A `show()` that lies (`false`) after a SUCCESSFUL `set_parent()` is
    /// the nice-plug/vizia plugin-class signature (ext_gui_show hardcoded
    /// false; the editor is already embedded AND mapped); it must NOT
    /// refuse — the Verify watchdog owns that verdict. Only a failed
    /// `set_parent` refuses outright.
    #[test]
    fn v263_clap_embed_refusal_law() {
        assert!(!super::clap_embed_refused(true, true), "normal embed must proceed");
        assert!(
            !super::clap_embed_refused(true, false),
            "lying show() after a live embed must NOT refuse (v263: destroys a mapped, painting editor otherwise)"
        );
        assert!(
            super::clap_embed_refused(false, true),
            "failed set_parent still refuses (honest-fallback doctrine)"
        );
        assert!(
            super::clap_embed_refused(false, false),
            "failed set_parent still refuses (honest-fallback doctrine)"
        );
    }

    /// v263 (card t_b71497b9): BOTH twins' `make_editor_clap` must gate the
    /// refusal through the shared law — the lying-show class is cross-OS,
    /// and a twin drifting back to the raw `!parented || !shown` gate must
    /// go red on the SAME scan on either OS (runs in the windows-native
    /// lane too). `code_lines` strips `//` lines, so a commented-out call
    /// site cannot satisfy this pin.
    #[test]
    fn v263_clap_twins_gate_refusal_through_law() {
        for os in ["x11", "win32"] {
            let code = code_lines(&twin_path(os));
            let body = code
                .split("fn make_editor_clap")
                .nth(1)
                .unwrap_or_else(|| panic!("{os} twin has no make_editor_clap"))
                .split("\n}")
                .next()
                .unwrap_or("");
            assert!(!body.is_empty(), "{os}: empty make_editor_clap body extract");
            assert!(
                body.contains("super::clap_embed_refused(parented, shown)"),
                "{os} twin: refusal gate is not wired to the shared law"
            );
            assert!(
                !body.contains("!parented || !shown"),
                "{os} twin: raw shown-gate regression (v263 law bypassed)"
            );
        }
    }
}


    /// v259 (card t_de9809a4) AC1 evidence pin, CROSS-OS: opens a REAL
    /// gui-bearing CLAP through the shipped flow and proves the
    /// create/parent/show/verify path paints on the OS running the test.
    /// Path from SLOOPER_CLAP_REAL_TEST ONLY (no default path; the windows CI
    /// step downloads Surge XT.clap and sets it, the Linux evidence run
    /// points it at e.g. ~/.clap/CHOWTapeModel.clap). Skips silently when the
    /// env is unset or the file is absent — only the ignored slow-tier
    /// invocation with the env set is evidence (the CI step greps its
    /// `evidence: painted` line).
    #[test]
    #[ignore = "slow-tier: dlopen+desktop"]
    fn v259_real_clap_editor_paints_any_os() {
        // Env-ONLY: the slow-tier monolith must NOT dlopen a JUCE plugin
        // (loader contamination deadlocks a later VST2 pin — measured on
        // both the local box and CI). Explicit opt-in = the evidence run.
        let path = match std::env::var_os("SLOOPER_CLAP_REAL_TEST") {
            Some(p) => std::path::PathBuf::from(p),
            None => {
                eprintln!("skip: SLOOPER_CLAP_REAL_TEST unset (opt-in evidence pin)");
                return;
            }
        };
        if !path.is_file() {
            eprintln!("skip: {} is not installed", path.display());
            return;
        }
        let load = crate::vsthost::open(&path, crate::vsthost::VstKind::Clap, 48_000, None)
            .expect("real clap loads");
        let entry = load.entry;
        if !entry.has_editor() {
            eprintln!("skip: {} reports no embeddable gui", path.display());
            return;
        }
        let mut win = entry
            .open_clap_editor(48_000, entry.name())
            .expect("gui-bearing CLAP opens an editor");
        let mut painted = false;
        for _ in 0..240 {
            pump_clap_editors();
            if win.painted() || win.open_failed() {
                painted = win.painted();
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let (w, h) = (win.width(), win.height());
        let failed = win.open_failed();
        win.close();
        for _ in 0..40 {
            pump_clap_editors();
            if win.is_closed() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(painted, "real CLAP editor never painted (open_failed={failed})");
        assert!(w >= 64 && h >= 48, "painted editor had no size: {w}x{h}");
        // Positive evidence line the CI clap-lane step greps: a vacuous
        // 0-ran/filtered-out run NEVER prints it (#249 lesson: the step
        // must be judged by its OUTPUT, never its conclusion column).
        eprintln!("evidence: painted {w}x{h}");
    }

// ---------------------------------------------------------- v221 gate pins
//
// opt-sweep-20261130-host finding #1 (HIGH, card t_6e3b3bfe): the VST3
// editor housekeeping serialized the FULL plugin state every 500 ms once
// the sticky `changed` flag latched. These pins lock the HarvestGate law
// (quiescence + edge-trigger + sticky teardown half) and the wiring in
// BOTH twins. Quick tier: pure logic + source scans, no plugin, no X.
#[cfg(test)]
mod harvest_gate_tests {
    use super::HarvestGate;
    use std::time::{Duration, Instant};

    /// HOUSEKEEPING beat (twins keep their own private const; 500 ms has
    /// been the contract since v16 — the law pins below must stay beat-
    /// aligned if that ever moves).
    const BEAT: Duration = Duration::from_millis(500);

    #[test]
    fn v221_gate_quiescence_law() {
        assert!(HarvestGate::QUIESCE > BEAT, "quiescence must outlast one beat");
        let mut g = HarvestGate::new();
        assert!(!g.is_changed(), "fresh gate must not claim a change");
        assert!(!g.pending_at(Instant::now() + HarvestGate::QUIESCE * 10));
        g.mark_edit();
        let base = g.last_change;
        assert!(g.is_changed(), "mark_edit arms the teardown harvest");
        assert!(!g.pending_at(base), "a fresh change must not save immediately");
        assert!(!g.pending_at(base + HarvestGate::QUIESCE - Duration::from_millis(1)));
        assert!(g.pending_at(base + HarvestGate::QUIESCE), "quiescence opens the gate");
        assert!(g.pending_at(base + HarvestGate::QUIESCE * 3));
        // A new change restarts the window...
        g.mark_edit();
        let base2 = g.last_change;
        assert!(base2 >= base);
        assert!(!g.pending_at(base2 + HarvestGate::QUIESCE - Duration::from_millis(1)));
        // ...and commit() closes the gate until the next change.
        g.commit();
        assert!(!g.pending_at(base2 + HarvestGate::QUIESCE * 10));
        g.mark_edit();
        assert!(g.pending_at(g.last_change + HarvestGate::QUIESCE), "re-arms");
    }

    #[test]
    fn v221_gate_serialization_count_over_beats() {
        // The report-named count pin: at most N serializations for M
        // beats. M = 40 beats (20 s). The pre-v221 law (sticky bool,
        // unconditional save per beat) produced 40 after ONE edit.
        let mut g = HarvestGate::new();
        g.mark_edit();
        let base = g.last_change;
        let mut saves = 0;
        for k in 1..=40u32 {
            if g.pending_at(base + BEAT * k) {
                saves += 1;
                g.commit();
            }
        }
        assert_eq!(saves, 1, "a single edit must serialize exactly once over 20 s, not once per beat");

        // Three edit episodes (t = 0, 5 s, 10 s): exactly 3 saves, and
        // never back-to-back — each lands only after its quiescence.
        let mut g = HarvestGate::new();
        g.mark_edit();
        let base = g.last_change;
        let mut saves = 0;
        let mut last_save = Option::<Duration>::None;
        for k in 1..=40u32 {
            let t = BEAT * k;
            if t == Duration::from_millis(5000) || t == Duration::from_millis(10000) {
                g.mark_edit();
                g.last_change = base + t;
            }
            if g.pending_at(base + t) {
                if let Some(prev) = last_save {
                    assert!(t - prev >= HarvestGate::QUIESCE, "two saves at {prev:?} and {t:?} broke quiescence");
                }
                last_save = Some(t);
                saves += 1;
                g.commit();
            }
        }
        assert_eq!(saves, 3, "one save per edit-quiet-period, no more");
    }

    #[test]
    fn v221_gate_idle_jitter_defers_until_quiet() {
        // A jittering vendor model (idle model-sync diffs) must never
        // storm the pump: while changes keep arriving inside QUIESCE the
        // harvest defers; ONE save lands once quiet; nothing is lost —
        // the sticky teardown half stays armed throughout.
        let mut g = HarvestGate::new();
        g.mark_edit();
        let base = g.last_change;
        let mut saves = 0;
        for k in 1..=40u32 {
            if k <= 30 {
                // jitter: a new change lands (simulated at beat time)
                g.mark_edit();
                g.last_change = base + BEAT * k;
            }
            if g.pending_at(base + BEAT * k) {
                saves += 1;
                g.commit();
            }
        }
        assert_eq!(saves, 1, "30 jitter beats then quiet: exactly one deferred save, not 40");
        assert!(g.is_changed(), "teardown harvest stays armed whatever the periodic gate did");
    }

    // ---- twin wiring scans (source, native-runnable, both OSes) ----

    /// Local copy of the seam helper (strip comments, cut the test tail)
    /// so doc prose and needle literals can never self-satisfy.
    fn code_lines(path: &str) -> String {
        let src = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
        let body = src.split("\n#[cfg(test)]").next().unwrap_or("");
        body.lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn twin_wiring(os: &str) {
        let path = format!("{}/src/vstedit/{}.rs", env!("CARGO_MANIFEST_DIR"), os);
        let code = code_lines(&path);
        // Exact active-line forms (concat-split so the literals never
        // live verbatim in this file; an `if false && ...`-style
        // sabotage drops the `if` needle -> red, v216 presence law).
        for needle in [
            concat!("if self.harvest", ".due() {"),
            concat!("self.harvest", ".commit();"),
            concat!("if !(self.harvest", ".is_changed() || self.shared.painted"),
        ] {
            assert!(code.contains(needle), "{os}: harvest wiring lost `{needle}`");
        }
        // EVERY edit site routes through the gate (6 per twin: verify
        // drain, live drain, model-sync, restartComponent, inject_edit,
        // teardown pickup).
        assert_eq!(
            code.matches(concat!("self.harvest", ".mark_edit();")).count(),
            6,
            "{os}: 6 edit sites must feed the gate"
        );
        assert!(
            !code.contains(concat!("self.changed", " = true;")),
            "{os}: a raw `self.changed = true` site bypasses the harvest gate"
        );
        // Exactly one periodic save block and one commit (no storm path
        // may be re-added alongside).
        assert_eq!(code.matches("plugin.save_state()").count(), 1, "{os}: periodic block only");
        assert_eq!(
            code.matches(concat!("self.harvest", ".commit();")).count(),
            1,
            "{os}: single commit site"
        );
    }

    #[test]
    fn v221_x11_twin_harvest_wiring() {
        twin_wiring("x11");
    }

    #[test]
    fn v221_win32_twin_harvest_wiring() {
        twin_wiring("win32");
    }
}

// ---------------------------------------------------------------- v238 pins
//
// Pull-budget scheduler law + twin wiring. The beat storm it fixes
// (sweep finding #4) never crashed — it silently taxed the shared
// vst2-gui pump every 500 ms — so these pins lock the SCHEDULING
// contract and the wiring, not a symptom.

#[cfg(test)]
mod pull_budget_tests {
    use super::PullBudget;

    /// At or below the budget, EVERY beat pulls the FULL set starting
    /// at 0 — byte-for-byte the old v22/v23 behavior, which is what
    /// keeps the param-freshness pins meaningful on normal plugins.
    #[test]
    fn v238_budget_small_plugin_full_every_beat() {
        for n in [1usize, 7, 40, PullBudget::BUDGET, 63] {
            let mut b = PullBudget::new();
            for beat in 0..5 {
                let mut seen = vec![];
                let c = b.beat(n, |k| seen.push(k));
                assert_eq!(c, n, "ncell {n} beat {beat}: full count");
                seen.sort();
                let want: Vec<usize> = (0..n).collect();
                assert_eq!(seen, want, "ncell {n} beat {beat}: full set, cursor parked");
            }
        }
    }

    /// Above the budget the per-beat cost is HARD-CAPPED and windows
    /// step forward: two beats of a 1000-param plugin are exactly
    /// 0..64 then 64..128 — never the full dump again.
    #[test]
    fn v238_budget_caps_big_plugin_window_per_beat() {
        let mut b = PullBudget::new();
        let mut w1 = vec![];
        assert_eq!(b.beat(1000, |k| w1.push(k)), PullBudget::BUDGET);
        assert_eq!(w1, (0..PullBudget::BUDGET).collect::<Vec<_>>());
        let mut w2 = vec![];
        assert_eq!(b.beat(1000, |k| w2.push(k)), PullBudget::BUDGET);
        assert_eq!(
            w2,
            (PullBudget::BUDGET..2 * PullBudget::BUDGET).collect::<Vec<_>>()
        );
        // Never exceeds the cap, however many beats run.
        for _ in 0..50 {
            let mut c = 0;
            let got = b.beat(1000, |_| c += 1);
            assert!(got <= PullBudget::BUDGET && c == got);
        }
    }

    /// A full sweep of a 1000-param plugin costs
    /// ceil(1000/64) = 16 beats with NO index missed (the tail window
    /// wraps), and nothing is pulled more than twice per sweep.
    #[test]
    fn v238_budget_converges_within_wrapped_sweep() {
        const N: usize = 1000;
        let mut seen = vec![0u32; N];
        let mut b = PullBudget::new();
        let beats = N.div_ceil(PullBudget::BUDGET);
        for _ in 0..beats {
            b.beat(N, |k| seen[k] += 1);
        }
        assert!(
            seen.iter().all(|&c| c >= 1),
            "one sweep must cover every param: gaps at {:?}",
            seen.iter().position(|&c| c == 0)
        );
        assert!(
            *seen.iter().max().unwrap() <= 2,
            "a sweep must not storm the same params twice-plus"
        );
    }

    /// ncell == 0 (param-less plugin): no dispatch at all, and the
    /// cursor survives for a later real beat.
    #[test]
    fn v238_budget_zero_ncell_noop() {
        let mut b = PullBudget::new();
        assert_eq!(b.beat(0, |_| panic!("must not dispatch on ncell 0")), 0);
        let mut seen = vec![];
        b.beat(4, |k| seen.push(k));
        assert_eq!(seen, vec![0, 1, 2, 3]);
    }

    // ---- twin wiring scans (source, native-runnable, both OSes) ----

    /// Local copy of the seam helper (strip comments, cut the test
    /// tail) so doc prose and needle literals never self-satisfy.
    fn code_lines(path: &str) -> String {
        let src = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
        let body = src.split("\n#[cfg(test)]").next().unwrap_or("");
        body.lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn twin_pull_wiring(os: &str) {
        let path = format!("{}/src/vstedit/{}.rs", env!("CARGO_MANIFEST_DIR"), os);
        let code = code_lines(&path);
        // One beat site PER EDITOR FAMILY, and every one is the budgeted
        // one (v259 added the CLAP family: Editor3 + EditorClap = 2).
        assert_eq!(
            code.matches(concat!("self.pull", ".beat(self.ncell,")).count(),
            2,
            "{os}: every housekeeping param pull must run through PullBudget"
        );
        assert_eq!(
            code.matches(concat!("pull: super::", "PullBudget::new(),")).count(),
            2,
            "{os}: every editor family must own a PullBudget cursor"
        );
        // The only naked full pulls are the teardown/persistence syncs
        // (one per editor family — v259 CLAP twin adds the second); a
        // re-added full-range BEAT loop in the housekeeping path is the
        // storm this pin exists to catch.
        assert_eq!(
            code.matches("for k in 0..self.ncell").count(),
            2,
            "{os}: only teardown-persistence full pulls may survive"
        );
    }

    #[test]
    fn v238_x11_twin_pull_budget_wiring() {
        twin_pull_wiring("x11");
        let path = format!("{}/src/vstedit/x11.rs", env!("CARGO_MANIFEST_DIR"));
        let code = code_lines(&path);
        // One final readback per editor family that uses the cell-sync
        // helper (VST3 shadow + v259 CLAP = 2).
        assert_eq!(
            code.matches(concat!("self.", "sync_cells();")).count(),
            2,
            "x11: teardown final readback must survive the budget rework"
        );
    }

    #[test]
    fn v238_win32_twin_pull_budget_wiring() {
        twin_pull_wiring("win32");
    }
}

#[cfg(test)]
mod v456_embed_scroll_tests {
    use super::*;

    #[test]
    fn v456_scroll_extent_none_when_fits() {
        assert_eq!(embed_scroll_extent((900.0, 480.0), (900.0, 480.0)), (0.0, 0.0));
        assert_eq!(embed_scroll_extent((900.0, 480.0), (1200.0, 700.0)), (0.0, 0.0));
        assert_eq!(embed_scroll_extent((900.4, 480.0), (900.0, 480.0)), (0.0, 0.0));
    }

    #[test]
    fn v456_scroll_extent_reaches_every_pixel() {
        let m = embed_scroll_extent((900.0, 480.0), (600.0, 300.0));
        assert_eq!(m, (300.0, 180.0));
        assert_eq!(600.0 + m.0, 900.0);
        assert_eq!(embed_scroll_extent((900.0, 200.0), (600.0, 300.0)), (300.0, 0.0));
        assert_eq!(embed_scroll_extent((f32::NAN, 1.0), (1.0, f32::INFINITY)), (0.0, 0.0));
    }

    #[test]
    fn v456_scroll_offset_px_clamps_and_scales() {
        let max = (300.0, 180.0);
        assert_eq!(embed_scroll_offset_px((-5.0, 500.0), max, 1.0), (0, 180));
        assert_eq!(embed_scroll_offset_px((150.0, 90.0), max, 1.5), (225, 135));
        assert_eq!(embed_scroll_offset_px((f32::NAN, 10.0), max, 0.0), (0, 10));
        assert_eq!(embed_scroll_offset_px((40.0, 40.0), (0.0, 0.0), 1.0), (0, 0));
    }

    #[test]
    fn v456_embed_body_wires_scroll_through_one_helper() {
        let ui = crate::ui::ui_src();
        let prod = &ui[..ui.find("\nmod tests").expect("mod tests anchor")];
        let needle_a = concat!("crate::vstedit::embed_scroll", "_extent(");
        let needle_b = concat!("crate::vstedit::set_container", "_scroll(");
        assert_eq!(prod.matches(needle_a).count(), 2); // offered-slot + live-viewport re-derive
        assert_eq!(prod.matches(needle_b).count(), 2);
    }
}

// v710: VST3 content scale (IPlugViewContentScaleSupport) on Windows.
#[cfg(test)]
mod v710_dpi_scale_tests {
    use super::{dpi_from_wparam, dpi_scale_factor};

    /// Active (non-comment) production lines of the win32 twin, cut at
    /// the first test module so this pin's own needles cannot satisfy it.
    fn win32_code() -> String {
        let path = format!("{}/src/vstedit/win32.rs", env!("CARGO_MANIFEST_DIR"));
        let src = std::fs::read_to_string(&path).expect("read win32.rs");
        // win32.rs's test module is `#[cfg(all(test, windows))]`.
        let body = src.split("\n#[cfg(all(test").next().unwrap_or("");
        body.lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn v710_dpi_maps_to_the_windows_scale_convention() {
        assert_eq!(dpi_scale_factor(96), 1.0);
        assert_eq!(dpi_scale_factor(120), 1.25);
        assert_eq!(dpi_scale_factor(144), 1.5);
        assert_eq!(dpi_scale_factor(192), 2.0);
        assert_eq!(dpi_scale_factor(384), 4.0);
    }

    #[test]
    fn v710_degenerate_dpi_never_yields_an_invalid_factor() {
        // GetDpiForWindow returns 0 on failure -> neutral 1.0.
        assert_eq!(dpi_scale_factor(0), 1.0);
        // Absurd values clamp inside the range vst3-host accepts (> 0, finite).
        assert_eq!(dpi_scale_factor(1), 0.5);
        assert_eq!(dpi_scale_factor(u32::MAX), 8.0);
        for d in [0u32, 1, 95, 96, 97, 4000, u32::MAX] {
            let f = dpi_scale_factor(d);
            assert!(f.is_finite() && f > 0.0, "dpi {d} -> {f}");
        }
    }

    #[test]
    fn v710_wm_dpichanged_wparam_low_word_is_the_new_dpi() {
        // wParam = MAKELONG(dpiX, dpiY); only the X word is read.
        assert_eq!(dpi_from_wparam((144usize << 16) | 144), 144);
        assert_eq!(dpi_from_wparam((96usize << 16) | 192), 192);
        assert_eq!(dpi_from_wparam(0), 0);
    }

    #[test]
    fn v710_win32_vst3_attach_offers_the_scale_before_the_view_attaches() {
        let code = win32_code();
        let mk = code.find("unsafe fn make_editor3(").expect("make_editor3");
        let body = &code[mk..];
        let offer = body
            .find(concat!("offer_content_scale(&mut ", "plugin, win"))
            .expect("make_editor3 must offer the container DPI to the VST3 view");
        let open = body
            .find(concat!("plugin.open_", "editor("))
            .expect("open_editor call");
        assert!(offer < open, "scale is offered BEFORE the view attaches");
        // The offer goes through the pure helper + the host-library setter.
        assert_eq!(code.matches(concat!("super::dpi_scale_", "factor(dpi)")).count(), 1);
        assert_eq!(code.matches(concat!("plugin.set_scale_", "factor(factor)")).count(), 1);
        assert_eq!(code.matches(concat!("GetDpiFor", "Window(win)")).count(), 1);
    }

    #[test]
    fn v710_win32_dpichanged_reoffers_the_scale_on_the_editor_pump() {
        let code = win32_code();
        // The window procedure only RECORDS (never calls into the plugin)...
        let proc_at = code.find("WM_DPICHANGED => {").expect("WM_DPICHANGED arm");
        let arm = &code[proc_at..proc_at + 600];
        assert!(arm.contains(concat!("note_dpi(win, super::dpi_from_", "wparam(wparam.0))")));
        assert!(!arm.contains("offer_content_scale"), "never call the plugin from the wndproc");
        // ...and the VST3 Live pump consumes it exactly once.
        assert_eq!(code.matches(concat!("take_dpi_", "change(self.win)")).count(), 1);
        assert_eq!(code.matches(concat!("offer_content_scale_", "dpi(plugin, dpi, self.dbg")).count(), 1);
    }

    #[test]
    fn v710_vst2_and_x11_paths_are_untouched() {
        let x = std::fs::read_to_string(format!(
            "{}/src/vstedit/x11.rs",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        assert!(!x.contains(concat!("set_scale_", "factor")));
        // Exactly ONE offer site in the win32 twin: the VST3 editor.
        assert_eq!(win32_code().matches(concat!("set_scale_", "factor(")).count(), 1);
    }
}
