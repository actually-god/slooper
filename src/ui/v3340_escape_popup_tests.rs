//! v3340 (card t_4c11f5ab): an Escape that closes an open dropdown or menu does
//! only that. What is selected, open or listening behind it takes the next one.
//! Driven with the app's own key handling before `ui_root`, as in the app.
use super::tests::{clear_canvas, headless_app, moved, test_time, v1105_selected_sample};
use super::*;

struct Rig {
    app: App,
    ctx: egui::Context,
    /// Visible texts of the last frame.
    texts: Vec<(String, egui::Rect)>,
    /// A dropdown or menu was drawn in the last frame.
    popup: bool,
}

impl Rig {
    fn new(app: App) -> Self {
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let mut rig = Self { app, ctx, texts: vec![], popup: false };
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
        let Self { app, popup, .. } = self;
        let mut out = self.ctx.run_ui(raw, |ui| {
            app.handle_shortcuts(ui.ctx());
            app.ui_root(ui);
            *popup = ui.ctx().any_popup_open();
        });
        out.textures_delta.clear();
        self.texts = out.shapes.iter().filter_map(|s| {
            let egui::Shape::Text(t) = &s.shape else { return None };
            let r = t.galley.rect.translate(t.pos.to_vec2());
            s.clip_rect.contains(r.center()).then(|| (t.galley.text().to_string(), r))
        }).collect();
    }

    fn settle(&mut self) {
        for _ in 0..5 {
            self.step(vec![]);
        }
    }

    /// Click the topmost `label` and check that a dropdown or menu opened.
    fn open(&mut self, label: &str) {
        let hit = self.texts.iter().rev().find(|(t, _)| t == label);
        let pos = hit.unwrap_or_else(|| panic!("{label:?} is not visible in {:?}", self.texts)).1.center();
        self.step(vec![moved(pos)]);
        for pressed in [true, false] {
            let (button, modifiers) = (egui::PointerButton::Primary, Default::default());
            self.step(vec![egui::Event::PointerButton { pos, button, pressed, modifiers }]);
        }
        self.settle();
        assert!(self.popup, "{label:?} opens a dropdown or menu");
    }

    fn escape_event(&mut self, pressed: bool, repeat: bool) {
        let (key, modifiers) = (egui::Key::Escape, Default::default());
        self.step(vec![egui::Event::Key { key, physical_key: None, pressed, repeat, modifiers }]);
    }

    /// One press, held long enough to repeat.
    fn escape(&mut self) {
        self.escape_event(true, false);
        self.step(vec![]);
        self.escape_event(true, true);
        self.escape_event(false, false);
        self.settle();
    }

    /// The first Escape closes the open list and keeps `behind`; the next one takes it.
    fn check(&mut self, what: &str, behind: impl Fn(&App) -> bool) {
        assert!(self.popup && behind(&self.app), "{what}: the fixture");
        self.escape();
        assert!(!self.popup, "{what}: Escape closes the list");
        assert!(behind(&self.app), "{what}: and nothing else ({})", self.app.status);
        self.escape();
        assert!(!behind(&self.app), "{what}: the next Escape takes it");
    }
}

/// An app with one selected clip and no window over the grid.
fn clip_rig(tag: &str) -> Rig {
    let (mut app, ..) = v1105_selected_sample(tag);
    app.show_rack = false;
    let rig = Rig::new(app);
    assert_eq!(rig.app.sel_clips, [(0, 0, 0)]);
    rig
}

#[test]
fn v3340_escape_on_a_roll_dropdown_keeps_the_notes() {
    let mut app = headless_app("v3340-roll");
    (app.show_rack, app.show_mixer, app.show_master) = (false, false, false);
    app.preview_piano = true;
    app.roll_open_or_retarget(None);
    let roll = app.piano_roll.as_mut().unwrap();
    let (ch, note, vel, press, start, len, bend) = (0, 60, 100, 0, 0, 480, None);
    roll.pat.notes.push(crate::midipat::Note { ch, note, vel, press, start, len, bend });
    roll.sel_notes = vec![0];
    let mut rig = Rig::new(app);
    rig.open("\u{266a} default (piano)");
    assert!(rig.app.piano_roll.as_ref().unwrap().focused, "the roll has the keyboard");
    rig.check("roll notes", |a| a.piano_roll.as_ref().unwrap().sel_notes == [0]);
    assert_eq!(rig.app.status, "deselected 1 note(s)");
}

