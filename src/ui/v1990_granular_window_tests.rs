// v1990 (card t_24644c25): the granular window is a normal synth window that
// also picks a rack sample. It has no sampler key map, and neither using it
// nor dropping files on it creates one. The sampler keeps its own window.

use super::v1093_native_synth_scroll_pins::{extent, run as v1990_run, Kind};

const V1990_KEY_MAP: &str = "KEY MAP";

fn v1990_inst(app: &App) -> Arc<crate::synth::Instance> {
    match app.track_synth_inst[0].as_deref() {
        Some(SynthHandle::Script(i)) => i.clone(),
        _ => panic!("track 1 plays a script synth: {}", app.status),
    }
}

/// `stem` on track 1 in a floating window tall enough for its whole body.
fn v1990_open(app: &mut App, ctx: &egui::Context, stem: &str) -> egui::Rect {
    app.set_track_synth_stem(0, stem);
    v1990_inst(app);
    app.show_mixer = false;
    app.show_master = false;
    app.open_synth_window(0);
    for _ in 0..3 {
        frame(app, ctx, vec![]);
    }
    let pos = app.dyn_wins.iter().position(|w| w.kind == DynKind::Synth(0)).expect("synth window");
    app.dyn_wins[pos].dock = [0, 1, 0];
    extent(app, ctx, 4 + pos, Kind::Synth, [420.0, 10.0, 1000.0, 830.0]);
    let [x, y, w, h] = app.dyn_rect(4 + pos).expect("float rect");
    egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
}

/// Text painted inside `win`, with its on-screen rect.
fn v1990_texts(app: &mut App, ctx: &egui::Context, win: egui::Rect) -> Vec<(String, egui::Rect)> {
    v1990_run(app, ctx, vec![])
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => {
                let r = t.galley.rect.translate(t.pos.to_vec2());
                (win.contains(r.center()) && s.clip_rect.contains(r.center()))
                    .then(|| (t.galley.text().trim().to_string(), r))
            }
            _ => None,
        })
        .collect()
}

fn v1990_wav(tag: &str, name: &str, step: f32) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sp-uity-{tag}")).join("samples");
    write_test_wav(&dir, name, 24_000, step)
}

/// Half a second of a held C4 from a fresh copy of track 1's synth, playing
/// the app's own assets.
fn v1990_render(app: &App) -> Vec<f32> {
    crate::synth::set_host_assets(Arc::new(app.assets.iter().map(|a| a.data.clone()).collect()), 48_000);
    let live = v1990_inst(app);
    let voice = live.spawn_fresh().expect("fresh copy");
    let mut params = [0.0f32; crate::synth::MAX_PARAMS];
    voice.read_params(&mut params);
    let mut out = vec![0.0f32; 24_000];
    // SAFETY: this test owns the instance.
    unsafe { voice.process_into(&mut [], &params) };
    voice.note_on(0, 60, 127);
    unsafe { voice.process_into(&mut out, &params) };
    out
}

fn v1990_loud(audio: &[f32]) -> bool {
    audio.iter().any(|x| x.abs() > 0.01)
}

#[test]
fn v1990_granular_window_has_gain_and_presets_but_no_key_map() {
    let mut app = headless_app("v1990win");
    let ctx = egui::Context::default();
    let win = v1990_open(&mut app, &ctx, "granular");
    let texts = v1990_texts(&mut app, &ctx, win);
    let find = |want: &str| texts.iter().find(|(t, _)| t == want).map(|(_, r)| *r);
    for want in ["user preset", "save", "defaults", "sample:", "gain", "grain ms", "window shape"] {
        assert!(find(want).is_some(), "granular must show {want:?}: {texts:?}");
    }
    assert!(!texts.iter().any(|(t, _)| t.contains(V1990_KEY_MAP)), "no key map: {texts:?}");
    assert!(!v56_texts(&mut app, &ctx).iter().any(|(t, _)| t.starts_with("DRUM KIT") || t == "kit preset"),
        "granular still has no drum kit section");
    assert!(app.sampler_maps[0].is_none(), "opening the window must not create a map");
    // The picker starts where the preset bar's controls do.
    let combo = texts.iter().find(|(t, _)| t.starts_with("#0")).expect("sample picker").1;
    let name = find("preset name").expect("preset name box");
    assert!((combo.left() - name.left()).abs() <= 6.0, "picker {combo:?} vs preset box {name:?}");

    // The gain slider is the real one: drag it to the bottom.
    let gain = find("gain").unwrap();
    let from = egui::pos2(win.left() + 60.0, gain.center().y);
    let to = egui::pos2(win.left() - 200.0, from.y);
    for ev in [
        vec![moved(from)],
        vec![btn(from, egui::PointerButton::Primary, true)],
        vec![moved(to)],
        vec![btn(to, egui::PointerButton::Primary, false)],
    ] {
        frame(&mut app, &ctx, ev);
    }
    assert_eq!(v1990_inst(&app).values()[1], 0.0, "the drag reached the gain setting");

    // Nothing is cut off sideways at the width the window opens with.
    let pos = app.dyn_wins.iter().position(|w| w.kind == DynKind::Synth(0)).unwrap();
    let e = extent(&mut app, &ctx, 4 + pos, Kind::Synth, [420.0, 10.0, SYNTH_WIN_DEF_W, SYNTH_WIN_DEF_H]);
    assert!(e.0.x <= e.1.x + 1.0, "content {:?} wider than the viewport {:?}", e.0, e.1);
}

