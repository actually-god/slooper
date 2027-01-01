//! v3600 (card t_332553c3): the user's own script actions: `.slscript` files
//! picked once, then run by name from the command palette or by their key.
//!
//! The list is saved in the config beside the fixed `MidiAction` table, never in
//! it, so adding or removing a script cannot move a built-in action's slot. For
//! the key cells, slot `N_ACTIONS + i` is script `i`. A run goes through
//! [`App::ask_to_run_script`], so every one reads the file, checks it and asks.

use super::script_action::pick_script;
use super::{echo_key, fit_title, key_bind, key_cell, App, KeyBind, N_ACTIONS};
use crate::config::ScriptAction;
use crate::midi::MidiAction;
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct UserScript {
    pub(super) name: String,
    pub(super) path: String,
    /// As learned. [`App::script_key`] says whether it is in force.
    pub(super) key: Option<KeyBind>,
}

fn file_name(path: &str) -> String {
    Path::new(path).file_name().unwrap_or_default().to_string_lossy().into_owned()
}

pub(super) fn load(saved: &[ScriptAction]) -> Vec<UserScript> {
    saved
        .iter()
        .filter(|s| !s.path.is_empty())
        .map(|s| UserScript {
            name: if s.name.trim().is_empty() { file_name(&s.path) } else { s.name.clone() },
            path: s.path.clone(),
            key: s.key.as_deref().and_then(KeyBind::parse).filter(|k| !k.reserved()),
        })
        .collect()
}

impl App {
    pub(super) fn saved_user_scripts(&self) -> Vec<ScriptAction> {
        self.user_scripts
            .iter()
            .map(|s| ScriptAction { name: s.name.clone(), path: s.path.clone(), key: s.key.map(KeyBind::saved) })
            .collect()
    }

    /// The key that runs script `i`. An edited config can give one key to two
    /// actions: the built-in one wins, then the earlier script.
    pub(super) fn script_key(&self, i: usize) -> Option<KeyBind> {
        let key = self.user_scripts[i].key;
        let taken = self.short_keys.contains(&key) || self.user_scripts[..i].iter().any(|s| s.key == key);
        key.filter(|_| !taken)
    }

    /// Every key in force, by key-cell slot.
    pub(super) fn bound_keys(&self) -> Vec<Option<KeyBind>> {
        let scripts = (0..self.user_scripts.len()).map(|i| self.script_key(i));
        self.short_keys.iter().copied().chain(scripts).collect()
    }

    pub(super) fn key_slot_label(&self, slot: usize) -> String {
        match MidiAction::ALL.get(slot) {
            Some(a) => a.status_label(&self.arr),
            None => self.user_scripts.get(slot - N_ACTIONS).map_or_else(String::new, |s| format!("script {}", s.name)),
        }
    }

    pub(super) fn set_key_slot(&mut self, slot: usize, key: Option<KeyBind>) {
        if let Some(k) = self.short_keys.get_mut(slot) {
            *k = key;
        } else if let Some(s) = self.user_scripts.get_mut(slot - N_ACTIONS) {
            s.key = key;
        }
    }

