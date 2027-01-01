//! v3290 (card t_79199012): the global crossfade setting is what a real paste
//! sounds like, in the audio callback, in the exported file and after a merge.
//! Older projects keep the sound of overlaps they already had.
use super::tests::{clear_canvas, click_pt, frame, frame_keys, galley_at_last, headless_app, rmb};
use super::*;
use crate::mcp::testkit::structured;
use crate::xfcurve::{XfCurve, XF_GLOBAL_ID};
use egui::{Context, Event};
use serde_json::json;

const SR: u32 = 48_000;
const LEN: u64 = 20_000;
/// The pasted clip starts here, so the two share `[PASTE, LEN)`.
const PASTE: u64 = 12_000;

/// A flat clip on track 1 and a copy of it, pasted over its tail with the real
/// clipboard keys.
fn rig(tag: &str) -> (App, Context) {
    let mut app = headless_app(tag);
    let ctx = Context::default();
    app.sample_rate = SR;
    app.backend.engine.set_sample_rate(SR);
    clear_canvas(&mut app);
    (app.loop_tl, app.snap_on) = (false, false);
    app.backend.engine.set_loop_tl(false);
    app.assets.clear();
    // Two of them at full level still fit in a 16-bit file.
    let data: Arc<[f32]> = vec![0.25; LEN as usize].into();
    app.assets.push(Asset::audio(0, "flat".into(), PathBuf::from("flat.wav"), data, false));
    app.arr.insert(0, 0, Clip::new(0, 0));
    app.select_one((0, 0, 0));
    frame_keys(&mut app, &ctx, vec![Event::Copy]);
    app.last_click_track = Some(0);
    app.backend.engine.seek_to(PASTE);
    frame_keys(&mut app, &ctx, vec![Event::Paste("slooper".into())]);
    frame_keys(&mut app, &ctx, vec![]);
    let pasted = app.arr.tracks[0].lanes[1].clips[0];
    assert_eq!((pasted.pos, pasted.spill), (PASTE, true), "the paste overlaps");
    (app, ctx)
}

/// The project as an exported file, checked against the audio callback.
fn heard(app: &mut App) -> Vec<f32> {
    let dir = std::env::temp_dir().join("sp-uity-v3290out");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("mix.wav");
    (app.export_sel, app.export_whole, app.export_tracks) = (false, true, false);
    app.export_path = file.to_string_lossy().into_owned();
    app.do_export();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while matches!(app.export_job, ExportJob::Rendering { .. }) {
        assert!(std::time::Instant::now() < end, "export never finished");
        std::thread::sleep(std::time::Duration::from_millis(5));
        app.drain_events();
    }
    assert!(app.status.starts_with("exported"), "{}", app.status);
    let wav = std::fs::read(file).unwrap();
    let out: Vec<f32> =
        super::v2480_export_playhead_pins::pcm(&wav).iter().map(|s| *s as f32 / 32_768.0).collect();

    // No manager thread here, so hand the project to the engine directly.
    let e = app.backend.engine.clone();
    let assets = Arc::new(app.assets.iter().map(|a| a.data.clone()).collect());
    e.set_project(assets, Arc::new(app.arr.clone()), app.total_len());
    let mut block = crate::audio::test_output_pump(&e, 64);
    e.set_transport(true);
    block();
    block();
    e.seek_to(0);
    let played = (PASTE + LEN) as usize / 64;
    for (n, want) in out.as_chunks::<64>().0.iter().take(played).enumerate() {
        let (got, want) = (block(), want.iter().fold(0.0f32, |m, x| m.max(x.abs())));
        assert!((got - want).abs() < 2e-3, "block {n}: playback {got}, export {want}");
    }
    e.set_transport(false);
    out
}

/// What the shared stretch should sound like: `gains` at 0..1 through it.
fn expect(app: &mut App, what: &str, gains: impl Fn(f32) -> f32) -> Vec<f32> {
    let (out, level) = (heard(app), app.assets[0].data[0]);
    for s in [PASTE, PASTE + 1_000, PASTE + 4_000, PASTE + 6_500, LEN - 1] {
        let t = (s - PASTE) as f32 / (LEN - PASTE) as f32;
        let (got, want) = (out[s as usize], level * gains(t));
        assert!((got - want).abs() < 2e-3, "{what} at {t}: {got} for {want}");
    }
    for s in [PASTE - 1, LEN] {
        assert!((out[s as usize] - level).abs() < 1e-3, "{what}: full level outside");
    }
    out
}

