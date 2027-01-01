//! v3580 (card t_1d2cbd0b): "run script file" runs a picked `.slscript` on the
//! open project, only after the user accepts what it will do.
use super::script_action::TEST_PICK;
use super::tests::{click_pt, frame_keys, galley_at, headless_app, label_center};
use super::*;
use crate::mcp::script_cli::{execute, Cli, InProcess};
use crate::mcp::testkit::structured;
use eframe::App as _;
use serde_json::json;
use std::time::{Duration, Instant};

/// Sets the volume of tracks 1 to 3.
const THREE: &str = r#"{"slscript":1,"mode":"write","name":"levels"}
{"for":"t","range":[0,3]}
{"call":"mixer.set","args":{"track":"$t","control":"vol","value":77}}
{"end":true}
{"call":"mixer.get","args":{"track":2},"expect":[{"path":"vol","eq":77}]}
"#;

struct Rig {
    app: App,
    ctx: egui::Context,
    dir: PathBuf,
}

impl Rig {
    fn new(tag: &str) -> Rig {
        let mut app = headless_app(tag);
        app.short_keys[MidiAction::idx(MidiAction::RunScript)] = Some(KeyBind::bare(egui::Key::J));
        let dir = std::env::temp_dir().join(format!("slooper-{tag}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut r = Rig { app, ctx: egui::Context::default(), dir };
        frame_keys(&mut r.app, &r.ctx, vec![]); // layout
        r
    }

    fn press(&mut self, key: egui::Key) {
        let ev = |pressed| egui::Event::Key {
            key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE,
        };
        frame_keys(&mut self.app, &self.ctx, vec![ev(true)]);
        frame_keys(&mut self.app, &self.ctx, vec![ev(false)]);
    }

    /// The action's key, with `text` as the file the dialog returns.
    fn pick(&mut self, text: &str) {
        let path = self.dir.join("t.slscript");
        std::fs::write(&path, text).unwrap();
        TEST_PICK.set(Some(path));
        self.press(egui::Key::J);
        frame_keys(&mut self.app, &self.ctx, vec![]);
    }

    fn click(&mut self, label: &str) {
        let at = label_center(&mut self.app, &self.ctx, label).unwrap_or_else(|| panic!("no {label:?} on screen"));
        click_pt(&mut self.app, &self.ctx, at);
    }

    /// One tick of the real frame loop.
    fn tick(&mut self) {
        let mut f = eframe::Frame::_new_kittest();
        self.app.logic(&self.ctx, &mut f);
        std::thread::sleep(Duration::from_millis(2));
    }

    fn finish(&mut self) {
        let t0 = Instant::now();
        while self.app.script_running() {
            assert!(t0.elapsed() < Duration::from_secs(30), "the script never ended: {}", self.app.status);
            self.tick();
        }
    }

    fn vols(&mut self) -> Vec<i64> {
        (0..3).map(|t| structured(&mut self.app, "mixer.get", json!({"track": t}))["vol"].as_i64().unwrap()).collect()
    }

    fn asked(&self) -> &str {
        self.app.pending_confirm.as_ref().map_or("", |p| &p.ask.body)
    }
}

#[test]
fn v3580_the_action_asks_then_runs_one_call_per_frame_without_mcp() {
    let mut r = Rig::new("v3580run");
    let before = r.vols();
    assert!(!before.contains(&77));
    r.pick(THREE);
    assert_eq!(
        r.asked(),
        "\u{201c}levels\u{201d} (t.slscript)\nIt makes 4 calls: mixer.set (3), mixer.get.\n\
         It can change the project and your settings, and write files. Undo may not cover every change."
    );
    assert!(galley_at(&mut r.app, &r.ctx, "mixer.set (3)").is_some(), "the plan is on screen");
    for _ in 0..5 {
        r.tick();
    }
    assert!(!r.app.script_running() && r.vols() == before, "nothing runs before the answer");

    r.click("Run");
    assert!(r.app.script_running(), "{}", r.app.status);
    // Each frame does one call at most, so a long script never holds the window.
    let mut last = before.clone();
    while r.app.script_running() {
        r.tick();
        let now = r.vols();
        assert!(now.iter().zip(&last).filter(|(a, b)| a != b).count() <= 1, "{last:?} -> {now:?}");
        last = now;
    }
    assert_eq!(last, [77, 77, 77]);
    assert_eq!(r.app.status, "t.slscript finished: 4 steps");
    assert!(!r.app.mcp_enabled && !r.app.mcp.as_ref().unwrap().is_running(), "MCP stays off");
}

#[test]
fn v3580_cancel_and_escape_run_nothing() {
    let mut r = Rig::new("v3580cancel");
    let before = r.vols();
    for esc in [false, true] {
        r.pick(THREE);
        assert!(!r.asked().is_empty());
        if esc {
            r.press(egui::Key::Escape);
        } else {
            r.click("Cancel");
        }
        assert!(r.app.pending_confirm.is_none() && !r.app.script_running());
        assert_eq!(r.app.status, "script not run \u{2014} nothing changed");
        assert_eq!(r.vols(), before);
    }
    // No file chosen: nothing at all.
    r.press(egui::Key::J);
    assert!(r.app.pending_confirm.is_none() && !r.app.script_running());
}

/// What runs is what the question described, not what the file says by then.
#[test]
fn v3580_an_edit_after_the_question_does_not_run() {
    let mut r = Rig::new("v3580edit");
    r.pick(THREE);
    std::fs::write(r.dir.join("t.slscript"), THREE.replace("77", "50")).unwrap();
    r.click("Run");
    r.finish();
    assert_eq!(r.vols(), [77, 77, 77], "{}", r.app.status);
}

#[test]
fn v3580_a_script_that_cannot_run_is_refused_before_the_question() {
    let mut r = Rig::new("v3580bad");
    let before = r.vols();
    let typo = THREE.replace("mixer.get", "mixer.gte");
    let over = THREE.replace("\"write\"", "\"read\"");
    let unlatch = r#"{"slscript":1,"mode":"write"}
{"call":"settings.set","args":{"name":"mcp_read_only","value":false}}"#;
    for (text, want) in [
        (typo.as_str(), "error: t.slscript:5: unknown tool `mixer.gte`"),
        (over.as_str(), "error: t.slscript:3: `mixer.set` is a write tool but the script header declares mode \"read\""),
        (unlatch, "error: t.slscript:2: a script may not change `mcp_read_only`"),
        ("not a script", "error: t.slscript:1: "),
    ] {
        r.pick(text);
        assert!(r.app.status.starts_with(want), "{want}: {}", r.app.status);
        assert!(r.app.pending_confirm.is_none() && !r.app.script_running());
        // The same words as the command line.
        let cli = Cli { dry_run: true, ..Cli::new("t.slscript".into()) };
        let tools = r.app.mcp_tools.clone();
        assert_eq!(format!("{}\n", r.app.status), execute(&cli, text, &tools, &mut InProcess(&mut r.app)).stderr);
    }
    TEST_PICK.set(Some(r.dir.join("gone.slscript")));
    r.press(egui::Key::J);
    assert!(r.app.status.starts_with("error: gone.slscript: cannot read script: "), "{}", r.app.status);
    assert_eq!(r.vols(), before);
}

#[test]
fn v3580_read_only_refuses_a_writing_script_before_and_during_the_run() {
    let mut r = Rig::new("v3580latch");
    let before = r.vols();
    r.app.mcp_read_only = true;
    r.pick(THREE);
    assert!(r.app.status.contains("read-only latch is on"), "{}", r.app.status);
    assert!(r.app.pending_confirm.is_none());
    // A reading script still runs.
    r.pick("{\"slscript\":1,\"mode\":\"read\"}\n{\"call\":\"mixer.get\",\"args\":{\"track\":0}}\n");
    assert_eq!(r.asked(), "t.slscript\nIt makes 1 call: mixer.get.\nIt only reads. Nothing changes.");
    r.click("Run");
    r.finish();
    assert_eq!(r.app.status, "t.slscript finished: 1 step");

    // Ticked after the question: the first write is refused.
    r.app.mcp_read_only = false;
    r.pick(THREE);
    r.app.mcp_read_only = true;
    r.click("Run");
    r.finish();
    assert!(r.app.status.starts_with("error: t.slscript:3: mixer.set: jsonrpc"), "{}", r.app.status);
    assert_eq!(r.vols(), before);
}

#[test]
fn v3580_a_failure_stops_the_script_in_the_words_of_the_command_line() {
    let last = "{\"call\":\"mixer.set\",\"args\":{\"track\":0,\"control\":\"vol\",\"value\":10}}\n";
    let text = THREE.replace("\"eq\":77", "\"eq\":78") + last;
    let mut twin = headless_app("v3580twin");
    let tools = twin.mcp_tools.clone();
    let cli = execute(&Cli::new("t.slscript".into()), &text, &tools, &mut InProcess(&mut twin));
    assert_eq!(cli.exit, 6, "{}", cli.stderr);

    let mut r = Rig::new("v3580fail");
    r.pick(&text);
    r.click("Run");
    r.finish();
    assert_eq!(format!("{}\n", r.app.status), cli.stderr);
    assert!(r.app.status.starts_with("error: t.slscript:5: "), "{}", r.app.status);
    assert_eq!(r.vols(), [77, 77, 77], "the step after the failure did not run");
}

/// The question is the consent, so it says when a script can delete, and how
/// much a loop over a live list can do.
#[test]
fn v3580_the_question_says_what_the_script_can_do() {
    let mut r = Rig::new("v3580ask");
    r.pick(
        r#"{"slscript":1,"mode":"destructive"}
{"call":"mixer.list","as":"m"}
{"for":"t","in":"$m.tracks","max":64}
{"call":"clips.delete","args":{"track":"$t.track","lane":0,"index":0},"optional":true}
{"end":true}"#,
    );
    assert_eq!(
        r.asked(),
        "t.slscript\nIt makes up to 65 calls: mixer.list, clips.delete.\n\
         It can delete or replace things, such as clips or the whole project. Undo may not cover every change.",
        "{}",
        r.app.status
    );
    r.click("Run");
    r.finish();
    assert!(r.app.status.contains(" finished: "), "destructive was accepted: {}", r.app.status);
}

#[test]
fn v3580_the_action_again_stops_the_script() {
    let mut r = Rig::new("v3580stop");
    let before = r.vols();
    r.pick(THREE);
    r.click("Run");
    let t0 = Instant::now();
    while r.vols() == before {
        assert!(t0.elapsed() < Duration::from_secs(30), "{}", r.app.status);
        r.tick();
    }
    r.press(egui::Key::J);
    assert!(!r.app.script_running());
    assert_eq!(r.app.status, "stopped t.slscript: what it already changed stays");
    for _ in 0..20 {
        r.tick();
    }
    assert_eq!(r.vols(), [77, before[1], before[2]], "no call runs after the stop");
}

const WAIT: &str = r#"{"slscript":1,"mode":"read"}
{"poll":"mixer.get","args":{"track":0},"until":[{"path":"vol","eq":1}],"every_ms":300,"max":2}
"#;

/// A `poll` waits on the script's thread; the window keeps drawing.
#[test]
fn v3580_a_waiting_script_does_not_hold_the_frame_loop() {
    let mut r = Rig::new("v3580wait");
    r.pick(WAIT);
    r.click("Run");
    let t0 = Instant::now();
    let mut frames = 0;
    while r.app.script_running() {
        r.tick();
        frames += 1;
    }
    assert!(t0.elapsed() >= Duration::from_millis(300), "two attempts, every_ms apart: {:?}", t0.elapsed());
    assert!(frames > 5, "{frames} frames while it waited");
    assert!(r.app.status.contains("condition never held within max=2"), "{}", r.app.status);
}

/// `every_ms` was parsed and then ignored by `--run-script`.
#[test]
fn v3580_the_command_line_waits_between_poll_attempts() {
    let mut app = headless_app("v3580cli");
    let tools = app.mcp_tools.clone();
    let t0 = Instant::now();
    let out = execute(&Cli::new("t.slscript".into()), WAIT, &tools, &mut InProcess(&mut app));
    assert_eq!(out.exit, 6, "{}", out.stderr);
    assert!(t0.elapsed() >= Duration::from_millis(300), "{:?}", t0.elapsed());
}

#[test]
fn v3580_the_palette_runs_and_stops_a_script() {
    fn choose(r: &mut Rig, row: &str) {
        r.app.palette = Some(("script".into(), 0));
        frame_keys(&mut r.app, &r.ctx, vec![]);
        assert!(galley_at(&mut r.app, &r.ctx, row).is_some(), "{row}");
        r.press(egui::Key::Enter);
    }
    let mut r = Rig::new("v3580pal");
    let path = r.dir.join("t.slscript");
    std::fs::write(&path, WAIT).unwrap();
    TEST_PICK.set(Some(path));
    choose(&mut r, "run script file\u{2026}");
    r.click("Run");
    assert!(r.app.script_running(), "{}", r.app.status);
    choose(&mut r, "stop script");
    assert!(!r.app.script_running());
}

/// Nothing but the accepted question starts a script, and the new slot is
/// appended: keys saved before it stay where they were.
#[test]
fn v3580_one_way_to_start_and_an_appended_slot() {
    let prod = &ui_source::ui_src()[..ui_source::ui_src().find("\nmod tests").unwrap()];
    assert_eq!(prod.matches(".start_script(").count(), 1);
    assert!(prod.contains("ConfirmEffect::RunScript(job) => app.start_script(job),"));
    assert_eq!(include_str!("script_action.rs").matches("ScriptRun::start(").count(), 1);

    assert_eq!(MidiAction::idx(MidiAction::RunScript), 117);
    assert_eq!(SHORTCUT_DEFAULTS[117], None, "no default key");
    let old: Vec<Option<usize>> = (0..117).map(Some).collect();
    let new = crate::midi::migrate_shortcuts(&old);
    assert_eq!((&new[..117], new[117]), (&old[..], None));
}
