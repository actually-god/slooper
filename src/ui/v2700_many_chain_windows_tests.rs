// v2700 (card t_0516203e): FX chain windows of tracks and MASTER stay open side
// by side. The pins open them with the FX chips and read what is painted.

use super::tests::{clear_canvas, frame_keys, headless_app, moved, test_time};
use super::*;
use crate::mcp::testkit::{is_error, structured};
use serde_json::json;

const SCREEN: egui::Vec2 = egui::vec2(1440.0, 853.0);
/// Track 1, track 2 and MASTER, each with an effect of its own.
const ALL: [usize; 3] = [0, 1, FX_MASTER];
const OWN: [&str; 3] = ["chorus", "overdrive", "parametric_eq"];

struct Rig {
    app: App,
    ctx: egui::Context,
}

fn button(at: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
    }
}

impl Rig {
    fn new(tag: &str) -> Self {
        let mut app = headless_app(tag);
        clear_canvas(&mut app);
        app.vst_scanned = true; // no scan of its own
        app.show_mixer = true;
        app.show_master = true;
        for (t, stem) in ALL.into_iter().zip(OWN) {
            app.add_fx_script(t, stem);
        }
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let mut rig = Self { app, ctx };
        rig.frames(4);
        rig
    }

    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            frame_keys(&mut self.app, &self.ctx, vec![]);
        }
    }

    fn click(&mut self, at: egui::Pos2) {
        for ev in [moved(at), button(at, true), button(at, false)] {
            frame_keys(&mut self.app, &self.ctx, vec![ev]);
        }
        self.frames(3);
    }

    fn key(&mut self, key: egui::Key) {
        for pressed in [true, false] {
            frame_keys(&mut self.app, &self.ctx, vec![egui::Event::Key {
                key, physical_key: None, pressed, repeat: false, modifiers: Default::default(),
            }]);
        }
        self.frames(2);
    }

    fn texts(&mut self) -> Vec<(String, egui::Rect)> {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            time: Some(test_time()),
            ..Default::default()
        };
        let mut out = self.ctx.run_ui(raw, |ui| self.app.ui_root(ui));
        out.textures_delta.clear();
        let text = |c: egui::epaint::ClippedShape| match c.shape {
            egui::Shape::Text(s) => {
                let r = s.galley.rect.translate(s.pos.to_vec2());
                c.clip_rect.contains(r.center()).then(|| (s.galley.text().trim().to_string(), r))
            }
            _ => None,
        };
        out.shapes.into_iter().filter_map(text).collect()
    }

    /// The FX chip of track `t` in the mixer, or the one of the MASTER channel.
    fn chip(&mut self, t: usize) -> egui::Pos2 {
        let texts = self.texts();
        let hits: Vec<_> = texts.iter().filter(|(s, _)| s == "FX" || s.starts_with("FX \u{b7}")).collect();
        let master = |s: &str| s != "FX";
        let of: Vec<_> = hits.iter().filter(|(s, _)| master(s) == (t == FX_MASTER)).map(|h| h.1.center()).collect();
        *of.get(if t == FX_MASTER { 0 } else { t }).unwrap_or_else(|| panic!("no FX chip of {t}: {hits:?}"))
    }

    fn open(&mut self, tracks: &[usize]) {
        for &t in tracks {
            let at = self.chip(t);
            let covered = |rig: &Self| rig.ctx.layer_id_at(at).is_some_and(|l| l.order != egui::Order::Background);
            for o in self.shown() {
                if covered(self) {
                    self.place(o, [5.0, 60.0, 480.0, 600.0]); // out of the way
                }
            }
            assert!(!covered(self), "the FX chip of {t} is covered");
            self.click(at);
        }
    }

    /// The tracks with an open chain window.
    fn shown(&self) -> Vec<usize> {
        let mut v: Vec<_> = self.app.dyn_wins.iter().enumerate()
            .filter(|&(n, _)| win_visible(&self.app, 4 + n))
            .filter_map(|(_, w)| if let DynKind::Chain(t) = w.kind { Some(t) } else { None })
            .collect();
        v.sort_unstable();
        v
    }

    fn index(&self, t: usize) -> usize {
        win_slot(&self.app, &format!("chain:{t}")).unwrap_or_else(|| panic!("no window of {t}"))
    }

    fn rect(&self, t: usize) -> egui::Rect {
        let i = self.index(t);
        let [x, y, w, h] = if is_docked(&self.app, i) { self.app.dock_rects[i] } else { win_rect(&self.app, i) };
        egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
    }

    fn place(&mut self, t: usize, r: [f32; 4]) {
        let i = self.index(t);
        *win_rect_mut(&mut self.app, i) = r;
        self.app.request_float_rect(i, r);
        self.frames(3);
    }

    /// Next to each other, without the mixer.
    fn tile(&mut self, tracks: &[usize]) {
        self.app.show_mixer = false;
        self.app.show_master = false;
        let w = 1430.0 / tracks.len() as f32;
        for (n, &t) in tracks.iter().enumerate() {
            self.place(t, [5.0, 60.0, w - 10.0, 760.0]); // the size first: egui fits the old one on screen
            self.place(t, [5.0 + n as f32 * w, 60.0, w - 10.0, 760.0]);
        }
    }

    fn dock(&mut self, t: usize) {
        let i = self.index(t);
        dock_last(&mut self.app, i);
        self.frames(4);
        assert!(is_docked(&self.app, i));
    }

    fn text_in(&mut self, t: usize, text: &str) -> Option<egui::Rect> {
        let window = self.rect(t);
        self.texts().into_iter().rev().find(|(s, r)| s == text && window.contains(r.center())).map(|h| h.1)
    }

    fn click_text(&mut self, t: usize, text: &str) {
        let at = self.text_in(t, text).unwrap_or_else(|| panic!("window of {t}: no {text:?}: {}", self.app.status));
        self.click(at.center());
    }

    fn name(&self, stem: &str) -> String {
        self.app.fx_registry.desc(stem).unwrap_or_else(|| panic!("no effect {stem}")).name.clone()
    }

    fn rows(&self, t: usize) -> &[ChainRow] {
        if t == FX_MASTER { &self.app.master_fx_rows } else { &self.app.fx_rows[t] }
    }

    fn stems(&self) -> [Vec<String>; 3] {
        ALL.map(|t| self.rows(t).iter().map(|r| match r {
            ChainRow::Script { stem, .. } => stem.clone(),
            ChainRow::Vst { name, .. } => name.clone(),
        }).collect())
    }

    fn muted(&self) -> [bool; 3] {
        ALL.map(|t| matches!(self.rows(t)[0], ChainRow::Script { bypass: true, .. }))
    }

    fn front(&self, t: usize, at: egui::Pos2) -> bool {
        self.ctx.layer_id_at(at) == self.app.win_float_layers[self.index(t)]
    }

    fn close_floating(&mut self, t: usize) {
        let style = self.ctx.global_style();
        let frame = egui::Frame::window(&style).total_margin();
        let row = self.ctx.fonts_mut(|f| f.row_height(&egui::TextStyle::Heading.resolve(&style)));
        let r = self.rect(t);
        let x = r.max.x - frame.right - style.spacing.icon_width * 0.5;
        self.click(egui::pos2(x, r.min.y + (row + frame.sum().y) * 0.5));
    }

    /// The chain windows an MCP client sees as open.
    fn listed(&mut self) -> Vec<String> {
        let l = structured(&mut self.app, "windows.list", json!({}));
        let mut v: Vec<String> = l["windows"].as_array().unwrap().iter()
            .filter(|w| w["open"] == true)
            .filter_map(|w| w["id"].as_str().filter(|id| id.starts_with("chain:")).map(str::to_string))
            .collect();
        v.sort();
        v
    }
}