#[test]
fn v3290_a_paste_crossfades_by_the_global_setting_everywhere() {
    let (mut app, _) = rig("v3290paste");
    let root = |t: f32| (1.0 - t).sqrt() + t.sqrt();
    let out = expect(&mut app, "default", root);
    structured(&mut app, "settings.set", json!({"name": "auto_xf_curve", "value": "linear"}));
    expect(&mut app, "linear", |_| 1.0);
    structured(&mut app, "settings.set", json!({"name": "auto_xf", "value": false}));
    expect(&mut app, "off", |_| 2.0);
    app.arr.tracks[0].lanes[0].clips[0].fade_out = LEN - PASTE;
    expect(&mut app, "off with a manual fade", |t| 2.0 - t);
    structured(&mut app, "settings.set", json!({"name": "auto_xf_curve", "value": "root"}));
    structured(&mut app, "settings.set", json!({"name": "auto_xf", "value": true}));
    expect(&mut app, "on with a manual fade", |t| (1.0 - t) * (1.0 - t).sqrt() + t.sqrt());
    app.arr.tracks[0].lanes[0].clips[0].fade_out = 0;

    // The choice is in the engine again after a restart.
    structured(&mut app, "settings.set", json!({"name": "auto_xf_curve", "value": "cosine"}));
    let (arr, asset) = (app.arr.clone(), app.assets.remove(0));
    app = App::new(Backend::start());
    app.sample_rate = SR;
    app.backend.engine.set_sample_rate(SR);
    app.backend.engine.set_loop_tl(false);
    (app.loop_tl, app.assets, app.arr) = (false, vec![asset], arr);
    expect(&mut app, "cosine after a restart", |_| 1.0);
    structured(&mut app, "settings.set", json!({"name": "auto_xf_curve", "value": "root"}));

    // Merging writes the crossfade into the new clip, and it is not faded again.
    app.sel_clips = vec![(0, 0, 0), (0, 1, 0)];
    app.merge_selection();
    assert_eq!(app.arr.tracks[0].lanes.iter().map(|l| l.clips.len()).sum::<usize>(), 1);
    let merged = expect(&mut app, "merged", root);
    assert!(out.iter().zip(&merged).all(|(a, b)| (a - b).abs() < 1e-3));
}

#[test]
fn v3290_track_menu_offers_the_global_setting_and_root() {
    let mut app = headless_app("v3290menu");
    let ctx = Context::default();
    clear_canvas(&mut app);
    app.show_master = false;
    frame(&mut app, &ctx, vec![]);
    app.toggle_mixer_view(); // the page with one column per track
    frame(&mut app, &ctx, vec![]);
    for (row, want) in [("root (equal power)", XfCurve::Root.id()), ("global setting (root)", XF_GLOBAL_ID)] {
        assert_ne!(app.track_xf[1].0, want, "{row} is a change");
        frame(&mut app, &ctx, vec![]);
        let head = app.mix_geom.head[1].center();
        rmb(&mut app, &ctx, head);
        for label in ["Clip crossfade", row] {
            let at = galley_at_last(&mut app, &ctx, label).unwrap_or_else(|| panic!("{label} paints"));
            click_pt(&mut app, &ctx, at.center());
            frame(&mut app, &ctx, vec![]);
        }
        assert_eq!(app.track_xf[1].0, want, "{row}");
        assert_eq!(app.backend.engine.clip_xf_at(1).id, want, "{row} reaches the engine");
    }
}

/// Files from before this setting say sine for every track. Only tracks whose
/// clips already crossfaded keep it.
#[test]
fn v3290_older_projects_keep_sine_only_where_it_was_heard() {
    let (mut app, _) = rig("v3290old");
    app.arr.insert(1, 0, Clip::new(0, 0));
    app.arr.insert(1, 0, Clip::new(0, PASTE)); // same lane: crossfaded before
    app.arr.insert(2, 0, Clip::new(0, 0));
    app.arr.insert(2, 0, Clip::new(0, LEN)); // touching
    app.track_xf[3] = (XfCurve::Log.id(), String::new());
    app.track_xf[4] = (XfCurve::Sine.id(), String::new());
    let ids = |app: &App| -> Vec<u8> {
        (0..5).map(|t| app.backend.engine.clip_xf_at(t).id).collect()
    };
    let wav = std::env::temp_dir().join("sp-uity-v3290old").join("flat.wav");
    let format = crate::audio_io::ExportFormat::Wav;
    crate::audio_io::export(&wav, SR, &app.assets[0].data, format).unwrap();
    app.assets[0].path = wav.clone();
    let pr = app.build_project("v3290old".into());
    let text = serde_json::to_string(&pr).unwrap();
    let dir = wav.parent().unwrap().to_path_buf();

    let (sine, log) = (XfCurve::Sine.id(), XfCurve::Log.id());
    let back: Project = serde_json::from_str(&text).unwrap();
    assert_eq!(back.tracks[0].clip_xf, sine, "what an older build plays");
    app.apply_load(&dir, &back, &LoadSel::all());
    assert_eq!(ids(&app), [XF_GLOBAL_ID, XF_GLOBAL_ID, XF_GLOBAL_ID, log, sine], "saved by this build");

    let mut old: serde_json::Value = serde_json::from_str(&text).unwrap();
    for tr in old["tracks"].as_array_mut().unwrap() {
        assert!(tr.as_object_mut().unwrap().remove("clip_xf_global").is_some());
    }
    let old: Project = serde_json::from_value(old).unwrap();
    let want = [XF_GLOBAL_ID, sine, XF_GLOBAL_ID, log, XF_GLOBAL_ID];
    app.apply_load(&dir, &old, &LoadSel::all());
    assert_eq!(ids(&app), want, "older file");

    // The sample is gone, so its overlaps cannot be measured: keep sine where
    // there could be one.
    std::fs::remove_file(&wav).unwrap();
    let mut lost = old.clone();
    lost.assets[0].file = "gone/flat.wav".into();
    app.apply_load(&dir, &lost, &LoadSel::all());
    assert!(app.assets[0].missing.is_some());
    assert_eq!(ids(&app)[1], sine, "missing sample");
}
