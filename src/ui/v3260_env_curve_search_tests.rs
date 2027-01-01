//! v3260 (card t_5eb0214d): the envelope curve dropdown of a sample has the
//! shared search box. The pins drive both places that draw it, the clip row and
//! the sample editor, through `ui_root` with the app's own key handling.
use super::tests::{click_pt, frame_keys, moved, test_time, v1105_selected_sample, v1142_click};
use super::*;

type Texts = Vec<(String, egui::Rect)>;

const ALL: [&str; 7] = ["search", "linear", "sine", "cosine", "exp in", "exp out", "log"];

struct Rig {
    app: App,
    ctx: egui::Context,
    key: String,
    /// Visible texts of the last frame, those of them in an open list from top
    /// to bottom, and its filled boxes.
    texts: Texts,
    list: Texts,
    boxes: Vec<egui::Rect>,
}

impl Rig {
    /// A selected audio clip with the curve dropdown in its row.
    fn new(tag: &str) -> Self {
        let (mut app, ctx, _, key) = v1105_selected_sample(tag);
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        app.sample_header_tools.insert("envelope_curve".into());
        let mut rig = Self { app, ctx, key, texts: vec![], list: vec![], boxes: vec![] };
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
            let key = egui::Key::from_name(&c).expect("a letter key");
            let (physical_key, repeat, modifiers) = (None, false, Default::default());
            frame_keys(&mut self.app, &self.ctx, vec![
                egui::Event::Key { key, physical_key, pressed: true, repeat, modifiers },
                egui::Event::Text(c),
                egui::Event::Key { key, physical_key, pressed: false, repeat, modifiers },
            ]);
        }
        self.settle();
    }

    fn listed(&self) -> Vec<&str> {
        self.list.iter().map(|(t, _)| t.as_str()).collect()
    }

    /// Text of the closed dropdown. The editor paints after the clip row.
    fn shown(&self) -> (String, egui::Rect) {
        self.texts.iter().rev().find(|(t, _)| t.starts_with("curve: ")).expect("dropdown text").clone()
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
        assert_eq!(self.listed(), ALL, "a click opens an empty search above every curve");
        assert!(self.ctx.text_edit_focused(), "the search box has the keyboard");
    }

    fn pick(&mut self, row: usize) {
        let at = self.list[row].1.center();
        click_pt(&mut self.app, &self.ctx, at);
        self.settle();
        assert!(self.list.is_empty(), "a pick closes the list: {:?}", self.listed());
    }

    /// Everything a pick changes, and what Escape outside a list lets go of.
    fn state(&self) -> (Option<SampleEdit>, usize, String, usize, Option<String>) {
        let edit = self.app.sample_edits.get(&self.key).cloned();
        let selected = self.app.sel_clips.len();
        (edit, self.app.hist.undo_len(), self.app.status.clone(), selected, self.app.sample_edit_win.clone())
    }

    fn curve(&self) -> Option<u8> {
        self.app.sample_edits.get(&self.key).and_then(|e| e.env_curve)
    }

    /// The whole life of the dropdown, from an automatic curve to "exp out".
    fn check(&mut self) {
        let closed = self.closed_box();
        let start = self.state();
        assert_eq!((self.curve(), self.shown().0.as_str()), (None, "curve: linear (auto)"));

        // Typing narrows, Enter and the app's own keys do nothing, Escape cancels.
        self.open();
        self.type_text("EXP");
        assert_eq!(self.listed(), ["EXP", "exp in", "exp out"]);
        self.key(egui::Key::Enter);
        assert_eq!(self.listed(), ["EXP", "exp in", "exp out"], "Enter picks nothing");
        self.type_text("X");
        assert_eq!(self.listed(), ["EXPX", "no matches"]);
        assert_eq!(self.state(), start, "typing changes nothing");
        self.key(egui::Key::Escape);
        assert!(self.list.is_empty(), "Escape closes the list: {:?}", self.listed());
        assert!(!self.ctx.text_edit_focused(), "and gives the keyboard back");
        assert_eq!(self.state(), start, "Escape closes only the list");
        assert_eq!(self.closed_box(), closed, "the closed dropdown keeps its place and size");

        // The next opening starts clean. The second match is the fifth curve.
        self.open();
        self.type_text("EXP");
        self.pick(2);
        assert_eq!((self.curve(), self.shown().0.as_str()), (Some(4), "curve: exp out"));
        assert!(self.app.status.ends_with("env curve \u{b7} exp out"), "{}", self.app.status);
    }
}

#[test]
fn v3260_envelope_curve_search_picks_the_original_curve_in_the_clip_row() {
    Rig::new("v3260-row").check();
}

#[test]
fn v3260_envelope_curve_search_picks_the_original_curve_in_the_editor() {
    let mut rig = Rig::new("v3260-editor");
    v1142_click(&mut rig.app, &rig.ctx, "Edit sample");
    rig.settle();
    assert_eq!(rig.app.sample_edit_win.as_deref(), Some(rig.key.as_str()));
    rig.check();
}

/// Closed, it is the plain egui dropdown it was before, in both places.
#[test]
fn v3260_closed_envelope_curve_keeps_its_dimensions() {
    let mut rig = Rig::new("v3260-size");
    for editor in [false, true] {
        if editor {
            v1142_click(&mut rig.app, &rig.ctx, "Edit sample");
            rig.settle();
        }
        let closed = rig.closed_box();
        let mut plain = egui::Vec2::ZERO;
        let mut out = egui::Context::default().run_ui(Default::default(), |ui| {
            ui.ctx().set_global_style(rig.ctx.global_style());
            ui.set_style(rig.ctx.global_style());
            let combo = egui::ComboBox::from_id_salt("plain").selected_text("curve: linear (auto)");
            plain = combo.show_ui(ui, |_| ()).response.rect.size();
        });
        out.textures_delta.clear();
        assert!((closed.size() - plain).abs().max_elem() < 0.1, "editor {editor}: {closed} / {plain}");
    }
}

/// A sample can hold a curve this list does not offer.
#[test]
fn v3260_searching_keeps_a_curve_that_is_not_listed() {
    let mut rig = Rig::new("v3260-kept");
    for (id, shown) in [(6, "curve: root"), (crate::xfcurve::XF_CUSTOM_ID, "curve: custom")] {
        rig.app.sample_edits.insert(rig.key.clone(), SampleEdit { env_curve: Some(id), ..Default::default() });
        rig.settle();
        let start = rig.state();
        assert_eq!(rig.shown().0, shown);
        rig.open();
        rig.type_text("LOG");
        assert_eq!(rig.listed(), ["LOG", "log"]);
        rig.key(egui::Key::Escape);
        assert!(rig.list.is_empty());
        assert_eq!((rig.state(), rig.shown().0.as_str()), (start, shown));
    }
    rig.open();
    rig.type_text("LOG");
    rig.pick(1);
    assert_eq!(rig.curve(), Some(5), "a pick still replaces it");
}
