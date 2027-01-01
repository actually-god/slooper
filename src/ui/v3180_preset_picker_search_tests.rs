//! v3180 (card t_49a26433): the dropdowns drawn by `presetbar::picker_row` have
//! the shared search box: program, bend range and factory presets in the
//! PARAMETERS window of a hosted plugin. Pins drive that window through
//! `ui_root`, with the app's own key handling.
use super::tests::{headless_app, moved, test_time};
use super::*;
use crate::vsthost::{self, PresetLocation, StageEntry, VstKind, VstParamDesc, VstParams};

/// The rows show 40 characters of a name. Names that start with this differ
/// only after that.
const LONG: &str = "A name that fills every visible column: ";

/// A plugin with programs and with presets the host may load.
struct Host {
    spec: (PathBuf, VstKind),
    params: Arc<VstParams>,
    names: Vec<String>,
    loaded: std::sync::Mutex<Vec<String>>,
}

impl Host {
    fn new(names: &[String]) -> Arc<Self> {
        let host = Arc::new(Self {
            spec: ("/v3180.clap".into(), VstKind::Clap),
            params: VstParams::new(&[]),
            names: names.to_vec(),
            loaded: Default::default(),
        });
        host.params.presets.bind(host.clone());
        host
    }
}

impl StageEntry for Host {
    fn name(&self) -> &str { "v3180" }
    fn path(&self) -> &std::path::Path { &self.spec.0 }
    fn spec(&self) -> &(PathBuf, VstKind) { &self.spec }
    fn kind(&self) -> VstKind { self.spec.1 }
    fn as_any(&self) -> &dyn std::any::Any { self }
    fn descs(&self) -> &[VstParamDesc] { &[] }
    fn params(&self) -> &Arc<VstParams> { &self.params }
    fn has_editor(&self) -> bool { false }
    fn set_param(&self, _: usize, _: f32) {}
    fn set_param_rt(&self, _: usize, _: f32) {}
    fn process(&self, _: &[f32], _: &mut [f32]) {}
    fn process_with_midi(&self, _: &[f32], _: &mut [f32], _: &[(usize, [u8; 3])]) {}
    fn all_notes_off(&self) {}
    fn flush(&self) {}
    fn midi_drops(&self) -> u64 { 0 }
    fn programs(&self) -> Vec<String> { self.names.clone() }
    fn current_program(&self) -> Option<usize> { Some(0) }
    fn supports_preset_load(&self) -> bool { true }

    fn preset_locations(&self) -> Vec<PresetLocation> {
        let all = self.names.iter().enumerate();
        all.map(|(i, name)| PresetLocation {
            name: name.clone(),
            load_key: Some(format!("key {i}")),
            kind: vsthost::PRESET_KIND_FILE,
            location: Some(format!("/v3180/bank{i}.fxp")),
            factory: true,
        })
        .collect()
    }

    fn load_preset_location(&self, _: u32, _: Option<&str>, key: Option<&str>) -> Result<(), String> {
        self.loaded.lock().unwrap().push(key.unwrap_or("none").into());
        Ok(())
    }
}

struct Rig {
    app: App,
    ctx: egui::Context,
    /// Visible texts of the last frame.
    texts: Vec<(String, egui::Rect)>,
    /// Those of them in an open list, from top to bottom.
    list: Vec<(String, egui::Rect)>,
    /// Filled boxes of the last frame.
    boxes: Vec<egui::Rect>,
}