    /// Run the script whose key was pressed. This comes before the built-in
    /// commands and takes the key away from them, auto-repeat included: several
    /// also answer their key with Shift on top, so a script on `Ctrl+Shift+D`
    /// would duplicate as well.
    pub(super) fn user_script_keys(&mut self, ctx: &egui::Context) -> bool {
        if self.user_scripts.is_empty() || self.keys_taken(ctx) {
            return false;
        }
        let keys = self.bound_keys();
        let presses: Vec<(KeyBind, bool)> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| key_bind::press_event(e, i.modifiers))
                .filter_map(|(key, m, repeat)| Some((KeyBind::from_press(key, &m)?, repeat)))
                .collect()
        });
        let roll = self.piano_roll.as_ref().is_some_and(|r| r.focused);
        let mut run = None;
        for (press, repeat) in presses {
            let k = key_bind::effective(&keys, press);
            let Some(i) = keys[N_ACTIONS..].iter().position(|b| *b == Some(k)) else { continue };
            // A focused piano roll keeps its plain keys.
            let plain = !k.ctrl && !(egui::Key::F1..=egui::Key::F35).contains(&k.key);
            if (roll && plain) || self.widget_has_key(ctx, k.key) {
                continue;
            }
            ctx.input_mut(|inp| {
                let held = inp.modifiers;
                inp.events.retain(|e| {
                    key_bind::press_event(e, held).and_then(|(key, m, _)| KeyBind::from_press(key, &m)) != Some(press)
                });
            });
            if !repeat {
                run = run.or(Some(i));
            }
        }
        if let Some(i) = run {
            self.run_user_script(i);
        }
        run.is_some()
    }

    pub(super) fn user_script_runs(&self, i: usize) -> bool {
        self.running_script().is_some_and(|(path, _)| path == Path::new(&self.user_scripts[i].path))
    }

    /// Ask to run script `i`, or stop it if it runs.
    pub(super) fn run_user_script(&mut self, i: usize) {
        if self.user_script_runs(i) {
            self.run_script_action();
        } else if let Some((_, file)) = self.running_script() {
            self.status = format!("{file} is still running: stop it first");
        } else if self.pending_confirm.is_none() {
            let path = self.user_scripts[i].path.clone();
            self.ask_to_run_script(Path::new(&path));
        }
    }

    /// Pick a script and keep it as an action, under the name in its header.
    pub(super) fn add_user_script(&mut self) {
        let Some(path) = pick_script(self, "Add script action") else { return };
        self.note_dir("script", &path);
        self.script_error = None;
        let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        // The config is text. A lossy path would name another file.
        let Some(saved) = path.to_str() else {
            self.not_added(format!("error: {file}: slooper cannot save this file name, rename the file first"));
            return;
        };
        if let Some(s) = self.user_scripts.iter().find(|s| s.path == saved) {
            self.status = format!("{file} is already an action: \u{201c}{}\u{201d}", s.name);
            return;
        }
        let script = match std::fs::read_to_string(&path) {
            Ok(text) => crate::mcp::script::parse(&text).map_err(|e| e.render(&file)),
            Err(e) => Err(format!("error: {file}: cannot read script: {e}")),
        };
        let header = match script {
            Ok(s) => s.header.name.split_whitespace().collect::<Vec<_>>().join(" "),
            Err(e) => {
                self.not_added(e);
                return;
            }
        };
        let base = if header.is_empty() {
            path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
        } else {
            header
        };
        let mut name = base.clone();
        let mut n = 1;
        while self.user_scripts.iter().any(|s| s.name == name) {
            n += 1;
            name = format!("{base} {n}");
        }
        self.status =
            format!("added script \u{201c}{name}\u{201d} \u{b7} run it from the command palette or give it a key");
        self.user_scripts.push(UserScript { name, path: saved.into(), key: None });
        self.save_config();
    }

    fn not_added(&mut self, error: String) {
        self.script_failed("Script not added", error, "The list of scripts is unchanged.");
    }

    pub(super) fn remove_user_script(&mut self, i: usize) {
        let s = self.user_scripts.remove(i);
        // The slots after it moved.
        self.learning_slot = None;
        self.save_config();
        let undo = echo_key(&self.short_keys, MidiAction::Undo, "brings it back");
        self.status = format!("removed script \u{201c}{}\u{201d} \u{b7} the file stays on disk{undo}", s.name);
    }
}

/// The Settings rows: name, file, key, Remove. They share the columns of the
/// binding rows above.
pub(super) fn rows(ui: &mut egui::Ui, app: &mut App, lab_w: f32) {
    if app.user_scripts.is_empty() {
        return;
    }
    ui.label(crate::kit::dialog_note("scripts"));
    let mut remove = None;
    for i in 0..app.user_scripts.len() {
        let UserScript { name, path, .. } = app.user_scripts[i].clone();
        ui.horizontal(|ui| {
            let shown = fit_title(ui.ctx(), &name, lab_w, egui::TextStyle::Body);
            crate::kit::dialog_label(ui, egui::RichText::new(shown).weak(), lab_w);
            // As wide as a MIDI cell. After the key, Remove would leave the
            // window when the key is a long combo.
            let cell = egui::vec2(134.0, ui.spacing().interact_size.y);
            let (rect, _) = ui.allocate_exact_size(cell, egui::Sense::hover());
            let layout = egui::Layout::right_to_left(egui::Align::Center);
            let mut cell = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout));
            if cell
                .small_button("Remove")
                .on_hover_text("remove this script from the actions \u{b7} the file stays on disk")
                .clicked()
            {
                remove = Some(i);
            }
            let file = egui::Label::new(egui::RichText::new(file_name(&path)).weak()).truncate();
            cell.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(file).on_hover_text(format!("{name}\n{path}"));
            });
            ui.add_space(4.0);
            let key = app.script_key(i);
            key_cell(ui, app, N_ACTIONS + i, key);
        });
    }
    if let Some(i) = remove {
        app.remove_user_script(i);
    }
}
