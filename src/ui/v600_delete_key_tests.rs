// v600 (card t_727ca79f): Delete/Backspace audit, round 2. The v365 pass
// covered clips / roll notes / value-bind rows / automation nodes / drum
// steps / glides; this pass adds the three selection surfaces that still
// ignored the key: the ASSET RACK's selected asset (the toolbar's gated
// "Remove" body — the FILE on disk is never touched), the SAMPLER-MAP
// window's selected lane (the row × body) and an FX-CHAIN row under the
// pointer (the row × body). Each pin drives the real key through
// `handle_shortcuts` + `ui_root` with the pointer resting on the surface.

fn tap(key: egui::Key) -> Vec<egui::Event> {
    let ev = |pressed| egui::Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    vec![ev(true), ev(false)]
}

fn hover(app: &mut App, ctx: &egui::Context, p: egui::Pos2) {
    frame(app, ctx, vec![moved(p)]);
    frame(app, ctx, vec![moved(p)]);
}

fn rack_rig(tag: &str) -> (App, egui::Context, usize, egui::Pos2) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    let kick = app.rack[0].files[0].path.clone();
    let k = app
        .ensure_asset(std::path::Path::new(&kick))
        .expect("kick asset");
    app.sel_asset = Some(k);
    frame(&mut app, &ctx, vec![]);
    let at = galley_at(&mut app, &ctx, "kick")
        .expect("kick rack row painted")
        .center();
    (app, ctx, k, at)
}

/// Rack: Delete with the pointer on the rack and a CLIPLESS selected asset
/// removes it (file untouched, echoed); Backspace is the same verb.
#[test]
fn v600_delete_key_removes_selected_rack_asset_clipless() {
    let (mut app, ctx, k, at) = rack_rig("v600rack1");
    let path = app.assets[k].path.clone();
    let n0 = app.assets.len();
    // Pointer away from the rack: inert.
    hover(&mut app, &ctx, egui::pos2(2.0, 2.0));
    frame_keys(&mut app, &ctx, tap(egui::Key::Delete));
    assert_eq!(app.assets.len(), n0, "no hover on the rack = no delete");
    hover(&mut app, &ctx, at);
    frame_keys(&mut app, &ctx, tap(egui::Key::Backspace));
    assert_eq!(app.assets.len(), n0 - 1, "Backspace removed the asset");
    assert!(app.pending_confirm.is_none(), "clipless asset never asks");
    assert!(path.exists(), "the FILE on disk is never touched by the key");
    assert!(
        app.status.contains("no clips used it"),
        "same echo as the toolbar Remove: {:?}",
        app.status
    );
}

/// Rack: an asset whose clips would die rides the standard confirmation —
/// the key opens it, nothing is removed until Yes, and a SECOND Delete
/// while the dialog is up stays swallowed (v356 modal law).
#[test]
fn v600_delete_key_on_clipped_rack_asset_asks_first() {
    let (mut app, ctx, k, at) = rack_rig("v600rack2");
    app.arr.insert(0, 0, Clip::new(k as u32, 48_000));
    let n0 = app.assets.len();
    hover(&mut app, &ctx, at);
    frame_keys(&mut app, &ctx, tap(egui::Key::Delete));
    let kind = app.pending_confirm.as_ref().map(|p| p.ask.kind);
    assert_eq!(kind, Some("asset_rm"), "the standard seam asks first");
    assert_eq!(app.assets.len(), n0, "nothing removed before Yes");
    frame_keys(&mut app, &ctx, tap(egui::Key::Delete));
    assert_eq!(app.assets.len(), n0, "dialog is modal for the key");
    assert!(app.pending_confirm.is_some(), "still asking");
}

/// Rack: a focused text field owns the key — Delete over the rack with a
/// TextEdit focused edits the text, never the asset.
#[test]
fn v600_delete_key_inert_while_text_field_has_focus() {
    let (mut app, ctx, _k, at) = rack_rig("v600rack3");
    let n0 = app.assets.len();
    app.value_dialog = Some((
        0,
        crate::automation::TARGET_TRACK_VOL.to_string(),
        "0".to_string(),
    ));
    app.value_dialog_focus = true;
    frame_keys(&mut app, &ctx, vec![]);
    assert!(ctx.text_edit_focused(), "the dialog field holds the keyboard");
    hover(&mut app, &ctx, at);
    assert!(ctx.text_edit_focused(), "hover keeps the field focused");
    frame_keys(&mut app, &ctx, tap(egui::Key::Delete));
    assert_eq!(app.assets.len(), n0, "typing in a field never deletes an asset");
}

