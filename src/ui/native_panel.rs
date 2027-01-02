//! Native hosts. The root owns window layout and the app; eframe lends each
//! child a Ui synchronously, with its own input and clip.
use super::*;

pub(super) mod place;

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

pub(super) fn available(ctx: &egui::Context, app: &App, idx: usize) -> bool {
    // Embedded plugin containers have their own native detach protocol.
    !ctx.embed_viewports() && (idx < 4 || !matches!(
        app.dyn_wins[idx - 4].kind, DynKind::Vst(_) | DynKind::VstFx(..) | DynKind::Params(None)
    ))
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
    place::opened(ctx, app, idx, drop.is_some());
    ctx.request_repaint();
}

fn focus_search(app: &mut App, idx: usize) {
    if let Some(s) = app.rack_search.as_mut().filter(|_| idx == 0) {
        s.focus = true;
    }
}

pub(super) fn show(ctx: &egui::Context, app: &mut App, idx: usize, host: Host) {
    show_body(ctx, app, idx, host, |app, ui| window_body(ui, app, idx));
}

// The registry slot stays with an editor even when its chain row is renumbered.
pub(super) fn viewport(idx: usize) -> egui::ViewportId {
    egui::ViewportId::from_hash_of(("panel", idx))
}

// The root observes history before each child paints. Keep the previous
// child pass's drag together until it sees release.
pub(super) fn editing(ctx: &egui::Context, app: &App) -> bool {
    app.native_panels.keys().any(|&i| ctx.input_for(viewport(i), |v| v.pointer.any_down()))
}

// Immediate viewports can repeat a sizing pass. Borrow the owner each time and
// return the final pass's response, just like the in-app floating scaffold.
pub(super) fn show_body<R>(
    ctx: &egui::Context, app: &mut App, idx: usize, host: Host,
    mut body: impl FnMut(&mut App, &mut egui::Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let id = viewport(idx);
    let builder = host.builder(win_title(app, idx)).with_min_inner_size(win_min_size(app, idx));
    let mut dock = false;
    let asked = app.asks_in_main();
    place::before_show(app, idx);
    let response = ctx.show_viewport_immediate(id, builder, |ui, _| {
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
        if idx >= 4 {
            let kind = app.dyn_wins[idx - 4].kind;
            if matches!(kind, DynKind::Chain(_) | DynKind::Synths(_)) {
                app.picker_search_keys(child, kind);
            }
        }
        // The wizard and the switch listener swallow this window's keys too.
        let learning = idx == 1 && app.value_learn_keys(child);
        // v4140: what it paints is placed in this window, not in the main one.
        let mut geom = MixGeom::default();
        geom.protected.enabled = app.mix_geom.protected.enabled;
        let root_geom = std::mem::replace(&mut app.mix_geom, geom);
        // A child hover must never arm Delete at the same coordinates in the
        // arranger (or another editor). Resolve the child key after painting.
        let root_hover = app.del_hover.take();
        let response = egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                dock |= ui.small_button("dock").on_hover_text("Dock into the last slot").clicked();
                if idx == 3 {
                    mixer_link_toggle(ui, app); // in the title bar of a float
                }
            });
            ui.push_id(id, |ui| Some(body(app, ui))).inner
        });
        app.value_menu_popup(ui);
        app.theme_overlay(ui.ctx());
        app.mix_geom = root_geom;
        if idx == 3 {
            app.mix_panel_rect = egui::Rect::NOTHING;
        }
        let child = ui.ctx();
        if idx > 0 && !learning && !app.keys_taken(child) {
            let kind = idx.checked_sub(4).map(|n| app.dyn_wins[n].kind);
            let delete = child.input(|i| key_presses(i).any(|p| {
                app.is_delete_key(key_bind::effective(&app.short_keys, p))
            }));
            if delete {
                if kind == Some(DynKind::Auto) {
                    if let Some(p) = child.pointer_hover_pos() {
                        app.delete_key_auto_node(p);
                    }
                } else if kind != Some(DynKind::Roll) {
                    app.delete_key_hover_target();
                }
            }
        }
        app.del_hover = root_hover;
        response
    });
    // Its dialogs are in the main window: the keyboard goes with them.
    if !asked && app.asks_in_main() {
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }
    place::after_show(app);
    place::track(ctx, app, idx);
    if dock {
        place::leave(app, idx);
        dock_last(app, idx);
        focus_search(app, idx);
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }
    response
}

impl crate::kit::ConfirmAsk {
    /// Like a panel, place once in desktop coordinates; unlike a panel,
    /// the confirmation is fixed to its measured size and never docks.
    pub(crate) fn native_builder(&self, ctx: &egui::Context, rect: egui::Rect) -> egui::ViewportBuilder {
        Host::at_drop(ctx, Some(rect.min), rect.size()).builder(self.title).with_resizable(false)
    }
}
