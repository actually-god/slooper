//! v3600 (card t_332553c3): scripts the user added as actions: found by name
//! after a restart, run by their palette row or key only, and removable.
use super::script_action::TEST_PICK;
use super::tests::{headless_app, test_time};
use super::*;
use crate::mcp::testkit::structured;
use eframe::App as _;
use egui::{Event, Key, Modifiers, Rect};
use serde_json::json;
use std::time::{Duration, Instant};

pub(super) const LEVELS: &str = r#"{"slscript":1,"mode":"write","name":"levels"}
{"call":"mixer.set","args":{"track":0,"control":"vol","value":77}}
"#;
pub(super) const WAIT: &str = r#"{"slscript":1,"mode":"read","name":"wait"}
{"poll":"mixer.get","args":{"track":0},"until":[{"path":"vol","eq":1}],"every_ms":10000,"max":2}
"#;
const CTRL_SHIFT: Modifiers = Modifiers { shift: true, ..Modifiers::COMMAND };

fn text_at(shapes: &[egui::epaint::ClippedShape], want: &str) -> Vec<(Rect, Rect)> {
    shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Text(t) if t.galley.text() == want => {
                Some((t.galley.rect.translate(t.pos.to_vec2()), c.clip_rect))
            }
            _ => None,
        })
        .collect()
}

pub(super) struct Rig {
    pub(super) app: App,
    pub(super) ctx: egui::Context,
    pub(super) dir: PathBuf,
    pub(super) screen: egui::Vec2,
}

impl Rig {
    pub(super) fn new(tag: &str) -> Rig {
        let app = headless_app(tag);
        let dir = std::env::temp_dir().join(format!("slooper-{tag}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut r = Rig { app, ctx: egui::Context::default(), dir, screen: egui::vec2(1440.0, 3400.0) };
        r.show_settings();
        r
    }

    /// Close the app and start it again on the same config.
    pub(super) fn restart(&mut self) {
        self.app = App::new(Backend::start());
        self.app.drain_events();
        self.ctx = egui::Context::default();
        self.show_settings();
    }

    /// SETTINGS at its opening width, tall enough for every row.
    pub(super) fn show_settings(&mut self) {
        let i = self.app.dyn_reg(DynKind::Settings, SETTINGS_TITLE.into());
        self.app.dyn_wins[i - 4].dock = [0, 0, 0];
        self.app.dyn_wins[i - 4].rect = [0.0, 46.0, SETTINGS_W, 3300.0];
        self.app.show_settings = true;
        self.frame(vec![]);
        self.frame(vec![]);
    }

    pub(super) fn frame(&mut self, events: Vec<Event>) -> Vec<egui::epaint::ClippedShape> {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, self.screen)),
            time: Some(test_time()),
            events,
            ..Default::default()
        };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| {
            app.handle_shortcuts(ui.ctx());
            app.ui_root(ui);
        });
        out.textures_delta.clear();
        out.shapes
    }

    pub(super) fn press(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            self.frame(vec![
                Event::ModifiersChanged(modifiers),
                Event::Key { key, physical_key: None, pressed, repeat: false, modifiers },
            ]);
        }
        self.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
    }

    pub(super) fn click(&mut self, pos: egui::Pos2) {
        for pressed in [true, false] {
            let button = egui::PointerButton::Primary;
            self.frame(vec![
                Event::PointerMoved(pos),
                Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE },
            ]);
        }
        self.frame(vec![]);
    }

    pub(super) fn click_text(&mut self, want: &str) {
        let shapes = self.frame(vec![]);
        let (rect, _) = *text_at(&shapes, want).first().unwrap_or_else(|| panic!("no {want:?} on screen"));
        self.click(rect.center());
    }

    /// Click the text in `name`'s Settings row whose text is `cell`.
    pub(super) fn click_row(&mut self, name: &str, cell: &str) {
        let shapes = self.frame(vec![]);
        let (row, _) = text_at(&shapes, name)[0];
        let y = row.center().y;
        let (hit, _) = text_at(&shapes, cell)
            .into_iter()
            .find(|(r, _)| (r.center().y - y).abs() < 6.0)
            .unwrap_or_else(|| panic!("no {cell:?} in the row of {name:?}"));
        self.click(hit.center());
    }

    pub(super) fn write(&self, file: &str, text: &str) -> PathBuf {
        let path = self.dir.join(file);
        std::fs::write(&path, text).unwrap();
        path
    }

    /// Settings ▸ Add Script…, with `text` in the picked file.
    pub(super) fn add(&mut self, file: &str, text: &str) {
        TEST_PICK.set(Some(self.write(file, text)));
        self.click_text("Add Script\u{2026}");
    }

    /// The palette rows that match `query`.
    pub(super) fn palette(&mut self, query: &str) -> Vec<String> {
        self.app.palette = Some((query.into(), 0));
        self.frame(vec![]);
        let rows = self
            .frame(vec![])
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text().ends_with("  \u{b7}  automation") => {
                    Some(t.galley.text().replace("  \u{b7}  automation", ""))
                }
                _ => None,
            })
            .collect();
        self.app.palette = None;
        self.frame(vec![]);
        rows
    }

    pub(super) fn choose(&mut self, query: &str) {
        self.app.palette = Some((query.into(), 0));
        self.frame(vec![]);
        self.press(Key::Enter, Modifiers::NONE);
    }

    pub(super) fn tick(&mut self) {
        let mut f = eframe::Frame::_new_kittest();
        self.app.logic(&self.ctx, &mut f);
        std::thread::sleep(Duration::from_millis(2));
    }

    pub(super) fn finish(&mut self) {
        let t0 = Instant::now();
        while self.app.script_running() {
            assert!(t0.elapsed() < Duration::from_secs(30), "the script never ended: {}", self.app.status);
            self.tick();
        }
    }

    pub(super) fn vol(&mut self) -> i64 {
        structured(&mut self.app, "mixer.get", json!({"track": 0}))["vol"].as_i64().unwrap()
    }

    pub(super) fn idle(&self) -> bool {
        self.app.pending_confirm.is_none() && !self.app.script_running()
    }

    pub(super) fn asked(&self) -> bool {
        self.app.pending_confirm.as_ref().is_some_and(|p| p.ask.kind == "script_run")
    }

    pub(super) fn names(&self) -> Vec<&str> {
        self.app.user_scripts.iter().map(|s| s.name.as_str()).collect()
    }
}

