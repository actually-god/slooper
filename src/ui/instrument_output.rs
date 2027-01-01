//! Output plots. Every native instrument window reads the pre-mix mono tap of
//! its track (v2710); the drum machine window reads the preview voice (v1279).
use std::sync::{Arc, Weak};

use crate::{audio::Engine, kit, meter, synth};

/// How many synth windows may analyze in one frame.
const SPECTRA_PER_FRAME: usize = 4;

#[derive(Default)]
pub(super) struct InstrumentOutput {
    owner: Option<(usize, Weak<synth::Instance>)>,
    drain: Vec<f32>,
    waveform: Vec<f32>,
    spectrum: Option<meter::MasterMeter>,
    quiet_frames: usize,
    pending_frames: usize,
    /// The window painted its plots since the last settle.
    painted: bool,
    /// It is the turn of other windows to analyze (see `take_turns`).
    wait: bool,
    /// When it last had its turn: a count, higher is later.
    turn: u64,
}

impl InstrumentOutput {
    fn owns(&self, track: usize, instance: &Arc<synth::Instance>) -> bool {
        self.owner.as_ref().is_some_and(|(t, old)| *t == track && old.as_ptr() == Arc::as_ptr(instance))
    }

    fn clear_plots(&mut self) {
        self.wait = false;
        self.spectrum = None;
        self.waveform.clear();
        self.quiet_frames = 0;
        self.pending_frames = 0;
    }

    /// At the end of a frame: did the window paint its plots? The tap stays
    /// open only while it does; a closed or folded window or a hidden tab
    /// drops the old picture.
    pub(super) fn settle(&mut self) -> bool {
        let open = std::mem::take(&mut self.painted);
        if !open {
            self.clear_plots();
        }
        open
    }

