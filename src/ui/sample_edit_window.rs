//! The "Edit sample" window: canvas, trim and fade handles, and the controls
//! under it. `ui.rs` opens it and commits its edits (`se_commit`); the
//! settings it changes are `SampleEdit` in `src/sample_edit.rs`.

use super::*;

// The editor is a singleton even when the selected sample changes.
fn host_id() -> egui::Id { egui::Id::new("sample_editor_host") }

pub(super) fn editing(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(host_id().with("gesture")).unwrap_or(false))
}

impl App {
    fn native_sample_editor(&mut self, ctx: &egui::Context, host: native_panel::Host) {
        if let Some(ai) = self.sample_edit_win.as_deref().and_then(|key| self.se_asset(key)) {
            let title = format!("Edit sample \u{2014} {}", self.assets[ai].name);
            let id = egui::ViewportId::from_hash_of(host_id());
            ctx.show_viewport_immediate(id, host.builder(title), |ui, class| {
                // A backend without an immediate renderer falls back to an
                // embedded window on the root. Never re-enter the host there.
                if class != egui::ViewportClass::Immediate {
                    ui.ctx().data_mut(|d| d.remove::<native_panel::Host>(host_id()));
                    return;
                }
                let child = ui.ctx();
                // Read the child's keys before taking the edit snapshot. The
                // root runs history_observe; only the gesture owner can tell
                // when a continuous edit ends.
                let active = editing(child) || param_history::user_acted(child);
                if active && !self.edit_gesture(child) {
                    self.hist.seal();
                }
                if !self.keys_taken(child) {
                    if let Some(redo) = undo_combo(child, &self.short_keys) {
                        self.history_step(redo);
                    }
                }
                self.sample_edit_window(ui);
                let held = active && (ui.input(|i| i.pointer.any_down()) || self.edit_hold.is_some());
                ui.ctx().data_mut(|d| d.insert_temp(host_id().with("gesture"), held));
            });
            if self.sample_edit_win.is_some() {
                return;
            }
        }
        self.sample_edit_win = None;
        ctx.data_mut(|d| {
            d.remove::<native_panel::Host>(host_id());
            d.remove::<bool>(host_id().with("gesture"));
        });
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }

