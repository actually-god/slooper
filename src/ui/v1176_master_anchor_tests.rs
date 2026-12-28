use super::*;
use super::tests::frame;

#[test]
fn v1176_master_anchors_follow_panel_visibility_across_float() {
    let mut app = tests::headless_app("v1176master");
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    app.show_rack = false;
    app.show_binds = false;
    app.show_midi = false;
    app.show_mixer = false;
    app.show_master = true;

    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    let docked = [app.mix_geom.master_meter, app.mix_geom.master_fader];
    assert!(docked.iter().all(|r| r.width() > 1.0 && r.height() > 1.0), "docked: {docked:?}");

    app.show_master = false;
    frame(&mut app, &ctx, vec![]);
    assert_eq!([app.mix_geom.master_meter, app.mix_geom.master_fader], [egui::Rect::NOTHING; 2]);

    let idx = app.dyn_reg(DynKind::Master, "MASTER OUT".into());
    undock_to(&mut app, idx, [160.0, 100.0]);
    app.show_master = true;
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    let floated = [app.mix_geom.master_meter, app.mix_geom.master_fader];
    assert!(floated.iter().all(|r| r.width() > 1.0 && r.height() > 1.0), "floated: {floated:?}");
    for (old, new) in docked.into_iter().zip(floated) {
        assert!((new.center().x - old.center().x).abs() > 50.0, "anchor reused dock geometry: {old:?} -> {new:?}");
    }

    app.show_master = false;
    frame(&mut app, &ctx, vec![]);
    assert_eq!([app.mix_geom.master_meter, app.mix_geom.master_fader], [egui::Rect::NOTHING; 2]);
}
