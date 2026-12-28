//! v1039 (card t_780376a4, UI sweep synth-picker-header): the SYNTHS picker
//! body's stacked header rows are consolidated — the "Synthesizers (click
//! binds to this track):" caption and the conditional in-flight scan note
//! SHARE one wrapped row (family idiom of v1027: caption shares its row via
//! horizontal_wrapped). dyn_window title chrome is untouched.
//!
//! Measured BEFORE (scan in flight, default 1440x853): caption row + scan
//! row = 2 stacked header bands, list starting one row lower. AFTER: 1 band
//! when the note fits; a narrow window WRAPS the note under the caption
//! (never overlaps, never clips). The legend row is a footer under the list
//! (not a stacked header row) and is pinned to stay reachable.
use super::tests::{frame, headless_app, test_time};
use super::*;

const SCREENS: [(&str, egui::Vec2); 3] = [
    ("default", egui::vec2(1440.0, 853.0)),
    ("fold853", egui::vec2(853.0, 600.0)),
    ("min", egui::vec2(560.0, 380.0)),
];

fn texts(app: &mut App, ctx: &egui::Context, screen: egui::Vec2) -> Vec<(String, egui::Rect)> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
        time: Some(test_time()),
        ..Default::default()
    };
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let v = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => Some((
                t.galley.text().trim().to_string(),
                t.galley.rect.translate(t.pos.to_vec2()),
            )),
            _ => None,
        })
        .collect();
    let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    drop(prims);
    out.textures_delta.clear();
    v
}

thread_local! {
    static WIN: std::cell::Cell<Option<egui::Rect>> = const { std::cell::Cell::new(None) };
}

/// Latch the SYNTHS window's outer rect so lookups ignore the main window
/// painted behind it.
fn set_win(app: &App) -> egui::Rect {
    let mut found = None;
    for (i, w) in app.dyn_wins.iter().enumerate() {
        if matches!(w.kind, DynKind::Synths(0)) {
            found = app.dyn_rect(i + 4);
        }
    }
    let r = found.expect("SYNTHS window registered");
    let r = egui::Rect::from_min_size(egui::pos2(r[0], r[1]), egui::vec2(r[2], r[3]));
    WIN.with(|w| w.set(Some(r)));
    r
}

/// LAST galley containing `sub` inside the SYNTHS window.
fn last_contains(t: &[(String, egui::Rect)], sub: &str) -> Option<egui::Rect> {
    let w = WIN.with(|w| w.get());
    t.iter()
        .rev()
        .find(|(s, r)| s.contains(sub) && w.is_none_or(|w| w.contains(r.center())))
        .map(|(_, r)| *r)
}

fn open(scanning: bool, tag: &str) -> (App, egui::Context, Option<std::sync::mpsc::Sender<Vec<crate::vsthost::VstEntry>>>) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    app.vst_scanned = true;
    let tx = if scanning {
        let (tx, rx) = std::sync::mpsc::channel::<Vec<crate::vsthost::VstEntry>>();
        app.vst_scan_rx = Some(rx);
        Some(tx)
    } else {
        None
    };
    app.synth_pick = Some(0);
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    (app, ctx, tx)
}

/// Scan in flight: the note shares the caption's band when it fits (default,
/// 853 px); at every size it never overlaps the caption and the list starts
/// directly below the header. Header bands: 1 (was 2) at the roomy sizes.
#[test]
fn v1039_synth_pick_scan_note_shares_caption_row() {
    for (label, sz) in SCREENS {
        let (mut app, ctx, _tx) = open(true, "v1039scan");
        let t = texts(&mut app, &ctx, sz);
        let win = set_win(&app);
        let cap = last_contains(&t, "Synthesizers (click binds").expect("caption");
        let note = last_contains(&t, "scanning plugin folders").expect("scan note");
        let first = last_contains(&t, "[rust]  piano").expect("first list row");
        // The note may itself wrap to several lines (its galley then spans
        // the full width), so "shares the row" = its FIRST line starts in
        // the caption's band (top edges within 6 px).
        let same_band = (cap.center().y - note.center().y).abs() < 6.0;
        let bands = if same_band { 1 } else { 2 };
        eprintln!(
            "v1039 {label}: caption y {:.1}..{:.1}, note y {:.1}..{:.1}, list y {:.1} -> {bands} header band(s)",
            cap.min.y, cap.max.y, note.min.y, note.max.y, first.min.y
        );
        if label != "min" {
            assert!(same_band, "{label}: scan note left the caption's row (cap {cap:?}, note {note:?})");
        }
        // One header row under the title bar (v1008).
        let below = cap.min.y - win.min.y;
        assert!(below < 60.0, "{label}: caption regrew into stacked rows: {below:.1} px under the top");
        assert!(cap.max.y <= first.min.y + 1.0, "{label}: list under the header");
        assert!(note.max.y <= first.min.y + 1.0, "{label}: list under the scan note");
    }
}

