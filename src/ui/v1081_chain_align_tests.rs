// v1081 (card t_0db40abf, UI sweep panels-align-a): MIXER CHAIN label /
// control alignment, measured on the painted frames (the v1077/v1080 idiom:
// label = galley rect, control = painted widget frame; tolerance 1 px = the
// card criterion, bare literals so no local const is minted for the v176
// geometry tripwire).
//
// ROW GROUPS (measured before == after at the card widths — the window
// already satisfies the axis after the v594/v80/v1027/v1078 chain, so this
// card ships the MEASUREMENT as a pin; the card's "layout only" rule: never
// move what is already aligned):
//   SLOT ROWS: the [tag] LABEL column is ONE left edge across every row, and
//     the right_to_left ACTION cluster is ONE column — the × right edge sits
//     on one x every row — at a constant 21 px pitch with equal galley
//     heights. The name / mute-on button / state-note start x VARIES WITH
//     CONTENT (plugin-name + tag width): that is FLOWING content in a list of
//     independent items, NOT a label/control column — the v1080 ruling
//     ("describe + hex ... start x varies with content and is NOT a
//     label/control column"). Forcing it into fixed columns would truncate
//     the plugin names, the redesign the UI doctrine forbids.
//   LEFT COLUMN: the header caption, the effects-folder caption, the
//     plugin-folders caption and the notes all start on ONE x (the window's
//     left padding; spread 0.0).
// ROW-GROUP BASELINES: the effects-folder caption + Browse/Apply/Rescan,
// the plugin-folders caption + Add folder/Rescan Plugins and the add row
// (+ effect / + VST plugin / Add template) each share ONE centre line
// (<= 1 px).
// No sliders exist on this window (its controls are combos + buttons).
//
// The MINIMUM width (240 px — the chain window's [240,120] floor) asserts the
// [tag] column + pitch only: at that width the slot row's horizontal budget
// culls the × / arrow cluster and the row-group captions wrap (v1027), so the
// action-column and baseline clauses are measured at the default + 853-px
// widths where the full row paints. The card's minimum-width clause is the
// OVERLAP rule, trivially satisfied by a zero-pixel-delta lane and already
// pinned by v1032's sweep at [240,120].
type V1081Paint = Vec<(String, f32, egui::Color32, egui::Rect)>;

/// One un-loaded VST slot (entry: None) — renders its [tag] + name with the
/// "× not loaded" note; no plugin file / async scan needed (hermetic).
fn v1081_vst(kind: crate::vsthost::VstKind, name: &str) -> ChainRow {
    ChainRow::Vst {
        path: format!("/p/{}.so", name.to_lowercase().replace(' ', "_")),
        kind,
        plugin_id: None,
        name: name.into(),
        params: vec![],
        entry: None,
        open_rx: None,
        state: None,
        program: None,
        bypass: false,
        sc_srcs: 0,
    }
}

/// Six slots spanning the tag widths ([fx] 31 px vs [VST3]/[VST2] 47 px) and
/// the name widths (short "EQ" vs long "Klanghelm MJUC jr"), so the column
/// assertions cannot pass on a uniform list.
fn v1081_rows() -> Vec<ChainRow> {
    vec![
        ChainRow::Script {
            stem: "v1081_gate".into(),
            params: vec![],
            bypass: false,
            sc_srcs: 0,
            sc_duck_amount: 0.0,
            sc_last_amount: 0.0,
        },
        ChainRow::Script {
            stem: "v1081_a_much_longer_effect_name".into(),
            params: vec![],
            bypass: false,
            sc_srcs: 0,
            sc_duck_amount: 0.0,
            sc_last_amount: 0.0,
        },
        ChainRow::Script {
            stem: "v1081_dly".into(),
            params: vec![],
            bypass: true,
            sc_srcs: 0,
            sc_duck_amount: 0.0,
            sc_last_amount: 0.0,
        },
        v1081_vst(crate::vsthost::VstKind::V3, "Klanghelm MJUC jr"),
        v1081_vst(crate::vsthost::VstKind::V2, "deadplug"),
        v1081_vst(crate::vsthost::VstKind::V3, "EQ"),
    ]
}