    /// v2710: one spectrum costs the GUI about 1 ms, so when many windows have
    /// sound to show they take turns, the one that waited longest first.
    /// Waveforms never wait.
    pub(super) fn take_turns<'a>(windows: impl Iterator<Item = &'a mut Self>) {
        let mut all: Vec<_> = windows.filter(|w| w.spectrum.is_some()).collect();
        all.sort_by_key(|w| (std::cmp::Reverse(w.pending_frames), w.turn));
        let mut turn = all.iter().map(|w| w.turn).max().unwrap_or(0);
        for (n, w) in all.into_iter().enumerate() {
            w.wait = n >= SPECTRA_PER_FRAME;
            if !w.wait {
                turn += 1;
                w.turn = turn;
            }
        }
    }

    #[cfg(test)]
    pub(super) fn spectrum_refreshes(&self) -> u64 {
        self.spectrum.as_ref().map_or(0, |m| m.display_refreshes)
    }

    fn read(&mut self, engine: &Engine, drain: impl FnOnce(&mut Vec<f32>) -> usize) {
        let sr = engine.sample_rate();
        if sr == 0 || self.spectrum.as_ref().is_some_and(|m| m.sr != sr) {
            self.clear_plots();
        }
        if sr == 0 || drain(&mut self.drain) == 0 {
            return;
        }
        for sample in &mut self.drain {
            if !sample.is_finite() {
                *sample = 0.0;
            }
        }
        let audible = self.drain.iter().rposition(|x| x.abs() > 1e-6);
        if let Some(i) = audible {
            self.quiet_frames = self.drain.len() - 1 - i;
        } else if self.spectrum.is_none() {
            return; // clocked idle silence does not allocate or run the FFT
        } else {
            self.quiet_frames += self.drain.len();
            if self.quiet_frames >= meter::FFT_WINDOW {
                self.clear_plots();
                return;
            }
        }

        // Keep the most recent 30 ms even when the UI draws faster than
        // the audio drain. A long drain replaces the whole waveform.
        let len = (sr as usize * 30 / 1000).clamp(2, meter::FFT_WINDOW);
        let recent = &self.drain[self.drain.len().saturating_sub(len)..];
        let discard = (self.waveform.len() + recent.len()).saturating_sub(len);
        self.waveform.drain(..discard);
        self.waveform.extend_from_slice(recent);

        // Use the same analysis and projection as MASTER OUT, without
        // feeding the LUFS or peak meters. This never schedules a repaint.
        let spectrum = self.spectrum.get_or_insert_with(|| meter::MasterMeter::new(sr));
        spectrum.spectrum.push_mono(&self.drain);
        self.pending_frames += self.drain.len();
        let budget = (sr as usize * super::PAINT_MS_ACTIVE as usize / 1000).max(1);
        if self.pending_frames >= budget && !self.wait {
            spectrum.refresh_display(2.5);
            self.pending_frames = 0;
        }
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, engine: &Engine, track: usize, inst: &Arc<synth::Instance>) {
        self.painted = true;
        if !self.owns(track, inst) {
            // Another synth on the same track starts with empty plots.
            engine.restart_synth_output(track);
            self.clear_plots();
            self.owner = Some((track, Arc::downgrade(inst)));
        }
        self.read(engine, |out| engine.drain_synth_output(track, out, meter::FFT_WINDOW));
        self.plots(ui, [
            "Instrument waveform: the latest 30 ms of mono output, before the mixer.",
            "Instrument spectrum: output level (dBFS) by frequency (Hz), before the mixer.",
        ]);
    }

    /// v1279: the same plots for the drum machine, whose hits play through
    /// the preview voice rather than a track instrument.
    pub(super) fn show_preview(&mut self, ui: &mut egui::Ui, engine: &Engine) {
        self.painted = true;
        self.read(engine, |out| engine.drain_preview_output(out, meter::FFT_WINDOW));
        self.plots(ui, [
            "Preview waveform: the latest 30 ms of drum hits and sample auditions, before the master bus.",
            "Preview spectrum: level (dBFS) by frequency (Hz) of drum hits and sample auditions, before the master bus.",
        ]);
    }

    fn plots(&mut self, ui: &mut egui::Ui, [wave_tip, spec_tip]: [&str; 2]) {
        ui.label(kit::section_title("Output waveform / spectrum"));
        let w = ui.available_width();
        let (wave, response) = ui.allocate_exact_size(egui::vec2(w, kit::OUTPUT_WAVE_H), egui::Sense::hover());
        response.on_hover_text(wave_tip);
        if ui.is_rect_visible(wave) {
            paint_waveform(ui, wave, &self.waveform);
        }
        let (spec, response) = ui.allocate_exact_size(egui::vec2(w, kit::OUTPUT_SPECTRUM_H), egui::Sense::hover());
        response.on_hover_text(spec_tip);
        if ui.is_rect_visible(spec) {
            let mut plot = ui.new_child(egui::UiBuilder::new().max_rect(spec));
            plot.shrink_clip_rect(spec);
            super::paint_spectrum(&mut plot, self.spectrum.as_ref(), spec, false);
        }
    }
}

fn paint_waveform(ui: &egui::Ui, rect: egui::Rect, samples: &[f32]) {
    let pal = kit::active_palette();
    let p = ui.painter().with_clip_rect(rect);
    p.rect_filled(rect, 2.0, pal.spec_bed);
    p.hline(rect.x_range(), rect.center().y, egui::Stroke::new(1.0, pal.spec_grid));
    let rect = rect.shrink(2.0);
    let cols = (rect.width().floor() as usize).min(samples.len());
    // Peak-preserving columns keep transients visible at any plot width.
    let peaks = (0..cols).map(|i| {
        let samples = &samples[i * samples.len() / cols..(i + 1) * samples.len() / cols];
        let (mut lo, mut hi) = (1.0_f32, -1.0_f32);
        for &sample in samples {
            lo = lo.min(sample);
            hi = hi.max(sample);
        }
        [lo, hi]
    });
    paint_columns(&p, rect, rect.width() / cols as f32, peaks);
}

/// `[lowest, highest]` columns from the left edge of `rect`, `step` points
/// apart; 1.0 is the top of `rect` and -1.0 its bottom.
pub(super) fn paint_columns(p: &egui::Painter, rect: egui::Rect, step: f32, cols: impl IntoIterator<Item = [f32; 2]>) {
    let stroke = egui::Stroke::new(1.0, kit::active_palette().spec_trace);
    let y = |sample: f32| rect.center().y - rect.height() * 0.5 * sample.clamp(-1.0, 1.0);
    for (i, [lo, hi]) in cols.into_iter().enumerate() {
        p.vline(rect.left() + (i as f32 + 0.5) * step, y(hi)..=y(lo).max(y(hi) + 1.0), stroke);
    }
}
