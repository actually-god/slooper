//! v3230 (card t_ff26766e): the target dropdown of the automation manager has
//! the shared search box, and the filter box above it is gone. The pins drive
//! the manager through `ui_root`, with the app's own key handling.
use super::tests::{click_pt, frame_keys, headless_app, moved, test_time, v74_host_entry, V74Host};
use super::*;
use crate::automation::{TARGET_TRACK_PAN, TARGET_TRACK_VOL};
use crate::vsthost::{VstParamDesc, VstParams};

type Texts = Vec<(String, egui::Rect)>;

struct Rig {
    app: App,
    ctx: egui::Context,
    /// Visible texts of the last frame, those of them in an open list from top
    /// to bottom, and its filled boxes.
    texts: Texts,
    list: Texts,
    boxes: Vec<egui::Rect>,
}

impl Rig {
    /// The manager on a new volume curve, over a track with these plugins.
    fn new(tag: &str, plugins: &[(&str, Arc<V74Host>)]) -> Self {
        let mut app = headless_app(tag);
        app.show_rack = false;
        app.show_mixer = false;
        app.show_master = false;
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        for (name, entry) in plugins {
            app.fx_rows[0].push(ChainRow::Vst {
                bypass: false,
                sc_srcs: 0,
                path: format!("/{name}"),
                kind: crate::vsthost::VstKind::V2,
                plugin_id: None,
                name: name.to_string(),
                params: vec![],
                entry: Some(entry.clone()),
                state: None,
                open_rx: None,
                program: None,
            });
        }
        app.open_auto_editor(None);
        let mut rig = Self { app, ctx, texts: vec![], list: vec![], boxes: vec![] };
        rig.settle();
        rig
    }

    fn settle(&mut self) {
        for _ in 0..5 {
            self.scan();
        }
    }

    fn scan(&mut self) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
            time: Some(test_time()),
            ..Default::default()
        };
        fn text(s: &egui::epaint::ClippedShape) -> Option<(String, egui::Rect)> {
            let egui::Shape::Text(t) = &s.shape else { return None };
            let r = t.galley.rect.translate(t.pos.to_vec2());
            let shown = !t.galley.text().is_empty() && s.clip_rect.contains(r.center());
            shown.then(|| (t.galley.text().to_string(), r))
        }
        let Self { app, list, .. } = self;
        let mut out = self.ctx.run_ui(raw, |ui| {
            app.ui_root(ui);
            let layers: Vec<_> = ui.memory(|m| m.layer_ids().collect());
            *list = ui.ctx().graphics(|g| {
                let open = layers.iter().filter(|l| l.order == egui::Order::Foreground);
                open.filter_map(|l| g.get(*l)).flat_map(|p| p.all_entries()).filter_map(text).collect()
            });
        });
        out.textures_delta.clear();
        self.texts = out.shapes.iter().filter_map(text).collect();
        let boxes = out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) => Some(r.rect),
            _ => None,
        });
        self.boxes = boxes.collect();
    }

    fn key(&mut self, key: egui::Key) {
        for pressed in [true, false] {
            let modifiers = Default::default();
            let ev = egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
            frame_keys(&mut self.app, &self.ctx, vec![ev]);
        }
        self.settle();
    }

    fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            let c = c.to_string();
            let mut events = vec![egui::Event::Text(c.clone())];
            if let Some(key) = egui::Key::from_name(&c) {
                let (physical_key, repeat, modifiers) = (None, false, Default::default());
                events.insert(0, egui::Event::Key { key, physical_key, pressed: true, repeat, modifiers });
                events.push(egui::Event::Key { key, physical_key, pressed: false, repeat, modifiers });
            }
            frame_keys(&mut self.app, &self.ctx, events);
        }
        self.settle();
    }

    fn listed(&self) -> Vec<&str> {
        self.list.iter().map(|(t, _)| t.as_str()).collect()
    }

    /// Text of the closed dropdown, right of the "target" caption.
    fn shown(&self) -> (String, egui::Rect) {
        let cap = self.texts.iter().rev().find(|(t, _)| t == "target").expect("caption").1;
        let row = self.texts.iter().filter(|(_, r)| {
            (r.center().y - cap.center().y).abs() < 6.0 && r.left() > cap.right()
        });
        row.min_by(|a, b| a.1.left().total_cmp(&b.1.left())).expect("dropdown text").clone()
    }

    /// The closed dropdown's box, with the pointer away from it.
    fn closed_box(&mut self) -> egui::Rect {
        frame_keys(&mut self.app, &self.ctx, vec![moved(egui::pos2(1400.0, 840.0))]);
        self.settle();
        let text = self.shown().1;
        let around = self.boxes.iter().filter(|b| b.contains_rect(text));
        *around.min_by(|a, b| a.area().total_cmp(&b.area())).expect("button")
    }

    fn open(&mut self) {
        let at = self.shown().1.center();
        click_pt(&mut self.app, &self.ctx, at);
        self.settle();
    }

    fn pick(&mut self, row: usize) {
        let at = self.list[row].1.center();
        click_pt(&mut self.app, &self.ctx, at);
        self.settle();
        assert!(self.list.is_empty(), "a pick closes the list");
    }

    /// Target, node values, unsaved changes, undo steps and the status line.
    fn curve(&self) -> (String, Vec<f32>, bool, usize, String) {
        let ed = self.app.auto_edit.as_ref().expect("the manager stays open");
        let values = ed.nodes.iter().map(|n| n.v).collect();
        (ed.target.clone(), values, ed.changed, self.app.hist.undo_len(), self.app.status.clone())
    }
}

