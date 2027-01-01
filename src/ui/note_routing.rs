//! v1670 (card t_5f102ac3): the "Plugin notes" entry of the Route popup: play
//! the notes a track's VST3 plugin generates on another track's instrument.
//! The engine table (`Engine::note_dest`) is the only copy of the setting.

use super::{App, Bus, Ctl, LabelForm, SynthHandle, MAX_LOOPS};

impl App {
    /// The one write home for a note route.
    fn set_note_route(&mut self, t: usize, dst: Option<usize>) {
        self.mix_edit(Bus::Track(t), Ctl::Notes, |app| app.write_note_route(t, dst));
    }

    fn write_note_route(&mut self, t: usize, dst: Option<usize>) {
        if self.backend.engine.note_dest(t) == dst || !self.backend.engine.set_note_dest(t, dst) {
            return;
        }
        let to = dst.map_or("off".into(), |d| self.trk_phrase(d).into_owned());
        self.status = format!("plugin notes {} > {to}", self.arr.track_label(t, LabelForm::Phrase("")));
    }

    /// Replace the whole table with a project's; pairs that would loop or
    /// name no track are left out.
    pub(super) fn load_note_routes(&mut self, pairs: &[[usize; 2]]) {
        let e = &self.backend.engine;
        for t in 0..MAX_LOOPS {
            e.set_note_dest(t, None);
        }
        let dropped = pairs.iter().filter(|p| !e.set_note_dest(p[0], Some(p[1]))).count();
        if dropped > 0 {
            self.status = format!("dropped {dropped} plugin note route(s): loop or unknown track");
        }
    }
}

/// Shown for plugins with a note output, and while a route is set (so it can
/// be turned off after the plugin is gone). v3310: the list has a search box.
pub(super) fn menu(ui: &mut egui::Ui, app: &mut App, t: usize) {
    let now = app.backend.engine.note_dest(t);
    let emits = matches!(app.track_synth_inst.get(t).and_then(|h| h.as_deref()),
        Some(SynthHandle::Vst(e)) if e.emits_notes());
    if !emits && now.is_none() {
        return;
    }
    let to = now.map_or("off".into(), |d| app.arr.track_label(d, LabelForm::Compact));
    ui.menu_button(format!("Plugin notes: {to}"), crate::kit::scrolled(crate::kit::searchable(|ui, find| {
        if find.shows("Off")
            && ui
                .selectable_label(now.is_none(), "Off")
                .on_hover_text("the plugin's notes play nowhere")
                .clicked()
        {
            app.set_note_route(t, None);
            ui.close();
        }
        for d in (0..app.n_tracks.min(MAX_LOOPS)).filter(|d| *d != t) {
            let name = app.arr.track_label(d, LabelForm::Full).into_owned();
            if !find.shows(&name) {
                continue;
            }
            let engine = &app.backend.engine;
            let loops = crate::audio::note_route::closes_loop(|x| engine.note_dest(x), t, d);
            let row = ui
                .add_enabled(!loops, egui::Button::selectable(now == Some(d), name.as_str()))
                .on_hover_text(format!("{name}'s instrument plays the notes"))
                .on_disabled_hover_text(format!("disabled: {name} already sends its notes here"));
            if row.clicked() {
                app.set_note_route(t, Some(d));
                ui.close();
            }
        }
    })))
    .response
    .on_hover_text(
        "play the notes this track's plugin generates (sequencer, arpeggiator) on another \
         track's instrument \u{b7} not sent while this track is muted",
    );
    ui.separator();
}

/// The Route button's hover text for a set route.
pub(super) fn hover(app: &App, t: usize) -> String {
    app.backend.engine.note_dest(t).map_or(String::new(), |d| {
        format!(" \u{b7} plugin notes to {}", app.arr.track_label(d, LabelForm::Tag))
    })
}
