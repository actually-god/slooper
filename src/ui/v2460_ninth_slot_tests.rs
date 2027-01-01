// v2460 (card t_768cd1d3): every slot of an effect chain plays and opens, the
// ninth like the eighth. A script past the eighth slot used to get no
// instance: its row ignored the click and the audio skipped it.

use super::tests::{frame_keys, headless_app, kit_probe, moved, test_time};
use super::*;
use crate::arrange::{Arrangement, Clip};
use crate::vsthost::{StageEntry, VstKind, VstParamDesc, VstParams};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

/// A hosted plugin with one parameter, its output gain.
struct GainHost {
    descs: Vec<VstParamDesc>,
    params: Arc<VstParams>,
    spec: (PathBuf, VstKind),
}

impl StageEntry for GainHost {
    fn name(&self) -> &str {
        "gain host"
    }
    fn path(&self) -> &Path {
        &self.spec.0
    }
    fn spec(&self) -> &(PathBuf, VstKind) {
        &self.spec
    }
    fn kind(&self) -> VstKind {
        self.spec.1
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn descs(&self) -> &[VstParamDesc] {
        &self.descs
    }
    fn params(&self) -> &Arc<VstParams> {
        &self.params
    }
    fn has_editor(&self) -> bool {
        false
    }
    fn set_param(&self, i: usize, v: f32) {
        self.params.set(i, v);
    }
    fn set_param_rt(&self, i: usize, v: f32) {
        self.params.set(i, v);
    }
    fn process(&self, i: &[f32], o: &mut [f32]) {
        let g = self.params.get(0);
        for (o, i) in o.iter_mut().zip(i) {
            *o = i * g;
        }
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

pub(super) fn hosted(slot: usize) -> ChainRow {
    let desc = VstParamDesc {
        id: 1,
        name: "Host gain".into(),
        default: 1.0,
        writable: true,
        program_change: false,
        unit: 0,
        unit_text: String::new(),
        plain_min: 0.0,
        plain_max: 1.0,
        steps: 0,
        enum_labels: Vec::new(),
    };
    let descs = vec![desc];
    let entry = GainHost { params: VstParams::new(&descs), descs, spec: ("/v2460".into(), VstKind::V2) };
    ChainRow::Vst {
        bypass: false,
        sc_srcs: 0,
        path: "/v2460".into(),
        kind: VstKind::V2,
        plugin_id: None,
        name: format!("host {}", slot + 1),
        params: vec![1.0],
        entry: Some(Arc::new(entry)),
        state: None,
        open_rx: None,
        program: None,
    }
}

/// The song: 20 s, played in a loop.
const LOOP: u64 = 48_000 * 20;

/// The app with its audio engine playing a sine on track 0. Chains the UI
/// publishes go through the real manager loop.
pub(super) struct Rig {
    pub(super) app: App,
    pub(super) ctx: egui::Context,
    cmds: Receiver<Cmd>,
}

impl Rig {
    pub(super) fn new(tag: &str) -> Self {
        let mut app = headless_app(tag);
        app.sample_rate = 48_000;
        app.vst_scanned = true;
        app.show_rack = false;
        let (tx, cmds) = std::sync::mpsc::channel();
        app.backend.cmd_tx = tx;
        let sine: Vec<f32> = (0..LOOP).map(|i| (i as f32 * 0.05).sin() * 0.3).collect();
        let mut arr = Arrangement::new();
        arr.insert(0, 0, Clip::new(0, 0));
        let e = &app.backend.engine;
        e.set_sample_rate(48_000);
        e.set_project(Arc::new(vec![Arc::from(sine)]), Arc::new(arr), LOOP);
        let ctx = egui::Context::default();
        frame_keys(&mut app, &ctx, vec![]);
        Self { app, ctx, cmds }
    }

    /// Hand queued chains to the engine. Returns how many there were.
    pub(super) fn publish(&mut self) -> usize {
        let chains: Vec<Cmd> = self
            .cmds
            .try_iter()
            .filter(|c| matches!(c, Cmd::SetTrackEffects { .. } | Cmd::SetMasterEffects { .. }))
            .collect();
        let n = chains.len();
        for c in chains {
            crate::audio::drain_project_cmd(&self.app.backend.engine, c);
        }
        n
    }

    pub(super) fn frames(&mut self, n: usize) {
        for _ in 0..n {
            frame_keys(&mut self.app, &self.ctx, vec![]);
        }
    }

    fn button(&mut self, pos: egui::Pos2, pressed: bool) {
        let ev = egui::Event::PointerButton {
            pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
        };
        frame_keys(&mut self.app, &self.ctx, vec![moved(pos), ev]);
    }

    /// A chain window too small for slot 8.
    fn open_chain(&mut self, t: usize) {
        self.app.open_chain_window(t);
        self.frames(1);
        let at = self.app.dyn_wins.iter().position(|d| d.kind == DynKind::Chain(t)).unwrap();
        let r = [40.0, 420.0, 520.0, 160.0];
        self.app.dyn_wins[at].rect = r;
        self.app.request_float_rect(4 + at, r);
        self.frames(4);
    }

    fn chain_rect(&self) -> egui::Rect {
        let win = self.app.dyn_wins.iter().find(|d| matches!(d.kind, DynKind::Chain(_))).unwrap();
        let [x, y, w, h] = win.rect;
        egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
    }

    /// Center of the row called `name`, if the chain window shows all of it.
    fn row(&mut self, name: &str) -> Option<egui::Pos2> {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
            time: Some(test_time()),
            ..Default::default()
        };
        let window = self.chain_rect().expand(2.0);
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| app.ui_root(ui));
        out.textures_delta.clear();
        out.shapes.iter().rev().find_map(|cs| match &cs.shape {
            egui::Shape::Text(t) if t.galley.text() == name => {
                let r = t.galley.rect.translate(t.pos.to_vec2());
                (window.contains_rect(cs.clip_rect) && cs.clip_rect.contains_rect(r)).then(|| r.center())
            }
            _ => None,
        })
    }

    /// Scroll the chain window to `name` with the wheel, then click it.
    fn click_row(&mut self, name: &str) {
        let middle = self.chain_rect().center();
        for dir in [-1.0, 1.0] {
            for _ in 0..120 {
                if self.row(name).is_some() {
                    self.frames(20); // the wheel's smoothed rest
                    if let Some(p) = self.row(name) {
                        self.button(p, true);
                        self.button(p, false);
                        self.frames(4);
                        return;
                    }
                }
                let wheel = egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, 12.0 * dir),
                    phase: egui::TouchPhase::Move,
                    modifiers: Default::default(),
                };
                frame_keys(&mut self.app, &self.ctx, vec![moved(middle), wheel]);
            }
        }
        panic!("the chain window never showed the row {name:?}");
    }

    /// Drag the open editor's slider `label` to its left end.
    pub(super) fn slide_to_zero(&mut self, label: &str) {
        let row = *kit_probe(label).last().unwrap_or_else(|| panic!("no slider {label:?}"));
        // The row is track, number, label: grab the track.
        let at = row.left_center() + egui::vec2(55.0, 0.0);
        let end = row.left_center() - egui::vec2(30.0, 0.0);
        self.button(at, true);
        frame_keys(&mut self.app, &self.ctx, vec![moved(end)]);
        self.button(end, false);
        self.frames(2);
    }

    /// The output parameter of every slot; `None` for a slot without one.
    fn outs(&self, t: usize) -> Vec<Option<f32>> {
        let app = &self.app;
        let rows = if t == FX_MASTER { &app.master_fx_rows } else { &app.fx_rows[t] };
        rows.iter()
            .enumerate()
            .map(|(k, r)| match r {
                ChainRow::Vst { entry, .. } => entry.as_ref().map(|e| e.params().get(0)),
                ChainRow::Script { .. } => {
                    let inst = app.fx_live[t].get(k)?.as_ref()?;
                    Some(inst.param(out_param(inst)?))
                }
            })
            .collect()
    }
}

