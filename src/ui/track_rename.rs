//! v1283 (card t_76849456): the "Rename track" dialog, opened from the track
//! menu and by double-clicking the arranger header's name. It wears the
//! rack's "Rename asset" idiom: a small window, Enter or Apply commits, Esc or
//! the title X cancels. It is keyboard-modal (`key_modal_open`), so typing
//! never reaches the app's shortcuts. The name is stored on the arrangement,
//! so project Undo covers it.

use super::App;
use eframe::egui;

impl App {
    /// Open the dialog for track `t`, seeded with its saved name. An unnamed
    /// track starts empty, with its default label as the field's hint.
    pub(super) fn open_track_rename(&mut self, t: usize) {
        if self.track_rename.as_ref().is_some_and(|d| d.0 == t) {
            return; // a third click must not wipe the draft
        }
        let Some(track) = self.arr.tracks.get(t) else {
            return;
        };
        self.track_rename = Some((t, track.name.clone().unwrap_or_default(), true));
        self.status = format!("rename {}: Enter applies, Esc cancels", self.trk_phrase(t));
    }

    pub(super) fn track_rename_dialog(&mut self, ctx: &egui::Context) {
        let Some((t, mut draft, focus)) = self.track_rename.clone() else {
            return;
        };
        let default = format!("Track {}", t + 1);
        let mut apply = false;
        let mut cancel = false;
        let mut open = true;
        egui::Window::new(crate::kit::dialog_title("Rename track"))
            .id(egui::Id::new("track_rename_win"))
            .default_pos([420.0, 300.0])
            .default_size([300.0, 110.0])
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.label(crate::kit::dialog_note(format!(
                    "{default} \u{b7} an empty name restores it"
                )));
                let re = crate::kit::dialog_field(ui, &mut draft, 260.0, false, Some(&default));
                if focus {
                    re.request_focus();
                }
                if ui
                    .button("Apply")
                    .on_hover_text("use this name for the track")
                    .clicked()
                {
                    apply = true;
                }
                if re.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    apply = true;
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    cancel = true;
                }
            });
        if apply {
            self.track_rename = None;
            self.arr.set_track_name(t, &draft);
            self.status = match self.arr.tracks[t].name.as_deref() {
                Some(name) => format!("{default} is now \u{201c}{name}\u{201d}"),
                None => format!("{default} uses its default name"),
            };
        } else if cancel || !open {
            self.track_rename = None;
            self.status = format!("rename cancelled: {} unchanged", self.arr.track_label(t, crate::arrange::LabelForm::Phrase("Track ")));
        } else {
            self.track_rename = Some((t, draft, false));
        }
    }
}
