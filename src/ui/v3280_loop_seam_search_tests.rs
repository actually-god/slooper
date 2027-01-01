//! v3280 (card t_6d0dc893): the loop seam curve dropdown has the shared search
//! box. Pins drive both places that draw it, the sample editor and the clip
//! row, with the app's own key handling.
use super::tests::{moved, test_time, v1105_selected_sample};
use super::*;

const CURVES: [&str; 6] = ["linear", "sine", "cosine", "exp in", "exp out", "custom"];

type Texts = Vec<(String, egui::Rect)>;

struct Rig {
    app: App,
    ctx: egui::Context,
    key: String,
    /// Visible texts of the last frame, those of them in the open list from
    /// top to bottom, and its painted rectangles.
    texts: Texts,
    list: Texts,
    rects: Vec<egui::Rect>,
}

impl Rig {
    fn new(tag: &str) -> Self {
        let (app, ctx, _, key) = v1105_selected_sample(tag);
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        Self { app, ctx, key, texts: vec![], list: vec![], rects: vec![] }
    }

    fn step(&mut self, events: Vec<egui::Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
            time: Some(test_time()),
            events,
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
            app.handle_shortcuts(ui.ctx());
            app.ui_root(ui);
            let layers: Vec<_> = ui.memory(|m| m.layer_ids().collect());
            *list = ui.ctx().graphics(|g| {
                let open = layers.iter().filter(|l| l.order == egui::Order::Foreground);
                open.filter_map(|l| g.get(*l)).flat_map(|p| p.all_entries()).filter_map(text).collect()
            });
        });
        out.textures_delta.clear();
        self.texts = out.shapes.iter().filter_map(text).collect();
        let rects = out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) => Some(r.rect),
            _ => None,
        });
        self.rects = rects.collect();
    }

    fn settle(&mut self) {
        for _ in 0..5 {
            self.step(vec![]);
        }
    }

    fn click(&mut self, pos: egui::Pos2) {
        self.step(vec![moved(pos)]);
        for pressed in [true, false] {
            let button = egui::PointerButton::Primary;
            self.step(vec![egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() }]);
        }
        self.settle();
    }

    fn key(&mut self, key: egui::Key, text: Option<&str>) {
        for pressed in [true, false] {
            let (physical_key, repeat, modifiers) = (None, false, Default::default());
            let mut events = vec![egui::Event::Key { key, physical_key, pressed, repeat, modifiers }];
            events.extend(text.filter(|_| pressed).map(|t| egui::Event::Text(t.into())));
            self.step(events);
        }
        self.settle();
    }

    fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            let c = c.to_string();
            self.key(egui::Key::from_name(&c).expect("a letter key"), Some(&c));
        }
    }

    fn listed(&self) -> Vec<&str> {
        self.list.iter().map(|(t, _)| t.as_str()).collect()
    }

    /// The closed dropdown, right of its caption: text and frame.
    fn closed(&self) -> (&str, egui::Rect) {
        let cap = self.texts.iter().rev().find(|(t, _)| t == "seam curve \u{b7}").expect("caption").1;
        let row = self.texts.iter().filter(|(_, r)| {
            (r.center().y - cap.center().y).abs() < 6.0 && r.left() > cap.right()
        });
        let (shown, at) = row.min_by(|a, b| a.1.left().total_cmp(&b.1.left())).expect("dropdown text");
        let frames = self.rects.iter().filter(|r| r.contains_rect(*at) && r.width() > at.width() + 8.0);
        (shown, *frames.min_by(|a, b| a.area().total_cmp(&b.area())).expect("dropdown frame"))
    }

    fn curve(&self) -> Option<u8> {
        self.app.sample_edits.get(&self.key).map(|e| e.loop_xf_curve)
    }

    /// The whole life of the dropdown.
    fn check(&mut self) {
        self.settle();
        let (shown, frame) = self.closed();
        assert_eq!(shown, "sine");
        // Closed, it is as big as the plain egui dropdown.
        let plain = egui::Context::default();
        plain.set_global_style(self.ctx.global_style());
        let mut size = egui::Vec2::ZERO;
        let mut out = plain.run_ui(Default::default(), |ui| {
            let combo = egui::ComboBox::from_id_salt("plain").selected_text("sine");
            size = combo.show_ui(ui, |_| {}).response.rect.size();
        });
        out.textures_delta.clear();
        assert!((frame.size() - size).length() < 2.5, "closed size {} vs {size}", frame.size());

        let (status, selected) = (self.app.status.clone(), self.app.sel_clips.clone());
        let all: Vec<&str> = std::iter::once("search").chain(CURVES).collect();
        self.click(frame.center());
        assert_eq!(self.listed(), all, "a click opens the search box above every curve");
        assert!(self.ctx.text_edit_focused(), "the search box has the keyboard");

        // Typing narrows and picks nothing. Neither do Enter and a click in the box.
        self.type_text("EXP");
        assert_eq!(self.listed(), ["EXP", "exp in", "exp out"]);
        self.key(egui::Key::Enter, None);
        let search = self.list[0].1.center();
        self.click(search);
        assert_eq!(self.listed(), ["EXP", "exp in", "exp out"]);
        assert_eq!((self.curve(), &self.app.status), (None, &status));

        // Escape cancels.
        self.key(egui::Key::Escape, None);
        assert!(self.list.is_empty(), "Escape closes the list: {:?}", self.listed());
        assert!(!self.ctx.text_edit_focused(), "and gives the keyboard back");
        assert_eq!((self.curve(), &self.app.status), (None, &status), "nothing was picked");
        assert_eq!(self.app.sel_clips, selected, "the clip stays selected");
        assert_eq!(self.closed(), ("sine", frame), "the closed dropdown keeps its size");

        // The next opening starts clean; a pick is the original curve.
        for (typed, row, name, id) in [("EXP", 2, "exp out", 4), ("CUS", 1, "custom", 255), ("SINE", 2, "cosine", 2)] {
            self.click(frame.center());
            assert_eq!(self.listed(), all, "no search left from the last time");
            self.type_text(typed);
            assert_eq!(self.list[row].0, name);
            let at = self.list[row].1.center();
            self.click(at);
            assert!(self.list.is_empty(), "a pick closes the list");
            assert_eq!(self.curve(), Some(id), "{name}");
            assert!(self.app.status.contains(&format!("seam curve \u{b7} {name}")), "{}", self.app.status);
            assert_eq!(self.closed(), (name, frame), "the size is kept");
        }
    }
}

#[test]
fn v3280_sample_editor_seam_curve_search_picks_the_original_curve() {
    let mut rig = Rig::new("v3280-editor");
    rig.app.sample_edit_win = Some(rig.key.clone());
    rig.check();
}

#[test]
fn v3280_clip_row_seam_curve_search_picks_the_original_curve() {
    let mut rig = Rig::new("v3280-row");
    rig.app.sample_header_tools.insert("loop-seam-curve".into());
    rig.check();
}
