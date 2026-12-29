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

/// (length, curve) as painted right after `label`.
fn v2290_shown(app: &mut App, ctx: &egui::Context, label: &str, strip: bool) -> (f32, String) {
    let row = v2290_row(app, ctx, label, strip);
    let ms = row.iter().find_map(|(s, _)| s.trim_end_matches(" ms").parse().ok()).expect("a length");
    let curve = row.iter().find_map(|(s, _)| s.strip_prefix("curve: ")).expect("a curve picker").to_owned();
    (ms, curve)
}

fn v2290_type(app: &mut App, ctx: &egui::Context, label: &str, strip: bool, typed: &str) {
    let row = v2290_row(app, ctx, label, strip);
    let at = row.iter().find(|(s, _)| s.trim_end_matches(" ms").parse::<f32>().is_ok()).expect("a length").1.center();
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
    let (mut app, ctx, _, key) = v1105_selected_sample("v2290-sync");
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
        for (label, ms, curve) in fades {
            v2290_type(&mut app, &ctx, label, strip, ms);
            v2290_pick(&mut app, &ctx, label, strip, curve);
            let want = (ms.parse::<f32>().unwrap(), curve.to_owned());
            for side in [true, false] {
                assert_eq!(v2290_shown(&mut app, &ctx, label, side), want, "{label}: set in strip={strip}, read in strip={side}");
            }
            assert!(app.status.contains(&format!("{label} {ms} ms \u{b7} {curve}")), "{}", app.status);
        }
    }
    let ed = &app.sample_edits[&key];
    assert_eq!((ed.fade_in_ms, ed.fade_out_ms, ed.fade_in, ed.fade_out), (22.0, 31.0, SeCurve::Linear, SeCurve::Exp));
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
        assert!(app.sample_header_tools.is_empty());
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

    v2290_type(&mut app, &ctx, "fade in", true, "50");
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

/// MIDI clips have no sample, and a second unsaved merge has no path of its
/// own to store an edit under: both keep the fades of the clip itself.
#[test]
fn v2290_clips_without_an_editable_sample_keep_their_own_fades() {
    use crate::assets::Asset;
    for midi in [true, false] {
        let mut app = headless_app("v2290-own");
        let ctx = egui::Context::default();
        clear_canvas(&mut app);
        frame(&mut app, &ctx, vec![]);
        app.sample_rate = 48_000;
        let merge = |id: u32| Asset::audio(id, format!("merge{id}"), std::path::PathBuf::new(), vec![0.5; 96_000].into(), true);
        let first = app.assets.len() as u32;
        app.assets.push(merge(first));
        let id = first + 1;
        app.assets.push(if midi {
            let pat = std::sync::Arc::new(crate::midipat::Pattern::new(120));
            Asset::midi(id, "riff".into(), std::path::PathBuf::new(), pat, false)
        } else {
            merge(id)
        });
        app.arr.insert(0, 0, Clip::new(id, 0));
        app.select_one((0, 0, 0));
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]);
        }
        assert!(galley_centers(&mut app, &ctx, "curve: sine", true).is_empty(), "midi={midi}: no sample curve");
        for (label, is_in) in [("fade in", true), ("fade out", false)] {
            // A plain slider: rail, number, then its label.
            let cap = v1140_text(&mut app, &ctx, label);
            let rail = egui::pos2(cap.min.x - 100.0, cap.center().y);
            v63_drag(&mut app, &ctx, rail, rail + egui::vec2(20.0, 0.0));
            let clip = app.arr.tracks[0].lanes[0].clips[0];
            assert!((if is_in { clip.fade_in } else { clip.fade_out }) > 0, "midi={midi}: {label} edits the clip");
        }
        assert!(app.sample_edits.is_empty(), "midi={midi}: no sample was edited");
    }
}
