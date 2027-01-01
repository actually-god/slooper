// v2290 (card t_40eb5ad7): the clip strip's fades are the sample's fades, the
// same values the sample editor shows and changes.

/// A caption's fade row, in the strip (above the ruler) or in the editor.
fn v2290_row(app: &mut App, ctx: &egui::Context, label: &str, strip: bool) -> Vec<(String, egui::Rect)> {
    let text = v1140_fade_galleys(app, ctx);
    let ruler = app.ruler_rect.expect("ruler painted");
    let of = |r: &egui::Rect| if strip { r.max.y <= ruler.min.y } else { r.min.y > ruler.min.y };
    let (_, cap) = text.iter().rev().find(|(s, r)| s == label && of(r))
        .unwrap_or_else(|| panic!("no {label:?} caption, strip={strip}")).clone();
    let mut row: Vec<_> = text.into_iter()
        .filter(|(_, r)| r.min.x >= cap.max.x && (r.center().y - cap.center().y).abs() <= 4.0)
        .collect();
    row.sort_by(|a, b| a.1.min.x.total_cmp(&b.1.min.x));
    row
}

/// (percent of the sample, curve) as painted right after `label`.
fn v2290_shown(app: &mut App, ctx: &egui::Context, label: &str, strip: bool) -> (f32, String) {
    let row = v2290_row(app, ctx, label, strip);
    let percent = row.iter().find_map(|(s, _)| s.trim_end_matches(" %").parse().ok()).expect("a length");
    let curve = row.iter().find_map(|(s, _)| s.strip_prefix("curve: ")).expect("a curve picker").to_owned();
    (percent, curve)
}

fn v2290_type(app: &mut App, ctx: &egui::Context, label: &str, strip: bool, typed: &str) {
    let row = v2290_row(app, ctx, label, strip);
    let at = row.iter().find(|(s, _)| s.trim_end_matches(" %").parse::<f32>().is_ok()).expect("a length").1.center();
    click_pt(app, ctx, at);
    frame(app, ctx, vec![]);
    frame(app, ctx, vec![egui::Event::Text(typed.to_owned())]);
    let none = egui::Modifiers::NONE;
    frame(app, ctx, vec![key_ev(egui::Key::Enter, none), key_up(egui::Key::Enter, none)]);
    frame(app, ctx, vec![]);
}

fn v2290_pick(app: &mut App, ctx: &egui::Context, label: &str, strip: bool, curve: &str) {
    let row = v2290_row(app, ctx, label, strip);
    let at = row.iter().find(|(s, _)| s.starts_with("curve: ")).expect("a curve picker").1.center();
    click_pt(app, ctx, at);
    frame(app, ctx, vec![]);
    let item = v1140_text(app, ctx, curve).center();
    click_pt(app, ctx, item);
    frame(app, ctx, vec![]);
}

fn v2290_heard(app: &mut App) -> Vec<f32> {
    app.capture_export_snapshot().prepare().render_selection(&[(0, 0, 0)]).expect("the clip renders").1
}

#[test]
fn v2290_strip_and_editor_fades_are_the_same_values() {
    let (mut app, ctx, asset, key) = v1105_selected_sample("v2290-sync");
    // One second, so 1 % is 10 ms.
    app.assets[asset as usize].data = vec![0.5; 48_000].into();
    app.sample_rate = 48_000;
    app.sample_edit_win = Some(key.clone());
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    park_window(&mut app, &ctx, "Edit sample \u{2014}", egui::vec2(0.0, 140.0));
    // Both are on screen together: change one, read the other.
    for (strip, fades) in [
        (true, [("fade in", "18", "log"), ("fade out", "26", "flat")]),
        (false, [("fade in", "22", "linear"), ("fade out", "31", "exp")]),
    ] {
        for (label, percent, curve) in fades {
            v2290_type(&mut app, &ctx, label, strip, percent);
            v2290_pick(&mut app, &ctx, label, strip, curve);
            let want = (percent.parse::<f32>().unwrap(), curve.to_owned());
            for side in [true, false] {
                assert_eq!(v2290_shown(&mut app, &ctx, label, side), want, "{label}: set in strip={strip}, read in strip={side}");
            }
            assert!(app.status.contains(&format!("{label} {percent} % ({percent}0 ms) \u{b7} {curve}")), "{}", app.status);
        }
    }
    let ed = &app.sample_edits[&key];
    assert_eq!((ed.fade_in_ms, ed.fade_out_ms, ed.fade_in, ed.fade_out), (220.0, 310.0, SeCurve::Linear, SeCurve::Exp));
    let clip = app.arr.tracks[0].lanes[0].clips[0];
    assert_eq!((clip.fade_in, clip.fade_out), (0, 0), "the clip gets no second fade");
}

