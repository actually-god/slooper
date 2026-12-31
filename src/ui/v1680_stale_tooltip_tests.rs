//! v1680 (card t_d26719aa): the loop toggle and the chain latency readout
//! must describe current playback: no parking at the project end (v474), and
//! audio clip playback compensates plugin latency (v790) while live input and
//! MIDI playback do not.
use super::tests::{headless_app, moved, test_time};
use super::*;

type Texts = Vec<(String, egui::Pos2)>;

/// One 1440x853 frame; every painted text with its center.
fn paint(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> Texts {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let v = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::Shape::Text(t) => {
                Some((t.galley.text().to_string(), t.pos + t.galley.rect.center().to_vec2()))
            }
            _ => None,
        })
        .collect();
    let _ = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    out.textures_delta.clear();
    v
}

/// Rest the pointer on `p` until a tooltip starting with `head` paints.
fn tip(app: &mut App, ctx: &egui::Context, p: egui::Pos2, head: &str) -> String {
    paint(app, ctx, vec![moved(p)]);
    (0..70)
        .find_map(|_| paint(app, ctx, vec![]).into_iter().find(|(t, _)| t.starts_with(head)))
        .unwrap_or_else(|| panic!("no tooltip starting {head:?} at {p:?}"))
        .0
}

#[test]
fn v1680_loop_hover_says_playback_rolls_on() {
    let ctx = egui::Context::default();
    let mut app = headless_app("v1680loop");
    for _ in 0..3 {
        paint(&mut app, &ctx, vec![]);
    }
    let row = paint(&mut app, &ctx, vec![]);
    let snap_y = row.iter().find(|(t, _)| t == "snap").expect("grid toolbar painted").1.y;
    // The transport paints a "loop" caption too: take the one on the snap row.
    let p = row
        .iter()
        .find(|(t, c)| t == "loop" && (c.y - snap_y).abs() < 8.0)
        .expect("loop toggle on the grid toolbar")
        .1;
    let t = tip(&mut app, &ctx, p, "Wrap the playhead");
    assert!(t.contains("rolls on past the project end until STOP"), "loop off never stops: {t}");
    assert!(!t.contains("parking"), "retired v474 behaviour: {t}");
}

#[test]
fn v1680_chain_latency_hover_covers_clips_and_live_input() {
    const SR: u32 = 48_000;
    let ctx = egui::Context::default();
    let mut app = headless_app("v1680lat");
    app.backend.engine.set_sample_rate(SR);
    let fx = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/v710")
        .join(if cfg!(windows) { "v710-lat-vst2.dll" } else { "v710-lat-vst2.so" });
    let entry = crate::vsthost::open(&fx, crate::vsthost::VstKind::V2, SR, None)
        .expect("fixture opens")
        .entry;
    app.fx_rows[0] = vec![ChainRow::Vst {
        state: None,
        path: fx.to_string_lossy().into_owned(),
        kind: crate::vsthost::VstKind::V2,
        plugin_id: None,
        name: "LatFx".into(),
        params: Vec::new(),
        entry: Some(entry),
        open_rx: None,
        program: None,
        bypass: false,
        sc_srcs: 0,
    }];
    app.open_chain_window(0);
    for _ in 0..3 {
        paint(&mut app, &ctx, vec![]);
    }
    let p = paint(&mut app, &ctx, vec![])
        .into_iter()
        .find(|(t, _)| t == "lat 100 smp (2.1 ms)")
        .expect("latency readout painted")
        .1;
    let t = tip(&mut app, &ctx, p, "Total reported latency");
    for want in [
        "Exports compensate it",
        "audio clip playback unless the track is routed to or from another track or keys a sidechain",
        "Live input and MIDI playback are not compensated",
    ] {
        assert!(t.contains(want), "missing {want:?}: {t}");
    }
}
