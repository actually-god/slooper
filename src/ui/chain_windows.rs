//! v2700 (card t_0516203e): the open FX chain windows, any number at once, one
//! per track and one for MASTER ([`FX_MASTER`]). The id of a window is
//! `DynKind::Chain(track)`.

use super::*;

/// One open chain window.
#[derive(Default)]
pub(super) struct ChainWin {
    pub(super) track: usize,
    /// Asked for: bring it to the front with the next frame.
    pub(super) raise: bool,
    /// Not placed yet.
    pub(super) fresh: bool,
    /// What the last script action in this window did.
    pub(super) note: String,
}

impl App {
    /// Whether `t` is a visible track, or MASTER. Hidden tracks keep their
    /// instrument and effects, but none of their windows.
    pub(super) fn shows_track(&self, t: usize) -> bool {
        t < self.n_tracks || t == FX_MASTER
    }

    pub(super) fn chain_open(&self, t: usize) -> bool {
        self.chain_wins.iter().any(|w| w.track == t)
    }

    #[cfg(test)]
    pub(super) fn chain_tracks(&self) -> Vec<usize> {
        self.chain_wins.iter().map(|w| w.track).collect()
    }

    /// Open the chain window of track `t`, or bring the open one to the front.
    pub(super) fn open_chain_window(&mut self, t: usize) {
        if let Some(w) = self.chain_wins.iter_mut().find(|w| w.track == t) {
            w.raise = true;
        } else if self.shows_track(t) {
            self.chain_wins.push(ChainWin { track: t, raise: true, fresh: true, ..Default::default() });
        }
    }

    /// Open or close it as a saved window layout says. The layout also knows
    /// the place and the active tab, so neither is chosen here.
    pub(super) fn restore_chain_window(&mut self, t: usize, on: bool) {
        if !on {
            self.close_chain_window(t);
        } else if let Some(w) = self.chain_wins.iter_mut().find(|w| w.track == t) {
            (w.raise, w.fresh) = (false, false);
        } else if self.shows_track(t) {
            self.chain_wins.push(ChainWin { track: t, ..Default::default() });
        }
    }

    pub(super) fn close_chain_window(&mut self, t: usize) {
        self.chain_wins.retain(|w| w.track != t);
    }

    /// Close the windows of tracks that are no longer there. An empty chain
    /// keeps its window. Runs every frame, because a folded window or a tab in
    /// the background paints no body.
    pub(super) fn prune_chain_windows(&mut self) {
        let mut wins = std::mem::take(&mut self.chain_wins);
        wins.retain(|w| self.shows_track(w.track));
        self.chain_wins = wins;
    }

    pub(super) fn chain_note(&self, t: usize) -> &str {
        self.chain_wins.iter().find(|w| w.track == t).map_or("", |w| &w.note)
    }

    pub(super) fn set_chain_note(&mut self, t: usize, note: String) {
        if let Some(w) = self.chain_wins.iter_mut().find(|w| w.track == t) {
            w.note = note;
        }
    }
}

/// v3690: one row that adds an effect, in the add dropdowns and in the search
/// results. Cut off at the edge, it hovers its whole text and its file.
fn effect_row(ui: &mut egui::Ui, label: &str, file: &std::path::Path, tip: &str) -> bool {
    let resp = ui.selectable_label(false, label);
    let tip = if crate::kit::row_clipped(&resp, ui) {
        format!("{label}\n{}\n{tip}", file.display())
    } else {
        tip.to_string()
    };
    resp.on_hover_text(tip).clicked()
}

/// The scripts among `stems` whose row text passes `shows`. A click adds one
/// to the chain of `t`. Returns how many there are.
pub(super) fn script_effect_rows(
    ui: &mut egui::Ui,
    app: &mut App,
    t: usize,
    stems: &[String],
    shows: impl Fn(&str) -> bool,
) -> usize {
    let mut hits = 0;
    for s in stems {
        let name = app.fx_registry.desc(s).map_or_else(|| s.clone(), |d| d.name.clone());
        let label = format!("{name}  ({s})");
        if !shows(&label) {
            continue;
        }
        hits += 1;
        let file = app.fx_registry.dir().join(format!("{s}.rs"));
        if effect_row(ui, &label, &file, "add this effect to the chain") {
            app.add_fx_script(t, s);
        }
    }
    hits
}

/// v4070: the "+ VST plugin" dropdown, under its search box `find`.
pub(super) fn plugin_effect_menu(ui: &mut egui::Ui, app: &mut App, t: usize, find: &crate::kit::MenuFilter) {
    if app.vst_scan_rx.is_none() && app.vst_scan.is_empty() {
        ui.label(crate::kit::dialog_note(
            "no plugins found \u{2014} add the folder your plugins live in (drag-and-drop installs \
             included) and press Rescan Plugins below",
        ));
    }
    plugin_effect_rows(ui, app, t, |row| find.shows(row));
}

/// The same as [`script_effect_rows`] for the scanned effect plugins. Files
/// that failed to open are listed too, dimmed, with the reason on hover.
fn plugin_effect_rows(ui: &mut egui::Ui, app: &mut App, t: usize, shows: impl Fn(&str) -> bool) -> usize {
    // v76 R1a: a rescan is never silent, even while the last list is shown.
    if app.vst_scan_rx.is_some() {
        ui.label(crate::kit::dialog_note("scanning plugin folders\u{2026} (list = previous scan)"));
    }
    let mut hits = 0;
    for e in app.vst_scan.clone() {
        let label = match &e.error {
            Some(_) => format!("\u{d7} {} \u{b7} failed to open", e.name),
            // v0.19: instruments are bound in the synth picker instead.
            None if e.instrument => continue,
            None => format!("[{}] {} \u{2014} {}", e.kind.tag(), e.name, e.vendor),
        };
        if !shows(&label) {
            continue;
        }
        hits += 1;
        if let Some(err) = &e.error {
            let why = format!("{} \u{b7} {err}", e.path.display());
            ui.label(crate::kit::dialog_note(label)).on_hover_text(why);
        } else if effect_row(ui, &label, &e.path, "Effect plugin for this track's chain") {
            app.add_fx_plugin(t, &e);
        }
    }
    hits
}

/// v3690: what the search of the chain window of `t` found, above the chain.
/// The chain itself is never filtered.
pub(super) fn effect_find_rows(ui: &mut egui::Ui, app: &mut App, t: usize, find: &win_find::FindRow) {
    if find.query.is_empty() {
        if find.retyped {
            app.status = "effect search \u{b7} type to filter, Esc closes".into();
        }
        return;
    }
    let stems = app.fx_registry.pickable_stems();
    let mut hits = script_effect_rows(ui, app, t, &stems, |row| search_words_hit(&find.query, row));
    if t != FX_MASTER {
        // MASTER hosts scripts only.
        hits += plugin_effect_rows(ui, app, t, |row| search_words_hit(&find.query, row));
    }
    if hits == 0 {
        ui.weak("no matches");
    }
    if find.retyped {
        app.status = find.found("effect", hits);
    }
    ui.separator();
}