#[test]
fn v3600_an_added_script_is_found_by_name_and_runs_after_a_restart() {
    let mut r = Rig::new("v3600name");
    let before = r.vol();
    assert_ne!(before, 77);
    assert_eq!(r.palette("levels"), Vec::<String>::new());
    r.add("a.slscript", LEVELS);
    assert!(r.app.status.starts_with("added script \u{201c}levels\u{201d}"), "{}", r.app.status);
    for _ in 0..2 {
        // v3610: removing it is a row too, after the one that runs it.
        assert_eq!(r.palette("levels"), ["run script \u{201c}levels\u{201d}", "remove script \u{201c}levels\u{201d}"]);
        for _ in 0..5 {
            r.tick();
        }
        assert!(r.idle() && r.vol() == before, "adding, loading and listing run nothing");
        r.restart();
    }
    r.choose("levels");
    assert!(r.asked(), "{}", r.app.status);
    assert_eq!(r.vol(), before);
    r.click_text("Cancel");
    assert!(r.idle() && r.vol() == before);

    r.choose("levels");
    r.click_text("Run");
    r.finish();
    assert_eq!((r.vol(), r.app.status.as_str()), (77, "a.slscript finished: 1 step"));
}

#[test]
fn v3600_a_key_learned_in_settings_runs_the_script_after_a_restart() {
    let mut r = Rig::new("v3600key");
    r.add("a.slscript", LEVELS);
    r.click_row("levels", "\u{2014}");
    assert_eq!(r.app.status, "press a key for: script levels (Esc cancels)");
    // D alone is free, Ctrl+D is duplicate: the same slip for both tables.
    r.press(Key::D, Modifiers::COMMAND);
    assert_eq!(r.app.status, "Ctrl+D is already bound \u{2014} try another key");
    r.press(Key::J, CTRL_SHIFT);
    assert_eq!(r.app.status, "bound key Ctrl+Shift+J > script levels");
    assert!(r.idle(), "learning a key does not run it");

    r.restart();
    assert!(!text_at(&r.frame(vec![]), "Ctrl+Shift+J").is_empty(), "the row shows its key");
    r.press(Key::J, Modifiers::NONE);
    assert!(r.idle());
    r.press(Key::J, CTRL_SHIFT);
    assert!(r.asked(), "{}", r.app.status);
    r.click_text("Run");
    r.finish();
    assert_eq!(r.vol(), 77);

    // Delete in the listening cell clears it, for good.
    r.click_row("levels", "Ctrl+Shift+J");
    r.press(Key::Delete, Modifiers::NONE);
    r.restart();
    r.press(Key::J, CTRL_SHIFT);
    assert!(r.idle());
}

