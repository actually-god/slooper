//! v3630 (card t_814f60d2): the search box of a picker window. The rack's
//! search key opens it while that window is the one in use, which is the
//! window opened or clicked last; otherwise the key still searches the rack.
//! v3690: FX chain windows have one too. It finds effects to add.

use super::*;

/// The search of one open window, in [`App::win_finds`] under its kind.
#[derive(Default)]
pub(super) struct WinFind {
    /// `None` = no search box.
    query: Option<String>,
    /// Take the keyboard on the next paint.
    focus: bool,
    /// The window was opened or clicked last.
    in_use: bool,
    /// Its body was painted this frame.
    live: bool,
    /// And in the frame before.
    was_live: bool,
}

/// What the search box says to the list below it.
pub(super) struct FindRow {
    /// Trimmed and in lower case; empty = show everything.
    pub(super) query: String,
    /// It changed this frame.
    pub(super) retyped: bool,
}

impl FindRow {
    /// The status text for a query that is not empty.
    pub(super) fn found(&self, what: &str, hits: usize) -> String {
        match hits {
            0 => format!("{what} search \u{b7} no match for \u{201c}{}\u{201d}", self.query),
            _ => format!("{what} search \u{b7} {hits} match(es)"),
        }
    }
}

/// What the search of window `kind` looks for.
fn sought(kind: DynKind) -> &'static str {
    if matches!(kind, DynKind::Chain(_)) { "effect" } else { "synth" }
}

impl App {
    /// Once a frame, before the windows paint: forget closed windows and see
    /// which window a press lands on.
    pub(super) fn win_finds_begin(&mut self, ctx: &egui::Context) {
        let mut finds = std::mem::take(&mut self.win_finds);
        finds.retain(|kind, _| dyn_open(self, *kind));
        let press = ctx.input(|i| i.pointer.interact_pos().filter(|_| i.pointer.any_pressed()));
        // A press in a menu is not a press on the window behind it.
        let press = press
            .filter(|p| ctx.layer_id_at(*p).is_none_or(|l| l.order != egui::Order::Foreground));
        for (kind, find) in &mut finds {
            find.was_live = std::mem::take(&mut find.live);
            if let Some(p) = press {
                find.in_use = self.dyn_win_under(ctx, *kind, p);
            }
        }
        self.win_finds = finds;
    }

    /// Is `p` on window `kind`, and not on a window that covers it?
    pub(super) fn dyn_win_under(&self, ctx: &egui::Context, kind: DynKind, p: egui::Pos2) -> bool {
        let Some(n) = self.dyn_wins.iter().position(|w| w.kind == kind) else {
            return false;
        };
        let idx = 4 + n;
        let top = ctx.layer_id_at(p).filter(|l| l.order == egui::Order::Middle);
        if !is_docked(self, idx) {
            return top.is_some() && self.win_float_layers.get(idx).copied().flatten() == top;
        }
        let [x, y, w, h] = self.dock_rects.get(idx).copied().unwrap_or_default();
        let panel = egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h));
        top.is_none() && w > 8.0 && panel.contains(p)
    }

    /// Window `kind` came to the front, so the search key is for it.
    pub(super) fn win_find_use(&mut self, kind: DynKind) {
        for (k, find) in &mut self.win_finds {
            find.in_use = *k == kind;
        }
    }

    /// The search key: open the box of the window in use, else of the rack.
    pub(super) fn open_search(&mut self, ctx: &egui::Context) {
        let Some(kind) = self.win_finds.iter().find_map(|(&k, f)| (f.in_use && f.live).then_some(k)) else {
            return self.open_rack_search();
        };
        self.start_find(ctx, kind);
    }

    /// The native child owns the key even before its first pointer press.
    pub(super) fn picker_search_keys(&mut self, ctx: &egui::Context, kind: DynKind) {
        if self.search_key(ctx) {
            self.start_find(ctx, kind);
        } else if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && !crate::kit::close_popup(ctx) {
            if let Some(f) = self.win_finds.get_mut(&kind) {
                f.query = None;
            }
        }
    }

    fn start_find(&mut self, ctx: &egui::Context, kind: DynKind) {
        let find = self.win_finds.entry(kind).or_default();
        crate::kit::close_popup(ctx); // the window's own dropdown would cover the box
        find.query.get_or_insert_default();
        find.focus = true;
        self.status = format!("{} search \u{b7} type to filter, Esc closes", sought(kind));
    }

    /// The rack's search took the keyboard.
    pub(super) fn win_finds_rest(&mut self) {
        self.win_finds.values_mut().for_each(|f| f.in_use = false);
    }

    /// Only the window in use can claim Escape ahead of the rack.
    pub(super) fn escape_win_find(&mut self) -> bool {
        let open = |f: &WinFind| f.live && f.in_use && f.query.is_some();
        let Some((kind, find)) = self.win_finds.iter_mut().find(|(_, f)| open(f)) else {
            return false;
        };
        find.query = None;
        self.status = format!("{} search closed", sought(*kind));
        true
    }

    /// The search box of window `kind`, pinned above its list. Paints nothing
    /// while it is closed. Call it every time the window's body paints.
    pub(super) fn win_find_row(&mut self, ui: &mut egui::Ui, kind: DynKind) -> FindRow {
        let shown = self.win_finds.get(&kind).is_some_and(|f| f.was_live || f.live);
        self.win_finds.entry(kind).or_default().live = true;
        if !shown {
            self.win_find_use(kind); // just opened, or back from behind a tab
        }
        let find = self.win_finds.entry(kind).or_default();
        let Some(text) = find.query.as_mut() else {
            return FindRow { query: String::new(), retyped: false };
        };
        let (retyped, close) = crate::kit::search_row(
            ui,
            egui::Id::new(("win_find_box", kind)),
            text,
            std::mem::take(&mut find.focus),
            "name or type",
            if matches!(kind, DynKind::Chain(_)) {
                "List the effects to add whose row contains these words"
            } else {
                "Show only synthesizers whose row contains these words"
            },
        );
        let query = text.trim().to_lowercase();
        if close {
            find.query = None;
            self.status = format!("{} search closed", sought(kind));
            return FindRow { query: String::new(), retyped: false };
        }
        FindRow { query, retyped }
    }
}