/// Painted galleys (text, px, colour, rect) + frame rects ("R", radius,
/// fill, rect) of the seeded CHAIN window at `screen` with its float at
/// `rect` (the v1027/v1080 recipe), filtered to the window rect.
fn v1081_open(tag: &str, screen: egui::Vec2, rect: [f32; 4]) -> V1081Paint {
    let ctx = egui::Context::default();
    let mut app = headless_app(tag);
    app.show_rack = false;
    app.show_binds = false;
    app.show_mixer = false;
    app.show_midi = false;
    app.vst_scanned = true; // no async scan kicked off by the open
    app.fx_rows[0] = v1081_rows();
    app.open_chain_window(0);
    frame(&mut app, &ctx, vec![]);
    let kind = DynKind::Chain(0);
    let at = app
        .dyn_wins
        .iter()
        .position(|d| d.kind == kind)
        .expect("chain registered");
    app.dyn_wins[at].rect = rect;
    app.request_float_rect(4 + at, rect);
    // the float is requested INSIDE its screen (the 240 px minimum window
    // sits at x=0 so no clamp moves it) — the filter is the requested rect.
    let outer =
        egui::Rect::from_min_size(egui::pos2(rect[0], rect[1]), egui::vec2(rect[2], rect[3]));
    let mut v = Vec::new();
    for _ in 0..4 {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                screen,
            )),
            time: Some(test_time()),
            ..Default::default()
        };
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
        v.clear();
        for cs in out.shapes.iter() {
            match &cs.shape {
                egui::epaint::Shape::Text(t) => {
                    let g = t.galley.rect;
                    let r =
                        egui::Rect::from_min_max(t.pos + g.min.to_vec2(), t.pos + g.max.to_vec2());
                    if !outer.expand(2.0).contains_rect(r) {
                        continue;
                    }
                    let f = &t.galley.job.sections[0].format;
                    v.push((
                        t.galley.text().trim().to_string(),
                        f.font_id.size,
                        f.color,
                        r,
                    ));
                }
                egui::epaint::Shape::Rect(r)
                    if r.rect.width() > 6.0
                        && r.rect.width() < 900.0
                        && outer.expand(2.0).contains_rect(r.rect) =>
                {
                    v.push(("R".into(), r.corner_radius.nw as f32, r.fill, r.rect));
                }
                _ => {}
            }
        }
        let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        drop(prims);
        out.textures_delta.clear();
    }
    v
}

/// Smallest painted button/box frame whose centre sits on `g` (the v1080
/// idiom, the v1077 height band).
fn v1081_frame(v: &V1081Paint, g: &egui::Rect) -> egui::Rect {
    v.iter()
        .filter(|(s, _, _, r)| {
            s == "R" && r.contains(g.center()) && r.height() >= 12.0 && r.height() <= 22.0
        })
        .map(|(_, _, _, r)| *r)
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        .unwrap_or_else(|| panic!("no frame around galley {g:?}"))
}

