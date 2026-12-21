// v1088 (t_7538226e): keep the one reset action with its loudness readouts.
#[test]
fn v1088_master_reset_stays_with_lufs_through_the_fold() {
    let mut app = headless_app("v1088_lufs_reset");
    let ctx = egui::Context::default();
    clear_canvas(&mut app);
    app.show_master = true;
    app.show_mixer = false;
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    let mi = app.dyn_wins.iter().position(|w| w.kind == DynKind::Master)
        .expect("MASTER OUT registered");

    // Match entire painted labels in one 853px frame. A text shape alone
    // can survive outside the clip edge, so also check the button's clip.
    let inspect = |app: &mut App, lean: bool| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1440.0, 853.0),
                )),
                time: Some(test_time()),
                ..Default::default()
            },
            |ui| app.ui_root(ui),
        );
        let galleys = |label: &str| {
            out.shapes
                .iter()
                .filter_map(|cs| match &cs.shape {
                    egui::epaint::Shape::Text(t) if t.galley.text() == label => Some((
                        t.galley.rect.translate(t.pos.to_vec2()),
                        cs.clip_rect,
                    )),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let resets = galleys("reset I");
        let [(reset, clip_rect)] = resets.as_slice() else {
            panic!("MASTER OUT must paint exactly one reset at lean={lean}: {resets:?}");
        };
        let (reset, clip_rect) = (*reset, *clip_rect);
        let integrated = galleys("INTEGRATED")[0].0;
        let lra = galleys("LRA");
        let short_term = galleys("SHORT-TERM");
        ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        out.textures_delta.clear();

        let meter = app.mix_geom.master_meter;
        assert!(meter.is_positive(), "master meter painted: {meter:?}");
        assert!(reset.left() > meter.right(), "reset must be right of meter: {reset:?} vs {meter:?}");
        assert!(clip_rect.contains_rect(reset), "reset must not be clipped: {reset:?} vs {clip_rect:?}");
        assert!(reset.top() >= integrated.bottom(), "reset must be below INTEGRATED");
        let last_row = if lean {
            assert!(lra.is_empty() && short_term.is_empty(), "secondary rows should fold");
            integrated
        } else {
            assert_eq!(lra.len(), 1, "full-size LRA row must paint");
            lra[0].0
        };
        assert!(reset.top() >= last_row.bottom() && reset.left() < last_row.right(),
            "reset must be below the last row in the LUFS column: {reset:?} vs {last_row:?}");
        reset.center()
    };
    inspect(&mut app, false);

    // Exercise the smallest float with a lit clip LED and non-empty reads.
    app.dyn_wins[mi].dock = [0, 1, 0];
    app.dyn_wins[mi].rect = [300.0, 200.0, 240.0, 130.0];
    let mut meter = crate::meter::MasterMeter::new(48_000);
    let mut tone = Vec::with_capacity(2 * 48_000);
    for n in 0..48_000 {
        let s = 0.15 * (n as f32 * std::f32::consts::TAU / 48.0).sin();
        tone.extend_from_slice(&[s, s]);
    }
    for _ in 0..4 {
        meter.feed(&tone);
    }
    meter.feed(&[1.0, -1.0]);
    app.meter_i = meter.lufs.integrated();
    app.meter_lra = meter.lufs.lra();
    assert!(app.meter_i.is_some() && app.meter_lra.is_some() && meter.clip, "fixture seeded");
    app.meter_state = Some(meter);
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    assert_eq!(app.dyn_wins[mi].rect[2..], [240.0, 130.0], "minimum footprint");
    let reset = inspect(&mut app, true);
    let tip = "Reset integrated loudness + LRA and the clip LED \u{b7} start a fresh measurement pass.";
    let texts = hover_until_tip(&mut app, &ctx, reset, &[tip]);
    assert!(texts.iter().any(|t| t == tip), "reset keeps its tooltip: {texts:?}");

    let reset = inspect(&mut app, true);
    click_pt(&mut app, &ctx, reset);
    frame(&mut app, &ctx, vec![]);
    let meter = app.meter_state.as_ref().expect("meter remains live");
    assert!(meter.lufs.integrated().is_none() && meter.lufs.lra().is_none(), "history reset");
    assert!(app.meter_i.is_none() && app.meter_lra.is_none(), "displayed readings reset");
    assert!(!meter.clip, "clip LED cleared");
    assert_eq!(app.status, "integrated loudness + clip LED reset \u{2014} new measurement started");
}
