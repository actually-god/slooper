//! v3270 (card t_8b683373): the pitch-bend curve dropdown has the shared search
//! box. Pins drive both places that draw it, the sample editor and the clip
//! row's "Pitch bend" popup, with the app's own key handling.
use super::tests::{moved, test_time, v1105_selected_sample};
use super::*;

const CURVES: [&str; 6] = ["linear", "sine", "exp", "log", "sq", "sqrt"];

struct Rig {
    app: App,
    ctx: egui::Context,
    key: String,
    /// Visible texts of the last frame.
    texts: Vec<(String, egui::Rect)>,
    /// Painted rectangles of the last frame.
    rects: Vec<egui::Rect>,
    /// Texts of the open curve list, from top to bottom.
    list: Vec<(String, egui::Rect)>,
}

impl Rig {
    fn new(tag: &str) -> Self {
        let (mut app, ctx, _, key) = v1105_selected_sample(tag);
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        app.sample_header_tools.insert("pitch_bend".into());
        Self { app, ctx, key, texts: vec![], rects: vec![], list: vec![] }
    }

    fn step(&mut self, events: Vec<egui::Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
            time: Some(test_time()),
            events,
            ..Default::default()
        };
        type Texts = Vec<(String, egui::Rect)>;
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
                let mut texts = open.filter_map(|l| g.get(*l)).map(|p| p.all_entries().filter_map(text).collect::<Texts>());
                // The clip row's popup is such a layer too; it has the captions.
                texts.rfind(|l| !l.is_empty() && l.iter().all(|(t, _)| t != "start")).unwrap_or_default()
            });
        });
        out.textures_delta.clear();
        self.texts = out.shapes.iter().filter_map(text).collect();
        let rect = |s: &egui::epaint::ClippedShape| match &s.shape {
            egui::Shape::Rect(r) => Some(r.rect),
            _ => None,
        };
        self.rects = out.shapes.iter().filter_map(rect).collect();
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
            let mut events = vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Default::default(),
            }];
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

    /// The closed dropdown, between its caption and the preview: text and frame.
    fn closed(&self) -> Option<(&str, egui::Rect)> {
        let off = |a: &egui::Rect, b: &egui::Rect| (a.center().y - b.center().y).abs();
        let preview = self.texts.iter().rev().find(|(t, _)| t.starts_with("Pitch offset (ct)"))?.1;
        let names = self.texts.iter().filter(|(t, r)| t == "curve" && r.right() < preview.left());
        let name = names.map(|(_, r)| r).min_by(|a, b| off(a, &preview).total_cmp(&off(b, &preview)))?;
        let (shown, at) = self.texts.iter().rev().find(|(_, r)| {
            r.left() > name.right() && r.right() < preview.left() && off(r, name) < 6.0
        })?;
        let frames = self.rects.iter().filter(|r| r.contains_rect(*at) && r.width() > at.width() + 8.0);
        Some((shown, *frames.min_by(|a, b| a.area().total_cmp(&b.area()))?))
    }

    fn shape(&self) -> Option<SeCurve> {
        self.app.sample_edits.get(&self.key).map(|e| e.bend_shape)
    }

    /// The whole life of the dropdown. `reopen` brings back what it is drawn in.
    fn check(&mut self, reopen: impl Fn(&mut Self)) {
        reopen(self);
        let (shown, frame) = self.closed().expect("the curve dropdown is on screen");
        assert_eq!(shown, "linear");
        // Closed, it is as big as the plain egui dropdown.
        let plain = egui::Context::default();
        plain.set_global_style(self.ctx.global_style());
        let mut size = egui::Vec2::ZERO;
        let mut out = plain.run_ui(Default::default(), |ui| {
            let combo = egui::ComboBox::from_id_salt("plain").selected_text("linear");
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
        self.type_text("SQ");
        assert_eq!(self.listed(), ["SQ", "sq", "sqrt"]);
        self.key(egui::Key::Enter, None);
        let search = self.list[0].1.center();
        self.click(search);
        assert_eq!(self.listed(), ["SQ", "sq", "sqrt"]);
        assert_eq!((self.shape(), self.app.status.as_str()), (None, status.as_str()));

        // Escape cancels.
        self.key(egui::Key::Escape, None);
        assert!(self.list.is_empty(), "Escape closes the list: {:?}", self.listed());
        assert!(!self.ctx.text_edit_focused(), "and gives the keyboard back");
        assert_eq!((self.shape(), self.app.status.as_str()), (None, status.as_str()), "nothing was picked");
        assert_eq!(self.app.sel_clips, selected, "the clip stays selected");
        reopen(self);
        assert_eq!(self.closed(), Some(("linear", frame)), "the closed dropdown keeps its size");

        // The next opening starts clean; a pick is the original curve.
        self.click(frame.center());
        assert_eq!(self.listed(), all, "no search left from the last time");
        self.type_text("SQ");
        let sqrt = self.list[2].1.center();
        self.click(sqrt);
        assert!(self.list.is_empty(), "a pick closes the list");
        assert_eq!(self.shape(), Some(SeCurve::Sqrt));
        assert!(self.app.status.contains("bend shape \u{b7} sqrt"), "{}", self.app.status);
        assert_eq!(self.closed(), Some(("sqrt", frame)), "its surface stays open and the size is kept");
    }
}

#[test]
fn v3270_sample_editor_bend_curve_search_picks_the_original_curve() {
    let mut rig = Rig::new("v3270-editor");
    rig.app.sample_edit_win = Some(rig.key.clone());
    rig.settle();
    rig.check(|_| {});
}

/// Here the list opens inside another popup, which must not take its clicks.
#[test]
fn v3270_clip_row_bend_curve_search_picks_the_original_curve() {
    let mut rig = Rig::new("v3270-row");
    rig.settle();
    rig.check(|rig| {
        if rig.closed().is_none() {
            let button = rig.texts.iter().find(|(t, _)| t == "Pitch bend");
            let at = button.expect("the clip row's Pitch bend button").1.center();
            rig.click(at);
        }
    });
}