/// The MIXER CHAIN window: the slot rows' [tag] labels share one left edge and
/// their action cluster one column, every row group's labels + controls share
/// one baseline (<= 1 px measured), rows keep constant pitch and height, at
/// the default float, the 853-px fold and the minimum width.
#[test]
fn v1081_chain_labels_and_controls_align() {
    for (case, scr, rect, wide) in [
        ("default", egui::vec2(1440.0, 853.0), [30.0f32, 40.0, 617.0, 630.0], true),
        ("fold853", egui::vec2(853.0, 600.0), [10.0, 20.0, 833.0, 560.0], true),
        ("min", egui::vec2(560.0, 380.0), [0.0, 20.0, 240.0, 340.0], false),
    ] {
        let v = v1081_open(&format!("v1081-{case}"), scr, rect);
        let spread = |xs: &[f32]| {
            xs.iter().cloned().fold(f32::MIN, f32::max)
                - xs.iter().cloned().fold(f32::MAX, f32::min)
        };
        let g = |t: &str| -> egui::Rect {
            v.iter()
                .find(|(s, ..)| s == t)
                .unwrap_or_else(|| panic!("{case}: galley {t:?} not painted"))
                .3
        };

        // ---- SLOT ROWS: the [tag] label column is ONE left edge ----------
        let tags: Vec<egui::Rect> = v
            .iter()
            .filter(|(s, _, _, _)| s.starts_with('[') && s.ends_with(']'))
            .map(|x| x.3)
            .collect();
        // the minimum height scroll-culls the slot tail (v1071 fold, the v598
        // evidence-only rule) — a >= 3 floor keeps the check from passing
        // vacuously while every PAINTED row is still asserted.
        assert!(
            tags.len() >= 3,
            "{case}: seeded slot tags painted ({})",
            tags.len()
        );
        let tag_x: Vec<f32> = tags.iter().map(|r| r.min.x).collect();
        assert!(
            spread(&tag_x) <= 1.0,
            "{case}: the [tag] label column shares one left edge ({tag_x:?})"
        );

        // ---- constant row pitch + equal tag heights -----------------------
        let mut ty: Vec<egui::Rect> = tags.clone();
        ty.sort_by(|a, b| a.min.y.partial_cmp(&b.min.y).unwrap());
        let mut pitch = Vec::new();
        for i in 1..ty.len() {
            pitch.push(ty[i].min.y - ty[i - 1].min.y);
        }
        let p0 = pitch[0];
        assert!(
            pitch.iter().all(|p| (p - p0).abs() <= 1.0),
            "{case}: constant slot row pitch {pitch:?}"
        );
        let ths: Vec<f32> = ty.iter().map(|r| r.height()).collect();
        assert!(
            spread(&ths) <= 1.0,
            "{case}: equal slot tag heights ({ths:?})"
        );

        eprintln!(
            "v1081 {case}: tag_x[0]={:.1} spread={:.1}  rows={} pitch[0]={:.1}  wide={wide}",
            tag_x[0],
            spread(&tag_x),
            tags.len(),
            p0,
        );

        // ---- the wide windows: left column + row-group baselines ----------
        if wide {
            // ---- the right_to_left ACTION cluster: the × right edge is one x --
            let xs: Vec<egui::Rect> = v
                .iter()
                .filter(|(s, px, _, _)| s == "\u{d7}" && *px == crate::kit::TEXT_BODY_PX)
                .map(|x| x.3)
                .collect();
            assert!(
                xs.len() >= 3,
                "{case}: slot × buttons painted ({})",
                xs.len()
            );
            let x_right: Vec<f32> = xs.iter().map(|r| r.max.x).collect();
            assert!(
                spread(&x_right) <= 1.0,
                "{case}: the action cluster's × right edge is one column ({x_right:?})"
            );

            let hdr = g("Chain (top = first):");
            let cap = g("Effects folder (Rust scripts):");
            let pcap = g("Plugin folders:");
            // LEFT COLUMN: header + both captions + the first tag on one x.
            let lefts = [hdr.min.x, cap.min.x, pcap.min.x, tag_x[0]];
            assert!(
                spread(&lefts) <= 1.0,
                "{case}: header, captions and the [tag] column share one left \
                 edge ({lefts:?})"
            );

            // effects-folder row: caption + Browse/Apply/Rescan one baseline.
            let bfs: Vec<f32> = ["Browse\u{2026}", "Apply", "Rescan"]
                .iter()
                .map(|t| v1081_frame(&v, &g(t)).center().y)
                .collect();
            assert!(
                spread(&bfs).max((cap.center().y - bfs[0]).abs()) <= 1.0,
                "{case}: folder caption cy {:.1} vs Browse/Apply/Rescan cy {bfs:?}",
                cap.center().y
            );

            // plugin-folders row: caption + Add folder/Rescan Plugins baseline.
            let pfs: Vec<f32> = ["Add folder\u{2026}", "Rescan Plugins"]
                .iter()
                .map(|t| v1081_frame(&v, &g(t)).center().y)
                .collect();
            assert!(
                spread(&pfs).max((pcap.center().y - pfs[0]).abs()) <= 1.0,
                "{case}: plugin-folders caption cy {:.1} vs controls cy {pfs:?}",
                pcap.center().y
            );

            // add row: the three append controls share ONE centre line.
            let adds: Vec<f32> = ["+ effect", "+ VST plugin", "Add template"]
                .iter()
                .map(|t| g(t).center().y)
                .collect();
            assert!(
                spread(&adds) <= 1.0,
                "{case}: the add row shares one baseline ({adds:?})"
            );
        }
    }
}