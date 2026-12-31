//! Real-frame acceptance pins for the shared native editor sidechain row.
use super::tests::{frame, galley_at_last, headless_app};
use super::*;

fn open(app: &mut App, ctx: &egui::Context, track: usize, slot: usize) {
    app.open_fx_editor(track, slot);
    assert!(!app.fx_editors.is_empty(), "missing live script at {track}/{slot}");
    for _ in 0..5 {
        frame(app, ctx, vec![]);
    }
}

fn click(app: &mut App, ctx: &egui::Context, label: &str) {
    let p = galley_at_last(app, ctx, label).unwrap_or_else(|| panic!("missing control: {label}")).center();
    frame(app, ctx, vec![egui::Event::PointerMoved(p)]);
    for pressed in [true, false] {
        frame(app, ctx, vec![egui::Event::PointerButton {
            pos: p, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
        }]);
    }
}

#[test]
fn v1234_native_fx_sidechain_scopes() {
    let mut app = headless_app("v1234-sc-scope");
    let ctx = egui::Context::default();
    app.n_tracks = 5;
    app.add_fx_script(0, "compressor");
    app.add_fx_script(0, "space_echo");
    app.add_fx_script(FX_MASTER, "compressor");
    app.set_slot_sc_src(0, 0, (1 << 1) | (1 << 4));
    app.set_slot_sc_src(0, 1, 1 << 3);
    app.sc_send[0] = 1 << 2;
    open(&mut app, &ctx, 0, 0);
    assert!(galley_at_last(&mut app, &ctx, "own picks: T2 + T5").is_some(),
        "show only the slot's two picks, not the track or sibling masks");
    assert!(galley_at_last(&mut app, &ctx, "track row: T3").is_none());
    app.set_slot_sc_src(0, 0, 0);
    open(&mut app, &ctx, 0, 0);
    assert!(galley_at_last(&mut app, &ctx, "track row: T3").is_some());
    app.sc_send[0] = 0;
    assert!(galley_at_last(&mut app, &ctx, "no source, pick in mixer SC").is_some());
    open(&mut app, &ctx, 0, 1);
    assert!(app.fx_editors.last().unwrap().is_custom());
    assert!(galley_at_last(&mut app, &ctx, "own picks: T4").is_some());
    app.fx_editors.clear(); // the track editors show the row
    open(&mut app, &ctx, FX_MASTER, 0);
    assert!(galley_at_last(&mut app, &ctx, "Sidechain off").is_none());
    assert!(galley_at_last(&mut app, &ctx, "Sidechain on").is_none());
    assert!(galley_at_last(&mut app, &ctx, "no source, pick in mixer SC").is_none());
}

#[test]
fn v1234_native_fx_sidechain_toggles_ext_sc_and_restores() {
    let mut app = headless_app("v1234-sc-ext");
    let ctx = egui::Context::default();
    app.add_fx_script(0, "compressor");
    app.set_slot_sc_src(0, 0, 1 << 1);
    let inst = app.fx_live[0][0].clone().unwrap();
    let k = inst.editor_desc().params.iter().position(|p| p.label == "ext sc").unwrap();
    inst.set_param(k, 0.375);
    open(&mut app, &ctx, 0, 0);
    click(&mut app, &ctx, "Sidechain on");
    assert_eq!(inst.param(k), 0.0, "off must reach the detector");
    assert!(app.status.contains("sidechain off"), "{}", app.status);
    assert!(galley_at_last(&mut app, &ctx, "own picks: T2").is_some(), "off must retain the mixer pick");
    // Rebuilding from the saved slot checks that the memory follows the slot.
    let json = serde_json::to_string(&chain_row_to_save(&app.fx_rows[0][0])).unwrap();
    let saved = serde_json::from_str(&json).unwrap();
    app.fx_rows[0][0] = chain_row_from_save(&saved).unwrap();
    app.rebuild_fx(0);
    open(&mut app, &ctx, 0, 0);
    click(&mut app, &ctx, "Sidechain off");
    assert_eq!(app.fx_live[0][0].as_ref().unwrap().param(k), 0.375);
    assert!(app.status.contains("37.5 %"), "{}", app.status);
    assert!(matches!(&app.fx_rows[0][0], ChainRow::Script { params, .. } if params[k] == 0.375));
}

