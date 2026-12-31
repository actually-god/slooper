//! v1066 (card t_add6f3ce): the synth picker manages plugin folders IN PLACE.
//! The "Plugin folders" block (caption + Add folder… + per-folder x + scan
//! note) is ONE renderer, `plugin_folders_block`, shared by the MIXER CHAIN
//! window and the synth picker (law 6). Pins drive the real windows through
//! ui_root (the picker float is grown tall first: its folder list sits below its 460 px default)
//! and read painted galleys; clicks are press+release in separate frames.
use super::tests::{headless_app, test_time};
use super::*;

const SZ: egui::Vec2 = egui::vec2(1440.0, 853.0);

fn run(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SZ)),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let v = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                Some((t.galley.text().to_string(), t.galley.rect.translate(t.pos.to_vec2())))
            }
            _ => None,
        })
        .collect();
    let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    drop(prims);
    out.textures_delta.clear();
    v
}

/// Settle; the picker's float is first grown tall (its folder block sits below
/// the 460 px default height; the chain window shows its block at once).
fn settle(app: &mut App, ctx: &egui::Context) -> Vec<(String, egui::Rect)> {
    for _ in 0..4 {
        run(app, ctx, vec![]);
    }
    if app.synth_pick.is_some() {
        if let Some(n) = app.dyn_wins.iter().position(|w| w.kind == DynKind::Synths(0)) {
            let r = app.dyn_wins[n].rect;
            let big = [r[0], r[1], r[2], 1100.0];
            app.dyn_wins[n].rect = big;
            app.request_float_rect(4 + n, big);
            for _ in 0..4 {
                run(app, ctx, vec![]);
            }
        }
    }
    let mut t = run(app, ctx, vec![]);
    for _ in 0..3 {
        t = run(app, ctx, vec![]);
    }
    t
}

fn open(which: &str, tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    run(&mut app, &ctx, vec![]);
    app.vst_scanned = true; // no async scan kicked off by the open
    if which == "picker" {
        app.synth_pick = Some(0);
    } else {
        app.open_chain_window(0);
    }
    (app, ctx)
}

fn click(app: &mut App, ctx: &egui::Context, p: egui::Pos2) {
    let b = egui::PointerButton::Primary;
    let mods = egui::Modifiers::NONE;
    run(
        app,
        ctx,
        vec![
            egui::Event::PointerMoved(p),
            egui::Event::PointerButton { pos: p, button: b, pressed: true, modifiers: mods },
        ],
    );
    run(
        app,
        ctx,
        vec![egui::Event::PointerButton { pos: p, button: b, pressed: false, modifiers: mods }],
    );
}

fn find(all: &[(String, egui::Rect)], t: &str) -> Option<egui::Rect> {
    all.iter().find(|(k, _)| k == t).map(|(_, r)| *r)
}

/// Both windows paint the caption + "Add folder…" + a per-folder "×" for each
/// user folder; the retired cross-reference copy is gone.
#[test]
fn v1066_both_windows_paint_add_folder_and_x_list() {
    for (which, tag) in [("picker", "v1066p"), ("chain", "v1066c")] {
        let (mut app, ctx) = open(which, tag);
        app.vst_dirs = vec!["/tmp/v1066-a".into(), "/tmp/v1066-b".into()];
        let all = settle(&mut app, &ctx);
        if find(&all, "Plugin folders:").is_none() {
            let w = app.dyn_wins.iter().find(|w| w.kind == DynKind::Synths(0)).map(|w| w.rect);
            let tail: Vec<_> = all.iter().rev().take(14).collect();
            eprintln!("DIAG {which}: win rect {w:?} tail {tail:?}");
        }
        let names: Vec<&String> = all.iter().map(|(k, _)| k).collect();
        let _ = &names;
        assert!(find(&all, "Plugin folders:").is_some(), "{which}: caption missing");
        assert!(find(&all, "Add folder\u{2026}").is_some(), "{which}: Add folder… missing");
        assert!(find(&all, "/tmp/v1066-a").is_some(), "{which}: user folder row missing");
        assert_eq!(
            all.iter().filter(|(k, _)| k == "\u{d7}").count(),
            2,
            "{which}: one × per user folder"
        );
        assert!(
            !all.iter().any(|(k, _)| k.contains("add your own folders")),
            "{which}: the cross-reference copy must be gone"
        );
    }
}

