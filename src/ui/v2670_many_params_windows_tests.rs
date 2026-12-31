// v2670 (card t_8e81de5d): PARAMETERS windows of hosted plugins stay open side
// by side. The pins use the painted windows: drag their sliders, type in their
// boxes, click their buttons.

use super::tests::{clear_canvas, frame_keys, headless_app, moved, test_time};
use super::*;
use crate::mcp::testkit::{is_error, structured};
use crate::vsthost::{StageEntry, VstKind, VstParamDesc, VstParams};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use GuiTarget::{Chain, Synth};

const SCREEN: egui::Vec2 = egui::vec2(1440.0, 853.0);

/// A plugin without a window of its own: two knobs and two programs.
struct Knobs {
    name: &'static str,
    descs: Vec<VstParamDesc>,
    params: Arc<VstParams>,
    spec: (PathBuf, VstKind),
    program: AtomicUsize,
}

impl Knobs {
    fn new(name: &'static str) -> Arc<Self> {
        let knob = |label: &str| VstParamDesc {
            name: label.into(), default: 0.8, writable: true, plain_max: 1.0, ..Default::default()
        };
        let descs = vec![knob("cutoff"), knob("drive")];
        Arc::new(Self {
            name,
            params: VstParams::new(&descs),
            descs,
            spec: (format!("/{name}").into(), VstKind::V3),
            program: AtomicUsize::new(0),
        })
    }
    fn values(&self) -> [f32; 2] {
        [self.params.get(0), self.params.get(1)]
    }
}

impl StageEntry for Knobs {
    fn name(&self) -> &str { self.name }
    fn path(&self) -> &std::path::Path { &self.spec.0 }
    fn spec(&self) -> &(PathBuf, VstKind) { &self.spec }
    fn kind(&self) -> VstKind { self.spec.1 }
    fn as_any(&self) -> &dyn std::any::Any { self }
    fn descs(&self) -> &[VstParamDesc] { &self.descs }
    fn params(&self) -> &Arc<VstParams> { &self.params }
    fn has_editor(&self) -> bool { false }
    fn programs(&self) -> Vec<String> { vec![format!("{} A", self.name), format!("{} B", self.name)] }
    fn current_program(&self) -> Option<usize> { Some(self.program.load(Ordering::SeqCst)) }
    fn set_param(&self, i: usize, v: f32) { self.params.set(i, v); }
    fn set_param_rt(&self, i: usize, v: f32) { self.params.set(i, v); }
    fn process(&self, _: &[f32], _: &mut [f32]) {}
    fn process_with_midi(&self, _: &[f32], _: &mut [f32], _: &[(usize, [u8; 3])]) {}
    fn all_notes_off(&self) {}
    fn flush(&self) {}
    fn midi_drops(&self) -> u64 { 0 }
}

fn frames(app: &mut App, ctx: &egui::Context, n: usize) {
    for _ in 0..n {
        frame_keys(app, ctx, vec![]);
    }
}

fn button(at: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
    }
}

fn click(app: &mut App, ctx: &egui::Context, at: egui::Pos2) {
    for ev in [moved(at), button(at, true), button(at, false)] {
        frame_keys(app, ctx, vec![ev]);
    }
    frames(app, ctx, 3);
}

fn drag(app: &mut App, ctx: &egui::Context, from: egui::Pos2, to: egui::Pos2) {
    for ev in [moved(from), button(from, true), moved(from.lerp(to, 0.5)), moved(to), button(to, false)] {
        frame_keys(app, ctx, vec![ev]);
    }
    frames(app, ctx, 3);
}

struct Rig {
    app: App,
    ctx: egui::Context,
    plugins: Vec<(GuiTarget, Arc<Knobs>)>,
}

/// Effects "low" and "high" on track 1, a second "low" on track 2, and the
/// instrument "keys" on track 2.
const ALL: [GuiTarget; 4] = [Chain(0, 0), Chain(0, 1), Chain(1, 0), Synth(1)];

impl Rig {
    fn new(tag: &str) -> Self {
        let mut app = headless_app(tag);
        clear_canvas(&mut app);
        app.show_rack = false;
        app.show_mixer = false;
        app.show_master = false;
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        frames(&mut app, &ctx, 3);
        let plugins: Vec<_> = ALL.into_iter().zip(["low", "high", "low", "keys"].map(Knobs::new)).collect();
        for (at, e) in &plugins {
            match *at {
                Chain(t, _) => app.fx_rows[t].push(row(e)),
                Synth(t) => app.track_synth_inst[t] = Some(Arc::new(SynthHandle::Vst(e.clone()))),
            }
        }
        app.rebuild_fx(0);
        app.rebuild_fx(1);
        Self { app, ctx, plugins }
    }

