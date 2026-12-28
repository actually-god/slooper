// v1340 (card t_cbcfc06f): the transport bar.beat readout follows the time
// sections. The expected bar.beat comes from `grid_lines`, the list the ruler
// paints from; the top-bar galley is read back from a real frame.

use super::tests::{galley_at, headless_app};
use super::*;
use crate::mcp::testkit::structured;
use serde_json::json;

const SR: u32 = 48_000;
/// One beat / one 4/4 bar at 120 bpm.
const BEAT: u64 = 24_000;
const BAR: u64 = 4 * BEAT;
/// One beat of section 2 (90 bpm, 3 beats).
const BEAT2: u64 = 32_000;

fn rig(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    app.sample_rate = SR;
    app.backend.engine.set_sample_rate(SR);
    app.metro_bpm = "120".into();
    app.metro_num = "4".into();
    (app, egui::Context::default())
}

/// Section 2 starts on bar 3 at 90 bpm, 3 beats a bar.
fn two_sections(app: &mut App) {
    let mut map = app.tempo_now();
    let i = map.insert(2).unwrap();
    map.set(i, 90, 3, 4, 1).unwrap();
    app.set_tempo_map(map);
}

/// The ruler's own 1-based bar.beat at `pos`: the last bar line at or before
/// it, then the beat lines passed since that bar line.
fn ruler_bar_beat(app: &App, pos: u64) -> (u64, u64) {
    let map = app.tempo_compiled().expect("two sections compile a map");
    let lines = map.grid_lines(0.0, pos as f64 + 1.0, 1.0, None);
    let (mut bar, mut beat) = (0, 0);
    for l in lines.iter().filter(|l| l.s <= pos as f64 + 1e-6) {
        match l.kind {
            crate::tempo::GridKind::Bar => (bar, beat) = (u64::from(l.bar) + 1, 1),
            _ => beat += 1,
        }
    }
    (bar, beat)
}

fn readout_at(app: &mut App, pos: u64) -> String {
    app.backend.engine.seek_to(pos);
    pos_label(app).split_whitespace().next().unwrap().into()
}

#[test]
fn v1340_readout_single_section_unchanged() {
    let (mut app, ctx) = rig("v1340-single");
    for (pos, want) in [
        (0, "1.1"),
        (BEAT - 1, "1.1"),
        (BEAT, "1.2"),
        (BAR, "2.1"),
        (2 * BAR + 3 * BEAT, "3.4"),
        (7 * BAR + 2 * BEAT + 5, "8.3"),
    ] {
        assert_eq!(readout_at(&mut app, pos), want, "sample {pos}");
    }
    app.backend.engine.seek_to(2 * BAR + BEAT);
    assert!(
        galley_at(&mut app, &ctx, "3.2  0:04.5").is_some(),
        "top bar paints the readout"
    );
}

#[test]
fn v1340_readout_matches_ruler_across_sections() {
    let (mut app, ctx) = rig("v1340-multi");
    two_sections(&mut app);
    let s2 = 2 * BAR;
    for (pos, want) in [
        (0, "1.1"),
        (s2 - 1, "2.4"),
        (s2, "3.1"),
        (s2 + BEAT2 - 1, "3.1"),
        (s2 + BEAT2, "3.2"),
        (s2 + 3 * BEAT2, "4.1"),
        (s2 + 8 * BEAT2 + 7, "5.3"),
    ] {
        let (bar, beat) = ruler_bar_beat(&app, pos);
        assert_eq!(format!("{bar}.{beat}"), want, "ruler at sample {pos}");
        assert_eq!(readout_at(&mut app, pos), want, "readout at sample {pos}");
    }
    app.backend.engine.seek_to(s2 + 3 * BEAT2);
    assert!(
        galley_at(&mut app, &ctx, "4.1  0:06.0").is_some(),
        "top bar paints the section-aware readout"
    );
}

#[test]
fn v1340_mcp_transport_bar_follows_sections() {
    let (mut app, _ctx) = rig("v1340-mcp");
    two_sections(&mut app);
    // bar -> sample -> bar, on both sides of the section boundary.
    for (bar, sample) in [
        (1, 0),
        (2, BAR),
        (3, 2 * BAR),
        (5, 2 * BAR + 2 * 3 * BEAT2),
    ] {
        let row = structured(&mut app, "transport.set", json!({ "bar": bar }))["transport"].take();
        assert_eq!(row["position"], json!(sample), "bar {bar}: {row}");
        assert_eq!(
            (&row["bar"], &row["beat"]),
            (&json!(bar), &json!(1)),
            "bar {bar}: {row}"
        );
    }
    let row = structured(
        &mut app,
        "transport.set",
        json!({ "position": 2 * BAR + 4 * BEAT2 }),
    )["transport"]
        .take();
    assert_eq!(
        (&row["bar"], &row["beat"]),
        (&json!(4), &json!(2)),
        "{row}"
    );
    // A tempo with fractional beat samples: every bar seek still reads back.
    let mut map = app.tempo_now();
    map.set(1, 97, 7, 8, 1).unwrap();
    app.set_tempo_map(map);
    for bar in 1..40u64 {
        let row = structured(&mut app, "transport.set", json!({ "bar": bar }))["transport"].take();
        assert_eq!(
            (&row["bar"], &row["beat"]),
            (&json!(bar), &json!(1)),
            "bar {bar}: {row}"
        );
    }
}