fn out_param(inst: &fx::Instance) -> Option<usize> {
    inst.editor_desc().params.iter().position(|p| p.label == "out")
}

/// Add the script and return its display name.
pub(super) fn script(app: &mut App, t: usize, stem: &str) -> String {
    app.add_fx_script(t, stem);
    app.fx_registry.desc(stem).unwrap().name.clone()
}

/// Slots 8 and 9 as (name, slot): click the row, turn the output down in the
/// window that opens, and hear that slot go quiet while playback runs on.
fn slots_play_and_open(rig: &mut Rig, t: usize, slots: [(String, usize); 2]) {
    rig.publish();
    let engine = rig.app.backend.engine.clone();
    engine.set_transport(true);
    let mut block = crate::audio::test_output_pump(&engine, 512);
    // The level of the last of 60 blocks.
    let mut play = move || (0..60).map(|_| block()).last().unwrap();
    let loud = play();
    assert!(loud > 0.01, "the chain passes the sine: {loud}");
    rig.open_chain(t);
    for (name, slot) in slots {
        let at = format!("{} slot {}", if t == FX_MASTER { "master" } else { "track" }, slot + 1);
        rig.app.fx_editors.clear();
        rig.app.params_wins.clear();
        rig.click_row(&name);
        let hosted = t != FX_MASTER && matches!(rig.app.fx_rows[t][slot], ChainRow::Vst { .. });
        let label = if hosted {
            assert_eq!(rig.app.params_targets(), [GuiTarget::Chain(t, slot)], "{at}: {}", rig.app.status);
            "Host gain"
        } else {
            let ed = rig.app.fx_editors.last().unwrap_or_else(|| panic!("{at}: the click opened no editor"));
            assert_eq!((ed.loop_i, ed.slot, &ed.name), (t, slot, &name), "{at}");
            assert!(Arc::ptr_eq(&ed.inst, rig.app.fx_live[t][slot].as_ref().unwrap()), "{at}");
            "out"
        };
        let before = rig.outs(t);
        assert!(before[slot].is_some_and(|v| v > 0.5), "{at}: {before:?}");
        let (gen, pos, level) = (engine.fx_gen(), engine.pos(), play());
        assert!(level > loud * 0.5, "{at}: opening it left the sound alone: {level} {loud}");
        rig.slide_to_zero(label);
        let mut want = before.clone();
        want[slot] = Some(0.0);
        assert_eq!(rig.outs(t), want, "{at}: only this slot changed");
        assert_eq!((rig.publish(), engine.fx_gen()), (0, gen), "{at}: the chain was not rebuilt");
        let quiet = play();
        assert!(quiet < 1e-3, "{at}: the audio thread runs it: {quiet}");
        assert_eq!(engine.pos(), pos + 2 * 60 * 512, "{at}: playback ran on");
        // Back up for the next slot.
        let was = before[slot].unwrap();
        if hosted {
            let ChainRow::Vst { entry: Some(e), .. } = &rig.app.fx_rows[t][slot] else { unreachable!() };
            e.set_param(0, was);
        } else {
            let inst = rig.app.fx_live[t][slot].clone().unwrap();
            inst.set_param(out_param(&inst).unwrap(), was);
        }
        play();
    }
}