    fn frames(&mut self, n: usize) {
        frames(&mut self.app, &self.ctx, n);
    }

    fn open(&mut self, targets: &[GuiTarget]) {
        for &g in targets {
            self.app.open_params_window(g);
            self.frames(4);
        }
    }

    /// Every plugin with an open window, by the plugin the window shows.
    fn shown(&self) -> Vec<&'static str> {
        let mut v: Vec<_> = self.app.params_targets().into_iter().map(|g| {
            let live = self.app.target_entry(g).unwrap_or_else(|| panic!("{g:?} has no plugin"));
            live.as_any().downcast_ref::<Knobs>().unwrap().name
        }).collect();
        v.sort_unstable();
        v
    }

    fn index(&self, g: GuiTarget) -> usize {
        let id = format!("params:{}", g.key());
        win_slot(&self.app, &id).unwrap_or_else(|| panic!("no window {id}"))
    }

    fn rect(&self, g: GuiTarget) -> egui::Rect {
        let i = self.index(g);
        let [x, y, w, h] = if is_docked(&self.app, i) { self.app.dock_rects[i] } else { win_rect(&self.app, i) };
        egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
    }

    fn place(&mut self, g: GuiTarget, r: [f32; 4]) {
        let i = self.index(g);
        *win_rect_mut(&mut self.app, i) = r;
        self.app.request_float_rect(i, r);
        self.frames(3);
    }

    /// Side by side, three in a row.
    fn tile(&mut self, targets: &[GuiTarget]) {
        for (n, &g) in targets.iter().enumerate() {
            self.place(g, [5.0 + (n % 3) as f32 * 478.0, 60.0 + (n / 3) as f32 * 395.0, 470.0, 385.0]);
        }
    }

    fn dock(&mut self, g: GuiTarget) {
        let i = self.index(g);
        dock_last(&mut self.app, i);
        self.frames(4);
        assert!(is_docked(&self.app, i));
    }

    fn front(&self, g: GuiTarget, at: egui::Pos2) -> bool {
        self.ctx.layer_id_at(at) == self.app.win_float_layers[self.index(g)]
    }

    fn shapes(&mut self) -> Vec<egui::epaint::ClippedShape> {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            time: Some(test_time()),
            ..Default::default()
        };
        let mut out = self.ctx.run_ui(raw, |ui| self.app.ui_root(ui));
        out.textures_delta.clear();
        out.shapes
    }

    /// Where exactly `text` is painted inside the window of `g`.
    fn text_in(&mut self, g: GuiTarget, text: &str) -> Option<egui::Rect> {
        let window = self.rect(g);
        self.shapes().iter().rev().find_map(|c| match &c.shape {
            egui::Shape::Text(s) if s.galley.text().trim() == text => {
                Some(s.galley.rect.translate(s.pos.to_vec2())).filter(|r| window.contains(r.center()))
            }
            _ => None,
        })
    }

    fn click_text(&mut self, g: GuiTarget, text: &str) {
        let at = self.text_in(g, text).unwrap_or_else(|| panic!("{g:?}: no {text:?}: {}", self.app.status));
        click(&mut self.app, &self.ctx, at.center());
    }

    fn type_in(&mut self, g: GuiTarget, hint: &str, text: &str) {
        self.click_text(g, hint);
        frame_keys(&mut self.app, &self.ctx, vec![egui::Event::Text(text.into())]);
        self.frames(2);
    }

    /// The slider in front of the caption `label` in the window of `g`.
    fn rail(&mut self, g: GuiTarget, label: &str) -> egui::Rect {
        let cap = self.text_in(g, label).unwrap_or_else(|| panic!("{g:?}: {label:?} is not painted"));
        let window = self.rect(g);
        let h = self.ctx.style_of(self.ctx.theme()).spacing.slider_rail_height;
        let rails = self.shapes().into_iter().filter_map(|c| match c.shape {
            egui::Shape::Rect(r)
                if (r.rect.height() - h).abs() < 0.1
                    && (r.rect.center().y - cap.center().y).abs() < 4.0
                    && window.contains_rect(r.rect)
                    && r.rect.max.x < cap.min.x =>
            {
                Some(r.rect)
            }
            _ => None,
        });
        let rail = rails.max_by(|a, b| a.width().total_cmp(&b.width()));
        rail.unwrap_or_else(|| panic!("{g:?}: no slider before {label} at {cap:?} in {window:?}"))
    }

    /// Turn `label` down in the window of `g`: plugin `n` follows, no other.
    fn turn_down(&mut self, g: GuiTarget, label: &str, n: usize) {
        let before: Vec<_> = self.plugins.iter().map(|p| p.1.values()).collect();
        let r = self.rail(g, label);
        drag(&mut self.app, &self.ctx, r.center(), r.left_center() + egui::vec2(r.width() * 0.1, 0.0));
        for (k, was) in before.into_iter().enumerate() {
            let now = self.plugins[k].1.values();
            if k == n {
                assert!(now != was, "{g:?}: plugin {k} does not follow {label}");
            } else {
                assert_eq!(now, was, "plugin {k} changed while {g:?} was edited");
            }
        }
    }

    fn close_floating(&mut self, g: GuiTarget) {
        let style = self.ctx.global_style();
        let frame = egui::Frame::window(&style).total_margin();
        let row = self.ctx.fonts_mut(|f| f.row_height(&egui::TextStyle::Heading.resolve(&style)));
        let r = self.rect(g);
        let x = r.max.x - frame.right - style.spacing.icon_width * 0.5;
        click(&mut self.app, &self.ctx, egui::pos2(x, r.min.y + (row + frame.sum().y) * 0.5));
    }

    /// The windows an MCP client sees as open, through the tools alone.
    fn listed(&mut self) -> Vec<String> {
        let l = structured(&mut self.app, "windows.list", json!({}));
        let mut v: Vec<String> = l["windows"].as_array().unwrap().iter()
            .filter(|w| w["open"] == true)
            .filter_map(|w| w["id"].as_str().filter(|id| id.starts_with("params")).map(str::to_string))
            .collect();
        v.sort();
        v
    }
}

