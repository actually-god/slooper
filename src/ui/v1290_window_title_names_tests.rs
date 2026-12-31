// v1290 (card t_40590180): custom track names in editor window titles and
// track pickers. Unnamed tracks keep their old wording; Settings keeps numbers.

const V1290_LONG: &str = "Lead Vocal double with an extremely long name that goes on";

fn v1290_app(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    (app, ctx)
}

fn v1290_title(app: &App, kind: DynKind) -> String {
    let n = app.dyn_wins.iter().position(|w| w.kind == kind);
    win_title(app, 4 + n.unwrap_or_else(|| panic!("{kind:?} never registered")))
}

fn v1290_shows(app: &mut App, ctx: &egui::Context, needle: &str) -> bool {
    for _ in 0..3 {
        frame(app, ctx, vec![]);
    }
    painted_texts(app, ctx).iter().any(|t| t.contains(needle))
}

#[test]
fn v1290_chain_and_picker_windows_follow_a_rename_even_when_closed() {
    let (mut app, ctx) = v1290_app("v1290chain");
    app.open_chain_window(1);
    assert!(v1290_shows(&mut app, &ctx, "MIXER CHAIN — track 2"));
    app.arr.set_track_name(1, "Bass");
    assert!(v1290_shows(&mut app, &ctx, "MIXER CHAIN — Bass"));

    // A closed window stays listed; its row must not keep the old name.
    app.chain_wins.clear();
    frame(&mut app, &ctx, vec![]);
    app.arr.set_track_name(1, "Sub");
    assert_eq!(v1290_title(&app, DynKind::Chain(1)), "MIXER CHAIN — Sub");

    app.synth_pick = Some(1);
    assert!(v1290_shows(&mut app, &ctx, "SYNTHS \u{2014} Sub"));
    app.arr.set_track_name(1, "");
    assert_eq!(v1290_title(&app, DynKind::Synths(1)), "SYNTHS \u{2014} track 2");
}

#[test]
fn v1290_long_name_does_not_resize_the_floating_windows() {
    let (mut app, ctx) = v1290_app("v1290long");
    app.open_chain_window(0);
    app.synth_pick = Some(1);
    app.set_track_synth_stem(2, "piano");
    app.open_synth_window(2);
    let sizes = |app: &mut App, ctx: &egui::Context| {
        for _ in 0..6 {
            frame(app, ctx, vec![]);
        }
        [DynKind::Chain(0), DynKind::Synths(1), DynKind::Synth(2)].map(|k| {
            let w = app.dyn_wins.iter().find(|w| w.kind == k).expect("registered");
            [w.rect[2], w.rect[3]]
        })
    };
    let before = sizes(&mut app, &ctx);
    for t in 0..3 {
        app.arr.set_track_name(t, &"Very long name ".repeat(4));
    }
    assert_eq!(sizes(&mut app, &ctx), before);
}

#[test]
fn v1290_long_name_on_the_preview_route_does_not_resize_the_roll() {
    let (mut app, ctx) = v1290_app("v1290rollsize");
    app.roll_open_or_retarget(None);
    app.preview_tracks = vec![1];
    let size = |app: &mut App, ctx: &egui::Context| {
        for _ in 0..6 {
            frame(app, ctx, vec![]);
        }
        let w = app.dyn_wins.iter().find(|w| w.kind == DynKind::Roll).expect("roll");
        [w.rect[2], w.rect[3]]
    };
    let before = size(&mut app, &ctx);
    app.arr.set_track_name(1, &"Very long name ".repeat(4));
    assert_eq!(size(&mut app, &ctx), before);
}

#[test]
fn v1290_synth_window_title_shows_the_name() {
    let (mut app, ctx) = v1290_app("v1290synth");
    app.arr.set_track_name(0, "Keys");
    app.set_track_synth_stem(0, "piano");
    app.open_synth_window(0);
    assert!(v1290_shows(&mut app, &ctx, "\u{266a} piano \u{b7} Keys"));
    assert_eq!(v1290_title(&app, DynKind::Synth(0)), "\u{266a} piano \u{b7} Keys");
}

