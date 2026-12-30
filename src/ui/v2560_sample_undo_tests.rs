// v2560 (card t_e3eac9b0): sample-editor settings live in the app's one undo
// history. Rigs: v63 (editor from the rack), v1075/v1079 (envelope), v2010
// (sliders and boxes), v377 (keys).

fn v2560_undo(app: &mut App, ctx: &egui::Context) {
    v377_combo(app, ctx, egui::Key::Z, false);
}

fn v2560_redo(app: &mut App, ctx: &egui::Context) {
    v377_combo(app, ctx, egui::Key::Z, true);
}

/// Let the last gesture end, as the app's next frames do.
fn v2560_rest(app: &mut App, ctx: &egui::Context) {
    for _ in 0..3 {
        frame_keys(app, ctx, vec![]);
    }
}

/// A drag with the app's undo tick running on every frame, as in the app.
fn v2560_drag(app: &mut App, ctx: &egui::Context, from: egui::Pos2, to: egui::Pos2) {
    let primary = egui::PointerButton::Primary;
    frame_keys(app, ctx, vec![moved(from)]);
    frame_keys(app, ctx, vec![btn(from, primary, true)]);
    for t in [0.3, 0.6, 1.0] {
        frame_keys(app, ctx, vec![moved(from.lerp(to, t))]);
    }
    frame_keys(app, ctx, vec![btn(to, primary, false)]);
    frame_keys(app, ctx, vec![moved(egui::pos2(1.0, 1.0))]);
}

/// Type into a value box one key per frame, then Enter.
fn v2560_type(app: &mut App, ctx: &egui::Context, n: &V2010Number, typed: &str) {
    let primary = egui::PointerButton::Primary;
    let at = n.text.center();
    frame_keys(app, ctx, vec![moved(at)]);
    frame_keys(app, ctx, vec![btn(at, primary, true)]);
    frame_keys(app, ctx, vec![btn(at, primary, false)]);
    frame_keys(app, ctx, vec![]);
    for c in typed.chars() {
        frame_keys(app, ctx, vec![egui::Event::Text(c.to_string())]);
    }
    let none = egui::Modifiers::NONE;
    frame_keys(app, ctx, vec![key_ev(egui::Key::Enter, none), key_up(egui::Key::Enter, none)]);
}

fn v2560_edit(app: &App, key: &str) -> SampleEdit {
    app.sample_edits.get(key).cloned().unwrap_or_default()
}

/// The asset plays what its source renders to under its current settings.
#[track_caller]
fn v2560_in_step(app: &App, k: usize, source: &[f32]) {
    let edit = v2560_edit(app, &app.assets[k].edit_key(k));
    let want = crate::sample_edit::render(source, 48_000, &edit);
    assert_eq!(app.assets[k].data.as_ref(), want.as_slice(), "{edit:?}");
}

#[test]
fn v2560_every_slider_and_typed_value_is_one_step() {
    let (mut app, ctx, key) = v2010_rig("v2560-numbers", 48_000);
    let k = app.se_asset(&key).unwrap();
    let source = app.assets[k].data.clone();
    for editor in [false, true] {
        if editor {
            app.sample_edits.clear();
            v2010_open(&mut app, &ctx, &key, V2010_SCREEN);
        }
        for (caption, strip, _, typed) in V2010_NUMBERS {
            let Some(label) = (if editor { Some(caption) } else { strip }) else { continue };
            app.hist.reset();
            v2560_rest(&mut app, &ctx);
            let start = v2560_edit(&app, &key);
            let n = v2010_number(&mut app, &ctx, V2010_SCREEN, label);
            let rail = |t| egui::pos2(egui::lerp(n.rail.x_range(), t), n.rail.center().y);
            v2560_drag(&mut app, &ctx, rail(0.5), rail(0.8));
            v2560_rest(&mut app, &ctx);
            let dragged = v2560_edit(&app, &key);
            assert_ne!(dragged, start, "{label}: the drag edits");
            assert_eq!(app.hist.undo_len(), 1, "{label}: one drag, one step");

            // Several keys, so several changes on the way to the value.
            let n = v2010_number(&mut app, &ctx, V2010_SCREEN, label);
            v2560_type(&mut app, &ctx, &n, &typed.to_string());
            v2560_rest(&mut app, &ctx);
            let entered = v2560_edit(&app, &key);
            assert_eq!(app.hist.undo_len(), 2, "{label}: one typed value, one step");

            for (redo, want) in [(false, &dragged), (false, &start), (true, &dragged), (true, &entered)] {
                if redo {
                    v2560_redo(&mut app, &ctx);
                } else {
                    v2560_undo(&mut app, &ctx);
                }
                assert_eq!(&v2560_edit(&app, &key), want, "{label}: {}", app.status);
                v2560_in_step(&app, k, &source);
            }
        }
    }
}