fn row(e: &Arc<Knobs>) -> ChainRow {
    ChainRow::Vst {
        bypass: false, sc_srcs: 0, path: e.spec.0.display().to_string(), kind: e.kind(), plugin_id: None,
        name: e.name.into(), params: vec![], entry: Some(e.clone()), state: None, open_rx: None, program: None,
    }
}

/// Uses only the MCP tools, so it also runs on the code before v2670.
#[test]
fn v2670_mcp_opens_and_closes_each_params_window() {
    let mut rig = Rig::new("v2670mcp");
    let ids = ["params:chain:0:0", "params:chain:0:1", "params:synth:1"];
    for id in ids {
        let ack = structured(&mut rig.app, "windows.open", json!({"id": id}));
        assert_eq!(ack["window"]["open"], true, "{ack}");
        rig.frames(3);
    }
    assert_eq!(rig.listed(), ids);
    structured(&mut rig.app, "windows.open", json!({"id": ids[0]}));
    rig.frames(3);
    assert_eq!(rig.listed(), ids, "no copy");
    let ack = structured(&mut rig.app, "windows.close", json!({"id": ids[1]}));
    assert_eq!((&ack["window"]["id"], &ack["window"]["open"]), (&json!(ids[1]), &json!(false)));
    rig.frames(3);
    assert_eq!(rig.listed(), [ids[0], ids[2]]);
    assert_eq!(is_error(&mut rig.app, "windows.close", json!({"id": ids[1]}))["error"], "not_found");

    // The bare id is the one asked for last, here the first effect.
    let ack = structured(&mut rig.app, "windows.close", json!({"id": "params"}));
    assert_eq!(ack["window"]["id"], ids[0]);
    assert_eq!(rig.listed(), [ids[2]]);
    for bad in ["params:chain:0", "params:synth:x", "params:chain:0:7", "params:synth:0", "params:chain:900:0"] {
        is_error(&mut rig.app, "windows.open", json!({"id": bad}));
        is_error(&mut rig.app, "windows.close", json!({"id": bad}));
    }
    assert_eq!(rig.listed(), [ids[2]], "a wrong id touches no window");
}

