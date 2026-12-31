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