#[test]
fn v1990_sampler_window_is_unchanged() {
    let mut app = headless_app("v1990smp");
    let ctx = egui::Context::default();
    let win = v1990_open(&mut app, &ctx, "sampler");
    let texts = v1990_texts(&mut app, &ctx, win);
    assert!(texts.iter().any(|(t, _)| t.contains(V1990_KEY_MAP)), "key map: {texts:?}");
    assert!(texts.iter().any(|(t, _)| t == "sample:"), "sample picker: {texts:?}");
    for gone in ["gain", "root note", "user preset", "kit preset"] {
        assert!(!texts.iter().any(|(t, _)| t == gone), "the sampler shows no {gone:?}");
    }
    assert!(app.sampler_maps[0].is_some(), "opening the sampler seeds its map");
    assert_eq!(app.sampler_editor_open(), Some(0));
}

#[test]
fn v1990_granular_sample_choices_never_make_a_map() {
    let tag = "v1990pick";
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    for (name, step) in [("one.wav", 0.05), ("two.wav", 0.11), ("three.wav", 0.23)] {
        let p = v1990_wav(tag, name, step);
        app.ensure_asset(&p).expect("decodes");
    }
    let win = v1990_open(&mut app, &ctx, "granular");
    let picked = |app: &App| v1990_inst(app).values()[0] as usize;

    // The picker.
    let texts = v1990_texts(&mut app, &ctx, win);
    let combo = texts.iter().find(|(t, _)| t.starts_with("#0")).expect("picker").1;
    click_pt(&mut app, &ctx, combo.center());
    frame(&mut app, &ctx, vec![]);
    let row = galley_at_last(&mut app, &ctx, "#1 two").expect("picker row");
    click_pt(&mut app, &ctx, row.center());
    assert_eq!(picked(&app), 1, "picked from the list: {}", app.status);

    // A rack row dragged onto the drop zone.
    for _ in 0..2 {
        frame(&mut app, &ctx, vec![]);
    }
    let zone = galley_at(&mut app, &ctx, "drop zone").expect("drop zone").center();
    frame(&mut app, &ctx, vec![moved(zone), btn(zone, egui::PointerButton::Primary, true)]);
    egui::DragAndDrop::set_payload(&ctx, 2usize);
    frame(&mut app, &ctx, vec![moved(zone + egui::vec2(20.0, 0.0))]);
    frame(&mut app, &ctx, vec![btn(zone, egui::PointerButton::Primary, false)]);
    assert_eq!(picked(&app), 2, "dropped from the rack: {}", app.status);
    assert!(app.status.contains("granular: three"), "names the synth: {}", app.status);

    // A file from outside slooper.
    let outside = std::env::temp_dir().join(format!("sp-uity-{tag}")).join("outside");
    let zap = write_test_wav(&outside, "zap.wav", 24_000, 0.3);
    frame_files(&mut app, &ctx, vec![], vec![zap]);
    let k = app.assets.iter().position(|a| a.name == "zap").expect("joined the rack");
    assert_eq!(picked(&app), k, "dropped from the file manager: {}", app.status);
    assert_eq!(app.track_synth_params[0][0] as usize, k, "and it is saved");

    assert!(app.sampler_maps[0].is_none(), "none of these may create a map");
    // A map an older version left on the track stays as it was.
    let old = crate::config::SamplerMapSave {
        slots: vec![crate::config::SamplerSlotSave { asset: "/old/kick.wav".into(), root: 48, vel: 127 }],
        ..Default::default()
    };
    app.sampler_maps[0] = Some(old.clone());
    app.sampler_set_asset(0, 1);
    assert_eq!(app.sampler_maps[0], Some(old));
    let (slots, _, exists) = v1990_inst(&app).map_snapshot();
    assert!(slots.is_empty() && !exists, "granular is never sent a map: {slots:?}");
}

