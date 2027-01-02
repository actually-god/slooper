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
        let Some((t, mut draft, mut focus)) = self.track_rename.clone() else {
            return;
        };
        let default = format!("Track {}", t + 1);
        let mut apply = false;
        let mut cancel = false;
        let mut open = true;
        let id = egui::Id::new("track_rename_win");
        let size = egui::vec2(300.0, 110.0);
        let title = "Rename track";
        // Only egui's own title drag can transfer ownership, never a text selection.
        let title_id = id.with("__title_click");
        let mut host = ctx.data(|d| d.get_temp::<super::native_panel::Host>(id));
        let drop = ctx.input(|i| i.pointer.interact_pos().filter(|p| {
            i.pointer.primary_released() && !i.viewport_rect().contains(*p)
        }));
        if let Some(p) = drop.filter(|_| !ctx.embed_viewports() && host.is_none()
            && ctx.drag_stopped_id() == Some(title_id))
        {
            let grab = ctx.data(|d| d.get_temp::<egui::Vec2>(title_id)).unwrap_or_default();
            let child = super::native_panel::Host::at_drop(ctx, Some(p - grab), size);
            ctx.data_mut(|d| d.insert_temp(id, child));
            host = Some(child);
            focus = true;
        }
        let mut body = |ui: &mut egui::Ui| {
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
        };
        if let Some(host) = host {
            let builder = host.builder(title).with_resizable(false);
            ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(id), builder, |ui, _| {
                open &= !ui.input(|i| i.viewport().close_requested());
                if focus {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                egui::CentralPanel::default().show(ui, &mut body);
            });
            if apply || cancel || !open {
                ctx.data_mut(|d| d.remove::<super::native_panel::Host>(id));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
        } else {
            let window = egui::Window::new(crate::kit::dialog_title(title))
                .id(id)
                .default_pos([420.0, 300.0])
                .default_size(size)
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, body);
            let press = ctx.input(|i| i.pointer.press_origin().filter(|_| i.pointer.primary_pressed()));
            if let (Some(window), Some(p)) = (window, press) {
                ctx.data_mut(|d| d.insert_temp(title_id, p - window.response.rect.min));
            }
        }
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