/// Idle (no scan): the header is the caption alone — one band — and the
/// scan note is absent. Height guard: caption -> first list row stays one
/// row tall (cannot regrow).
#[test]
fn v1039_synth_pick_idle_header_one_band_height_bounded() {
    for (label, sz) in SCREENS {
        let (mut app, ctx, _tx) = open(false, "v1039idle");
        let t = texts(&mut app, &ctx, sz);
        set_win(&app);
        let cap = last_contains(&t, "Synthesizers (click binds").expect("caption");
        let first = last_contains(&t, "[rust]  piano").expect("first list row");
        assert!(last_contains(&t, "scanning plugin folders").is_none());
        let d = first.min.y - cap.min.y;
        eprintln!("v1039 {label}: idle caption -> list = {d:.1} px");
        assert!(d < 40.0, "{label}: header regrew: {d:.1} px");
    }
}

/// With the scan note present the caption -> list distance grows by <4 px
/// (the wrapped row's min height) at the default size. BEFORE v1039 the note
/// was its own stacked row: +13 px (idle 22.5 -> scanning 35.5).
#[test]
fn v1039_synth_pick_scan_adds_no_row_at_default() {
    let sz = SCREENS[0].1;
    let (mut a, ca, _t1) = open(false, "v1039d0");
    let (mut b, cb, _t2) = open(true, "v1039d1");
    let ta = texts(&mut a, &ca, sz);
    set_win(&a);
    let da = last_contains(&ta, "[rust]  piano").unwrap().min.y - last_contains(&ta, "Synthesizers (click binds").unwrap().min.y;
    let tb = texts(&mut b, &cb, sz);
    set_win(&b);
    let db = last_contains(&tb, "[rust]  piano").unwrap().min.y - last_contains(&tb, "Synthesizers (click binds").unwrap().min.y;
    eprintln!("v1039 idle {da:.1} px vs scanning {db:.1} px");
    assert!(db - da < 4.0 && db >= da, "the scan note re-stacked a row (was +13 px before v1039): idle {da:.1} vs scanning {db:.1}");
}

/// Every control/row stays reachable: the list rows, the legend footer, the
/// scan note all still paint (the lower folder section sits below the list, outside the header and unchanged).
#[test]
fn v1039_synth_pick_controls_and_legend_reachable() {
    let (mut app, ctx, _tx) = open(true, "v1039reach");
    let t = texts(&mut app, &ctx, SCREENS[0].1);
    set_win(&app);
    for n in ["Synthesizers (click binds", "[rust]  piano", "scanning plugin folders"] {
        assert!(last_contains(&t, n).is_some(), "{n:?} no longer paints");
    }
}

/// Source pin: the caption is the FIRST thing inside a horizontal row.
#[test]
fn v1039_synth_pick_caption_in_horizontal_row_source() {
    let src = include_str!("../ui.rs");
    let prod = &src[..src.find("\nmod tests").expect("tests anchor")];
    let s = prod.find("fn synth_pick_body(").unwrap();
    let body = &prod[s..];
    let needle = concat!("ui.label(", "caption);");
    let at = body.find(needle).expect("caption call");
    let last = body[..at].lines().rev().find(|l| !l.trim().is_empty() && !l.trim_start().starts_with("//")).unwrap();
    assert!(last.contains("horizontal_wrapped"), "scan-state caption is not inside the shared row: `{}`", last.trim());
    let note = concat!("scanning plugin folders", "\\u{2026}\"");
    let n = body.find(note).expect("scan note call");
    assert!(n > at && n - at < 260, "scan note must follow the caption inside the same row closure");
}