    pub(super) fn sample_edit_window(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx();
        if ctx.viewport_id() == egui::ViewportId::ROOT && !ctx.embed_viewports() {
            if let Some(host) = ctx.data(|d| d.get_temp::<native_panel::Host>(host_id())) {
                return self.native_sample_editor(ctx, host);
            }
        }
        let Some(key) = self.sample_edit_win.clone() else {
            return;
        };
        let Some(ai) = self.se_asset(&key) else {
            self.sample_edit_win = None;
            return;
        };
        let aname = self.assets[ai].name.clone();
        let cur = self.sample_edits.get(&key).cloned().unwrap_or_default();
        let mut ed = cur.clone();
        let mut save_as = false;
        let mut reset = false;
        let mut open = true;
        let mut audition = false;
        let sr = self.sample_rate.max(48_000) as f64;
        // v63: the canvas shows the LIVE edited buffer — `se_apply`
        // re-renders into `assets[ai].data` on every committed edit, so
        // what is painted is what playback (same Arc, pushed to the
        // engine) will mix. `src_len` is the pristine length: the strip
        // tick shows how far the stretched output sits from the source.
        let data = self.assets[ai].data.clone();
        let src_len = self
            .se_source
            .get(&key)
            .map(|d| d.len())
            .unwrap_or_else(|| data.len());
        let out_len = data.len();
        let n_env_targets = self.env_apply_targets(&key).count();
        let mut env_apply_all = false;

        let id = egui::Id::new(("sewin", key.clone()));
        let contents = |ui: &mut egui::Ui| {
                // v596 (card t_cc74bcbb, UI sweep sampleedit-scroll): below the
                // natural content height - a resize drag (egui clamps only the
                // WIDTH against the content min) or the screen clamp at the
                // 780x480 app floor - the loop / fade / save-as rows were
                // silently CLIPPED with no scrollbar. The whole body now rides
                // the shared `kit::floating_scroll` (law 6, the v505/v587 idiom):
                // bars paint ONLY on overflow, none when it fits. Rows keep
                // wrapping at the VIEWPORT width (`set_max_width`, minus the
                // SOLID bar band the wrapper installs); an unbounded region
                // (auto-sized float) has no frame to scroll inside and paints
                // straight through.
                let mut body = |ui: &mut egui::Ui| {
                // v589 (card t_c52f63da): header rows 2 -> 1 - the info line
                // and the audition button share ONE wrapped row (the v584
                // family idiom: folds at narrow widths, never clips).
                ui.horizontal_wrapped(|ui| {
                    audition = sample_header_tools::audition_button(ui, self, ai, &key).clicked();
                    if self.sample_rate == 0 {
                        ui.label("waiting for the audio engine\u{2026}");
                    }
                    ui.label("Edits apply live, are saved with the project, and never touch the source file.");
                });
                // ---- v63 waveform canvas --------------------------------------
                // One allocated response covers the canvas AND the stretch strip
                // below it, so a single gesture set owns every handle.
                let canvas_h = 210.0f32;
                let strip_h = 18.0f32;
                let want_w = ui.available_width().max(320.0);
                let (area, resp) = ui.allocate_exact_size(
                    egui::vec2(want_w, canvas_h + 3.0 + strip_h),
                    egui::Sense::click_and_drag(),
                );
                let canvas = egui::Rect::from_min_size(area.min, egui::vec2(area.width(), canvas_h));
                let strip = egui::Rect::from_min_size(
                    egui::pos2(area.min.x, canvas.max.y + 3.0),
                    egui::vec2(area.width(), strip_h),
                );
                let p = ui.painter();
                let rect = canvas;
                p.rect_filled(rect, 0.0, COL_SE_CANVAS);
                p.rect_stroke(rect, 0.0, egui::Stroke::new(1.0, COL_SE_CANVAS_EDGE), egui::StrokeKind::Inside);
                // Time domain: the WIDER of source and output, so a stretched
                // sample visibly grows past the source tick and a compressed
                // one visibly shrinks short of it.
                let domain = (src_len.max(out_len)).max(1) as f64;
                let x_of = |s: f64| rect.min.x + (s / domain) as f32 * rect.width();
                let t_of = |x: f32| ((x - rect.min.x) as f64 / rect.width() as f64) * domain;
                let mid = (rect.min.y + rect.max.y) * 0.5;
                let half = (rect.height() * 0.5 - 2.0).max(3.0);
                // seconds grid: the faint time marks stay under the waveform,
                // but their seconds captions carry a canvas-coloured patch so
                // loud full-scale columns cannot paint through the glyphs.
                for gi in 1..8 {
                    let gx = rect.min.x + rect.width() * gi as f32 / 8.0;
                    p.line_segment(
                        [egui::pos2(gx, rect.min.y), egui::pos2(gx, rect.max.y)],
                        egui::Stroke::new(1.0, COL_SE_GRID_LINE),
                    );
                }
                // waveform: min/max column per pixel, peak-normalized like the
                // arranger's clips (a quiet edit stays legible). Columns map
                // the DOMAIN, so a compressed sample visibly ends short of
                // the source tick instead of filling the canvas.
                let n = out_len;
                if n > 0 {
                    let cols = rect.width().max(1.0) as usize;
                    let pxw = rect.width() / cols as f32;
                    let mut peak = 1e-6f32;
                    for &v in data.iter() {
                        let a = v.abs();
                        if a > peak {
                            peak = a;
                        }
                    }
                    let norm = 1.0 / peak;
                    for c in 0..cols {
                        let s0 = ((c as f64) * domain / cols as f64) as usize;
                        let s1 = (((c + 1) as f64) * domain / cols as f64).min(n as f64) as usize;
                        if s0 >= n || s0 >= s1 {
                            continue;
                        }
                        let (mut mn, mut mx) = (f32::MAX, f32::MIN);
                        for &v in &data[s0..s1] {
                            if v < mn {
                                mn = v;
                            }
                            if v > mx {
                                mx = v;
                            }
                        }
                        let x = rect.min.x + (c as f32 + 0.5) * pxw;
                        let y0 = mid - (mx * norm).min(1.0) * half;
                        let y1 = mid - (mn * norm).max(-1.0) * half;
                        p.line_segment(
                            [egui::pos2(x, y0), egui::pos2(x, y1.max(y0 + 0.6))],
                            egui::Stroke::new(1.0, COL_SE_WAVE.linear_multiply(0.9)),
                        );
                    }
                }
                p.line_segment(
                    [egui::pos2(rect.min.x, mid), egui::pos2(rect.max.x, mid)],
                    // v178 (ts-028 exact-token adoption): the zero axis IS
                    // the kit separator gray.
                    egui::Stroke::new(1.0, crate::kit::active_palette().sep_soft),
                );
                // fades as translucent curves ON the waveform
                let fin_s = (ed.fade_in_ms.max(0.0) as f64 * sr / 1000.0).min(out_len as f64);
                let fout_s = (ed.fade_out_ms.max(0.0) as f64 * sr / 1000.0).min(out_len as f64);
                let fi_mid = if fin_s > 0.0 {
                    se_paint_fade(ui, rect, rect.min.x, x_of(fin_s), ed.fade_in_shape(), true, COL_SE_FI)
                } else {
                    rect.min
                };
                let fo_mid = if fout_s > 0.0 {
                    se_paint_fade(ui, rect, x_of(out_len as f64 - fout_s), x_of(out_len as f64), ed.fade_out_shape(), false, COL_SE_FO)
                } else {
                    rect.right_top()
                };
                // Keep bright waveform ink out from under the ruler glyphs.
                let ruler_tone = crate::kit::legible(ui.visuals(), crate::kit::RULER_NUM);
                let ruler_font = egui::FontId::proportional(crate::kit::RULER_NUM_PX);
                for gi in 1..8 {
                    let gx = rect.min.x + rect.width() * gi as f32 / 8.0;
                    let galley = p.layout_no_wrap(se_seconds(domain * gi as f64 / 8.0 / sr), ruler_font.clone(), ruler_tone);
                    let label = egui::Align2::LEFT_CENTER.anchor_size(
                        egui::pos2(gx + 2.0, rect.max.y - 8.0), galley.size(),
                    );
                    p.rect_filled(label, 0.0, COL_SE_CANVAS);
                    p.galley(label.min, galley, ruler_tone);
                }
                // ---- stretch strip ----------------------------------------
                p.rect_filled(strip, 0.0, COL_SE_STRIP_BG);
                p.rect_stroke(strip, 0.0, egui::Stroke::new(1.0, crate::kit::active_palette().sep_soft), egui::StrokeKind::Inside);
                let src_x = x_of(src_len as f64);
                p.line_segment(
                    [egui::pos2(src_x, strip.min.y + 2.0), egui::pos2(src_x, strip.max.y - 2.0)],
                    egui::Stroke::new(1.0, COL_SE_SRC_TICK),
                );
                let stretch_x = x_of((out_len as f64).min(domain));
                // v1096: the gap between the source end and the edited end is
                // filled (waveform tint, dimmed - no new token) so shortening
                // / lengthening reads as WHICH SIDE the edited end sits; no
                // gap = equal duration.
                if (stretch_x - src_x).abs() >= 1.0 {
                    let (a, b) = (stretch_x.min(src_x), stretch_x.max(src_x));
                    p.rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(a, strip.center().y - 2.0),
                            egui::pos2(b, strip.center().y + 2.0),
                        ),
                        0.0,
                        COL_SE_WAVE.gamma_multiply(0.4),
                    );
                }
                // v592: the marker (2 px line + r4.5 dot) is DRAWN inside the
                // strip even when its x sits on the strip edge; the hit-test
                // keeps the true `stretch_x`.
                let marker_x = stretch_x.clamp(strip.min.x + 5.0, strip.max.x - 5.0);
                // v592: the two strip captions are placed by ONE pure layout
                // (`se_strip_labels`) so neither can sit under the stretch
                // marker, run past the window clip, or collide with the other.
                // v1096 (card t_00aca723): the strip is a LABELED duration
                // comparison on the canvas's own time scale: the grey tick is
                // the source end, the blue marker the edited end, the ratio
                // is spelled out and equality says so.
                let (src_txt, readout) = se_strip_captions(src_len as f64 / sr, out_len as f64 / sr, ed.stretch);
                let rd_w = p.layout_no_wrap(readout.clone(), egui::FontId::proportional(9.0), COL_SE_READOUT).size().x;
                let src_w = p.layout_no_wrap(src_txt.clone(), egui::FontId::proportional(9.0), COL_SE_SRC_TXT).size().x;
                // The buffer and marker still describe the rendered output.
                // Only the stretch setting is pending; keep the measured duration.
                let (readout, rd_w) = if self.se_defer.as_deref() == Some(key.as_str())
                    && matches!(self.se_drag.as_ref().map(|d| d.kind), Some(SeDragKind::Stretch))
                    && ui.input(|i| i.pointer.primary_down() && !i.pointer.primary_released())
                {
                    let text = format!("{readout} (on release)");
                    let width = p.layout_no_wrap(text.clone(), egui::FontId::proportional(9.0), COL_SE_READOUT).size().x;
                    (text, width)
                } else {
                    (readout, rd_w)
                };
                let (rd_r, src_r) = se_strip_labels(strip, src_x, marker_x, rd_w, src_w);
                p.text(
                    src_r.left_center(),
                    egui::Align2::LEFT_CENTER,
                    src_txt,
                    egui::FontId::proportional(9.0),
                    COL_SE_SRC_TXT,
                );
                p.line_segment(
                    [egui::pos2(marker_x, strip.min.y + 1.0), egui::pos2(marker_x, strip.max.y - 1.0)],
                    egui::Stroke::new(2.0, COL_SE_WAVE),
                );
                p.circle_filled(egui::pos2(marker_x, strip.center().y), 4.5, COL_SE_WAVE);
                p.text(
                    rd_r.left_center(),
                    egui::Align2::LEFT_CENTER,
                    readout,
                    egui::FontId::proportional(9.0),
                    COL_SE_READOUT,
                );
                let mut geom = SeGeom {
                    rect,
                    strip,
                    fi_x: x_of(fin_s),
                    fi_mid,
                    fo_x: x_of(out_len as f64 - fout_s),
                    fo_mid,
                    fi_active: fin_s > 0.0,
                    fo_active: fout_s > 0.0,
                    stretch_x,
                };
                geom.separate_fade_shapes();
                for (_, center, color, ring) in geom.fade_targets() {
                    if ring {
                        p.circle_filled(center, 4.5, color);
                        p.circle(center, crate::kit::SAMPLE_FADE_RING_R, egui::Color32::TRANSPARENT,
                            egui::Stroke::new(1.0, color.linear_multiply(0.5)));
                    } else {
                        p.circle_filled(center, crate::kit::SAMPLE_FADE_DOT_R, color.linear_multiply(0.9));
                    }
                }
                let stretch_range = sample_header_tools::STRETCH_RANGE;
                // ---- gestures -------------------------------------------------
                let primary = egui::PointerButton::Primary;
                let release = ui.input(|i| {
                    i.events.iter().find_map(|event| match *event {
                        egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, .. } => Some(pos),
                        _ => None,
                    })
                });
                // A handle owns the gesture only if the primary press hit it.
                // Use that event's position, not a later move in this frame.
                if release.is_none() && resp.hovered() {
                    let press = ui.input(|i| i.events.iter().rev().find_map(|event| match event {
                        egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, .. } => Some(*pos),
                        _ => None,
                    }));
                    if let Some((pos, kind)) = press.and_then(|pos| se_hit(&geom, pos).map(|kind| (pos, kind))) {
                        self.se_drag = Some(SeDrag { kind, start_x: pos.x, stretch0: ed.stretch });
                    }
                }
                let drag_pos = if let Some(pos) = release {
                    // Egui no longer reports `dragged_by` on primary-up.
                    // Accept the release position of an armed drag, including
                    // when its first movement crosses the threshold on up.
                    (resp.drag_stopped() || ui.input(|i| i.pointer.is_decidedly_dragging())).then_some(pos)
                } else if resp.dragged_by(primary) {
                    ui.input(|i| i.pointer.interact_pos())
                } else {
                    None
                };
                if let (Some(drag), Some(pos)) = (self.se_drag.as_ref(), drag_pos) {
                    match drag.kind {
                        SeDragKind::FadeIn => {
                            let s = t_of(pos.x.max(rect.min.x)).clamp(0.0, out_len as f64);
                            ed.fade_in_ms = (s * 1000.0 / sr) as f32;
                        }
                        SeDragKind::FadeOut => {
                            // Same time scale as paint; measure back from the edited end.
                            let s = (out_len as f64 - t_of(pos.x.min(rect.max.x))).clamp(0.0, out_len as f64);
                            ed.fade_out_ms = (s * 1000.0 / sr) as f32;
                        }
                        SeDragKind::FadeInShape => {
                            let g = ((rect.max.y - 2.0 - pos.y) / (rect.height() - 4.0)).clamp(0.0, 1.0);
                            ed.fade_in_curvature = Some(crate::automation::curvature_through(g));
                        }
                        SeDragKind::FadeOutShape => {
                            let g = ((rect.max.y - 2.0 - pos.y) / (rect.height() - 4.0)).clamp(0.0, 1.0);
                            ed.fade_out_curvature = Some(crate::automation::curvature_through(g));
                        }
                        SeDragKind::Stretch => {
                            // The painted end stays on the measured duration axis.
                            // For input, map each side of the grab logarithmically
                            // to the slider limit, one point inside the viewport.
                            let view = ui.ctx().viewport_rect();
                            let left = view.left() + 1.0;
                            let right = view.right() - 1.0;
                            let dx = pos.x - drag.start_x;
                            let (travel, limit) = if dx < 0.0 {
                                (drag.start_x - left, *stretch_range.start())
                            } else {
                                (right - drag.start_x, *stretch_range.end())
                            };
                            let t = (dx.abs() / travel.max(1.0)).min(1.0);
                            let start = drag.stretch0.clamp(*stretch_range.start(), *stretch_range.end());
                            ed.stretch = if t == 1.0 { limit } else { start * (limit / start).powf(t) };
                        }
                    }
                }
                // Clear before the single se_commit below, so a final value
                // replaces (rather than separately flushing) a deferred edit.
                if release.is_some() || !ui.input(|i| i.pointer.button_down(primary)) {
                    self.se_drag = None;
                }
                let resp = resp.on_hover_text(
                    "drag: fade handles = length \u{b7} dots on the curves = shape \u{b7} strip: grey tick = source end, blue marker = edited end (drag left to shorten, right to lengthen)",
                );
                // Use the capture hit-test, including its overlap priority.
                // Inert canvas leaves the cursor unclaimed.
                if let Some(kind) = resp.hover_pos().and_then(|pos| se_hit(&geom, pos)) {
                    ui.ctx().set_cursor_icon(match kind {
                        SeDragKind::FadeIn | SeDragKind::FadeOut | SeDragKind::Stretch => egui::CursorIcon::ResizeHorizontal,
                        SeDragKind::FadeInShape | SeDragKind::FadeOutShape => egui::CursorIcon::ResizeVertical,
                    });
                }
                self.se_geom = Some(geom);
                // ---- precision controls (unchanged contract) ---------------
                ui.separator();
                ui.horizontal(|ui| {
                    // v1105: the ONE reverse renderer (shared with the clip header).
                    sample_header_tools::reverse_toggle(ui, &mut ed);
                    sample_header_tools::pingpong_toggle(ui, &mut ed);
                });
                // v2010: every row wraps, because its slider and box need the room.
                let len_ms = self.se_len_ms(out_len);
                ui.horizontal_wrapped(|ui| {
                    sample_header_tools::pitch_control(ui, &mut ed);
                    sample_header_tools::stretch_cell(ui, &mut ed);
                    sample_header_tools::keep_pitch_toggle(ui, &mut ed);
                });
                ui.label(crate::kit::section_title("Pitch bend"));
                ui.horizontal_wrapped(|ui| sample_header_tools::bend_controls(ui, &mut ed));
                ui.separator();
                ui.horizontal_wrapped(|ui| sample_header_tools::fade_in(ui, &mut ed, "fade in", len_ms));
                ui.horizontal_wrapped(|ui| sample_header_tools::fade_out(ui, &mut ed, "fade out", len_ms));
                // Sampler-only edits: the same controls also run in the header.
                // The existing commit below publishes the HostLoop and HostTrim tables.
                ui.separator();
                ui.horizontal(|ui| {
                    sample_header_tools::loop_toggle(ui, &mut ed);
                    sample_header_tools::loop_seam_curve(ui, &mut ed);
                });
                ui.horizontal_wrapped(|ui| {
                    sample_header_tools::attack_skip(ui, &mut ed, len_ms);
                    sample_header_tools::tail_cut(ui, &mut ed, len_ms);
                });
                // ---- v1075 (card t_11f2375d, sampler envelope series): per-recording
                // amplitude envelope. The header shares these controls and their
                // commit path; the editor lays them out in three aligned rows.
                ui.separator();
                let (auto_a, auto_r) = se_auto_env(&data, sr, &ed);
                ui.horizontal_wrapped(|ui| {
                    crate::kit::caption_cell(ui, "envelope", crate::kit::SE_CAPTION_COL_W);
                    sample_envelope_controls::attack_decay(ui, &mut ed, auto_a);
                });
                ui.horizontal_wrapped(|ui| {
                    crate::kit::caption_cell(ui, "", crate::kit::SE_CAPTION_COL_W);
                    sample_envelope_controls::sustain_release(ui, &mut ed, auto_r);
                });
                ui.horizontal_wrapped(|ui| {
                    crate::kit::caption_cell(ui, "", crate::kit::SE_CAPTION_COL_W);
                    sample_envelope_controls::curve(ui, &mut ed);
                    sample_envelope_controls::auto(ui, &mut ed, "auto");
                    env_apply_all = env_apply_all_button(ui, n_env_targets > 0).clicked();
                });
                // ---- End sample envelope.
                ui.separator();
                let duration = se_duration_change(src_len as f64 / sr, out_len as f64 / sr);
                let stretch = se_stretch_caption(ed.stretch);
                ui.label(format!("{duration} \u{b7} {stretch} \u{b7} {:+.0} ct", ed.pitch_cents));
                ui.horizontal(|ui| {
                    crate::kit::caption_cell(ui, "save as", crate::kit::SE_CAPTION_COL_W);
                    let name = self.se_export_name(&key, &aname);
                    save_as = sample_header_tools::export_controls(ui, &key, name).1.clicked();
                    if sample_reset_button(ui, "reset", Some(&cur)).clicked() {
                        reset = true;
                    }
                });
                };
                if !ui.available_size().is_finite() {
                    body(ui);
                    return;
                }
                let w = (ui.available_width() - crate::kit::SCROLLBAR_W).max(40.0);
                let out = crate::kit::floating_scroll(
                    ui,
                    |a| a.id_salt("se_body_scroll").auto_shrink([false, false]),
                    |ui| {
                        ui.set_max_width(w);
                        body(ui)
                    },
                );
                // Published for the v596 pin: (content size, viewport size).
                ui.ctx().data_mut(|d| {
                    d.insert_temp(
                        egui::Id::new(SE_SCROLL_EXTENT),
                        (out.content_size, out.inner_rect.size()),
                    )
                });
        };
        if ui.ctx().viewport_id() != egui::ViewportId::ROOT {
            open = !ui.input(|i| i.viewport().close_requested());
            egui::CentralPanel::default().show(ui, |ui| ui.push_id(id, contents));
        } else if let Some(window) = egui::Window::new(format!("Edit sample \u{2014} {aname}"))
            .id(id)
            .open(&mut open)
            // v596: explicit natural size - see SE_WIN_W/SE_WIN_H.
            .default_size(egui::vec2(SE_WIN_W, SE_WIN_H))
            .show(ctx, contents)
        {
            // Only egui's own primary title drag can detach, never a fade,
            // stretch or resize drag that happens to end outside the root.
            if open && !ctx.embed_viewports() && ctx.drag_stopped_id() == Some(id.with("__title_click"))
                && ctx.input(|i| i.pointer.primary_released())
            {
                if let Some(p) = ctx.pointer_interact_pos().filter(|p| !ctx.viewport_rect().contains(*p)) {
                    let size = window.response.rect.size().max(egui::vec2(SE_WIN_W, SE_WIN_H));
                    let drop = p - egui::vec2(size.x * 0.5, 0.0);
                    let host = native_panel::Host::at_drop(ctx, Some(drop), size);
                    ctx.data_mut(|d| d.insert_temp(host_id(), host));
                    self.status = format!("{aname}: sample editor moved to a separate window");
                    ctx.request_repaint();
                }
            }
        }
        if !open {
            self.sample_edit_win = None;
            self.se_geom = None;
            self.se_drag = None;
            self.se_defer = None;
        }
        self.se_user_commit(ui.ctx(), &key, ed, reset);
        if save_as {
            self.se_save_draft(&key);
        }
        if audition {
            self.preview_asset(ai);
        }
        if env_apply_all {
            self.request_env_apply_all(&key, &aname, n_env_targets);
        }
    }
}