#[test]
fn v2670_each_window_edits_its_own_plugin() {
    let mut rig = Rig::new("v2670own");
    rig.ctx.options_mut(|o| o.warn_on_id_clash = true);
    rig.open(&ALL);
    rig.tile(&ALL);
    for (n, g) in ALL.into_iter().enumerate() {
        rig.turn_down(g, "cutoff", n);
        rig.turn_down(g, "drive", n);
    }
    // What was dialed is saved, whichever window it was.
    rig.app.vst_persist_next = None;
    rig.app.tick_plugin_persist();
    for (g, e) in &rig.plugins {
        let saved = match *g {
            Synth(t) => &rig.app.track_synth_params[t],
            Chain(t, r) => match &rig.app.fx_rows[t][r] {
                ChainRow::Vst { params, .. } => params,
                _ => unreachable!(),
            },
        };
        assert_eq!(saved.as_slice(), e.values(), "{g:?}");
    }
    // Docked windows share one layer; their widgets must not.
    rig.place(Synth(1), [5.0, 60.0, 470.0, 385.0]);
    rig.place(Chain(1, 0), [5.0, 455.0, 470.0, 385.0]);
    for (n, g) in ALL.into_iter().enumerate().take(2) {
        rig.dock(g);
        rig.plugins[n].1.set_param(0, 0.8);
    }
    let i = rig.index(ALL[0]);
    win_rect_mut(&mut rig.app, i)[3] = 390.0; // half of the dock each
    rig.frames(4);
    for (n, g) in ALL.into_iter().enumerate().take(2) {
        rig.turn_down(g, "cutoff", n);
    }
    let texts = super::tests::painted_texts(&mut rig.app, &rig.ctx);
    assert!(!texts.iter().any(|t| t.contains("use of")), "widget ids clash: {texts:?}");
    assert_eq!(rig.shown(), ["high", "keys", "low", "low"], "editing closes nothing");
}

#[test]
fn v2670_filter_preset_name_and_programs_belong_to_one_window() {
    let mut rig = Rig::new("v2670state");
    let three = [Chain(0, 0), Chain(1, 0), Synth(1)];
    rig.open(&three);
    rig.tile(&three);
    rig.type_in(three[0], "parameter name", "cut");
    rig.type_in(three[2], "parameter name", "dri");
    assert!(rig.text_in(three[0], "drive").is_none() && rig.text_in(three[0], "cutoff").is_some());
    assert!(rig.text_in(three[1], "drive").is_some() && rig.text_in(three[1], "cutoff").is_some());
    assert!(rig.text_in(three[2], "drive").is_some() && rig.text_in(three[2], "cutoff").is_none());
    for (g, program) in [(three[0], "low A"), (three[1], "low A"), (three[2], "keys A")] {
        assert!(rig.text_in(g, program).is_some(), "{g:?} offers its own programs");
    }

    let names = |rig: &Rig| three.map(|g| rig.app.params_wins.iter().find(|w| w.target == g).unwrap().preset_name.clone());
    let lists = |rig: &Rig| three.map(|g| rig.app.params_wins.iter().find(|w| w.target == g).unwrap().presets.clone());
    rig.type_in(three[0], "preset name", "warm");
    rig.type_in(three[2], "preset name", "bell");
    assert_eq!(names(&rig), ["warm", "", "bell"]);
    rig.click_text(three[0], "Save");
    assert!(rig.app.status.contains("saved"), "{}", rig.app.status);
    rig.click_text(three[2], "Save");
    // The other window on the same plugin lists the new preset as well.
    assert_eq!(lists(&rig), [vec!["warm"], vec!["warm"], vec!["bell"]]);

    // Asking for an open window again keeps what was typed.
    rig.app.open_params_window(three[0]);
    rig.frames(3);
    assert!(rig.text_in(three[0], "drive").is_none());
    assert_eq!(names(&rig), ["warm", "", "bell"]);
    // A closed one starts empty.
    rig.app.close_params_window(three[0]);
    rig.open(&three[..1]);
    assert!(rig.text_in(three[0], "drive").is_some());
    assert_eq!(names(&rig), ["", "", "bell"]);
}

#[test]
fn v2670_closing_one_window_leaves_the_others() {
    let mut rig = Rig::new("v2670close");
    rig.open(&ALL);
    rig.tile(&ALL);
    rig.close_floating(Chain(0, 1));
    assert_eq!(rig.shown(), ["keys", "low", "low"], "the floating window's x");
    rig.dock(Synth(1));
    let i = rig.index(Synth(1));
    set_visible(&mut rig.app, i, false);
    rig.frames(2);
    assert_eq!(rig.app.params_targets(), [Chain(0, 0), Chain(1, 0)], "the dock header's x");
}

