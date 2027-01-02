//! The drum machine's step surface: one row per kit pad, one column per step,
//! and the pad controls it shares with the kit in the SYNTHS window (v3940).
//! `App::drum_win_body` in `ui.rs` owns the config row, commit and saving.

use super::*;

impl DrumMachine {
    /// v3870: one clock drives both the outline and the hit. Integrate elapsed
    /// time so a tempo edit doesn't rescale the part already played. A repeated
    /// pass adds no time; a late frame lands once, even a whole bar later.
    pub(super) fn advance_preview(&mut self, now: f64, steps_per_second: f64) -> bool {
        if !self.playing {
            return false;
        }
        let elapsed = (now - self.step_time).max(0.0);
        self.step_time = now;
        if self.last_step == usize::MAX {
            self.last_step = 0;
            self.step_fraction = 0.0;
            return true;
        }
        self.step_fraction += elapsed * steps_per_second;
        let crossed = self.step_fraction as usize;
        self.step_fraction = self.step_fraction.fract();
        self.last_step = (self.last_step + crossed % self.steps) % self.steps;
        crossed > 0
    }
}

impl App {
    pub(super) fn stop_drum_preview(&mut self) {
        if self.drum.playing {
            self.drum.playing = false;
            self.drum.last_step = usize::MAX;
            self.backend.cmd(Cmd::PreviewStop { id: Some(crate::audio::PREVIEW_DRUMS) });
        }
    }