#[test]
fn v3340_escape_on_a_menu_keeps_the_clips() {
    let mut rig = clip_rig("v3340-clips");
    rig.open("Windows");
    rig.check("clips", |a| a.sel_clips == [(0, 0, 0)]);
}

/// This popup keeps its own open flag, so egui's popup memory misses it.
#[test]
fn v3340_escape_on_the_pitch_bend_popup_keeps_the_clips() {
    let mut rig = clip_rig("v3340-bend");
    rig.app.sample_header_tools.insert("pitch_bend".into());
    rig.settle();
    rig.open("Pitch bend");
    assert!(!egui::Popup::is_any_open(&rig.ctx), "the premise");
    rig.app.value_dialog = Some((0, crate::automation::TARGET_TRACK_VOL.into(), "0".into()));
    rig.settle();
    rig.check("set value", |a| a.value_dialog.is_some());
    rig.open("Pitch bend");
    rig.check("clips", |a| a.sel_clips == [(0, 0, 0)]);

    // A dropdown inside it goes first.
    rig.app.select_one((0, 0, 0));
    rig.settle();
    rig.open("Pitch bend");
    rig.open("linear");
    assert!(egui::Popup::is_any_open(&rig.ctx), "the curve dropdown");
    rig.escape();
    assert!(rig.popup && !egui::Popup::is_any_open(&rig.ctx), "only the dropdown closed");
    rig.check("clips", |a| a.sel_clips == [(0, 0, 0)]);
}

#[test]
fn v3340_escape_on_a_dropdown_keeps_the_window_behind_it() {
    let mut app = headless_app("v3340-export");
    clear_canvas(&mut app);
    app.show_export = true;
    let mut rig = Rig::new(app);
    let format = crate::audio_io::ExportFormat::ALL[rig.app.export_fmt].label();
    rig.open(format);
    rig.check("export window", |a| a.show_export);
}

/// These read Escape in their own window code or in a learn mode.
#[test]
fn v3340_escape_on_a_menu_keeps_dialogs_and_learning() {
    type Case = (&'static str, fn(&mut App), fn(&App) -> bool);
    let cases: [Case; 6] = [
        ("set value", |a| {
            let target = crate::automation::TARGET_TRACK_VOL.into();
            a.value_dialog = Some((0, target, "0".into()));
        }, |a| a.value_dialog.is_some()),
        ("rename asset", |a| {
            a.rack_rename = Some((a.rack[0].files[0].path.to_string_lossy().into_owned(), "new".into(), false));
        }, |a| a.rack_rename.is_some()),
        ("new sub-folder", |a| a.rack_newsub = Some((0, "new".into())), |a| a.rack_newsub.is_some()),
        ("rename track", |a| a.track_rename = Some((0, "new".into(), false)), |a| a.track_rename.is_some()),
        ("delete question", |a| {
            let kick = a.rack[0].files[0].path.clone();
            let asset = a.ensure_asset(&kick).unwrap() as u32;
            a.arr.add_lane(0);
            a.arr.insert(0, 1, Clip::new(asset, 0));
            a.request_lane_removal(0);
        }, |a| a.pending_confirm.is_some()),
        ("MIDI learn", |a| a.midi_learning_slot = Some(0), |a| a.midi_learning_slot.is_some()),
    ];
    for (what, start, behind) in cases {
        let mut app = headless_app("v3340-dialogs");
        clear_canvas(&mut app);
        start(&mut app);
        let mut rig = Rig::new(app);
        rig.open("Windows");
        rig.check(what, behind);
    }
}