#[test]
fn v3600_a_missing_or_broken_file_runs_nothing_and_keeps_the_action() {
    let mut r = Rig::new("v3600gone");
    r.add("a.slscript", LEVELS);
    r.app.user_scripts[0].key = Some(KeyBind::bare(Key::J));
    r.app.save_config();
    std::fs::remove_file(r.dir.join("a.slscript")).unwrap();
    r.restart();
    let before = r.vol();
    for by_key in [true, false] {
        r.app.status.clear();
        if by_key { r.press(Key::J, Modifiers::NONE) } else { r.choose("levels") }
        assert!(r.app.status.starts_with("error: a.slscript: cannot read script: "), "{}", r.app.status);
        assert!(r.idle() && r.vol() == before);
    }
    r.write("a.slscript", "not a script");
    r.press(Key::J, Modifiers::NONE);
    assert!(r.app.status.starts_with("error: a.slscript:1: "), "{}", r.app.status);
    assert!(r.idle() && r.names() == ["levels"]);
    // The file is back: so is the action.
    r.write("a.slscript", LEVELS);
    r.press(Key::J, Modifiers::NONE);
    assert!(r.asked());
}

#[test]
fn v3600_removing_a_script_leaves_the_built_in_actions_and_the_file() {
    let mut r = Rig::new("v3600rm");
    let (keys, palette) = (r.app.short_keys, r.palette("script"));
    r.add("a.slscript", LEVELS);
    r.add("b.slscript", &LEVELS.replace("levels", "other"));
    r.app.user_scripts[0].key = Some(KeyBind::bare(Key::J));
    r.app.user_scripts[1].key = Some(KeyBind::bare(Key::K));
    r.frame(vec![]);
    r.click_row("levels", "Remove");
    assert_eq!(
        r.app.status,
        "removed script \u{201c}levels\u{201d} \u{b7} the file stays on disk \u{b7} Ctrl+Z brings it back"
    );
    assert!(r.dir.join("a.slscript").exists());
    r.press(Key::J, Modifiers::NONE);
    assert!(r.idle(), "its key is free");
    r.press(Key::K, Modifiers::NONE);
    assert!(r.asked(), "the other script keeps its key");
    r.press(Key::Escape, Modifiers::NONE);

    r.press(Key::Z, Modifiers::COMMAND);
    assert_eq!(r.names(), ["levels", "other"], "{}", r.app.status);
    r.press(Key::J, Modifiers::NONE);
    assert!(r.asked(), "with its key");
    r.press(Key::Escape, Modifiers::NONE);

    for name in ["levels", "other"] {
        r.click_row(name, "Remove");
    }
    r.restart();
    assert!(r.names().is_empty());
    assert_eq!(r.app.short_keys, keys);
    assert_eq!(r.palette("script"), palette);
    let metro = r.app.metro_on;
    r.press(Key::M, Modifiers::NONE);
    assert_ne!(r.app.metro_on, metro, "a built-in key still works");
}