#[test]
fn v2700_mcp_opens_and_closes_each_chain_window() {
    let mut rig = Rig::new("v2700mcp");
    let ids = ["chain:0", "chain:1", "chain:128"];
    for (n, id) in ids.into_iter().enumerate() {
        let ack = structured(&mut rig.app, "windows.open", json!({"id": id}));
        assert_eq!(ack["window"]["open"], true, "{ack}");
        rig.frames(3);
        assert_eq!(rig.listed(), ids[..=n]);
    }
    assert!(rig.app.status.contains("MASTER"), "{}", rig.app.status);
    structured(&mut rig.app, "windows.open", json!({"id": ids[0]}));
    rig.frames(3);
    assert_eq!(rig.listed(), ids, "no copy");
    let ack = structured(&mut rig.app, "windows.close", json!({"id": ids[0]}));
    assert_eq!((&ack["window"]["id"], &ack["window"]["open"]), (&json!(ids[0]), &json!(false)));
    rig.frames(3);
    assert_eq!(rig.listed(), ids[1..]);
    assert_eq!(is_error(&mut rig.app, "windows.close", json!({"id": ids[0]}))["error"], "not_found");
    assert_eq!(is_error(&mut rig.app, "windows.open", json!({"id": "chain:127"}))["error"], "out_of_range");
    assert_eq!(rig.listed(), ids[1..], "a wrong id touches no window");
}