/// Another effect comes, moves and goes: each window stays on its plugin and
/// where it was. Removing a plugin closes its window alone.
#[test]
fn v2670_windows_follow_their_plugins_through_chain_edits() {
    let mut rig = Rig::new("v2670chain");
    rig.open(&ALL);
    rig.tile(&ALL);
    rig.dock(Chain(0, 1));
    rig.type_in(Chain(0, 0), "parameter name", "cut");
    let (low, high) = (rig.rect(Chain(0, 0)), rig.rect(Chain(0, 1)));
    let at_home = |rig: &Rig, l: GuiTarget, h: GuiTarget, what: &str| {
        assert_eq!(rig.shown(), ["high", "keys", "low", "low"], "{what}");
        for (g, was, plugin) in [(l, low, 0), (h, high, 1)] {
            assert!((rig.rect(g).min - was.min).length() < 2.0, "{what}: {g:?} jumped: {was:?} {:?}", rig.rect(g));
            let live = rig.app.target_entry(g).unwrap();
            let own: Arc<dyn StageEntry> = rig.plugins[plugin].1.clone();
            assert!(rig.app.params_open(g) && Arc::ptr_eq(&live, &own), "{what}: {g:?} shows another plugin");
        }
        assert!(is_docked(&rig.app, rig.index(h)) && !is_docked(&rig.app, rig.index(l)), "{what}");
    };
    rig.app.move_fx_row(0, 0, 1);
    rig.frames(4);
    at_home(&rig, Chain(0, 1), Chain(0, 0), "traded places");
    rig.turn_down(Chain(0, 1), "cutoff", 0);
    assert!(rig.text_in(Chain(0, 1), "drive").is_none(), "the filter went along");
    assert!(rig.text_in(Chain(0, 0), "drive").is_some());
    rig.app.move_fx_row(0, 0, 1);
    rig.app.add_fx_script(0, "chorus");
    rig.app.place_added_row(0, 2, 0);
    rig.frames(4);
    at_home(&rig, Chain(0, 1), Chain(0, 2), "one added in front");
    rig.app.remove_fx_row(0, 0);
    rig.frames(4);
    at_home(&rig, Chain(0, 0), Chain(0, 1), "removed again");

    rig.app.remove_fx_row(0, 0);
    rig.frames(4);
    assert_eq!(rig.app.params_targets(), [Chain(0, 0), Chain(1, 0), Synth(1)]);
    assert_eq!(rig.shown(), ["high", "keys", "low"]);
    assert!((rig.rect(Chain(0, 0)).min - high.min).length() < 2.0);
}

#[test]
fn v2670_a_window_closes_only_with_its_own_plugin() {
    let mut rig = Rig::new("v2670gone");
    rig.open(&ALL);
    // Folded in the dock no body is painted; it closes all the same.
    rig.dock(Synth(1));
    let i = rig.index(Synth(1));
    rig.app.dock_collapsed[i] = true;
    rig.frames(2);
    rig.app.set_track_synth_stem(1, "vst3:/nonexistent/Synth.vst3");
    rig.frames(2);
    let effects = [Chain(0, 0), Chain(0, 1), Chain(1, 0)];
    assert_eq!(rig.app.params_targets(), effects, "swapped for another plugin that is still loading");
    // The same instrument loading again, as after a change of the sample rate.
    let keys = rig.plugins[3].1.clone();
    rig.app.set_track_synth_stem(0, "");
    rig.app.track_synth_inst[0] = Some(Arc::new(SynthHandle::Vst(keys)));
    rig.app.open_params_window(Synth(0));
    let (load, rx) = std::sync::mpsc::channel();
    rig.app.vst_synth_open[0] = Some((String::new(), rx, false));
    rig.frames(3);
    assert!(rig.app.params_open(Synth(0)), "it waits for the plugin");
    rig.app.vst_synth_open[0] = None;
    drop(load);
    rig.frames(2);
    assert!(rig.app.params_open(Synth(0)));
    rig.app.set_track_synth_stem(0, "piano");
    rig.frames(2);
    assert_eq!(rig.app.params_targets(), effects, "swapped for a built-in synth");
    // Fewer tracks.
    rig.app.n_tracks = 1;
    rig.frames(2);
    assert_eq!(rig.app.params_targets(), effects[..2]);
    // A loaded project brings its own plugins, even if they look the same.
    let keys = rig.plugins[3].1.clone();
    rig.app.set_track_synth_stem(0, "");
    rig.app.track_synth_inst[0] = Some(Arc::new(SynthHandle::Vst(keys)));
    rig.open(&[Synth(0)]);
    assert!(rig.app.params_open(Synth(0)));
    let pr = rig.app.build_project("v2670".into());
    rig.app.apply_load(Path::new("."), &pr, &LoadSel::all());
    // Its instrument is still loading: that keeps no window of the old one.
    let (_load, rx) = std::sync::mpsc::channel();
    rig.app.vst_synth_open[0] = Some((String::new(), rx, false));
    rig.frames(2);
    assert!(rig.app.vst_synth_open[0].is_some());
    assert!(rig.app.params_wins.is_empty(), "{:?}", rig.app.params_targets());
}

