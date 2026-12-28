// v1080 (card t_06d0acb9, UI sweep settings-align-c): MIDI MONITOR label /
// control alignment, measured on the painted frames (the v1077 idiom:
// label = galley rect, control = painted widget frame; tolerance 1 px = the
// card criterion, bare literals so no local const is minted for the v176
// geometry tripwire).
//
// ROW GROUPS (measured before == after at all three card widths — the
// window already satisfies the axis after the v594/v1028/v339 chain and the
// v1072 style pass, so this card ships the MEASUREMENT as a pin; the card's
// "layout only" rule: never move what is already aligned):
//   LEFT COLUMN: the status label, the sources caption and every log row's
//     [ts] start on ONE x (default 307.0, fold853/min 27.0 — spread 0.0).
//   A. status row: the label centre line == the Clear frame centre line
//     (0.0 spread; v594 keeps them on one wrapped row).
//   B. sources group: caption + both rows share ONE left edge (spread 0.0;
//     the rows' uniform two-space monospace indent rides INSIDE the galley)
//     + constant 18 px pitch, equal 15 px heights.
//   C. log rows: the [ts] column is ONE x (spread 0.0), the event-name
//     column is ONE x (spread 0.0), constant 21 px pitch, equal 15 px
//     galley heights. describe + hex are FLOWING data by design (v44 fold
//     order, v339: they truncate on the measured remainder) — their start x
//     varies with content and is NOT a label/control column.
//   The prominent last-message row rides its own group frame (v25/v256);
//     its 7 px inset is the frame's inner margin (container padding, never
//     drift) — asserted as inside-the-frame + one shared centre line.
// No sliders / combos exist on this window; the only button is Clear.

type V1080Paint = Vec<(String, f32, egui::Color32, egui::Rect)>;

/// Painted galleys (text, px, colour, rect) + frame rects ("R", radius,
/// fill, rect) of the seeded MONITOR window at `screen` with its float at
/// `rect` (the v1028/v1072 recipe), filtered to the window rect.
fn v1080_open(screen: egui::Vec2, rect: [f32; 4]) -> V1080Paint {
    let ctx = egui::Context::default();
    let mut app = headless_app("v1080-monitor");
    app.show_rack = false;
    app.show_binds = false;
    app.show_mixer = false;
    app.show_midi = true;
    frame(&mut app, &ctx, vec![]);
    float_out(&mut app, 2);
    app.side_wins.monitor = rect;
    app.request_float_rect(2, rect);
    v598_seed_monitor(&mut app);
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
                    let r = egui::Rect::from_min_max(
                        t.pos + g.min.to_vec2(),
                        t.pos + g.max.to_vec2(),
                    );
                    let f = &t.galley.job.sections[0].format;
                    v.push((
                        t.galley.text().trim().to_string(),
                        f.font_id.size,
                        f.color,
                        r,
                    ));
                }
                egui::epaint::Shape::Rect(r) if r.rect.width() > 4.0 => {
                    v.push(("R".into(), r.corner_radius.nw as f32, r.fill, r.rect));
                }
                _ => {}
            }
        }
        let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        drop(prims);
        out.textures_delta.clear();
    }
    let win = egui::Rect::from_min_size(
        egui::pos2(rect[0], rect[1]),
        egui::vec2(rect[2], rect[3]),
    );
    v.into_iter().filter(|(_, _, _, r)| win.contains(r.center())).collect()
}

/// Smallest painted button/box frame whose centre sits on `g` (the v1070
/// idiom, the v1077 height band).
fn v1080_frame(v: &V1080Paint, g: &egui::Rect) -> egui::Rect {
    v.iter()
        .filter(|(s, _, _, r)| {
            s == "R" && r.contains(g.center()) && r.height() >= 12.0 && r.height() <= 22.0
        })
        .map(|(_, _, _, r)| *r)
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        .unwrap_or_else(|| panic!("no frame around galley {g:?}"))
}