/// Ctrl+Shift+D would also duplicate, and Ctrl+Shift+Z redo.
#[test]
fn v3600_a_script_key_runs_only_the_script() {
    let mut r = Rig::new("v3600only");
    r.add("a.slscript", LEVELS);
    r.app.metro_on = false;
    r.app.user_scripts[0].key = Some(KeyBind { shift: true, ..KeyBind::bare(Key::M) });
    r.press(Key::M, Modifiers::SHIFT);
    assert!(r.asked() && !r.app.metro_on);
    r.press(Key::Escape, Modifiers::NONE);
    r.press(Key::M, Modifiers::NONE);
    assert!(r.idle() && r.app.metro_on, "plain M is still the metronome");

    // An edit to undo, then a redo to keep: the script's key must not redo.
    r.app.user_scripts[0].key = Some(KeyBind { shift: true, ..KeyBind::ctrl(Key::Z) });
    r.frame(vec![]);
    r.app.arr.tracks[0].add_lane();
    r.frame(vec![]);
    let lanes = r.app.arr.tracks[0].lanes.len();
    r.press(Key::Z, Modifiers::COMMAND);
    assert_eq!(r.app.arr.tracks[0].lanes.len(), lanes - 1);
    assert!(!r.app.status.contains("Ctrl+Shift+Z"), "not offered as redo: {}", r.app.status);
    r.press(Key::Z, CTRL_SHIFT);
    assert!(r.asked() && r.app.arr.tracks[0].lanes.len() == lanes - 1, "{}", r.app.status);
}

#[test]
fn v3600_one_key_never_serves_two_actions() {
    let mut r = Rig::new("v3600dup");
    r.add("a.slscript", LEVELS);
    r.app.user_scripts[0].key = Some(KeyBind::bare(Key::J));
    // A built-in row cannot learn it, nor can MCP write it there.
    let slot = MidiAction::idx(MidiAction::ToggleSnap);
    r.app.arm_key_slot(slot);
    r.press(Key::J, Modifiers::NONE);
    assert_eq!(r.app.status, "J is already bound \u{2014} try another key");
    r.press(Key::Escape, Modifiers::NONE);
    let mut cfg = r.app.config_snapshot();
    cfg.shortcuts[slot] = Some("J".into());
    assert_eq!(
        r.app.mcp_apply_setting("shortcuts", &cfg),
        Err("shortcuts: J already runs the script levels".into())
    );

    // A config edited by hand can still hold both: the built-in one wins.
    cfg.script_actions.push(crate::config::ScriptAction { path: "x.slscript".into(), ..Default::default() });
    cfg.save().unwrap();
    r.restart();
    assert_eq!(r.names(), ["levels", "x.slscript"]);
    let snap = r.app.snap_on;
    r.press(Key::J, Modifiers::NONE);
    assert!(r.idle() && r.app.snap_on != snap);

    // Reset to Defaults: the scripts stay, without keys.
    r.app.user_scripts[1].key = Some(KeyBind::bare(Key::K));
    r.app.reset_bindings_now();
    assert_eq!(r.names(), ["levels", "x.slscript"]);
    assert!(r.app.user_scripts.iter().all(|s| s.key.is_none()));
}

#[test]
fn v3600_only_a_valid_script_is_added_once_under_a_name_of_its_own() {
    let mut r = Rig::new("v3600add");
    r.add("bad.slscript", "{\"slscript\":1,\"mode\":\"read\"}\n{\"call\":7}\n");
    assert!(r.app.status.starts_with("error: bad.slscript:2: "), "{}", r.app.status);
    TEST_PICK.set(Some(r.dir.join("gone.slscript")));
    r.click_text("Add Script\u{2026}");
    assert!(r.app.status.starts_with("error: gone.slscript: cannot read script: "), "{}", r.app.status);
    r.click_text("Add Script\u{2026}"); // the dialog was cancelled
    assert!(r.names().is_empty());

    r.add("a.slscript", LEVELS);
    r.add("a.slscript", LEVELS);
    assert_eq!(r.app.status, "a.slscript is already an action: \u{201c}levels\u{201d}");
    r.add("b.slscript", LEVELS);
    r.add("no name.slscript", "{\"slscript\":1,\"mode\":\"read\"}\n");
    assert_eq!(r.names(), ["levels", "levels 2", "no name"]);
}

