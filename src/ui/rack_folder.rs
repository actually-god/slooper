//! v1360 (card t_6d83ae05): the folder a rack row lives in. One label, one
//! elision and one painter for disk rows and project-asset rows, so two
//! same-named files stay apart without hovering.

use eframe::egui;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn parts(p: &str) -> Vec<&str> {
    p.trim().split(['/', '\\']).filter(|c| !c.is_empty()).collect()
}

/// Each rack folder's shortest trailing name that no other rack folder
/// shares: `samples`, or `drive-a/samples` next to `drive-b/samples`.
/// Returns `(folder path, label)` pairs.
pub(crate) fn root_labels<'a>(roots: impl Iterator<Item = &'a str>) -> Vec<(String, String)> {
    let roots: Vec<&str> = roots.collect();
    let split: Vec<Vec<&str>> = roots.iter().map(|r| parts(r)).collect();
    roots
        .iter()
        .zip(&split)
        .map(|(root, mine)| {
            let mut n = 1;
            while n < mine.len()
                && split
                    .iter()
                    .any(|o| o != mine && o.ends_with(&mine[mine.len() - n..]))
            {
                n += 1;
            }
            let label = mine[mine.len().saturating_sub(n)..].join("/");
            (root.to_string(), label)
        })
        .collect()
}

/// The folder shown for a file in `parent`: `<rack label>/<sub-folders>`
/// inside a rack folder (the innermost one wins), else the whole folder
/// with the home directory written as `~`.
pub(crate) fn folder_label(parent: &Path, roots: &[(String, String)], home: &Path) -> String {
    let inside = roots
        .iter()
        .filter_map(|(root, label)| {
            let rel = parent.strip_prefix(root.trim()).ok()?;
            Some((root.trim().len(), label, rel))
        })
        .max_by_key(|(len, ..)| *len);
    if let Some((_, label, rel)) = inside {
        let mut out = label.clone();
        for c in rel.components() {
            out.push('/');
            out.push_str(&c.as_os_str().to_string_lossy());
        }
        return out;
    }
    match parent.strip_prefix(home) {
        Ok(rel) if !home.as_os_str().is_empty() => Path::new("~")
            .join(rel)
            .to_string_lossy()
            .trim_end_matches(['/', '\\'])
            .replace('\\', "/"),
        _ => parent.to_string_lossy().replace('\\', "/"),
    }
}

/// Folder labels for the rows, rebuilt only when the rack or the asset table
/// changes: the rack folders' own labels, and every folder a row can show.
#[derive(Default)]
pub(crate) struct Folders {
    key: (u64, u64, usize),
    roots: Vec<(String, String)>,
    home: PathBuf,
    /// Short labels two different folders would share; those show in full.
    collided: BTreeSet<String>,
    pub(crate) labels: BTreeSet<String>,
}

impl Folders {
    pub(crate) fn refresh<'a>(
        &mut self,
        key: (u64, u64, usize),
        roots: impl Iterator<Item = &'a str>,
        files: impl Iterator<Item = &'a Path>,
    ) {
        if self.key == key {
            return;
        }
        self.key = key;
        self.roots = root_labels(roots);
        self.home = crate::paths::home_dir();
        let parents: std::collections::HashSet<&Path> =
            files.filter_map(Path::parent).collect();
        self.labels = BTreeSet::new();
        self.collided = BTreeSet::new();
        for p in parents.iter().filter(|p| !p.as_os_str().is_empty()) {
            let label = folder_label(p, &self.roots, &self.home);
            if !self.labels.insert(label.clone()) {
                self.collided.insert(label);
            }
        }
        for p in &parents {
            if self.collided.contains(&folder_label(p, &self.roots, &self.home)) {
                self.labels.insert(folder_label(p, &[], &self.home));
            }
        }
    }

    /// The label of the folder `file` lives in.
    pub(crate) fn of(&self, file: &Path) -> String {
        let Some(p) = file.parent().filter(|p| !p.as_os_str().is_empty()) else {
            return "no folder".to_string();
        };
        let label = folder_label(p, &self.roots, &self.home);
        if self.collided.contains(&label) {
            folder_label(p, &[], &self.home)
        } else {
            label
        }
    }
}

/// The longest tail of `s` that `ok` accepts, `""` when none does.
fn longest_tail<'a>(s: &'a str, ok: impl Fn(&str) -> bool) -> &'a str {
    s.char_indices()
        .map(|(i, _)| &s[i..])
        .find(|t| ok(t))
        .unwrap_or("")
}