/// The MIDI MONITOR window: every row group's labels share one left edge and
/// one column/baseline (<= 1 px measured), rows keep constant pitch and
/// height, at the default float, the 853-px fold and the minimum width.
#[test]
fn v1080_monitor_labels_and_controls_align() {
    for (case, scr, rect) in [
        ("default", egui::vec2(1440.0, 853.0), [300.0f32, 60.0, 700.0, 460.0]),
        ("fold853", egui::vec2(853.0, 600.0), [20.0, 30.0, 700.0, 460.0]),
        ("min", egui::vec2(560.0, 380.0), [20.0, 30.0, 520.0, 330.0]),
    ] {
        let v = v1080_open(scr, rect);
        let g = |t: &str| -> egui::Rect {
            v.iter()
                .find(|(s, ..)| s == t)
                .unwrap_or_else(|| panic!("{case}: galley {t:?} not painted"))
                .3
        };
        let spread = |xs: &[f32]| {
            xs.iter().cloned().fold(f32::MIN, f32::max)
                - xs.iter().cloned().fold(f32::MAX, f32::min)
        };

        // ---- the window's ONE left column -------------------------------
        let status = v
            .iter()
            .find(|(s, ..)| s.starts_with("live \u{2014} "))
            .unwrap_or_else(|| panic!("{case}: status line not painted"))
            .3;
        let caption = g("sources auto-linked to slooper:midi_in");
        // the prominent last-message group frame (v25/v256): the "R" band
        // that is neither the full-width title bar nor a control chip.
        let frame = v
            .iter()
            .filter(|(s, _, _, r)| {
                s == "R" && r.height() > 28.0 && r.height() < 36.0
                    && r.width() > 100.0 && r.width() < 500.0
            })
            .min_by(|a, b| a.3.area().total_cmp(&b.3.area()))
            .map(|x| x.3)
            .unwrap_or_else(|| panic!("{case}: last-message group frame not painted"));
        let prom_ts = g("[12:34:56]");
        // log rows = the galleys below the framed prominent row.
        let below = |r: &egui::Rect| r.min.y > frame.max.y;
        let ts: Vec<egui::Rect> = v
            .iter()
            .filter(|(s, _, _, r)| s.starts_with("[12:3") && below(r))
            .map(|x| x.3)
            .collect();
        let names: Vec<egui::Rect> = v
            .iter()
            .filter(|(s, _, _, r)| {
                (s == "Note On" || s == "Control Change") && below(r)
            })
            .map(|x| x.3)
            .collect();
        // the minimum height scroll-culls the log tail (v1028 fold, the
        // v598 evidence-only rule) — a >= 8 floor keeps the check from
        // passing vacuously while every PAINTED row is still asserted.
        assert!(ts.len() >= 8, "{case}: seeded log rows painted ({})", ts.len());
        assert!(names.len() >= 8, "{case}: event names painted ({})", names.len());
        let ts_sorted: Vec<egui::Rect> = {
            let mut t = ts.clone();
            t.sort_by(|a, b| a.min.y.partial_cmp(&b.min.y).unwrap());
            t
        };

        eprintln!(
            "v1080 {case}: left col x={:.1}  status cy={:.1}  Clear cy={:.1}  \
             caption x={:.1}  src x=[{:.1},{:.1}]  ts x={:.1}  name x={:.1}  \
             frame=[{:.1},{:.1}] prom_ts x={:.1}",
            status.min.x,
            status.center().y,
            v1080_frame(&v, &g("Clear")).center().y,
            caption.min.x,
            g("Launchpad Pro MK3").min.x,
            g("nanoKONTROL2").min.x,
            ts_sorted[0].min.x,
            names[0].min.x,
            frame.min.x,
            frame.max.x,
            prom_ts.min.x,
        );

        // ---- LEFT COLUMN: status / caption / log ts on ONE x ------------
        assert!(
            spread(&[status.min.x, caption.min.x, ts_sorted[0].min.x]) <= 1.0,
            "{case}: status label, sources caption and log [ts] share one \
             left edge ({:?})",
            [status.min.x, caption.min.x, ts_sorted[0].min.x]
        );

        // ---- A: status row — label and Clear on ONE centre line ---------
        let clear = v1080_frame(&v, &g("Clear"));
        assert!(
            (status.center().y - clear.center().y).abs() <= 1.0,
            "{case}: status label cy {:.1} vs Clear frame cy {:.1}",
            status.center().y,
            clear.center().y
        );
        // the card's overlap criterion: the window's only control frame is
        // disjoint from every painted galley (its own label excepted; v598
        // owns the full sweep).
        assert!(
            !v.iter()
                .filter(|(s, _, _, r)| s != "R" && !clear.contains(r.center()))
                .any(|(_, _, _, r)| r.intersects(clear)),
            "{case}: Clear frame overlaps a painted galley"
        );

        // ---- B: sources group — one left edge, constant pitch -----------
        let src1 = g("Launchpad Pro MK3");
        let src2 = g("nanoKONTROL2");
        assert!(
            spread(&[caption.min.x, src1.min.x, src2.min.x]) <= 1.0,
            "{case}: caption and source rows share one left edge"
        );
        assert!(
            (src2.min.y - src1.min.y - 18.0).abs() <= 1.0,
            "{case}: source row pitch {:.1}",
            src2.min.y - src1.min.y
        );
        assert!(
            (src1.height() - src2.height()).abs() <= 1.0,
            "{case}: source rows equal height"
        );

        // ---- C: log rows — ts + name columns, pitch, heights ------------
        let ts_x: Vec<f32> = ts_sorted.iter().map(|r| r.min.x).collect();
        assert!(
            spread(&ts_x) <= 1.0,
            "{case}: log [ts] column one x ({ts_x:?})"
        );
        let name_x: Vec<f32> = names.iter().map(|r| r.min.x).collect();
        assert!(
            spread(&name_x) <= 1.0,
            "{case}: log event-name column one x ({name_x:?})"
        );
        let mut pitch = Vec::new();
        for i in 1..ts_sorted.len() {
            pitch.push(ts_sorted[i].min.y - ts_sorted[i - 1].min.y);
        }
        let p0 = pitch[0];
        assert!(
            (p0 - 21.0).abs() <= 1.0 && pitch.iter().all(|p| (p - p0).abs() <= 1.0),
            "{case}: constant 21 px log row pitch {pitch:?}"
        );
        let mut hts: Vec<f32> = ts_sorted.iter().map(|r| r.height()).collect();
        hts.extend(names.iter().map(|r| r.height()));
        assert!(
            spread(&hts) <= 1.0,
            "{case}: equal log galley heights ({hts:?})"
        );

        // ---- the prominent row: inside its frame, one centre line -------
        assert!(
            prom_ts.min.x >= frame.min.x + 6.0 - 1.0,
            "{case}: prominent row rides the frame's inner margin (container \
             padding, never drift): {} vs {}",
            prom_ts.min.x,
            frame.min.x
        );
        let prom_cy: Vec<f32> = v
            .iter()
            .filter(|(s, _, _, r)| {
                let in_band = r.center().y >= frame.min.y
                    && r.center().y <= frame.max.y
                    && r.center().x >= frame.min.x
                    && r.center().x <= frame.max.x;
                in_band
                    && (s == "[12:34:56]"
                        || s == "C4 vel 100 ch 0"
                        || s == "| 90 3C 64"
                        || s == "Note On")
            })
            .map(|x| x.3.center().y)
            .collect();
        assert!(
            prom_cy.len() >= 3 && spread(&prom_cy) <= 1.0,
            "{case}: the prominent row's cells share one centre line \
             ({prom_cy:?})"
        );
    }
}