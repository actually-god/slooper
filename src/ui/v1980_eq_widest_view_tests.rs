// v1980 (card t_db0be675): a Parametric EQ window opens zoomed all the way
// out, on +30..-120 dB (helpers: v1314 and v1420 above).

/// The window as it opened, before any zoom input.
fn v1980_assert_widest(app: &mut App, ctx: &egui::Context, what: &str) {
    let f = v1314_probe(app, ctx, vec![]);
    assert_eq!(v1420_range(&f), "+30..-120 dB", "{what}");
    assert_eq!(v1420_faded(app, ctx), ["-"], "{what}: nothing left to zoom out to");
    assert_eq!(f.grid.len(), 6, "{what}: gridlines {:?}", f.grid);
    let mut last = f32::NEG_INFINITY;
    for (lab, y) in ["+30", "0 dB", "-30", "-60", "-90", "-120"].into_iter().zip(&f.grid) {
        let t = f
            .texts
            .iter()
            .find(|t| t.0 == lab && t.1.x < f.graph.left())
            .unwrap_or_else(|| panic!("{what}: label {lab} missing"));
        assert!((t.1.y - y).abs() < 1.0, "{what}: {lab} beside its line");
        // 9 pt labels: 12 px between centres keeps them apart
        assert!(t.1.y - last >= 12.0, "{what}: {lab} crowds the one above");
        last = t.1.y;
    }
}

#[test]
fn v1980_eq_opens_and_reopens_on_the_widest_view() {
    let (mut app, ctx) = v1314_open("v1980open");
    let stored = v1420_params(&app);
    v1980_assert_widest(&mut app, &ctx, "first open");
    // window state only: zooming in does not carry over to the next window
    v1420_go(&mut app, &ctx, 0);
    app.fx_editors.clear(); // closed; opening an open window only raises it
    frame(&mut app, &ctx, vec![]);
    app.open_fx_editor(0, 0);
    for _ in 0..5 {
        frame(&mut app, &ctx, vec![]);
    }
    v1980_assert_widest(&mut app, &ctx, "reopened");
    assert_eq!(v1420_params(&app), stored);
}

/// An install that still has the script opening on +30..-30 dB gets this one
/// at the next scan, and its next window opens on the widest view.
#[test]
fn v1980_eq_existing_install_opens_on_the_widest_view() {
    let (mut app, ctx) = v1314_open("v1980seed");
    let path = app.fx_registry.dir().join("parametric_eq.rs");
    let old = V1308_BUNDLED.replace("VIEW_DEF: usize = VIEWS.len() - 1", "VIEW_DEF: usize = 2");
    assert!(old != V1308_BUNDLED, "VIEW_DEF line not found");
    std::fs::write(&path, &old).unwrap();
    app.rescan_fx();
    assert!(std::fs::read_to_string(&path).unwrap() == V1308_BUNDLED, "script not updated");
    app.open_fx_editor(0, 0);
    for _ in 0..5 {
        frame(&mut app, &ctx, vec![]);
    }
    v1980_assert_widest(&mut app, &ctx, "after the scan");
}
