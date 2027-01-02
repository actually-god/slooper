//! v2630 (card t_5e560897): the open windows of built-in synths, any number at
//! once, one per track. The id of a window is `DynKind::Synth(track)`.

use super::*;

/// One open synth window and what the user typed into it.
#[derive(Default)]
pub(super) struct SynthWin {
    pub(super) track: usize,
    /// Asked for: bring it to the front with the next frame.
    pub(super) raise: bool,
    /// Not placed yet.
    pub(super) fresh: bool,
    pub(super) preset_name: String,
    pub(super) kit_name: String,
    /// The preset files of synth `presets_for`, read once.
    pub(super) presets: Vec<String>,
    pub(super) presets_for: String,
    /// The key map, if the synth is a sampler.
    pub(super) map: sampler_windows::SmapEdit,
    /// The plots of its track's output.
    pub(super) output: instrument_output::InstrumentOutput,
}

impl App {
    pub(super) fn synth_window(&self, t: usize) -> Option<&SynthWin> {
        self.synth_wins.iter().find(|w| w.track == t)
    }

    #[cfg(test)]
    pub(super) fn synth_tracks(&self) -> Vec<usize> {
        self.synth_wins.iter().map(|w| w.track).collect()
    }

    /// Open the synth window of track `t`, or bring the open one to the front.
    /// The list is in this order: the last one is the one asked for last.
    pub(super) fn open_synth_window(&mut self, t: usize) {
        let at = self.synth_wins.iter().position(|w| w.track == t);
        let mut w = match at {
            Some(n) => self.synth_wins.remove(n),
            None => SynthWin { track: t, fresh: true, ..Default::default() },
        };
        w.raise = true;
        self.synth_wins.push(w);
    }

    /// Open or close it as a saved window layout says. The layout also knows
    /// the place and the active tab, so neither is chosen here.
    pub(super) fn restore_synth_window(&mut self, t: usize, on: bool) {
        if !on {
            self.close_synth_window(t);
        } else if let Some(w) = self.synth_wins.iter_mut().find(|w| w.track == t) {
            (w.raise, w.fresh) = (false, false);
        } else {
            self.synth_wins.push(SynthWin { track: t, ..Default::default() });
        }
    }

    pub(super) fn close_synth_window(&mut self, t: usize) {
        self.synth_wins.retain(|w| w.track != t);
    }

    /// Close the windows whose built-in synth is gone: removed, swapped for a
    /// hosted plugin, or on a track that is no longer there. Runs every frame,
    /// because a folded window or a tab in the background paints no body.
    pub(super) fn prune_synth_windows(&mut self) {
        let mut wins = std::mem::take(&mut self.synth_wins);
        wins.retain(|w| w.track < self.n_tracks && self.synth_preset_ctx(w.track).is_some());
        for w in wins.iter_mut() {
            if self.synth_preset_ctx(w.track).is_none_or(|(_, d)| !d.has_key_map()) {
                w.map = Default::default();
            }
        }
        self.synth_wins = wins;
    }

    /// v2710: at the end of a frame, listen to the tracks whose windows painted
    /// their output plots and to no others. The drum machine has its own tap.
    pub(super) fn settle_output_taps(&mut self) {
        let mut shown = 0u128;
        for w in self.synth_wins.iter_mut() {
            if w.output.settle() {
                shown |= 1 << w.track;
            }
        }
        instrument_output::InstrumentOutput::take_turns(self.synth_wins.iter_mut().map(|w| &mut w.output));
        self.backend.engine.set_synth_output_tracks(shown);
        let drums_visible = self.drum_output.settle() && self.show_drums;
        self.backend.engine.set_preview_output(drums_visible);
        if !drums_visible {
            self.stop_drum_preview();
        }
    }

    /// The preset files of `stem` changed: every window on that synth lists
    /// them again.
    pub(super) fn synth_presets_changed(&mut self, stem: &str) {
        if self.synth_wins.iter().any(|w| w.presets_for == stem) {
            let list = Self::list_synth_presets(stem);
            for w in self.synth_wins.iter_mut().filter(|w| w.presets_for == stem) {
                w.presets.clone_from(&list);
            }
        }
    }

    /// The synth window that takes files dropped from the OS: the one under
    /// the pointer, else the last opened one that plays samples.
    pub(super) fn synth_window_for_drop(&self, ctx: &egui::Context) -> Option<usize> {
        let under = ctx.input(|i| i.pointer.hover_pos()).and_then(|p| {
            let mut tracks = self.synth_wins.iter().map(|w| w.track);
            tracks.find(|&t| self.dyn_win_under(ctx, DynKind::Synth(t), p))
        });
        under.or_else(|| {
            let plays = |t: &usize| self.is_sampler_window(*t) || self.track_plays_one_sample(*t);
            self.synth_wins.iter().rev().map(|w| w.track).find(plays)
        })
    }
}
