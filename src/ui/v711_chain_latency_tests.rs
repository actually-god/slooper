//! v711 (card t_882954a5): the MIXER CHAIN window header shows the chain's
//! total reported plugin latency ("lat N smp (x.x ms)"), hidden at 0, sharing
//! the "Chain (top = first):" row (zero added height, v302 fold law).
use super::tests::{frame, headless_app, test_time};
use super::*;

const SR: u32 = 48_000;

fn fixture_row(bypass: bool) -> ChainRow {
    let fx = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/v710")
        .join(if cfg!(windows) { "v710-lat-vst2.dll" } else { "v710-lat-vst2.so" });
    assert!(fx.is_file(), "v710 fixture missing: {}", fx.display());
    let entry = crate::vsthost::open(&fx, crate::vsthost::VstKind::V2, SR, None)
        .expect("fixture opens")
        .entry;
    ChainRow::Vst {
        state: None,
        path: fx.to_string_lossy().into_owned(),
        kind: crate::vsthost::VstKind::V2,
        plugin_id: None,
        name: "LatFx".into(),
        params: Vec::new(),
        entry: Some(entry),
        open_rx: None,
        program: None,
        bypass,
        sc_srcs: 0,
    }
}

/// Painted text galleys (text, center) of one frame on the 1440x853 viewport.
fn texts(app: &mut App, ctx: &egui::Context) -> Vec<(String, egui::Pos2)> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let v = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                Some((t.galley.text().to_string(), t.pos + t.galley.rect.center().to_vec2()))
            }
            _ => None,
        })
        .collect();
    let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    drop(prims);
    out.textures_delta.clear();
    v
}

fn lat_label(app: &mut App, ctx: &egui::Context) -> Option<(String, egui::Pos2)> {
    texts(app, ctx).into_iter().find(|(t, _)| t.starts_with("lat ") && t.contains(" smp"))
}

fn header_y(app: &mut App, ctx: &egui::Context) -> f32 {
    texts(app, ctx)
        .into_iter()
        .find(|(t, _)| t == "Chain (top = first):")
        .expect("chain header painted")
        .1
        .y
}

fn open_chain(app: &mut App, ctx: &egui::Context) {
    app.open_chain_window(0);
    frame(app, ctx, vec![]);
    frame(app, ctx, vec![]);
}

/// AC1+AC3: loaded fixture -> "lat 100 smp (2.1 ms)" on the SAME row as the
/// header; script-only chain -> absent, and the header y is identical.
#[test]
fn v711_readout_present_for_plugin_absent_for_script_chain_same_row() {
    let ctx = egui::Context::default();
    let mut script = headless_app("v711s");
    script.fx_rows[0].clear();
    script.fx_rows[0].push(ChainRow::Script {
        stem: "chorus".into(),
        params: vec![],
        bypass: false,
        sc_srcs: 0,
        sc_duck_amount: 0.0,
        sc_last_amount: 0.0,
    });
    open_chain(&mut script, &ctx);
    assert!(lat_label(&mut script, &ctx).is_none(), "script-only chain hides the readout");
    let y_script = header_y(&mut script, &ctx);

    let ctx2 = egui::Context::default();
    let mut app = headless_app("v711p");
    app.backend.engine.set_sample_rate(SR);
    app.fx_rows[0].clear();
    app.fx_rows[0].push(fixture_row(false));
    open_chain(&mut app, &ctx2);
    let (txt, pos) = lat_label(&mut app, &ctx2).expect("fixture plugin shows the readout");
    assert_eq!(txt, "lat 100 smp (2.1 ms)", "100 samples @48k");
    let y_plug = header_y(&mut app, &ctx2);
    assert!((pos.y - y_plug).abs() < 3.0, "readout shares the header row: {} vs {}", pos.y, y_plug);
    assert!((y_plug - y_script).abs() < 0.5, "header moved: {y_script} -> {y_plug}");
}

/// AC2: clicking the slot's real "on" button bypasses it -> readout gone;
/// clicking "mute" restores it.
#[test]
fn v711_readout_follows_slot_bypass_click() {
    let ctx = egui::Context::default();
    let mut app = headless_app("v711b");
    app.backend.engine.set_sample_rate(SR);
    app.fx_rows[0].clear();
    app.fx_rows[0].push(fixture_row(false));
    open_chain(&mut app, &ctx);
    assert!(lat_label(&mut app, &ctx).is_some());
    let hy = header_y(&mut app, &ctx);
    let click = |app: &mut App, ctx: &egui::Context, want: &str| {
        let all = texts(app, ctx);
        let hx = all.iter().find(|(t, _)| t == "Chain (top = first):").map(|(_, c)| c.x).unwrap();
        // The slot button is the one nearest the window's header, below it.
        let p = all
            .iter()
            .filter(|(t, c)| t == want && c.y > hy && c.y < hy + 80.0)
            .min_by(|a, b| (a.1.x - hx).abs().total_cmp(&(b.1.x - hx).abs()))
            .map(|(_, c)| *c)
            .unwrap_or_else(|| panic!("no '{want}' under header ({hx},{hy}): {:?}", all.iter().filter(|(t, _)| t == want).collect::<Vec<_>>()));
        frame(app, ctx, vec![egui::Event::PointerMoved(p)]);
        for down in [true, false] {
            frame(
                app,
                ctx,
                vec![egui::Event::PointerButton {
                    pos: p,
                    button: egui::PointerButton::Primary,
                    pressed: down,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
        frame(app, ctx, vec![]);
    };
    click(&mut app, &ctx, "on");
    assert!(
        matches!(&app.fx_rows[0][0], ChainRow::Vst { bypass: true, .. }),
        "click bypassed the slot: status={}",
        app.status
    );
    assert!(lat_label(&mut app, &ctx).is_none(), "bypassed slot adds no latency -> readout hidden");
    click(&mut app, &ctx, "mute");
    assert!(lat_label(&mut app, &ctx).is_some(), "un-bypass brings the readout back");
}

/// Formatting seam: 0 hides; unknown rate drops the ms part; bypass skipped.
#[test]
fn v711_latency_text_format() {
    assert_eq!(chain_latency_text(0, SR), None);
    assert_eq!(chain_latency_text(480, 48_000).as_deref(), Some("lat 480 smp (10.0 ms)"));
    assert_eq!(chain_latency_text(7, 0).as_deref(), Some("lat 7 smp"));
    assert_eq!(chain_rows_latency(&[]), 0);
    assert_eq!(chain_rows_latency(&[fixture_row(false), fixture_row(false)]), 200, "plugins sum");
    assert_eq!(chain_rows_latency(&[fixture_row(false), fixture_row(true)]), 100, "bypassed adds none");
}
