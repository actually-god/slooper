// v1127 (card t_94f57bb3): opt-in Audition asset toolbar icon. Square icons
// have no galley: aim at the accessible button bounds, as v1110 does.
fn v1127_icon(app: &mut App, ctx: &egui::Context) -> Option<(egui::Rect, bool, bool)> {
    toolbar_icon_probe(app, ctx, 1440.0, "Audition asset")
        .map(|icon| (icon.rect, icon.disabled, icon.vector))
}

fn v1127_toggle_visibility(app: &mut App, ctx: &egui::Context) {
    let tools = painted_text_rect(ctx, app, "Tools").expect("Tools button");
    click_pt(app, ctx, tools.center());
    frame(app, ctx, vec![]);
    let row = painted_text_rect(ctx, app, "Audition asset").expect("Tools has an Audition asset row");
    click_pt(app, ctx, row.center());
    frame(app, ctx, vec![]);
    click_pt(app, ctx, tools.center());
    frame(app, ctx, vec![]);
}

fn v1127_click_kick(app: &mut App, ctx: &egui::Context) {
    // Exact galley text: the selected-asset readout also contains "kick".
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let row = out.shapes.iter().rev().find_map(|cs| match &cs.shape {
        egui::epaint::Shape::Text(t) if t.galley.text() == "kick" => {
            Some(egui::Rect::from_min_size(t.pos + t.galley.rect.min.to_vec2(), t.galley.rect.size()))
        }
        _ => None,
    }).expect("kick rack row");
    out.textures_delta.clear();
    click_pt(app, ctx, row.center());
}

fn v1127_app(tag: &str) -> (App, egui::Context, usize) {
    // Stock layout: the rack docks left and scans its sample folder.
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    for _ in 0..8 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(v1127_icon(&mut app, &ctx).is_none(), "Audition asset starts hidden");
    // A real row click sets sel_asset. Leave click-audition off during selection.
    app.preview_enabled = false;
    v1127_click_kick(&mut app, &ctx);
    let k = app.sel_asset.expect("clicking kick selects its asset");
    assert!(app.assets[k].path.ends_with("kick.wav"));
    assert_eq!(app.preview_playing, None);
    app.preview_enabled = true;
    v1127_toggle_visibility(&mut app, &ctx);
    (app, ctx, k)
}

#[test]
fn v1127_toolbar_audition_previews_selected_asset_like_the_rack_row() {
    let (mut app, ctx, _k) = v1127_app("v1127-audition");
    assert_eq!(app.status, "Toolbar: Audition asset shown");
    let (icon, disabled, vector) = v1127_icon(&mut app, &ctx).expect("icon shown after opting in");
    assert!(!disabled && vector && (icon.width() - icon.height()).abs() < 0.1, "enabled square vector icon: {icon:?}");
    click_pt(&mut app, &ctx, icon.center());
    assert!(app.preview_playing.as_deref().is_some_and(|p| p.ends_with("kick.wav")), "{:?}", app.preview_playing);
    assert!(app.status.starts_with("previewing kick"), "{}", app.status);
    click_pt(&mut app, &ctx, icon.center());
    assert_eq!(app.preview_playing, None, "second click toggles the audition off, as the row does");
    assert_eq!(app.status, ECHO_PREVIEW_STOPPED);
    // Click-audition off: the audio never starts, and the status says why.
    app.preview_enabled = false;
    click_pt(&mut app, &ctx, icon.center());
    assert_eq!(app.preview_playing, None);
    assert!(app.status.contains("click-audition is off"), "{}", app.status);
}

#[test]
fn v1127_toolbar_audition_uses_current_midi_selection_even_with_audio_click_audition_off() {
    let (mut app, ctx, _) = v1127_app("v1127-midi");
    let (icon, _, _) = v1127_icon(&mut app, &ctx).expect("visible for the selected WAV");
    let id = app.assets.len();
    let mut pattern = Pattern::new(120);
    pattern.notes.push(crate::midipat::Note {
        ch: 0, note: 60, vel: 100, press: 0, start: 0, len: 240, bend: None,
    });
    app.assets.push(crate::assets::Asset::midi(
        id as u32, "melody".into(), "melody.mid".into(), Arc::new(pattern), false,
    ));
    app.sel_asset = Some(id);
    app.preview_tracks.clear(); // use the bundled piano route
    app.preview_enabled = false;
    click_pt(&mut app, &ctx, icon.center());
    assert_eq!(app.preview_playing.as_deref(), Some("melody.mid"), "{}", app.status);
    assert!(app.status.starts_with("preview playing"), "{}", app.status);
    click_pt(&mut app, &ctx, icon.center());
    assert_eq!(app.preview_playing, None);
    assert_eq!(app.status, ECHO_PREVIEW_STOPPED);
}

#[test]
fn v1127_toolbar_audition_disabled_for_automation_or_no_selection_and_visibility_is_independent() {
    let (mut app, ctx, k) = v1127_app("v1127-disabled");
    app.sel_asset = None;
    let (icon, disabled, _) = v1127_icon(&mut app, &ctx).expect("disabled, not hidden");
    assert!(disabled, "no selection disables the button");
    let tips = hover_until_tip(&mut app, &ctx, icon.center(), &["Select an audio or MIDI asset"]);
    assert!(tips.iter().any(|s| s.contains("Select an audio or MIDI asset in the rack.")), "{tips:?}");
    let before = app.status.clone();
    click_pt(&mut app, &ctx, icon.center());
    assert_eq!((app.preview_playing.clone(), &app.status), (None, &before), "disabled click runs nothing");

    // An automation asset is data, not sound: disabled, and no editor opens.
    let a = app.assets.len();
    app.assets.push(crate::assets::Asset::automation_asset(
        a as u32, "curve".into(), std::path::PathBuf::from("curve.slauto"),
        std::sync::Arc::new(crate::automation::Automation {
            target: crate::automation::TARGET_TRACK_VOL.into(), len_samples: 48_000, nodes: vec![],
        }), false,
    ));
    app.sel_asset = Some(a);
    assert!(v1127_icon(&mut app, &ctx).expect("still visible").1, "automation disables the icon");
    click_pt(&mut app, &ctx, icon.center());
    assert!(app.auto_edit.is_none(), "automation editor must not open");
    app.sel_asset = Some(usize::MAX);
    assert!(v1127_icon(&mut app, &ctx).expect("still visible").1, "stale selection disables the icon");
    app.sel_asset = Some(k);
    let rate = std::mem::take(&mut app.sample_rate);
    assert!(v1127_icon(&mut app, &ctx).expect("still visible").1, "engine rate is required");
    app.sample_rate = rate;
    assert!(!v1127_icon(&mut app, &ctx).expect("visible").1);

    v1127_toggle_visibility(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Audition asset hidden");
    assert!(v1127_icon(&mut app, &ctx).is_none());
    v1127_click_kick(&mut app, &ctx);
    assert!(app.preview_playing.as_deref().is_some_and(|p| p.ends_with("kick.wav")),
        "row-click audition still works with the icon hidden: status {:?} sel {:?} playing {:?} rate {} enabled {}",
        app.status, app.sel_asset, app.preview_playing, app.sample_rate, app.preview_enabled);
}
