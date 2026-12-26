//! The native launch owns the intro; headless callers still use `App::new`.
use super::{App, Backend, Config, PathBuf, RackFolder, fx, synth};
use crate::{frametime, intro};
use std::thread::JoinHandle;

/// Data only. The live registries, native handles and backend never move
/// to the worker. Both launch paths install the same results on the GUI thread.
pub(super) struct Prepared {
    pub cfg: Config,
    pub rack: Vec<RackFolder>,
    pub fx_dir: PathBuf,
    pub effects: fx::Prepared,
    pub synth_dir: PathBuf,
    pub synths: synth::Prepared,
}

impl Prepared {
    pub(super) fn load() -> Self {
        let cfg = Config::load();
        let fx_dir = fx::prepare_effects_dir(Some(&cfg.fx_dir));
        let effects = fx::Registry::open(fx_dir.clone()).prepare();
        let rack = super::boot_rack(&cfg);
        let synth_dir = synth::default_dir();
        let synths = synth::Registry::prepare(&synth_dir);
        Self { cfg, rack, fx_dir, effects, synth_dir, synths }
    }
}

/// One main window. Start the measured slow work (rack walk and cold
/// compiles) only after painting the first frame. No audio server is required
/// for readiness: an unavailable backend is a valid, usable session too.
pub struct Startup {
    backend: Option<Backend>,
    worker: Option<JoinHandle<Prepared>>,
    app: Option<Box<App>>,
    started: Option<f64>,
    skipped: bool,
    revealed: bool,
}

impl Startup {
    pub fn new(backend: Backend) -> Self {
        Self {
            backend: Some(backend), worker: None, app: None,
            started: None, skipped: false, revealed: false,
        }
    }
}

impl eframe::App for Startup {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if self.revealed {
            if let Some(app) = &mut self.app {
                app.raw_input_hook(ctx, raw);
            }
            return;
        }
        // Before egui updates pointer state AND before App::logic dispatches
        // shortcuts. In particular, Space must not start playback on skip.
        self.skipped |= raw.events.iter().any(|event| matches!(event,
            egui::Event::PointerButton { pressed: true, .. }
            | egui::Event::Key { pressed: true, .. }
            | egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_)
        ));
        raw.events.clear();
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if self.started.is_some() && self.app.is_none() {
            let job = self.worker.get_or_insert_with(|| std::thread::spawn(Prepared::load));
            if job.is_finished() {
                let prepared = self.worker.take().unwrap().join().expect("startup worker");
                let backend = self.backend.take().unwrap();
                self.app = Some(Box::new(App::from_prepared(backend, prepared)));
            }
        }
        if let Some(app) = &mut self.app {
            // Drain Ready/Unavailable and run saved-session restore during
            // playback, before the first ordinary UI frame.
            app.logic(ctx, frame);
        } else {
            frametime::logic_in(false, 0);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let now = ui.input(|i| i.time);
        let elapsed = (now - *self.started.get_or_insert(now)) as f32;
        if let Some(app) = &mut self.app {
            if self.revealed || self.skipped || elapsed >= intro::TOTAL {
                self.revealed = true;
                app.ui(ui, frame);
                return;
            }
        }
        let _mark = frametime::ui_mark_pair();
        intro::paint(ui, if self.skipped { intro::TOTAL } else { elapsed });
        ui.ctx().request_repaint();
    }
}

#[cfg(test)]
#[path = "v1450_intro_tests.rs"]
mod tests;
