//! v2670 (card t_8e81de5d): the open PARAMETERS windows of hosted plugins, any
//! number at once, one per plugin. The id of a window is
//! `DynKind::Params(Some(target))`.

use super::*;

/// One open PARAMETERS window: what the user typed into it and the lists its
/// plugin offers.
pub(super) struct ParamsWin {
    pub(super) target: GuiTarget,
    /// Asked for: bring it to the front with the next frame.
    pub(super) raise: bool,
    /// Not placed yet.
    pub(super) fresh: bool,
    /// Huge plugins expose thousands of parameters: unusable without a filter.
    pub(super) filter: String,
    pub(super) preset_name: String,
    /// The user presets of plugin `presets_for`, read once.
    pub(super) presets: Vec<String>,
    pub(super) presets_for: String,
    /// The live plugin that supplied `programs` and `preset_locs`. A weak
    /// reference tells a replacement apart without keeping the plugin alive.
    pub(super) factory_for: Option<std::sync::Weak<dyn crate::vsthost::StageEntry>>,
    /// Factory programs; empty when there is no choice to show.
    pub(super) programs: Vec<String>,
    /// v62: when to read the plugin's current program again (once a second).
    pub(super) prog_sync_at: f64,
    /// v67: when to ask the plugin again for presets it loaded on its own.
    pub(super) preset_sync_at: f64,
    /// Discovered CLAP presets. The backend remembers them, so a new window
    /// does not search again.
    pub(super) preset_locs: Vec<crate::vsthost::PresetLocation>,
}

impl ParamsWin {
    fn new(target: GuiTarget) -> Self {
        Self {
            target,
            raise: true,
            fresh: true,
            filter: String::new(),
            preset_name: String::new(),
            presets: Vec::new(),
            presets_for: String::new(),
            factory_for: None,
            programs: Vec::new(),
            prog_sync_at: 0.0,
            preset_sync_at: 0.0,
            preset_locs: Vec::new(),
        }
    }
}

impl GuiTarget {
    pub(super) fn track(self) -> usize {
        match self {
            GuiTarget::Synth(t) | GuiTarget::Chain(t, _) => t,
        }
    }

    /// The part of a window id after `params:`, and back.
    pub(super) fn key(self) -> String {
        match self {
            GuiTarget::Synth(t) => format!("synth:{t}"),
            GuiTarget::Chain(t, r) => format!("chain:{t}:{r}"),
        }
    }

    pub(super) fn from_key(s: &str) -> Option<GuiTarget> {
        let (head, at) = s.split_once(':')?;
        match head {
            "synth" => Some(GuiTarget::Synth(at.parse().ok()?)),
            "chain" => {
                let (t, r) = at.split_once(':')?;
                Some(GuiTarget::Chain(t.parse().ok()?, r.parse().ok()?))
            }
            _ => None,
        }
    }
}

/// The egui id of the window in registry slot `idx`. Named after the slot: it
/// stays the same window when its plugin gets another place in the chain.
pub(super) fn params_win_id(idx: usize) -> egui::Id {
    egui::Id::new(("slooper_params_win", idx))
}

impl App {
    pub(super) fn params_open(&self, target: GuiTarget) -> bool {
        self.params_wins.iter().any(|w| w.target == target)
    }

    #[cfg(test)]
    pub(super) fn params_targets(&self) -> Vec<GuiTarget> {
        self.params_wins.iter().map(|w| w.target).collect()
    }

    /// Open the PARAMETERS window of `target`, or bring the open one to the
    /// front. The last one in the list is the one asked for last.
    pub(super) fn open_params_window(&mut self, target: GuiTarget) {
        let at = self.params_wins.iter().position(|w| w.target == target);
        let mut w = at.map_or_else(|| ParamsWin::new(target), |n| self.params_wins.remove(n));
        w.raise = true;
        self.params_wins.push(w);
    }

    pub(super) fn close_params_window(&mut self, target: GuiTarget) {
        self.params_wins.retain(|w| w.target != target);
    }

    /// Draw every open window. One whose plugin or track is gone closes; an
    /// instrument that is loading again (new sample rate) keeps its window.
    pub(super) fn params_windows(&mut self, ctx: &egui::Context) {
        let mut wins = std::mem::take(&mut self.params_wins);
        wins.retain(|w| {
            let loading = matches!(w.target, GuiTarget::Synth(t)
                if self.vst_synth_open.get(t).is_some_and(|s| s.is_some()));
            w.target.track() < self.n_tracks && (loading || self.target_entry(w.target).is_some())
        });
        let open: Vec<GuiTarget> = wins.iter().map(|w| w.target).collect();
        self.params_wins = wins;
        for target in open {
            self.params_window(ctx, target);
        }
    }

    /// The body of one window, floating or docked. Docked windows share one
    /// parent, so every widget is told apart by the window it is in.
    pub(super) fn params_win_body(
        &mut self,
        ui: &mut egui::Ui,
        target: GuiTarget,
        entry: &Arc<dyn crate::vsthost::StageEntry>,
    ) {
        let kind = DynKind::Params(Some(target));
        let win = self.params_wins.iter().position(|w| w.target == target);
        let slot = self.dyn_wins.iter().position(|w| w.kind == kind);
        if let (Some(win), Some(slot)) = (win, slot) {
            let id = params_win_id(4 + slot);
            ui.push_id(id, |ui| self.params_body(ui, target, entry, win, id));
        }
    }

    /// The user presets of `plugin` changed: every window on it lists them
    /// again.
    pub(super) fn param_presets_changed(&mut self, plugin: &str) {
        let list = Self::list_param_presets(plugin);
        for w in self.params_wins.iter_mut().filter(|w| w.presets_for == plugin) {
            w.presets.clone_from(&list);
        }
    }
}