/// Removing a folder with the × in EITHER window updates the shared list the
/// other window paints, flags a rescan (vst_scanned) and echoes the status.
#[test]
fn v1066_remove_in_either_window_syncs_and_echoes() {
    for (from, other) in [("picker", "chain"), ("chain", "picker")] {
        let (mut app, ctx) = open(from, &format!("v1066x{from}"));
        app.vst_dirs = vec!["/tmp/v1066-keep".into(), "/tmp/v1066-drop".into()];
        let all = settle(&mut app, &ctx);
        let row = find(&all, "/tmp/v1066-drop").expect("second folder row paints");
        let x = all
            .iter()
            .filter(|(k, r)| k == "\u{d7}" && (r.center().y - row.center().y).abs() < 6.0)
            .map(|(_, r)| r.center())
            .next()
            .expect("× on the dropped folder's row");
        click(&mut app, &ctx, x);
        assert_eq!(app.vst_dirs, vec!["/tmp/v1066-keep".to_string()], "{from}: remove took");
        assert!(!app.vst_scanned, "{from}: remove must flag a rescan");
        assert_eq!(
            app.status, "plugin folder removed \u{b7} /tmp/v1066-drop \u{b7} rescanning",
            "{from}: status echo"
        );
        // The OTHER window paints the updated shared list.
        app.synth_pick = if other == "picker" { Some(0) } else { None };
        app.chain_wins.clear();
        if other == "chain" {
            app.open_chain_window(0);
        }
        app.vst_scanned = true;
        let all = settle(&mut app, &ctx);
        assert!(find(&all, "/tmp/v1066-keep").is_some(), "{other}: kept folder still listed");
        assert!(find(&all, "/tmp/v1066-drop").is_none(), "{other}: removed folder gone");
    }
}

/// Source pin: ONE definition of the renderer, called from BOTH windows, and
/// the retired cross-reference copy is not in prod source.
#[test]
fn v1066_single_renderer_source_pin() {
    let src = include_str!("../ui.rs");
    let prod = &src[..src.find("\nmod tests").expect("tests anchor")];
    // concat! so this test file can never match its own needles.
    let def = concat!("fn plugin_folders_", "block(");
    let call = concat!("plugin_folders_", "block(ui, app,");
    assert_eq!(prod.matches(def).count(), 1, "exactly one renderer definition");
    for body in ["fn chain_win_body(", "fn synth_pick_body("] {
        let s = prod.find(body).unwrap();
        let rest = &prod[s..];
        let e = rest[body.len()..].find("\nfn ").map_or(rest.len(), |i| i + body.len());
        let region = &rest[..e];
        assert!(
            region.lines().any(|l| !l.trim_start().starts_with("//") && l.contains(call)),
            "{body} must call the shared renderer"
        );
        // Neither window keeps its own Add-folder / remove twin.
        for twin in [concat!("\"Add folder", "\\u{2026}\""), "Remove this folder"] {
            assert!(!region.contains(twin), "{body} still carries a twin: {twin}");
        }
    }
    let at = prod.find(def).unwrap();
    let region = &prod[at..at + 3000];
    assert!(region.contains("Add folder"), "renderer owns Add folder…");
    assert!(region.contains("Remove this folder"), "renderer owns the × hover");
    assert!(
        !prod.contains(concat!("add your own folders to the list in the MIXER", " CHAIN window")),
        "cross-reference copy must be retired"
    );
}
