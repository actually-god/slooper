//! The piano roll's body: toolbar, keys, ruler, note grid, glide and velocity
//! lanes, footer, and every gesture on them. `App::roll_inner` in `ui.rs` is
//! its only caller; window, focus and saving stay there.

use super::*;

impl App {
    /// v3570: one row of the `preview:` list, its name filling the width left
    /// by the mixer's synth chip. Returns (name clicked, chip clicked).
    fn preview_list_row(ui: &mut egui::Ui, on: bool, name: &str, tip: &str, chip_tip: String) -> (bool, bool) {
        let h = ui.spacing().interact_size.y;
        egui::Sides::new().shrink_left().show(
            ui,
            |ui| {
                // The first pass only measures: a filled row would widen the list.
                let w = if ui.is_sizing_pass() { 0.0 } else { ui.available_width() };
                rack_aligned_button(ui, egui::vec2(w, h), egui::Button::selectable(on, fit_row(ui, name)))
                    .on_hover_text(tip)
                    .clicked()
            },
            |ui| {
                ui.add_sized([MIX_STRIP_SYNTH_W, h], egui::Button::new(crate::kit::chip("\u{266a} synth")))
                    .on_hover_text(chip_tip)
                    .clicked()
            },
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn roll_body(
        &mut self,
        ui: &mut egui::Ui,
        roll: &mut PianoRoll,
        roll_meter: Option<RollMeter>,
        sec_per_beat: f64,
        step_sec: f64,
        min_len_ticks: u32,
        playhead: u64,
        sr: u32,
        save: &mut bool,
        clear: &mut bool,
        preview: &mut bool,
        stop_preview: &mut bool,
        audition: &mut Option<(u8, u8)>,
        placed: &mut Option<(u8, u8)>,
        curve_echo: &mut Option<String>,
    ) {
        let marker_meter = roll_meter.unwrap_or(RollMeter::FOUR_FOUR);
        // ---- toolbar ----
        // The icon row runs first: its Delete can remove the glide or curve
        // point that the config row below reads.
        main_toolbar::roll_toolbar(ui, self, roll);
        // v52 R6: numeric start/end/curve edits for the selected glide
        // ("easy start and end point edits and curvature amounts").
        let mut rbake = false;
        let sel_si = roll.selected_glide();
        // v463 (card t_bc486faa, UI sweep roll-overlap): the per-point curve
        // TYPE strip (selected curve point's straight/settle/rush + amount)
        // used to FLOAT as an overlay band on the canvas bottom, painted over
        // the velocity lane's own label + bars (strip y697-712 vs lane label
        // y699-708 at the default size). It now rides the toolbar's trailing
        // slot like the glide controls (law 3: flow layout, never a floating
        // band) - `None` when no point with an arriving segment is selected.
        let sel_nb_c: Option<f32> = roll.sel_nb_pt.and_then(|(ni, pi)| {
            roll.pat
                .notes
                .get(ni)
                .and_then(|n| n.bend)
                .and_then(|ci| roll.pat.note_bends.get(ci as usize))
                .and_then(|nb| nb.pts.get(pi))
                .map(|p| p.c.unwrap_or(0.0))
        });
        let mut nb_picked: Option<(&'static str, f32)> = None;
        ui.horizontal(|ui| {
                    // v3450: the rack toolbar's tighter gap keeps "clear" inside
                    // the window at the larger text size.
                    crate::kit::compact_gap(ui);
                    // DAW-style routing: pick the TRACK whose instrument AND
                    // mixer chain previews this pattern.
                    ui.label("preview:");
                    // v96 (sc-2): the route is a MULTI-SELECT set — track
                    // rows TOGGLE, so one preview can play a whole
                    // selection (this is what makes an SC pair audible).
                    // The egui 0.36 ComboBox defaults to CloseOnClick,
                    // which would kill the popup after the first toggle —
                    // CloseOnClickOutside keeps it open for a run of
                    // clicks; the default row = clear the set.
                    let route = self.preview_route();
                    let default_row = self.preview_default_label();
                    let cur_label = if route.is_empty() {
                        format!("\u{266a} {default_row}")
                    } else {
                        format!("\u{266a} {}", self.preview_set_label(&route))
                    };
                    let mut toggle: Option<usize> = None;
                    let mut to_default = false;
                    // v3570: the row whose synth chip was clicked.
                    let mut synth_of: Option<usize> = None;
                    egui::ComboBox::from_id_salt("roll_track_pick")
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        // v382: kept narrow because this row sets the window
                        // width; popup rows stay full-width, only the
                        // collapsed label ellipsizes.
                        .width(122.0)
                        .selected_text(cur_label)
                        // v3240: the open list has a search box. A row stays
                        // its own track, and is found by its whole name.
                        .show_ui(ui, crate::kit::searchable(|ui, find| {
                            let mut divide = find.shows(&default_row);
                            if divide {
                                let (named, chip) = Self::preview_list_row(
                                    ui,
                                    route.is_empty(),
                                    &default_row,
                                    "Preview through this script synth alone, with no track and no effects chain",
                                    "Choose the synth this row previews with \u{b7} no track changes".into(),
                                );
                                to_default = named;
                                if chip {
                                    synth_of = Some(PREVIEW_SYNTH);
                                }
                            }
                            // v38 R3: every row reads the ENGINE TABLE —
                            // the instrument actually loaded on that
                            // track right now, never a stale mirror.
                            for t in 0..self.n_tracks {
                                let name = self.roll_track_label(t);
                                if !find.shows(&name) {
                                    continue;
                                }
                                if std::mem::take(&mut divide) {
                                    ui.separator();
                                }
                                let (named, chip) = Self::preview_list_row(
                                    ui,
                                    route.contains(&t),
                                    &name,
                                    "Toggle this track in/out of the preview route — its CURRENT instrument AND its effects chain",
                                    format!(
                                        "Choose the synth of {} \u{b7} opens the synth picker, the preview ticks stay",
                                        self.arr.track_label(t, LabelForm::Prose)
                                    ),
                                );
                                if named {
                                    toggle = Some(t);
                                }
                                if chip {
                                    synth_of = Some(t);
                                }
                            }
                            // The list would cover the picker.
                            if synth_of.is_some() {
                                ui.close();
                            }
                        }));
                    if let Some(t) = synth_of {
                        self.open_synth_pick(ui.ctx(), t);
                    }
                    if to_default || toggle.is_some() {
                        // v1307: edit what the popup shows as ticked.
                        self.preview_tracks = route;
                        self.preview_picked = true;
                    }
                    if to_default {
                        self.preview_tracks.clear();
                        self.preview_piano = true;
                        self.save_config();
                        // v38 R6: picking a route confirms itself in the
                        // status line (instant feedback).
                        self.status = format!("preview \u{b7} {default_row}");
                    } else if let Some(t) = toggle {
                        if self.preview_tracks.contains(&t) {
                            self.preview_tracks.retain(|&j| j != t);
                        } else {
                            self.preview_tracks.push(t);
                            self.preview_tracks.sort();
                        }
                        // Unticking the last track picks the piano.
                        self.preview_piano = self.preview_tracks.is_empty();
                        self.save_config();
                        let route = self.preview_route();
                        self.status = if route.is_empty() {
                            format!("preview \u{b7} {default_row}")
                        } else if route.len() == 1 {
                            format!("preview \u{b7} {} \u{b7} live instrument + chain", self.roll_track_label(route[0]))
                        } else {
                            format!(
                                "preview \u{b7} {} \u{b7} live instruments + chains",
                                self.preview_set_label(&route)
                            )
                        };
                    }
                    // v37 R3: the roll's LINKED metronome — the same
                    // switch as the main header's, and the pattern preview
                    // carries the click grid stamped into its own audio.
                    if ui
                        .checkbox(&mut self.metro_on, "\u{266b} metro")
                        .on_hover_text("Metronome (same switch as the main header) \u{b7} the roll's PREVIEW carries the click grid")
                        .clicked()
                    {
                        self.send_metro();
                        // v38 R6: the toggle answers in the status line.
                        self.status = if self.metro_on {
                            "metronome ON \u{b7} previews carry the click grid".into()
                        } else {
                            "metronome OFF".into()
                        };
                    }
                    // v59 (backlog S6): the roll's OWN snap switch — the
                    // SAME app state as the grid header's (the metro
                    // pattern): composing needs magnet control without
                    // hunting for the header. step_sec above re-derives
                    // every frame, so a flip lands on the next drag.
                    ui.label("snap");
                    // v582 (card t_0346d1f4, UI sweep roll-align): icon-only
                    // widget - `checkbox(.., "")` carried an empty text atom whose
                    // icon_spacing pushed the box to the cell's left edge (snap label
                    // -> box 8 px, box -> combo 12 px); without the atom the box is
                    // CENTRED in its cell: 10 px each side.
                    if ui
                        .add(egui::Checkbox::without_text(&mut self.snap_on))
                        .on_hover_text(
                            "Note snap on/off \u{b7} the SAME switch as the grid header \
                             \u{b7} off = note drags land on any SAMPLE",
                        )
                        .changed()
                    {
                        self.save_config();
                        self.status = if self.snap_on {
                            format!("note snap ON \u{b7} {}", self.snap_label())
                        } else {
                            "note snap OFF \u{b7} drags land on any sample".into()
                        };
                    }
                    // v394 (custom snap fractions 4/4): the roll adopts the
                    // ONE shared selector body — the same App state and the
                    // same saved list as the grid header and the automation
                    // dock, so a fraction saved here shows there next frame.
                    ui.add_enabled_ui(self.snap_on, |ui| {
                        let fit = (self.sample_rate, self.bpm());
                        let mut r_changed = false;
                        let mut r_del: Option<u32> = None;
                        let rresp = egui::ComboBox::from_id_salt("roll_snap_cb")
                            .selected_text(self.snap_label())
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                            .height(snap_popup_h())
                            // v3250: the open list has a search box.
                            .show_ui(ui, crate::kit::searchable(|ui, find| {
                                r_changed = snap_selector_body(
                                    ui,
                                    find,
                                    &mut self.snap_sub,
                                    &mut self.snap_custom,
                                    &mut self.snap_custom_presets,
                                    &mut self.snap_draft,
                                    &mut self.status,
                                    fit,
                                    &|l| format!("note snap \u{b7} {l}"),
                                    &mut r_del,
                                );
                            }));
                        if r_changed {
                            self.save_config();
                        }
                        if let Some(n) = r_del {
                            self.delete_snap_custom(n);
                        }
                        rresp.response.on_hover_text(
                            "Note snap resolution \u{b7} the SAME grid as the header \u{b7} type a \
                             1/N under the list to add your own fraction (shared with every \
                             snap selector)",
                        );
                    });
                    if !self.snap_on && crate::theme::surface_bool("hints.inline", true) {
                        crate::kit::caption(ui, "(off: 1 sample)", false);
                    }
                    // v447 (card t_1b6068af, UI sweep roll-dead): the roll's
                    // `\u{2212}` / `+` zoom pair is RETIRED — its twins on this
                    // surface edit the SAME field (`px_per_beat`): the `zoom time`
                    // slider in the footer row and Ctrl+wheel over the grid.
                    // v52 R6: how much ONE wheel tick trims a note's
                    // velocity (was hard-wired \u{b1}5).
                    if ui
                        .add(egui::DragValue::new(&mut self.roll_vel_step).range(1..=32).suffix(" vel"))
                        .on_hover_text("Velocity step \u{b7} move onto a note, then wheel")
                        .changed()
                    {
                        self.save_config();
                        self.status = format!(
                            "wheel trims velocity \u{b1}{} per tick",
                            self.roll_vel_step
                        );
                    }
                    // Keep the pitch draw-mode selector in the config flow above the
                    // canvas, not over the velocity lane (`v273_draw_mode_top_config_no_overlap`).
                    crate::kit::caption(ui, "draw mode:", false)
                        .on_hover_text("how a Z+drag stroke commits: simple = ONE curve point (single bend), continuous = the smart-fit multi-point curve");
                    for (m, name, tip) in [
                        (0u8, "continuous", "smart-fit multi-point curve: fewest nodes within 4 cents, each node carrying its best curvature"),
                        (1u8, "simple", "exactly ONE curve point: the stroke becomes a single segment from start to one bend endpoint"),
                    ] {
                        let active = self.nb_draw_mode == m;
                        if ui
                            .selectable_label(active, name)
                            .on_hover_text(tip)
                            .clicked()
                            && !active
                        {
                            self.nb_draw_mode = m;
                            self.save_config();
                            // The state change answers itself (v177 law).
                            self.status = if m == 1 {
                                "pitch-curve draw mode: simple \u{b7} strokes commit as ONE curve point".to_string()
                            } else {
                                "pitch-curve draw mode: continuous \u{b7} strokes commit as a smart-fit curve".to_string()
                            };
                        }
                    }

                    // v38 R4: the preview button SHOWS the audition
                    // state — while anything is playing it reads STOP in
                    // red (was: a static green label whether or not audio
                    // ran, the "no idea if preview is on" complaint).
                    let running = self.preview_running();
                    let lbl = if running {
                        // v317: light visuals darken both tones to the 3:1
                        // floor (kit::legible; dark returns them as-is).
                        RichText::new("STOP")
                            .color(crate::kit::legible(ui.visuals(), crate::kit::PREVIEW_STOP))
                            .strong()
                    } else {
                        RichText::new("preview")
                            .color(crate::kit::legible(ui.visuals(), crate::kit::PREVIEW_GO))
                    };
                    if ui
                        .button(lbl)
                        .on_hover_text(if running {
                            "Stop the audition (SPACE does this too)"
                        } else {
                            "Audition through the picked preview track (live instrument + chain). SPACE does this too."
                        })
                        .clicked()
                    {
                        if running {
                            *stop_preview = true;
                        } else {
                            *preview = true;
                        }
                    }
                    if ui
                        .button("clear")
                        .on_hover_text("Delete every note, CC and pressure event in this pattern")
                        .clicked()
                    {
                        *clear = true;
                    }
                    // v105 (pb-3): escape hatch + discoverability for the
                    // new in-roll curves: one click clears the SELECTED
                    // notes' curves (the notes stay).
                    let n_curves = roll
                        .sel_notes
                        .iter()
                        .filter(|&&ix| {
                            roll.pat.notes.get(ix).and_then(|n| n.bend).is_some()
                        })
                        .count();
                    // v177: NEVER a dead click — the v64 clipboard-row idiom:
                    // add_enabled_ui so the button reads INACTIVE when there
                    // is nothing to clear, and the disabled hover says what
                    // arms it (a silent no-op click was the dead action).
                    ui.add_enabled_ui(n_curves > 0, |ui| {
                        if ui
                            .button("clear curve")
                            .on_hover_text("Remove the pitch curves from the selected notes (the notes stay)")
                            .on_disabled_hover_text("nothing selected carries a curve \u{b7} select a curve-carrying note, or Z+drag draws one")
                            .clicked()
                        {
                            for ix in roll.sel_notes.clone() {
                                if let Some(n) = roll.pat.notes.get_mut(ix) {
                                    n.bend = None;
                                }
                            }
                            roll.pat.bake_bends();
                            roll.pat.compact_note_bends();
                            roll.changed = true;
                            self.status =
                                format!("cleared {n_curves} curve(s) \u{b7} notes kept");
                        }
                    });
                    if ui
                        .button(RichText::new("save").strong())
                        .on_hover_text(
                            "Save as a MIDI asset in the primary folder and place \
                             a clip on the selected track at the playhead",
                        )
                        .clicked()
                    {
                        *save = true;
                    }
                    // v452 (card t_4c811326, UI sweep roll-header): the glide
                    // numeric row MERGED into this toolbar row (was a 2nd stacked
                    // header row, always present). A selected glide's t0/st/t1/st/
                    // curv controls take the TRAILING slot of the info readout
                    // (which already carries the `Z+drag` hint); no glide selected
                    // = the readout. Same widgets, same bake + echo.
                    if let Some(si) = sel_si {
                let g = roll.pat.bend_segs[si];
                let mut t0 = g.t0 as i32;
                let mut v0 = g.v0;
                let mut t1 = g.t1 as i32;
                let mut v1 = g.v1;
                let mut cv = g.curve;
                crate::kit::caption(ui, "glide \u{b7}", false);
                if ui
                    .add(egui::DragValue::new(&mut t0).range(0..=1_000_000).suffix(" t0"))
                    .on_hover_text("Glide START (ticks)")
                    .changed()
                {
                    rbake = true;
                }
                if ui
                    .add(
                        egui::DragValue::new(&mut v0)
                            .range(-12.0..=12.0)
                            .speed(0.25)
                            .suffix(" st"),
                    )
                    .on_hover_text("Pitch at the START (semitones)")
                    .changed()
                {
                    rbake = true;
                }
                if ui
                    .add(egui::DragValue::new(&mut t1).range(1..=1_000_000).suffix(" t1"))
                    .on_hover_text("Glide END (ticks)")
                    .changed()
                {
                    rbake = true;
                }
                if ui
                    .add(
                        egui::DragValue::new(&mut v1)
                            .range(-12.0..=12.0)
                            .speed(0.25)
                            .suffix(" st"),
                    )
                    .on_hover_text("Pitch at the END (semitones)")
                    .changed()
                {
                    rbake = true;
                }
                if ui
                    .add(egui::DragValue::new(&mut cv).range(-100..=100).suffix(" curv"))
                    .on_hover_text("Curvature: + bends EARLY (fast then settle), \u{2212} bends LATE")
                    .changed()
                {
                    rbake = true;
                }
                // v447 (card t_1b6068af): the `del glide` button is RETIRED —
                // Delete/Backspace, Shift+RMB and the glide RMB menu row all
                // land in the same `roll_delete_glide` home.
                if rbake {
                    let g = &mut roll.pat.bend_segs[si];
                    g.t0 = t0.max(0) as u32;
                    g.v0 = v0;
                    g.t1 = t1.max(1) as u32;
                    g.v1 = v1;
                    g.curve = cv;
                    if g.t1 <= g.t0 {
                        g.t1 = g.t0 + 1;
                    }
                    self.status = format!(
                        "glide {:+.1}\u{2013}{:+.1} st \u{b7} curve {:+}",
                        g.v0, g.v1, g.curve as i32
                    );
                    roll.pat.bake_bends();
                    roll.changed = true;
                }
                    } else if let Some(cur) = sel_nb_c {
                        let w = crate::automation::shape_word(cur);
                        crate::kit::caption(ui, "curve type:", false)
                            .on_hover_text("shape of the segment arriving at the selected curve point");
                        for (name, val) in crate::automation::CURVE_TYPES.iter() {
                            let tip = match *name {
                                "straight" => "straight line into this point (amount 0.00)",
                                "settle" => "rush away from the previous point, arrive SOFT here (+0.75)",
                                _ => "ease away from the previous point, RUSH in here (-0.75)",
                            };
                            if ui
                                .selectable_label(w == *name, *name)
                                .on_hover_text(format!(
                                    "{tip} \u{b7} amount: wheel over the point, or HOLD it and wheel (\u{b1}0.1 per notch, up to \u{b1}2 = near-instant)"
                                ))
                                .clicked()
                            {
                                nb_picked = Some((*name, *val));
                            }
                        }
                        crate::kit::caption(ui, format!("amount {:+.2}", cur), false)
                            .on_hover_text("curvature of the segment arriving at this point");
                    } else {
                    crate::kit::caption(
                        ui,
                        format!(
                            "{} notes \u{b7} {}s \u{b7} {} bpm \u{b7} Z+drag a note = pitch curve",
                            roll.pat.notes.len(),
                            roll.pat.len_samples(sr) as f64 / sr.max(1) as f64,
                            roll.pat.bpm
                        ),
                        false,
                    );
                    }
                });
        // v463: apply the toolbar strip's pick (was the canvas-bottom band's
        // body; same write + bake + echo, verbatim).
        if let (Some((name, val)), Some((ni, pi))) = (nb_picked, roll.sel_nb_pt) {
            let ci = roll.pat.notes.get(ni).and_then(|n| n.bend);
            let mut done = false;
            if let Some(ci) = ci {
                if let Some(nb) = roll.pat.note_bends.get_mut(ci as usize) {
                    if let Some(p) = nb.pts.get_mut(pi) {
                        p.c = Some(val);
                        roll.changed = true;
                        roll.pat.bake_bends();
                        done = true;
                    }
                }
            }
            if done {
                let nm = roll
                    .pat
                    .notes
                    .get(ni)
                    .map(|n| note_name(n.note))
                    .unwrap_or_default();
                self.status = format!(
                    "pitch curve: segment into point #{} > {name} ({val:+.2}) \u{b7} {nm}",
                    pi + 1
                );
            }
        }
        // Pure time conversions (closures over roll.pat would fight
        // the borrow checker while editing notes).
        let t_of = |tk: u32| -> f64 { tk as f64 * sec_per_beat / PPQ as f64 };
        let tick_of = |t: f64| -> u32 { (t.max(0.0) * PPQ as f64 / sec_per_beat).round() as u32 };
        let snap = |t: f64| (t / step_sec).floor() * step_sec;
        let snap_up = |t: f64| (t / step_sec).ceil() * step_sec;
        // v386: the Shift-paint stroke lays ONE note per snap step; with snap
        // OFF (a one-sample step would be thousands of notes) the step falls
        // back to a sixteenth so the stroke stays musical.
        let paint_step_sec = if self.snap_on {
            step_sec
        } else {
            sec_per_beat / 4.0
        };

        // ---- canvas (fills the rest of the window; the manual
        // scrollbars painted on its edges own their pixels) ----
        let avail = ui.available_size();
        // STABLE id: the canvas response id is location-hashed, and a
        // widget-count change in the rows above this allocation swaps it
        // — an in-flight drag then loses its response and silently dies
        // (covered by `v52_roll_glide_endpoint_drag_and_rmb_delete`).
        // push_id pins the id against layout churn above it; the readout
        // row below additionally stays always-present for visual calm.
        let (rect, resp) = ui
            .push_id("roll_canvas_alloc", |ui| {
                ui.allocate_at_least(
                    egui::vec2(avail.x, (avail.y - 30.0).max(120.0)),
                    Sense::click_and_drag(),
                )
            })
            .inner;
        if rect.width() <= 2.0 || rect.height() <= 2.0 {
            roll.canvas_rect = Some(rect);
            roll.wheel_vel.note_area = None;
            return;
        }
        // Remembered for the wheel routers on the NEXT frame.
        roll.canvas_rect = Some(rect);
        // v264 (card t_0dc36e26): the selected curve point follows its
        // note — prune when the owning note loses its selection, its
        // index, or its curve (the strip pops away with it).
        if let Some((ni, _)) = roll.sel_nb_pt {
            let alive = roll.sel_notes.contains(&ni)
                && roll.pat.notes.get(ni).and_then(|n| n.bend).is_some();
            if !alive {
                roll.sel_nb_pt = None;
            }
        }
        // Owned painter clipped to the canvas (painting before or
        // after `ui`-mutating widgets never races).
        let painter = ui.painter_at(rect);

        use crate::kit::SCROLLBAR_W as SB;
        const KEYS_W: f32 = 58.0;
        let grid_x0 = rect.min.x + KEYS_W;
        let view_w = (rect.max.x - SB - grid_x0).max(40.0);
        let view_h = (rect.height() - SB).max(40.0);
        let px_per_sec = roll.px_per_beat as f64 / sec_per_beat;
        // v780: drawn grid step (pixel-density gate; snap math keeps step_sec).
        let grid_step_sec = roll_grid_step_sec(step_sec, sec_per_beat, px_per_sec);

        // Keyboard range visible: derived from the vertical scroll.
        let v_max = (128.0 * roll.row_h - view_h).max(0.0);
        roll.vscroll_px = roll.vscroll_px.clamp(0.0, v_max);
        let lo = ((roll.vscroll_px / roll.row_h).floor() as i32).clamp(0, 127) as u8;
        let hi = (lo as i32 + (view_h / roll.row_h) as i32 + 2).min(127) as u8;
        // Pixels from canvas bottom to the bottom of note 0.
        let s_px = roll.vscroll_px;
        painter.rect_filled(rect, 2.0, COL_ROLL_CANVAS);
        // v296: the ruler band behind the bar numbers (kit scrollbar-track
        // tone) — the grab area for the preview start marker.
        painter.rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(rect.min.x + KEYS_W, rect.min.y),
                egui::pos2(rect.max.x - SB, rect.min.y + ROLL_RULER_H),
            ),
            0.0,
            crate::kit::active_palette().sb_track,
        );
        let x_of = |t: f64| grid_x0 + ((t - roll.scroll_sec) * px_per_sec) as f32;
        // vscroll_px counts keyboard pixels scrolled up from the
        // bottom, so a row's TOP sits at B + s − (n+1)·r. (The old
        // sign subtracted s: scrolling then slid the note grid one
        // way while lo/hi and the keyboard strip moved the other —
        // the "inverted scroll" users reported, plus notes vanishing
        // because drawing was culled against lo..hi.)
        let y_of = |n: i32| rect.max.y - SB + s_px - n as f32 * roll.row_h - roll.row_h;
        let sec_at = |x: f32| roll.scroll_sec + (x - grid_x0) as f64 / px_per_sec;
        let row_at = |y: f32| -> i32 {
            // Exact inverse of y_of: row = ceil((B + s − y)/r) − 1.
            let b = rect.max.y - SB + s_px;
            (((b - y - roll.row_h) / roll.row_h).ceil() as i32).clamp(0, 127)
        };

        // vertical grid: snap steps faint, beats medium, bars strong
        let visible = view_w as f64 / px_per_sec;
        let mut tt = (roll.scroll_sec / grid_step_sec).floor() * grid_step_sec;
        while tt < roll.scroll_sec + visible + grid_step_sec {
            let x = x_of(tt);
            if x > grid_x0 {
                let beats = tt / sec_per_beat;
                let is_beat = (beats - beats.round()).abs() < 0.01;
                let (is_bar, bar_no) = roll_bar_at(beats, is_beat, roll_meter);
                let col = if is_bar {
                    COL_ROLL_BAR_LINE
                } else if is_beat {
                    COL_ROLL_BEAT_LINE
                } else {
                    COL_ROLL_STEP_LINE
                };
                painter.line_segment(
                    [egui::pos2(x, rect.min.y), egui::pos2(x, rect.max.y - SB)],
                    egui::Stroke::new(if is_bar { 1.4f32 } else { 1.0f32 }, col),
                );
                if is_bar {
                    // v565: the ONE ruler-number style (kit::RULER_NUM[_PX]),
                    // anchored like the main ruler's (+3 px from the band top).
                    painter.text(
                        egui::pos2(x + 3.0, rect.min.y + 3.0),
                        egui::Align2::LEFT_TOP,
                        format!("{bar_no}"),
                        egui::FontId::proportional(crate::kit::RULER_NUM_PX),
                        crate::kit::RULER_NUM,
                    );
                }
            }
            tt += grid_step_sec;
        }
        // keyboard strip + row lines (only rows intersecting view)
        // edo-2 (card t_cdca60c1): key labels come from the single label
        // home. 12-EDO paints exactly as before (C rows only, today's
        // brightness); any other N names EVERY row — anchors in the
        // standard name/brightness, intermediates relative (`C4+50c`) and
        // dimmed with the existing kit token — but intermediates only on
        // rows tall enough to read (tiny zooms keep anchor-only labels).
        let (edo_n, edo_root) = crate::tune::get();
        for n in lo as i32..=hi as i32 {
            let black = matches!((n.rem_euclid(12)) as u8, 1 | 3 | 6 | 8 | 10);
            let y = y_of(n);
            if y > rect.max.y - SB || y + roll.row_h < rect.min.y {
                continue;
            }
            painter.rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(rect.min.x, y),
                    egui::pos2(rect.min.x + KEYS_W - 1.0, y + roll.row_h),
                ),
                0.0,
                if black {
                    COL_ROLL_KEY_BLACK
                } else {
                    // v177: natural-key strip = the ONE edge token (ts-028
                    // filed row drained: gray(58) was a re-fork of kit::EDGE).
                    crate::kit::active_palette().edge
                },
            );
            // v37: key separators. Adjacent naturals (B|C) drew as
            // one continuous light band, so rows "doubled" and
            // people played the wrong octave. A dark hairline under
            // EVERY key (strip AND grid row line brightened) makes
            // each row readable regardless of black/white pattern.
            painter.line_segment(
                [
                    egui::pos2(rect.min.x, y + roll.row_h),
                    egui::pos2(rect.min.x + KEYS_W - 1.0, y + roll.row_h),
                ],
                egui::Stroke::new(1.0f32, COL_ROLL_KEY_HAIR),
            );
            painter.line_segment(
                [
                    egui::pos2(grid_x0, y + roll.row_h),
                    egui::pos2(rect.max.x - SB, y + roll.row_h),
                ],
                egui::Stroke::new(
                    if n.rem_euclid(12) == 11 {
                        1.0f32
                    } else {
                        0.7f32
                    },
                    if n.rem_euclid(12) == 11 {
                        COL_ROLL_ROW_OCT
                    } else {
                        COL_ROLL_ROW_LINE
                    },
                ),
            );
            if edo_n == 12 {
                if n.rem_euclid(12) == 0 {
                    painter.text(
                        egui::pos2(rect.min.x + 4.0, y + roll.row_h * 0.5),
                        egui::Align2::LEFT_CENTER,
                        crate::tune::std_name(n),
                        egui::FontId::proportional(8.0),
                        COL_ROLL_KEY_LBL,
                    );
                }
            } else {
                let lab = crate::tune::label(edo_n, edo_root, n.clamp(0, 127) as u8);
                if lab.anchor || roll.row_h >= EDO_INTERMEDIATE_MIN_ROW_H {
                    // v172: paint through the single EDO-label seam (a
                    // bound font pack composes glyph parts there; the
                    // anchor/intermediate tint stays the v166 law).
                    let col = if lab.anchor {
                        COL_ROLL_KEY_LBL
                    } else {
                        crate::kit::active_palette().muted
                    };
                    paint_edo_label(
                        &painter,
                        egui::pos2(rect.min.x + 4.0, y + roll.row_h * 0.5),
                        egui::Align2::LEFT_CENTER,
                        &lab,
                        8.0,
                        col,
                        self.edo_packs_active,
                    );
                }
            }
        }
        // pattern end + playhead markers
        let end_x = x_of(roll.pat.len_samples(sr) as f64 / sr as f64);
        if end_x > grid_x0 && end_x < rect.max.x {
            painter.line_segment(
                [
                    egui::pos2(end_x, rect.min.y),
                    egui::pos2(end_x, rect.max.y - SB),
                ],
                egui::Stroke::new(1.6f32, COL_ROLL_END),
            );
        }
        // v296: while the marker is being scrubbed the bar IS the marker
        // (a mid-play drag must not add the old voice's cursor on top).
        let playhead = if matches!(roll.gesture, RollGesture::Seek) {
            roll.pat
                .ticks_to_samples(roll.start_tick.min(roll.pat.len_ticks), sr)
        } else {
            playhead
        };
        let phx = x_of(playhead as f64 / sr as f64);
        if phx >= grid_x0 && phx < rect.max.x - SB {
            painter.line_segment(
                [
                    egui::pos2(phx, rect.min.y),
                    egui::pos2(phx, rect.max.y - SB),
                ],
                egui::Stroke::new(1.4f32, COL_ROLL_BAR),
            );
        }
        // notes (+ yellow end caps on the selected ones — the
        // resize handles, same language as the loop-area handles)
        const EDGE_PX: f32 = GRAB_EDGE_NOTE;
        // v105 (pb-3, spec docs/SAMPLER-PITCH.md § 4 VISUAL): per-note
        // pitch-curve trail geometry. The trail rides the note's ROW.
        // v168 (pbc-2-gui): the 600¢-step compressing auto-scale is
        // RETIRED (constant px-per-cent, extends to the model cap).
        // v267 (card t_f6379199): ONE mapping law — the PAINT IS THE
        // AUDIO. The keyboard grid IS the curve axis:
        //     px_per_cent = row_h / 100
        //     inverse:    cents = (row_center_y − y) · 100 / row_h
        // One keyboard row of vertical displacement is exactly one row
        // of pitch (100 ¢) on the stored/audio scale (cents_at →
        // kind-7 curve events → 2^(¢/1200)), so a dot painted over row
        // R SOUNDS at row R. The retired trail-band law (±1200 ¢ =
        // max(2·row_h,24) px) drew the audio 5.5x deeper than the
        // screen claimed: maxing a curve down from C5 looked capped at
        // ~4 rows (≈ a minor third to the eye — the "±2400 model cap
        // painted at 48 px") while sounding 2 octaves down. Range is
        // bounded ONLY by the musical domain (±NB_MAX_CENTS = ±2400 ¢
        // = ±24 rows at EVERY zoom); "zoom rows" (Alt+wheel) stays the
        // curve-zoom knob, now literally: 1 row = 1 semitone.
        let px_per_cent = roll.row_h / 100.0;
        let row_h_px = roll.row_h; // v228: captured for the bent-band hit test
        let note_x_span = |start: f64, dur: f64| {
            let x0 = x_of(start);
            (x0, x_of(start + dur).max(x0 + 2.0))
        };
        let bend_cents_at = |bend: &crate::midipat::NoteBend, x: f32, start: f64, dur: f64| {
            bend.cents_at(((sec_at(x) - start) / dur.max(1e-6)).clamp(0.0, 1.0) as f32)
        };
        let nb_of = |n: &crate::midipat::Note| -> Option<&crate::midipat::NoteBend> {
            n.bend
                .and_then(|i| roll.pat.note_bends.get(i as usize))
                .filter(|nb| nb.active())
        };
        let row_c = |n: i32| y_of(n) + roll.row_h * 0.5;
        let y_of_c = |n: i32, c: f32| row_c(n) - c * px_per_cent;
        let body_half = roll.row_h * 0.5 - 1.0;
        let bend_column_step = 2.0;
        let bend_column_overlap = 0.5;
        let bend_column = |n, bend: &crate::midipat::NoteBend, x: f32, end: f32, start, dur| {
            let cents = bend_cents_at(bend, (x + bend_column_step * 0.5).min(end), start, dur);
            let y = y_of_c(n, cents);
            egui::Rect::from_min_max(
                egui::pos2(x, y - body_half),
                egui::pos2((x + bend_column_step + bend_column_overlap).min(end), y + body_half),
            )
        };
        let c_at_y = |n: i32, y: f32| {
            ((row_c(n) - y) / px_per_cent)
                .clamp(-crate::midipat::NB_MAX_CENTS, crate::midipat::NB_MAX_CENTS)
        };
        // Time within a note for a pitch stroke at `x`. Near an end of the note
        // it is that end, so no sliver of the old curve is left beside it.
        let nb_t = |n: &crate::midipat::Note, x: f32| {
            let (s0, dur) = (t_of(n.start), t_of(n.len.max(1)).max(1e-6));
            let (x0, x1) = note_x_span(s0, dur);
            let x = x.clamp(grid_x0, rect.max.x - SB);
            let near = pitch_stroke::NB_GRAB_PX.min((x1 - x0) * 0.25);
            if x <= x0 + near {
                0.0
            } else if x >= x1 - near {
                1.0
            } else {
                ((sec_at(x) - s0) / dur).clamp(0.0, 1.0) as f32
            }
        };
        let hover = ui.input(|i| i.pointer.hover_pos());
        // v247 (sweep finding #7): ONE membership set per paint pass serves both
        // note loops (bodies here + velocity bars below) — the linear per-note
        // `Vec::contains` made note painting O(notes x selection). Every sel_notes
        // WRITE in roll_inner happens after both loops (gesture handlers), so the
        // set equals the Vec throughout the paint (the Vec stays the source of truth).
        let sel_note_set: HashSet<usize> = roll.sel_notes.iter().copied().collect();
        // Above the horizontal visibility count cap, paint selection bodies
        // without the two extra end-cap rectangles per note. See
        // `v319_roll_selection_caps_capped_on_dense_select_all_kept_for_few`.
        let sel_decor_cap: usize = 1500; // max SELECTED+VISIBLE notes still given end caps
        let sel_decor_on = roll
            .sel_notes
            .iter()
            .filter(|&&i| {
                roll.pat.notes.get(i).is_some_and(|nt| {
                    let a = x_of(t_of(nt.start));
                    let b = x_of(t_of(nt.start + nt.len.max(1)));
                    b >= grid_x0 && a <= rect.max.x
                })
            })
            .take(sel_decor_cap + 1)
            .count()
            <= sel_decor_cap;
        // v264 (card t_0dc36e26): curve-dot centers painted THIS pass —
        // registered into roll.nb_pts after the loop (roll is borrowed by
        // it) for the wheel-over-dot/hold amount law.
        let mut nb_painted: Vec<(usize, usize, egui::Pos2)> = Vec::new();
        for (idx, note) in roll.pat.notes.iter().enumerate() {
            let n = note.note as i32;
            if n < lo as i32 - 1 || n > hi as i32 + 1 {
                continue;
            }
            let s0 = t_of(note.start);
            let dur = t_of(note.len.max(1));
            let (x0, x1) = note_x_span(s0, dur);
            if x1 < grid_x0 || x0 > rect.max.x {
                continue;
            }
            let y = y_of(n);
            let is_sel = sel_note_set.contains(&idx);
            let dragging = matches!(roll.gesture, RollGesture::Move { idx: d, .. } if d == idx);
            let col = if dragging {
                crate::kit::active_palette().accent
            } else if is_sel {
                COL_NOTE_SEL
            } else {
                COL_NOTE
            };
            // v228 (card t_ae5b5ea8, Septabee parity): a note that OWNS a
            // pitch curve paints its BODY bent — a closed band sampled along
            // `cents_at`, so the bar silhouette *is* the curve (the old flat
            // rect + overlay trail read as two objects). Flat notes paint
            // exactly as before; the teal centerline stroke below stays on
            // curved notes (trail identity, v105/v168 contracts).
            let nb = nb_of(note);
            let bend_c = |tx: f32| -> f32 {
                nb.map_or(0.0, |b| bend_cents_at(b, tx, s0, dur))
            };
            let bx0 = x0.max(grid_x0);
            if let Some(bend) = nb.filter(|_| x1 - bx0 > 1.0) {
                // Overlapping columns follow the bent note's silhouette.
                // Sweep deletion intersects these same painted rectangles.
                let mut tx = bx0;
                while tx < x1 {
                    painter.rect_filled(bend_column(n, bend, tx, x1, s0, dur), 0.0, col);
                    tx += bend_column_step;
                }
            } else {
                painter.rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(bx0, y + 1.0),
                        egui::pos2(x1, y + roll.row_h - 1.0),
                    ),
                    2.0,
                    col,
                );
            }
            if is_sel && sel_decor_on {
                // End caps RIDE the curve ends (resize handles stay on the bar).
                for (ex, cc) in [(x0, bend_c(x0)), (x1, bend_c(x1))] {
                    let ycc = y_of_c(n, cc) - roll.row_h * 0.5;
                    painter.rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2((ex - 2.0).max(grid_x0), ycc + 1.0),
                            egui::pos2((ex + 2.0).min(rect.max.x), ycc + roll.row_h - 1.0),
                        ),
                        1.0,
                        COL_ROLL_SEL,
                    );
                }
            }
            // v105 (pb-3): the note's pitch curve — trail painted ON the
            // note body (the glide lane retired here); a SELECTED note also
            // reveals its control dots (endpoints bigger = the classic
            // endpoint-drag targets).
            if let Some(nb) = nb_of(note) {
                let dur = dur.max(1e-6);
                let tcol = if is_sel {
                    COL_ROLL_SEL
                } else {
                    COL_NOTE_CURVE
                };
                let mut prev: Option<egui::Pos2> = None;
                // Sample every 3 px, plus every control point and the note
                // end: a steep segment changes between two grid samples.
                let start = x0.max(grid_x0);
                let mut knots = nb
                    .pts
                    .iter()
                    .map(|p| x_of(s0 + p.t as f64 * dur))
                    .filter(|&k| k > start && k < x1)
                    .peekable();
                let (mut tx, mut grid) = (start, start);
                while tx <= x1 {
                    let t = ((sec_at(tx) - s0) / dur).clamp(0.0, 1.0);
                    let q = egui::pos2(tx, y_of_c(n, nb.cents_at(t as f32)));
                    if let Some(p) = prev {
                        painter.line_segment([p, q], egui::Stroke::new(1.6f32, tcol));
                    }
                    prev = Some(q);
                    if tx >= x1 {
                        break;
                    }
                    if let Some(k) = knots.next_if(|&k| k < grid + 3.0) {
                        tx = k;
                    } else {
                        grid += 3.0;
                        tx = grid.min(x1);
                    }
                }
                if is_sel {
                    for (k, p) in nb.pts.iter().enumerate() {
                        let endp = k == 0 || k + 1 == nb.pts.len();
                        let q = egui::pos2(x_of(s0 + p.t as f64 * dur), y_of_c(n, p.cents));
                        painter.circle_filled(q, if endp { 4.0 } else { 3.0 }, tcol);
                        if roll.sel_nb_pt == Some((idx, k)) {
                            // v264: the selected point wears a ring
                            // (selection feedback law #1).
                            painter.circle_stroke(
                                q,
                                6.5,
                                egui::Stroke::new(1.5f32, crate::kit::active_palette().accent),
                            );
                        }
                        nb_painted.push((idx, k, q));
                    }
                } else {
                    // Dim dots expose editable points on unselected notes; pressing one
                    // selects its note and starts the point gesture.
                    for (k, p) in nb.pts.iter().enumerate() {
                        let endp = k == 0 || k + 1 == nb.pts.len();
                        let q = egui::pos2(x_of(s0 + p.t as f64 * dur), y_of_c(n, p.cents));
                        painter.circle_filled(
                            q,
                            if endp { 3.0 } else { 2.0 },
                            tcol.linear_multiply(0.55),
                        );
                        nb_painted.push((idx, k, q));
                    }
                }
            }
            // v105: the freehand stroke in flight previews live in accent.
            if matches!(roll.gesture, RollGesture::NbDraw { idx: d } if d == idx)
                && roll.nb_live.len() >= 2
            {
                let mut prev: Option<egui::Pos2> = None;
                for (pt_t, pt_c) in roll.nb_live.iter() {
                    let q = egui::pos2(
                        x_of(s0 + *pt_t as f64 * dur),
                        y_of_c(n, *pt_c),
                    );
                    if let Some(p) = prev {
                        painter.line_segment(
                            [p, q],
                            egui::Stroke::new(1.8f32, crate::kit::active_palette().accent),
                        );
                    }
                    prev = Some(q);
                }
                if let Some(q) = prev {
                    painter.circle_filled(q, 3.5, crate::kit::active_palette().accent);
                }
            }
        }
        roll.nb_pts = nb_painted;
        // marquee rectangle while rubber-banding
        if let RollGesture::Marquee { from, .. } = roll.gesture {
            if let Some(hp) = hover {
                painter.rect_stroke(
                    egui::Rect::from_two_pos(from, hp),
                    0.0,
                    egui::Stroke::new(1.2f32, crate::kit::active_palette().accent),
                    egui::StrokeKind::Inside,
                );
            }
        }
        // v296: the start-marker flag — a vector triangle on the ruler band
        // at the bar (no glyphs), painted over the notes.
        {
            let fx = phx.clamp(grid_x0, rect.max.x - SB);
            painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(fx - 5.0, rect.min.y),
                    egui::pos2(fx + 5.0, rect.min.y),
                    egui::pos2(fx, rect.min.y + 8.0),
                ],
                COL_ROLL_BAR,
                egui::Stroke::NONE,
            ));
        }
        // ================= gestures =================
        let grid_top = rect.min.y;
        let grid_bot = rect.max.y - SB;
        let in_grid = |pt: egui::Pos2| {
            pt.x >= grid_x0 && pt.x <= rect.max.x - SB && pt.y >= grid_top && pt.y <= grid_bot
        };
        // v296: the ruler band (top ROLL_RULER_H px of the grid) owns the
        // press — it never draws or selects notes.
        let in_ruler = |pt: egui::Pos2| in_grid(pt) && pt.y <= grid_top + ROLL_RULER_H;
        // The expression lanes share the note grid’s time axis. Clamp the
        // stored velocity lane height for all consumers in this frame; a
        // non-finite value uses the default.
        let vel_lane_h = if self.vel_lane_h.is_finite() {
            self.vel_lane_h.clamp(VEL_LANE_MIN_H, VEL_LANE_MAX_H)
        } else {
            VEL_LANE_H
        };
        const BEND_LANE_H: f32 = 46.0;
        // v105 (pb-3): the GLIDE LANE RETIRED onto the notes (spec § 4
        // "Retire"). The strip exists only while the pattern has legacy
        // ORPHAN segments (glides drawn into gaps — never lose sound on
        // load, spec § 6) or a recorded wheel; new bends go on the note.
        let lane_open = !roll.pat.strip_segs().is_empty();
        // The strip shows the recorded wheel, not glides.
        let wheel_strip = lane_open && roll.pat.bend_segs.is_empty();
        let bend_h = if lane_open { BEND_LANE_H } else { 0.0 };
        // Lane bottoms ride the PREVIOUS frame's canvas bottom: the
        // toolbar readout row shifts `rect` by one row, and the wheel
        // router in `roll_pass` hit-tests against the same remembered
        // `canvas_rect` — one coordinate system for every lane gesture.
        let lane_bot = roll
            .canvas_rect
            .map_or(grid_bot, |cr| cr.max.y - SB);
        let bend_lane = egui::Rect::from_min_max(
            egui::pos2(grid_x0, lane_bot - bend_h),
            egui::pos2(rect.max.x - SB, lane_bot),
        );
        let vel_lane = egui::Rect::from_min_max(
            egui::pos2(grid_x0, lane_bot - bend_h - vel_lane_h),
            egui::pos2(rect.max.x - SB, lane_bot - bend_h),
        );
        let bend_c = (bend_lane.min.y + bend_lane.max.y) * 0.5;
        let bend_amp = BEND_LANE_H * 0.42;
        let y_of_st = |v: f32| bend_c - v / 12.0 * bend_amp;
        let st_at = |y: f32| (((bend_c - y) / bend_amp) * 12.0).clamp(-12.0, 12.0);
        let in_bend = |pt: egui::Pos2| lane_open && bend_lane.contains(pt);
        let in_vel = |pt: egui::Pos2| vel_lane.contains(pt);
        // v271 (t_e1e33b3c): the resize handle — the app's separator-band
        // family (the arrangement `track_block` idiom, the SAME component
        // family as every other main-GUI resizable element): a
        // TRACK_SEP_HIT grab band on the GRID side of the lane seam,
        // painted with the COL_SEP_BAR/COL_SEP_BAR_HOT seam bar and a
        // ResizeVertical cursor on hover. STRICTLY above the seam: the
        // shallowest v127 press is the painted top of a 127 bar at
        // min.y + VEL_PAD, so a seam-straddling hit band would steal that
        // press and break the ONE-geometry law; the grid side keeps its
        // exact pixels (the painted 3px bar still straddles for the look;
        // v280 restored the family bar to 3 px after v275's wrong-target
        // thickening — paint-only).
        let vel_handle = egui::Rect::from_min_max(
            egui::pos2(grid_x0, vel_lane.min.y - TRACK_SEP_HIT),
            egui::pos2(rect.max.x - SB, vel_lane.min.y),
        );
        let in_vel_handle = |pt: egui::Pos2| vel_handle.contains(pt);
        // v127 (t_b18cbbf5): ONE geometry law for the velocity lane. Bars
        // paint over [vel_bar_top(v), max.y - VEL_PAD]; `vel_at_y` is its
        // EXACT algebraic inverse, so a press/release on a painted bar-top
        // always re-reads that bar's own velocity. The pre-fix inverse
        // anchored at the lane floor over the full 30 px (origin AND span
        // wrong) — a press on a vel-127 bar's painted top read 119 (~8 %).
        const VEL_PAD: f32 = 2.0;
        let vel_travel = vel_lane_h - 2.0 * VEL_PAD;
        // v273 (t_001da578): the view law is ALWAYS 0..127 — the user's
        // 2026-12-05 instruction overruled the v266 scaled window (a
        // pickable range mapped onto the lane). The lane maps the FULL
        // velocity range onto its full height, and the only
        // velocity-view configuration is the lane HEIGHT (v271 seam
        // resize). The v127 ONE-geometry law is the whole law again:
        // paint and drag are EXACT algebraic inverses (the same clamps
        // the v266 default window reduced to — byte-identical behavior).
        let vel_bar_top = |v: f32| {
            vel_lane.max.y - VEL_PAD - (v / 127.0).clamp(0.0, 1.0) * vel_travel
        };
        let vel_at_y = |y: f32| {
            (((vel_lane.max.y - VEL_PAD - y) / vel_travel)
                .clamp(0.0, 1.0)
                * 127.0)
                .round()
                .max(1.0) as u8
        };
        // v382: the UNROUNDED twin of `vel_at_y` (same geometry, same 1.0
        // floor) — the curve stroke keeps sub-integer height so the
        // interpolated samples round once, at commit.
        let vel_f = |y: f32| {
            (((vel_lane.max.y - VEL_PAD - y) / vel_travel).clamp(0.0, 1.0) * 127.0).max(1.0)
        };
        // v382: curve entry — the Config mode OR a bare Z held (Ctrl+Z is
        // undo, v377; bare Z over a GRID note is the pitch curve, which
        // never reaches this branch because the lane is below the grid).
        let vel_curve_now = self.vel_edit_mode == 1
            || ui.input(|i| i.key_down(egui::Key::Z) && !i.modifiers.command);

        // v=0 floor the bars stand on (== the fill rect's bottom:
        // the law's anchor, now visible).
        let base_y = vel_lane.max.y - VEL_PAD;
        {
        // v232 (t_7f07b51a): velocity-lane readability pass. The old
            // flat gray(18) field sat one shade off the canvas tone and
            // every bar was one flat opaque blue — height ALONE carried
            // the value and the lane read as noise. Now: a DARKER COOL
            // FIELD separated from the note grid, step/beat ticks, ppp /
            // mf / fff reference lines with edge labels, a baseline rail
            // the bars stand on — and per bar THREE channels: height (the
            // UNCHANGED v127 law), velocity-graded ALPHA (a whisper is
            // nearly the lane, fortissimo is solid), and a bright
            // top-edge line sitting EXACTLY on vel_bar_top(v) — the
            // geometry law made visible. Geometry byte-identical: the
            // fill rect, vel_bar_top/vel_at_y and every hit rect keep
            // the same math (the v127 pins stay green untouched, and the
            // v=127 fill stays the EXACT opaque token its probe reads).
            painter.rect_filled(vel_lane, 0.0, COL_VEL_LANE);
            // Seam between the note grid and the lane.
            painter.line_segment(
                [
                    egui::pos2(vel_lane.min.x, vel_lane.min.y),
                    egui::pos2(vel_lane.max.x, vel_lane.min.y),
                ],
                egui::Stroke::new(1.0, COL_VEL_SEAM),
            );
            // v271 (t_e1e33b3c): the resize seam — the separator bar of
            // the app's track-separator family (`track_block`: TRACK_SEP
            // thickness, COL_SEP_BAR rest / COL_SEP_BAR_HOT while the
            // grab band is hovered or the resize is in flight). It paints
            // over the v232 seam line for the look; the HIT band is the
            // grid-side rect above (`vel_handle`) so the v127 law's exact
            // press pixels stay the lane's.
            {
                let vel_resize_hot = matches!(roll.gesture, RollGesture::VelLaneResize { .. });
                let hot = vel_resize_hot || hover.is_some_and(in_vel_handle);
                painter.rect_filled(
                    egui::Rect::from_min_size(
                        egui::pos2(vel_lane.min.x, vel_lane.min.y - TRACK_SEP / 2.0),
                        egui::vec2(vel_lane.width(), TRACK_SEP),
                    ),
                    0.0,
                    if hot {
                        COL_SEP_BAR_HOT
                    } else {
                        COL_SEP_BAR
                    },
                );
            }
            // Rhythm structure inside the lane: the grid's line hierarchy
            // dimmed one step (bars read 16ths without competing).
            {
                let mut tt = (roll.scroll_sec / grid_step_sec).floor() * grid_step_sec;
                while tt < roll.scroll_sec + visible + grid_step_sec {
                    let x = x_of(tt);
                    if x > grid_x0 && x < vel_lane.max.x {
                        let beats = tt / sec_per_beat;
                        let is_beat = (beats - beats.round()).abs() < 0.01;
                        let is_bar = roll_bar_at(beats, is_beat, roll_meter).0;
                        painter.line_segment(
                            [
                                egui::pos2(x, vel_lane.min.y + 1.0),
                                egui::pos2(x, vel_lane.max.y - 1.0),
                            ],
                            egui::Stroke::new(
                                1.0,
                                if is_bar {
                                    COL_VEL_TICK_BAR
                                } else if is_beat {
                                    COL_VEL_TICK_BEAT
                                } else {
                                    COL_VEL_TICK_STEP
                                },
                            ),
                        );
                    }
                    tt += grid_step_sec;
                }
            }
            // Dynamic reference lines (GM velocity landmarks) + labels:
            // the lane now shows WHERE 20 or 110 is, not just how far.
            // v273 (t_001da578): the view law is ALWAYS 0..127, so all
            // three landmarks are always in-window — the v232 furniture
            // paints unconditionally (the v266 in-window gating died
            // with the scaled window).
            // v463 (card t_bc486faa): the reference LINES always paint; a LABEL
            // yields when it would sit closer than VEL_REF_LABEL_MIN_GAP to the
            // previous painted one (a short lane stacked ppp/mf/fff on top of
            // each other: 12 px lane = all three within 6 px). The default 30 px
            // lane keeps all three (gaps 7.4 / 21.7 px).
            let mut last_tag_y = f32::NEG_INFINITY;
            for (rv, tag) in [(21.0f32, "ppp"), (85.0, "mf"), (121.0, "fff")] {
                let y = vel_bar_top(rv);
                let tag_ok = (y - last_tag_y).abs() >= VEL_REF_LABEL_MIN_GAP;
                if tag_ok {
                    last_tag_y = y;
                }
                painter.line_segment(
                    [
                        egui::pos2(vel_lane.min.x, y),
                        egui::pos2(vel_lane.max.x, y),
                    ],
                    egui::Stroke::new(1.0, COL_VEL_REF_LINE),
                );
                if tag_ok {
                    painter.text(
                        egui::pos2(vel_lane.max.x - 3.0, y + 1.0),
                        egui::Align2::RIGHT_TOP,
                        tag,
                        egui::FontId::proportional(8.0),
                        COL_VEL_REF_TXT,
                    );
                }
            }
            // Use one caption across all lane heights; the view always spans 0–127.
            painter.text(
                egui::pos2(vel_lane.min.x + 3.0, vel_lane.min.y + 3.0),
                egui::Align2::LEFT_TOP,
                "velocity \u{b7} drag a bar",
                egui::FontId::proportional(8.0),
                // v565: the lane caption IS the kit muted caption tone
                // (gray110, 4.4:1 on COL_VEL_LANE) - was a re-fork.
                crate::kit::active_palette().muted,
            );
            for (idx, note) in roll.pat.notes.iter().enumerate() {
                let x0 = x_of(t_of(note.start));
                let x1 = x_of(t_of(note.start + note.len.max(1)));
                if x1 < grid_x0 || x0 > rect.max.x {
                    continue;
                }
                let top = vel_bar_top(note.vel as f32);
                let sel = sel_note_set.contains(&idx);
                let base = if sel { COL_ROLL_SEL } else { COL_VEL_BAR };
                let x0c = x0.max(grid_x0);
                let x1c = x1.max(x0 + 1.0);
                // Graded fill; v=127 lands EXACTLY on the opaque token.
                let a = (70.0 + (note.vel as f32 / 127.0) * 185.0).round() as u8;
                painter.rect_filled(
                    egui::Rect::from_min_max(egui::pos2(x0c, top), egui::pos2(x1c, base_y)),
                    1.0,
                    Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), a),
                );
                // Bright top-edge = the law's exact pixel, hotter when
                // the bar (and its note) is selected.
                let ey = (top + 0.5).max(vel_lane.min.y + 0.75);
                painter.line_segment(
                    [egui::pos2(x0c, ey), egui::pos2(x1c, ey)],
                    egui::Stroke::new(
                        1.5,
                        if sel {
                            COL_VEL_EDGE_SEL
                        } else {
                            COL_VEL_EDGE
                        },
                    ),
                );
            }
            // v382 (card t_5acd5b6c): the in-flight curve stroke — the
            // selected-edge token (law 7: no new colour), drawn over the
            // bars and under the baseline rail. Mapped through the lane's
            // ONE geometry (`vel_bar_top`), so it sits exactly where the
            // bar tops will land.
            if matches!(roll.gesture, RollGesture::VelCurve) && roll.vel_live.len() >= 2 {
                let pts: Vec<egui::Pos2> = roll
                    .vel_live
                    .iter()
                    .map(|(sec, v)| egui::pos2(x_of(*sec), vel_bar_top(*v)))
                    .collect();
                painter.add(egui::Shape::line(pts, egui::Stroke::new(2.0, COL_VEL_EDGE_SEL)));
            }
            // Baseline rail — bars stand on a visible floor; drawn LAST
            // so it reads as the lane, never as part of a bar.
            painter.line_segment(
                [
                    egui::pos2(vel_lane.min.x, base_y),
                    egui::pos2(vel_lane.max.x, base_y),
                ],
                egui::Stroke::new(1.0, COL_VEL_BASELINE),
            );
            if lane_open {
                painter.rect_filled(bend_lane, 0.0, COL_ROLL_BEND_LANE);
            }
            if lane_open {
                painter.line_segment(
                    [
                        egui::pos2(bend_lane.min.x, bend_c),
                        egui::pos2(bend_lane.max.x, bend_c),
                    ],
                    egui::Stroke::new(1.0, COL_ROLL_BEND_MID),
                );
                // v105: honest copy for the LEGACY strip — new glides are
                // drawn on the note now; this lane only holds orphan segs.
                painter.text(
                    // v582: the SAME +3 caption inset as the velocity lane's.
                    egui::pos2(bend_lane.min.x + 3.0, bend_lane.min.y + 3.0),
                    egui::Align2::LEFT_TOP,
                    if wheel_strip {
                        "recorded pitch wheel \u{b7} drag a dot to turn it into glides \u{b7} Shift+RMB deletes it"
                    } else {
                        "legacy glide lane \u{b7} drag its dots to fix \u{b7} Shift+RMB deletes"
                    },
                    egui::FontId::proportional(8.0),
                    COL_VALUE_DIM,
                );
            }
            let live_segs: Vec<(crate::midipat::BendSeg, bool)> = roll
                .pat
                .strip_segs()
                .iter()
                .enumerate()
                .map(|(i, g)| (*g, roll.selected_glide() == Some(i)))
                .collect();
            let mut tmp: Vec<crate::midipat::Bend> = Vec::new();
            for (g, sel) in live_segs.iter() {
                tmp.clear();
                crate::midipat::bake_seg(g, 8, &mut tmp);
                let col = if *sel {
                    COL_ROLL_SEL
                } else {
                    COL_NOTE_CURVE
                };
                for w in tmp.windows(2) {
                    let a = egui::pos2(
                        x_of(t_of(w[0].at)),
                        y_of_st(crate::midipat::bend_to_st(w[0].val)),
                    );
                    let bq = egui::pos2(
                        x_of(t_of(w[1].at)),
                        y_of_st(crate::midipat::bend_to_st(w[1].val)),
                    );
                    painter.line_segment([a, bq], egui::Stroke::new(2.0, col));
                }
                let e0 = egui::pos2(x_of(t_of(g.t0)), y_of_st(g.v0));
                let e1 = egui::pos2(x_of(t_of(g.t1)), y_of_st(g.v1));
                let cc = (g.curve / 100.0).clamp(-1.0, 1.0);
                let vc = g.v0 + (g.v1 - g.v0) * (0.5 + cc * 0.25);
                let mc = egui::pos2(x_of(t_of(g.t0 + (g.t1 - g.t0) / 2)), y_of_st(vc));
                for q in [e0, e1] {
                    painter.circle_filled(q, 4.0, col);
                }
                painter.circle_filled(mc, 3.0, COL_GLIDE_MID);
            }
        }
        // Topmost note under a point (last drawn wins). Notes are
        // passed in as an arg so the helper borrows nothing mutable.
        let note_hit = |notes: &[crate::midipat::Note],
                        bends: &[crate::midipat::NoteBend],
                        pt: egui::Pos2|
         -> Option<(usize, f64, f64)> {
            let sec = sec_at(pt.x);
            let row = row_at(pt.y);
            if !(0..=127).contains(&row) {
                return None;
            }
            notes.iter().enumerate().rev().find_map(|(i, n)| {
                let n0 = t_of(n.start);
                let n1 = n0 + t_of(n.len.max(1));
                if !(sec >= n0 - 1e-6 && sec <= n1 + 1e-6) {
                    return None;
                }
                if n.note as i32 == row {
                    return Some((i, n0, n1));
                }
                // v228 (Septabee render): the body of a curved note PAINTS
                // wherever the curve carries it — the hit band follows the
                // deformed bar, but only where the bar is actually displaced
                // off its home row (a shallow curve must never steal the
                // neighbour rows' clicks; home-row hit stays exact above).
                let nb = n
                    .bend
                    .and_then(|c| bends.get(c as usize))
                    .filter(|b| b.active())?;
                let disp = {
                    let d = (n1 - n0).max(1e-6);
                    nb.cents_at(((sec - n0) / d).clamp(0.0, 1.0) as f32) * px_per_cent
                };
                if disp.abs() <= row_h_px * 0.5 + 2.0 {
                    return None;
                }
                let yc = row_c(n.note as i32) - disp;
                ((pt.y - yc).abs() <= row_h_px * 0.5 + 2.0).then_some((i, n0, n1))
            })
        };
        // v52 R6: glide/velocity lane hit tests — same no-borrow idiom
        // as note_hit (the collection is an explicit argument).
        let d2seg = |q: egui::Pos2, a: egui::Pos2, b: egui::Pos2| -> f32 {
            let (abx, aby) = (b.x - a.x, b.y - a.y);
            let l2 = (abx * abx + aby * aby).max(1e-6);
            let t = (((q.x - a.x) * abx + (q.y - a.y) * aby) / l2).clamp(0.0, 1.0);
            egui::vec2(a.x + abx * t - q.x, a.y + aby * t - q.y).length()
        };
        let bend_hit_at = |segs: &[crate::midipat::BendSeg],
                           pt: egui::Pos2|
         -> Option<(usize, u8)> {
            let mut body = None;
            for (i, g) in segs.iter().enumerate().rev() {
                let e0 = egui::pos2(x_of(t_of(g.t0)), y_of_st(g.v0));
                let e1 = egui::pos2(x_of(t_of(g.t1)), y_of_st(g.v1));
                if (pt - e0).length() <= 7.0 {
                    return Some((i, 0));
                }
                if (pt - e1).length() <= 7.0 {
                    return Some((i, 1));
                }
                let cc = (g.curve / 100.0).clamp(-1.0, 1.0);
                let vc = g.v0 + (g.v1 - g.v0) * (0.5 + cc * 0.25);
                let mc = egui::pos2(x_of(t_of(g.t0 + (g.t1 - g.t0) / 2)), y_of_st(vc));
                if (pt - mc).length() <= 7.0 {
                    return Some((i, 2));
                }
                if body.is_none() {
                    let mut tmp = Vec::new();
                    crate::midipat::bake_seg(g, 8, &mut tmp);
                    let mut best = f32::MAX;
                    for w in tmp.windows(2) {
                        let a = egui::pos2(
                            x_of(t_of(w[0].at)),
                            y_of_st(crate::midipat::bend_to_st(w[0].val)),
                        );
                        let bq = egui::pos2(
                            x_of(t_of(w[1].at)),
                            y_of_st(crate::midipat::bend_to_st(w[1].val)),
                        );
                        best = best.min(d2seg(pt, a, bq));
                    }
                    if best <= 5.0 {
                        body = Some((i, 3));
                    }
                }
            }
            body
        };
        let vel_hit_at = |notes: &[crate::midipat::Note], pt: egui::Pos2| -> Option<usize> {
            let sec = sec_at(pt.x);
            notes.iter().enumerate().rev().find_map(|(i, n)| {
                let s0 = t_of(n.start);
                (sec >= s0 - 1e-6 && sec <= s0 + t_of(n.len.max(1)) + 1e-6).then_some(i)
            })
        };
        // v105 (pb-3): in-roll curve control-dot hit test. v228: dots grab
        // on ANY note with a curve (grab auto-selects — the dim dots paint
        // for a reason); selected notes are scanned first, then the rest
        // topmost-first. Same no-borrow idiom as note_hit (returns note idx
        // + point idx).
        let nb_dot_hit = |notes: &[crate::midipat::Note],
                          sel: &[usize],
                          bends: &[crate::midipat::NoteBend],
                          pt: egui::Pos2|
         -> Option<(usize, usize)> {
            // v1690: the NEAREST dot, so dots that overlap stay reachable.
            let scan = |ni: usize| -> Option<(usize, usize, f32)> {
                let n = notes.get(ni)?;
                let ci = n.bend?;
                let nb = bends.get(ci as usize).filter(|nb| nb.active())?;
                let s0 = t_of(n.start);
                let dur = t_of(n.len.max(1)).max(1e-6);
                let x0 = x_of(s0);
                let x1 = (x_of(s0 + dur)).max(x0 + 2.0);
                if pt.x < x0 - 8.0 || pt.x > x1 + 8.0 {
                    return None;
                }
                nb.pts
                    .iter()
                    .map(|p| egui::pos2(x_of(s0 + p.t as f64 * dur), y_of_c(n.note as i32, p.cents)))
                    .map(|q| (pt - q).length())
                    .enumerate()
                    .filter(|(_, d)| *d <= 8.0)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(pi, d)| (ni, pi, d))
            };
            // Selected notes first; a tie goes to the later note.
            let near = |a: &(usize, usize, f32), b: &(usize, usize, f32)| a.2.total_cmp(&b.2);
            sel.iter()
                .rev()
                .filter_map(|&ni| scan(ni))
                .min_by(near)
                .or_else(|| {
                    let rest = (0..notes.len()).rev().filter(|ni| !sel.contains(ni));
                    rest.filter_map(scan).min_by(near)
                })
                .map(|(ni, pi, _)| (ni, pi))
        };
        // v1002: test the continuous stroke against each note's geometry,
        // not discrete pointer samples. The ruler and expression lanes own
        // their boundaries; the note region between them is open there.
        let note_area = egui::Rect::from_min_max(
            egui::pos2(grid_x0, (grid_top + ROLL_RULER_H).next_up()),
            egui::pos2(rect.max.x - SB, grid_bot.min(vel_lane.min.y.next_down())),
        );
        roll.wheel_vel.note_area = Some((note_area.intersect(ui.clip_rect()), grid_x0));
        let sweep_step = |pat: &mut Pattern,
                          sel: &mut Vec<usize>,
                          sel_bend: &mut Option<usize>,
                          sel_nb_pt: &mut Option<(usize, usize)>,
                          nb_pts: &mut Vec<(usize, usize, egui::Pos2)>,
                          a: egui::Pos2,
                          b: egui::Pos2|
         -> (u32, u32) {
            let (mut dn, mut dg) = (0u32, 0u32);
            // Legacy glide lane keeps its existing point/handle tolerances.
            if lane_open && roll_segment_hits_rect(a, b, bend_lane) {
                for p in roll_sweep_samples(a, b) {
                    if !in_grid(p) || in_ruler(p) || in_vel(p) || !in_bend(p) {
                        continue;
                    }
                    // Glides only: a sweep must not take a whole recorded wheel.
                    if let Some((i, _)) = bend_hit_at(&pat.bend_segs, p) {
                        let mut ch = false;
                        if roll_delete_glide(pat, sel_bend, &mut ch, i) {
                            dg += 1;
                        }
                    }
                }
            }
            let count = if roll_segment_hits_rect(a, b, note_area) { pat.notes.len() } else { 0 };
            let span = egui::Rect::from_two_pos(a, b).intersect(note_area);
            for i in (0..count).rev() {
                let note = &pat.notes[i];
                let start = t_of(note.start);
                let dur = t_of(note.len.max(1));
                let (x0, x1) = note_x_span(start, dur);
                if x1 < span.min.x || x0 > span.max.x {
                    continue;
                }
                let n = note.note as i32;
                let y = y_of(n);
                let hit = |body| roll_segment_hits_rect(a, b, note_area.intersect(body));
                let home = egui::Rect::from_min_max(
                    egui::pos2(x0, y),
                    egui::pos2(x1, (y + row_h_px).next_down()),
                );
                let bent_hit = || {
                    let Some(bend) = note.bend.and_then(|j| pat.note_bends.get(j as usize))
                        .filter(|bend| bend.active()) else { return false };
                    let bx0 = x0.max(grid_x0);
                    if x1 - bx0 <= 1.0 {
                        return false; // rendered as a flat bar
                    }
                    // Start at the first painted column that could overlap
                    // the stroke, accounting for each column's extra width.
                    let offset = span.min.x - bx0 - (bend_column_step + bend_column_overlap);
                    let mut x = bx0 + (offset / bend_column_step).ceil().max(0.0) * bend_column_step;
                    while x <= span.max.x && x < x1 {
                        if hit(bend_column(n, bend, x, x1, start, dur)) {
                            return true;
                        }
                        x += bend_column_step;
                    }
                    false
                };
                if hit(home) || bent_hit() {
                    roll_remove_note_at(pat, sel, sel_nb_pt, nb_pts, i);
                    dn += 1;
                }
            }
            if dn > 0 {
                // v101/v105: a deleted note's curve leaves the audible lane.
                pat.bake_bends();
                pat.compact_note_bends();
            }
            (dn, dg)
        };
        let (mods, z_down, rmb_down) = ui.input(|i| {
            (i.modifiers, i.key_down(egui::Key::Z), i.pointer.secondary_down())
        });
        // Shift still arms both keyboard gestures. The toolbar's modes feed
        // only the primary button, leaving modified gestures and RMB alone.
        let shift_tool = mods.shift && !mods.command && !mods.alt;
        let armed = |t: RollTool| roll.tool == Some(t);
        let paint_tool = shift_tool || (armed(RollTool::Paint) && mods.is_none());
        let select_tool = armed(RollTool::Select);
        let erase_tool = armed(RollTool::Erase) && mods.is_none();
        // Alt keeps its Alt+Z meaning (warp the whole curve).
        let pitch_tool = armed(RollTool::PitchCurve) && !mods.shift && !mods.command;
        let rmb_surface = |p| in_grid(p) && !in_ruler(p) && !in_vel(p);
        let z_note_hit = |notes: &[crate::midipat::Note], bends: &[crate::midipat::NoteBend], p| {
            if z_down || pitch_tool { note_hit(notes, bends, p) } else { None }
        };
        // v1800: where a press starts an Erase stroke (Z over a note still
        // draws its pitch curve).
        let erases_at = |pat: &Pattern, p| {
            erase_tool
                && rmb_surface(p)
                && !in_vel_handle(p)
                && z_note_hit(&pat.notes, &pat.note_bends, p).is_none()
        };
        let hover_dot = hover.and_then(|p| {
            nb_dot_hit(&roll.pat.notes, &roll.sel_notes, &roll.pat.note_bends, p)
        });
        // v1710: the curve dot a plain right-click at `p` acts on: the nearest
        // painted one, within the 8 px a press grabs (dots on one spot: the
        // selected note's, then the later note's). Off the dot itself, a
        // note under the pointer keeps its menu: always near an end point,
        // and near another note's point. So short and touching notes keep it.
        let rmb_dot = |roll: &PianoRoll, p: egui::Pos2| -> Option<(usize, usize)> {
            let idle = matches!(roll.gesture, RollGesture::None);
            if !idle || !mods.is_none() || !rmb_surface(p) || in_bend(p) {
                return None;
            }
            let (ni, pi, d) = roll
                .nb_pts
                .iter()
                .map(|(ni, pi, q)| (*ni, *pi, q.distance(p)))
                .filter(|(_, _, d)| *d <= 8.0)
                .min_by_key(|(ni, _, d)| {
                    let off = !sel_note_set.contains(ni);
                    ((*d * 1000.0) as u32, off, std::cmp::Reverse(*ni))
                })?;
            let under = note_hit(&roll.pat.notes, &roll.pat.note_bends, p);
            let end = roll_curve_end(&roll.pat, ni, pi);
            (d <= 4.0 || under.is_none_or(|(i, _, _)| i == ni && !end)).then_some((ni, pi))
        };
        // v38 R5: MODE CURSOR — say what a press WILL do before
        // it happens: pointing hand over a note body (select /
        // drag; wheel trims velocity), side-arrows on an end cap
        // (extend that end), crosshair on empty grid (place a
        // note), pointing hand on the piano strip (audition).
        // v37 rule kept: the SAME topmost-note test a press uses,
        // no exceptions — a hidden neighbour's cap must never
        // drive the cursor under the topmost note's body.
        let hover_icon = hover.and_then(|hp| {
            // A latched gesture owns the cursor even after leaving its hit
            // target or releasing the modifier that armed it.
            match roll.gesture {
                RollGesture::Paint { .. } => return Some(ROLL_PAINT_CURSOR),
                RollGesture::Sweep { .. } => return Some(ROLL_SWEEP_CURSOR),
                RollGesture::NbDraw { .. } | RollGesture::NbWarp { .. } => {
                    return Some(egui::CursorIcon::Crosshair);
                }
                RollGesture::NbPt { .. } => return Some(egui::CursorIcon::Grabbing),
                RollGesture::VelCurve => return Some(egui::CursorIcon::Crosshair),
                RollGesture::Marquee { .. } if select_tool => {
                    return Some(egui::CursorIcon::Crosshair);
                }
                _ => {}
            }
            // v1320: a window or menu over the canvas keeps its own cursor.
            if !wheel_layer_owns(ui.ctx(), ui.layer_id(), Some(hp)) {
                return None;
            }
            if shift_tool && rmb_down && rmb_surface(hp) {
                // Secondary sweeps even over a dot or with Z held.
                Some(ROLL_SWEEP_CURSOR)
            } else if in_vel_handle(hp) {
                Some(egui::CursorIcon::ResizeVertical)
            } else if in_vel(hp) && vel_curve_now {
                // v382: curve mode reads on the pointer itself.
                Some(egui::CursorIcon::Crosshair)
            } else if in_ruler(hp) || matches!(roll.gesture, RollGesture::Seek) {
                // v296: the main ruler's pointing hand (click/drag to seek).
                Some(egui::CursorIcon::PointingHand)
            } else if erases_at(&roll.pat, hp) {
                Some(ROLL_SWEEP_CURSOR)
            } else if in_grid(hp) {
                // Same primary priority as the press: lanes first, then
                // Z over a note, then a curve dot, then paint.
                if !in_vel(hp) && !in_bend(hp) {
                    if z_note_hit(&roll.pat.notes, &roll.pat.note_bends, hp).is_some() {
                        return Some(egui::CursorIcon::Crosshair);
                    }
                    if hover_dot.is_some() {
                        return Some(egui::CursorIcon::Grab);
                    }
                    if paint_tool {
                        return Some(ROLL_PAINT_CURSOR);
                    }
                }
                match note_hit(&roll.pat.notes, &roll.pat.note_bends, hp) {
                    Some((_, n0, n1)) => {
                        if (x_of(n0) - hp.x).abs() <= EDGE_PX || (x_of(n1) - hp.x).abs() <= EDGE_PX
                        {
                            Some(egui::CursorIcon::ResizeHorizontal)
                        } else {
                            Some(egui::CursorIcon::PointingHand)
                        }
                    }
                    None => Some(egui::CursorIcon::Crosshair),
                }
            } else if hp.x >= rect.min.x && hp.x < grid_x0 && hp.y >= grid_top && hp.y <= grid_bot {
                Some(egui::CursorIcon::PointingHand)
            } else {
                None
            }
        });
        // v38 R6: live velocity readout under the cursor while it
        // hovers a note (the wheel-trim control has no slider, so
        // it needs to be told the value directly).
        if let Some(hp) = hover {
            // v168 (pbc-2): the hover probe answers for the note body AND
            // for curve dots — a dot's readout works even when the dot
            // rides above/below the body (big curves, small rows).
            let hit = note_hit(&roll.pat.notes, &roll.pat.note_bends, hp);
            let dot_hit = hover_dot;
            let note_i = hit.map(|(i, _, _)| i).or_else(|| dot_hit.map(|(ni, _)| ni));
            if let Some(i) = note_i {
                if let Some(n) = roll.pat.notes.get(i) {
                    // v105: the readout says whether THIS note has a curve
                    // and what the next gesture would be (discoverability).
                    let curve = nb_of(n).is_some();
                    // v168 (pbc-2): hovering a curve DOT reads out that
                    // point's live pitch — the EDO-aware label on the
                    // canvas, same status-echo channel (v71/v72 law).
                    let mut dot_txt = String::new();
                    if let (Some(ci), Some((_, pi))) =
                        (n.bend, dot_hit.filter(|(ni, _)| *ni == i))
                    {
                        let pt = roll
                            .pat
                            .note_bends
                            .get(ci as usize)
                            .and_then(|nb| nb.pts.get(pi))
                            .copied();
                        if let Some(p) = pt {
                            let c = p.cents;
                            dot_txt = format!(
                                " \u{b7} dot {} ({:+.0} cents{})",
                                crate::tune::label_pitch_text_live(n.note as i32, c),
                                c,
                                // v264: teach the new gestures right where
                                // the point is hovered.
                                match p.c.map(crate::automation::shape_word) {
                                    Some(w) => format!(" \u{b7} {w} \u{b7} wheel = amount"),
                                    None => " \u{b7} wheel = amount".to_string(),
                                }
                            );
                        }
                    }
                    painter.text(
                        hp + egui::vec2(14.0, 14.0),
                        egui::Align2::LEFT_TOP,
                        format!(
                            "{} \u{b7} vel {} \u{b7} {} \u{b7} {}{}{}",
                            note_name(n.note),
                            n.vel,
                            if roll.wheel_vel.target.as_ref().is_some_and(|(ni, _)| *ni == i) {
                                "wheel = velocity"
                            } else {
                                "wheel = scroll"
                            },
                            match rmb_dot(roll, hp) {
                                Some((ni, pi)) if roll_curve_end(&roll.pat, ni, pi) => "end point stays",
                                Some(_) => "RMB: remove nearest point",
                                None => "RMB: length",
                            },
                            if pitch_tool {
                                " \u{b7} drag: draw pitch curve"
                            } else if curve {
                                " \u{b7} curve: drag dots \u{b7} double-click adds one \u{b7} Shift+RMB removes the curve"
                            } else {
                                " \u{b7} Z+drag: draw pitch curve \u{b7} double-click: add a point"
                            },
                            dot_txt
                        ),
                        egui::FontId::proportional(9.0),
                        COL_ROLL_DOT_TXT,
                    );
                }
            }
        }
        // v232 (t_7f07b51a): velocity-lane hover echo — over a bar, name
        // its value and mark its top, so the number is readable BEFORE
        // the drag and live during it (the wheel-trim doctrine: the lane
        // has no slider, it must say the value).
        if let Some(hp) = hover.filter(|p| in_vel(*p)) {
            if let Some(i) = vel_hit_at(&roll.pat.notes, hp) {
                if let Some(n) = roll.pat.notes.get(i) {
                    let gy = vel_bar_top(n.vel as f32);
                    painter.line_segment(
                        [
                            egui::pos2(vel_lane.min.x, gy),
                            egui::pos2(vel_lane.max.x, gy),
                        ],
                        egui::Stroke::new(1.0, COL_VEL_GUIDE),
                    );
                    painter.text(
                        hp + egui::vec2(12.0, -16.0),
                        egui::Align2::LEFT_TOP,
                        // v273 (t_001da578): the view law is ALWAYS 0..127
                        // — the v266 window suffix died with the scaled
                        // window; the v232 echo string is the only one.
                        format!("vel {} \u{b7} drag to set", n.vel),
                        egui::FontId::proportional(9.0),
                        COL_VEL_HOVER_TXT,
                    );
                }
            }
        }
        // v296 (t_4b38360f): the ruler band's hover echo — the affordance
        // names what a press does and where the marker sits (same family,
        // anchor, size and hue as the lane echoes above).
        if let Some(hp) = hover.filter(|p| in_ruler(*p)) {
            painter.text(
                hp + egui::vec2(12.0, 14.0),
                egui::Align2::LEFT_TOP,
                format!(
                    "start marker \u{b7} {} \u{b7} click or drag = preview plays from here",
                    marker_meter.pos_label(roll.start_tick)
                ),
                egui::FontId::proportional(9.0),
                COL_VEL_HOVER_TXT,
            );
        }
        // v271 (t_e1e33b3c): the seam handle's hover echo — the affordance
        // says what it does (the feedback law), and names the view window's
        // current height in px (the drag + commit echoes carry the same
        // number). Same family as the lane echo above: same anchor, hue,
        // and size — one component language on the lane. v273 (t_001da578):
        // the window SPAN died with the scaled view (the law is always
        // 0-127) — the height is the only variable the echo names.
        if let Some(hp) = hover.filter(|p| in_vel_handle(*p)) {
            painter.text(
                hp + egui::vec2(12.0, -16.0),
                egui::Align2::LEFT_BOTTOM,
                format!(
                    "velocity view \u{b7} {} px \u{b7} drag to resize",
                    vel_lane_h as i32
                ),
                egui::FontId::proportional(9.0),
                COL_VEL_HOVER_TXT,
            );
        }
        // v38 R2: a click whose press AND release landed in one
        // event frame (whenever the UI thread has any backlog —
        // exactly what the old per-click plugin bounce caused)
        // leaves NO press state for `interact_pointer_pos()` to
        // see, and the press silently vanished. Recover it from
        // the raw press event so a fast click always registers.
        let coalesced_press = ui.input(|i| {
            i.pointer.button_pressed(egui::PointerButton::Primary)
                && !i.pointer.button_down(egui::PointerButton::Primary)
        });
        // v1710: this right-click acted on a curve dot, so no menu opens.
        let mut dot_rmb = false;
        if let Some(pt) = resp
            .interact_pointer_pos()
            .or(if coalesced_press { hover } else { None })
        {
            // Length a fresh note gets from a sideways drag to `pt`; `None`
            // while the pointer is still at the press or left of the start.
            let slop = ui.ctx().options(|o| o.input_options.max_click_dist);
            let (px_per_sec, scroll) = (px_per_sec, roll.scroll_sec);
            let drawn_len = |base: u32, off: f64| {
                let sec = scroll + (pt.x - grid_x0) as f64 / px_per_sec;
                let tail = tick_of(snap_up(sec));
                let travel = (sec - t_of(base) - off).abs() * px_per_sec;
                (travel > slop as f64 && tail > base).then(|| (tail - base).max(min_len_ticks))
            };
            // v55 (S2): plain right-click OPENS the note menu (grid
            // clip-menu conventions); Shift+right-click keeps the v37
            // instant delete so the old muscle memory still works — the
            // menu spells the shortcut on its Delete row.
            // v950: the ruler band and the opaque velocity lane own their
            // pixels — a right-click there never reaches the hidden note
            // (same zones the Shift+RMB sweep already refuses).
            if resp.secondary_clicked() && rmb_surface(pt) {
                if shift_tool {
                    if in_bend(pt) {
                        // v52 R6: Shift+RMB deletes a glide (same language
                        // as deleting a note). Clearing the LAST glide must
                        // also clear the baked events (bake skips empties).
                        if let Some((i, _)) = bend_hit_at(&roll.pat.strip_segs(), pt) {
                            roll_delete_glide(&mut roll.pat, &mut roll.sel_bend, &mut roll.changed, i);
                            self.status =
                                if wheel_strip { "recorded wheel deleted" } else { "glide deleted" }.into();
                        }
                    } else if let Some((i, _, _)) = note_hit(&roll.pat.notes, &roll.pat.note_bends, pt) {
                        let has_curve = roll
                            .pat
                            .notes
                            .get(i)
                            .and_then(|n| n.bend)
                            .and_then(|c| roll.pat.note_bends.get(c as usize))
                            .is_some_and(|nb| nb.active());
                        if has_curve {
                            // v105 (pb-3, spec § 4): Shift+RMB on a note that
                            // HAS a curve deletes the CURVE (note stays) — the
                            // delete verb aims at the newest object.
                            if let Some(n) = roll.pat.notes.get_mut(i) {
                                n.bend = None;
                            }
                            roll.pat.bake_bends();
                            roll.pat.compact_note_bends();
                            roll.changed = true;
                            self.status = format!(
                                "curve removed from {} · Shift+RMB again deletes the note",
                                note_name(roll.pat.notes[i].note)
                            );
                        } else {
                            let nm = note_name(roll.pat.notes[i].note);
                            roll_remove_note_at(
                                &mut roll.pat, &mut roll.sel_notes, &mut roll.sel_nb_pt,
                                &mut roll.nb_pts, i,
                            );
                            // A left drag may be in flight: its indices are
                            // stale now, so it must not write any more.
                            roll.drag_notes.clear();
                            // v101 (pb-2): deleted note → its curve must
                            // leave the audible lane too (see delete-key).
                            // v105: unconditional bake — clearing the last
                            // curve must silence the lane (bake handles empty).
                            roll.pat.bake_bends();
                            roll.pat.compact_note_bends();
                            roll.changed = true;
                            // v38 R6: the delete announces itself.
                            self.status = format!("deleted {nm} · Shift+RMB");
                        }
                    }
                    // A shift-delete must never leave a menu anchored on
                    // the (now gone) item.
                    roll.menu_anchor = None;
                } else {
                    // Anchor on the frozen PRESS point (grid v20 R4):
                    // the menu content must stay about what was clicked,
                    // not wherever the pointer drifts while reaching.
                    let press = ui
                        .ctx()
                        .input(|i| {
                            i.events.iter().rev().find_map(|e| match e {
                                egui::Event::PointerButton {
                                    button: egui::PointerButton::Secondary,
                                    pressed: true,
                                    pos,
                                    ..
                                } => Some(*pos),
                                _ => None,
                            })
                        })
                        .unwrap_or(pt);
                    if let Some((ni, pi)) = rmb_dot(roll, press) {
                        self.status = roll_remove_curve_point(
                            &mut roll.pat, &mut roll.sel_nb_pt, &mut roll.nb_pts,
                            &mut roll.changed, ni, pi,
                        );
                        dot_rmb = true;
                    }
                    roll.menu_anchor = (!dot_rmb && rmb_surface(press)).then_some(press);
                }
            }
            // ---- press decides the gesture + selection ----
            // v38 R2: PRESS-EDGE event (fires exactly once per
            // press, even for a press+release coalesced into one
            // frame). Replaces `is_pointer_button_down_on()`,
            // which is FALSE in a coalesced frame — that test
            // plus the per-click plugin bounce behind it is the
            // whole "left click does nothing 2/3 of the time"
            // story. v37 rule kept: PRIMARY ONLY (the down-on
            // test answered for RMB too and stole deletes).
            let press_now = coalesced_press
                || ui.input(|i| i.pointer.button_pressed(egui::PointerButton::Primary));
            if press_now && matches!(roll.gesture, RollGesture::None) && in_grid(pt) {
                let sec = sec_at(pt.x);
                let row = (row_at(pt.y).clamp(0, 127)) as u8;
                let last_press = roll.note_press.take();
                // v1710: Delete means the selected dot, so pressing anything
                // else that can be edited deselects it.
                if !in_ruler(pt) && !in_vel_handle(pt) {
                    roll.sel_nb_pt = None;
                }
                // v296: the ruler band seeks the start marker.
                if in_ruler(pt) {
                    roll.gesture = RollGesture::Seek;
                    let tk = tick_of(snap(sec)).min(roll.pat.len_ticks);
                    roll.start_tick = tk;
                    self.status = format!(
                        "start marker \u{b7} {} \u{b7} preview + SPACE play from here",
                        marker_meter.pos_label(tk)
                    );
                    // Mid-play: re-seek the live preview voice to the marker.
                    if self.preview_running() && !self.key_held() {
                        *preview = true;
                    }
                } else if erases_at(&roll.pat, pt) {
                    // v1800: the Shift+RMB sweep on the left button. The press
                    // takes the topmost note (or glide) under it, a drag
                    // everything it crosses from here.
                    let (mut n, mut g) = (0, 0);
                    if in_bend(pt) {
                        if let Some((i, _)) = bend_hit_at(&roll.pat.strip_segs(), pt) {
                            roll_delete_glide(&mut roll.pat, &mut roll.sel_bend, &mut roll.changed, i);
                            g = 1;
                        }
                    } else if let Some((i, _, _)) = note_hit(&roll.pat.notes, &roll.pat.note_bends, pt) {
                        roll_remove_note_at(
                            &mut roll.pat, &mut roll.sel_notes, &mut roll.sel_nb_pt,
                            &mut roll.nb_pts, i,
                        );
                        roll.pat.bake_bends();
                        roll.pat.compact_note_bends();
                        roll.changed = true;
                        n = 1;
                    }
                    roll.gesture = RollGesture::Sweep { from: pt, prev: pt, live: false, n, g };
                    roll.focused = true; // so Ctrl+Z reaches this buffer
                    self.status = format!(
                        "sweep delete \u{b7} {} deleted \u{b7} release to finish",
                        n + g
                    );
                // v52 R6: the expression lanes own their bands.
                } else if in_bend(pt) {
                    match bend_hit_at(&roll.pat.strip_segs(), pt) {
                        Some((i, 0)) => {
                            roll.sel_bend = Some(i);
                            roll.gesture = RollGesture::BendEP { idx: i, end: 0 };
                            self.status = "moving the glide start".into();
                        }
                        Some((i, 1)) => {
                            roll.sel_bend = Some(i);
                            roll.gesture = RollGesture::BendEP { idx: i, end: 1 };
                            self.status = "moving the glide end".into();
                        }
                        Some((i, 2)) => {
                            roll.sel_bend = Some(i);
                            roll.gesture = RollGesture::BendCurve { idx: i };
                            self.status =
                                "curve drag \u{b7} up bends early, down bends late".into();
                        }
                        Some((i, _)) => {
                            roll.sel_bend = (!wheel_strip).then_some(i);
                            self.status = if wheel_strip {
                                "recorded pitch wheel \u{b7} drag a dot to turn it into glides"
                            } else {
                                "glide selected \u{b7} drag a dot \u{b7} right-click = menu"
                            }
                            .into();
                        }
                        None => {
                            // v105: the retired lane creates NOTHING — a
                            // miss in the orphan strip rubber-bands like
                            // empty grid (new curves draw on the note).
                            roll.gesture = RollGesture::Marquee { from: pt };
                        }
                    }
                } else if in_vel(pt) && vel_curve_now {
                    // v382 (card t_5acd5b6c): curve mode (Config) or Z held
                    // in the lane — the press starts ONE freehand stroke
                    // anywhere in the lane (a miss is fine: the curve
                    // reaches bars it never touched). Nothing mutates
                    // until release, so the whole stroke is one history
                    // entry.
                    roll.gesture = RollGesture::VelCurve;
                    roll.vel_live = vec![(sec_at(pt.x), vel_f(pt.y))];
                    self.status = "velocity curve \u{b7} drag across the lane \u{b7} release to set every bar under it".into();
                } else if in_vel(pt) {
                    if let Some(i) = vel_hit_at(&roll.pat.notes, pt) {
                        if !roll.sel_notes.contains(&i) {
                            roll.sel_notes = vec![i];
                        }
                        roll.gesture = RollGesture::VelDrag { idx: i };
                        let v = vel_at_y(pt.y);
                        if roll.sel_notes.contains(&i) {
                            let group: Vec<usize> = roll.sel_notes.clone();
                            for s in group {
                                if let Some(n) = roll.pat.notes.get_mut(s) {
                                    n.vel = v;
                                }
                            }
                        }
                        if let Some(n) = roll.pat.notes.get_mut(i) {
                            n.vel = v;
                        }
                        roll.changed = true;
                    } else {
                        roll.gesture = RollGesture::Marquee { from: pt };
                    }
                } else if in_vel_handle(pt) {
                    // v271 (t_e1e33b3c): the seam grab band resizes the
                    // view window — the track-separator gesture. Placed
                    // after the lane's own presses (the band is grid-side
                    // of the seam, so they never overlap) and before the
                    // Z-draw branch (the band sits ON the grid, where an
                    // empty-space drag would otherwise draw a note).
                    self.status = "velocity view: resize".into();
                    roll.gesture = RollGesture::VelLaneResize {
                        h0: vel_lane_h,
                        y0: pt.y,
                    };
                } else if let Some((idx, _, _)) = z_note_hit(&roll.pat.notes, &roll.pat.note_bends, pt) {
                    // v105 (pb-3, spec § 4): Z+drag ON a note draws the pitch
                    // curve ON the note body (septabee parity). Alt+Z on a
                    // note that already has a curve = whole-curve magnitude
                    // warp. The v52 lane-creating Z-drag is retired here.
                    if !roll.sel_notes.contains(&idx) {
                        roll.sel_notes = vec![idx];
                    }
                    if pitch_tool {
                        roll.focused = true; // as for a Paint stroke
                    }
                    let nm = note_name(roll.pat.notes[idx].note);
                    let row = roll.pat.notes[idx].note as i32;
                    let cur = roll.pat.notes[idx].bend;
                    let mut warping = false;
                    if mods.alt {
                        if let Some(ci) = cur.map(|c| c as usize) {
                            if let Some(nb) = roll.pat.note_bends.get(ci).filter(|nb| nb.active())
                            {
                                let c0 = c_at_y(row, pt.y);
                                roll.nb_base = nb.pts.clone();
                                roll.gesture = RollGesture::NbWarp { idx, c0 };
                                warping = true;
                                self.status = format!(
                                    "warping the curve on {nm} \u{b7} drag up = bigger \u{b7} release to keep"
                                );
                            }
                        }
                    }
                    if !warping {
                        roll.gesture = RollGesture::NbDraw { idx };
                        // The stroke starts under the pointer, not at the note head.
                        let t = nb_t(&roll.pat.notes[idx], pt.x);
                        let old = cur.and_then(|c| roll.pat.note_bends.get(c as usize));
                        roll.nb_live = vec![(t, pitch_stroke::on_curve(old, t, c_at_y(row, pt.y), px_per_cent))];
                        // v268: the mode rides the draw echo too — the user
                        // sees WHAT will commit before releasing.
                        let mode_hint = if self.nb_draw_mode == 1 {
                            " \u{b7} simple: one bend"
                        } else {
                            ""
                        };
                        self.status = format!(
                            "drawing a pitch curve on {nm}{mode_hint} \u{b7} release to keep \u{b7} Alt+Z warps it"
                        );
                    }
                } else if let Some((idx, pi)) =
                    nb_dot_hit(&roll.pat.notes, &roll.sel_notes, &roll.pat.note_bends, pt)
                {
                    // v105: grabbing a control dot edits that curve point
                    // (the press that grabs never reaches the note-move
                    // branch below). v228: the grab SELECTS an unselected
                    // note too — grab -> drag stays two gestures from cold.
                    if !roll.sel_notes.contains(&idx) {
                        roll.sel_notes = vec![idx];
                    }
                    if mods.is_none() {
                        // An end dot reaches over a touching note: past its
                        // own note, the press belongs to the note under it.
                        let own = roll.pat.notes.get(idx).is_some_and(|n| {
                            let s0 = t_of(n.start);
                            (s0..=s0 + t_of(n.len.max(1))).contains(&sec)
                        });
                        let under = note_hit(&roll.pat.notes, &roll.pat.note_bends, pt);
                        let on = under.filter(|_| !own).map_or(idx, |(i, _, _)| i);
                        let again = last_press.is_some_and(|(i, _)| i == on);
                        roll.note_press = Some((on, again));
                    }
                    roll.gesture = RollGesture::NbPt { idx, pi };
                    // Selecting a dot exposes its curve type in the toolbar.
                    roll.sel_nb_pt = Some((idx, pi));
                    self.status = format!(
                        "moving a curve point{} \u{b7} Shift snaps time \u{b7} Ctrl snaps 100 cents \
                         \u{b7} wheel = amount \u{b7} toolbar = type",
                        if roll_curve_end(&roll.pat, idx, pi) {
                            String::new()
                        } else {
                            // Backspace always deletes, so it stands in for a cleared row.
                            let key = key_or(&self.short_keys, MidiAction::DeleteSelection, "Backspace");
                            format!(" \u{b7} {key} removes it")
                        }
                    );
                    } else if paint_tool {
                        // v386 (card t_e3392369): Shift+LMB and the toolbar
                        // mode share this gesture. The row is LOCKED to the
                        // pressed row; the stroke lays one note per snap
                        // step as the pointer travels (the drag handler
                        // extends the visited span). This REPLACES the old
                        // Shift range-select / add-marquee — Ctrl/Cmd is the
                        // sole select modifier now.
                        let k0 = ((sec / paint_step_sec).floor() as i64).max(0);
                        let tos = |s: i64| tick_of(s as f64 * paint_step_sec);
                        let a = tos(k0);
                        let b = tos(k0 + 1);
                        let laid = roll_paint_note(
                            &mut roll.pat,
                            row,
                            roll.new_vel,
                            a,
                            b.saturating_sub(a).max(1),
                        ) as u32;
                        roll.gesture = RollGesture::Paint {
                            row,
                            vlo: k0,
                            vhi: k0,
                            n: laid,
                        };
                        if !shift_tool {
                            // The toolbar is outside the roll. A stroke takes
                            // keyboard ownership so undo reaches this buffer.
                            roll.focused = true;
                        }
                        if laid > 0 {
                            roll.changed = true;
                            *placed = Some((row, roll.new_vel));
                        }
                        self.status = format!(
                            "paint: drag along a row \u{b7} release to finish \u{b7} {} ({})",
                            note_name(row),
                            if shift_tool { "Shift held" } else { "Paint notes on" }
                        );
                    } else {
                match note_hit(&roll.pat.notes, &roll.pat.note_bends, pt) {
                    Some((idx, n0, n1)) => {
                        if mods.is_none() {
                            let again = last_press.is_some_and(|(i, _)| i == idx);
                            roll.note_press = Some((idx, again));
                        }
                        let x1p = x_of(n1);
                        let x0p = x_of(n0);
                        if (x1p - pt.x).abs() <= EDGE_PX || (x0p - pt.x).abs() <= EDGE_PX {
                            // Edge cap: resize (loop-area-handle
                            // style). Head drag moves the start,
                            // tail drag the end.
                            let edge = if (x1p - pt.x).abs() <= (x0p - pt.x).abs() {
                                1
                            } else {
                                0
                            };
                            if !roll.sel_notes.contains(&idx) {
                                roll.sel_notes = vec![idx];
                            }
                            roll.drag_notes = roll_selected_notes(&roll.pat, &roll.sel_notes);
                            roll.gesture = RollGesture::Resize { idx, edge, grab: sec };
                            // v38 R6: the grab says what it grabbed.
                            let what = match roll.drag_notes.len() {
                                0 | 1 => note_name(roll.pat.notes[idx].note),
                                n => format!("{n} notes"),
                            };
                            self.status =
                                format!("resizing {what} \u{b7} drag the end, release commits");
                        } else {
                            // Body press: classic selection semantics.
                            if mods.command {
                                match roll.sel_notes.iter().position(|x| *x == idx) {
                                    Some(p) => {
                                        roll.sel_notes.remove(p);
                                    }
                                    None => roll.sel_notes.push(idx),
                                }
                                roll.sel_notes.sort_unstable();
                            } else if !roll.sel_notes.contains(&idx) {
                                // v386: the Shift range-select that lived
                                // here is RETIRED (Shift+LMB paints now; the
                                // paint branch above takes the press first).
                                roll.sel_notes = vec![idx];
                            }
                            // Group move: snapshot every selected
                            // note; drag moves them all.
                            if roll.sel_notes.contains(&idx) {
                                let base = roll.pat.notes[idx].start;
                                roll.drag_notes = roll_selected_notes(&roll.pat, &roll.sel_notes);
                                roll.gesture = RollGesture::Move {
                                    idx,
                                    off: sec - n0,
                                    base,
                                    fresh: false,
                                };
                                // v38 R6: selection echo — also the
                                // discovery surface for the wheel
                                // velocity trim.
                                self.status = format!(
                                            "selected {} note(s) \u{b7} drag moves \u{b7} move onto a note, then wheel to trim velocity",
                                            roll.sel_notes.len()
                                        );
                                // v46: pressing a note body also HOLDS
                                // its pitch (ends with the
                                // button). Resizing via end caps stays
                                // silent — editing length is not playing.
                                *audition = Some((roll.pat.notes[idx].note, roll.pat.notes[idx].vel));
                            }
                        }
                        roll.changed = true;
                    }
                    None => {
                        if mods.command {
                            // Ctrl/Cmd marquee on empty space replaces the selection; Shift paints.
                            roll.gesture = RollGesture::Marquee { from: pt };
                        } else if select_tool {
                            // v1800: the same box without Ctrl. The press lets
                            // go of the old selection, so a click clears it.
                            roll.focused = true;
                            if let Some(echo) = roll_deselect(
                                &mut roll.sel_notes, &mut roll.sel_bend, &mut roll.sel_nb_pt,
                            ) {
                                self.status = echo;
                            }
                            roll.gesture = RollGesture::Marquee { from: pt };
                        } else {
                            // Draw a new note (drag lengthens it).
                            let st = tick_of(snap(sec));
                            let click_len = self.roll_click_len();
                            if self.roll_note_ticks.is_none() {
                                self.roll_note_ticks = Some(click_len);
                                self.save_config();
                            }
                            roll.pat.notes.push(crate::midipat::Note {
                                ch: 0,
                                note: row,
                                vel: roll.new_vel,
                                press: 0,
                                start: st,
                                len: roll_len_before_next(&roll.pat, row, st, click_len),
                            bend: None,});
                            let idx = roll.pat.notes.len() - 1;
                            roll.sel_notes = vec![idx];
                            roll.drag_notes.clear();
                            roll.gesture = RollGesture::Move {
                                idx,
                                off: sec - t_of(st),
                                base: st,
                                fresh: true,
                            };
                            // Placement feedback: hear the note now.
                            *placed = Some((row, roll.new_vel));
                            // v38 R6: …and see it land.
                            self.status = format!(
                                "placed {nm} \u{b7} drag for length \u{b7} release to keep",
                                nm = note_name(row)
                            );
                            roll.changed = true;
                            }
                        }
                    }
                }
            } else if shift_tool
                && matches!(roll.gesture, RollGesture::None)
                && rmb_surface(pt)
                && ui.input(|i| i.pointer.button_pressed(egui::PointerButton::Secondary))
            {
                // v386 (card t_e3392369): Shift+RMB PRESS arms the sweep
                // delete. Nothing is removed until the pointer actually
                // drags (a stationary Shift+RMB click keeps the v105
                // curve-first / v37 single delete via `secondary_clicked`).
                roll.gesture = RollGesture::Sweep {
                    from: pt,
                    prev: pt,
                    live: false,
                    n: 0,
                    g: 0,
                };
                roll.menu_anchor = None;
                self.status = "sweep delete: drag over notes \u{b7} release to finish".into();
            } else if resp.dragged() {
                match roll.gesture {
                    RollGesture::Paint { row, vlo, vhi, n } => {
                        // v386: extend to the pointer's snap step, keeping
                        // the pressed row. Preserve the Shift release/pause
                        // rule; the toolbar toggle can also sustain a stroke.
                        if mods.shift || roll.tool == Some(RollTool::Paint) {
                            let x = pt.x.clamp(grid_x0, rect.max.x - SB);
                            let k = ((sec_at(x) / paint_step_sec).floor() as i64).max(0);
                            let (mut lo, mut hi) = (vlo, vhi);
                            let tos = |st: i64| tick_of(st as f64 * paint_step_sec);
                            let laid = roll_paint_extend(
                                &mut roll.pat,
                                row,
                                roll.new_vel,
                                &mut lo,
                                &mut hi,
                                k,
                                &tos,
                            );
                            roll.gesture = RollGesture::Paint {
                                row,
                                vlo: lo,
                                vhi: hi,
                                n: n + laid,
                            };
                            if laid > 0 {
                                roll.changed = true;
                                *placed = Some((row, roll.new_vel));
                            }
                            self.status = format!(
                                "painting {} \u{b7} {} note(s) \u{b7} release to finish",
                                note_name(row),
                                n + laid
                            );
                        } else {
                            // v860 (t_1e0486ad): Shift UP = the tool is PAUSED.
                            // Re-seed the visited span at the pointer's step
                            // WITHOUT laying anything, so the next Shift-down
                            // frame resumes from here instead of back-filling
                            // every step the pointer crossed while paused.
                            let x = pt.x.clamp(grid_x0, rect.max.x - SB);
                            let k = ((sec_at(x) / paint_step_sec).floor() as i64).max(0);
                            roll.gesture = RollGesture::Paint { row, vlo: k, vhi: k, n };
                        }
                    }
                    RollGesture::Sweep { from, prev, live, n, g } => {
                        if mods.shift || roll.tool == Some(RollTool::Erase) {
                            let a = if live { prev } else { from };
                            let (dn, dg) = sweep_step(
                                &mut roll.pat,
                                &mut roll.sel_notes,
                                &mut roll.sel_bend,
                                &mut roll.sel_nb_pt,
                                &mut roll.nb_pts,
                                a,
                                pt,
                            );
                            if dn + dg > 0 {
                                roll.changed = true;
                            }
                            roll.gesture = RollGesture::Sweep {
                                from,
                                prev: pt,
                                live: true,
                                n: n + dn,
                                g: g + dg,
                            };
                            self.status = format!(
                                "sweep delete \u{b7} {} deleted \u{b7} release to finish",
                                n + dn + g + dg
                            );
                        } else {
                            // v860 (t_1e0486ad): Shift UP = the tool is PAUSED —
                            // follow the pointer without deleting, so the next
                            // Shift-down segment starts HERE, not at the last
                            // Shift-down point (retroactive mass-delete).
                            roll.gesture = RollGesture::Sweep {
                                from,
                                prev: pt,
                                live: true,
                                n,
                                g,
                            };
                        }
                    }
                    RollGesture::Move {
                        idx,
                        off,
                        base,
                        fresh,
                    } => {
                        if idx >= roll.pat.notes.len() {
                            roll.gesture = RollGesture::None;
                        } else if in_grid(pt) {
                            let sec = sec_at(pt.x);
                            let row = (row_at(pt.y).clamp(0, 127)) as u8;
                            if fresh {
                                // Fresh draw: a sideways drag sets the
                                // length. A held button counts as a drag
                                // too, so travel within click distance of
                                // the press leaves the length alone.
                                let len = drawn_len(base, off).unwrap_or_else(|| {
                                    roll_len_before_next(&roll.pat, row, base, self.roll_click_len())
                                });
                                let note = &mut roll.pat.notes[idx];
                                note.len = len;
                                note.note = row;
                            } else {
                                let d = tick_of(snap(sec - off).max(0.0)) as i64 - base as i64;
                                // Snapshot from the press frame —
                                // the selection may have changed
                                // since; the group moves rigidly.
                                let dn = std::mem::take(&mut roll.drag_notes);
                                // Pitch shift = rows the pointer
                                // moved since the grab.
                                let dnote = dn
                                    .iter()
                                    .find(|(i, _)| *i == idx)
                                    .map(|(_, n)| row as i32 - n.note as i32)
                                    .unwrap_or(0);
                                for (i, n) in dn.iter() {
                                    if let Some(cur) = roll.pat.notes.get_mut(*i) {
                                        cur.start = (n.start as i64 + d).max(0) as u32;
                                        cur.note = (n.note as i32 + dnote).clamp(0, 127) as u8;
                                    }
                                }
                                roll.drag_notes = dn;
                            }
                            // v46: the drag changes pitch — the held
                            // audition follows the pointer (same-pitch
                            // calls no-op inside `roll_key_hold`).
                            if let Some(nn) = roll.pat.notes.get(idx) {
                                *audition = Some((nn.note, nn.vel));
                            }
                            roll.changed = true;
                        }
                    }
                    RollGesture::Resize { idx, edge, grab } => {
                        // An edit that removed notes mid-drag emptied the
                        // snapshot: its indices are stale.
                        let held = roll.drag_notes.iter().find(|(i, _)| *i == idx).map(|(_, n)| *n);
                        if let Some(n) = held.filter(|_| in_grid(pt)) {
                            let sec = sec_at(pt.x);
                            let tail = edge == 1;
                            // Back at the press means no change, also when
                            // the press was beside the edge or off the grid.
                            let still = (slop as f64 / px_per_sec).min(step_sec * 0.5);
                            let d = if (sec - grab).abs() <= still {
                                0
                            } else if tail {
                                tick_of(snap_up(sec)) as i64 - (n.start + n.len) as i64
                            } else {
                                tick_of(snap(sec)) as i64 - n.start as i64
                            };
                            let d = roll_resize_delta(&roll.drag_notes, tail, d, min_len_ticks);
                            for (i, n) in &roll.drag_notes {
                                if let Some(cur) = roll.pat.notes.get_mut(*i) {
                                    if tail {
                                        cur.len = (n.len as i64 + d) as u32;
                                    } else {
                                        cur.start = (n.start as i64 + d) as u32;
                                        cur.len = (n.len as i64 - d) as u32;
                                    }
                                }
                            }
                            roll.changed = true;
                        }
                    }
                    RollGesture::NbDraw { idx } => {
                        // Use the inverse of the paint mapping (100 cents per keyboard
                        // row). Past the canvas edge the stroke stops at the edge.
                        if let Some(n) = roll.pat.notes.get(idx) {
                            let row = n.note as i32;
                            let c = c_at_y(row, pt.y);
                            // v168 (pbc-2): the LIVE pitch under the pen
                            // — EDO-aware label + cents, every frame.
                            self.status = format!(
                                "drawing \u{b7} {} \u{b7} {:+.0} cents",
                                crate::tune::label_pitch_text_live(row, c),
                                c
                            );
                            pitch_stroke::extend(&mut roll.nb_live, nb_t(n, pt.x), c);
                        }
                    }
                    RollGesture::NbPt { idx, pi } => {
                        // Control-point drag: endpoints keep their t (a
                        // per-note curve always spans its body); interior
                        // dots move freely, clamped between neighbours so
                        // t stays strictly increasing.
                        let ci = roll.pat.notes.get(idx).and_then(|n| n.bend);
                        let geo = roll
                            .pat
                            .notes
                            .get(idx)
                            .map(|n| (n.note as i32, t_of(n.start), t_of(n.len.max(1)).max(1e-6)));
                        let mut edited = false;
                        let mut echo: Option<String> = None;
                        if let (Some(ci), Some((row, s0, dur))) = (ci, geo) {
                            if let Some(nb) = roll.pat.note_bends.get_mut(ci as usize) {
                                if pi < nb.pts.len() {
                                    let sec = sec_at(pt.x);
                                    let t = if mods.shift {
                                        (snap(sec) - s0) / dur
                                    } else {
                                        (sec - s0) / dur
                                    };
                                    let mut c = c_at_y(row, pt.y);
                                    if mods.ctrl {
                                        c = (c / 100.0).round() * 100.0;
                                    }
                                    // v168 (pbc-2): the dragged point's live
                                    // pitch — EDO-aware label + cents.
                                    echo = Some(format!(
                                        "curve point \u{b7} {} \u{b7} {:+.0} cents",
                                        crate::tune::label_pitch_text_live(row, c),
                                        c
                                    ));
                                    let last = nb.pts.len() - 1;
                                    if pi == 0 || pi == last {
                                        nb.pts[pi].cents = c;
                                    } else {
                                        let tmin = nb.pts[pi - 1].t + 1e-3;
                                        let tmax = nb.pts[pi + 1].t - 1e-3;
                                        // v1690: close neighbours leave no
                                        // room, so the time stays (`clamp`
                                        // panics when min > max).
                                        if tmin <= tmax {
                                            nb.pts[pi].t = (t as f32).clamp(tmin, tmax);
                                        }
                                        nb.pts[pi].cents = c;
                                    }
                                    edited = true;
                                }
                            }
                        }
                        if let Some(e) = echo {
                            self.status = e;
                        }
                        if edited {
                            roll.pat.bake_bends();
                            roll.changed = true;
                        }
                    }
                    RollGesture::NbWarp { idx, c0 } => {
                        // Alt+Z magnitude warp: scale every point from the
                        // grab anchor, always relative to the snapshot (a
                        // compounding drag would runaway).
                        let ci = roll.pat.notes.get(idx).and_then(|n| n.bend);
                        let mut edited = false;
                        let mut echo: Option<String> = None;
                        if let Some(ci) = ci {
                            if !roll.nb_base.is_empty() {
                                let row = match roll.pat.notes.get(idx) {
                                    Some(n) => n.note as i32,
                                    None => 0,
                                };
                                if roll.pat.notes.get(idx).is_some() {
                                    let c = c_at_y(row, pt.y);
                                    // v168 (pbc-2): pitch under the warp pen.
                                    echo = Some(format!(
                                        "warping \u{b7} {} \u{b7} {:+.0} cents",
                                        crate::tune::label_pitch_text_live(row, c),
                                        c
                                    ));
                                    // Near-zero anchor cannot carry a ratio —
                                    // warp additively over an octave instead.
                                    let f = if c0.abs() > 24.0 {
                                        c / c0
                                    } else {
                                        1.0 + (c - c0) / 1200.0
                                    };
                                    // Magnitude clamped, SIGN preserved —
                                    // dragging across the center line flips
                                    // the curve (up-bend becomes down-bend).
                                    let f = f.signum() * f.abs().clamp(0.05, 20.0);
                                    if let Some(nb) = roll.pat.note_bends.get_mut(ci as usize) {
                                        nb.pts = roll
                                            .nb_base
                                            .iter()
                                            .map(|p| crate::midipat::NBPt {
                                                t: p.t,
                                                cents: (p.cents * f).clamp(
                                                    -crate::midipat::NB_MAX_CENTS,
                                                    crate::midipat::NB_MAX_CENTS,
                                                ),
                                                // v264: the shape rides along —
                                                // warp scales AMOUNTS, never TYPE.
                                                c: p.c,
                                            })
                                            .collect();
                                        edited = true;
                                    }
                                }
                            }
                        }
                        if let Some(e) = echo {
                            self.status = e;
                        }
                        if edited {
                            roll.pat.bake_bends();
                            roll.changed = true;
                        }
                    }
                    RollGesture::BendEP { idx, end } => {
                        roll.pat.wheel_to_glides();
                        if let Some(g) = roll.pat.bend_segs.get_mut(idx) {
                            let t = tick_of(snap(sec_at(pt.x)));
                            let v = st_at(pt.y);
                            if end == 0 {
                                g.t0 = t.min(g.t1.saturating_sub(1));
                                g.v0 = v;
                            } else {
                                g.t1 = t.max(g.t0 + 1);
                                g.v1 = v;
                            }
                            roll.pat.bake_bends();
                            roll.changed = true;
                        }
                    }
                    RollGesture::BendCurve { idx } => {
                        roll.pat.wheel_to_glides();
                        if let Some(g) = roll.pat.bend_segs.get_mut(idx) {
                            g.curve =
                                ((bend_c - pt.y) / bend_amp * 100.0).clamp(-100.0, 100.0);
                            roll.pat.bake_bends();
                            roll.changed = true;
                        }
                    }
                    RollGesture::VelCurve => {
                        // v382: sample the pointer in the time/value
                        // domain; a same-x move only updates the last
                        // sample's height (the NbDraw rule).
                        let sec = sec_at(pt.x.clamp(grid_x0, rect.max.x - SB));
                        let v = vel_f(pt.y);
                        let live = &mut roll.vel_live;
                        match live.last_mut() {
                            Some(lp) if (sec - lp.0).abs() < 1e-6 => lp.1 = v,
                            _ => live.push((sec, v)),
                        }
                        self.status = format!(
                            "velocity curve \u{b7} {} \u{b7} release to set every bar under it",
                            v.round() as u8
                        );
                    }
                    RollGesture::VelDrag { idx } => {
                        let v = vel_at_y(pt.y);
                        if roll.sel_notes.contains(&idx) {
                            let group: Vec<usize> = roll.sel_notes.clone();
                            for s in group {
                                if let Some(n) = roll.pat.notes.get_mut(s) {
                                    n.vel = v;
                                }
                            }
                        }
                        if let Some(n) = roll.pat.notes.get_mut(idx) {
                            n.vel = v;
                        }
                        roll.changed = true;
                    }
                    // v271 (t_e1e33b3c): live view-window resize — the
                    // track-separator signed-delta law (drag up = taller).
                    // The clamps live in set_vel_lane_h and the frame read
                    // re-clamps, so the v127 law rides the new height from
                    // the next frame on (the sibling's height-resize
                    // semantics drop onto this same mechanism).
                    RollGesture::VelLaneResize { h0, y0 } => {
                        self.set_vel_lane_h(h0 + (y0 - pt.y));
                    }
                    RollGesture::Marquee { .. } => {} // painted live
                    RollGesture::Seek => {
                        // v296: x only — the scrub keeps tracking when the
                        // pointer leaves the band vertically.
                        let sec = sec_at(pt.x.clamp(grid_x0, rect.max.x - SB));
                        let tk = tick_of(snap(sec)).min(roll.pat.len_ticks);
                        if tk != roll.start_tick {
                            roll.start_tick = tk;
                            self.status = format!(
                                "start marker \u{b7} {} \u{b7} release, then preview or SPACE",
                                marker_meter.pos_label(tk)
                            );
                        }
                    }
                    RollGesture::None => {}
                }
            }
            if resp.drag_stopped() {
                // v38 R6: every finished drag commits with a word.
                let was_fresh = matches!(roll.gesture, RollGesture::Move { fresh: true, .. });
                let was_move = matches!(roll.gesture, RollGesture::Move { .. });
                let was_resize = matches!(roll.gesture, RollGesture::Resize { .. });
                let was_vel_resize = matches!(roll.gesture, RollGesture::VelLaneResize { .. });
                let was_seek = matches!(roll.gesture, RollGesture::Seek);
                if was_seek {
                    // v296: a mid-play scrub re-seeks the voice ONCE, on release
                    // (an offline re-render per drag frame would stutter).
                    if self.preview_running() && !self.key_held() {
                        *preview = true;
                    }
                } else if let RollGesture::Marquee { from } = roll.gesture {
                    let box_r = egui::Rect::from_two_pos(from, pt);
                    let hits: Vec<usize> = roll
                        .pat
                        .notes
                        .iter()
                        .enumerate()
                        .filter(|(_, n)| {
                            let x0 = x_of(t_of(n.start));
                            let x1 = x_of(t_of(n.start + n.len.max(1)));
                            let y0 = y_of(n.note as i32);
                            let yr = egui::Rect::from_min_max(
                                egui::pos2(x0.min(x1), y0),
                                egui::pos2(x0.max(x1), y0 + roll.row_h),
                            );
                            box_r.intersects(yr)
                        })
                        .map(|(i, _)| i)
                        .collect();
                    roll.sel_notes = hits;
                    self.status = format!("selected {} note(s) by box", roll.sel_notes.len());
                } else if let RollGesture::Paint { row, vlo, vhi, n } = roll.gesture {
                    // v386: the release frame's final pointer position still
                    // extends the stroke; the history observer commits the
                    // whole stroke as ONE entry once the button is up.
                    let mut total = n;
                    if mods.shift {
                        let x = pt.x.clamp(grid_x0, rect.max.x - SB);
                        let k = ((sec_at(x) / paint_step_sec).floor() as i64).max(0);
                        let (mut lo, mut hi) = (vlo, vhi);
                        let tos = |st: i64| tick_of(st as f64 * paint_step_sec);
                        let laid = roll_paint_extend(
                            &mut roll.pat,
                            row,
                            roll.new_vel,
                            &mut lo,
                            &mut hi,
                            k,
                            &tos,
                        );
                        total += laid;
                        if laid > 0 {
                            roll.changed = true;
                            *placed = Some((row, roll.new_vel));
                        }
                    }
                    // v1005: ONE builder, shared with the watchdog's
                    // dead-gesture path — a click and a drag report the
                    // same line.
                    self.status = paint_result_echo(&self.short_keys, total);
                } else if let RollGesture::Sweep { from, prev, live, n, g } = roll.gesture {
                    // v386: final segment to the release point, then ONE
                    // result line. A never-live sweep (no drag) deletes
                    // nothing here — the click path owns that.
                    let (mut dn, mut dg) = (n, g);
                    if mods.shift || roll.tool == Some(RollTool::Erase) {
                        let (a, b) = sweep_step(
                            &mut roll.pat,
                            &mut roll.sel_notes,
                            &mut roll.sel_bend,
                            &mut roll.sel_nb_pt,
                            &mut roll.nb_pts,
                            if live { prev } else { from },
                            pt,
                        );
                        dn += a;
                        dg += b;
                        if a + b > 0 {
                            roll.changed = true;
                        }
                    }
                    // v1005: ONE builder, shared with the watchdog's
                    // dead-gesture path.
                    self.status = sweep_result_echo(&self.short_keys, dn, dg);
                } else if matches!(roll.gesture, RollGesture::VelCurve) {
                    // v382: commit the stroke — every eligible bar's value
                    // := the curve at its MIDPOINT, in ONE mutation (the
                    // history observer commits one entry once the button
                    // is up).
                    let live = std::mem::take(&mut roll.vel_live);
                    let sel = roll.sel_notes.clone();
                    let (n, under) = apply_vel_curve(&mut roll.pat, &sel, &live, sec_per_beat);
                    if n > 0 {
                        roll.changed = true;
                    }
                    // v1005: ONE builder, shared with the watchdog's
                    // dead-gesture path (the zero case = no bars set).
                    self.status = vel_curve_result_echo(&self.short_keys, n, under);
                } else if let RollGesture::NbDraw { idx } = roll.gesture {
                    // Fit the freehand stroke in the selected draw mode, replace just
                    // the part of the curve under it, then bake and re-audition.
                    let mut live = std::mem::take(&mut roll.nb_live);
                    'draw: {
                        let Some(&src) = roll.pat.notes.get(idx) else { break 'draw };
                        let srcrow = src.note as i32;
                        // Use the same topmost note hit test as hover,
                        // selection and Z-press: time overlap alone does
                        // not make a note a landing target. A hit on
                        // another note snaps to its pitch; an empty row
                        // (or a hit back on the source note) keeps the
                        // pointer's cents.
                        let land = if note_area.contains(pt) {
                            note_hit(&roll.pat.notes, &roll.pat.note_bends, pt)
                                .filter(|&(target, _, _)| target != idx)
                        } else {
                            None
                        };
                        pitch_stroke::extend(&mut live, nb_t(&src, pt.x), c_at_y(srcrow, pt.y));
                        let land = land.map(|(target, _, _)| {
                            (roll.pat.notes[target].note as i32 - srcrow) as f32 * 100.0
                        });
                        let cur = src.bend.map(|c| c as usize);
                        let old = cur.and_then(|c| roll.pat.note_bends.get(c));
                        let simple = self.nb_draw_mode == 1;
                        let (nb, fit_err, end_c) = match pitch_stroke::redraw(old, &live, land, simple, px_per_cent) {
                            Ok(done) => done,
                            Err(why) => {
                                self.status = why.into();
                                break 'draw;
                            }
                        };
                        let npts = nb.pts.len();
                        // Another note may hold the same curve: it keeps the old one.
                        let own = cur.filter(|&c| {
                            c < roll.pat.note_bends.len()
                                && roll.pat.notes.iter().filter(|n| n.bend == Some(c as u32)).count() == 1
                        });
                        match own {
                            Some(ci) => roll.pat.note_bends[ci] = nb,
                            None => {
                                roll.pat.note_bends.push(nb);
                                roll.pat.notes[idx].bend =
                                    Some((roll.pat.note_bends.len() - 1) as u32);
                            }
                        }
                        roll.pat.bake_bends();
                        roll.changed = true;
                        *preview = true;
                        // v268: the commit echo answers the mode — SIMPLE
                        // says "1 segment", CONTINUOUS carries the honest
                        // fit deviation (only when it actually deviates).
                        // The tune.rs home stays ONE call site per the v168
                        // audit law: the label is computed once, both mode
                        // branches consume it.
                        let end_label = crate::tune::label_pitch_text_live(srcrow, end_c);
                        *curve_echo = Some(if self.nb_draw_mode == 1 {
                            format!(
                                "pitch curve on {} \u{b7} simple: 1 segment \u{b7} ends {end_c:+.0} cents ({end_label}) \u{b7} drag the dot to edit",
                                note_name(roll.pat.notes[idx].note)
                            )
                        } else {
                            let fit_note = if fit_err >= 0.05 {
                                format!(" \u{b7} fit \u{b1}{:.1} c", fit_err)
                            } else {
                                String::new()
                            };
                            format!(
                                "pitch curve on {} \u{b7} {npts} pts{fit_note} \u{b7} ends {end_c:+.0} cents ({end_label}) \u{b7} drag a dot to edit",
                                note_name(roll.pat.notes[idx].note)
                            )
                        });
                    }
                } else if let RollGesture::NbPt { idx, pi } = roll.gesture {
                    // v105: a committed point edit answers with its values
                    // and re-hears the curve (auto-audition).
                    let ci = roll.pat.notes.get(idx).and_then(|n| n.bend);
                    if let Some(ci) = ci {
                        let echo = roll
                            .pat
                            .note_bends
                            .get(ci as usize)
                            .and_then(|nb| nb.pts.get(pi).copied());
                        if let Some(nb) = roll.pat.note_bends.get_mut(ci as usize) {
                            nb.sanitize();
                        }
                        roll.pat.bake_bends();
                        roll.changed = true;
                        *preview = true;
                        if let Some(p0) = echo {
                            let (t, c) = (p0.t, p0.cents);
                            let row = roll.pat.notes.get(idx).map(|n| n.note as i32);
                            *curve_echo = Some(match row {
                                Some(row) => format!(
                                    "curve point \u{b7} t {t:.2} at {c:+.0} cents ({})",
                                    crate::tune::label_pitch_text_live(row, c)
                                ),
                                None =>
                                    format!("curve point \u{b7} t {t:.2} at {c:+.0} cents"),
                            });
                        }
                    }
                } else if let RollGesture::NbWarp { idx, .. } = roll.gesture {
                    // v105: warp done — drop the snapshot, echo the result.
                    roll.nb_base.clear();
                    let ci = roll.pat.notes.get(idx).and_then(|n| n.bend);
                    if let Some(ci) = ci {
                        let end_c = roll
                            .pat
                            .note_bends
                            .get(ci as usize)
                            .and_then(|nb| nb.pts.last())
                            .map(|p| p.cents);
                        roll.pat.bake_bends();
                        roll.changed = true;
                        *preview = true;
                        if let Some(c) = end_c {
                            let row = roll.pat.notes.get(idx).map(|n| n.note as i32);
                            *curve_echo = Some(match row {
                                Some(row) => format!(
                                    "curve warped \u{b7} ends {c:+.0} cents ({})",
                                    crate::tune::label_pitch_text_live(row, c)
                                ),
                                None => format!("curve warped \u{b7} ends {c:+.0} cents"),
                            });
                        }
                    }
                } else if was_move && roll.changed {
                    if let RollGesture::Move { idx, off, base, fresh: true } = roll.gesture {
                        if let (Some(n), Some(_)) = (roll.pat.notes.get(idx), drawn_len(base, off)) {
                            self.roll_note_ticks = Some(n.len.min(crate::midipat::MAX_NOTE_TICKS));
                            self.save_config();
                        }
                    }
                    // v308: the dropped notes win same-pitch ties.
                    let newest = roll.sel_notes.clone();
                    let adj = roll_fix_overlaps(&mut roll.pat, &mut roll.sel_notes, &mut roll.sel_nb_pt, &mut roll.nb_pts, &mut roll.drag_notes, &mut roll.changed, &newest);
                    self.status = if was_fresh {
                        "note placed \u{b7} move onto it, then wheel to trim velocity".into()
                    } else {
                        format!("moved {} note(s)", roll.sel_notes.len().max(1))
                    };
                    if !adj.is_empty() {
                        self.status.push_str(&format!(" \u{b7} {adj}"));
                    }
                } else if was_resize && roll.changed {
                    let mut resized = 0;
                    if let RollGesture::Resize { idx, .. } = roll.gesture {
                        let was = roll.drag_notes.iter().find(|(i, _)| *i == idx).map(|(_, n)| n.len);
                        if let (Some(was), Some(n)) = (was, roll.pat.notes.get(idx)) {
                            if n.len != was {
                                resized = roll.drag_notes.len();
                                self.roll_note_ticks = Some(n.len.min(crate::midipat::MAX_NOTE_TICKS));
                                self.save_config();
                            }
                        }
                    }
                    let newest = roll.sel_notes.clone();
                    let adj = roll_fix_overlaps(&mut roll.pat, &mut roll.sel_notes, &mut roll.sel_nb_pt, &mut roll.nb_pts, &mut roll.drag_notes, &mut roll.changed, &newest);
                    self.status = match resized {
                        0 => "note length unchanged \u{b7} drag the yellow caps".into(),
                        1 => "note length changed \u{b7} drag the yellow caps".into(),
                        n => format!("{n} note lengths changed \u{b7} drag the yellow caps"),
                    };
                    if !adj.is_empty() {
                        self.status.push_str(&format!(" \u{b7} {adj}"));
                    }
                } else if was_vel_resize {
                    // v271: the track idiom's commit — the new number in
                    // the status echo + the persist (t_66272336 lesson:
                    // the EXACT user geometry survives reload).
                    self.save_config();
                    let h = self.vel_lane_h as i32;
                    self.status = format!("velocity view \u{b7} {h} px");
                }
                roll.gesture = RollGesture::None;
                roll.drag_notes.clear();
                // NOTE: the pattern is NOT re-sorted here — sorting
                // would invalidate every selection index. Sorting
                // happens at save (SMF write) only.
            }
            // v1690: double-click on a note adds a point to its pitch curve.
            // It runs on the release, so press-and-drag still moves the note.
            // egui counts a triple when another click came just before.
            if resp.double_clicked() || resp.triple_clicked() {
                if let Some((idx, true)) = roll.note_press.take() {
                    // The same pixel column is the same time.
                    let (t, same) = roll.pat.notes.get(idx).map_or((0.0, 1.0), |n| {
                        let (s0, dur) = (t_of(n.start), t_of(n.len.max(1)).max(1e-6));
                        let (x0, x1) = note_x_span(s0, dur);
                        (((sec_at(pt.x) - s0) / dur) as f32, 0.5 / (x1 - x0))
                    });
                    let echo = match roll_add_curve_point(&mut roll.pat, idx, t, same) {
                        Ok(pi) => {
                            // The dots painted this frame lack the new one.
                            roll.nb_pts.clear();
                            roll.sel_nb_pt = Some((idx, pi));
                            if !roll.sel_notes.contains(&idx) {
                                roll.sel_notes = vec![idx];
                            }
                            roll.changed = true;
                            let n = roll.pat.notes[idx];
                            let cents = n
                                .bend
                                .and_then(|c| roll.pat.note_bends.get(c as usize))
                                .map_or(0.0, |nb| nb.pts[pi].cents);
                            format!(
                                "added a curve point on {} \u{b7} {cents:+.0} cents \u{b7} drag it to bend",
                                note_name(n.note)
                            )
                        }
                        Err(why) => format!("no curve point added \u{b7} {why}"),
                    };
                    // A click that fits in one frame still has its audition
                    // line to come; `curve_echo` keeps both.
                    if audition.is_some() {
                        *curve_echo = Some(echo);
                    } else {
                        self.status = echo;
                    }
                }
            }
            // v46: PRESS (not click) starts a piano-key hold — the note
            // sustains while the button stays down; the release watchdog
            // in `roll_pass` ends it. v1630: a press and release landing in
            // one frame is a click too.
            let strip_press = ui
                .ctx()
                .input(|i| i.pointer.button_pressed(egui::PointerButton::Primary));
            if pt.x >= rect.min.x
                && pt.x < grid_x0
                && pt.y >= grid_top
                && pt.y <= grid_bot
                && strip_press
            {
                *audition = Some((row_at(pt.y).clamp(0, 127) as u8, 100));
            }
        }
        if let Some(ic) = hover_icon {
            ui.ctx().set_cursor_icon(ic);
            let aim = ic == egui::CursorIcon::Crosshair;
            if ic == ROLL_PAINT_CURSOR {
                self.tool_cursor = Some(crate::kit::ToolCursor::RollPaint);
            } else if ic == ROLL_SWEEP_CURSOR && roll.tool == Some(RollTool::Erase) {
                self.tool_cursor = Some(crate::kit::ToolCursor::RollErase);
            } else if aim
                && (matches!(roll.gesture, RollGesture::VelCurve)
                    || vel_curve_now && hover.is_some_and(in_vel))
            {
                self.tool_cursor = Some(crate::kit::ToolCursor::VelCurve);
            } else if aim
                && pitch_tool
                && (matches!(roll.gesture, RollGesture::NbDraw { .. } | RollGesture::NbWarp { .. })
                    || hover.is_some_and(|p| {
                        z_note_hit(&roll.pat.notes, &roll.pat.note_bends, p).is_some()
                    }))
            {
                self.tool_cursor = Some(crate::kit::ToolCursor::PitchCurve);
            } else if aim
                && select_tool
                && (matches!(roll.gesture, RollGesture::Marquee { .. })
                    || !z_down
                        && matches!(roll.gesture, RollGesture::None)
                        && hover.is_some_and(rmb_surface))
            {
                self.tool_cursor = Some(crate::kit::ToolCursor::RollSelect);
            }
        }
        // v55 (S2): decide the RMB menu's target NOW — the geometry
        // closures used here borrow what the scrollbar/zoom widgets below
        // mutate, so this must precede them. The result is an owned enum;
        // the menu itself attaches at the function's end.
        let rmb_hit = roll.menu_anchor.filter(|p| in_grid(*p)).map(|p| {
            if in_bend(p) {
                match bend_hit_at(&roll.pat.strip_segs(), p) {
                    Some((gi, _)) => RollRmbHit::Glide(gi),
                    None => RollRmbHit::Empty,
                }
            } else {
                match note_hit(&roll.pat.notes, &roll.pat.note_bends, p) {
                    Some((ni, _, _)) => RollRmbHit::Note(ni),
                    None => RollRmbHit::Empty,
                }
            }
        });

        // ================= scrollbars =================
        // Content extents → thumb sizes. Manual because the canvas
        // is a painted rect, not a ScrollArea.
        let content_w =
            (roll.pat.len_ticks as f64 / PPQ as f64 * roll.px_per_beat as f64).max(view_w as f64);
        let hbar = egui::Rect::from_min_max(
            egui::pos2(grid_x0, rect.max.y - SB),
            egui::pos2(rect.max.x - SB, rect.max.y),
        );
        let vbar = egui::Rect::from_min_max(
            egui::pos2(rect.max.x - SB, rect.min.y),
            egui::pos2(rect.max.x, rect.max.y - SB),
        );
        let h_max_px = (content_w - view_w as f64).max(0.0);
        let area_hover = ui.rect_contains_pointer(rect);
        // Each canvas bar owns only its axis and only while that axis overflows.
        // The pitch axis remains bottom-anchored; the kit just paints its thumb.
        if h_max_px > 0.0 && hbar.width() >= 24.0 {
            let thumb_w = (view_w as f64 / content_w * view_w as f64)
                .clamp(24.0, hbar.width() as f64) as f32;
            let hx = hbar.min.x + (roll.scroll_sec * px_per_sec / h_max_px) as f32 * (hbar.width() - thumb_w);
            let resp = ui.interact(hbar, egui::Id::new("roll_hsb"), Sense::drag());
            crate::kit::paint_floating_scrollbar(
                ui, resp.id, &painter, hbar, 0, hx..hx + thumb_w,
                resp.hovered() || resp.dragged(), area_hover,
            );
            if let Some(hp) = resp.interact_pointer_pos().filter(|_| {
                (resp.dragged_by(egui::PointerButton::Primary) || resp.clicked()) && hbar.width() > thumb_w
            }) {
                let r = ((hp.x - hbar.min.x - thumb_w / 2.0) / (hbar.width() - thumb_w)).clamp(0.0, 1.0);
                roll.scroll_sec = r as f64 * h_max_px / px_per_sec;
            }
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
        }
        if v_max > 0.0 && vbar.height() >= 24.0 {
            let thumb_h = (view_h / (128.0 * roll.row_h) * view_h).clamp(24.0, vbar.height());
            let frac = (roll.vscroll_px / v_max).clamp(0.0, 1.0);
            let vy = vbar.max.y - thumb_h - frac * (vbar.height() - thumb_h);
            let resp = ui.interact(vbar, egui::Id::new("roll_vsb"), Sense::drag());
            crate::kit::paint_floating_scrollbar(
                ui, resp.id, &painter, vbar, 1, vy..vy + thumb_h,
                resp.hovered() || resp.dragged(), area_hover,
            );
            if let Some(hp) = resp.interact_pointer_pos().filter(|_| {
                (resp.dragged_by(egui::PointerButton::Primary) || resp.clicked()) && vbar.height() > thumb_h
            }) {
                let r = ((vbar.max.y - hp.y - thumb_h / 2.0) / (vbar.height() - thumb_h)).clamp(0.0, 1.0);
                roll.vscroll_px = r * v_max;
            }
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
            }
        }

        ui.separator();
        ui.horizontal(|ui| {
                    // v582 (card t_0346d1f4, UI sweep roll-align): the three
                    // slider groups tile on ONE pitch - each sits in a cell as wide
                    // as the widest group (rail + value box + the longest label),
                    // so rails, value boxes and labels land in the same columns
                    // (was: each group as wide as its own label = 180.7 / 225.5 px
                    // pitch). Derived from the live spacing + font, no new const.
                    let cell_w = {
                        let sp = ui.spacing();
                        let font = egui::TextStyle::Body.resolve(ui.style());
                        let lab = ["vel", "zoom time", "zoom rows"]
                            .iter()
                            .map(|t| ui.painter().layout_no_wrap(t.to_string(), font.clone(), egui::Color32::WHITE).size().x)
                            .fold(0.0f32, f32::max);
                        sp.slider_width + sp.interact_size.x + 2.0 * sp.item_spacing.x + lab
                    };
                    let cell_h = ui.spacing().interact_size.y;
                    let cell = |ui: &mut egui::Ui, add: &mut dyn FnMut(&mut egui::Ui)| {
                        ui.allocate_ui_with_layout(
                            egui::vec2(cell_w, cell_h),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.set_min_size(egui::vec2(cell_w, cell_h));
                                add(ui);
                            },
                        );
                    };
                    let bv0 = roll.new_vel;
                    cell(ui, &mut |ui| {
                        let rs = ui
                            .add(Slider::new(&mut roll.new_vel, 1..=127).text("vel"))
                            .on_hover_text("Velocity of newly drawn notes");
                        let _ = p_changed(&rs, bv0, &mut roll.new_vel);
                    });
                    // The old "px/beat"/"row px" units were engineering
                    // labels, not what the sliders do: they are the two
                    // zoom controls (user complaint: "mislabeled").
                    let bz0 = roll.px_per_beat;
                    cell(ui, &mut |ui| {
                        let rz = ui.add(
                            Slider::new(&mut roll.px_per_beat, ROLL_TIME_ZOOM).text("zoom time"),
                        )
                        .on_hover_text("Horizontal zoom (pixels per beat) \u{b7} ctrl+wheel over the grid does this too");
                        let _ = p_changed(&rz, bz0, &mut roll.px_per_beat);
                    });
                    let br0 = roll.row_h;
                    cell(ui, &mut |ui| {
                        let rr = ui.add(
                            Slider::new(&mut roll.row_h, ROLL_ROW_ZOOM).text("zoom rows"),
                        )
                        .on_hover_text("Vertical zoom (pixels per semitone row) \u{b7} alt+wheel over the grid does this too");
                        let _ = p_changed(&rr, br0, &mut roll.row_h);
                    });
                    // v463 (card t_bc486faa): the hint TRUNCATES in flow (full text
                    // stays in the hover) - at 827 px wide it ran 90 px past the
                    // window's right edge at the default size.
                    crate::kit::caption(
                        ui,
                        "drag empty = draw \u{b7} drag note = move \u{b7} yellow caps = resize \u{b7} Ctrl+drag = box select \u{b7} Shift+drag = paint a row of notes \u{b7} right-click = menu \u{b7} Shift+RMB (drag) = sweep delete \u{b7} Z+drag in the velocity lane = curve",
                        true,
                    )
                    .on_hover_text(format!(
                        "Shift+drag PAINTS a line of notes along the row you pressed (one per snap step) \
                         \u{b7} Shift+right-DRAG sweeps every note the pointer crosses away (plus any glides it crosses in the legacy glide lane) \
                         \u{b7} Ctrl+click / Ctrl+drag selects (Shift no longer does){}",
                        echo_key(&self.short_keys, MidiAction::Undo, "undoes a whole stroke")
                    ));
                });
        // v55 (S2): the piano-roll right-click menu. The anchor clears
        // with the menu (grid v20 R4 pattern verbatim); egui opens the
        // menu itself on the plain secondary click on this response.
        if !resp.secondary_clicked() && !resp.context_menu_opened() && roll.menu_anchor.is_some()
        {
            roll.menu_anchor = None;
        }
        let mut defer_clip = 0u8;
        let clip_n = self.roll_clip.as_ref().map_or(0, |v| v.len());
        if !dot_rmb {
            resp.context_menu(crate::kit::scrolled(|ui| {
                roll_rmb_menu(ui, roll, &mut self.status, rmb_hit, clip_n, &self.short_keys, &mut defer_clip)
            }));
        }
        // v64 (S10): the menu's clipboard rows requested an op it cannot
        // perform itself (the note clipboard and the playhead live on the
        // App) — run it now that the closure dropped its borrows.
        match defer_clip {
            1 => self.roll_copy_notes(roll),
            4 => self.roll_cut_notes(roll),
            8 => self.roll_duplicate_notes(roll),
            2 => self.roll_paste_notes(roll, roll.playhead_tick),
            _ => {}
        }

    }
}
