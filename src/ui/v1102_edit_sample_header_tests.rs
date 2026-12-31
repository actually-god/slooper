// v1102 (card t_ff745013): the "Edit sample" button in the selected-clip
// property strip (`clip_props_strip`, the header region under the arranger
// toolbar). Pins drive the real UI through frame(): select -> paint -> click.

fn v1102_audio_clip_app(tag: &str) -> (App, egui::Context, u32) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    clear_canvas(&mut app);
    frame(&mut app, &ctx, vec![]);
    let kick = app.rack[0].files[0].path.clone();
    let a = app.ensure_asset(std::path::Path::new(&kick)).unwrap() as u32;
    app.arr.insert(0, 0, Clip::new(a, 0));
    frame(&mut app, &ctx, vec![]);
    (app, ctx, a)
}

/// One selected audio clip: the strip paints exactly one "Edit sample"
/// button; clicking it opens THAT clip's asset in the existing editor with
/// the save-as default name, and echoes in the status line. No optional
/// sample tools exist (none are enabled), yet the button is present.
#[test]
fn v1102_header_edit_sample_opens_selected_asset() {
    let (mut app, ctx, a) = v1102_audio_clip_app("v1102open");
    app.sel_clips = vec![(0, 0, 0)];
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    let es = galley_centers(&mut app, &ctx, "Edit sample", true);
    assert_eq!(es.len(), 1, "exactly one header Edit sample button: {es:?}");
    assert!(app.sample_edit_win.is_none(), "editor closed before the click");
    click_pt(&mut app, &ctx, es[0]);
    for _ in 0..2 {
        frame(&mut app, &ctx, vec![]);
    }
    let key = app.assets[a as usize].path.to_string_lossy().into_owned();
    assert_eq!(
        app.sample_edit_win.as_deref(),
        Some(key.as_str()),
        "editor opened for the SELECTED clip's asset"
    );
    assert_eq!(
        app.se_names[&key],
        format!("{} (edit)", app.assets[a as usize].name),
        "save-as default name pre-filled like the clip menu"
    );
    assert!(
        app.status.contains("sample editor open"),
        "status echoes the open: {:?}",
        app.status
    );
}

/// Zero or multiple selections never expose the button.
#[test]
fn v1102_header_edit_sample_absent_for_zero_and_multi() {
    let (mut app, ctx, a) = v1102_audio_clip_app("v1102multi");
    app.sel_clips.clear();
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(
        galley_centers(&mut app, &ctx, "Edit sample", true).is_empty(),
        "no selection -> no header Edit sample"
    );
    app.arr.insert(0, 0, Clip::new(a, 400_000));
    frame(&mut app, &ctx, vec![]);
    app.sel_clips = vec![(0, 0, 0), (0, 0, 1)];
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(
        galley_centers(&mut app, &ctx, "Edit sample", true).is_empty(),
        "two selected clips -> no header Edit sample"
    );
}

/// A selected MIDI clip never offers the sample editor in the strip.
#[test]
fn v1102_header_edit_sample_absent_for_midi() {
    use crate::assets::Asset;
    use crate::midipat::{Note, Pattern, PPQ};
    let mut app = headless_app("v1102midi");
    let ctx = egui::Context::default();
    clear_canvas(&mut app);
    frame(&mut app, &ctx, vec![]);
    let mut pat = Pattern::new(120);
    pat.notes.push(Note {
        ch: 0,
        note: 60,
        vel: 100,
        press: 0,
        start: 0,
        len: PPQ as u32,
        bend: None,
    });
    let m = app.assets.len() as u32;
    app.assets.push(Asset::midi(
        m,
        "patone".into(),
        std::path::PathBuf::new(),
        std::sync::Arc::new(pat),
        false,
    ));
    app.arr.insert(0, 0, Clip::new(m, 0));
    app.sel_clips = vec![(0, 0, 0)];
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    // The strip itself paints for the selected clip (its name label) ...
    assert!(
        !galley_centers(&mut app, &ctx, "gain", false).is_empty(),
        "the clip strip paints for the selected MIDI clip"
    );
    // ... but without the sample editor button.
    assert!(
        galley_centers(&mut app, &ctx, "Edit sample", true).is_empty(),
        "MIDI clip strip must not offer Edit sample"
    );
}

