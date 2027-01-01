//! v2640 (card t_dd2b9987): fade curves the user saved by name, one JSON file
//! each. They have a folder of their own because an automation preset can go
//! up and down, which a fade cannot. A sample stores the curvature it was
//! given, never the name, so deleting a curve changes no sample.

use crate::sample_edit::{Curve, FadeShape};
use egui::{Id, Popup, PopupCloseBehavior, Response, Ui};
use std::path::PathBuf;

#[derive(serde::Serialize, serde::Deserialize)]
struct Saved {
    /// See `SampleEdit::fade_in_curvature`.
    curvature: f32,
}

fn dir() -> PathBuf {
    crate::paths::data_dir().join("fade curves")
}

fn path(name: &str) -> PathBuf {
    dir().join(format!("{name}.json"))
}

fn list() -> Vec<String> {
    crate::presetbar::PresetStore::json(dir()).list()
}

fn load(name: &str) -> Option<f32> {
    let raw = std::fs::read_to_string(path(name)).ok()?;
    // The range the dot reaches, whatever a hand-edited file says.
    let max = crate::midipat::NB_MAX_C;
    serde_json::from_str::<Saved>(&raw).ok().map(|s| s.curvature.clamp(-max, max))
}

/// Returns the name it was saved under, or why it was not saved. Never
/// replaces a file.
fn save(typed: &str, curvature: f32) -> Result<String, String> {
    if !typed.chars().any(char::is_alphanumeric) {
        return Err("fade curve: type a name first (letters or digits)".into());
    }
    let name = crate::fx::sanitize_preset_name(typed);
    // Windows file names ignore case, so a name differing only in case is taken.
    let taken = |other: &str| other.to_lowercase() == name.to_lowercase();
    if Curve::ALL.into_iter().map(Curve::name).chain([FadeShape::Custom(0.0).name()]).any(taken) {
        return Err(format!("fade curve: \u{201c}{name}\u{201d} is a built-in curve \u{b7} type another name"));
    }
    let exists = || format!("fade curve \u{201c}{name}\u{201d} already exists \u{b7} type another name, or delete that one first");
    if list().iter().any(|n| taken(n)) {
        return Err(exists());
    }
    let write = || {
        let json = serde_json::to_vec_pretty(&Saved { curvature })?;
        std::fs::create_dir_all(dir())?;
        let mut file = std::fs::File::create_new(path(&name))?;
        // Half a file would only block the name.
        std::io::Write::write_all(&mut file, &json).inspect_err(|_| drop(std::fs::remove_file(path(&name))))
    };
    match write() {
        Ok(()) => Ok(name),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(exists()),
        Err(e) => Err(format!("fade curve save failed: {e}")),
    }
}

fn echo_id() -> Id {
    Id::new("fade-curve-echo")
}

/// The curve menu draws from the edit record alone, so what it has to say
/// waits here for the caller that owns the status line.
fn say(ui: &Ui, text: String) {
    ui.data_mut(|d| d.insert_temp(echo_id(), text));
}

pub(super) fn take_echo(ctx: &egui::Context) -> Option<String> {
    ctx.data_mut(|d| d.remove_temp(echo_id()))
}

/// The user's part of a fade's curve menu: the saved curves that `find` shows,
/// then the row that saves the current one, whatever the search. `label` names
/// the fade. Returns the curve picked.
pub(super) fn menu(ui: &mut Ui, find: &crate::kit::MenuFilter, label: &str, shape: FadeShape) -> Option<FadeShape> {
    let mut picked = None;
    let mut names = list();
    names.retain(|n| find.shows(n));
    if !names.is_empty() && Curve::ALL.into_iter().any(|c| find.shows(c.name())) {
        ui.separator();
    }
    for name in &names {
        let saved = load(name).map(FadeShape::Custom);
        let row = ui.selectable_label(saved == Some(shape), name)
            .on_hover_text("a fade curve you saved \u{b7} right-click to delete it");
        if row.clicked() {
            picked = saved;
            say(ui, match saved {
                Some(s) => format!("{label}: curve \u{201c}{name}\u{201d} applied \u{b7} {}", s.label()),
                None => format!("fade curve \u{201c}{name}\u{201d} is unreadable \u{b7} {label} unchanged"),
            });
            ui.close();
        }
        delete_menu(ui, &row, name);
    }
    find.end_of_choices(ui);
    ui.separator();
    save_row(ui, shape);
    picked
}