impl Rig {
    /// The PARAMETERS window of `entry`, played by track 1.
    fn new(tag: &str, entry: Arc<dyn StageEntry>) -> Self {
        let mut app = headless_app(tag);
        app.show_rack = false;
        app.show_mixer = false;
        app.show_master = false;
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        app.track_synth_inst[0] = Some(Arc::new(SynthHandle::Vst(entry)));
        app.open_params_window(GuiTarget::Synth(0));
        let mut rig = Self { app, ctx, texts: vec![], list: vec![], boxes: vec![] };
        rig.settle();
        rig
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
            // The plain egui dropdown, to compare the closed size with.
            egui::Area::new(egui::Id::new("plain")).fixed_pos(egui::pos2(20.0, 800.0)).show(ui.ctx(), |ui| {
                egui::ComboBox::from_id_salt("plain").width(150.0).selected_text("plain").show_ui(ui, |_| ());
            });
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

    fn settle(&mut self) {
        for _ in 0..5 {
            self.step(vec![]);
        }
    }

    fn click(&mut self, pos: egui::Pos2) {
        self.step(vec![moved(pos)]);
        for pressed in [true, false] {
            let (button, modifiers) = (egui::PointerButton::Primary, Default::default());
            self.step(vec![egui::Event::PointerButton { pos, button, pressed, modifiers }]);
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
            self.key(egui::Key::from_name(&c).expect("a letter or digit key"), Some(&c));
        }
    }

    fn listed(&self) -> Vec<&str> {
        self.list.iter().map(|(t, _)| t.as_str()).collect()
    }

    fn at(&self, label: &str) -> egui::Rect {
        let hit = self.texts.iter().rev().find(|(t, _)| t == label);
        hit.unwrap_or_else(|| panic!("{label:?} is not visible in {:?}", self.texts)).1
    }

    /// Text of the closed dropdown `label`, which stands right of its name.
    /// The preset dropdown has no name beside it, its text is always the same.
    fn shown(&self, label: &str) -> (String, egui::Rect) {
        let cap = self.at(label);
        if label == "factory presets" {
            return (label.into(), cap);
        }
        let row = self.texts.iter().filter(|(_, r)| {
            (r.center().y - cap.center().y).abs() < 6.0 && r.left() > cap.right()
        });
        row.min_by(|a, b| a.1.left().total_cmp(&b.1.left())).expect("dropdown text").clone()
    }

    /// The dropdown button around a text, with the pointer away from it.
    fn button(&mut self, text: egui::Rect) -> egui::Rect {
        self.step(vec![moved(egui::pos2(1400.0, 840.0))]);
        self.settle();
        let around = self.boxes.iter().filter(|b| b.contains_rect(text));
        *around.min_by(|a, b| a.area().total_cmp(&b.area())).expect("button")
    }

    fn open(&mut self, label: &str) {
        let at = self.shown(label).1.center();
        self.click(at);
    }

    /// The whole life of one dropdown, up to the pick. `first` is the top of
    /// the full list, `typed` matches only the row `want`.
    fn check<T: PartialEq + std::fmt::Debug>(
        &mut self,
        label: &str,
        first: &[&str],
        (typed, want): (&str, &str),
        value: impl Fn(&App) -> T,
    ) {
        let (old, (old_name, at), status) = (value(&self.app), self.shown(label), self.app.status.clone());
        let closed = self.button(at);
        let plain = self.at("plain");
        assert_eq!(closed.size(), self.button(plain).size(), "{label}: closed, it has the size of a plain dropdown");

        self.open(label);
        assert_eq!(self.listed()[0], "search", "{label}: a click opens the search box above the rows");
        assert_eq!(&self.listed()[1..=first.len()], first, "{label}");
        assert!(self.ctx.text_edit_focused(), "{label}: the search box has the keyboard");

        // Typing narrows, Enter and the app's own keys do nothing, Escape cancels.
        self.type_text(typed);
        assert_eq!(self.listed(), [typed, want], "{label}");
        self.key(egui::Key::Enter, None);
        assert_eq!(self.listed(), [typed, want], "{label}: Enter picks nothing");
        self.key(egui::Key::Escape, None);
        assert!(self.list.is_empty(), "{label}: Escape closes the list: {:?}", self.listed());
        assert!(!self.ctx.text_edit_focused(), "{label}: and gives the keyboard back");
        assert_eq!((value(&self.app), self.shown(label).0), (old, old_name), "{label}: nothing was picked");
        assert_eq!(self.app.status, status, "{label}");
        assert_eq!(self.button(at), closed, "{label}: the closed dropdown keeps its place and size");

        // The next opening starts clean. The one match is the original row.
        self.open(label);
        assert_eq!(&self.listed()[..=first.len()], [&["search"], first].concat(), "{label}: an empty search");
        self.type_text(typed);
        assert_eq!(self.listed(), [typed, want], "{label}");
        let hit = self.list[1].1.center();
        self.click(hit);
        assert!(self.list.is_empty(), "{label}: a pick closes the list");
        let now = self.shown(label).1;
        assert_eq!(self.button(now), closed, "{label}: the closed dropdown keeps its place and size");
    }
}

#[test]
fn v3180_program_and_bend_search_pick_the_original_row() {
    let file = if cfg!(windows) { "v66-vst3.dll" } else { "v66-vst3.so" };
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join("v66").join(file);
    let entry = vsthost::open(&path, VstKind::V3, 48_000, None).expect("v66 fixture").entry;
    let mut rig = Rig::new("v3180-program", entry.clone());

    assert_eq!(rig.shown("program").0, "init");
    rig.check("program", &["init", "pluck", "bass", "lead"], ("EA", "lead"), |_| entry.current_program());
    vsthost::on_gui_thread(|| ()).unwrap();
    rig.settle();
    assert_eq!(entry.current_program(), Some(3), "{}", rig.app.status);
    assert_eq!(rig.shown("program").0, "lead");
    assert!(rig.app.status.contains("program > “lead”"), "{}", rig.app.status);

    let value = |app: &App| (app.track_bend_range[0], entry.bend_range());
    assert_eq!(rig.shown("bend range").0, "2 st");
    rig.check("bend range", &["off (no bend)", "1 st", "2 st", "3 st"], ("17", "17 st"), value);
    assert_eq!(value(&rig.app), (17, 17));
    assert_eq!(rig.shown("bend range").0, "17 st");
    assert!(rig.app.status.contains("17 st"), "{}", rig.app.status);
    std::mem::forget(entry);
}

#[test]
fn v3180_factory_preset_search_loads_the_original_preset() {
    let names = ["Warm".to_string(), format!("{LONG}ALPHA"), format!("{LONG}OMEGA")];
    let host = Host::new(&names);
    let mut rig = Rig::new("v3180-presets", host.clone());
    let cut = |i: usize| format!("{LONG} \u{b7} bank{i}.fxp");
    let rows = ["Warm \u{b7} bank0.fxp".to_string(), cut(1), cut(2)];
    let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
    let file_button = rig.at("preset from file");

    // The search reads the whole name, also the part the row does not show.
    let loaded = || host.loaded.lock().unwrap().clone();
    rig.check("factory presets", &rows, ("OMEGA", rows[2]), |_| loaded());
    crate::claphost::clap_call(|| ());
    rig.settle();
    assert_eq!(loaded(), ["key 2"], "{}", rig.app.status);
    assert!(rig.app.status.contains(&names[2]), "{}", rig.app.status);
    assert_eq!(rig.at("preset from file"), file_button, "the file button keeps its place");

    // The file name is part of the row, so it is found as well.
    rig.open("factory presets");
    rig.type_text("BANK1");
    assert_eq!(rig.listed(), ["BANK1", rows[1]]);
    rig.key(egui::Key::Escape, None);

    // Programs are cut the same way. A narrowed row still tells its whole name.
    rig.open("program");
    assert_eq!(rig.listed(), ["search", "Warm", LONG, LONG]);
    rig.type_text("OMEGA");
    assert_eq!(rig.listed(), ["OMEGA", LONG]);
    let row = rig.list[1].1.center();
    rig.step(vec![moved(row)]);
    for _ in 0..60 {
        rig.step(vec![]);
    }
    rig.at(&names[2]);
}

/// A plugin without presets still says so under the search box.
#[test]
fn v3180_empty_preset_list_keeps_its_note() {
    let mut rig = Rig::new("v3180-empty", Host::new(&[]));
    rig.open("factory presets");
    assert_eq!(rig.listed(), ["search", "(none discovered)"]);
    assert!(rig.ctx.text_edit_focused());
}