#[test]
fn v2560_a_canvas_drag_and_a_checkbox_undo_one_at_a_time() {
    let mut app = headless_app("v2560-canvas");
    let ctx = egui::Context::default();
    let key = v63_open_editor(&mut app, &ctx, "v2560-canvas");
    let k = app.se_asset(&key).unwrap();
    let source = app.assets[k].data.clone();
    let bytes = std::fs::read(&key).unwrap();
    v2560_rest(&mut app, &ctx);
    assert_eq!(app.hist.undo_len(), 0);

    let reverse = v170_click_target(&mut app, &ctx, "reverse");
    click_pt(&mut app, &ctx, reverse);
    v2560_rest(&mut app, &ctx);
    let reversed = v2560_edit(&app, &key);
    assert!(reversed.reverse, "{}", app.status);

    // The stretch marker: its render waits for the release.
    let g = app.se_geom.expect("canvas");
    let from = egui::pos2(g.stretch_x.min(g.strip.max.x - 5.0), g.strip.center().y);
    v2560_drag(&mut app, &ctx, from, from - egui::vec2(120.0, 0.0));
    v2560_rest(&mut app, &ctx);
    let stretched = v2560_edit(&app, &key);
    assert!(stretched.stretch < 0.99, "{}", app.status);
    assert_eq!(app.hist.undo_len(), 2, "click, then one drag");

    v2560_undo(&mut app, &ctx);
    assert_eq!(v2560_edit(&app, &key), reversed, "{}", app.status);
    assert!(app.status.contains("sample edit \u{201c}"), "{}", app.status);
    v2560_in_step(&app, k, &source);
    assert_eq!(app.assets[k].data.len(), source.len());
    v2560_undo(&mut app, &ctx);
    assert!(!app.sample_edits.contains_key(&key), "no settings left: {}", app.status);
    assert!(Arc::ptr_eq(&app.assets[k].data, &source), "the source buffer itself");
    v2560_redo(&mut app, &ctx);
    v2560_redo(&mut app, &ctx);
    assert_eq!(v2560_edit(&app, &key), stretched, "{}", app.status);
    v2560_in_step(&app, k, &source);
    assert!(app.assets[k].data.len() < source.len());
    assert_eq!(std::fs::read(&key).unwrap(), bytes, "the source file is never written");
}

#[test]
fn v2560_a_sample_reset_undoes() {
    let mut app = headless_app("v2560-reset");
    let ctx = egui::Context::default();
    let key = v63_open_editor(&mut app, &ctx, "v2560-reset");
    let k = app.se_asset(&key).unwrap();
    let source = app.assets[k].data.clone();
    let bytes = std::fs::read(&key).unwrap();
    let edit = SampleEdit { reverse: true, env_attack_ms: Some(2.0), loop_on: true, ..Default::default() };
    app.sample_edits.insert(key.clone(), edit.clone());
    app.se_apply(&key);
    v2560_rest(&mut app, &ctx);

    let reset = v170_click_target(&mut app, &ctx, "reset");
    click_pt(&mut app, &ctx, reset);
    frame(&mut app, &ctx, vec![]);
    assert!(v170_text_painted(&mut app, &ctx, "Ctrl+Z brings them back."));
    let accept = v170_click_target(&mut app, &ctx, "Reset sample");
    frame(&mut app, &ctx, vec![moved(accept)]);
    for _ in 0..60 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(v170_text_painted(&mut app, &ctx, "do it now"), "the button's hover is up");
    assert!(!v170_text_painted(&mut app, &ctx, "cannot be undone"), "no hover says otherwise");
    click_pt(&mut app, &ctx, accept);
    v2560_rest(&mut app, &ctx);
    assert!(!app.sample_edits.contains_key(&key), "{}", app.status);
    assert_eq!(app.hist.undo_len(), 1);

    v2560_undo(&mut app, &ctx);
    assert_eq!(v2560_edit(&app, &key), edit, "{}", app.status);
    v2560_in_step(&app, k, &source);
    v2560_redo(&mut app, &ctx);
    assert!(!app.sample_edits.contains_key(&key), "{}", app.status);
    assert!(Arc::ptr_eq(&app.assets[k].data, &source));
    assert_eq!(std::fs::read(&key).unwrap(), bytes);
}