#[test]
fn v2290_fades_show_with_an_empty_saved_tool_list() {
    let _ = v1105_selected_sample("v2290-config");
    // The second list is what an older version saved for the optional tools.
    for saved in [vec![], vec!["fade-in", "fade-out"]] {
        let json = serde_json::json!({ "sample_header_tools": saved }).to_string();
        std::fs::write(crate::config::Config::path(), json).unwrap();
        let mut app = App::new(Backend::start());
        app.drain_events();
        app.sample_rate = 48_000;
        let ctx = egui::Context::default();
        clear_canvas(&mut app);
        frame(&mut app, &ctx, vec![]);
        let kick = app.rack[0].files[0].path.clone();
        let a = app.ensure_asset(std::path::Path::new(&kick)).unwrap() as u32;
        app.arr.insert(0, 0, Clip::new(a, 0));
        app.select_one((0, 0, 0));
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]);
        }
        for label in ["fade in", "fade out"] {
            assert_eq!(galley_centers(&mut app, &ctx, label, true).len(), 1, "{saved:?}: {label} shows once");
            assert_eq!(v2290_shown(&mut app, &ctx, label, true), (0.0, "sine".to_owned()));
        }
    }
}

#[test]
fn v2290_hover_names_every_clip_that_uses_the_sample() {
    let (mut app, ctx, _, _) = v1105_selected_sample("v2290-hover");
    let shared = "every clip that uses this sample";
    for label in ["fade in", "fade out"] {
        let row = v2290_row(&mut app, &ctx, label, true);
        let number = row[0].1.center();
        // The slider sits left of its number.
        let slider = number - egui::vec2(60.0, 0.0);
        let curve = row.iter().find(|(s, _)| s.starts_with("curve: ")).unwrap().1.center();
        for (what, at) in [("slider", slider), ("number", number), ("curve", curve)] {
            let tips = hover_until_tip(&mut app, &ctx, at, &[shared]);
            assert!(tips.iter().any(|t| t.replace('\n', " ").contains(shared)), "{label} {what}: {tips:?}");
            frame(&mut app, &ctx, vec![moved(egui::pos2(1.0, 1.0))]);
        }
    }
}

#[test]
fn v2290_saved_clip_fades_sound_the_same_until_reset() {
    let (mut app, ctx, asset, key) = v1105_selected_sample("v2290-saved");
    app.sample_rate = 48_000;
    app.backend.engine.set_sample_rate(48_000);
    app.backend.engine.set_loop_vol(0, 1.0);
    app.backend.engine.set_loop_gain(0, 1.0);
    app.backend.engine.set_loop_pan(0, 0.5);
    app.assets[asset as usize].data = vec![0.5; 9_600].into();
    // Lengths the old 5 ms sliders would have rounded.
    let clip = &mut app.arr.tracks[0].lanes[0].clips[0];
    (clip.fade_in, clip.fade_out) = (1_001, 2_003);
    let saved = app.build_project("old".into());
    let saved: crate::project::Project = serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
    let saved = &saved.tracks[0].lanes[0][0];
    assert_eq!((saved.fade_in, saved.fade_out), (1_001, 2_003), "the project keeps them");

    let clip = app.arr.tracks[0].lanes[0].clips[0];
    let clip_only: Vec<f32> = (0..9_600).map(|i| 0.5 * clip.fade_at(i, 9_600)).collect();
    let same = |a: &[f32], b: &[f32]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5);
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(same(&v2290_heard(&mut app), &clip_only), "showing the strip does not change the sound");
    assert_eq!(v2290_shown(&mut app, &ctx, "fade in", true).0, 0.0, "the strip shows the sample's fade");

    // 50 ms of the sample's 200.
    v2290_type(&mut app, &ctx, "fade in", true, "25");
    let clip = app.arr.tracks[0].lanes[0].clips[0];
    assert_eq!((clip.fade_in, clip.fade_out), (1_001, 2_003), "a sample fade leaves the clip's own alone");
    let both: Vec<f32> = app.assets[asset as usize].data.iter().zip(0..).map(|(s, i)| s * clip.fade_at(i, 9_600)).collect();
    assert!(!same(&both, &clip_only), "the sample fade is audible");
    assert!(same(&v2290_heard(&mut app), &both), "both fades play");

    let reset = v1140_text(&mut app, &ctx, "reset").center();
    click_pt(&mut app, &ctx, reset);
    frame(&mut app, &ctx, vec![]);
    let clip = app.arr.tracks[0].lanes[0].clips[0];
    assert_eq!((clip.fade_in, clip.fade_out), (0, 0), "reset clears the clip's fades");
    assert_eq!(app.sample_edits[&key].fade_in_ms, 50.0, "and keeps the sample's");
    assert!(app.status.contains("sample fades kept"), "{}", app.status);
    assert!(galley_centers(&mut app, &ctx, "reset", true).is_empty(), "nothing left to reset on the clip");
}