/// Cut `label` to `max_w`, from the left. When the cut text would also be the
/// end of another folder in `others`, the window moves to where the two
/// differ and the shared end is cut instead.
pub(crate) fn fit_label(
    label: &str,
    others: &BTreeSet<String>,
    max_w: f32,
    width: impl Fn(&str) -> f32,
) -> String {
    const CUT: char = '\u{2026}';
    let fits = |s: &str| width(s) <= max_w;
    if fits(label) {
        return label.to_string();
    }
    let tail = longest_tail(label, |t| fits(&format!("{CUT}{t}")));
    let cut = format!("{CUT}{tail}");
    // Characters the closest look-alike shares with the end of `label`.
    let same = others
        .iter()
        .filter(|o| o.as_str() != label && o.ends_with(tail))
        .map(|o| {
            o.chars()
                .rev()
                .zip(label.chars().rev())
                .take_while(|(a, b)| a == b)
                .count()
        })
        .max();
    let Some(same) = same else {
        return cut;
    };
    let Some((differ, _)) = label.char_indices().rev().nth(same) else {
        return cut;
    };
    // Start at the differing folder's name; move right only while the
    // differing character still falls outside the window.
    let mut start = label[..differ].rfind('/').map_or(0, |i| i + 1);
    loop {
        let lead = if start > 0 { "\u{2026}" } else { "" };
        let rest = &label[start..];
        if fits(&format!("{lead}{rest}")) {
            return format!("{lead}{rest}");
        }
        let end = rest
            .char_indices()
            .map(|(i, c)| i + c.len_utf8())
            .take_while(|&i| fits(&format!("{lead}{}{CUT}", &rest[..i])))
            .last()
            .unwrap_or(0);
        if start + end > differ {
            return format!("{lead}{}{CUT}", &rest[..end]);
        }
        match rest.chars().next() {
            Some(c) if start < differ => start += c.len_utf8(),
            _ => return cut,
        }
    }
}

/// Font of the folder column: the row's kind badge size.
fn font() -> egui::FontId {
    egui::FontId::proportional(9.0)
}

fn text_width(ui: &egui::Ui, id: &egui::FontId, s: &str) -> f32 {
    ui.ctx()
        .fonts_mut(|f| s.chars().map(|c| f.glyph_width(id, c)).sum())
}

/// Where the folder column ends: left of the widest kind badge.
fn column_end(ui: &egui::Ui, row_right: f32) -> f32 {
    row_right - 5.0 - text_width(ui, &font(), "AUDIO") - 6.0
}

/// Width the row name may use in a row `row_w` wide. A long name leaves the
/// folder at least 45 % of the line; a short folder gives its room back.
pub(crate) fn name_budget(ui: &egui::Ui, row_w: f32, folder: &str) -> f32 {
    let line = column_end(ui, row_w) - ui.spacing().button_padding.x - 6.0;
    let folder_w = text_width(ui, &font(), folder).min(line * 0.45);
    (line - folder_w).max(40.0)
}

/// Folder text tone for a row state: the theme's weak caption at rest
/// (4.07:1 dark, 4.0:1 light on the panel), full text while hovered (weak
/// text would drop under 3:1 on the hover fill) and the selection text on a
/// selected row.
pub(crate) fn tone(v: &egui::Visuals, selected: bool, hovered: bool) -> egui::Color32 {
    if selected {
        v.selection.stroke.color
    } else if hovered {
        v.widgets.hovered.fg_stroke.color
    } else {
        v.weak_text_color()
    }
}

/// Paint `folder` right-aligned before the kind badge, after the row's name.
/// Painted into the row rect like the badge: no layout width, no hit area.
pub(crate) fn paint(
    ui: &egui::Ui,
    row: &egui::Response,
    name: &str,
    folder: &str,
    others: &BTreeSet<String>,
    selected: bool,
) {
    let hovered = row.contains_pointer();
    let row = row.rect;
    let small = egui::TextStyle::Small.resolve(ui.style());
    let start = row.min.x + ui.spacing().button_padding.x + text_width(ui, &small, name) + 6.0;
    let end = column_end(ui, row.max.x);
    let text = fit_label(folder, others, end - start, |s| text_width(ui, &font(), s));
    // No room left at all: never paint over the name.
    if text_width(ui, &font(), &text) > end - start {
        return;
    }
    let color = tone(ui.visuals(), selected, hovered);
    ui.painter().text(
        egui::pos2(end, row.center().y),
        egui::Align2::RIGHT_CENTER,
        text,
        font(),
        color,
    );
}