/// Save as `name` in this test's own folder and return the file. The default
/// projects folder follows `USERPROFILE` on Windows, which the test app leaves
/// alone, so a name saved there by an earlier run stops at the overwrite prompt.
fn v1990_save(app: &mut App, tag: &str, name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sp-uity-{tag}")).join("projects");
    app.project_dir = dir.to_string_lossy().into_owned();
    app.do_save(name);
    assert!(app.pending_confirm.is_none(), "the save must not stop to ask");
    let path = crate::project::project_path(&app.projects_dir(), name);
    assert!(path.starts_with(&dir) && path.exists(), "{}", app.status);
    path
}

#[test]
fn v1990_projects_reopen_with_the_same_sound() {
    for stem in ["granular", "sampler"] {
        let tag = format!("v1990proj-{stem}");
        let mut app = headless_app(&tag);
        let ctx = egui::Context::default();
        for (name, step) in [("one.wav", 0.05), ("two.wav", 0.11)] {
            let p = v1990_wav(&tag, name, step);
            app.ensure_asset(&p).expect("decodes");
        }
        v1990_open(&mut app, &ctx, stem);
        app.sampler_set_asset(0, 1);
        if stem == "granular" {
            // As saved by a version that gave granular a map.
            app.sampler_maps[0] = Some(crate::config::SamplerMapSave {
                slots: vec![crate::config::SamplerSlotSave {
                    asset: app.assets[1].path.to_string_lossy().into_owned(),
                    root: 48,
                    vel: 127,
                }],
                ..Default::default()
            });
        }
        let (map, values) = (app.sampler_maps[0].clone(), v1990_inst(&app).values());
        let path = v1990_save(&mut app, &tag, "song");

        app.set_track_synth_stem(0, "fm");
        app.sampler_maps[0] = None;
        app.test_load_all(&path);
        assert_eq!(app.track_synth[0].as_deref(), Some(stem), "{}", app.status);
        assert_eq!(v1990_inst(&app).values(), values, "{stem}: settings");
        assert_eq!(app.sampler_maps[0], map, "{stem}: map");
        let (slots, _, exists) = v1990_inst(&app).map_snapshot();
        let sampler = stem == "sampler";
        assert_eq!((slots.len(), exists), (usize::from(sampler), sampler), "{stem}: live map");
        if sampler {
            assert_eq!(slots[0].0, 1, "the map plays the picked sample");
        }
        // The synth plays that sample: silence it and the sound goes.
        assert!(v1990_loud(&v1990_render(&app)), "{stem}: audible");
        let a = &mut app.assets[1];
        a.data = vec![0.0; a.data.len()].into();
        assert!(!v1990_loud(&v1990_render(&app)), "{stem}: plays the saved sample");
    }
}

#[test]
fn v1990_granular_sample_survives_a_restart() {
    let tag = "v1990boot";
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    for (name, step) in [("one.wav", 0.05), ("two.wav", 0.11)] {
        let p = v1990_wav(tag, name, step);
        app.ensure_asset(&p).expect("decodes");
    }
    v1990_open(&mut app, &ctx, "granular");
    app.sampler_set_asset(0, 1);
    v1990_inst(&app).set_param(2, 77.0);
    app.track_synth_params[0] = v1990_inst(&app).values();
    app.save_config();
    drop(app);

    let app = v93_reboot(tag);
    let values = v1990_inst(&app).values();
    let asset = app.assets.get(values[0] as usize).expect("its sample is loaded again");
    assert_eq!(asset.name, "two");
    assert_eq!(values[2], 77.0, "the other settings are untouched");
    assert!(app.sampler_maps[0].is_none());
    // Saving without touching the track keeps it for the restart after that.
    app.save_config();
    drop(app);
    let app = v93_reboot(tag);
    assert_eq!(app.assets[v1990_inst(&app).values()[0] as usize].name, "two");

    // The file is gone: no sample plays, rather than some other track's.
    app.save_config();
    drop(app);
    let samples = std::env::temp_dir().join(format!("sp-uity-{tag}")).join("samples");
    std::fs::rename(samples.join("two.wav"), samples.join("away.bak")).unwrap();
    let mut app = v93_reboot(tag);
    app.ensure_asset(&samples.join("one.wav")).expect("decodes");
    app.ensure_asset(&samples.join("kick.wav")).expect("decodes");
    assert!(app.assets.get(v1990_inst(&app).values()[0] as usize).is_none(), "no stand-in");
    // Its path is still saved, so putting the file back brings it back.
    app.save_config();
    drop(app);
    std::fs::rename(samples.join("away.bak"), samples.join("two.wav")).unwrap();
    let app = v93_reboot(tag);
    assert_eq!(app.assets[v1990_inst(&app).values()[0] as usize].name, "two");
}