#[test]
fn v2560_apply_to_all_is_one_step_and_leaves_the_audio_alone() {
    let (mut app, ctx, ka, kb, kc) = v1079_open("v2560-all");
    let (b, c) = (app.se_asset(&kb).unwrap(), app.se_asset(&kc).unwrap());
    v1079_set_source(&mut app, &ctx);
    v2560_rest(&mut app, &ctx);
    app.hist.reset();
    v2560_rest(&mut app, &ctx);
    let before = app.sample_edits.clone();
    let audio = [app.assets[b].data.clone(), app.assets[c].data.clone()];

    let all = v1075_at(&mut app, &ctx, "apply to all");
    click_pt(&mut app, &ctx, all);
    frame(&mut app, &ctx, vec![]);
    let ok = v170_click_target(&mut app, &ctx, "Apply");
    click_pt(&mut app, &ctx, ok);
    v2560_rest(&mut app, &ctx);
    let after = app.sample_edits.clone();
    assert_ne!(before, after);
    assert_eq!(app.hist.undo_len(), 1, "one click, one step");

    for (redo, want) in [(false, &before), (true, &after)] {
        let pushes = app.backend.set_project_pushes.load(std::sync::atomic::Ordering::Relaxed);
        if redo {
            v2560_redo(&mut app, &ctx);
        } else {
            v2560_undo(&mut app, &ctx);
        }
        assert_eq!(&app.sample_edits, want, "{}", app.status);
        assert!(app.status.contains("envelope apply to all"), "{}", app.status);
        let now = app.backend.set_project_pushes.load(std::sync::atomic::Ordering::Relaxed);
        assert!(now > pushes, "the sampler is told the envelopes changed");
        for (k, data) in [b, c].into_iter().zip(&audio) {
            assert!(Arc::ptr_eq(&app.assets[k].data, data), "envelopes are not rendered");
        }
    }
    assert!(app.sample_edits.contains_key(&ka));
    v1075_host_clear();
}

#[test]
fn v2560_steps_follow_a_rename_and_end_with_the_asset() {
    let mut app = headless_app("v2560-assets");
    let ctx = egui::Context::default();
    let key = v63_open_editor(&mut app, &ctx, "v2560-assets");
    let k = app.se_asset(&key).unwrap();
    v2560_rest(&mut app, &ctx);
    let reverse = v170_click_target(&mut app, &ctx, "reverse");
    click_pt(&mut app, &ctx, reverse);
    v2560_rest(&mut app, &ctx);

    app.rack_rename(&key, "renamed");
    let new = app.assets[k].edit_key(k);
    assert_ne!(new, key);
    v2560_undo(&mut app, &ctx);
    assert!(!v2560_edit(&app, &new).reverse, "{}", app.status);
    v2560_redo(&mut app, &ctx);
    assert!(v2560_edit(&app, &new).reverse, "{}", app.status);

    app.remove_asset_at(k);
    assert_eq!(app.hist.undo_len(), 0);
}

/// A recording with silence at both ends, its editor open. Returns the asset,
/// its key, and the file's bytes.
fn v2560_silent_rig(tag: &str) -> (App, egui::Context, usize, String, Vec<u8>) {
    let mut app = headless_app(tag);
    let samples = std::env::temp_dir().join(format!("sp-uity-{tag}")).join("samples");
    let _ = std::fs::remove_dir_all(&samples);
    std::fs::create_dir_all(&samples).unwrap();
    let mut buf = vec![0.0f32; 4_800];
    buf.extend((0..9_600).map(|i| 0.5 * (i as f32 * 0.05).sin() * (i as f32 / 9_600.0)));
    buf.extend(vec![0.0f32; 4_800]);
    let wav = samples.join("gap.wav");
    crate::audio_io::export(&wav, 48_000, &buf, crate::audio_io::ExportFormat::Wav).unwrap();
    app.rack[0].path = samples.display().to_string();
    app.rack_rescan(0);
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    let k = app.ensure_asset(&wav).unwrap();
    app.sample_rate = 48_000;
    let key = wav.to_string_lossy().into_owned();
    app.sample_edit_win = Some(key.clone());
    v2560_rest(&mut app, &ctx);
    app.hist.reset();
    v2560_rest(&mut app, &ctx);
    let bytes = std::fs::read(&wav).unwrap();
    (app, ctx, k, key, bytes)
}

