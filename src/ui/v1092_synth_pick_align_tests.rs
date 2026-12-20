// v1092 (card t_71d174b9, UI sweep panels-align-b): SYNTHS picker label /
// control alignment, measured on the painted frames (the v1081/v1085 idiom:
// label = galley rect, control = painted frame; tolerance 1 px = the card
// criterion; bare literals so no local const is minted for the v176 geometry
// tripwire).
//
// DRIFT FOUND AND FIXED (before -> after, measured at the default 1440x853
// float and at the 240 px floor):
//   * the instrument LIST rows: every row is one FULL-WIDTH frameless button,
//     but `Ui::add_sized` allocates its child ui with
//     `Layout::centered_and_justified`, so each row's galley was CENTRED and
//     the `[tag]` label column scattered over 38 px (default: 405.2 / 428.5 /
//     433.4 / 443.6 / 427.4 / 440.8 / 436.3 / 428.5 / 432.5; floor: 65.2 ...
//     103.6). The row now rides `allocate_ui_with_layout` +
//     `Layout::left_to_right(..).with_main_align(Align::Min)` with the button's
//     `min_size` = the row rect, so every label starts on ONE x (17.0 = the
//     window's left column, where the headers / legend / folder rows already
//     sit) and the spread is 0.0 px. LAYOUT ONLY: the response rect is still
//     the full row (asserted below through the painted active border), the row
//     height stays 24 px and the pitch 27 px.
// ROW GROUPS THAT WERE ALREADY ALIGNED (measured, now pinned so they stay):
//   * SCRIPT-FOLDER ROW: the header, the monospace path label and the
//     "Rescan scripts" button - the path label and the button share ONE centre
//     line (461.0), the header shares the left column.
//   * PLUGIN-FOLDERS ROW: the "Plugin folders:" caption and "Add folder…"
//     share ONE centre line (482.0) - the v1027 shared-row contract.
//   * FOLDER ROWS: every user-folder path starts on the left column (17.0) and
//     each "x" shares its own path's centre line. DECISION: the "x" x VARIES
//     with the path length (150.7 vs 91.1) and is deliberately NOT pinned to a
//     column - it is the flowing action of `plugin_folders_block` (v1066), the
//     ONE renderer the MIXER CHAIN window also paints (law 6); forcing a column
//     would fork that renderer or truncate long paths (the v1081 ruling on
//     flowing content in a list of independent items).
// No sliders or combos exist on this window (v1084 recorded the same), so the
// axis's "sliders" clause is vacuous here; its controls are the row buttons and
// the window-action buttons.
type V1092Paint = Vec<(String, f32, egui::Color32, egui::Rect)>;

