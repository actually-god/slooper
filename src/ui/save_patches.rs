//! v1590 (card t_20901644): saving while plugin windows are open.
//!
//! The row / binding mirrors a save writes follow `state_snapshot()`, which
//! moves only after the plugin reports an edit (v221 removed the periodic
//! serialization). A plugin that changes its patch silently is therefore
//! asked once, here, right before the mirrors are written out.

use super::{App, ChainRow, SynthHandle};
use crate::vsthost::VstKind;

impl App {
    /// Bring the saved mirrors up to date with every open plugin window.
    /// Returns the status-line suffix: empty, or which plugins did not
    /// answer (their last known patch is what gets saved).
    pub(super) fn refresh_open_editor_patches(&mut self) -> String {
        if self.vst_editors.is_empty() && self.fx_vst_editors.is_empty() {
            return String::new();
        }
        // VST3 only: VST2 and CLAP windows have no state snapshot.
        let synths = self.vst_editors.iter().filter(|&(&t, _)| {
            matches!(self.track_synth_inst.get(t).and_then(|h| h.as_deref()),
                Some(SynthHandle::Vst(e)) if e.kind() == VstKind::V3)
        });
        let slots = self.fx_vst_editors.iter().filter(|&(&(t, r), _)| {
            matches!(
                self.fx_rows.get(t).and_then(|rows| rows.get(r)),
                Some(ChainRow::Vst { kind: VstKind::V3, .. })
            )
        });
        let asked = synths
            .map(|(_, w)| w)
            .chain(slots.map(|(_, w)| w))
            .filter(|w| w.painted() && !w.is_closed())
            .map(|w| (w.identity().to_string(), w.request_snapshot()))
            .collect();
        let stale = crate::vstedit::settle_snapshots(asked, crate::vstedit::SNAPSHOT_PATIENCE);
        // A window that closed since the last frame hands over here; the
        // persist tick below skips closed windows.
        self.reap_vst_editors();
        self.vst_persist_next = None;
        self.tick_plugin_persist();
        if stale.is_empty() {
            return String::new();
        }
        format!(
            " \u{b7} {}: could not get a current patch. The file keeps the last known patch \
             if available. Save again to include newer changes",
            stale.join(", ")
        )
    }
}
