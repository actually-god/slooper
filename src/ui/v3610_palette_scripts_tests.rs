//! v3610 (card t_b8e9382f): the command palette adds, runs and removes the
//! user's scripts. The question before a run lists every planned call, and an
//! error stays on screen with its line until it is dismissed.
use super::script_action::TEST_PICK;
use super::v3600_user_scripts_pins::{Rig, LEVELS, WAIT};
use super::{ConfirmEffect, PendingConfirm};
use egui::{Key, Modifiers};

const CALL: &str = "line 2 \u{b7} write \u{b7} mixer.set {\"control\":\"vol\",\"track\":0,\"value\":77}";

impl Rig {
    /// Palette ▸ "add script…", with `text` in the picked file.
    fn palette_add(&mut self, file: &str, text: &str) {
        TEST_PICK.set(Some(self.write(file, text)));
        self.choose("add script");
    }

    /// Every text whose center is inside its clip rect, windows last.
    fn seen(&mut self) -> Vec<(String, egui::Rect)> {
        self.frame(vec![]);
        let shapes = self.frame(vec![]);
        let text = |c: &egui::epaint::ClippedShape| match &c.shape {
            egui::Shape::Text(t) => {
                let r = t.galley.rect.translate(t.pos.to_vec2());
                c.clip_rect.contains(r.center()).then(|| (t.galley.text().to_string(), r))
            }
            _ => None,
        };
        shapes.iter().filter_map(text).collect()
    }

    fn sees(&mut self, want: &str) -> bool {
        self.seen().iter().any(|(t, _)| t == want)
    }

    /// The calls on screen in the question.
    fn plan(&mut self) -> Vec<String> {
        self.seen().into_iter().map(|(t, _)| t).filter(|t| t.starts_with("line ")).collect()
    }

    /// The notice is up with `title`, the whole error and OK.
    fn error(&mut self, title: &str, text: &str) {
        let status = self.app.status.clone();
        assert!(status.starts_with(text), "{text}: {status}");
        for want in [title, &status, "OK"] {
            assert!(self.sees(want), "no {want:?} on screen");
        }
    }

    /// `wants` lie wholly inside the window.
    fn on_screen(&mut self, wants: &[&str]) {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, self.screen);
        let seen = self.seen();
        for want in wants {
            let (_, at) = seen.iter().rev().find(|(t, _)| t == want).unwrap_or_else(|| panic!("no {want:?}"));
            assert!(screen.contains_rect(*at), "{want} at {at:?}");
        }
    }
}

#[test]
fn v3610_a_script_added_in_the_palette_is_found_previewed_and_run() {
    let mut r = Rig::new("v3610add");
    let before = r.vol();
    r.palette_add("a.slscript", LEVELS);
    assert!(r.app.status.starts_with("added script \u{201c}levels\u{201d}"), "{}", r.app.status);
    assert!(r.idle() && r.vol() == before, "adding runs nothing");
    r.restart();

    // Enter on its name: the run row comes first.
    r.choose("levels");
    assert!(r.asked(), "{}", r.app.status);
    assert_eq!(r.plan(), [CALL]);
    assert!(r.vol() == before, "the preview runs nothing");
    r.click_text("Cancel");
    assert!(r.idle() && r.vol() == before);

    r.choose("levels");
    r.click_text("Run");
    r.finish();
    assert_eq!((r.vol(), r.app.status.as_str()), (77, "a.slscript finished: 1 step"));
    assert!(r.app.script_error.is_none());

    // The file dialog was cancelled: nothing happens.
    r.app.status.clear();
    r.choose("add script");
    assert_eq!((r.names().len(), r.app.status.as_str()), (1, ""));
}

