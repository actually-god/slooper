//! v1740 (card t_b74337db): the track head menu no longer offers the record
//! group. A record press on a multi-selection arms every selected track
//! (v1305), so the group had nothing left to do.
use super::tests::{frame, galley_centers, headless_app, painted_texts, rmb, v335_float_columns};
use super::*;

/// The rows the menu adds to the frame, top to bottom (submenu arrows dropped).
fn menu_rows(app: &mut App, ctx: &egui::Context, head: egui::Pos2) -> Vec<String> {
    let mut before = painted_texts(app, ctx);
    rmb(app, ctx, head);
    frame(app, ctx, vec![]);
    painted_texts(app, ctx)
        .into_iter()
        .filter(|t| t != "\u{23f5}")
        .filter(|t| match before.iter().position(|b| b == t) {
            Some(i) => {
                before.swap_remove(i);
                false
            }
            None => true,
        })
        .collect()
}

/// A fresh app with tracks 1 and 2 selected and the mixer strips in view.
fn rig(tag: &str, solo: bool) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    app.show_master = false;
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    app.select_track_click(1, true, false);
    if solo {
        app.backend.engine.set_track_solo(0, true);
    }
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    assert_eq!(app.track_sel, [0, 1]);
    (app, ctx)
}

#[test]
fn v1740_track_head_menu_has_no_record_group_entries() {
    for solo in [false, true] {
        let mut want = vec!["Rename\u{2026}", "Track color", "Read only", "Clip crossfade", "Track templates\u{2026}"];
        if solo {
            want.insert(3, "Unsolo all");
        }
        // The docked mixer strip.
        let (mut app, ctx) = rig(&format!("v1740strip{solo}"), solo);
        let heads: Vec<_> = galley_centers(&mut app, &ctx, "Track 2", true)
            .into_iter()
            .filter(|p| p.x > 1000.0 && p.y < 853.0)
            .collect();
        assert_eq!(heads.len(), 1, "one strip header: {heads:?}");
        assert_eq!(menu_rows(&mut app, &ctx, heads[0]), want, "strip, solo {solo}");
        // The mix page column.
        let (mut app, ctx) = rig(&format!("v1740col{solo}"), solo);
        v335_float_columns(&mut app, [200.0, 60.0, 620.0, 600.0]);
        for _ in 0..4 {
            frame(&mut app, &ctx, vec![]);
        }
        let head = app.mix_geom.head[1];
        assert!(head.is_positive(), "column 2 painted: {head:?}");
        assert_eq!(menu_rows(&mut app, &ctx, head.center()), want, "column, solo {solo}");
    }
}
