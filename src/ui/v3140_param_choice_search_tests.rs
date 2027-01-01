//! v3140 (card t_5e08fb35): the dropdown of a parameter's named choices has the
//! shared search box. Pins drive the three windows that draw it through
//! `ui_root`, with the app's own key handling.
use super::tests::{headless_app, moved, test_time, v74_host_entry};
use super::*;
use crate::vsthost::StageEntry;

const WAVES: [&str; 4] = ["sine", "triangle", "saw", "square"];
const SHAPES: [&str; 5] = ["sine", "tri", "square", "saw", "hold"];
const MODES: [&str; 3] = ["V74lo", "V74mid", "V74hi"];

pub(super) struct Rig {
    pub(super) app: App,
    pub(super) ctx: egui::Context,
    /// Texts of the last frame, without empty and clipped-away ones.
    pub(super) texts: Vec<(String, egui::Rect)>,
    /// Those of them in an open list, from top to bottom.
    pub(super) list: Vec<(String, egui::Rect)>,
    /// Filled boxes of the last frame.
    pub(super) boxes: Vec<egui::Rect>,
}

impl Rig {
    pub(super) fn new(tag: &str) -> Self {
        let mut app = headless_app(tag);
        app.show_rack = false;
        app.show_mixer = false;
        app.show_master = false;
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let mut rig = Self { app, ctx, texts: vec![], list: vec![], boxes: vec![] };
        rig.step(vec![]);
        rig
    }

    pub(super) fn step(&mut self, events: Vec<egui::Event>) {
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
        let boxes = out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) => Some(r.rect),
            _ => None,
        });
        self.boxes = boxes.collect();
    }

    pub(super) fn settle(&mut self) {
        for _ in 0..5 {
            self.step(vec![]);
        }
    }

    pub(super) fn click(&mut self, pos: egui::Pos2, button: egui::PointerButton) {
        self.step(vec![moved(pos)]);
        for pressed in [true, false] {
            self.step(vec![egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() }]);
        }
        self.settle();
    }

    pub(super) fn key(&mut self, key: egui::Key, text: Option<&str>) {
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

    pub(super) fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            let c = c.to_string();
            self.key(egui::Key::from_name(&c).expect("a letter key"), Some(&c));
        }
    }

    pub(super) fn listed(&self) -> Vec<&str> {
        self.list.iter().map(|(t, _)| t.as_str()).collect()
    }

    pub(super) fn caption(&self, label: &str) -> egui::Rect {
        let hit = self.texts.iter().rev().find(|(t, _)| t == label);
        hit.unwrap_or_else(|| panic!("{label:?} is not visible in {:?}", self.texts)).1
    }

    /// What the closed dropdown left of its caption shows.
    fn shown(&self, label: &str) -> &str {
        let cap = self.caption(label);
        let left = self.texts.iter().rev().filter(|(_, r)| {
            (r.center().y - cap.center().y).abs() < 6.0 && r.right() < cap.left()
        });
        &left.max_by(|a, b| a.1.right().total_cmp(&b.1.right())).expect("dropdown text").0
    }

    /// The whole life of one dropdown. `typed` matches only the choice `want`.
    fn check(
        &mut self,
        label: &str,
        names: &[&str],
        (typed, want): (&str, usize),
        target: &str,
        value: impl Fn(&App) -> f32,
        want_value: f32,
    ) {
        let cap = self.caption(label);
        let button = egui::pos2(cap.left() - 20.0, cap.center().y);
        let (old, old_name, status) = (value(&self.app), self.shown(label).to_string(), self.app.status.clone());
        assert_ne!(old_name, names[want], "{label}: the pick must be a change");
        let all: Vec<&str> = std::iter::once("search").chain(names.iter().copied()).collect();

        self.click(button, egui::PointerButton::Primary);
        assert_eq!(self.listed(), all, "{label}: a click opens the search box above every choice");
        assert!(self.ctx.text_edit_focused(), "{label}: the search box has the keyboard");

        // Typing narrows, Enter and the app's own keys do nothing, Escape cancels.
        self.type_text(typed);
        assert_eq!(self.listed(), [typed, names[want]], "{label}");
        self.key(egui::Key::Enter, None);
        assert_eq!(self.listed(), [typed, names[want]], "{label}: Enter picks nothing");
        self.key(egui::Key::Escape, None);
        assert!(self.list.is_empty(), "{label}: Escape closes the list: {:?}", self.listed());
        assert!(!self.ctx.text_edit_focused(), "{label}: and gives the keyboard back");
        assert_eq!((value(&self.app), self.shown(label)), (old, old_name.as_str()), "{label}: nothing was picked");
        assert_eq!(self.app.status, status, "{label}");
        assert_eq!(self.caption(label), cap, "{label}: the closed dropdown keeps its size");

        // The next opening starts clean. The one match is the original choice.
        self.click(button, egui::PointerButton::Primary);
        assert_eq!(self.listed(), all, "{label}: no search left from the last time");
        self.type_text(typed);
        let at = self.list.last().expect("a match").1.center();
        self.click(at, egui::PointerButton::Primary);
        assert!(self.list.is_empty(), "{label}: a pick closes the list");
        assert_eq!((value(&self.app), self.shown(label)), (want_value, names[want]), "{label}");
        assert!(self.app.status.contains(label) && self.app.status.contains(names[want]), "{}", self.app.status);
        assert_eq!(self.caption(label), cap, "{label}: the closed dropdown keeps its size");

        // Right-click still opens the automation menu, on control and caption.
        for at in [button, cap.center()] {
            self.app.value_menu = None;
            self.settle();
            self.click(at, egui::PointerButton::Secondary);
            let menu = self.app.value_menu.take().unwrap_or_else(|| panic!("{label}: no automation menu"));
            assert_eq!((menu.0, menu.1.as_str()), (0, target), "{label}");
        }
        self.settle();
    }
}

