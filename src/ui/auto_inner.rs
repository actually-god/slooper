//! The automation manager's body: target picker, config rows, curve canvas,
//! footer, and every node gesture on them. `App::auto_scrolled` in `ui.rs`
//! is its only caller; window, focus and saving stay in `ui.rs`, undo in
//! `auto_history.rs`.

use super::*;

impl App {
    /// v35: automation manager body — ONE body shared by the floating
    /// window and the docked panel; chrome, carry and buffer persistence
    /// live in auto_pass.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn auto_inner(
        &mut self,
        ui: &mut egui::Ui,
        ed: &mut AutoEdit,
        targets: &[(String, String)],
        sr: f64,
        bpm: u32,
        beats: f64,
        beat_s: f64,
        bar_s: f64,
        action: &mut u8,
    ) {
        use crate::automation::{Automation, Node};
        let (rmin, rmax) = crate::automation::target_range(&ed.target);
        let len = ed.len_samples.max(1);
        // v584 (card t_5c35b3de): three header rows, this one wrapped so a
        // narrow dock folds instead of clipping. Law 3: the draw-mode
        // selector stays in the TOP config rows.
        ui.horizontal_wrapped(|ui| {
            if ui
                .button("Select value\u{2026}")
                .on_hover_text(
                    "choose which value this curve drives: the mixer strips, the \
                             master, and a static 1:1 panel per plugin showing every \
                             parameter at its current value \u{b7} click one to bind",
                )
                .clicked()
            {
                self.auto_pick_open = true;
                if self.auto_pick_host.is_some() {
                    // Already out: bring that window forward.
                    let picker = egui::ViewportId::from_hash_of(egui::Id::new(AUTO_PICK_ID));
                    ui.ctx().send_viewport_cmd_to(picker, egui::ViewportCommand::Focus);
                }
            }
            // Keep the draw-mode selector in the config rows above the canvas.
            // Use the roll’s wording and caption style, with independent
            // `auto_draw_mode` persistence.
            crate::kit::caption(ui, "draw mode:", false)
                .on_hover_text("how a Z+drag stroke commits: simple = ONE curve point (single bend), continuous = the smart-fit multi-point curve");
            for (m, name, tip) in [
                (0u8, "continuous", "smart-fit multi-point curve: fewest nodes within 1% of the range, each node carrying its best curvature"),
                (1u8, "simple", "exactly ONE curve point: the stroke becomes a single segment from start to end with the best-fit curvature"),
            ] {
                let active = self.auto_draw_mode == m;
                if ui
                    .selectable_label(active, name)
                    .on_hover_text(tip)
                    .clicked()
                    && !active
                {
                    self.auto_draw_mode = m;
                    self.save_config();
                    self.status = if m == 1 {
                        "automation draw mode: simple \u{b7} strokes commit as ONE curve point".to_string()
                    } else {
                        "automation draw mode: continuous \u{b7} strokes commit as a smart-fit curve".to_string()
                    };
                }
            }
        });
        ui.horizontal(|ui| {
                    // v588: field captions ride kit::caption (law 6/7).
                    crate::kit::caption_col(ui, "target");
                    let cur = targets
                        .iter()
                        .find(|(id, _)| id == &ed.target)
                        .map(|(_, l)| l.clone())
                        .or_else(|| old_range_label(targets, &ed.target))
                        .unwrap_or_else(|| ed.target.clone());
                    // v585 (card t_b954d1be): in BARS mode the length group
                    // gains a DragValue + a "= s @ bpm" reading that ran past
                    // the window's right edge; the picker then yields the
                    // overflow (seconds mode keeps its 240 px, untouched). The
                    // button text is cut with an ellipsis ONLY when it would
                    // not fit the yielded width (full name on the hover).
                    let tgt_w = if ed.len_bars {
                        let row_left = ui.max_rect().max.x - ui.cursor().min.x;
                        (row_left - AUTO_TARGET_ROW_REST_W).clamp(110.0, 240.0)
                    } else {
                        240.0
                    };
                    let max_chars = (((tgt_w - 26.0) / 6.0).floor() as usize).max(8);
                    let shown_cur: String = if ed.len_bars && cur.chars().count() > max_chars {
                        let mut t: String = cur.chars().take(max_chars - 1).collect();
                        t.push('\u{2026}');
                        t
                    } else {
                        cur.clone()
                    };
                    egui::ComboBox::from_id_salt("auto_target")
                        .selected_text(shown_cur)
                        .width(tgt_w)
                        // v3230: the open list has the shared search box.
                        .show_ui(ui, crate::kit::searchable(|ui, find| {
                            for (id, label) in filtered_targets(targets, |l| find.shows(l)) {
                                // v0.15: switching outputs RESCALES the
                                // curve — the asset's min/max follow the
                                // selected output's limits automatically.
                                let (omin, omax) = crate::automation::target_range(&ed.target);
                                // v179 (TS-024 AC1): every row hovers its
                                // RAW target id — the `fx:<row>:<idx>`
                                // positional-bind bug class dies when the
                                // identity is readable at the pick.
                                if ui
                                    .selectable_value(&mut ed.target, id.clone(), label)
                                    .on_hover_text(format!("{label} · target {id}"))
                                    .changed()
                                {
                                    let (nmin, nmax) =
                                        crate::automation::target_range(&ed.target);
                                    for n in ed.nodes.iter_mut() {
                                        let f = ((n.v - omin) / (omax - omin).max(1e-9))
                                            .clamp(0.0, 1.0);
                                        n.v = nmin + f * (nmax - nmin);
                                    }
                                    ed.changed = true;
                                    // v179: re-pointing the curve echoes
                                    // with BOTH names and says what
                                    // happened to the node values.
                                    self.status = format!(
                                        "automation target > {label} \u{b7} {id} \u{b7} curve rescaled"
                                    );
                                }
                            }
                        }))
                        .response
                        .on_hover_text(format!(
                            "bound target: {cur} \u{b7} {id} \u{b7} switching outputs rescales the curve",
                            id = ed.target
                        ));
                    // ---- v34 R1: the manager's OWN snap selector ------
                    // (persisted in config; previously the canvas only
                    // ever beat-snapped in bars mode, with no choice)
                    // v3450: a tighter gap after the picker leaves its width
                    // alone at the larger text size.
                    crate::kit::compact_gap(ui);
                    ui.separator();
                    let mut so = ed.snap_on;
                    if ui
                        .checkbox(&mut so, "snap")
                        .on_hover_text(format!(
                            "snap curve nodes to the grid ({})",
                            ed.snap_label()
                        ))
                        .changed()
                    {
                        ed.snap_on = so;
                        self.auto_snap_on = so;
                        self.save_config();
                        self.status = format!(
                            "automation snap {} \u{b7} {}",
                            if so { "on" } else { "off" },
                            ed.snap_label()
                        );
                    }
                    // v394 (custom snap fractions 4/4): the ONE shared
                    // selector body (law 6) — built-ins, the shared saved
                    // fractions, the `1 / N` entry row. v3210: with a search.
                    let fit = (self.sample_rate, self.bpm());
                    let mut a_changed = false;
                    let mut a_del: Option<u32> = None;
                    egui::ComboBox::from_id_salt("auto_snap_sub_cb")
                        .selected_text(ed.snap_label())
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .height(snap_popup_h())
                        .show_ui(ui, crate::kit::searchable(|ui, find| {
                            a_changed = snap_selector_body(
                                ui,
                                find,
                                &mut ed.snap_sub,
                                &mut ed.snap_custom,
                                &mut self.snap_custom_presets,
                                &mut self.snap_draft,
                                &mut self.status,
                                fit,
                                &|l| format!("automation snap \u{b7} {l}"),
                                &mut a_del,
                            );
                        }))
                        .response
                        .on_hover_text(
                            "node snap subdivision (beats per grid step) \u{b7} type a 1/N \
                             under the list to add your own fraction (shared with every \
                             snap selector)",
                        );
                    if let Some(n) = a_del {
                        // auto_pass has taken the editor out of App for this paint.
                        if ed.snap_custom == Some(n) {
                            ed.snap_custom = None;
                        }
                        self.delete_snap_custom(n);
                    }
                    if a_changed {
                        self.auto_snap_sub = ed.snap_sub;
                        self.auto_snap_custom = ed.snap_custom;
                        self.save_config();
                    }
                    // ---- v26: length in SECONDS or in BARS -------------
                    // Bars are the metronome's: length comes from bpm and
                    // beats-per-measure, entering the mode rounds to whole
                    // bars, and the length DragValue can never leave the
                    // beat grid.
                    // v588: caption via kit::caption (law 6/7).
                    crate::kit::caption(ui, "length", false);
                    egui::ComboBox::from_id_salt("auto_len_unit")
                        .selected_text(if ed.len_bars { "bars" } else { "sec" })
                        .show_ui(ui, crate::kit::searchable(|ui, find| {
                            let was = ed.len_bars;
                            if find.shows("sec") {
                                ui.selectable_value(&mut ed.len_bars, false, "sec");
                            }
                            if find.shows("bars") && ui
                                .selectable_value(&mut ed.len_bars, true, "bars")
                                .changed()
                                && !was
                            {
                                ed.len_samples = (((ed.len_samples as f64 / bar_s).round()
                                    .max(1.0))
                                    * bar_s)
                                    .round() as i64;
                                ed.changed = true;
                            }
                        }))
                        .response
                        .on_hover_text(
                            "length unit: seconds, or metronome bars (lengths quantize to beats)",
                        );
                    if ed.len_bars {
                        let mut bars = ed.len_samples as f64 / bar_s;
                        let before = bars;
                        let br = ui
                            .add(
                                egui::DragValue::new(&mut bars)
                                    .speed(0.25)
                                    .range(0.25..=512.0)
                                    // v2490: painting a box never edits the curve (all of
                                    // them here), or undo would come undone.
                                    .clamp_existing_to_range(false)
                                    .custom_formatter(|v, _| format!("{v:.2} bars")),
                            )
                            .on_hover_text(format!(
                                "1 bar = {:.2} s at {} bpm \u{b7} {} beats/bar \u{b7} lengths quantize to beats",
                                bar_s / sr,
                                bpm,
                                beats as i64
                            ))
                            ;
                        if p_changed(&br, before, &mut bars)
                        {
                            ed.len_samples =
                                ((bars * beats).round().max(1.0) * beat_s).round() as i64;
                            ed.changed = true;
                            self.status = format!(
                                "automation length = {bars:.2} bars ({:.2} s) \u{b7} {id}",
                                ed.len_samples as f64 / sr,
                                id = ed.target
                            );
                        }
                        // v588: the reading is a control-row caption —
                        // kit::caption (law 6/7), same family as the field
                        // labels around it.
                        crate::kit::caption(
                            ui,
                            format!("= {:.2} s @ {} bpm", ed.len_samples as f64 / sr, bpm),
                            false,
                        );
                    } else {
                        let mut secs = ed.len_samples as f64 / sr;
                        let before = secs;
                        let bs = ui
                            .add(
                                egui::DragValue::new(&mut secs)
                                    .speed(0.05)
                                    .range(0.05..=600.0)
                                    .clamp_existing_to_range(false),
                            )
                            .on_hover_text("curve length in seconds \u{b7} switching to bars quantizes to whole bars");
                        if p_changed(&bs, before, &mut secs)
                        {
                            ed.len_samples = ((secs * sr) as i64).max((sr / 10.0) as i64);
                            ed.changed = true;
                            self.status = format!(
                                "automation length = {:.2} s \u{b7} {id}",
                                ed.len_samples as f64 / sr,
                                id = ed.target
                            );
                        }
                    }
                });
        ui.horizontal(|ui| {
                    // v588: caption via kit::caption (law 6/7).
                    crate::kit::caption_col(ui, "name");
                    if ui
                        .add(crate::kit::text_box(&mut ed.name).desired_width(160.0))
                        .on_hover_text(
                            "asset name \u{b7} \u{201c}Save as new asset + clip\u{201d} files the curve under this name",
                        )
                        .changed()
                    {
                        ed.changed = true;
                    }
                    // v585 (card t_b954d1be): the 530 px hint ELLIPSIZES at the
                    // window edge (full text on hover) instead of being cut
                    // mid-glyph by the body clip.
                    const AUTO_HINT: &str = "click = add \u{b7} drag = move \u{b7} Z+drag = draw curve \u{b7} dbl-click / wheel = curvature \u{b7} r-click = delete";
                    ui.add(egui::Label::new(RichText::new(AUTO_HINT).weak().italics()).truncate())
                        .on_hover_text(AUTO_HINT);
                });

        // ---- the curve canvas ------------------------------------
        let (rect, resp) =
            ui.allocate_at_least(egui::vec2(AUTO_CANVAS_W, AUTO_CANVAS_H), egui::Sense::click_and_drag());
        // v334 (card t_d06cda58): register the canvas rect for the
        // modifier-cursor arbiter (the mix_panel_rect idiom).
        self.auto_canvas_rect = Some(rect);
        // v26: in bars mode times label as bar.beat. v34 R1: node
        // placement follows the manager's own snap selector
        // (Alt = freehand), not just the beat grid.
        let bars_mode = ed.len_bars;
        // v34 R1: the manager has its own snap selector. With it
        // OFF the classic rule survives untouched (bars mode snaps
        // to the metronome beat, seconds mode is freehand); with
        // it ON every canvas edit lands on the chosen subdivision.
        // Alt is freehand over both.
        let snap_u = if ed.snap_on {
            quantize::unit_samples_denom(self.sample_rate.max(1), bpm, ed.snap_denom())
        } else if bars_mode {
            beat_s
        } else {
            0.0
        };
        let snap_beat = snap_u > 0.0 && !ui.input(|i| i.modifiers.alt);
        let x_of = |t: i64| rect.min.x + (t as f64 / len as f64) as f32 * rect.width();
        let y_of = |v: f32| {
            rect.max.y - ((v - rmin) / (rmax - rmin).max(1e-9)).clamp(0.0, 1.0) * rect.height()
        };
        let custom_snap = ed.snap_on && ed.snap_custom.is_some();
        let t_of = |x: f32| {
            let raw = ((x - rect.min.x) / rect.width()) as f64 * len as f64;
            let q = if snap_beat && custom_snap {
                // Match custom arrow-nudge: round the line, not its pitch.
                let pitch = snap_u.max(1.0);
                ((raw / pitch).round() * pitch).round()
            } else if snap_beat {
                (raw / snap_u).round() * snap_u
            } else {
                raw.round()
            };
            q.clamp(0.0, len as f64) as i64
        };
        let pos_label = |t: i64| {
            if bars_mode {
                let bar = (t as f64 / bar_s) as i64 + 1;
                let beat = (((t as f64 % bar_s) / beat_s).floor() as i64 + 1).min(beats as i64);
                format!("{bar}.{beat}")
            } else {
                format!("{:.2}s", t as f64 / sr)
            }
        };
        let v_of = |y: f32| {
            let f = ((rect.max.y - y) / rect.height()) as f64;
            (rmin as f64 + f.clamp(0.0, 1.0) * (rmax - rmin).max(1e-9) as f64) as f32
        };
        ui.painter()
            .rect_filled(rect, 0.0, COL_AUTO_CANVAS);
        ui.painter().rect_stroke(
            rect,
            0.0,
            egui::Stroke::new(1.0, COL_AUTO_EDGE),
            egui::StrokeKind::Inside,
        );
        // grid with ABSOLUTE value labels (the absolute-mode difference)
        if bars_mode {
            // v26: metronome grid \u{b7} minor line per beat, major
            // line + 1-based bar number per bar. Sub-beat spacing
            // below 3 px would mud the canvas, so beats fade out.
            let beats_i = beats as i64;
            let beat_px = (beat_s / len as f64) as f32 * rect.width();
            let bar_px = beat_px * beats as f32;
            let lbl_every = if bar_px < 26.0 {
                (26.0 / bar_px).ceil() as i64
            } else {
                1
            };
            let mut bi = 1i64;
            while (bi as f64) * beat_s < len as f64 {
                let is_bar = bi % beats_i == 0;
                if is_bar || beat_px >= 3.0 {
                    let gx = x_of((bi as f64 * beat_s).round() as i64);
                    ui.painter().line_segment(
                        [egui::pos2(gx, rect.min.y), egui::pos2(gx, rect.max.y)],
                        egui::Stroke::new(
                            1.0,
                            if is_bar { COL_AUTO_BAR_LINE } else { COL_AUTO_BEAT_LINE },
                        ),
                    );
                    if is_bar && bi / beats_i % lbl_every.max(1) == 0 {
                        ui.painter().text(
                            egui::pos2(gx + 2.0, rect.max.y - 8.0),
                            egui::Align2::LEFT_CENTER,
                            format!("{}", bi / beats_i),
                            egui::FontId::proportional(9.0),
                            COL_AUTO_BAR_TXT,
                        );
                    }
                }
                bi += 1;
            }
        } else {
            for gi in 1..8 {
                let gx = rect.min.x + rect.width() * gi as f32 / 8.0;
                ui.painter().line_segment(
                    [egui::pos2(gx, rect.min.y), egui::pos2(gx, rect.max.y)],
                    egui::Stroke::new(1.0, COL_AUTO_GRID),
                );
                let gt = len as f64 * gi as f64 / 8.0;
                ui.painter().text(
                    egui::pos2(gx + 2.0, rect.max.y - 8.0),
                    egui::Align2::LEFT_CENTER,
                    format!("{:.2}s", gt / sr),
                    egui::FontId::proportional(9.0),
                    crate::kit::active_palette().muted,
                );
            }
        }
        for gi in 1..4 {
            let gv = rmin + (rmax - rmin) * gi as f32 / 4.0;
            let gy = y_of(gv);
            ui.painter().line_segment(
                [egui::pos2(rect.min.x, gy), egui::pos2(rect.max.x, gy)],
                egui::Stroke::new(1.0, COL_AUTO_GRID),
            );
            ui.painter().text(
                egui::pos2(rect.min.x + 2.0, gy - 6.0),
                egui::Align2::LEFT_CENTER,
                format_gv(gv),
                egui::FontId::proportional(9.0),
                crate::kit::active_palette().muted,
            );
        }
        // the curve
        let sample = Automation {
            target: ed.target.clone(),
            len_samples: len,
            nodes: ed.nodes.clone(),
        };
        let mut pts: Vec<egui::Pos2> = Vec::new();
        let steps = (rect.width() / 2.0).max(2.0) as i64;
        for i in 0..=steps {
            let t = (len as f64 * i as f64 / steps as f64) as i64;
            pts.push(egui::pos2(x_of(t), y_of(sample.eval(t))));
        }
        if pts.len() > 1 {
            // translucent fill under the curve (area = "how much
            // of the range the curve holds").
            // v26: ONE convex_polygon over the whole area cannot
            // represent a concave curve \u{b7} its fan triangulation
            // left white lenses wherever the curve dipped under a
            // chord (user screenshot). The area is now a Mesh of
            // per-sample trapezoids: exact for any curvature, and
            // unfeathered triangles keep the alpha perfectly even
            // (no seams between the strips).
            let base = rect.max.y;
            let mut mesh = egui::epaint::Mesh::default();
            let fill = COL_AUTO_FILL;
            for w in pts.windows(2) {
                if (w[1].x - w[0].x).abs() < 0.01 {
                    continue;
                }
                let i = mesh.vertices.len() as u32;
                for q in [
                    w[0],
                    w[1],
                    egui::pos2(w[1].x, base),
                    egui::pos2(w[0].x, base),
                ] {
                    mesh.colored_vertex(q, fill);
                }
                mesh.add_triangle(i, i + 1, i + 2);
                mesh.add_triangle(i, i + 2, i + 3);
            }
            ui.painter()
                .add(egui::epaint::Shape::Mesh(std::sync::Arc::new(mesh)));
            for w in pts.windows(2) {
                ui.painter().line_segment(
                    [w[0], w[1]],
                    egui::Stroke::new(1.6, COL_AUTO_LINE),
                );
            }
        }
        // nodes
        self.auto_edit_pts.clear();
        // v585 (card t_b954d1be): dots/rings paint through the canvas clip (the
        // Z+drag stroke preview's own idiom): a node on the 0/1 edge used to
        // spill its 8 px selection ring over the header's name row above and
        // the node row below.
        let np = ui.painter().with_clip_rect(rect);
        for (idx, n) in ed.nodes.iter().enumerate() {
            let c = egui::pos2(x_of(n.t), y_of(n.v));
            // v264: hand this dot to the global wheel router (consumed
            // at the start of the NEXT frame - same last-frame pattern
            // as the arranger clip dots).
            self.auto_edit_pts.push((idx, c));
            let sel = idx == ed.sel;
            np.circle_filled(
                c,
                if sel { 5.0 } else { 3.5 },
                if sel { COL_AUTO_SEL } else { COL_AUTO_LINE },
            );
            if sel {
                np.circle(
                    c,
                    8.0,
                    Color32::TRANSPARENT,
                    egui::Stroke::new(1.0, COL_AUTO_SEL),
                );
                // v585: the readout stays INSIDE the canvas and clear of the
                // painted axis labels (left value column, bottom time band):
                // see `auto_readout_pos`.
                let g = ui.painter().layout_no_wrap(
                    format!("{:.3} @ {}", n.v, pos_label(n.t)),
                    egui::FontId::proportional(10.0),
                    COL_AUTO_NODE_TXT,
                );
                let at = auto_readout_pos(rect, c, g.size());
                np.galley(at, g, COL_AUTO_NODE_TXT);
            }
        }
        // v406 (card t_cc79bf38): Z+drag = FREEHAND CURVE — the pitch tool's
        // modifier + idiom on the automation canvas. Press with a bare Z
        // held starts a stroke (live accent preview); release commits it
        // through the pitch tool's own smart fit (`fit_pitch_stroke`) as ONE
        // edit that replaces the stroked span. While a stroke owns the
        // press, the node click/drag/delete gestures below stand down.
        let z_down = ui.input(|i| i.key_down(egui::Key::Z) && !i.modifiers.command);
        let mut stroke_owns = false;
        if ed.stroke.is_empty() {
            if z_down
                && !ed.rec
                && resp.hovered()
                && ui.input(|i| i.pointer.button_pressed(egui::PointerButton::Primary))
            {
                if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                    ed.stroke.push(auto_stroke_frac(rect, pos));
                    ed.drag = None;
                    self.status = format!(
                        "drawing an automation curve \u{b7} release to keep \u{b7} {id}",
                        id = ed.target
                    );
                }
            }
        } else if let Some(pos) = ui.input(|i| i.pointer.latest_pos()) {
            // same extend/update rule as the pitch stroke (`nb_live`)
            let (fx, fy) = auto_stroke_frac(rect, pos);
            let extend = ed.stroke.last().is_some_and(|lp| fx - lp.0 >= 1e-4);
            if extend {
                ed.stroke.push((fx, fy));
            } else if let Some(lp) = ed.stroke.last_mut() {
                lp.1 = fy;
            }
        }
        if !ed.stroke.is_empty() {
            stroke_owns = true;
            let pal = crate::kit::active_palette();
            let pp = ui.painter().with_clip_rect(rect);
            let at = |q: &(f32, f32)| {
                egui::pos2(
                    rect.min.x + q.0 * rect.width(),
                    rect.max.y - q.1 * rect.height(),
                )
            };
            for w in ed.stroke.windows(2) {
                pp.line_segment([at(&w[0]), at(&w[1])], egui::Stroke::new(1.8, pal.accent));
            }
            if let Some(q) = ed.stroke.last() {
                pp.circle_filled(at(q), 3.5, pal.accent);
            }
            if !ui.input(|i| i.pointer.primary_down()) {
                let stroke = std::mem::take(&mut ed.stroke);
                self.status = match auto_commit_stroke(ed, &stroke, rmin, rmax, len, self.auto_draw_mode, |fx| {
                    t_of(rect.min.x + fx * rect.width())
                }) {
                    Some((n, t0, t1)) => format!(
                        "automation: freehand curve > {} {} \u{2192} {}{} \u{b7} {id}",
                        if self.auto_draw_mode == 1 {
                            "simple: 1 segment".to_string()
                        } else {
                            format!("{n} nodes")
                        },
                        pos_label(t0),
                        pos_label(t1),
                        echo_key(&self.short_keys, MidiAction::Undo, "undoes"),
                        id = ed.target
                    ),
                    None => "automation: curve too short \u{b7} Z+drag a longer stroke across the canvas"
                        .into(),
                };
            }
        }
        // gestures
        if let Some(pos) = resp
            .interact_pointer_pos()
            .filter(|_| resp.clicked() && !stroke_owns)
        {
            let hit = nearest_auto_node(&ed.nodes, pos, x_of, y_of);
            match hit {
                Some(idx) => {
                    ed.sel = idx;
                    ed.drag = Some(idx);
                }
                None => {
                    let (t, v) = (t_of(pos.x), v_of(pos.y));
                    let at = ed
                        .nodes
                        .iter()
                        .position(|n| n.t > t)
                        .unwrap_or(ed.nodes.len());
                    ed.nodes.insert(at, Node { t, v, c: 0.0 });
                    ed.sel = at;
                    ed.drag = Some(at);
                    ed.changed = true;
                    // v179 (TS-024 AC1): the canvas is a pure painter, so
                    // without this echo a click can LOOK like it did
                    // nothing — every node op names position + target.
                    self.status = format!(
                        "automation: node #{} added @ {} = {:.3} \u{b7} {id}",
                        at + 1,
                        pos_label(t),
                        v,
                        id = ed.target
                    );
                }
            }
        }
        // Arm a node drag on primary press; clicked() does not fire when the press becomes a drag.
        let just_pressed = resp.hovered()
            && !stroke_owns
            && ui.input(|i| i.pointer.button_pressed(egui::PointerButton::Primary));
        if just_pressed {
            if let Some(pos) = resp.interact_pointer_pos() {
                if let Some(idx) = nearest_auto_node(&ed.nodes, pos, x_of, y_of) {
                    ed.sel = idx;
                    ed.drag = Some(idx);
                }
            }
        }
        if resp.drag_started_by(egui::PointerButton::Primary) && !stroke_owns {
            if let Some(pos) = resp.interact_pointer_pos() {
                if let Some(idx) = nearest_auto_node(&ed.nodes, pos, x_of, y_of) {
                    ed.sel = idx;
                    ed.drag = Some(idx);
                }
            }
        }
        if resp.dragged_by(egui::PointerButton::Primary) && !stroke_owns {
            if let Some(idx) = ed.drag {
                let lo = if idx > 0 {
                    ed.nodes.get(idx - 1).map(|q| q.t + 1)
                } else {
                    None
                };
                let hi = ed.nodes.get(idx + 1).map(|q| q.t - 1);
                if let Some(n) = ed.nodes.get_mut(idx) {
                    if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                        let mut t = t_of(pos.x);
                        if let Some(l) = lo {
                            t = t.max(l);
                        }
                        if let Some(h) = hi {
                            t = t.min(h);
                        }
                        n.t = t.clamp(0, len);
                        n.v = v_of(pos.y).clamp(rmin.min(n.v), rmax.max(n.v));
                        ed.changed = true;
                    }
                }
            }
        }
        if resp.drag_stopped() && !stroke_owns {
            // v179: the move echoes ONCE at release (mid-drag would spam).
            if let Some(idx) = ed.drag {
                if let Some(n) = ed.nodes.get(idx) {
                    self.status = format!(
                        "automation: node #{} moved to {} = {:.3} \u{b7} {id}",
                        idx + 1,
                        pos_label(n.t),
                        n.v,
                        id = ed.target
                    );
                }
            }
        }
        if resp.secondary_clicked() {
            let pos = ui.input(|i| i.pointer.interact_pos()).unwrap();
            if let Some(idx) = nearest_auto_node(&ed.nodes, pos, x_of, y_of) {
                self.status = auto_delete_node(ed, idx);
            }
        }
        // Double-click cycles the selected node’s arriving segment through CURVE_TYPES,
        // shared with the type strip. The ordinary click handler above can add a node
        // when the press lands on empty canvas.
        if resp.double_clicked() {
            if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                if let Some(idx) = nearest_auto_node(&ed.nodes, pos, x_of, y_of) {
                    if let Some(n) = ed.nodes.get_mut(idx) {
                        n.c = if n.c.abs() < 1e-6 {
                            crate::automation::CURVE_TYPES[1].1
                        } else if n.c > 0.0 {
                            crate::automation::CURVE_TYPES[2].1
                        } else {
                            crate::automation::CURVE_TYPES[0].1
                        };
                    }
                    ed.sel = idx;
                    ed.changed = true;
                    // v179: the curvature cycle is invisible until the
                    // next repaint settles — echo the new shape word.
                    let shape = ed
                        .nodes
                        .get(idx)
                        .map(|n| crate::automation::shape_word(n.c))
                        .unwrap_or("straight");
                    self.status = format!(
                        "{AUTO_SEG_ECHO}{} > {shape} \u{b7} {id}",
                        idx + 1,
                        id = ed.target
                    );
                }
            }
        }
        if !ui.input(|i| i.pointer.any_down()) {
            ed.drag = None;
        }
        resp.on_hover_text(format!(
            "automation curve for {} (drives {} from {:.2} to {:.2}): click empty space to add a node, drag nodes to move them, hold Z and drag to draw a freehand curve (simplified into nodes on release; {undo} takes it back), double-click a node to cycle its segment curvature, right-click a node to delete it \u{b7} wheel over a node (or HOLD it and wheel) bends its curvature \u{b1}0.1, pick the segment TYPE in the bottom strip",
            ed.target,
            crate::automation::describe_target(&ed.target),
            rmin,
            rmax,
            undo = key_or(&self.short_keys, MidiAction::Undo, "undo")
        ));

        // ---- node editor ------------------------------------------
        let mut resort: Option<i64> = None;
        ui.horizontal(|ui| {
            if let Some(n) = ed.nodes.get_mut(ed.sel) {
                // v588: caption via kit::caption (law 6/7).
                crate::kit::caption_col(ui, format!("node {}", ed.sel + 1));
                if bars_mode {
                    // v26: bars mode edits BEATS (1 beat = the
                    // metronome's finest whole unit here).
                    let mut bt = n.t as f64 / beat_s;
                    let before = bt;
                    let bb = ui.add(
                        egui::DragValue::new(&mut bt)
                            .speed(0.25)
                            .suffix(" beats")
                            .range(0.0..=len as f64 / beat_s)
                            .clamp_existing_to_range(false),
                    )
                    .on_hover_text("node position in beats (1 beat = one metronome tick) \u{b7} drag or type to move it \u{b7} stays between its neighbours");
                    if p_changed(&bb, before, &mut bt) {
                        n.t = (bt * beat_s).round().clamp(0.0, len as f64) as i64;
                        resort = Some(n.t);
                        ed.changed = true;
                    }
                } else {
                    let mut ts = n.t as f64 / sr;
                    let before = ts;
                    let bts = ui.add(
                        egui::DragValue::new(&mut ts)
                            .speed(0.01)
                            .suffix(" s")
                            .range(0.0..=len as f64 / sr)
                            .clamp_existing_to_range(false),
                    )
                    .on_hover_text("node position in seconds \u{b7} drag or type to move it \u{b7} stays between its neighbours");
                    if p_changed(&bts, before, &mut ts) {
                        n.t = (ts * sr).round().clamp(0.0, len as f64) as i64;
                        resort = Some(n.t);
                        ed.changed = true;
                    }
                }
                let mut vv = n.v;
                let before = vv;
                let bv = ui
                    .add(
                        egui::DragValue::new(&mut vv)
                            .speed(0.002)
                            .range(rmin..=rmax)
                            .clamp_existing_to_range(false),
                    )
                    // v588 (law 6/7, v581 hover contract): the value cell was
                    // the row's only un-hovered control — its siblings (the
                    // position cells above) name what they do + the gesture.
                    .on_hover_text("node value \u{b7} drag or type to set it \u{b7} stays inside the target's range");
                if p_changed(&bv, before, &mut vv) {
                    n.v = vv;
                    ed.changed = true;
                }
                // v27: one CONTINUOUS curvature for the segment
                // arriving at this node replaces
                // the old four-mode dropdown.
                let mut cc = n.c;
                let before = cc;
                let bc = ui
                    .add_sized(
                        // v588 (law 6/7): the ONE parameter-row slider cell —
                        // the clip-props strip's v513 kit token family
                        // (CLIP_SLIDER_*), was a 140x18 one-off with no
                        // explicit trailing fill.
                        [crate::kit::CLIP_SLIDER_W, crate::kit::CLIP_SLIDER_H],
                        egui::Slider::new(&mut cc, -1.0..=1.0)
                            .text("curve")
                            .custom_formatter(|v, _| format!("{v:+.2}"))
                            .trailing_fill(true),
                    )
                    .on_hover_text(
                        "curvature of the segment arriving at this node: 0 straight \u{b7} \
                                 + rushes away from the previous node and settles in softly \u{b7} \
                                 \u{2212} eases away and rushes in (\u{b1}1 = the old slow/fast \
                                 curves, sine/ease presets build on this)",
                    );
                if p_changed(&bc, before, &mut cc) {
                    n.c = cc;
                    ed.changed = true;
                }
                if ui
                    // v588 (law 6/7, v176/v181 family): the destructive
                    // slot wears the DESTROY token — the rack's "delete
                    // file" identity; behavior untouched.
                    .button(
                        RichText::new("delete").color(crate::kit::active_palette().destroy),
                    )
                    .on_hover_text("remove the selected curve node (one node always stays)")
                    .clicked()
                {
                    if ed.nodes.len() > 1 {
                        let gone = ed.sel + 1;
                        ed.nodes.remove(ed.sel);
                        ed.sel = ed.sel.saturating_sub(1);
                        ed.changed = true;
                        self.status = format!(
                            "automation: node #{gone} deleted \u{b7} {id}",
                            id = ed.target
                        );
                    } else {
                        self.status =
                            "automation: the last node always stays \u{b7} close the window to discard"
                                .to_string();
                    }
                }
            } else {
                // v588 (law 6/7): the empty-state message was a plain 13 px
                // label in a window whose own hint idiom (AUTO_HINT, the
                // "unsaved" readout) is weak+italics — one treatment now.
                ui.label(
                    RichText::new("no node selected \u{2014} click the curve to add one")
                        .weak()
                        .italics(),
                );
            }
        });
        if let Some(tt) = resort {
            ed.nodes.sort_by_key(|n| n.t);
            ed.sel = ed.nodes.iter().position(|n| n.t == tt).unwrap_or(ed.sel);
        }

        // ---- v26: one-click shape presets -----------------------
        // The whole point: a usable curve in ONE click. Each preset
        // REPLACES the node set, mapped over the full length and the
        // target's own min..max — every endpoint stays editable.
        // v30 R3: the presets are FILES now (same system as effect
        // user presets): the nine factory shapes seed into
        // `<data>/automation presets/` once, live in one list with
        // whatever the user saved, and can be deleted or added to
        // from here. Normalised storage = one shape fits any
        // target and length.
        ui.horizontal_wrapped(|ui| {
            // v588: captions via kit::caption (law 6/7).
            crate::kit::caption_col(ui, "presets:");
            if !crate::automation::presets_dir().exists() {
                crate::automation::seed_factory_presets();
            }
            for name in crate::automation::list_presets() {
                let btn = ui.button(&name).on_hover_text(
                    "replace the whole curve with this shape, spanning the \
                             target's full range; right-click to delete it",
                );
                if btn.clicked() {
                    match crate::automation::load_preset(&name) {
                        Some(sp) => {
                            ed.nodes = sp.apply(len, rmin, rmax);
                            ed.sel = 0;
                            ed.drag = None;
                            ed.changed = true;
                            // v179: a preset REPLACES every node — the
                            // user must see what landed and where.
                            self.status = format!(
                                "automation: preset \u{201c}{name}\u{201d} applied \u{b7} {} nodes \u{b7} {id}",
                                ed.nodes.len(),
                                id = ed.target
                            );
                        }
                        None => {
                            self.status = format!(
                                "preset \u{201c}{name}\u{201d} is unreadable \u{b7} {id} unchanged",
                                id = ed.target
                            )
                        }
                    }
                }
                let nm = name.clone();
                btn.context_menu(crate::kit::scrolled(|ui| {
                    // v588 (law 6/7): destructive slot wears DESTROY.
                    if ui
                        .button(
                            RichText::new("delete preset").color(crate::kit::active_palette().destroy),
                        )
                        .on_hover_text("delete this preset file from disk")
                        .clicked()
                    {
                        let _ = crate::automation::delete_preset(&nm);
                        self.status = format!("preset \u{201c}{nm}\u{201d} deleted");
                        ui.close();
                    }
                }));
            }
            ui.separator();
            // v585: the save group (label + 110 px box + button) starts a
            // fresh row when the rest of this one cannot hold the box -
            // its hint text was cut by the window edge.
            if ui.available_rect_before_wrap().width() < AUTO_SAVE_GROUP_W {
                ui.end_row();
            }
            // v588: caption via kit::caption (law 6/7).
            crate::kit::caption_col(ui, "save:");
            ui.add(
                crate::kit::text_box(&mut self.auto_preset_name)
                    .desired_width(110.0)
                    .hint_text("new preset name"),
            );
            if ui
                .button("save curve")
                .on_hover_text(
                    "store the current node set as a preset (saved normalised, so it \
                             fits any target and length; the name box picks the file)",
                )
                .clicked()
            {
                let nm = self.auto_preset_name.trim().to_string();
                if nm.is_empty() {
                    self.status = "preset: type a name first".into();
                } else {
                    let sp = crate::automation::ShapePreset::from_nodes(&ed.nodes, len, rmin, rmax);
                    match crate::automation::save_preset(&nm, &sp) {
                        Ok(()) => {
                            self.status = format!("preset \u{201c}{nm}\u{201d} saved");
                            self.auto_preset_name = String::new();
                        }
                        Err(e) => self.status = format!("preset save failed: {e}"),
                    }
                }
            }
        });
        ui.horizontal(|ui| {
            if ui.button("Save as new asset + clip").on_hover_text("render the edits into a NEW sample and drop a clip").clicked() {
                *action = 1;
            }
            if ed.asset.is_some() && ui.button("Save (overwrite asset)").on_hover_text("save the edits in this project\u{2019}s asset \u{b7} a library file stays as it is").clicked() {
                *action = 2;
            }
            // v583: the manager's own Close button is retired — the window's
            // X (floating) / the dock header x (docked) is its twin: both end
            // in `auto_edit = None` (auto_pass `!open`, `dyn_set`).
            if ed.changed {
                ui.label(RichText::new("unsaved").weak().italics()).on_hover_text(
                    "edits live in this window only \u{b7} a Save button writes the asset",
                );
            }
            // Keep the type strip in the actions row. Only nodes with an arriving
            // segment get the named CURVE_TYPES; the slider and wheel edit its amount.
            if ed.sel > 0 && ed.sel < ed.nodes.len() {
                let cur = ed.nodes[ed.sel].c;
                ui.separator();
                // v588: caption via kit::caption (law 6/7) — the roll's
                // curve-type strip uses the SAME helper + wording.
                crate::kit::caption(ui, "curve type:", false)
                    .on_hover_text("shape of the segment arriving at the selected node");
                for (name, val, tip) in crate::automation::CURVE_TYPES.iter().map(|(n, v)| {
                    (
                        *n,
                        *v,
                        match *n {
                            "straight" => "straight line into this node (amount 0.00)",
                            "settle" => {
                                "rush away from the previous node, arrive SOFT here (+0.75)"
                            }
                            _ => "ease away from the previous node, RUSH in here (-0.75)",
                        },
                    )
                }) {
                    let active = crate::automation::shape_word(cur) == name;
                    if ui
                        .selectable_label(active, name)
                        .on_hover_text(format!(
                            "{tip} \u{b7} amount: wheel over the node, or HOLD it and wheel (\u{b1}0.1 per notch, \u{b1}1 = strongest) \u{b7} dbl-click a node cycles"
                        ))
                        .clicked()
                        && (cur - val).abs() > 1e-6
                    {
                        ed.nodes[ed.sel].c = val;
                        ed.changed = true;
                        self.status = format!(
                            "{AUTO_SEG_ECHO}{} > {name} ({val:+.2}) \u{b7} {id}",
                            ed.sel + 1,
                            id = ed.target
                        );
                    }
                }
            }
        });
    }
}
