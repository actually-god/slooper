//! v3020 (card t_646ef887): the global auto-crossfade preferences.
//!
//! `auto_xf` (on/off) and `auto_xf_curve` (a built-in `XfCurve` name) live in
//! config.json. The pins go through the real save path and a second
//! `App::new`, and read the settings by name, as the file stores them.
use super::*;
use crate::mcp::testkit::{is_error, structured};
use serde_json::{json, Value};

/// The pair as the running app would save it.
fn v3020_prefs(app: &App) -> (Value, Value) {
    let tree = serde_json::to_value(app.config_snapshot()).unwrap();
    (tree["auto_xf"].clone(), tree["auto_xf_curve"].clone())
}

fn v3020_set(app: &mut App, name: &str, value: Value) {
    let ack = structured(app, "settings.set", json!({"name": name, "value": value}));
    assert_eq!(ack["requires_restart"], false, "{name} applies at once");
    assert_eq!(ack["value"], value, "{name} reads back");
}

/// Start the app again on the config the last one left behind.
fn v3020_restart() -> App {
    let mut app = App::new(Backend::start());
    app.drain_events();
    app
}

/// Write `raw` as the tag's config.json and start the app on it.
fn v3020_boot_with(tag: &str, raw: &str) -> App {
    drop(headless_app(tag));
    std::fs::write(crate::config::Config::path(), raw).unwrap();
    v3020_restart()
}

#[test]
fn v3020_absent_prefs_mean_on_with_root() {
    // No config file at all, then a file from before these settings.
    drop(headless_app("v3020none"));
    // The test app starts from a config file of its own.
    let path = crate::config::Config::path();
    let _ = std::fs::remove_file(&path);
    assert!(!path.exists());
    let app = v3020_restart();
    assert_eq!(v3020_prefs(&app), (json!(true), json!("root")), "no config file");
    let app = v3020_boot_with("v3020old", r#"{"metro_bpm": 97}"#);
    assert_eq!(app.config_snapshot().metro_bpm, 97, "the old file was read");
    assert_eq!(v3020_prefs(&app), (json!(true), json!("root")), "older config file");
}

#[test]
fn v3020_off_and_every_curve_survive_a_restart() {
    let mut app = headless_app("v3020keep");
    for curve in ["linear", "sine", "cosine", "expin", "expout", "log", "root"] {
        for on in [false, true] {
            v3020_set(&mut app, "auto_xf_curve", json!(curve));
            v3020_set(&mut app, "auto_xf", json!(on));
            app = v3020_restart();
            // The curve outlives being switched off, so switching back on
            // returns to it.
            assert_eq!(v3020_prefs(&app), (json!(on), json!(curve)));
        }
    }
}

#[test]
fn v3020_unusable_curve_falls_back_to_root_alone() {
    // A curve from a newer build, a per-track custom curve or a wrong type
    // must not cost the user the rest of the file.
    for bad in [r#""wobble""#, r#""custom""#, "3", "null", "[]"] {
        let raw = format!(r#"{{"auto_xf": false, "auto_xf_curve": {bad}, "metro_bpm": 97}}"#);
        let app = v3020_boot_with("v3020bad", &raw);
        assert_eq!(v3020_prefs(&app), (json!(false), json!("root")), "{bad}");
        assert_eq!(app.config_snapshot().metro_bpm, 97, "{bad}: other settings kept");
    }
    // A live write is told about the mistake instead.
    let mut app = headless_app("v3020rej");
    for bad in [json!("wobble"), json!("custom"), json!(3), json!(null)] {
        is_error(&mut app, "settings.set", json!({"name": "auto_xf_curve", "value": bad}));
    }
    assert_eq!(v3020_prefs(&app), (json!(true), json!("root")), "refusals change nothing");
}

#[test]
fn v3020_project_curves_ignore_the_global_prefs() {
    let mut app = headless_app("v3020proj");
    let picks = [(0u8, ""), (4, ""), (5, ""), (255, "soft hold")];
    for (t, (id, name)) in picks.iter().enumerate() {
        app.track_xf[t] = (*id, name.to_string());
    }
    app.do_save("v3020proj");
    let p = project::project_path(&app.projects_dir(), "v3020proj");
    // The same project as written before tracks stored a curve.
    let mut old: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    for tr in old["tracks"].as_array_mut().unwrap() {
        let tr = tr.as_object_mut().unwrap();
        assert!(tr.remove("clip_xf").is_some(), "the save stores a curve per track");
        tr.remove("clip_xf_global");
        tr.remove("clip_xf_name");
    }
    let p_old = p.with_file_name("v3020old.slooper");
    std::fs::write(&p_old, old.to_string()).unwrap();

    // v3290: nobody picked a curve in that file and it has no overlap.
    let global = crate::xfcurve::XF_GLOBAL_ID;
    for (on, curve) in [(true, "root"), (true, "cosine"), (false, "root")] {
        v3020_set(&mut app, "auto_xf", json!(on));
        v3020_set(&mut app, "auto_xf_curve", json!(curve));
        app.track_xf[..picks.len()].fill((2, String::new()));
        app.test_load_all(&p);
        for (t, (id, name)) in picks.iter().enumerate() {
            assert_eq!(app.track_xf[t], (*id, name.to_string()), "{on} {curve} track {t}");
            assert_eq!(app.backend.engine.clip_xf_at(t).id, *id, "{on} {curve} engine {t}");
        }
        app.test_load_all(&p_old);
        for (t, xf) in app.track_xf.iter().take(picks.len()).enumerate() {
            assert_eq!(xf.0, global, "{on} {curve} older project, track {t}");
        }
    }
}