#[test]
fn v2290_midi_clips_keep_their_own_fades() {
    let mut app = headless_app("v2290-midi");
    let ctx = egui::Context::default();
    clear_canvas(&mut app);
    frame(&mut app, &ctx, vec![]);
    app.sample_rate = 48_000;
    let id = app.assets.len() as u32;
    let pat = std::sync::Arc::new(crate::midipat::Pattern::new(120));
    app.assets.push(crate::assets::Asset::midi(id, "riff".into(), std::path::PathBuf::new(), pat, false));
    app.arr.insert(0, 0, Clip::new(id, 0));
    app.select_one((0, 0, 0));
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(galley_centers(&mut app, &ctx, "curve: sine", true).is_empty(), "no sample curve");
    for (label, is_in) in [("fade in", true), ("fade out", false)] {
        // A plain slider: rail, number, then its label.
        let cap = v1140_text(&mut app, &ctx, label);
        let rail = egui::pos2(cap.min.x - 100.0, cap.center().y);
        v63_drag(&mut app, &ctx, rail, rail + egui::vec2(20.0, 0.0));
        let clip = app.arr.tracks[0].lanes[0].clips[0];
        assert!((if is_in { clip.fade_in } else { clip.fade_out }) > 0, "{label} edits the clip");
    }
    assert!(app.sample_edits.is_empty(), "no sample was edited");
}

/// Merged clips have no file until the project is saved. Each still has its
/// own sample settings, shared by the strip and the editor.
#[test]
fn v2290_each_unsaved_merge_has_its_own_fades() {
    let mut app = headless_app("v2290-merge");
    let ctx = egui::Context::default();
    clear_canvas(&mut app);
    frame(&mut app, &ctx, vec![]);
    app.sample_rate = 48_000;
    app.backend.engine.set_sample_rate(48_000);
    let source = app.assets.len() as u32;
    let data: std::sync::Arc<[f32]> = vec![0.5; 9_600].into();
    app.assets.push(crate::assets::Asset::audio(source, "src".into(), std::path::PathBuf::new(), data, true));
    for track in [0usize, 1] {
        for pos in [0u64, 9_600] {
            app.arr.insert(track, 0, Clip::new(source, pos));
        }
        app.sel_clips = vec![(track, 0, 0), (track, 0, 1)];
        app.merge_selection();
        assert_eq!(app.arr.tracks[track].lanes[0].clips.len(), 1, "{}", app.status);
    }
    let [first, second] = [0usize, 1].map(|t| app.arr.tracks[t].lanes[0].clips[0].asset as usize);
    assert!([first, second].iter().all(|&a| app.assets[a].path.as_os_str().is_empty()), "both unsaved");
    let pristine = app.assets[first].data.to_vec();

    app.select_one((1, 0, 0));
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    // 50 ms of the merge's 400.
    v2290_type(&mut app, &ctx, "fade in", true, "12.5");
    assert_ne!(&app.assets[second].data[..], &pristine[..], "the second merge got the fade");
    assert_eq!(&app.assets[first].data[..], &pristine[..], "the first did not");

    let edit = v1140_text(&mut app, &ctx, "Edit sample").center();
    click_pt(&mut app, &ctx, edit);
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    park_window(&mut app, &ctx, "Edit sample \u{2014}", egui::vec2(0.0, 140.0));
    assert_eq!(v2290_shown(&mut app, &ctx, "fade in", false).0, 12.5, "the editor opened the second");
    v2290_type(&mut app, &ctx, "fade out", false, "5");
    assert_eq!(v2290_shown(&mut app, &ctx, "fade out", true).0, 5.0);
    app.sample_edit_win = None;

    app.select_one((0, 0, 0));
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    for label in ["fade in", "fade out"] {
        assert_eq!(v2290_shown(&mut app, &ctx, label, true).0, 0.0, "{label}: the first is untouched");
    }

    app.sample_edit_win = Some(app.assets[first].edit_key(first));
    app.do_save("v2290-merge");
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.sample_edit_win, Some(app.assets[first].edit_key(first)), "the open editor follows the save");
    let file = crate::project::project_path(&app.projects_dir(), "v2290-merge");
    app.test_load_all(&file);
    let fades = |app: &App, a: usize| {
        let key = app.assets[a].path.to_string_lossy().into_owned();
        app.sample_edits.get(&key).map(|e| (e.fade_in_ms, e.fade_out_ms))
    };
    assert_eq!(fades(&app, second), Some((50.0, 20.0)), "saved with the second");
    assert_eq!(fades(&app, first), None);
    assert_ne!(&app.assets[second].data[..], &app.assets[first].data[..], "and still audible");
}