#[test]
fn v1290_drum_picker_shows_the_compact_name_and_lists_full_names() {
    let (mut app, ctx) = v1290_app("v1290drums");
    app.arr.set_track_name(0, "Percussion");
    app.arr.set_track_name(2, V1290_LONG);
    app.show_drums = true;
    assert!(v1290_shows(&mut app, &ctx, "Percuss\u{2026}"), "collapsed label is compact");
    let head = galley_at_last(&mut app, &ctx, "Percuss\u{2026}").expect("combo");
    click_pt(&mut app, &ctx, head.center());
    let rows = painted_texts(&mut app, &ctx);
    assert!(rows.iter().any(|t| t == "Percussion"), "{rows:?}");
    assert!(rows.iter().any(|t| t == "Track 2"), "unnamed row unchanged: {rows:?}");
    // The arranger header's galley keeps the whole string, so look for the
    // popup's own cut row.
    assert!(
        rows.iter()
            .any(|t| t.starts_with("Lead Vocal") && t.ends_with('\u{2026}')),
        "long row must be cut: {rows:?}"
    );
}

#[test]
fn v1290_automation_picker_names_its_track_without_widening_the_strip() {
    let (mut app, ctx) = v1290_app("v1290auto");
    app.open_auto_editor(None);
    app.auto_pick_open = true;
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    let gap = |app: &mut App, ctx: &egui::Context| {
        let a = galley_centers(app, ctx, "T3", true);
        let b = galley_centers(app, ctx, "T4", true);
        b.last().expect("T4").x - a.last().expect("T3").x
    };
    let before = gap(&mut app, &ctx);
    // Track 1 is the selected strip: its name shares the row with the marker.
    app.arr.set_track_name(0, V1290_LONG);
    app.arr.set_track_name(1, V1290_LONG);
    assert!(v1290_shows(&mut app, &ctx, &format!("{V1290_LONG} \u{b7} bpm")));
    let after = gap(&mut app, &ctx);
    assert!((before - after).abs() < 0.5, "strip pitch moved: {before} -> {after}");
}

#[test]
fn v1290_roll_picker_and_native_identity_use_the_name() {
    let (mut app, _ctx) = v1290_app("v1290roll");
    assert_eq!(app.roll_track_label(2), "track 3 \u{b7} default (piano)");
    app.arr.set_track_name(2, "Pads");
    assert_eq!(app.roll_track_label(2), "Pads \u{b7} default (piano)");
    assert_eq!(app.preview_set_label(&[2]), "Pads \u{b7} default (piano)");

    assert_eq!(
        editor_window_title(&app.arr, GuiTarget::Synth(2), "wolf"),
        "wolf \u{2014} Pads"
    );
    assert_eq!(
        editor_window_title(&app.arr, GuiTarget::Chain(2, 1), "delay"),
        "delay \u{2014} Pads fx 2"
    );
}

#[test]
fn v1290_window_title_sites_hold_no_local_track_number_format() {
    let src = include_str!("../ui.rs");
    let prod = &src[..src.find("\nmod tests").expect("tests module")];
    for needle in [
        concat!("MIXER CHAIN — track ", "{}"),
        concat!("SYNTHS \\u{2014} track ", "{}"),
        concat!("{stem} \\u{b7} track ", "{}"),
        concat!("DRUM KIT \\u{2014} track ", "{}"),
        concat!("{} \\u{2014} track ", "{}"),
        concat!("\"track {} \\u{b7} ", "{}\", t + 1, inst"),
    ] {
        assert!(!prod.contains(needle), "local track format is back: {needle}");
    }
    // Settings keeps numbers (the user's exclusion). The theme canvas labels
    // are not Settings: v1291 gives them the track names.
    let from = prod.find("fn settings_panel(").expect("settings_panel");
    let to = prod.find("fn settings_sect(").expect("settings_sect");
    assert!(!prod[from..to].contains("track_label("), "Settings reads track names");
    assert_eq!(crate::midi::MidiAction::RecLoop(2).label(), "track 3: record");
}