#[test]
fn v1234_native_fx_sidechain_toggles_host_duck_in_custom_editor() {
    let mut app = headless_app("v1234-sc-duck");
    let ctx = egui::Context::default();
    app.add_fx_script(0, "space_echo");
    assert!(app.set_slot_sc_duck_amount(0, 0, 0.625));
    open(&mut app, &ctx, 0, 0);
    click(&mut app, &ctx, "Sidechain on");
    assert!(matches!(app.fx_rows[0][0], ChainRow::Script { sc_duck_amount: 0.0, .. }));
    click(&mut app, &ctx, "Sidechain off");
    assert!(matches!(app.fx_rows[0][0], ChainRow::Script { sc_duck_amount: 0.625, .. }));
    assert_eq!(app.fx_live[0][0].as_ref().unwrap().sc_duck_amount(), Some(0.625));
    assert!(app.status.contains("62.5 %"), "{}", app.status);

    let start = galley_at_last(&mut app, &ctx, "Amount").expect("amount control").center();
    let end = start + egui::vec2(30.0, 0.0);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
    };
    frame(&mut app, &ctx, vec![egui::Event::PointerMoved(start)]);
    frame(&mut app, &ctx, vec![button(start, true)]);
    frame(&mut app, &ctx, vec![egui::Event::PointerMoved(end)]);
    frame(&mut app, &ctx, vec![button(end, false)]);
    let amount = app.fx_live[0][0].as_ref().unwrap().sc_duck_amount().unwrap();
    assert!(amount > 0.625 && amount <= 1.0, "drag must edit live percent: {amount}");
    assert!(app.status.contains(&fx::fmt_param_value(amount * 100.0, fx::SLOOPER_UNIT_PERCENT)));
    assert!(!egui::Popup::is_any_open(&ctx), "the row does not open a source picker");
}

#[test]
fn v1234_native_fx_sidechain_vocoder_mutes_modulator_feed() {
    let mut app = headless_app("v1234-sc-vocoder");
    let ctx = egui::Context::default();
    app.add_fx_script(0, "vocoder");
    let inst = app.fx_live[0][0].clone().unwrap();
    let k = inst.editor_desc().params.iter().position(|p| p.label == "modulator level").unwrap();
    assert_eq!(inst.param(k), 1.0, "older rows retain the original modulator level");
    assert_eq!(inst.sc_duck_amount(), None, "vocoder owns the key");
    open(&mut app, &ctx, 0, 0);
    click(&mut app, &ctx, "Sidechain on");
    assert_eq!(inst.param(k), 0.0);
    let muted = inst.spawn_fresh(inst.editor_desc()).unwrap();
    click(&mut app, &ctx, "Sidechain off");
    assert_eq!(inst.param(k), 1.0);
    let enabled = inst.spawn_fresh(inst.editor_desc()).unwrap();
    let mut off = [0.0; fx::MAX_PARAMS];
    let mut on = off;
    muted.read_params(&mut off);
    enabled.read_params(&mut on);
    let mut peak = 0.0f32;
    for i in 0..4800 {
        let x = (i as f32 * 0.1).sin() * 0.5;
        // No RT client in the harness; these private instances are owned
        // by this test, with snapshots from the actual UI toggle.
        let silent = unsafe { muted.call_sample_st(x, x, &off, x) };
        assert_eq!(silent, (0.0, 0.0));
        let wet = unsafe { enabled.call_sample_st(x, x, &on, x) };
        peak = peak.max(wet.0.abs()).max(wet.1.abs());
    }
    assert!(peak > 0.001, "the enabled vocoder must respond to a live modulator");
}

#[test]
fn v1234_native_fx_sidechain_bundled_coverage() {
    let mut app = headless_app("v1234-sc-coverage");
    let ctx = egui::Context::default();
    for (file, _) in fx::EXAMPLES {
        let stem = file.strip_suffix(".rs").unwrap();
        app.fx_rows[0].clear();
        app.add_fx_script(0, stem);
        open(&mut app, &ctx, 0, 0);
        assert!(galley_at_last(&mut app, &ctx, "no source, pick in mixer SC").is_some(), "{stem}");
        let has_amount = galley_at_last(&mut app, &ctx, "Amount").is_some();
        assert_eq!(has_amount, stem != "sidechain_comp", "{stem}: only the deprecated script owns its controls");
    }
}

/// The row is host chrome, so it must cost a custom script canvas nothing:
/// compare each track editor with the master one, which has no row.
#[test]
fn v1234_native_fx_sidechain_row_keeps_custom_canvas_height() {
    let canvas = |stem: &str, track: usize| -> Option<f32> {
        let mut app = headless_app("v1234-sc-canvas");
        app.add_fx_script(track, stem);
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        open(&mut app, &ctx, track, 0);
        if !app.fx_editors.last().unwrap().is_custom() {
            return None;
        }
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
            time: Some(super::tests::test_time()),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
        out.textures_delta.clear();
        out.shapes.iter().rev().find_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.fill == crate::kit::KIT_BG => Some(r.rect.intersect(s.clip_rect).height()),
            _ => None,
        })
    };
    let mut seen = 0;
    let mut short = Vec::new();
    for (file, _) in fx::EXAMPLES {
        let stem = file.strip_suffix(".rs").unwrap();
        let Some(with_row) = canvas(stem, 0) else { continue };
        let without = canvas(stem, FX_MASTER).unwrap_or_else(|| panic!("{stem}: no master canvas"));
        seen += 1;
        if with_row < without - 1.0 {
            short.push(format!("{stem}: {with_row} < {without}"));
        }
    }
    assert!(seen > 0, "no bundled custom editor exercised");
    assert!(short.is_empty(), "canvas shortened by the sidechain row: {short:?}");
}