#[test]
fn v2460_native_chain_slot_nine_plays_and_opens() {
    for t in [0, FX_MASTER] {
        let mut rig = Rig::new(&format!("v2460native{t}"));
        for _ in 0..7 {
            script(&mut rig.app, t, "limiter");
        }
        let eighth = script(&mut rig.app, t, "overdrive");
        let ninth = script(&mut rig.app, t, "enhancer");
        slots_play_and_open(&mut rig, t, [(eighth, 7), (ninth, 8)]);
    }
}

#[test]
fn v2460_hosted_chain_slot_nine_plays_and_opens() {
    let mut rig = Rig::new("v2460hosted");
    rig.app.fx_rows[0] = (0..9).map(hosted).collect();
    rig.app.rebuild_fx(0);
    slots_play_and_open(&mut rig, 0, [("host 8".into(), 7), ("host 9".into(), 8)]);
}

#[test]
fn v2460_script_after_eight_plugins_plays_and_opens() {
    let mut rig = Rig::new("v2460mixed");
    rig.app.fx_rows[0] = (0..8).map(hosted).collect();
    let ninth = script(&mut rig.app, 0, "enhancer");
    slots_play_and_open(&mut rig, 0, [("host 8".into(), 7), (ninth, 8)]);
}

#[test]
fn v2460_plugin_after_eight_scripts_plays_and_opens() {
    let mut rig = Rig::new("v2460mixed2");
    for _ in 0..7 {
        script(&mut rig.app, 0, "limiter");
    }
    let eighth = script(&mut rig.app, 0, "enhancer");
    rig.app.fx_rows[0].push(hosted(8));
    rig.app.rebuild_fx(0);
    slots_play_and_open(&mut rig, 0, [(eighth, 7), ("host 9".into(), 8)]);
}

