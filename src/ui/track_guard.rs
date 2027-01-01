//! v3520 (card t_cc7e860b): clips on a read-only track cannot be changed.
//!
//! Every path that writes clips or lanes asks here first. An edit that touches
//! a read-only track is refused as a whole, with the reason in the status
//! line. Undo and project load stay free: the flag is part of what they
//! restore. Mixer, routing and edits to an asset itself are not clip edits.

use super::*;

impl App {
    pub(super) fn track_read_only(&self, t: usize) -> bool {
        self.arr.tracks.get(t).is_some_and(|tr| tr.read_only)
    }

    /// Why `what` must change nothing: one of `tracks` is read-only.
    pub(super) fn read_only_reason(&self, what: &str, tracks: impl IntoIterator<Item = usize>) -> Option<String> {
        let mut locked: Vec<usize> = tracks.into_iter().filter(|&t| self.track_read_only(t)).collect();
        if locked.is_empty() {
            return None;
        }
        locked.sort_unstable();
        locked.dedup();
        let (who, verb) = match locked[..] {
            [t] => (self.trk_phrase(t).into_owned(), "is"),
            _ => (self.arr.tracks_phrase(&locked), "are"),
        };
        Some(format!("{what}: {who} {verb} read-only \u{b7} nothing was changed"))
    }

    /// True when one of `tracks` is read-only. The status line then says so
    /// and the caller must change nothing.
    pub(super) fn refuse_read_only(&mut self, what: &str, tracks: impl IntoIterator<Item = usize>) -> bool {
        let why = self.read_only_reason(what, tracks);
        let refused = why.is_some();
        if let Some(why) = why {
            self.status = why;
        }
        refused
    }

    /// [`Self::refuse_read_only`] for an edit of the selected clips.
    pub(super) fn refuse_read_only_selection(&mut self, what: &str) -> bool {
        let tracks: Vec<usize> = self.sel_clips.iter().map(|id| id.0).collect();
        self.refuse_read_only(what, tracks)
    }

    /// Removing asset `k` would take its clips off a read-only track.
    pub(super) fn refuse_read_only_asset(&mut self, k: usize) -> bool {
        let uses = |tr: &crate::arrange::Track| {
            tr.lanes.iter().flat_map(|l| &l.clips).any(|c| c.asset as usize == k)
        };
        let tracks: Vec<usize> =
            self.arr.tracks.iter().enumerate().filter(|(_, tr)| uses(tr)).map(|(t, _)| t).collect();
        self.refuse_read_only("remove asset", tracks)
    }

    /// Place the clip of a finished take or save on track `t`. `None` when the
    /// track is read-only: the new asset stays, so no recording is lost.
    pub(super) fn place_take(&mut self, t: usize, clip: Clip, len: u64) -> Option<usize> {
        if self.track_read_only(t) {
            return None;
        }
        Some(self.arr.place_auto(t, clip, len, &arr_alen(&self.assets, self.sample_rate)))
    }

    /// The status line for asset `id` when [`Self::place_take`] placed no clip.
    pub(super) fn saved_without_clip(&self, t: usize, id: u32) -> String {
        let name = self.assets.get(id as usize).map_or("", |a| a.name.as_str());
        format!(
            "\u{201c}{name}\u{201d} saved in the project assets \u{b7} {} is read-only, so no clip was placed",
            self.trk_phrase(t)
        )
    }
}