/// Uses nothing that is new in v2700, so it also runs on the code before it.
#[test]
fn v2700_each_window_lists_and_edits_its_own_chain() {
    let mut rig = Rig::new("v2700own");
    rig.ctx.options_mut(|o| o.warn_on_id_clash = true);
    rig.open(&ALL);
    assert_eq!(rig.shown(), ALL);
    rig.tile(&ALL);
    let names = OWN.map(|s| rig.name(s));
    for (n, t) in ALL.into_iter().enumerate() {
        for (k, name) in names.iter().enumerate() {
            assert_eq!(rig.text_in(t, name).is_some(), k == n, "window of {t}: {name}");
        }
    }
    let mute = |rig: &mut Rig, n: usize| {
        let mut want = rig.muted();
        want[n] = !want[n];
        rig.click_text(ALL[n], if want[n] { "on" } else { "mute" });
        assert_eq!(rig.muted(), want, "window of {}: {}", ALL[n], rig.app.status);
    };
    for n in 0..3 {
        mute(&mut rig, n);
    }
    // The picker of one window adds to its own chain.
    rig.click_text(1, "+ effect");
    // The first one: the list scrolls, and other tests leave effects in it.
    let item = format!("{}  (autopan)", rig.name("autopan"));
    let at = rig.texts().into_iter().rev().find(|(s, _)| *s == item).expect("the picker lists it").1;
    rig.click(at.center());
    assert_eq!(rig.stems(), [vec!["chorus"], vec!["overdrive", "autopan"], vec!["parametric_eq"]]);

    // Docked windows share one parent; their widgets must not.
    rig.place(FX_MASTER, [5.0, 60.0, 466.0, 760.0]);
    rig.dock(0);
    rig.dock(1);
    let i = rig.index(0);
    win_rect_mut(&mut rig.app, i)[3] = 390.0; // half of the dock each
    rig.frames(4);
    assert!(rig.rect(0).intersect(rig.rect(1)).height() < 4.0, "{:?} {:?}", rig.rect(0), rig.rect(1));
    mute(&mut rig, 0);
    mute(&mut rig, 1);
    let texts = rig.texts();
    assert!(!texts.iter().any(|t| t.0.contains("use of")), "widget ids clash: {texts:?}");
    assert_eq!(rig.shown(), ALL, "editing closes nothing");
}

#[test]
fn v2700_closing_one_window_leaves_the_others() {
    let mut rig = Rig::new("v2700close");
    rig.open(&ALL);
    rig.tile(&ALL);
    rig.close_floating(1);
    assert_eq!(rig.shown(), [0, FX_MASTER], "the floating window's x");
    rig.dock(FX_MASTER);
    let i = rig.index(FX_MASTER);
    set_visible(&mut rig.app, i, false);
    rig.frames(2);
    assert_eq!(rig.shown(), [0], "the dock header's x");
    // The Windows menu opens and closes the same way.
    set_visible(&mut rig.app, i, true);
    rig.frames(2);
    assert_eq!(rig.shown(), [0, FX_MASTER]);
}

#[test]
fn v2700_a_window_layout_brings_all_of_them_back() {
    let mut rig = Rig::new("v2700layout");
    rig.open(&ALL);
    rig.tile(&ALL);
    // One place for two windows is the user's choice; a layout keeps it.
    for t in [0, 1] {
        rig.place(t, [300.0, 80.0, 620.0, 600.0]);
    }
    rig.dock(FX_MASTER);
    capture_win_layout(&mut rig.app, "mine".into());
    let was = ALL.map(|t| rig.rect(t));
    for t in ALL {
        let i = rig.index(t);
        set_visible(&mut rig.app, i, false);
    }
    rig.frames(2);
    assert!(rig.shown().is_empty());
    for round in ["reopened", "already open"] {
        apply_win_layout(&mut rig.app, "mine");
        rig.frames(4);
        assert_eq!(rig.shown(), ALL, "{round}");
        for (t, was) in ALL.into_iter().zip(was) {
            assert!((rig.rect(t).min - was.min).length() < 2.0, "{round}: {t} {was:?} {:?}", rig.rect(t));
        }
        assert!(is_docked(&rig.app, rig.index(FX_MASTER)), "{round}");
    }
    // A layout without one of them closes that one only, whichever it is.
    for gone in ALL {
        let i = rig.index(gone);
        set_visible(&mut rig.app, i, false);
        capture_win_layout(&mut rig.app, "two".into());
        set_visible(&mut rig.app, i, true);
        rig.frames(2);
        assert_eq!(rig.shown(), ALL);
        apply_win_layout(&mut rig.app, "two");
        rig.frames(2);
        assert!(rig.shown().into_iter().eq(ALL.into_iter().filter(|&t| t != gone)), "{gone}: {:?}", rig.shown());
        set_visible(&mut rig.app, i, true);
        rig.frames(2);
    }
    // A layout that names a track this project does not have.
    rig.app.n_tracks = 1;
    rig.frames(2);
    apply_win_layout(&mut rig.app, "mine");
    assert_eq!(rig.shown(), [0, FX_MASTER]);
}