#[test]
fn v3600_the_same_key_stops_a_running_script_and_another_waits() {
    let mut r = Rig::new("v3600stop");
    r.add("w.slscript", WAIT);
    r.add("a.slscript", LEVELS);
    r.app.user_scripts[0].key = Some(KeyBind::bare(Key::J));
    r.press(Key::J, Modifiers::NONE);
    r.click_text("Run");
    assert!(r.app.script_running(), "{}", r.app.status);
    assert_eq!(r.palette("wait")[0], "stop script \u{201c}wait\u{201d}");
    r.choose("levels");
    assert_eq!(r.app.status, "w.slscript is still running: stop it first");
    assert!(r.app.script_running() && r.app.pending_confirm.is_none());
    r.press(Key::J, Modifiers::NONE);
    assert_eq!(r.app.status, "stopped w.slscript: what it already changed stays");
    assert!(r.idle());
}

/// Typing never runs a script, and a focused piano roll keeps its plain keys.
#[test]
fn v3600_text_boxes_and_the_piano_roll_keep_their_keys() {
    let mut r = Rig::new("v3600focus");
    r.add("a.slscript", LEVELS);
    r.app.user_scripts[0].key = Some(KeyBind::bare(Key::J));
    r.app.palette = Some((String::new(), 0));
    r.frame(vec![]);
    r.press(Key::J, Modifiers::NONE);
    assert!(r.idle());
    r.app.palette = None;
    r.frame(vec![]);

    r.app.piano_roll = Some(Box::new(super::tests::v166_roll_rig()));
    r.frame(vec![]);
    for (key, runs) in [(Key::J, false), (Key::F7, true)] {
        r.app.user_scripts[0].key = Some(KeyBind::bare(key));
        r.app.piano_roll.as_mut().unwrap().focused = true;
        r.press(key, Modifiers::NONE);
        assert_eq!(r.asked(), runs, "{key:?}: {}", r.app.status);
    }
}

/// A long name is cut to the label column, and the row fits with the longest key.
#[test]
fn v3600_a_script_row_fits_the_settings_window() {
    let mut r = Rig::new("v3600fit");
    let long = "a very long name for a script that nobody would want to read twice";
    r.add("with a long file name as well.slscript", &LEVELS.replace("levels", long));
    r.app.user_scripts[0].key = KeyBind::parse("Ctrl+Shift+ArrowRight");
    r.frame(vec![]);
    let shapes = r.frame(vec![]);
    let (key, _) = text_at(&shapes, "Ctrl+Shift+ArrowRight")[0];
    let (remove, clip) = text_at(&shapes, "Remove")
        .into_iter()
        .find(|(t, _)| (t.center().y - key.center().y).abs() < 6.0)
        .expect("Remove in the same row");
    assert!(remove.max.x < key.min.x && key.max.x + 4.0 <= clip.max.x, "{remove:?} {key:?} in {clip:?}");
    assert!(text_at(&shapes, long).is_empty(), "the name is cut");
    // The key cells of both kinds of row start on one x.
    let (snap, _) = text_at(&shapes, MidiAction::ToggleSnap.label().as_str())[0];
    let cells = text_at(&shapes, "\u{2014}");
    let snap_key = cells.iter().filter(|(t, _)| (t.center().y - snap.center().y).abs() < 6.0);
    let snap_key = snap_key.map(|(t, _)| t.center().x).fold(0.0, f32::max);
    assert!((snap_key - 22.0 - (key.min.x - 4.0)).abs() < 3.0, "{snap_key} {key:?}");
}