#[test]
fn v3610_an_error_stays_on_screen_with_its_line() {
    let mut r = Rig::new("v3610err");
    let broken = LEVELS.replace("mixer.set", "mixer.sett");
    r.palette_add("bad.slscript", "{\"slscript\":1,\"mode\":\"read\"}\n{\"call\":7}\n");
    r.error("Script not added", "error: bad.slscript:2: ");
    assert!(r.names().is_empty());
    r.click_text("OK");
    assert!(r.app.script_error.is_none() && !r.sees("Script not added"));

    r.palette_add("a.slscript", LEVELS);
    r.write("a.slscript", &broken);
    r.choose("levels");
    r.error("Script not run", "error: a.slscript:2: unknown tool `mixer.sett`");
    assert!(r.idle());
    // It outlives the status line, and it is not a modal: other keys work.
    let metro = r.app.metro_on;
    r.press(Key::M, Modifiers::NONE);
    assert_ne!(r.app.metro_on, metro);
    r.app.status.clear();
    assert!(r.sees("Script not run"));
    r.press(Key::Escape, Modifiers::NONE);
    assert!(r.app.script_error.is_none());

    // A check that fails during the run.
    let check = "{\"call\":\"mixer.get\",\"args\":{\"track\":0},\"expect\":[{\"path\":\"vol\",\"eq\":1}]}\n";
    r.write("a.slscript", &(LEVELS.to_string() + check));
    r.choose("levels");
    r.click_text("Run");
    r.finish();
    r.error("Script stopped", "error: a.slscript:3: ");
    assert_eq!(r.vol(), 77, "what ran before it stays");

    // The next run clears it.
    r.write("a.slscript", LEVELS);
    r.choose("levels");
    assert!(r.asked() && r.app.script_error.is_none());
}

/// The question is the consent: each call says what it may do, and the
/// read-only setting refuses a writing script before it.
#[test]
fn v3610_the_preview_shows_what_writes_and_read_only_refuses_it() {
    let mut r = Rig::new("v3610mode");
    r.palette_add(
        "a.slscript",
        r#"{"slscript":1,"mode":"destructive","name":"mixed"}
{"call":"mixer.list","as":"m"}
{"for":"t","in":"$m.tracks","max":64}
{"call":"clips.delete","args":{"track":"$t.track","lane":0,"index":0},"optional":true}
{"end":true}
{"poll":"mixer.get","args":{"track":0},"until":[{"path":"vol","exists":true}],"max":2}"#,
    );
    let before = r.vol();
    r.choose("mixed");
    let plan = r.plan();
    let want = [
        "line 2 \u{b7} read \u{b7} mixer.list {",
        "line 4 \u{b7} destructive \u{b7} up to 64 times \u{b7} clips.delete {",
        "line 6 \u{b7} read \u{b7} repeats until its check passes \u{b7} mixer.get {",
    ];
    assert!(plan.len() == 3 && plan.iter().zip(want).all(|(p, w)| p.starts_with(w)), "{plan:?}");
    r.press(Key::Escape, Modifiers::NONE);

    r.app.mcp_read_only = true;
    r.choose("mixed");
    assert!(r.app.status.contains("read-only latch is on"), "{}", r.app.status);
    r.error("Script not run", "error: a.slscript: ");
    assert!(r.idle() && r.vol() == before);
}

#[test]
fn v3610_the_palette_removes_a_script_and_undo_brings_it_back() {
    let mut r = Rig::new("v3610rm");
    r.palette_add("a.slscript", LEVELS);
    r.palette_add("w.slscript", WAIT);
    // Every row that runs comes before every row that removes.
    let rows = r.palette("script \u{201c}");
    let verbs: Vec<&str> = rows.iter().map(|t| t.split(' ').next().unwrap()).collect();
    assert_eq!(verbs, ["run", "run", "remove", "remove"]);
    r.choose("remove levels");
    assert!(r.app.status.starts_with("removed script \u{201c}levels\u{201d}"), "{}", r.app.status);
    assert!(r.names() == ["wait"] && r.dir.join("a.slscript").exists() && r.idle());
    assert!(r.palette("levels").is_empty());
    r.press(Key::Z, Modifiers::COMMAND);
    assert_eq!(r.names(), ["levels", "wait"], "{}", r.app.status);
}