#[test]
fn v3230_auto_target_search_picks_the_original_target() {
    // Two plugins whose parameters have the same names.
    let mut rig = Rig::new("v3230", &[("Echo", v74_host_entry()), ("Wah", v74_host_entry())]);
    let all = [
        "search",
        "track volume (linear)",
        "track gain (linear)",
        "track pan (0=L, 0.5=C, 1=R)",
        "track mute (≥0.5 = muted)",
        "Echo · V74hz",
        "Echo · V74mode",
        "Wah · V74hz",
        "Wah · V74mode",
        "master volume (linear)",
        "tempo (BPM)",
    ];
    let start = rig.curve();
    assert_eq!((start.0.as_str(), &start.1), (TARGET_TRACK_VOL, &vec![1.0, 1.0]));
    assert_eq!(rig.shown().0, all[1]);
    let boxes: Vec<_> = rig.texts.iter().filter(|(t, _)| t.contains("filter automation")).collect();
    assert!(boxes.is_empty(), "the list has one search, inside it: {boxes:?}");
    let closed = rig.closed_box();
    let mut plain = egui::Vec2::ZERO;
    let mut out = egui::Context::default().run_ui(Default::default(), |ui| {
        ui.ctx().set_global_style(rig.ctx.global_style());
        let combo = egui::ComboBox::from_id_salt("plain").width(240.0).selected_text(all[1]);
        plain = combo.show_ui(ui, |_| ()).response.rect.size();
    });
    out.textures_delta.clear();
    assert!((closed.size() - plain).abs().max_elem() < 0.1, "a plain dropdown's size: {closed} / {plain}");

    rig.open();
    // The tempo is a scroll away, as before.
    assert_eq!(rig.listed(), all[..10], "a click opens the search box above the targets");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");

    // Typing narrows, Enter and the app's own keys do nothing, Escape cancels.
    rig.type_text("HZ");
    assert_eq!(rig.listed(), ["HZ", "Echo · V74hz", "Wah · V74hz"]);
    rig.key(egui::Key::Enter);
    assert_eq!(rig.listed(), ["HZ", "Echo · V74hz", "Wah · V74hz"], "Enter picks nothing");
    rig.type_text("X");
    assert_eq!(rig.listed(), ["HZX", "no matches"]);
    assert_eq!(rig.curve(), start, "typing changes nothing");
    rig.key(egui::Key::Escape);
    assert!(rig.list.is_empty(), "Escape closes the list: {:?}", rig.listed());
    assert!(!rig.ctx.text_edit_focused(), "and gives the keyboard back");
    assert_eq!((rig.curve(), rig.shown().0.as_str()), (start, all[1]), "nothing was picked");
    assert_eq!(rig.closed_box(), closed, "the closed dropdown keeps its place and size");

    // The next opening starts clean. The second match is the second plugin.
    rig.open();
    assert_eq!(rig.listed(), all[..10], "no search left from the last time");
    rig.type_text("HZ");
    rig.pick(2);
    let (target, values, changed, _, status) = rig.curve();
    assert_eq!((target.as_str(), values, changed), ("fx:1:0", vec![0.5, 0.5], true), "the curve is rescaled");
    assert!(status.contains("Wah · V74hz") && status.contains("fx:1:0"), "{status}");
    assert_eq!(rig.shown().0, "Wah · V74hz");
    assert_eq!(rig.closed_box(), closed, "the closed dropdown keeps its place and size");

    // And back to a track value.
    rig.open();
    rig.type_text("TEMPO");
    assert_eq!(rig.listed(), ["TEMPO", all[10]]);
    for _ in 0..5 {
        rig.key(egui::Key::Backspace);
    }
    rig.type_text("PAN");
    assert_eq!(rig.listed(), ["PAN", all[3]]);
    rig.pick(1);
    let (target, values, ..) = rig.curve();
    assert_eq!((target.as_str(), values), (TARGET_TRACK_PAN, vec![0.0, 0.0]));
}

/// The list draws 400 rows at most; the search looks through all of them.
#[test]
fn v3230_search_reaches_a_target_past_the_row_limit() {
    let descs: Vec<VstParamDesc> = (0..500)
        .map(|i| VstParamDesc { id: i as u32, name: format!("knob {i}"), writable: true, ..Default::default() })
        .collect();
    let params = VstParams::new(&descs);
    let mut rig = Rig::new("v3230-big", &[("Big", Arc::new(V74Host { descs, params }))]);
    rig.open();
    rig.type_text("KNOB 499");
    assert_eq!(rig.listed(), ["KNOB 499", "Big · knob 499"]);
    rig.pick(1);
    assert_eq!(rig.curve().0, "fx:0:499");
}