#[test]
fn v2700_the_fx_chip_raises_an_open_window() {
    let mut rig = Rig::new("v2700raise");
    rig.open(&[0, 1]);
    rig.place(0, [20.0, 80.0, 480.0, 400.0]);
    rig.place(1, [60.0, 120.0, 480.0, 400.0]);
    let shared = egui::pos2(300.0, 300.0);
    assert!(rig.front(1, shared), "the last opened window is in front");
    let was = rig.rect(0);
    rig.open(&[0]);
    assert!(rig.front(0, shared));
    assert_eq!(rig.shown(), [0, 1], "no copy");
    assert!((rig.rect(0).min - was.min).length() < 2.0, "it stays where it is");
    // Folded in the dock: the chip unfolds it.
    rig.dock(1);
    let i = rig.index(1);
    rig.app.dock_collapsed[i] = true;
    rig.frames(2);
    rig.open(&[1]);
    assert!(!rig.app.dock_collapsed[i]);
}

/// The Delete key takes the row under the pointer, in the window on top.
#[test]
fn v2700_delete_takes_the_row_under_the_pointer_only() {
    let mut rig = Rig::new("v2700delete");
    let name = rig.name(OWN[0]);
    rig.open(&[1, 0]);
    rig.tile(&[0, 1]);
    let hover = |rig: &mut Rig, at: egui::Pos2| {
        frame_keys(&mut rig.app, &rig.ctx, vec![moved(at)]);
        rig.frames(2);
    };
    // One exactly on top of the other.
    for t in [1, 0] {
        rig.place(t, [40.0, 80.0, 620.0, 600.0]);
    }
    let row = rig.text_in(0, &name).unwrap().center();
    assert!(rig.front(0, row));
    hover(&mut rig, row);
    assert!(matches!(rig.app.del_hover, Some(DelHover::FxRow(0, 0))));
    rig.key(egui::Key::Delete);
    assert_eq!(rig.stems(), [vec![], vec!["overdrive"], vec!["parametric_eq"]]);
    // Its chain is empty now, and the row in the window below is no target.
    hover(&mut rig, row);
    assert!(rig.app.del_hover.is_none());
    rig.key(egui::Key::Delete);
    assert_eq!(rig.stems(), [vec![], vec!["overdrive"], vec!["parametric_eq"]]);
    assert_eq!(rig.shown(), [0, 1], "an empty chain keeps its window");
}

