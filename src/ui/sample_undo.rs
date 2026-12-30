//! v2560 (card t_e3eac9b0): sample-editor settings in the app's one undo
//! history (docs/UNDO-DESIGN.md, "Sample settings"). Only the settings are
//! stored: the audio is rendered again from the untouched source, and nothing
//! here writes a file.

use super::*;
use crate::history::{Applied, Place, Scope};

impl App {
    /// [`App::se_commit`] for the editor's and the clip row's controls, so
    /// that typing into a value box is one undo step.
    pub(super) fn se_user_commit(&mut self, ctx: &egui::Context, key: &str, ed: SampleEdit, reset: bool) {
        if self.sample_edits.get(key).cloned().unwrap_or_default() != ed {
            self.hold_edit(ctx);
        }
        self.se_commit(key, ed, reset);
    }

    /// The user changed the settings of asset `k`. Unset settings are the
    /// default, so a first edit and a reset need no case of their own.
    pub(super) fn record_sample_edit(&mut self, k: usize, old: SampleEdit, new: SampleEdit) {
        let label = format!("sample edit \u{201c}{}\u{201d}", self.assets[k].name);
        self.hist.record(Scope { place: Place::Sample(k), item: 0 }, label, old, new, put_back);
    }

    /// Store settings the rendered audio does not depend on, without
    /// rendering or publishing.
    pub(super) fn se_store_unrendered(&mut self, k: usize, key: &str, edit: SampleEdit) {
        if edit.is_identity() {
            if let Some(source) = self.se_source.remove(key) {
                self.assets[k].data = source;
            }
            self.sample_edits.remove(key);
        } else {
            let data = self.assets[k].data.clone();
            self.se_source.entry(key.to_owned()).or_insert(data);
            self.sample_edits.insert(key.to_owned(), edit);
        }
    }
}

fn put_back(app: &mut App, scope: Scope, edit: &SampleEdit) -> Applied {
    let Place::Sample(k) = scope.place else {
        return Applied::Gone("not a sample edit".into());
    };
    let Some(key) = app.assets.get(k).map(|a| a.edit_key(k)) else {
        return Applied::Gone("that sample is gone".into());
    };
    // Loop, trim and envelope steps render nothing, so undoing one apply to
    // all does not re-render every recording.
    if app.sample_edits.get(&key).cloned().unwrap_or_default().same_audio(edit) {
        app.se_store_unrendered(k, &key, edit.clone());
        app.push_project();
    } else {
        app.sample_edits.insert(key.clone(), edit.clone());
        app.se_apply(&key);
    }
    Applied::Done
}
