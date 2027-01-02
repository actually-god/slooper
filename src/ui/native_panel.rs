//! Session-only native hosts. The root owns window layout and the app;
//! eframe lends each child a Ui synchronously, with its own input and clip.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Host {
    // Initial desktop geometry only. Never chase the root after the handoff.
    position: Option<egui::Pos2>,
    size: egui::Vec2,
}

impl Host {
    pub(super) fn at_drop(ctx: &egui::Context, drop: Option<egui::Pos2>, size: egui::Vec2) -> Self {
        // X11/Windows expose the root's desktop origin. Wayland doesn't:
        // leave placement to the compositor and keep OS decorations for moving.
        let position = drop.and_then(|p| ctx.input(|i| i.viewport().inner_rect.map(|r| r.min + p.to_vec2())));
        Self { position, size }
    }

    pub(super) fn builder(self, title: impl Into<String>) -> egui::ViewportBuilder {
        let mut builder = egui::ViewportBuilder::default()
            .with_title(title)
            .with_active(true)
            .with_inner_size(self.size);
        if let Some(p) = self.position {
            builder = builder.with_position(p);
        }
        builder
    }
}

pub(super) fn available(ctx: &egui::Context, idx: usize) -> bool {
    idx == 0 && !ctx.embed_viewports()
}

pub(super) fn detach(ctx: &egui::Context, app: &mut App, idx: usize, drop: Option<egui::Pos2>) {
    if is_docked(app, idx) {
        let [x, y, ..] = app.dock_rects[idx];
        undock_to(app, idx, [x, y]);
    } else if let Some((_, grab)) = app.free_drag {
        // Leave the in-app float where the drag began, not off screen.
        let [x, y] = app.drag_press_pt;
        let r = win_rect_mut(app, idx);
        r[0] = x - grab[0];
        r[1] = y - grab[1];
    }
    let [_, _, w, h] = win_rect(app, idx);
    let size = egui::vec2(w.max(def_w(idx)), h.max(def_h(idx)));
    app.native_panels.insert(idx, Host::at_drop(ctx, drop, size));
    app.win_float_layers[idx] = None;
    focus_search(app, idx);
    ctx.request_repaint();
}

fn focus_search(app: &mut App, idx: usize) {
    if let Some(s) = app.rack_search.as_mut().filter(|_| idx == 0) {
        s.focus = true;
    }
}

pub(super) fn show(ctx: &egui::Context, app: &mut App, idx: usize, host: Host) {
    let id = egui::ViewportId::from_hash_of(("panel", dock_hist_key(app, idx)));
    let builder = host.builder(win_title(app, idx)).with_min_inner_size(win_min_size(app, idx));
    let mut dock = false;
    ctx.show_viewport_immediate(id, builder, |ui, _| {
        let child = ui.ctx();
        dock |= child.input(|i| i.viewport().close_requested());
        // Don't run the root's history/transport/gesture tick a second time.
        if idx == 0 {
            if app.search_key(child) {
                app.open_rack_search();
            }
            if child.input(|i| i.key_pressed(egui::Key::Escape)) && !crate::kit::close_popup(child) {
                app.close_rack_search();
            }
            if app.rack_search.as_mut().is_some_and(|s| std::mem::take(&mut s.raise)) {
                child.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
        }
        egui::CentralPanel::default().show(ui, |ui| {
            dock |= ui.small_button("dock").on_hover_text("Dock into the last slot").clicked();
            window_body(ui, app, idx);
        });
    });
    if dock {
        app.native_panels.remove(&idx);
        dock_last(app, idx);
        focus_search(app, idx);
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }
}

impl crate::kit::ConfirmAsk {
    /// Like a panel, place once in desktop coordinates; unlike a panel,
    /// the confirmation is fixed to its measured size and never docks.
    pub(crate) fn native_builder(&self, ctx: &egui::Context, rect: egui::Rect) -> egui::ViewportBuilder {
        Host::at_drop(ctx, Some(rect.min), rect.size()).builder(self.title).with_resizable(false)
    }
}