    /// v3640 (card t_19cbab97): paint the grid and apply its edits; `cur` is
    /// the playing step. Returns true when the pattern changed.
    ///
    /// Hits wear the piano roll's velocity-lane look: a bar on the lane bed,
    /// its height the velocity. Channel names keep their place at the left
    /// edge while wide patterns scroll, unless the window is too narrow.
    pub(super) fn drum_grid(&mut self, ui: &mut egui::Ui, pads: &[DrumPad], cur: usize) -> bool {
        // v178 (TS-023): the empty cells' palette, homed at its painter.
        const COL_PAD_DOWN: egui::Color32 = egui::Color32::from_gray(74);
        const COL_PAD_STEP: egui::Color32 = egui::Color32::from_gray(56);
        let mut dirty = false;
        let steps = self.drum.steps;
        // v30-batch-2: a beat is `sub` steps, never a hardcoded 4.
        let sub = self.drum.sub.max(1) as usize;
        let trk = self.drum.track.min(self.n_tracks.saturating_sub(1));
        let (gap, beat_gap) = (2.0, 4.0);
        let head_w = INSTR_NAME_W + INSTR_PLAY_W + 2.0 * INSTR_KILL_W + 3.0 * gap + beat_gap;
        let gaps = gap * (steps - 1) as f32 + beat_gap * ((steps - 1) / sub) as f32;
        // A toolbar wider than the window must not stretch the steps with it.
        let clip = ui.clip_rect();
        let avail = ui.available_width().min(clip.width());
        let cell_w = ((avail - head_w - gaps) / steps as f32).floor().clamp(INSTR_STEP_W, 2.0 * INSTR_ROW_H);
        let ruler_h = crate::kit::RULER_NUM_PX + 4.0;
        let pitch = INSTR_ROW_H + 3.0;
        let (area, _) = ui.allocate_exact_size(
            egui::vec2(head_w + cell_w * steps as f32 + gaps, ruler_h + pitch * pads.len() as f32),
            egui::Sense::hover(),
        );
        let head_x = if clip.width() >= 2.0 * head_w { area.left().max(clip.left()) } else { area.left() };
        let row_y = |p: usize| area.top() + ruler_h + pitch * p as f32;
        let cell_rect = |p: usize, s: usize| {
            let x = area.left() + head_w + (cell_w + gap) * s as f32 + beat_gap * (s / sub) as f32;
            egui::Rect::from_min_size(egui::pos2(x, row_y(p)), egui::vec2(cell_w, INSTR_ROW_H))
        };
        let mut head = ui.new_child(egui::UiBuilder::new().id_salt("drum_heads").max_rect(area));
        // Scrolled steps end where the names begin, for paint and pointer alike.
        let mut cells = ui.new_child(egui::UiBuilder::new().id_salt("drum_cells").max_rect(area));
        let mut steps_clip = clip;
        steps_clip.min.x = clip.left().max(head_x + head_w - gap);
        cells.set_clip_rect(steps_clip);

        for s in (0..steps).step_by(sub) {
            cells.painter().text(
                egui::pos2(cell_rect(0, s).left(), area.top()),
                egui::Align2::LEFT_TOP,
                s / sub + 1,
                egui::FontId::proportional(crate::kit::RULER_NUM_PX),
                crate::kit::legible(ui.visuals(), crate::kit::RULER_NUM),
            );
        }
        for (p, pad) in pads.iter().enumerate() {
            let at = |x: f32, size: egui::Vec2| egui::Rect::from_min_size(egui::pos2(head_x + x, row_y(p)), size);
            let mut edited = pad.clone();
            let mut changed = false;
            let mut slot = |salt: &str, rect: egui::Rect| {
                head.new_child(
                    egui::UiBuilder::new()
                        .id_salt((salt, p))
                        .max_rect(rect)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                )
            };
            // v3940: the name opens the pad. The sound list, the velocity and
            // the name don't fit beside 16 steps in a narrow dock.
            let name = at(0.0, egui::vec2(INSTR_NAME_W, INSTR_ROW_H));
            // The empty right text holds the name at the left edge.
            let nresp = slot("name", name).add(
                egui::Button::new(crate::kit::chip(pad.name.clone())).right_text("").truncate().min_size(name.size()),
            );
            egui::Popup::menu(&nresp)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(crate::kit::scrolled(|ui| {
                    crate::kit::caption(ui, format!("pad {}", p + 1), false);
                    ui.horizontal(|ui| {
                        changed |= self.pad_name_box(ui, &mut edited);
                        changed |= self.pad_velocity(ui, &mut edited);
                    });
                    let sounds = self.pad_sounds();
                    let picked = crate::kit::searchable(|ui, find| self.pad_sound_rows(ui, find, &sounds, &mut edited, p))(ui);
                    if picked {
                        changed = true;
                        ui.close();
                    }
                }));
            let sound = if pad.asset_path.is_empty() { "no sound".into() } else { sample_stem_label(&pad.asset_path) };
            nresp.on_hover_text(format!(
                "pad {} \u{201c}{}\u{201d} \u{b7} {sound} \u{b7} velocity {}{}\nclick to change its name, velocity or sound",
                p + 1,
                pad.name,
                pad.vel,
                if pad.muted { " \u{b7} muted" } else { "" },
            ));
            let play = at(INSTR_NAME_W + gap, egui::vec2(INSTR_PLAY_W, INSTR_ROW_H));
            self.pad_preview(&mut slot("play", play), trk, p);
            let mute = at(INSTR_NAME_W + INSTR_PLAY_W + 2.0 * gap, egui::vec2(INSTR_KILL_W, INSTR_ROW_H));
            changed |= self.pad_mute(&mut slot("mute", mute), &mut edited, p);
            if changed {
                self.kit_mut(trk)[p] = edited;
                dirty = true;
            }
            let kill = at(INSTR_NAME_W + INSTR_PLAY_W + INSTR_KILL_W + 3.0 * gap, egui::vec2(INSTR_KILL_W, INSTR_ROW_H));
            if head
                .put(kill, egui::Button::new(crate::kit::chip("x")).min_size(kill.size()))
                .on_hover_text("Clear this pad's row")
                .clicked()
            {
                dirty |= self.drum_edit(|g| g[p].fill(0));
                // v178 (TS-023): a whole row emptying at once is a
                // big invisible change — name the pad.
                self.status = format!("drums: cleared pad \u{201c}{}\u{201d}'s row", pad.name);
            }
            for s in 0..steps {
                let rect = cell_rect(p, s);
                let v = self.drum.grid[p][s];
                let label = format!("pad {} step {} \u{2014} vel {v} (click toggles, drag paints or erases, right-drag erases, wheel sets velocity)", p + 1, s + 1);
                let resp = cells.interact(rect, cells.id().with((p, s)), egui::Sense::click_and_drag());
                resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, v > 0, &label));
                let painter = cells.painter();
                let fill = if v > 0 {
                    COL_VEL_LANE
                } else if !ui.visuals().dark_mode {
                    // v314: dark visuals keep the frozen palette
                    // byte-for-byte; light visuals follow the window.
                    drum_step_light_fill(ui.visuals(), s % sub == 0)
                } else if s % sub == 0 {
                    COL_PAD_DOWN
                } else {
                    COL_PAD_STEP
                };
                painter.rect_filled(rect, 2.0, fill);
                if v > 0 {
                    let bed = rect.shrink(1.0);
                    let top = bed.bottom() - (bed.height() * f32::from(v.min(127)) / 127.0).max(2.0);
                    painter.rect_filled(egui::Rect::from_min_max(egui::pos2(bed.left(), top), bed.max), 1.0, COL_VEL_BAR);
                    painter.hline(bed.x_range(), top + 0.5, egui::Stroke::new(1.0, COL_VEL_EDGE));
                }
                // While a button is held egui hovers only the step it went down on.
                let hot = if self.drum_stroke.is_some() {
                    cells.rect_contains_pointer(rect)
                } else {
                    resp.hovered() || resp.has_focus()
                };
                if hot {
                    painter.rect_stroke(rect, 2.0, ui.visuals().widgets.hovered.fg_stroke, egui::StrokeKind::Inside);
                }
                let resp = resp.on_hover_text(label);
                self.drum_probe.push((p, s, rect));
                if resp.hovered() {
                    self.del_hover = Some(DelHover::DrumStep(p, s));
                }
                dirty |= self.drum_step_input(&resp, p, s, pad);
                if resp.hovered()
                    && wheel_over(ui.ctx(), ui.layer_id(), resp.interact_rect, ui.ctx().pointer_hover_pos())
                {
                    let nv = ui.input_mut(|i| {
                        // v575: modified wheels belong to their own pan/zoom
                        // routes. A horizontal-only wheel also stays with the grid.
                        let bare_vertical = |ev: &egui::Event| matches!(ev,
                            egui::Event::MouseWheel { delta, modifiers, .. }
                                if modifiers.is_none() && delta.y != 0.0);
                        let acc: f32 = i.events.iter().filter(|ev| bare_vertical(ev)).map(|ev| {
                            if let egui::Event::MouseWheel { delta, unit, .. } = ev {
                                delta.y * if *unit == egui::MouseWheelUnit::Line { 24.0 } else { 1.0 }
                            } else {
                                0.0
                            }
                        }).sum();
                        // egui has a single smoothed delta for the batch. If a
                        // separate pan/zoom is present, leave the batch to it.
                        if i.raw.events.iter().any(|ev| matches!(ev,
                            egui::Event::MouseWheel { delta, .. }
                                if *delta != egui::Vec2::ZERO && !bare_vertical(ev)))
                        {
                            return self.drum.grid[p][s];
                        }
                        let current = self.drum.grid[p][s];
                        let d = (acc * 0.35).trunc();
                        let next = (f32::from(current) + d * 8.0).clamp(0.0, 127.0) as u8;
                        if d != 0.0 && (current != 0 || next != 0) {
                            i.events.retain(|ev| !bare_vertical(ev));
                            i.smooth_scroll_delta = egui::Vec2::ZERO;
                            self.drum_wheel_claimed = true;
                        }
                        next
                    });
                    if nv != self.drum.grid[p][s] {
                        self.hold_edit(ui.ctx());
                        dirty |= self.drum_edit(|g| g[p][s] = nv);
                    }
                }
            }
        }
        dirty |= self.drum_stroke_pass(ui.ctx(), pads, steps_clip);
        if cur < steps && !pads.is_empty() {
            cells.painter().rect_stroke(
                cell_rect(0, cur).union(cell_rect(pads.len() - 1, cur)),
                2.0,
                egui::Stroke::new(1.6, crate::kit::legible(ui.visuals(), COL_PLAYHEAD)),
                egui::StrokeKind::Outside,
            );
        }
        dirty
    }

    /// Every sound a pad can play: its path, and the name its list shows.
    pub(super) fn pad_sounds(&self) -> Vec<(String, String)> {
        let audio = self.assets.iter().filter(|a| !a.is_midi() && !a.is_auto());
        audio
            .map(|a| {
                let path = a.path.to_string_lossy().to_string();
                let name = sample_stem_label(&path);
                (path, name)
            })
            .collect()
    }

    /// The pad's rename field. Returns true when the pad changed, like the
    /// controls below.
    pub(super) fn pad_name_box(&mut self, ui: &mut egui::Ui, pad: &mut DrumPad) -> bool {
        ui.add(crate::kit::text_box(&mut pad.name).desired_width(56.0))
            .on_hover_text("pad name \u{b7} rename here (shows in the drum machine's row and in this track's kit)")
            .changed()
    }

    /// The rows of the pad's sound list, inside `kit::searchable`.
    pub(super) fn pad_sound_rows(
        &mut self,
        ui: &mut egui::Ui,
        find: &crate::kit::MenuFilter,
        sounds: &[(String, String)],
        pad: &mut DrumPad,
        p: usize,
    ) -> bool {
        let was = pad.asset_path.clone();
        let mut picked = false;
        if find.shows("(silent)")
            && ui
                .selectable_label(was.is_empty(), "(silent)")
                .on_hover_text("unassign the sample (pad stays silent)")
                .clicked()
        {
            pad.asset_path.clear();
            pad.asset = None;
            picked = true;
            self.status = format!("drum kit: pad {} \u{b7} silent (sample unassigned)", p + 1);
        }
        for (path, nm) in sounds.iter().filter(|(_, nm)| find.shows(nm)) {
            if ui
                .selectable_label(&was == path, nm.as_str())
                .on_hover_text("assign this sample to the pad")
                .clicked()
            {
                pad.asset_path = path.clone();
                pad.asset = None;
                picked = true;
                // v178: a pick on one row of up to 16 is easy to miss.
                self.status = format!("drum kit: pad {} \u{b7} sample \u{201c}{nm}\u{201d}", p + 1);
            }
        }
        picked
    }

    /// The velocity a painted step starts at.
    pub(super) fn pad_velocity(&mut self, ui: &mut egui::Ui, pad: &mut DrumPad) -> bool {
        let before = pad.vel;
        let resp = ui
            .add_sized(
                [crate::kit::KIT_VELOCITY_W, crate::kit::CLIP_SLIDER_H],
                crate::kit::filled_slider(&mut pad.vel, 1..=127),
            )
            .on_hover_text("Default paint velocity");
        p_changed(&resp, before, &mut pad.vel)
    }

    /// v4090 (card t_1c596059): play one pad at its velocity. The button stays
    /// lit while the pad sounds; another click starts it again. This never
    /// touches the pattern or the transport.
    pub(super) fn pad_preview(&mut self, ui: &mut egui::Ui, t: usize, p: usize) {
        let voice = crate::audio::PREVIEW_PADS - (t * DRUM_MAX_PADS + p) as u32;
        let engine = &self.backend.engine;
        let sounding = engine.preview_active() && engine.preview_snapshot().iter().any(|v| v.1 == voice);
        let clicked = ui
            .add(
                egui::Button::new(crate::kit::chip("\u{266a}"))
                    .selected(sounding)
                    .min_size(egui::vec2(INSTR_PLAY_W, INSTR_ROW_H)),
            )
            .on_hover_text("Play this pad at its velocity, without adding a step or starting playback")
            .clicked();
        if !clicked {
            return;
        }
        self.drum_resolve(); // the synth window does not load the kit's sounds
        let pad = &self.kit(t)[p];
        let (asset, vel) = (pad.asset, pad.vel.max(1));
        let sound = sample_stem_label(&pad.asset_path);
        let said = match asset {
            _ if pad.asset_path.is_empty() => format!("{} has no sound", pad.name),
            _ if self.sample_rate == 0 => "wait for the audio engine".into(),
            None => format!("cannot load \u{201c}{sound}\u{201d}"),
            Some(_) => format!("playing \u{201c}{sound}\u{201d} \u{b7} velocity {vel}"),
        };
        self.status = format!("drum kit: pad {} \u{b7} {said}", p + 1);
        if let Some(k) = asset {
            self.audition_impulses(voice, &[(k, vel)]);
        }
    }

    pub(super) fn pad_mute(&mut self, ui: &mut egui::Ui, pad: &mut DrumPad, p: usize) -> bool {
        let clicked = ui
            .add(
                egui::Button::new(crate::kit::chip(if pad.muted { "m" } else { "\u{00b7}" }))
                    .selected(pad.muted)
                    .min_size(egui::vec2(INSTR_KILL_W, INSTR_ROW_H)),
            )
            .on_hover_text("Mute pad")
            .clicked();
        if clicked {
            pad.muted = !pad.muted;
            self.status =
                format!("drum kit: pad {} {} \u{b7} {}", p + 1, if pad.muted { "muted" } else { "unmuted" }, pad.name);
        }
        clicked
    }
}