/// The place saved by an older version, floating or docked, serves every
/// window that has none of its own yet; none hides another.
#[test]
fn v2670_new_windows_do_not_cover_each_other() {
    let free = ([0, 1, 0], [420.0, 140.0, 470.0, 400.0]);
    for saved in [None, Some(free), Some(([1, 1, 0], free.1))] {
        let mut rig = Rig::new("v2670place");
        if let Some((dock, r)) = saved {
            rig.app.dyn_seed = vec![(DynKind::from_key("params").unwrap(), dock, r, true)];
        }
        rig.open(&ALL);
        rig.frames(3);
        let docked = saved.is_some_and(|s| s.0[0] == 1);
        for (n, &g) in ALL.iter().enumerate() {
            assert_eq!(is_docked(&rig.app, rig.index(g)), docked, "{saved:?}: {g:?}");
            for &o in &ALL[..n] {
                let d = rig.rect(g).min - rig.rect(o).min;
                assert!(docked || d.x.abs() > 12.0 || d.y.abs() > 12.0, "{saved:?}: {g:?} covers {o:?}: {:?} {:?}", rig.rect(g), rig.rect(o));
            }
        }
        if docked {
            let active: Vec<_> = ALL.into_iter().filter(|&g| get_tab_act(&rig.app, rig.index(g))).collect();
            assert_eq!(active, [Synth(1)], "tabs of one slot, the last one opened in front");
        }
        // Reopened alone, a window returns to where it was.
        rig.open(&[Chain(0, 1)]);
        let was = rig.rect(Chain(0, 1));
        rig.app.close_params_window(Chain(0, 1));
        rig.frames(2);
        rig.open(&[Chain(0, 1)]);
        assert!((rig.rect(Chain(0, 1)).min - was.min).length() < 2.0, "{saved:?}: {was:?} {:?}", rig.rect(Chain(0, 1)));
    }
}

#[test]
fn v2670_asking_for_an_open_window_raises_it() {
    let mut rig = Rig::new("v2670raise");
    let (a, b) = (Chain(0, 0), Chain(0, 1));
    rig.open(&[a, b]);
    rig.place(a, [500.0, 100.0, 480.0, 400.0]);
    rig.place(b, [540.0, 140.0, 480.0, 400.0]);
    let shared = egui::pos2(700.0, 300.0);
    assert!(rig.front(b, shared), "the last opened window is in front");
    rig.app.vst_row_gui(0, 0); // the click on its row in the chain window
    rig.frames(3);
    assert!(rig.front(a, shared));
    assert_eq!(rig.app.params_wins.len(), 2, "no copy");
    // Two windows of one plugin tell their tracks apart.
    let titles = [a, Chain(1, 0)].map(|g| rig.app.params_title(g, "low"));
    assert_ne!(titles[0], titles[1]);
    assert!(rig.text_in(a, &titles[0]).is_some(), "{titles:?}");
}

/// The theme paints a parameter row in the layer of the window it is in.
#[test]
fn v2670_theme_rows_name_their_window() {
    let mut rig = Rig::new("v2670theme");
    let (a, b) = (Chain(0, 0), Chain(1, 0));
    rig.open(&[a, b]);
    let vm = rig.app.overlay_vm();
    for (track, g) in [(0, a), (1, b)] {
        let rows: Vec<_> = vm.params.iter().filter(|p| p.track == track).collect();
        assert!(!rows.is_empty());
        let layer = rig.app.win_float_layers[rig.index(g)].unwrap();
        assert!(rows.iter().all(|p| p.win == layer.id), "{g:?}");
    }
}
