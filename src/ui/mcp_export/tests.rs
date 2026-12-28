//! v293/MCP-09 pins — `export.render` / `export.status` (card t_48c356ad).
//!
//! Pins drive the REAL dispatcher (`rpc::dispatch`, the v107 contract) and
//! read back through `export.status` (observed-then-ack). The render itself
//! runs on the production `slooper-export` worker thread against the real
//! engine snapshot (NULL audio: the engine is real, the RT thread never
//! runs — exactly the v212 export pins' setup). Requirement -> pin map:
//! ~/.hermes/cache/scratch/slooper-v293/REQUIREMENTS.md.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::arrange::Clip;
use crate::assets::Asset;
use crate::mcp::testkit::{call, is_error, structured};
use crate::ui::{App, headless_app};

/// One impulse asset (id 0) + clips at pos 1200*k on `tracks`.
fn setup(app: &mut App, tracks: &[usize]) {
    app.sample_rate = 48_000;
    app.assets.clear();
    let mut d = vec![0.0f32; 2400];
    d[0] = 1.0;
    app.assets.push(Asset::audio(
        0,
        "tick".into(),
        std::path::PathBuf::from("tick.wav"),
        Arc::from(d),
        false,
    ));
    for (k, &t) in tracks.iter().enumerate() {
        app.arr.tracks[t].lanes[0].clips.push(Clip::new(0, 1200 * k as u64));
    }
}

fn out_dir(tag: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("sp-v293-{tag}")).join("out");
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

