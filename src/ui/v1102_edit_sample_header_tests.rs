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
        region.contains(concat!("app.sample_edit_", "win = Some(key)")),
        "opens the clip's own asset key"
    );
}