/// A script missing from the folder keeps its row until the next rescan. The
/// rows below it must still open their own effect.
#[test]
fn v2460_missing_script_does_not_shift_the_editors_below_it() {
    for t in [0, FX_MASTER] {
        let mut app = headless_app(&format!("v2460gone{t}"));
        script(&mut app, t, "chorus");
        script(&mut app, t, "enhancer");
        let rows = if t == FX_MASTER { &mut app.master_fx_rows } else { &mut app.fx_rows[t] };
        let ChainRow::Script { stem, .. } = &mut rows[0] else { unreachable!() };
        *stem = "v2460-not-installed".into();
        if t == FX_MASTER {
            app.rebuild_master_fx();
        } else {
            app.rebuild_fx(t);
        }
        app.open_fx_editor(t, 0);
        assert!(app.fx_editors.is_empty(), "a missing script has no editor");
        app.open_fx_editor(t, 1);
        let ed = app.fx_editors.last().expect("the row below opens");
        assert_eq!((ed.slot, ed.stem.as_str()), (1, "enhancer"));
        assert_eq!(ed.inst.editor_desc().name, ed.name);
    }
}

/// Nine real plugins: click rows 8 and 9, turn a knob in the window that opens,
/// with the chain playing. Same display rules as `v2270_hosted_real_`.
#[cfg(unix)]
fn real_plugin_slots(tag: &str, file: &str, kind: VstKind) {
    use super::v2270_real_editor_pins::{idle, mouse_display, Hand};
    if !mouse_display(tag) {
        return;
    }
    let path = format!("{}/{file}", super::tests::real_home());
    if !Path::new(&path).exists() {
        eprintln!("skip {tag}: {path} is not installed");
        return;
    }
    let mut rig = Rig::new(&format!("v2460real{tag}"));
    let mut entries = Vec::new();
    for k in 0..9 {
        let entry = crate::vsthost::open(Path::new(&path), kind, 48_000, None).expect("opens").entry;
        assert!(entry.has_editor(), "{tag}: has a window of its own");
        rig.app.fx_rows[0].push(ChainRow::Vst {
            bypass: false,
            sc_srcs: 0,
            path: path.clone(),
            kind,
            plugin_id: None,
            name: format!("real {}", k + 1),
            params: entry.params().values(),
            entry: Some(entry.clone()),
            state: None,
            open_rx: None,
            program: None,
        });
        entries.push(entry);
    }
    rig.app.rebuild_fx(0);
    rig.publish();
    let engine = rig.app.backend.engine.clone();
    engine.set_transport(true);
    let mut block = crate::audio::test_output_pump(&engine, 512);
    let mut loudest = 0.0f32;
    let mut step = |app: &mut App, ctx: &egui::Context, ms: u64| {
        for _ in 0..ms.div_ceil(10) {
            let (at, level) = (engine.pos(), block());
            assert_eq!(engine.pos(), (at + 512) % LOOP, "{tag}: playback runs on");
            assert!(level.is_finite(), "{tag}: {level}");
            loudest = loudest.max(level);
            idle(app, ctx, 10);
            // What the app does between frames.
            app.reap_vst_editors();
            app.tick_plugin_persist();
            app.poll_editor_probes();
        }
    };
    step(&mut rig.app, &rig.ctx, 1000);
    rig.open_chain(0);
    let hand = Hand::new();
    let all = |entries: &[Arc<dyn StageEntry>]| entries.iter().map(|e| e.params().values()).collect::<Vec<_>>();
    for slot in [7, 8] {
        rig.click_row(&format!("real {}", slot + 1));
        for _ in 0..100 {
            step(&mut rig.app, &rig.ctx, 50);
            if rig.app.fx_vst_editors.get(&(0, slot)).is_some_and(|w| w.painted() || w.open_failed()) {
                break;
            }
        }
        let open: Vec<_> = rig.app.fx_vst_editors.keys().copied().collect();
        assert_eq!(open, [(0, slot)], "{tag}: {}", rig.app.status);
        assert!(rig.app.fx_vst_editors[&(0, slot)].painted(), "{tag}: {}", rig.app.status);
        step(&mut rig.app, &rig.ctx, 1500);
        let before = all(&entries);
        let gen = engine.fx_gen();
        let (w, h) = rig.app.fx_vst_editors[&(0, slot)].editor_size();
        let spots = (30..h - 10).step_by(24).flat_map(|y| (16..w - 10).step_by(24).map(move |x| (x, y)));
        for (x, y) in spots {
            hand.to(x, y);
            step(&mut rig.app, &rig.ctx, 20);
            hand.button(true);
            step(&mut rig.app, &rig.ctx, 30);
            for d in [6, 14, 24, 36] {
                hand.to(x + d / 2, (y - d).max(1));
                step(&mut rig.app, &rig.ctx, 20);
            }
            hand.button(false);
            step(&mut rig.app, &rig.ctx, 120);
            if entries[slot].params().values() != before[slot] {
                break;
            }
        }
        hand.to(1590, 1190);
        step(&mut rig.app, &rig.ctx, 500);
        let after = all(&entries);
        let changed: Vec<usize> = (0..9).filter(|&k| after[k] != before[k]).collect();
        assert_eq!(changed, [slot], "{tag}: the knob belongs to the clicked slot");
        assert_eq!((rig.publish(), engine.fx_gen()), (0, gen), "{tag}: the chain was not rebuilt");
        let k = (0..after[slot].len()).find(|&k| after[slot][k] != before[slot][k]).unwrap();
        eprintln!("{tag} slot {}: {} {} -> {}", slot + 1, entries[slot].descs()[k].name, before[slot][k], after[slot][k]);
        assert!(crate::vstedit::request_wm_delete(rig.app.fx_vst_editors[&(0, slot)].xid()));
        for _ in 0..60 {
            step(&mut rig.app, &rig.ctx, 50);
            if rig.app.fx_vst_editors.is_empty() {
                break;
            }
        }
        assert!(rig.app.fx_vst_editors.is_empty(), "{tag}: the window closed");
    }
    assert!(loudest > 1e-3, "{tag}: the chain made sound: {loudest}");
    std::mem::forget(entries);
}

#[cfg(unix)]
#[test]
#[ignore = "slow-tier: drives the mouse in real VST2 windows (needs its own X display)"]
fn v2460_real_vst2_slot_nine_opens() {
    real_plugin_slots("vst2", ".vst/DragonflyRoomReverb-vst.so", VstKind::V2);
}

#[cfg(unix)]
#[test]
#[ignore = "slow-tier: drives the mouse in real VST3 windows (needs its own X display)"]
fn v2460_real_vst3_slot_nine_opens() {
    real_plugin_slots("vst3", ".vst3/DragonflyRoomReverb.vst3", VstKind::V3);
}

#[cfg(unix)]
#[test]
#[ignore = "slow-tier: drives the mouse in real CLAP windows (needs its own X display)"]
fn v2460_real_clap_slot_nine_opens() {
    real_plugin_slots("clap", ".clap/CHOWTapeModel.clap", VstKind::Clap);
}
