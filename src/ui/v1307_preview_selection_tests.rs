// v1307 (card t_86e60798): every instrument audition plays through every
// selected track, and narrowing the selection lets the old set go.

fn v1307_voices(app: &App) -> Vec<usize> {
    let mut t: Vec<usize> =
        app.backend.engine.audition_snapshot().iter().map(|r| r.track).collect();
    t.sort_unstable();
    t
}

fn v1307_app(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    clear_canvas(&mut app);
    app.show_master = false;
    app.sample_rate = 44_100; // NULL engine: audition bookkeeping only
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    (app, ctx)
}

fn v1307_click_strip(app: &mut App, ctx: &egui::Context, n: usize, ctrl: bool, shift: bool) {
    let p = v94_strip_head(app, ctx, n);
    v94_click_mod(app, ctx, p, v94_mods(ctrl, shift));
    frame(app, ctx, vec![]);
}

/// A one-note MIDI asset, auditioned through the rack-row seam.
fn v1307_audition_midi_asset(app: &mut App) {
    app.stop_previews();
    let id = app.assets.len();
    let mut pat = Pattern::default();
    pat.notes.push(crate::midipat::Note {
        ch: 0,
        note: 60,
        vel: 100,
        press: 0,
        start: 0,
        len: 480,
        bend: None,
    });
    app.assets.push(Asset::midi(id as u32, format!("v1307-{id}"), format!("v1307-{id}.mid").into(), Arc::new(pat), false));
    app.preview_asset(id);
}

#[test]
fn v1307_every_audition_path_plays_every_selected_track() {
    for (ctrl, shift, want) in [(true, false, vec![0, 2]), (false, true, vec![0, 1, 2])] {
        let (mut app, ctx) = v1307_app(&format!("v1307paths{shift}"));
        v1307_click_strip(&mut app, &ctx, 1, false, false);
        v1307_click_strip(&mut app, &ctx, 3, ctrl, shift);
        assert_eq!(app.track_sel, want, "fixture: the selection");

        v1307_audition_midi_asset(&mut app);
        assert_eq!(v1307_voices(&app), want, "rack MIDI asset");

        app.stop_previews();
        app.audition_note(60);
        assert_eq!(v1307_voices(&app), want, "piano key");
        app.roll_key_release();

        open_roll_headless(&mut app, &ctx);
        app.piano_roll.as_mut().unwrap().pat.notes.push(crate::midipat::Note {
            ch: 0,
            note: 60,
            vel: 100,
            press: 0,
            start: 0,
            len: 480,
            bend: None,
        });
        frame(&mut app, &ctx, vec![]);
        let pv = label_center(&mut app, &ctx, "preview").expect("roll preview button");
        app.stop_previews();
        click_pt(&mut app, &ctx, pv);
        assert_eq!(v1307_voices(&app), want, "roll pattern preview button");
    }
}

#[test]
fn v1307_narrowing_stops_previews_following_the_old_set() {
    let (mut app, ctx) = v1307_app("v1307narrow");
    v1307_click_strip(&mut app, &ctx, 1, false, false);
    v1307_click_strip(&mut app, &ctx, 3, true, false);
    v1307_audition_midi_asset(&mut app);
    assert_eq!(v1307_voices(&app), vec![0, 2]);
    v1307_click_strip(&mut app, &ctx, 2, false, false);
    v1307_audition_midi_asset(&mut app);
    assert_eq!(v1307_voices(&app), Vec::<usize>::new(), "default piano, no track voices");
    assert!(app.preview_route().is_empty(), "{:?}", app.preview_route());
    // A set chosen in the picker survives a multi-selection round trip.
    app.preview_tracks = vec![1];
    v1307_click_strip(&mut app, &ctx, 3, true, false);
    v1307_audition_midi_asset(&mut app);
    assert_eq!(v1307_voices(&app), vec![1, 2], "the selection {{2,3}}");
    v1307_click_strip(&mut app, &ctx, 3, true, false);
    v1307_audition_midi_asset(&mut app);
    assert_eq!(v1307_voices(&app), vec![1], "back to the picker's own set");
}

#[test]
fn v1307_select_all_previews_through_every_track() {
    let (mut app, _ctx) = v1307_app("v1307all");
    assert!(app.n_tracks > 12, "fixture: more tracks than the old voice cap");
    app.select_all_tracks();
    v1307_audition_midi_asset(&mut app);
    assert_eq!(v1307_voices(&app), (0..app.n_tracks).collect::<Vec<_>>());
}

#[test]
fn v1307_sampler_key_plays_the_selection_and_keeps_the_picker_set() {
    let (mut app, ctx) = v56_open_sampler_map("v1307smap");
    app.sample_rate = 44_100;
    app.preview_tracks = vec![1];
    let (kx, ky, ..) = app.smap_probe.expect("map painted");
    let p = egui::pos2(smap_note_center(kx, 12), ky + 10.0);
    app.select_track_click(2, true, false);
    assert_eq!(app.track_sel, vec![0, 2], "fixture: the selection");
    frame(&mut app, &ctx, vec![moved(p)]);
    click_pt(&mut app, &ctx, p);
    assert_eq!(app.smap_hold, Some(12), "the key press arms the audition: {}", app.status);
    assert_eq!(v1307_voices(&app), vec![0, 2], "key through the whole selection");
    assert_eq!(app.preview_tracks, vec![1], "the picker's set is not overwritten");
    for _ in 0..60 {
        frame(&mut app, &ctx, vec![]);
    }
    // One OTHER track selected: the clicked map still sounds its own track.
    app.select_track_plain(2);
    app.smap_audition(0, 14);
    assert_eq!(v1307_voices(&app), vec![0]);
}

#[test]
fn v1307_picker_outranks_the_selection_until_it_changes() {
    let (mut app, ctx) = v1307_app("v1307pick");
    v1307_click_strip(&mut app, &ctx, 1, false, false);
    v1307_click_strip(&mut app, &ctx, 3, true, false);
    open_roll_headless(&mut app, &ctx);
    let label = galley_at(&mut app, &ctx, "preview:").expect("route label").min;
    let cb = egui::pos2(label.x + 120.0, label.y + 6.0);
    click_pt(&mut app, &ctx, cb);
    frame(&mut app, &ctx, vec![]); // popup opens
    let row = galley_at_last(&mut app, &ctx, "track 1 \u{b7}")
        .expect("row: track 1")
        .center();
    click_pt(&mut app, &ctx, row);
    assert_eq!(app.preview_route(), vec![2], "unticking a shown track removes it");
    v1307_audition_midi_asset(&mut app);
    assert_eq!(v1307_voices(&app), vec![2]);
    app.select_track_click(1, true, false);
    assert_eq!(app.preview_route(), vec![0, 1, 2], "a new selection takes over again");
}
