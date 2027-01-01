//! v3470 (card t_6aa33f89): hear only the selected audio clip, from where the
//! playhead is. The engine plays it in place of the whole mix, so a running
//! project, its playhead and a recording go on unheard and unchanged.

use super::{App, ClipId, ECHO_PREVIEW_STOPPED};
use crate::audio::{Cmd, PREVIEW_ALONE};
use eframe::egui;
use std::sync::Arc;

const WAIT_FOR_AUDIO: &str = "wait for the audio engine";

/// `App::preview_playing` of a clip audition. Not a rack key, so a click on the
/// clip's rack row still starts that row's own preview.
fn key((t, k, c): ClipId) -> String {
    format!("clip:{t}:{k}:{c}")
}

impl App {
    /// The clip the audition is for, or why there is none.
    pub(super) fn clip_audition_target(&self) -> Result<ClipId, &'static str> {
        let one = match self.sel_clips[..] {
            [id] => self.merge_clip_source(id).map(|(_, a)| (id, a)),
            _ => None,
        };
        match one {
            Some((id, a)) if !a.is_midi() && !a.is_auto() => Ok(id),
            _ => Err("select one audio clip first"),
        }
    }

    /// The clip row follows the same placement key as the shortcut, never the
    /// rack's whole-file preview (even if it is playing this clip's asset).
    pub(super) fn clip_audition_button(&mut self, ui: &mut egui::Ui) {
        let target = self.clip_audition_target();
        let playing = self.preview_playing.as_deref()
            .is_some_and(|p| target.is_ok_and(|id| key(id) == p));
        let reason = target.err().or((!playing && self.sample_rate == 0).then_some(WAIT_FOR_AUDIO));
        let label = if playing { "Stop audition" } else { "Play from playhead" };
        let button = ui.add_enabled(reason.is_none(), egui::Button::new(crate::kit::transport_label(label)));
        let button = if let Some(why) = reason {
            button.on_disabled_hover_text(why)
        } else if playing {
            button.on_hover_text("Stop auditioning this clip")
        } else {
            button.on_hover_text("Play only this clip from the playhead to its end. Playback and recording continue underneath.")
        };
        if button.clicked() {
            self.toggle_clip_audition();
        }
    }

    /// Start the audition at the playhead, or stop the one that plays.
    pub(super) fn toggle_clip_audition(&mut self) {
        let target = self.clip_audition_target();
        // With another audio clip selected, switch to it. Otherwise stop.
        let playing = self.preview_playing.as_deref().filter(|p| p.starts_with("clip:"));
        if playing.is_some_and(|p| target.map_or(true, |id| key(id) == p)) {
            self.preview_playing = None;
            self.backend.cmd(Cmd::PreviewStop { id: Some(PREVIEW_ALONE) });
            self.status = ECHO_PREVIEW_STOPPED.into();
            return;
        }
        if let Err(why) = target.and_then(|id| self.start_clip_audition(id)) {
            self.status = format!("audition: {why}");
        }
    }

    fn start_clip_audition(&mut self, id: ClipId) -> Result<(), &'static str> {
        let samples = self.clip_from_playhead(id)?;
        let secs = samples.len() as f64 / self.sample_rate as f64;
        let name = self.merge_clip_source(id).map_or("", |(_, a)| a.name.as_str());
        self.status = format!("auditioning {name} from the playhead ({secs:.1} s)");
        self.stop_previews();
        self.preview_playing = Some(key(id));
        self.backend.cmd(Cmd::PreviewPlay { id: PREVIEW_ALONE, samples });
        Ok(())
    }

    /// What the clip plays from the playhead to the end of its audio, with its
    /// stretch, gain and fades.
    fn clip_from_playhead(&self, (t, k, c): ClipId) -> Result<Arc<[f32]>, &'static str> {
        if self.sample_rate == 0 {
            return Err(WAIT_FOR_AUDIO);
        }
        let engine = &self.backend.engine;
        let (table, arr) = engine.playback_project(
            Arc::new(self.assets.iter().map(|a| a.data.clone()).collect()),
            Arc::new(self.arr.clone()),
        );
        let clip = arr.tracks[t].lanes[k].clips[c];
        let data = &table[clip.asset as usize];
        let alen = data.len() as u64;
        let (from, start, end) = (engine.pos(), clip.data_start(), clip.read_end(alen));
        if start >= end {
            return Err("this clip has no sound");
        }
        if !(start..end).contains(&from) {
            return Err("move the playhead onto the clip's sound first");
        }
        let fades = clip.fades(alen);
        Ok((from..end).map(|s| data[(clip.cut + s - start) as usize] * clip.gain * fades.at(s)).collect())
    }
}