/// Painted galleys (text, px, colour, rect) + frame rects ("R", radius, fill,
/// rect) + the active-row border strokes ("B", radius, stroke colour, rect) of
/// the SYNTHS picker at `screen` with its float at `rect` (the v1081 recipe).
fn v1092_open(tag: &str, screen: egui::Vec2, rect: [f32; 4]) -> V1092Paint {
    let ctx = egui::Context::default();
    let mut app = headless_app(tag);
    // The displayed path must not depend on TMPDIR or native path prefixes.
    app.synth_registry.set_dir_for_layout_test("v1092-native-scripts".into());
    app.vst_scanned = true; // no async scan kicked off by the open
    app.synth_pick = Some(0);
    // Two user folders of DIFFERENT lengths: the folder-row column assertions
    // cannot pass on a uniform list.
    app.vst_dirs = vec!["/v1092/a-much-longer-plugin-folder".into(), "/v1092/b".into()];
    frame(&mut app, &ctx, vec![]);
    let kind = DynKind::Synths(0);
    let at = app
        .dyn_wins
        .iter()
        .position(|d| d.kind == kind)
        .expect("synths registered");
    app.dyn_wins[at].rect = rect;
    app.request_float_rect(4 + at, rect);
    let outer =
        egui::Rect::from_min_size(egui::pos2(rect[0], rect[1]), egui::vec2(rect[2], rect[3]));
    let mut v: V1092Paint = Vec::new();
    for _ in 0..4 {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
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
                        && r.rect.width() < 1200.0
                        && outer.expand(4.0).contains_rect(r.rect) =>
                {
                    if r.stroke.color == COL_SYNTH_PICK && r.stroke.width > 1.0 {
                        v.push(("B".into(), r.corner_radius.nw as f32, r.stroke.color, r.rect));
                    } else {
                        v.push(("R".into(), r.corner_radius.nw as f32, r.fill, r.rect));
                    }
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

fn v1092_g(v: &V1092Paint, text: &str) -> egui::Rect {
    v.iter()
        .find(|(s, ..)| s == text)
        .unwrap_or_else(|| panic!("galley {text:?} not painted; have {v:?}"))
        .3
}

/// The instrument list rows: `[rust] piano — default` and friends. Matched on
/// the `[tag]` prefix so a future tag kind joins the column automatically.
fn v1092_rows(v: &V1092Paint) -> Vec<&(String, f32, egui::Color32, egui::Rect)> {
    v.iter()
        // the row's `[tag]` + TWO spaces (the legend note is `[rust] ` + one).
        .filter(|(s, ..)| {
            ["[rust]  ", "[vst2]  ", "[vst3]  ", "[clap]  "]
                .iter()
                .any(|t| s.starts_with(t))
        })
        .collect()
}

fn v1092_spread(xs: &[f32]) -> f32 {
    xs.iter().cloned().fold(f32::MIN, f32::max) - xs.iter().cloned().fold(f32::MAX, f32::min)
}

/// The SYNTHS picker: the instrument list's `[tag]` labels share ONE left edge
/// (and the window's left column), every row keeps its 24 px height / 27 px
/// pitch, and each row group's label + control share ONE centre line - at the
/// default float, the 853-px fold and the 240 px floor.
#[test]
fn v1092_synth_pick_labels_and_controls_align() {
    // The 240x320 floor paints the LIST only: its 340 px viewport (v1074) fills
    // the body, so the folder section sits below the fold (the v1081
    // minimum-width rule - the row-group clauses are measured where the full
    // row paints; the floor's no-overlap clause is the v1032 sweep's).
    for (case, scr, rect, wide) in [
        ("default", egui::vec2(1440.0, 853.0), [10.0f32, 10.0, 920.0, 750.0], true),
        ("fold853", egui::vec2(853.0, 853.0), [10.0, 10.0, 833.0, 750.0], true),
        ("min", egui::vec2(560.0, 380.0), [0.0, 10.0, 240.0, 320.0], false),
    ] {
        let v = v1092_open(&format!("v1092-{case}"), scr, rect);
        let rows = v1092_rows(&v);
        // A >= 3 floor keeps the check from passing vacuously on an empty list.
        assert!(rows.len() >= 3, "{case}: instrument rows painted ({})", rows.len());

        // ---- LIST ROWS: the [tag] label column is ONE left edge -----------
        let lx: Vec<f32> = rows.iter().map(|r| r.3.min.x).collect();
        assert!(
            v1092_spread(&lx) <= 1.0,
            "{case}: the instrument rows share one left edge ({lx:?})"
        );
        let mut ys: Vec<egui::Rect> = rows.iter().map(|r| r.3).collect();
        ys.sort_by(|a, b| a.min.y.partial_cmp(&b.min.y).unwrap());
        let mut pitch = Vec::new();
        for i in 1..ys.len() {
            pitch.push(ys[i].min.y - ys[i - 1].min.y);
        }
        let p0 = pitch[0];
        assert!(
            pitch.iter().all(|p| (p - p0).abs() <= 1.0),
            "{case}: constant row pitch {pitch:?}"
        );
        let hs: Vec<f32> = ys.iter().map(|r| r.height()).collect();
        assert!(v1092_spread(&hs) <= 1.0, "{case}: equal row heights ({hs:?})");
        assert!(
            p0 > hs[0],
            "{case}: rows do not overlap (pitch {p0} vs height {:.1})",
            hs[0]
        );

        // The row-group clauses need the folder section painted (the floor
        // scrolls it away - see the case table above).
        let mut left_spread = 0.0f32;
        if wide {
            // ---- the row column IS the window's left column ---------------
            let lefts: Vec<f32> = [
                "Synthesizers (click binds to this track):",
                "Synth script folder (native Rust):",
                "Plugin folders:",
            ]
            .iter()
            .map(|t| v1092_g(&v, t).min.x)
            .chain(std::iter::once(lx[0]))
            .chain(
                v.iter()
                    .filter(|(s, ..)| s.starts_with("/v1092/"))
                    .map(|r| r.3.min.x),
            )
            .collect();
            left_spread = v1092_spread(&lefts);
            assert!(
                left_spread <= 1.0,
                "{case}: headers, the row column and the folder rows share one \
                 left edge ({lefts:?})"
            );

            // ---- SCRIPT-FOLDER ROW GROUP: path label + Rescan scripts -----
            let rescan = v1092_g(&v, "Rescan scripts");
            let path = v1092_g(&v, "v1092-native-scripts");
            assert!(
                (path.center().y - rescan.center().y).abs() <= 1.0,
                "{case}: the script path (cy {:.1}) and Rescan scripts (cy {:.1}) \
                 share one baseline",
                path.center().y,
                rescan.center().y
            );

            // ---- PLUGIN-FOLDERS ROW GROUP: caption + Add folder -----------
            let cap = v1092_g(&v, "Plugin folders:");
            let add = v1092_g(&v, "Add folder\u{2026}");
            assert!(
                (cap.center().y - add.center().y).abs() <= 1.0,
                "{case}: the caption (cy {:.1}) and Add folder\u{2026} (cy {:.1}) \
                 share one baseline",
                cap.center().y,
                add.center().y
            );

            // ---- FOLDER ROWS: each x shares its own path's centre line ----
            let mut xs: Vec<egui::Rect> = v
                .iter()
                .filter(|(s, ..)| s == "\u{d7}")
                .map(|r| r.3)
                .collect();
            let mut paths: Vec<egui::Rect> = v
                .iter()
                .filter(|(s, ..)| s.starts_with("/v1092/"))
                .map(|r| r.3)
                .collect();
            assert_eq!(paths.len(), 2, "{case}: both fixture folders are painted");
            assert_eq!(xs.len(), paths.len(), "{case}: one x per user folder");
            xs.sort_by(|a, b| a.center().y.partial_cmp(&b.center().y).unwrap());
            paths.sort_by(|a, b| a.center().y.partial_cmp(&b.center().y).unwrap());
            for (x, p) in xs.iter().zip(paths.iter()) {
                assert!(
                    (x.center().y - p.center().y).abs() <= 1.0,
                    "{case}: the folder x (cy {:.1}) rides its path's baseline \
                     (cy {:.1})",
                    x.center().y,
                    p.center().y
                );
            }
        }

        eprintln!(
            "v1092 {case}: rows={} label_x[0]={:.1} spread={:.1} pitch={p0:.1} \
             height={:.1} left_col_spread={left_spread:.1}",
            rows.len(),
            lx[0],
            v1092_spread(&lx),
            hs[0],
        );
    }
}

/// The row's click target is STILL the full row (function unchanged): the
/// painted active border wraps the whole row rect, not the galley - the border
/// is drawn around `resp.rect`, so its width proves the response rect survived
/// the left-aligned layout.
#[test]
fn v1092_synth_pick_row_click_target_is_the_full_row() {
    let v = v1092_open("v1092-click", egui::vec2(1440.0, 853.0), [10.0, 10.0, 920.0, 750.0]);
    let borders: Vec<egui::Rect> = v.iter().filter(|(s, ..)| s == "B").map(|r| r.3).collect();
    assert_eq!(borders.len(), 1, "exactly the bound row wears the border: {borders:?}");
    let b = borders[0];
    let rows = v1092_rows(&v);
    let bound = rows
        .iter()
        .find(|r| r.0.contains("piano"))
        .expect("the piano row is painted");
    // The border is `resp.rect.expand(2.0)`: same left edge as the label column
    // and a row-height band, i.e. the FULL row width (the window's inner width
    // minus the scroll bar), never the galley's width.
    assert!(
        (b.min.x - bound.3.min.x).abs() <= 3.0,
        "the border starts on the row's left edge ({:.1} vs label {:.1})",
        b.min.x,
        bound.3.min.x
    );
    assert!(
        (b.height() - 28.0).abs() <= 1.5,
        "the border band is the 24 px row + 2 px expansion: {:.1}",
        b.height()
    );
    assert!(
        b.width() > 4.0 * (bound.3.width() + 4.0),
        "the border spans the FULL row ({:.1}) not the galley ({:.1})",
        b.width(),
        bound.3.width()
    );
}