#[test]
fn v2700_a_note_shows_in_one_window() {
    let mut rig = Rig::new("v2700note");
    rig.open(&[0, 1]);
    rig.tile(&[0, 1]);
    let bad = rig.app.fx_registry.items().iter().filter(|e| e.error.is_some()).count();
    let note = format!("{} valid effect(s), {bad} rejected", rig.app.fx_registry.stems().len());
    rig.click_text(0, "Rescan");
    assert!(rig.text_in(0, &note).is_some(), "{}", rig.app.status);
    assert!(rig.text_in(1, &note).is_none());
    std::fs::remove_file(rig.app.fx_registry.dir().join("template.rs")).unwrap(); // seeded
    rig.click_text(1, "Add template");
    let made = rig.texts().into_iter().filter(|(s, _)| s.starts_with("created ")).collect::<Vec<_>>();
    assert_eq!(made.len(), 1, "{made:?}");
    assert!(rig.rect(1).contains(made[0].1.center()));
    assert!(rig.text_in(0, &note).is_some(), "its own note stays");

    // A plugin added to one chain: its note belongs there. A scan is for all.
    let plugin = crate::vsthost::VstEntry {
        path: "/nonexistent/v2700.vst3".into(),
        kind: crate::vsthost::VstKind::V3,
        name: "Ghost".into(),
        vendor: String::new(),
        instrument: false,
        error: None,
        plugin_id: None,
    };
    rig.app.add_fx_plugin(1, &plugin);
    let ghost = |rig: &mut Rig| {
        let v: Vec<_> = rig.texts().into_iter().filter(|(s, _)| s.starts_with("Ghost: ")).map(|h| h.1).collect();
        [rig.rect(0), rig.rect(1)].map(|w| v.iter().any(|r| w.contains(r.center())))
    };
    assert_eq!(ghost(&mut rig), [false, true], "{}", rig.app.vst_note);
    // The load ends when the test says so: after a folder scan has ended.
    let (load, rx) = std::sync::mpsc::channel();
    match rig.app.fx_rows[1].last_mut() {
        Some(ChainRow::Vst { open_rx, .. }) => *open_rx = Some(rx),
        _ => panic!("no plugin row"),
    }
    let (scan, rx) = std::sync::mpsc::channel();
    rig.app.vst_scan_rx = Some(rx);
    scan.send(vec![]).unwrap();
    rig.app.poll_vst_opens();
    for t in [0, 1] {
        assert!(rig.text_in(t, "0 plugin(s) ready").is_some(), "window of {t}");
    }
    drop(load);
    rig.app.poll_vst_opens();
    assert_eq!(ghost(&mut rig), [false, true], "{}", rig.app.vst_note);
}

#[test]
fn v2700_a_window_closes_only_with_its_track_or_project() {
    let mut rig = Rig::new("v2700gone");
    rig.open(&ALL);
    rig.tile(&ALL);
    // The last effect goes, with the mouse.
    for t in ALL {
        rig.click_text(t, "\u{d7}");
        assert!(rig.rows(t).is_empty(), "{}", rig.app.status);
        assert_eq!(rig.shown(), ALL, "the empty chain of {t} keeps its window");
    }
    // Folded in the dock no body is painted; it closes all the same.
    rig.dock(1);
    let i = rig.index(1);
    rig.app.dock_collapsed[i] = true;
    rig.frames(2);
    rig.app.n_tracks = 1;
    rig.frames(2);
    assert_eq!(rig.shown(), [0, FX_MASTER], "fewer tracks");
    let pr = rig.app.build_project("v2700".into());
    let keep = LoadSel { fx: false, ..LoadSel::all() };
    rig.app.apply_load(Path::new("."), &pr, &keep);
    rig.frames(2);
    assert_eq!(rig.shown(), [0, FX_MASTER], "a load without effects leaves the chains alone");
    rig.app.apply_load(Path::new("."), &pr, &LoadSel::all());
    rig.frames(2);
    assert!(rig.shown().is_empty(), "a loaded project brings its own chains");
}

#[test]
fn v2700_new_windows_do_not_cover_each_other() {
    let mut rig = Rig::new("v2700place");
    let apart = |rig: &Rig, what: &str| {
        let open = rig.shown();
        for (n, &t) in open.iter().enumerate() {
            for &o in &open[..n] {
                let d = rig.rect(t).min - rig.rect(o).min;
                assert!(d.x.abs() > 12.0 || d.y.abs() > 12.0, "{what}: {t} covers {o}: {:?} {:?}", rig.rect(t), rig.rect(o));
            }
        }
    };
    // More than fit side by side.
    for t in (0..7).chain([FX_MASTER]) {
        rig.app.open_chain_window(t);
        rig.frames(4);
    }
    assert_eq!(rig.shown().len(), 8);
    apart(&rig, "new");
    // Reopened, a window returns to where it was.
    let was = rig.rect(1);
    let i = rig.index(1);
    set_visible(&mut rig.app, i, false);
    rig.frames(2);
    set_visible(&mut rig.app, i, true);
    rig.frames(3);
    assert!((rig.rect(1).min - was.min).length() < 2.0, "{was:?} {:?}", rig.rect(1));
    // Its place was taken meanwhile.
    set_visible(&mut rig.app, i, false);
    rig.frames(2);
    rig.place(0, [was.min.x, was.min.y, was.width(), was.height()]);
    set_visible(&mut rig.app, i, true);
    rig.frames(3);
    apart(&rig, "reopened");
}