/// Poll `export.status` until it leaves `rendering` (10 s bound).
fn poll_done(app: &mut App) -> Value {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let s = structured(app, "export.status", json!({}));
        if s["state"] != json!("rendering") || std::time::Instant::now() > deadline {
            return s;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn wav_samples(path: &std::path::Path) -> Vec<f32> {
    let bytes = std::fs::read(path).expect("wav bytes");
    bytes[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|w| i16::from_le_bytes([w[0], w[1]]) as f32 / 32767.0)
        .collect()
}

fn flags(app: &App) -> (bool, bool, bool, usize, String, usize) {
    (
        app.export_sel,
        app.export_whole,
        app.export_tracks,
        app.export_fmt,
        app.export_path.clone(),
        app.selected,
    )
}

// ── E1 registration ───────────────────────────────────────────────────────

#[test]
fn v293_export_table_registered() {
    let rows: Vec<(&str, bool, bool)> = crate::mcp::tools::table()
        .iter()
        .map(|t| (t.name, t.read, t.destructive))
        .collect();
    for (name, read, destr) in [("export.render", false, false), ("export.status", true, false)] {
        let hit = rows.iter().find(|(n, ..)| *n == name);
        assert!(hit.is_some(), "{name} must be registered (v293)");
        let (_, r, d) = hit.unwrap();
        assert_eq!((*r, *d), (read, destr), "{name}: readOnly/destructive flags");
    }
}

// ── E2 whole scope: ack `rendering`, poll to done ─────────────────────────

#[test]
fn v293_export_whole_async_ack_then_poll_done() {
    let mut app = headless_app("v293whole");
    let out = out_dir("whole");
    setup(&mut app, &[0, 2]);
    let idle = structured(&mut app, "export.status", json!({}));
    assert_eq!(idle["state"], json!("idle"), "nothing started yet: {idle}");

    // `path` without the extension: the seam corrects it for the format.
    let dest = out.join("mix");
    let ack = structured(
        &mut app,
        "export.render",
        json!({"scope": "whole", "format": "wav", "path": dest.to_string_lossy()}),
    );
    assert_eq!(ack["state"], json!("rendering"), "ack is the async state: {ack}");
    assert_eq!(ack["job"], json!(1));
    assert_eq!(ack["poll"], json!("export.status"));
    assert!(app.status.starts_with("MCP: export started") || app.status.contains("exporting"), "{}", app.status);

    let done = poll_done(&mut app);
    assert_eq!(done["state"], json!("done"), "{done}");
    assert_eq!(done["ok"], json!(true), "render succeeded: {done}");
    assert_eq!(done["job"], json!(1), "same job id as the ack");
    let file = out.join("mix.wav");
    assert!(file.exists(), "extension appended for the format: {done}");
    let on_disk = std::fs::metadata(&file).unwrap().len();
    assert_eq!(done["bytes"], json!(on_disk), "bytes are the OBSERVED size on disk");
    assert!(done["message"].as_str().unwrap().starts_with("exported"), "{done}");
    // The mix really holds the impulses (clips at 0 and 1200).
    let s = wav_samples(&file);
    assert!((s[0] - 1.0).abs() < 0.02 && (s[1200] - 1.0).abs() < 0.02, "both impulses rendered");
    // The window's own state followed the call (one seam).
    assert!(app.export_whole && !app.export_sel && !app.export_tracks);
}

// ── E3 tracks scope: one file per sounding track ──────────────────────────

#[test]
fn v293_export_tracks_one_file_per_sounding_track() {
    let mut app = headless_app("v293tracks");
    let out = out_dir("tracks");
    setup(&mut app, &[0, 2, 15]);
    structured(&mut app, "export.render", json!({"scope": "tracks", "path": out.to_string_lossy()}));
    let done = poll_done(&mut app);
    assert_eq!(done["ok"], json!(true), "{done}");
    assert!(
        done["message"].as_str().unwrap().contains("exported 3 track(s)"),
        "the v212 echo shape rides through: {done}"
    );
    let mut names: Vec<String> = std::fs::read_dir(&out)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["track-1.wav", "track-16.wav", "track-3.wav"], "v212 naming law");
    assert!(app.export_tracks && !app.export_whole && !app.export_sel);
    assert!(done.get("bytes").is_none(), "a folder target has no single size");
}

// ── E4 track scope ────────────────────────────────────────────────────────

#[test]
fn v293_export_track_scope_selects_and_renders_only_it() {
    let mut app = headless_app("v293track");
    let out = out_dir("track");
    setup(&mut app, &[0, 3]); // impulse at 0 on track 0, at 1200 on track 3
    let dest = out.join("solo.wav");
    structured(
        &mut app,
        "export.render",
        json!({"scope": "track", "track": 3, "path": dest.to_string_lossy()}),
    );
    // The Track-N radio's exact state: SELECTED track + neither bool.
    assert_eq!(app.selected, 3, "the track radio selects the track");
    assert!(!app.export_sel && !app.export_whole && !app.export_tracks);
    let done = poll_done(&mut app);
    assert_eq!(done["ok"], json!(true), "{done}");
    let s = wav_samples(&dest);
    assert!((s[1200] - 1.0).abs() < 0.02, "track 3's impulse is there");
    assert!(s[0].abs() < 0.02, "track 0's impulse is NOT (single-track render)");
}

// ── E5 selection scope ────────────────────────────────────────────────────

#[test]
fn v293_export_selection_scope_renders_addressed_clips() {
    let mut app = headless_app("v293sel");
    let out = out_dir("sel");
    setup(&mut app, &[0, 1, 2]); // impulses at 0 / 1200 / 2400
    let dest = out.join("sel.wav");
    structured(
        &mut app,
        "export.render",
        json!({"scope": "selection", "clips": [{"track": 1, "lane": 0, "index": 0}], "path": dest.to_string_lossy()}),
    );
    assert_eq!(app.sel_clips, vec![(1, 0, 0)], "the grid selection became exactly the addressed clips");
    assert!(app.export_sel && !app.export_whole && !app.export_tracks);
    let done = poll_done(&mut app);
    assert_eq!(done["ok"], json!(true), "{done}");
    let s = wav_samples(&dest);
    let peak = s.iter().cloned().fold(0.0f32, |a, b| a.max(b.abs()));
    assert!(peak > 0.5, "the selected clip rendered");
    let hits = s.iter().filter(|v| v.abs() > 0.5).count();
    assert_eq!(hits, 1, "only ONE impulse (the unselected clips are not in the render)");
}

// ── E6 refusals ───────────────────────────────────────────────────────────

#[test]
fn v293_export_refusals_are_atomic() {
    let mut app = headless_app("v293refuse");
    let out = out_dir("refuse");
    setup(&mut app, &[0]);
    let before = flags(&app);
    let p = out.join("x.wav").to_string_lossy().into_owned();
    for (what, args, kind) in [
        ("bad scope", json!({"scope": "everything", "path": p}), "invalid_params"),
        ("bad format", json!({"format": "aac", "path": p}), "invalid_params"),
        ("track missing", json!({"scope": "track", "path": p}), "invalid_params"),
        ("track out of range", json!({"scope": "track", "track": 99, "path": p}), "out_of_range"),
        ("selection without clips", json!({"scope": "selection", "path": p}), "invalid_params"),
        (
            "selection stale clip",
            json!({"scope": "selection", "clips": [{"track": 0, "lane": 0, "index": 5}], "path": p}),
            "not_found",
        ),
        ("overwrite not a bool", json!({"overwrite": "yes", "path": p}), "invalid_params"),
    ] {
        let e = is_error(&mut app, "export.render", args);
        assert_eq!(e["error"], json!(kind), "{what}: {e}");
    }
    assert_eq!(flags(&app), before, "refusals touched NO export field");
    assert!(app.sel_clips.is_empty(), "nor the selection");
    let s = structured(&mut app, "export.status", json!({}));
    assert_eq!(s["state"], json!("idle"), "no job was started: {s}");
}

#[test]
fn v293_export_overwrite_gate() {
    let mut app = headless_app("v293over");
    let out = out_dir("over");
    setup(&mut app, &[0]);
    let dest = out.join("keep.wav");
    std::fs::write(&dest, b"precious").unwrap();
    let e = is_error(&mut app, "export.render", json!({"path": dest.to_string_lossy()}));
    assert_eq!(e["error"], json!("invalid_params"));
    assert!(e["message"].as_str().unwrap().contains("overwrite:true"), "self-documenting: {e}");
    assert_eq!(std::fs::read(&dest).unwrap(), b"precious", "the file is untouched");
    assert_eq!(structured(&mut app, "export.status", json!({}))["state"], json!("idle"));
    // Explicit yes replaces it.
    structured(&mut app, "export.render", json!({"path": dest.to_string_lossy(), "overwrite": true}));
    let done = poll_done(&mut app);
    assert_eq!(done["ok"], json!(true), "{done}");
    assert_ne!(std::fs::read(&dest).unwrap(), b"precious", "overwritten");
    // The tracks scope checks its per-track targets the same way.
    let dir = out_dir("over2");
    std::fs::write(dir.join("track-1.wav"), b"mine").unwrap();
    let e = is_error(&mut app, "export.render", json!({"scope": "tracks", "path": dir.to_string_lossy()}));
    assert!(e["message"].as_str().unwrap().contains("already exists"), "{e}");
    assert_eq!(std::fs::read(dir.join("track-1.wav")).unwrap(), b"mine");
}

#[test]
fn v1199_export_tracks_respects_existing_dotted_folder() {
    let mut app = headless_app("v1199write");
    let out = out_dir("v1199write");
    let folder = out.join("take.1");
    std::fs::create_dir(&folder).unwrap();
    setup(&mut app, &[0]);

    // Bypass the MCP precheck so this pin detects the writer's routing alone.
    structured(&mut app, "export.render", json!({
        "scope": "tracks", "path": folder.to_string_lossy(), "overwrite": true,
    }));
    let done = poll_done(&mut app);
    assert_eq!(done["ok"], json!(true), "{done}");
    assert!(folder.join("track-1.wav").is_file(), "expected output inside take.1: {done}");
    assert!(!out.join("track-1.wav").exists(), "no output beside take.1");
}

#[test]
fn v1199_export_tracks_prechecks_only_the_dotted_folder() {
    let mut app = headless_app("v1199check");
    let out = out_dir("v1199check");
    let folder = out.join("take.1");
    std::fs::create_dir(&folder).unwrap();
    let sibling = out.join("track-1.wav");
    std::fs::write(&sibling, b"outside target").unwrap();
    setup(&mut app, &[0]);
    let args = json!({"scope": "tracks", "path": folder.to_string_lossy()});

    // A collision outside the destination cannot block export.
    structured(&mut app, "export.render", args.clone());
    let done = poll_done(&mut app);
    assert_eq!(done["ok"], json!(true), "{done}");
    assert_eq!(std::fs::read(&sibling).unwrap(), b"outside target");
    std::fs::remove_file(sibling).unwrap();

    // Only the file inside the destination can cause this refusal.
    let target = folder.join("track-1.wav");
    std::fs::write(&target, b"inside target").unwrap();
    let e = is_error(&mut app, "export.render", args);
    let msg = e["message"].as_str().unwrap();
    assert!(msg.contains("already exists") && msg.contains(target.to_str().unwrap()), "{e}");
    assert_eq!(std::fs::read(&target).unwrap(), b"inside target");
}

#[test]
fn v1199_export_typed_filename_preserves_scope_semantics() {
    let mut app = headless_app("v1199typed");
    let out = out_dir("v1199typed");
    let typed = out.join("mix.wav");
    let path = typed.to_string_lossy();
    setup(&mut app, &[0]);

    let batch = json!({"scope": "tracks", "path": path});
    structured(&mut app, "export.render", batch.clone());
    let done = poll_done(&mut app);
    assert_eq!(done["ok"], json!(true), "{done}");
    let track = std::fs::read(out.join("track-1.wav")).unwrap();
    assert!(!typed.exists(), "batch uses mix.wav as a parent-folder hint");
    let e = is_error(&mut app, "export.render", batch);
    assert!(e["message"].as_str().unwrap().contains("already exists"), "{e}");

    structured(&mut app, "export.render", json!({"scope": "whole", "path": path}));
    let done = poll_done(&mut app);
    assert_eq!(done["ok"], json!(true), "{done}");
    assert!(typed.is_file(), "single-file scope writes mix.wav");
    assert_eq!(std::fs::read(out.join("track-1.wav")).unwrap(), track);
}

#[test]
fn v293_export_busy_while_rendering() {
    let mut app = headless_app("v293busy");
    let out = out_dir("busy");
    setup(&mut app, &[0]);
    // A job in flight (the state the seams set when a worker starts).
    app.begin_export_job("pretend.wav".into());
    let e = is_error(&mut app, "export.render", json!({"path": out.join("b.wav").to_string_lossy()}));
    assert_eq!(e["error"], json!("busy"), "{e}");
    assert!(!out.join("b.wav").exists(), "no second worker ran");
    let s = structured(&mut app, "export.status", json!({}));
    assert_eq!(s["state"], json!("rendering"), "{s}");
    assert_eq!(s["target"], json!("pretend.wav"));
    // The worker's completion line settles it (the real channel).
    app.export_tx.send("exported mix \u{b7} pretend.wav \u{b7} 0.1 s".into()).unwrap();
    let s = structured(&mut app, "export.status", json!({}));
    assert_eq!(s["state"], json!("done"), "{s}");
    assert_eq!(s["ok"], json!(true));
    // A failed render reports ok=false with the worker's error.
    app.begin_export_job("bad.wav".into());
    app.export_tx.send("export: no clips placed in any track".into()).unwrap();
    let s = structured(&mut app, "export.status", json!({}));
    assert_eq!((s["state"].clone(), s["ok"].clone()), (json!("done"), json!(false)), "{s}");
    assert!(s["message"].as_str().unwrap().contains("no clips"), "{s}");
}

// ── E7 GUI button job is visible ──────────────────────────────────────────

#[test]
fn v293_export_gui_button_job_visible_to_status() {
    let mut app = headless_app("v293gui");
    let out = out_dir("gui");
    setup(&mut app, &[0]);
    // The EXPORT window's own state + its own button body.
    app.export_sel = false;
    app.export_whole = true;
    app.export_tracks = false;
    app.export_path = out.join("gui.wav").to_string_lossy().into_owned();
    app.do_export();
    let s = structured(&mut app, "export.status", json!({}));
    assert!(matches!(s["state"].as_str(), Some("rendering") | Some("done")), "{s}");
    let done = poll_done(&mut app);
    assert_eq!(done["ok"], json!(true), "{done}");
    assert_eq!(done["job"], json!(1), "the GUI export is job 1");
    // An agent export after it is job 2 — ids only grow.
    structured(&mut app, "export.render", json!({"path": out.join("agent.wav").to_string_lossy()}));
    let done = poll_done(&mut app);
    assert_eq!(done["job"], json!(2), "{done}");
}

// ── E8 latch ──────────────────────────────────────────────────────────────

#[test]
fn v293_export_read_only_latch() {
    let mut app = headless_app("v293latch");
    let out = out_dir("latch");
    setup(&mut app, &[0]);
    app.mcp_read_only = true;
    let r = call(&mut app, "export.render", json!({"path": out.join("l.wav").to_string_lossy()}));
    assert_eq!(r["error"]["code"], -32003, "render refused while latched: {r}");
    assert!(!out.join("l.wav").exists());
    let s = structured(&mut app, "export.status", json!({}));
    assert_eq!(s["state"], json!("idle"), "status survives the latch");
    app.mcp_read_only = false;
    structured(&mut app, "export.render", json!({"path": out.join("l.wav").to_string_lossy()}));
    assert_eq!(poll_done(&mut app)["ok"], json!(true), "hot unlatch");
}

// ── E9 seam discipline ────────────────────────────────────────────────────

fn active_lines(src: &str) -> Vec<&str> {
    src.lines().filter(|l| !l.trim_start().starts_with("//")).collect()
}

#[test]
fn v293_export_module_rides_do_export_seam() {
    let src = include_str!("../mcp_export.rs");
    let prod = src.split("#[cfg(test)]").next().unwrap();
    let active = active_lines(prod).join("\n");
    for bad in [
        concat!("render", "_project("),
        concat!("render", "_track("),
        concat!("render", "_selection("),
        concat!("audio_io::", "export("),
        concat!("thread::", "Builder"),
        concat!("thread::", "spawn"),
    ] {
        assert!(!active.contains(bad), "mcp_export must not render itself, found `{bad}`");
    }
    assert!(active.contains(concat!("app.do_", "export()")), "must call the window's body");
    assert!(active.contains(concat!("app.select_track", "_plain(")), "the Track radio's selection seam");
    // do_export / do_export_tracks both mark the job (the status seam) — exactly once each.
    let ui = include_str!("../../ui.rs");
    let ui_prod = ui.split("\nmod tests").next().unwrap();
    let ui_active = active_lines(ui_prod).join("\n");
    assert_eq!(
        ui_active.matches(concat!("self.begin_export", "_job(label.clone())")).count(),
        2,
        "both worker-spawning seams register the job"
    );
}