/// A script may plan thousands of calls with long arguments. The question stays
/// small in the smallest window, and every call can be scrolled to.
#[test]
fn v3610_a_long_plan_scrolls_inside_a_small_question() {
    let mut r = Rig::new("v3610long");
    r.app.show_settings = false;
    r.screen = egui::vec2(780.0, 480.0);
    let text = r#"{"slscript":1,"mode":"destructive","name":"levels"}
{"for":"i","range":[0,3000]}
{"call":"project.save","args":{"name":"take ${i}"}}
{"end":true}
{"call":"project.save","args":{"name":"LONG"}}"#;
    r.palette_add("a.slscript", &text.replace("LONG", &"n".repeat(5000)));
    r.frame(vec![]);
    let galleys = |r: &Rig| r.ctx.fonts(|f| f.num_galleys_in_cache());
    let before = galleys(&r);
    r.choose("levels");
    assert!(r.asked(), "{}", r.app.status);
    assert!((7..=9).contains(&r.plan().len()), "{:?}", r.plan());
    // Only the rows in view are laid out, whatever the plan's length.
    assert!(galleys(&r) < before + 100, "{before} -> {}", galleys(&r));
    r.on_screen(&["Run this script?", "Run", "Cancel"]);

    let (_, row) = r.seen().into_iter().find(|(t, _)| t.starts_with("line 3 ")).expect("a planned call");
    for _ in 0..40 {
        r.frame(vec![
            egui::Event::PointerMoved(row.center()),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -4000.0),
                modifiers: Modifiers::NONE,
                phase: egui::TouchPhase::Move,
            },
        ]);
    }
    for _ in 0..40 {
        r.frame(vec![]);
    }
    r.frame(vec![egui::Event::PointerGone]); // its tooltip reads like a row
    let (last, at) = r.seen().into_iter().rfind(|(t, _)| t.starts_with("line ")).unwrap();
    assert!(last.starts_with("line 5 \u{b7} destructive \u{b7} project.save {\"name\":\"nnn"), "{last}");
    assert!(last.ends_with('\u{2026}') && last.chars().count() < 400, "{}", last.len());
    r.on_screen(&["Run", "Cancel"]);
    // The row is cut to the dialog; on hover it shows all of it.
    assert_eq!(r.plan().iter().filter(|t| **t == last).count(), 1);
    r.frame(vec![egui::Event::PointerMoved(egui::pos2(r.screen.x / 2.0, at.center().y))]);
    for _ in 0..60 {
        r.frame(vec![]);
    }
    assert_eq!(r.plan().iter().filter(|t| **t == last).count(), 2);
}

/// A failed check can quote a whole tool result.
#[test]
fn v3610_a_long_error_keeps_ok_on_screen() {
    let mut r = Rig::new("v3610longerr");
    r.app.show_settings = false;
    r.screen = egui::vec2(780.0, 480.0);
    let text = format!("error: a.slscript:3: {}", "got a long reply ".repeat(400));
    r.app.script_failed("Script stopped", text, "x");
    r.on_screen(&["Script stopped", "OK"]);
    // A question that is open waits for its answer first.
    r.app.pending_confirm = Some(PendingConfirm {
        ask: crate::kit::ConfirmAsk {
            kind: "probe",
            title: "Probe?",
            body: String::new(),
            note: None,
            confirm_label: "Yes",
            alt_label: None,
            alt_hover: None,
            never_warn_label: None,
            never_warn: false,
        },
        effect: ConfirmEffect::ResetBindings,
    });
    assert!(r.sees("Probe?") && !r.sees("Script stopped"));
    r.press(Key::Escape, Modifiers::NONE);
    assert!(r.sees("Script stopped"));
}