fn v2560_click_text(app: &mut App, ctx: &egui::Context, text: &str) {
    let at = v170_click_target(app, ctx, text);
    click_pt(app, ctx, at);
    v2560_rest(app, ctx);
}

/// Settings, audio and unsaved mark of one asset.
fn v2560_sound(app: &App, k: usize) -> (SampleEdit, Vec<f32>, bool) {
    let edit = v2560_edit(app, &app.assets[k].edit_key(k));
    (edit, app.assets[k].data.to_vec(), app.assets[k].dirty)
}

#[test]
fn v2560_trim_and_quantize_undo_and_keep_the_earlier_steps() {
    for button in ["Trim", "Quantize"] {
        let (mut app, ctx, k, key, bytes) = v2560_silent_rig(&format!("v2560-{button}"));
        let mut seen = vec![v2560_sound(&app, k)];
        for setting in ["reverse", "loop"] {
            v2560_click_text(&mut app, &ctx, setting);
            seen.push(v2560_sound(&app, k));
        }
        assert!(seen[2].0.reverse && seen[2].0.loop_on, "{:?}", seen[2].0);

        app.sample_edit_win = None;
        app.sel_asset = Some(k);
        v2560_rest(&mut app, &ctx);
        v2560_click_text(&mut app, &ctx, button);
        let rewritten = v2560_sound(&app, k);
        assert_ne!(rewritten.1, seen[2].1, "{button} rewrites: {}", app.status);
        assert!(!rewritten.0.reverse && rewritten.0.loop_on, "reverse is in the audio now");
        assert_eq!(app.hist.undo_len(), 3, "{button} is a step and drops none");
        seen.push(rewritten);

        // A later setting renders from the rewritten audio.
        app.sample_edit_win = Some(app.assets[k].edit_key(k));
        v2560_rest(&mut app, &ctx);
        v2560_click_text(&mut app, &ctx, "reverse");
        let want = crate::sample_edit::render(&seen[3].1, 48_000, &v2560_sound(&app, k).0);
        assert_eq!(app.assets[k].data.as_ref(), want.as_slice(), "{button} is kept");
        seen.push(v2560_sound(&app, k));

        for want in seen.iter().rev().skip(1) {
            v2560_undo(&mut app, &ctx);
            assert!(v2560_sound(&app, k) == *want, "{button}: {:?} {}", v2560_sound(&app, k).0, app.status);
        }
        assert_eq!(app.assets[k].edit_key(k), key);
        for want in seen.iter().skip(1) {
            v2560_redo(&mut app, &ctx);
            assert!(v2560_sound(&app, k) == *want, "{button}: {:?} {}", v2560_sound(&app, k).0, app.status);
        }
        assert_eq!(std::fs::read(&key).unwrap(), bytes, "the source file is never written");
    }
}

/// A save between the trim and the undo must not leave the trimmed file in
/// place of the restored audio.
#[test]
fn v2560_an_undone_trim_is_saved_and_reloads() {
    let (mut app, ctx, k, key, bytes) = v2560_silent_rig("v2560-save");
    v2560_click_text(&mut app, &ctx, "reverse");
    let edited = v2560_sound(&app, k);
    app.sample_edit_win = None;
    app.sel_asset = Some(k);
    v2560_rest(&mut app, &ctx);
    v2560_click_text(&mut app, &ctx, "Trim");
    let trimmed = app.assets[k].data.len();
    app.do_save_now("v2560-save");
    assert!(!app.assets[k].dirty, "{}", app.status);

    v2560_undo(&mut app, &ctx);
    assert!(app.assets[k].dirty, "the saved file holds the trimmed audio");
    assert_eq!(app.assets[k].data.as_ref(), edited.1.as_slice(), "{}", app.status);
    app.do_save_now("v2560-save");
    let path = crate::project::project_path(&app.projects_dir(), "v2560-save");
    app.test_load_all(&path);
    let back = app.assets.iter().position(|a| a.name == "gap").expect("reloaded");
    assert_eq!(app.assets[back].data.len(), edited.1.len(), "not the {trimmed} of the trim");
    assert!(v2560_edit(&app, &app.assets[back].edit_key(back)).reverse);
    assert_eq!(std::fs::read(&key).unwrap(), bytes);
}