/// A selected automation clip has no sample to edit either.
#[test]
fn v2150_edit_sample_absent_for_automation() {
    use crate::automation::{Automation, Node, TARGET_TRACK_VOL};
    let mut app = headless_app("v2150auto");
    let ctx = egui::Context::default();
    clear_canvas(&mut app);
    frame(&mut app, &ctx, vec![]);
    let auto = Automation {
        target: TARGET_TRACK_VOL.into(),
        len_samples: 48_000,
        nodes: vec![Node { t: 0, v: 0.2, c: 0.0 }, Node { t: 48_000, v: 0.8, c: 0.0 }],
    };
    let id = app.assets.len() as u32;
    app.assets.push(crate::assets::Asset::automation_asset(
        id,
        "vol".into(),
        std::path::PathBuf::new(),
        std::sync::Arc::new(auto),
        true,
    ));
    app.arr.insert(0, 0, Clip::new(id, 0));
    app.select_one((0, 0, 0));
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(!galley_centers(&mut app, &ctx, "gain", false).is_empty(), "the strip paints");
    assert!(
        galley_centers(&mut app, &ctx, "Edit sample", true).is_empty(),
        "automation clip strip must not offer Edit sample"
    );
}

/// Source pin: the strip's button lives in the audio-only branch and shares
/// the clip menu's key/name derivation (the clip menu itself is untouched).
#[test]
fn v1102_header_edit_sample_source_pin() {
    let srcs = include_str!("../ui.rs");
    let prod = &srcs[..srcs.find("\nmod tests").expect("mod tests anchor at col 0")];
    let region = v86_fn_region(prod, "fn clip_props_strip(");
    assert!(
        region.contains(concat!("(!a.is_midi() && !a.is_", "auto())")),
        "audio-only gate"
    );
    assert!(
        region.contains(concat!(".button(\"Edit ", "sample\")")),
        "the strip carries the Edit sample button"
    );
    assert!(
        region.contains(concat!("app.sample_edit_", "win = Some(key.clone())")),
        "opens the clip's own asset key"
    );
    // v2150: drawn between the name label and the first slider.
    let at = |needle: &str| region.find(needle).unwrap_or_else(|| panic!("strip lost {needle:?}"));
    let name = at(concat!("ui.lab", "el("));
    let edit = at(concat!(".button(\"Edit ", "sample\")"));
    let gain = at(concat!("kit::filled_", "slider(&mut db"));
    assert!(name < edit && edit < gain, "name {name} < Edit sample {edit} < gain {gain}");
}

/// v2150 (card t_ab48180a): the strip reads name and time, "Edit sample", then
/// every other control, on one line and when a docked, narrow window wraps it.
#[test]
fn v2150_edit_sample_directly_follows_the_name_and_time() {
    let (mut app, ctx, a) = v1102_audio_clip_app("v2150order");
    for i in 0..win_count(&app) {
        set_visible(&mut app, i, i == 3); // the right-docked mixer narrows the strip
    }
    app.arr.tracks[0].lanes[0].clips[0].gain = 0.5; // the reset button paints
    app.sample_header_tools.insert("reverse".into());
    app.select_one((0, 0, 0));
    let name = format!("{} \u{b7} ", app.assets[a as usize].name);
    let rest = ["gain", "fade in", "fade out", "reset", "sample", "reverse"];
    for (size, wraps) in [(egui::vec2(2200.0, 853.0), false), (egui::vec2(780.0, 480.0), true)] {
        for _ in 0..3 {
            v589_se_texts(&mut app, &ctx, size);
        }
        let texts = v589_se_texts(&mut app, &ctx, size);
        let ruler = app.ruler_rect.expect("ruler painted");
        let find = |what: &str, hit: &dyn Fn(&str) -> bool| {
            let hits: Vec<egui::Rect> = texts
                .iter()
                .filter(|(s, r)| hit(s) && ruler.x_range().contains(r.min.x) && r.max.y <= ruler.min.y)
                .map(|(_, r)| *r)
                .collect();
            assert_eq!(hits.len(), 1, "{size:?}: one {what:?} in the strip: {hits:?}");
            hits[0]
        };
        // `b` reads after `a`: further right on the same line, or on a later line.
        let after = |a: egui::Rect, b: egui::Rect| {
            if a.y_range().intersects(b.y_range()) { b.min.x >= a.max.x } else { b.min.y >= a.max.y }
        };
        let title = find("name and time", &|s| s.starts_with(&name) && s.ends_with('s'));
        let edit = find("Edit sample", &|s| s == "Edit sample");
        assert!(after(title, edit), "{size:?}: Edit sample {edit:?} follows the name {title:?}");
        let mut prev = edit;
        for label in rest {
            let r = find(label, &|s| s == label);
            assert!(after(prev, r), "{size:?}: {label:?} {r:?} must follow {prev:?}");
            prev = r;
        }
        assert_eq!(prev.min.y > edit.max.y, wraps, "{size:?}: strip wraps={wraps}: {edit:?} .. {prev:?}");
    }
}