/// Saves from before v1990 name granular's sample file only in the map.
fn v1990_old_map(path: &std::path::Path) -> serde_json::Value {
    serde_json::json!({"slots": [{"asset": path.to_string_lossy(), "root": 48, "vel": 127}], "mode": 0})
}

fn v1990_edit_json(path: &std::path::Path, edit: impl Fn(&mut serde_json::Value)) {
    let mut v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    edit(&mut v);
    std::fs::write(path, serde_json::to_string(&v).unwrap()).unwrap();
}

#[test]
fn v1990_old_project_finds_its_sample_through_the_map() {
    let tag = "v1990oldproj";
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    let one = v1990_wav(tag, "one.wav", 0.05);
    let two = v1990_wav(tag, "two.wav", 0.11);
    app.ensure_asset(&one).expect("decodes");
    v1990_open(&mut app, &ctx, "granular");
    v1990_inst(&app).set_param(2, 77.0);
    app.track_synth_params[0] = v1990_inst(&app).values();
    let path = v1990_save(&mut app, tag, "old");
    // The project's asset list has only "one"; "two" is named by the map alone.
    v1990_edit_json(&path, |v| {
        v["track_synth_params"][0][0] = 5.0.into();
        v["sampler_maps"][0] = v1990_old_map(&two);
    });
    let saved = crate::project::load(&path).expect("legacy project parses");
    assert!(saved.assets.iter().all(|a| a.file != two.to_string_lossy()));
    app.set_track_synth_stem(0, "fm");
    app.test_load_all(&path);
    let values = v1990_inst(&app).values();
    let k = values[0] as usize;
    assert_eq!(app.assets.get(k).map(|a| a.name.as_str()), Some("two"), "{}", app.status);
    assert_eq!(values[2], 77.0, "the other settings are untouched");
    assert!(v1990_loud(&v1990_render(&app)), "audible");
    let a = &mut app.assets[k];
    a.data = vec![0.0; a.data.len()].into();
    assert!(!v1990_loud(&v1990_render(&app)), "and it is that sample");

    // Where the project's own list does hold the picked sample, that wins.
    v1990_edit_json(&path, |v| v["track_synth_params"][0][0] = 0.0.into());
    app.test_load_all(&path);
    assert_eq!(app.assets[v1990_inst(&app).values()[0] as usize].name, "one");
}

#[test]
fn v1990_old_session_finds_its_sample_through_the_map() {
    let tag = "v1990oldcfg";
    let mut app = headless_app(tag);
    let two = v1990_wav(tag, "two.wav", 0.11);
    app.set_track_synth_stem(0, "granular");
    app.set_track_synth_stem(1, "sampler");
    app.save_config();
    drop(app);
    v1990_edit_json(&crate::config::Config::path(), |v| {
        v.as_object_mut().unwrap().remove("track_synth_samples").expect("written by this version");
        v["track_synth_params"][0][0] = 5.0.into();
        v["sampler_maps"][0] = v1990_old_map(&two);
    });
    let app = v93_reboot(tag);
    let k = v1990_inst(&app).values()[0] as usize;
    assert_eq!(app.assets.get(k).map(|a| a.name.as_str()), Some("two"), "{}", app.status);
    assert!(v1990_loud(&v1990_render(&app)), "audible");
    // This version's own saves are read from the new field, not the map.
    let saved = app.config_snapshot().track_synth_samples;
    assert_eq!(saved[0].as_deref(), Some(&*app.assets[k].path.to_string_lossy()));
    assert_eq!(saved[1], None, "the sampler keeps using its map");
}

#[test]
fn v1990_granular_presets_keep_the_picked_sample() {
    let tag = "v1990preset";
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    for (name, step) in [("one.wav", 0.05), ("two.wav", 0.11)] {
        let p = v1990_wav(tag, name, step);
        app.ensure_asset(&p).expect("decodes");
    }
    v1990_open(&mut app, &ctx, "granular");
    v1990_inst(&app).set_param(2, 77.0);
    app.synth_wins[0].preset_name = "cloud".into();
    click_exact(&mut app, &ctx, "save");
    assert!(app.status.contains("synth preset saved: cloud"), "{}", app.status);

    app.sampler_set_asset(0, 1);
    click_exact(&mut app, &ctx, "defaults");
    let grain = app.synth_registry.desc("granular").unwrap().params[2].default;
    assert_eq!(v1990_inst(&app).values()[..3], [1.0, 0.8, grain], "{}", app.status);
    app.synth_preset_apply(0, "cloud");
    assert_eq!(v1990_inst(&app).values()[..3], [1.0, 0.8, 77.0], "{}", app.status);
    assert_eq!(app.track_synth_params[0][0], 1.0);
}