/// FX chain: Delete with the pointer on a chain row removes THAT row
/// (the × body), the others ride through; elsewhere the key is inert.
#[test]
fn v600_delete_key_removes_hovered_fx_chain_row() {
    let mut app = headless_app("v600fx");
    let ctx = egui::Context::default();
    assert!(app.fx_registry.desc("parametric_eq").is_some(), "fixture");
    for stem in ["parametric_eq", "parametric_eq"] {
        app.add_fx_script(0, stem);
    }
    app.fx_rows[0].truncate(2);
    app.open_chain_window(0);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    let rows = |app: &App| app.fx_rows[0].len();
    assert_eq!(rows(&app), 2);
    // Pointer away from the chain window: inert.
    hover(&mut app, &ctx, egui::pos2(2.0, 2.0));
    frame_keys(&mut app, &ctx, tap(egui::Key::Delete));
    assert_eq!(rows(&app), 2, "no hover target = no delete");
    // Hover the FIRST row's tag galley.
    let tag = galley_at(&mut app, &ctx, "[fx:st]")
        .or_else(|| galley_at(&mut app, &ctx, "[fx]"))
        .or_else(|| galley_at(&mut app, &ctx, "[fx:sc,st]"))
        .expect("chain row painted");
    hover(&mut app, &ctx, tag.center());
    frame_keys(&mut app, &ctx, tap(egui::Key::Delete));
    assert_eq!(rows(&app), 1, "the hovered row left the chain");
    assert!(app.status.starts_with("removed"), "x voice: {}", app.status);
}

/// Sampler map: Delete with a SELECTED lane and the pointer on the window
/// drops exactly that lane (the row × body); no selection = inert.
#[test]
fn v600_delete_key_removes_selected_sampler_lane() {
    let mut app = headless_app("v600smap");
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    app.set_track_synth_stem(0, "sampler");
    let kick = galley_at(&mut app, &ctx, "kick").expect("kick rack row");
    for ev in [
        vec![moved(kick.center())],
        vec![
            moved(kick.center()),
            btn(kick.center(), egui::PointerButton::Primary, true),
        ],
        vec![btn(kick.center(), egui::PointerButton::Primary, false)],
    ] {
        frame(&mut app, &ctx, ev);
    }
    for _ in 0..1200 {
        frame(&mut app, &ctx, vec![]);
        app.reap_vst_editors();
        app.poll_vst_opens();
        if app.synth_registry.desc("sampler").is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    app.open_synth_window(0);
    frame(&mut app, &ctx, vec![]);
    let add = galley_at(&mut app, &ctx, "+ add sample")
        .expect("add button")
        .center();
    for ev in [
        vec![moved(add)],
        vec![moved(add), btn(add, egui::PointerButton::Primary, true)],
        vec![btn(add, egui::PointerButton::Primary, false)],
    ] {
        frame(&mut app, &ctx, ev);
    }
    assert_eq!(app.sampler_maps[0].as_ref().unwrap().slots.len(), 2);
    let root0 = app.sampler_maps[0].as_ref().unwrap().slots[0].root;
    // Lane 2 is selected by the add; pointer on the window, key pressed.
    app.smap_mut().sel = None;
    hover(&mut app, &ctx, add);
    frame_keys(&mut app, &ctx, tap(egui::Key::Delete));
    assert_eq!(
        app.sampler_maps[0].as_ref().unwrap().slots.len(),
        2,
        "no selected lane = nothing to delete"
    );
    app.smap_mut().sel = Some(1);
    hover(&mut app, &ctx, add);
    frame_keys(&mut app, &ctx, tap(egui::Key::Delete));
    let m = app.sampler_maps[0].as_ref().unwrap();
    assert_eq!(m.slots.len(), 1, "the selected lane left the map");
    assert_eq!(m.slots[0].root, root0, "lane 1 survives");
    assert_eq!(app.smap().sel, None, "selection cleared with the row");
    assert!(
        app.status.contains("removed"),
        "row-x echo: {:?}",
        app.status
    );
}