/// Removing an earlier asset moves the slots, and the edits move with them.
#[test]
fn v2290_unsaved_edits_follow_their_asset_when_slots_move() {
    let mut app = headless_app("v2290-slots");
    app.sample_rate = 48_000;
    let base = app.assets.len();
    for name in ["gone", "kept", "plain"] {
        let id = app.assets.len() as u32;
        let data: std::sync::Arc<[f32]> = vec![0.5; 9_600].into();
        app.assets.push(crate::assets::Asset::audio(id, name.into(), std::path::PathBuf::new(), data, true));
    }
    for (k, ms) in [(base, 10.0), (base + 1, 25.0)] {
        let key = app.assets[k].edit_key(k);
        app.se_commit(&key, SampleEdit { fade_in_ms: ms, ..Default::default() }, false);
    }
    app.remove_asset_at(base);
    let fade = |app: &App, k: usize| app.sample_edits.get(&app.assets[k].edit_key(k)).map(|e| e.fade_in_ms);
    assert_eq!((fade(&app, base), fade(&app, base + 1)), (Some(25.0), None));
    assert_eq!(app.sample_edits.len(), 1, "the removed asset's edit is gone");
}

#[test]
fn v2290_the_checklist_hides_and_restores_the_fades() {
    let (mut app, ctx, _, key) = v1105_selected_sample("v2290-hide");
    app.sample_rate = 48_000;
    v2290_type(&mut app, &ctx, "fade in", true, "18");
    let edit = app.sample_edits[&key].clone();
    let shown = |app: &mut App, ctx: &egui::Context| {
        ["fade in", "fade out"].map(|l| !galley_centers(app, ctx, l, true).is_empty())
    };
    let tick = |app: &mut App, ctx: &egui::Context, at: egui::Pos2, item: &str| {
        v1105_secondary_click(app, ctx, at);
        let item = v1140_text(app, ctx, item).center();
        click_pt(app, ctx, item);
        frame(app, ctx, vec![]);
        // Close the checklist.
        click_pt(app, ctx, egui::pos2(1400.0, 840.0));
        frame(app, ctx, vec![]);
    };
    assert_eq!(shown(&mut app, &ctx), [true, true]);
    // Right-click on the fade itself opens the checklist.
    let on_fade = v2290_row(&mut app, &ctx, "fade in", true)[0].1.center();
    tick(&mut app, &ctx, on_fade, "Sample fade in");
    assert_eq!(shown(&mut app, &ctx), [false, true], "{}", app.status);
    let anchor = v1105_sample_anchor(&mut app, &ctx);
    tick(&mut app, &ctx, anchor, "Sample fade out");
    assert_eq!(shown(&mut app, &ctx), [false, false]);
    assert_eq!(app.sample_edits[&key], edit, "hiding does not change the sample");
    let saved = crate::config::Config::load().sample_header_tools;
    let reloaded = sample_header_tools::load_ids(&saved);
    assert!(!sample_header_tools::is_shown(&reloaded, "fade-in"), "{saved:?}");
    assert!(!sample_header_tools::is_shown(&reloaded, "fade-out"), "{saved:?}");
    for item in ["Sample fade in", "Sample fade out"] {
        let anchor = v1105_sample_anchor(&mut app, &ctx);
        tick(&mut app, &ctx, anchor, item);
    }
    assert_eq!(shown(&mut app, &ctx), [true, true]);
    assert_eq!(v2290_shown(&mut app, &ctx, "fade in", true).0, 18.0);
}