fn save_row(ui: &mut Ui, shape: FadeShape) {
    let draft = ui.id().with("fade-curve-name");
    let mut name: String = ui.data(|d| d.get_temp(draft)).unwrap_or_default();
    let custom = match shape {
        FadeShape::Custom(c) => Some(c),
        FadeShape::Preset(_) => None,
    };
    const NEEDS_CUSTOM: &str = "this fade uses a built-in curve \u{b7} drag the dot on it in the sample editor, then save your own";
    ui.horizontal(|ui| {
        ui.add_enabled(custom.is_some(), egui::TextEdit::singleline(&mut name)
            .id_salt("fade-curve-name")
            .desired_width(crate::kit::SE_EXPORT_NAME_W)
            .char_limit(48)
            .hint_text("new curve name"))
            .on_disabled_hover_text(NEEDS_CUSTOM);
        let save_button = ui.add_enabled(custom.is_some(), egui::Button::new("save curve"))
            .on_hover_text("save this fade's curve under that name, for either fade of any sample")
            .on_disabled_hover_text(NEEDS_CUSTOM);
        if let Some(c) = custom.filter(|_| save_button.clicked()) {
            say(ui, match save(&name, c) {
                Ok(saved) => {
                    name.clear();
                    format!("fade curve \u{201c}{saved}\u{201d} saved")
                }
                Err(why) => why,
            });
        }
    });
    ui.data_mut(|d| d.insert_temp(draft, name));
}

/// Right-click a saved curve to delete it, as in the automation manager. egui
/// keeps one memory-backed popup per viewport and the curve menu is that one,
/// so this one keeps its own state: the curve, where, and the last frame drawn.
fn delete_menu(ui: &Ui, row: &Response, name: &str) {
    let id = ui.id().with("fade-curve-delete");
    let frame = ui.ctx().cumulative_frame_nr();
    if let Some(at) = row.interact_pointer_pos().filter(|_| row.secondary_clicked()) {
        ui.data_mut(|d| d.insert_temp(id, (name.to_owned(), at, frame)));
    }
    // One not drawn last frame went away with the curve menu.
    let state = ui.data(|d| d.get_temp::<(String, egui::Pos2, u64)>(id));
    let Some((_, at, _)) = state.filter(|(n, _, last)| n == name && frame.saturating_sub(*last) <= 1) else {
        return;
    };
    let mut open = true;
    crate::kit::own_popup(ui.ctx(), &mut open, |open| Popup::menu(row)
        // Its own per curve: a right-click on another one opens there.
        .id(id.with(name))
        .open_bool(open)
        .at_position(at)
        .close_behavior(PopupCloseBehavior::CloseOnClick)
        .show(crate::kit::scrolled(|ui| {
            if ui.button(egui::RichText::new("delete curve").color(crate::kit::active_palette().destroy))
                .on_hover_text("delete this saved curve \u{b7} samples that use it keep their shape")
                .clicked()
            {
                say(ui, match std::fs::remove_file(path(name)) {
                    Ok(()) => format!("fade curve \u{201c}{name}\u{201d} deleted \u{b7} samples that use it keep their shape"),
                    Err(e) => format!("fade curve \u{201c}{name}\u{201d} not deleted: {e}"),
                });
            }
        })));
    ui.data_mut(|d| {
        if open {
            d.insert_temp(id, (name.to_owned(), at, frame));
        } else {
            d.remove_temp::<(String, egui::Pos2, u64)>(id);
        }
    });
}

#[cfg(test)]
#[path = "v2640_saved_fade_curves_tests.rs"]
mod tests;

// v3350: the curve dropdown has a search box.
#[cfg(test)]
#[path = "v3350_fade_curve_search_tests.rs"]
mod search_tests;
