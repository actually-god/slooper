// v1294 (card t_1c71cfa5): status echoes and hover texts name a track by its
// custom name. Unnamed tracks keep the old wording; SETTINGS keeps numbers.

fn v1294_frames(app: &mut App, ctx: &egui::Context) {
    for _ in 0..4 {
        frame(app, ctx, vec![]);
    }
}

#[test]
fn v1294_phrase_form_and_track_lists() {
    use crate::arrange::LabelForm::Phrase;
    let mut a = crate::arrange::Arrangement::new();
    assert_eq!(a.track_label(2, Phrase("track ")), "track 3");
    assert_eq!(a.track_label(2, Phrase("")), "3");
    assert_eq!(a.tracks_phrase(&[0]), "tracks 1");
    assert_eq!(a.tracks_phrase(&[0, 2]), "tracks 1, 3");
    a.set_track_name(2, "Bass");
    assert_eq!(a.track_label(2, Phrase("track ")), "Bass");
    assert_eq!(a.tracks_phrase(&[0, 2]), "track 1, Bass");
    a.set_track_name(2, &"é".repeat(60));
    let cut = a.track_label(2, Phrase("track "));
    assert_eq!(cut.chars().count(), 24, "{cut}");
    assert!(cut.ends_with('\u{2026}'), "{cut}");
}

#[test]
fn v1294_name_button_click_echoes_the_name() {
    let (mut app, ctx) = v1281_app("v1294click");
    let head = app.mix_geom.head[1].center();
    v1278_click(&mut app, &ctx, head, egui::PointerButton::Primary);
    assert_eq!(app.status, "track 2 selected");
    app.arr.set_track_name(1, "Snare");
    v1294_frames(&mut app, &ctx);
    let head = app.mix_geom.head[1].center();
    v1278_click(&mut app, &ctx, head, egui::PointerButton::Primary);
    assert_eq!(app.status, "Snare selected");
}

#[test]
fn v1294_echoes_read_the_name_and_keep_default_wording() {
    let mut app = headless_app("v1294echo");
    app.toggle_chain_on(0);
    assert!(app.status.starts_with("track 1 FX chain "), "{}", app.status);
    app.sc_apply_toggle(0, 1, false);
    assert_eq!(app.status, "sidechain: T2 now keys T1");
    app.select_track_click(0, false, false);
    app.select_track_click(2, false, true);
    assert_eq!(app.status, "tracks 1\u{2013}3 selected (3)");

    app.arr.set_track_name(0, "Kick");
    app.arr.set_track_name(1, "Snare");
    app.toggle_chain_on(0);
    assert!(app.status.starts_with("Kick FX chain "), "{}", app.status);
    app.sc_apply_toggle(0, 2, false);
    assert_eq!(app.status, "sidechain: T3 now keys Kick");
    app.sc_clear(0);
    assert_eq!(app.status, "sidechain: Kick no longer keyed by anything");
    app.clear_track(1);
    assert_eq!(app.status, "Snare cleared");
    app.route_clear(0);
    assert_eq!(app.status, "route Kick > None");
    app.select_track_click(0, false, false);
    app.select_track_click(2, true, false);
    assert_eq!(app.status, "Kick, track 3 selected (2)");
    app.select_track_click(0, false, false);
    app.select_track_click(2, false, true);
    assert_eq!(app.status, "Kick\u{2013}track 3 selected (3)");
    app.rec_group_join(&[0, 1]);
    assert!(app.status.starts_with("record group: Kick, Snare join "), "{}", app.status);
    app.rec_group_leave(&[1]);
    assert!(app.status.starts_with("record group: Snare leaves "), "{}", app.status);
}

#[test]
fn v1294_audio_thread_notices_read_the_name() {
    let mut app = headless_app("v1294notice");
    let note = |lead, track| crate::audio::Evt::TrackNotice {
        lead,
        track,
        rest: " has no placed clips".into(),
    };
    app.handle_evt(note("export: ", 1));
    assert_eq!(app.status, "export: track 2 has no placed clips");
    app.arr.set_track_name(1, "Snare");
    app.handle_evt(note("export: ", 1));
    assert_eq!(app.status, "export: Snare has no placed clips");
}

#[test]
fn v1294_binding_echo_uses_the_name_but_settings_keeps_numbers() {
    let mut app = headless_app("v1294bind");
    app.arr.set_track_name(0, "Kick");
    let slot = crate::midi::MidiAction::idx(crate::midi::MidiAction::RecLoop(0));
    app.arm_midi_slot(slot);
    assert!(app.status.starts_with("listening for MIDI: Kick: record "), "{}", app.status);
    app.clear_midi_bind(slot);
    assert_eq!(app.status, "cleared MIDI binding: Kick: record");
    // The settings table is painted from `label()`.
    assert_eq!(crate::midi::MidiAction::ALL[slot].label(), "track 1: record");
}

#[test]
fn v1294_export_lane_tag_shows_the_name() {
    let mut app = headless_app("v1294labels");
    let ctx = egui::Context::default();
    app.show_export = true;
    v1294_frames(&mut app, &ctx);
    assert!(galley_at(&mut app, &ctx, "T1 track").is_some());
    app.arr.set_track_name(0, "Bass");
    v1294_frames(&mut app, &ctx);
    assert!(galley_at(&mut app, &ctx, "Bass track").is_some());
    assert!(galley_at(&mut app, &ctx, "T1 track").is_none());

    // A long name is cut so the lane tag stays short.
    app.arr.set_track_name(0, "Lead vocal double tracked take seven");
    v1294_frames(&mut app, &ctx);
    assert!(galley_at(&mut app, &ctx, "Lead vo\u{2026} track").is_some());
}

#[test]
fn v1294_rename_dialog_echoes_name_the_track() {
    let mut app = headless_app("v1294rename");
    app.open_track_rename(2);
    assert_eq!(app.status, "rename track 3: Enter applies, Esc cancels");
    app.track_rename = None;
    app.arr.set_track_name(2, "Pads");
    app.open_track_rename(2);
    assert_eq!(app.status, "rename Pads: Enter applies, Esc cancels");
}

#[test]
fn v1294_no_status_write_formats_a_track_number() {
    let ui = include_str!("../ui.rs");
    let ui = &ui[..ui.find("\nmod tests").expect("mod tests anchor")];
    for (file, src) in [
        ("ui.rs", ui),
        ("cable_drag.rs", include_str!("cable_drag.rs")),
        ("track_rename.rs", include_str!("track_rename.rs")),
        ("mcp_automation.rs", include_str!("mcp_automation.rs")),
        ("mcp_clips.rs", include_str!("mcp_clips.rs")),
        ("mcp_mixer.rs", include_str!("mcp_mixer.rs")),
        ("mcp_windows.rs", include_str!("mcp_windows.rs")),
        ("mcp_plugins/mod.rs", include_str!("../mcp_plugins/mod.rs")),
    ] {
        let mut writes = 0;
        for start in ["status = ", "let echo = ", "Evt::Notice(format!", "Evt::Error(format!"] {
            for (at, _) in src.match_indices(start) {
                let stmt = &src[at..];
                let stmt = &stmt[..stmt.find(";\n").unwrap_or(stmt.len())];
                writes += 1;
                for bad in ["track {", "Track {", "T{}", "trk {"] {
                    assert!(!stmt.contains(bad), "{file}: {bad:?} in\n{stmt}");
                }
            }
        }
        assert!(writes > 0, "{file}: the scan found no status writes");
    }
}
