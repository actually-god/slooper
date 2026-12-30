//! v2560 (card t_e3eac9b0): sample-editor settings in the app's one undo
//! history (docs/UNDO-DESIGN.md, "Sample settings"). A setting step stores
//! settings and renders again from the source; a trim or quantize step keeps
//! the audio before and after. Nothing here writes a file.

use super::*;
use crate::history::{Applied, Place, Scope};

/// Everything that decides what one asset sounds like, for a step that
/// rewrites the audio itself (trim silence, quantize).
#[derive(PartialEq)]
pub(super) struct Sound {
    data: Arc<[f32]>,
    source: Option<Arc<[f32]>>,
    edit: Option<SampleEdit>,
    dirty: bool,
}

impl App {
    /// [`App::se_commit`] for the editor's and the clip row's controls, so
    /// that typing into a value box is one undo step.
    pub(super) fn se_user_commit(&mut self, ctx: &egui::Context, key: &str, ed: SampleEdit, reset: bool) {
        if self.sample_edits.get(key).cloned().unwrap_or_default() != ed {
            self.hold_edit(ctx);
        }
        self.se_commit(key, ed, reset);
        sample_header_tools::echo_fade_curves(self, ctx);
    }

    /// The user changed the settings of asset `k`. Unset settings are the
    /// default, so a first edit and a reset need no case of their own.
    pub(super) fn record_sample_edit(&mut self, k: usize, old: SampleEdit, new: SampleEdit) {
        let label = format!("sample edit \u{201c}{}\u{201d}", self.assets[k].name);
        self.hist.record(Scope { place: Place::Sample(k), item: 0 }, label, old, new, put_back);
    }

    pub(super) fn sample_audio(&self, k: usize) -> Sound {
        let key = self.assets[k].edit_key(k);
        Sound {
            data: self.assets[k].data.clone(),
            source: self.se_source.get(&key).cloned(),
            edit: self.sample_edits.get(&key).cloned(),
            dirty: self.assets[k].dirty,
        }
    }

    /// The audio was rewritten from what it sounded like, so it is the new
    /// source and the settings it already holds go back to their defaults.
    /// Rendering them again would apply them twice, or bring back the old
    /// audio.
    pub(super) fn se_bake(&mut self, key: &str) {
        self.se_source.remove(key);
        if let Some(edit) = self.sample_edits.remove(key).map(|e| e.baked()) {
            if !edit.is_identity() {
                self.sample_edits.insert(key.to_owned(), edit);
            }
        }
    }

    /// Asset `k` was trimmed or quantized; `before` is what it was. The
    /// earlier setting steps stay: undo reaches them only after this one.
    pub(super) fn record_sample_rewrite(&mut self, k: usize, what: &str, before: Sound) {
        let after = self.sample_audio(k);
        let label = format!("{what} \u{201c}{}\u{201d}", self.assets[k].name);
        self.hist.seal();
        self.hist.record(Scope { place: Place::Sample(k), item: 1 }, label, before, after, put_audio);
        self.hist.seal();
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

fn put_audio(app: &mut App, scope: Scope, to: &Sound) -> Applied {
    let Place::Sample(k) = scope.place else {
        return Applied::Gone("not a sample edit".into());
    };
    let Some(asset) = app.assets.get_mut(k) else {
        return Applied::Gone("that sample is gone".into());
    };
    let old = asset.edit_key(k);
    asset.data = to.data.clone();
    // Saved since the rewrite: the file holds the other audio, so this one
    // still has to be written.
    asset.dirty = to.dirty || !asset.dirty;
    let key = asset.edit_key(k);
    app.rekey_path_state(|p| (p == old).then(|| key.clone()));
    match &to.source {
        Some(source) => app.se_source.insert(key.clone(), source.clone()),
        None => app.se_source.remove(&key),
    };
    match &to.edit {
        Some(edit) => app.sample_edits.insert(key, edit.clone()),
        None => app.sample_edits.remove(&key),
    };
    app.wave.remove_asset(k as u32);
    app.push_project();
    Applied::Done
}
