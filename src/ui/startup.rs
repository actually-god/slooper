//! The native launch owns the intro; headless callers still use `App::new`.
use super::{App, Backend, Config, PathBuf, RackFolder, fx, synth};
use crate::theme::{self, ThemeState};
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
        Self::with_config(Config::load())
    }

    fn with_config(cfg: Config) -> Self {
        let fx_dir = fx::prepare_effects_dir(Some(&cfg.fx_dir));
        let effects = fx::Registry::open(fx_dir.clone()).prepare();
        let rack = super::boot_rack(&cfg);
        let synth_dir = synth::default_dir();
        let synths = synth::Registry::prepare(&synth_dir);
        Self { cfg, rack, fx_dir, effects, synth_dir, synths }
    }
}

/// v1490: what this launch shows while loading, fixed before the first frame.
#[derive(Clone, Copy, PartialEq)]
enum Intro {
    /// Never seen: all of it, skip input ignored.
    Forced,
    /// All of it even when loading is faster; click/key skips.
    Skippable,
    /// Switched off: the background only, reveal as soon as loaded.
    Off,
}

impl Intro {
    fn of(cfg: &Config) -> Self {
        match (cfg.intro_seen, cfg.intro_on_launch) {
            (false, _) => Self::Forced,
            (true, true) => Self::Skippable,
            (true, false) => Self::Off,
        }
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
    intro: Intro,
    /// Keys pressed during the splash and not released yet.
    held: Vec<egui::Key>,
    skipped: bool,
    revealed: bool,
    /// Read once, before the first frame; the worker takes it.
    cfg: Option<Config>,
    /// The saved look, applied from the first frame. The state moves into the
    /// `App` at reveal, which keeps the built-in base style it captured.
    theme: ThemeState,
    light: bool,
    ui_theme: String,
}

impl Startup {
    pub fn new(backend: Backend) -> Self {
        let cfg = Config::load();
        let id = cfg.ui_theme.trim();
        if !id.is_empty() && id != theme::BUILTIN_ID {
            theme::rescan(&theme::default_dir());
        }
        Self {
            backend: Some(backend), worker: None, app: None,
            started: None, skipped: false, revealed: false,
            intro: Intro::of(&cfg), held: Vec::new(),
            theme: ThemeState::with_no_theme(theme::no_theme_env()),
            light: cfg.light_theme(),
            ui_theme: cfg.ui_theme.clone(),
            cfg: Some(cfg),
        }
    }
}

impl eframe::App for Startup {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if self.revealed {
            // v1490: egui never saw the press of a key held through the
            // reveal, so its auto-repeat would read as a fresh shortcut.
            raw.events.retain(|event| match event {
                egui::Event::Key { key, pressed: true, .. } => !self.held.contains(key),
                egui::Event::Key { key, pressed: false, .. } => {
                    self.held.retain(|k| k != key);
                    true
                }
                // A release can be lost with the focus.
                egui::Event::WindowFocused(false) => {
                    self.held.clear();
                    true
                }
                _ => true,
            });
            if let Some(app) = &mut self.app {
                app.raw_input_hook(ctx, raw);
            }
            return;
        }
        // Before egui updates pointer state AND before App::logic dispatches
        // shortcuts. In particular, Space must not start playback on skip.
        self.skipped |= self.intro == Intro::Skippable
            && raw.events.iter().any(|event| matches!(event,
                egui::Event::PointerButton { pressed: true, .. }
                | egui::Event::Key { pressed: true, .. }
                | egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_)
            ));
        for event in &raw.events {
            if let egui::Event::Key { key, pressed, .. } = event {
                self.held.retain(|k| k != key);
                if *pressed {
                    self.held.push(*key);
                }
            }
        }
        raw.events.clear();
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if self.started.is_some() && self.app.is_none() {
            let cfg = &mut self.cfg;
            let job = self.worker.get_or_insert_with(|| {
                let cfg = cfg.take().expect("startup config");
                std::thread::spawn(move || Prepared::with_config(cfg))
            });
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
            let done = self.intro == Intro::Off || self.skipped || elapsed >= intro::TOTAL;
            if self.revealed || done {
                if !self.revealed {
                    self.revealed = true;
                    // `App::from_prepared` rescanned the themes, so the App's
                    // sync re-applies on this frame and reports a bad theme.
                    app.theme_state = std::mem::take(&mut self.theme);
                    // v1490: only a launch that got this far counts as seen.
                    if !app.intro_seen {
                        app.intro_seen = true;
                        app.save_config();
                    }
                }
                app.ui(ui, frame);
                return;
            }
        } else {
            self.theme.sync(ui.ctx(), self.light, &self.ui_theme);
        }
        let _mark = frametime::ui_mark_pair();
        if self.intro == Intro::Off {
            intro::paint_background(ui);
        } else {
            intro::paint(ui, if self.skipped { intro::TOTAL } else { elapsed });
        }
        ui.ctx().request_repaint();
    }

    /// Before the `App` and its plugins drop: see `Teardown::quit`.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        crate::vsthost::TEARDOWN.quit();
    }
}

#[cfg(test)]
#[path = "v1450_intro_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "v1490_intro_toggle_tests.rs"]
mod toggle_tests;
