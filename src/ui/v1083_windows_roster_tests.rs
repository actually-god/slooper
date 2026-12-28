// v1083 (card t_d703de12): the top-bar Windows popup roster hides CLOSED
// dynamic registrations that no toggle can reopen (FX editor / native VST
// editors need their live instance, which is gone) — the same reopenability
// predicate the Ctrl+K roster uses (`win_unreachable`, one home). Open rows
// keep their close checkbox; closed-but-reopenable rows (chain / synth /
// pickers) stay listed.

fn v1083_open_popup(app: &mut App, ctx: &egui::Context) {
    for _ in 0..2 {
        frame(app, ctx, vec![]);
    }
    let w = label_center(app, ctx, "Windows").expect("Windows button");
    click_pt(app, ctx, w);
    frame(app, ctx, vec![]);
}

#[test]
fn v1083_windows_popup_hides_unreachable_closed_rows_keeps_live_close() {
    let mut app = headless_app("v1083roster");
    let ctx = egui::Context::default();
    // Registered-but-closed: three unreachable kinds + one reopenable kind.
    app.dyn_reg(DynKind::Fx(0, 0), "ZZFXGONE".into());
    app.dyn_reg(DynKind::Vst(1), "ZZVSTGONE".into());
    app.dyn_reg(DynKind::VstFx(1, 2), "ZZVSTFXGONE".into());
    app.dyn_reg(DynKind::Chain(0), "ZZCHAINCLOSED".into());
    // A live row: the piano roll is open.
    app.roll_open_or_retarget(None);
    frame(&mut app, &ctx, vec![]);
    for k in [DynKind::Fx(0, 0), DynKind::Vst(1), DynKind::VstFx(1, 2), DynKind::Chain(0)] {
        let i = 4 + app.dyn_wins.iter().position(|w| w.kind == k).expect("registered");
        assert!(!win_visible(&app, i), "{k:?} starts closed");
    }
    v1083_open_popup(&mut app, &ctx);
    for gone in ["ZZFXGONE", "ZZVSTGONE", "ZZVSTFXGONE"] {
        assert!(
            galley_at_last(&mut app, &ctx, gone).is_none(),
            "the unreachable closed row {gone} must not paint in the popup"
        );
    }
    assert!(
        // v1290: a chain row's title follows the live track name, not the
        // string it registered with.
        galley_at_last(&mut app, &ctx, "MIXER CHAIN — track 1").is_some(),
        "a closed but reopenable row stays listed"
    );
    // The live row still lists and its checkbox still closes the window.
    let row = galley_at_last(&mut app, &ctx, "\u{266b} Piano roll").expect("live roll row");
    click_pt(&mut app, &ctx, row.center());
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(app.piano_roll.is_none(), "unchecking the live row closed the roll");
}

/// One predicate, two rosters: the Ctrl+K palette and the popup agree.
#[test]
fn v1083_unreachable_predicate_single_home() {
    let mut app = headless_app("v1083pred");
    app.dyn_reg(DynKind::Fx(0, 0), "a".into());
    app.dyn_reg(DynKind::Chain(0), "b".into());
    let fx = 4 + app.dyn_wins.iter().position(|w| w.kind == DynKind::Fx(0, 0)).unwrap();
    let ch = 4 + app.dyn_wins.iter().position(|w| w.kind == DynKind::Chain(0)).unwrap();
    assert!(win_unreachable(&app, fx), "closed FX editor has no reopen route");
    assert!(!win_unreachable(&app, ch), "closed chain window is reopenable");
    assert!(!win_unreachable(&app, 0), "primaries are never unreachable");
    let src = include_str!("../ui.rs");
    let uses = src.matches(concat!("win_unreachable", "(app, ")).count();
    assert_eq!(uses, 2, "popup roster + Ctrl+K palette both call the one predicate");
}