#[test]
fn v3140_effect_choice_search_picks_the_original_choice() {
    if !fx::rustc_available() {
        return;
    }
    let mut rig = Rig::new("v3140-fx");
    rig.app.add_fx_script(0, "autopan");
    rig.app.open_fx_editor(0, 0);
    rig.settle();
    let value = |app: &App| match &app.fx_rows[0][0] {
        ChainRow::Script { params, .. } => params[5],
        _ => panic!("script row"),
    };
    rig.check("vol shape", &SHAPES, ("HO", 4), "fx:0:5", value, 4.0);
}

#[test]
fn v3140_plugin_choice_search_picks_the_original_choice() {
    let mut rig = Rig::new("v3140-host");
    let entry = v74_host_entry();
    rig.app.fx_rows[0].push(ChainRow::Vst {
        bypass: false,
        sc_srcs: 0,
        path: "/v3140".into(),
        kind: crate::vsthost::VstKind::V2,
        plugin_id: None,
        name: "v3140".into(),
        params: vec![],
        entry: Some(entry.clone()),
        state: None,
        open_rx: None,
        program: None,
    });
    rig.app.open_params_window(GuiTarget::Chain(0, 0));
    rig.settle();
    rig.check("V74mode", &MODES, ("HI", 2), "fx:0:1", |_| entry.params().get(1), 1.0);
}

#[test]
fn v3140_synth_choice_search_picks_the_original_choice() {
    if !fx::rustc_available() {
        return;
    }
    let mut rig = Rig::new("v3140-synth");
    rig.app.set_track_synth_stem(0, "tri_osc");
    rig.app.open_synth_window(0);
    rig.settle();
    let value = |app: &App| match app.track_synth_inst[0].as_deref() {
        Some(SynthHandle::Script(i)) => i.values()[1],
        _ => panic!("script synth expected: {}", app.status),
    };
    rig.check("waveform", &WAVES, ("SQ", 3), "synth:1", value, 3.0);
}

/// Closed, it is the plain egui dropdown it was before, long names included.
#[test]
fn v3140_closed_choice_dropdown_keeps_its_size() {
    let ctx = egui::Context::default();
    let long = "a choice whose name is much too long for the dropdown";
    let names = [String::from("sine"), long.into()];
    for width in [60.0, 160.0] {
        for mut idx in 0..names.len() {
            let mut sizes = vec![];
            let mut out = ctx.run_ui(Default::default(), |ui| {
                sizes.clear();
                let r = crate::fxgui::captioned_picker(ui, egui::Id::new("new"), width, "".into(), &names, &mut idx);
                sizes.push(r.rect.size());
                let slot = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(width, 40.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(slot), |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                    let plain = egui::ComboBox::from_id_salt("plain").width(width);
                    sizes.push(plain.show_index(ui, &mut idx, names.len(), |i| names[i].clone()).rect.size());
                });
            });
            out.textures_delta.clear();
            assert_eq!(sizes[0], sizes[1], "width {width}, choice {idx}");
        }
    }
}
