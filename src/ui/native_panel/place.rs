//! v3950: where a native window goes back to. A spot is saved relative to its
//! display, so moving, rescaling or unplugging displays can't lose a window.
//! Everything here is in physical desktop pixels unless it says otherwise:
//! points mean something else on every display.
use super::*;
use crate::config::ExternalWin;
use egui::{Pos2, Rect, Vec2, vec2};

/// How long a window may take to arrive. Window managers place it late, and
/// crossing to a display with another scale moves it again. Also how long it
/// must rest before its spot counts as the user's choice.
const SETTLE_S: f64 = 0.5;
/// Room for the OS title bar, in display points.
const TITLE: f32 = 32.0;

#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) struct Display {
    pub name: String,
    pub area: Rect,
    pub scale: f32,
}

type Spot = (Option<Pos2>, Vec2);

#[derive(Clone)]
pub(in crate::ui) struct Track {
    corner: Option<Pos2>,
    until: f64,
    /// Placed from the saved spot: keep that spot until the user moves the
    /// window, so it goes home when its display is plugged in again.
    restored: bool,
    rest: Option<Spot>,
    moved: Option<f64>,
    /// Wayland: the display it is on. Another one later is the user's choice,
    /// if the displays didn't change.
    on: Option<String>,
    on_moved: Option<f64>,
}

/// None without an OS window (tests).
pub(in crate::ui) fn displays(frame: &eframe::Frame) -> Option<Vec<Display>> {
    Some(frame.winit_window()?.available_monitors().map(|m| {
        let (p, s) = (m.position(), m.size());
        Display {
            name: m.name().unwrap_or_default(),
            area: Rect::from_min_size(egui::pos2(p.x as f32, p.y as f32), vec2(s.width as f32, s.height as f32)),
            scale: (m.scale_factor() as f32).max(0.1),
        }
    }).filter(|d| d.area.is_positive()).collect())
}

/// The displays as of this frame. A change puts the windows outside back in
/// reach, or home again.
pub(in crate::ui) fn set_displays(ctx: &egui::Context, app: &mut App, now: Vec<Display>) {
    if app.displays == now {
        return;
    }
    app.displays = now;
    let open: Vec<usize> = app.native_panels.keys().copied().collect();
    for idx in open {
        let Some(win) = app.external_wins.get(&dock_hist_key(app, idx)) else { continue };
        let (corner, size) = place(win, &app.displays, home(ctx), ctx.zoom_factor());
        start(ctx, app, idx, corner, true);
        if corner.is_some() {
            if let Some(h) = app.native_panels.get_mut(&idx) {
                h.size = size;
            }
        }
    }
}

/// The middle of the main window.
fn home(ctx: &egui::Context) -> Option<Pos2> {
    let r = ctx.input(|i| i.viewport().outer_rect.or(i.viewport().inner_rect))?;
    Some(r.center() * ctx.pixels_per_point())
}

/// The corner (pixels) and size (GUI points) for a saved window. No corner:
/// the spot was never known (Wayland, see [`before_show`]).
fn place(win: &ExternalWin, displays: &[Display], home: Option<Pos2>, zoom: f32) -> Spot {
    let size = Vec2::from(win.size);
    let own = displays.iter().find(|d| !d.name.is_empty() && d.name == win.display);
    let main = || displays.iter().find(|d| home.is_some_and(|h| d.area.contains(h))).or(displays.first());
    let Some(d) = own.or_else(main).filter(|_| !win.display.is_empty()) else {
        return (None, size);
    };
    let px = zoom * d.scale;
    let bar = vec2(0.0, TITLE * d.scale);
    let corner = d.area.min + Vec2::from(win.pos) * d.scale;
    let title = Rect::from_min_size(corner, vec2(size.x * px, bar.y));
    let reachable = displays.iter().any(|o| {
        let r = o.area.intersect(title);
        r.width() >= (80.0 * d.scale).min(title.width()) && r.height() >= bar.y * 0.5
    });
    let same = own.is_some() && (d.area.size() / d.scale - Vec2::from(win.area)).abs().max_elem() < 1.0;
    if same && reachable {
        return (Some(corner), size);
    }
    let size = size.min((d.area.size() - bar) / px);
    let last = (d.area.max - size * px - bar).max(d.area.min);
    (Some(corner.clamp(d.area.min, last)), size)
}

fn start(ctx: &egui::Context, app: &mut App, idx: usize, corner: Option<Pos2>, restored: bool) {
    let until = ctx.input(|i| i.time) + SETTLE_S;
    app.native_track.insert(idx, Track { corner, until, restored, rest: None, moved: None, on: None, on_moved: None });
}

/// A window just went outside. Dropped: that is its new spot. Otherwise (the
/// menu) it returns to the last one, if it has one.
pub(super) fn opened(ctx: &egui::Context, app: &mut App, idx: usize, dropped: bool) {
    if !dropped && reopen(ctx, app, idx) {
        return;
    }
    let Some(&Host { position, size }) = app.native_panels.get(&idx) else { return };
    let ppp = ctx.pixels_per_point();
    let corner = position.map(|p| p * ppp);
    remember(app, idx, corner, size, ppp);
    let key = dock_hist_key(app, idx);
    app.external_wins.entry(key).or_default().wayland_display.clear();
    app.side_dirty = true;
    start(ctx, app, idx, corner, false);
}

/// Open `idx` outside at its saved spot. False if it was never there.
pub(in crate::ui) fn reopen(ctx: &egui::Context, app: &mut App, idx: usize) -> bool {
    let key = dock_hist_key(app, idx);
    let Some(win) = app.external_wins.get_mut(&key) else { return false };
    win.open = true;
    let (corner, size) = place(win, &app.displays, home(ctx), ctx.zoom_factor());
    let position = corner.map(|c| c / ctx.pixels_per_point());
    app.native_panels.insert(idx, Host { position, size });
    app.win_float_layers[idx] = None;
    start(ctx, app, idx, corner, true);
    true
}

/// Was `idx` outside when it was last open?
pub(in crate::ui) fn waiting(app: &App, idx: usize) -> bool {
    !app.external_wins.is_empty() && !app.native_panels.contains_key(&idx)
        && app.external_wins.get(&dock_hist_key(app, idx)).is_some_and(|w| w.open)
}

/// The window is back inside and stays there next time. Its spot is kept for
/// "open in separate window".
pub(in crate::ui) fn leave(app: &mut App, idx: usize) {
    app.native_panels.remove(&idx);
    app.native_track.remove(&idx);
    if app.external_wins.is_empty() || idx >= win_count(app) {
        return;
    }
    let key = dock_hist_key(app, idx);
    if let Some(w) = app.external_wins.get_mut(&key).filter(|w| w.open) {
        w.open = false;
        app.side_dirty = true;
    }
}

fn remember(app: &mut App, idx: usize, corner: Option<Pos2>, size: Vec2, ppp: f32) {
    let key = dock_hist_key(app, idx);
    let win = app.external_wins.entry(key).or_default();
    win.open = true;
    win.size = size.into();
    // Without a position (Wayland) the last known one stays.
    let Some(c) = corner else { return };
    let overlap = |d: &Display| {
        let r = d.area.intersect(Rect::from_min_size(c, size * ppp));
        if r.is_positive() { r.area() } else { 0.0 }
    };
    let on = app.displays.iter().filter(|d| !d.name.is_empty() && overlap(d) > 0.0)
        .max_by(|a, b| overlap(a).total_cmp(&overlap(b)));
    if let Some(d) = on {
        win.display = d.name.clone();
        win.pos = ((c - d.area.min) / d.scale).into();
        win.area = (d.area.size() / d.scale).into();
    }
}

/// On Wayland only the desktop knows positions. It puts a window back by name.
pub(super) fn before_show(app: &App, idx: usize) {
    #[cfg(target_os = "linux")]
    {
        let name = dock_hist_key(app, idx);
        let display = app.external_wins.get(&name).map(|w| w.wayland_display.clone()).unwrap_or_default();
        winit::platform::wayland::name_next_window(Some((app.window_session.clone(), name, display)));
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (app, idx);
}

pub(super) fn after_show(app: &mut App) {
    #[cfg(target_os = "linux")]
    {
        winit::platform::wayland::name_next_window(None);
        if let Some(id) = winit::platform::wayland::window_session_id().filter(|id| *id != app.window_session) {
            app.window_session = id;
            app.side_dirty = true;
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = app;
}

/// The display a window is on, which is all Wayland tells.
fn wayland_display(key: &str) -> Option<String> {
    #[cfg(test)]
    if let Some(on) = TEST_DISPLAY.with(|d| d.borrow().clone()) {
        return Some(on);
    }
    #[cfg(target_os = "linux")]
    return winit::platform::wayland::window_display(key);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = key;
        None
    }
}

#[cfg(test)]
thread_local! {
    pub(in crate::ui) static TEST_DISPLAY: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Save the display a Wayland window is on once the user took it there. Where
/// the desktop put it for want of its own display doesn't count.
fn track_display(ctx: &egui::Context, app: &mut App, idx: usize, now: f64) {
    let key = dock_hist_key(app, idx);
    let Some(on) = wayland_display(&key) else { return };
    let (Some(t), Some(win)) = (app.native_track.get_mut(&idx), app.external_wins.get_mut(&key)) else { return };
    if now < t.until || t.on.is_none() {
        t.on = Some(on);
        t.on_moved = None;
    } else if t.on.as_ref() == Some(&on) {
        t.on_moved = None;
    } else if now - *t.on_moved.get_or_insert(now) < SETTLE_S {
        ctx.request_repaint_after_secs(SETTLE_S as f32);
        return;
    } else {
        t.on = Some(on);
        t.on_moved = None;
        win.wayland_display.clear();
    }
    if now < t.until || !win.wayland_display.is_empty() {
        return;
    }
    win.wayland_display = t.on.clone().unwrap_or_default();
    app.side_dirty = true;
}

/// After the child painted: bring it to its spot, then follow the user.
pub(super) fn track(ctx: &egui::Context, app: &mut App, idx: usize) {
    let id = viewport(idx);
    let (at, size, ppp, away) = ctx.input_for(id, |i| {
        let (v, ppp) = (i.viewport(), i.pixels_per_point());
        let away = [v.minimized, v.maximized, v.fullscreen].contains(&Some(true));
        (v.outer_rect.map(|r| r.min * ppp), i.viewport_rect().size(), ppp, away)
    });
    let now = ctx.input(|i| i.time);
    track_display(ctx, app, idx, now);
    #[cfg(target_os = "linux")]
    {
        let key = dock_hist_key(app, idx);
        if let Some(win) = app.external_wins.get(&key) {
            winit::platform::wayland::set_window_home(&key, &win.wayland_display);
        }
    }
    let saved = app.native_panels.get(&idx).map(|h| h.size);
    let Some(t) = app.native_track.get_mut(&idx).filter(|_| !away) else { return };
    if now < t.until || (t.restored && t.rest.is_none()) {
        if let Some((want, _)) = t.corner.zip(at).filter(|(w, a)| (*w - *a).abs().max_elem() > 2.0) {
            // In the child's own scale, which changes when it crosses over.
            ctx.send_viewport_cmd_to(id, egui::ViewportCommand::OuterPosition(want / ppp));
        }
        // Sway takes its borders off the size of a window we sent to a display.
        if let Some(want) = saved.filter(|w| t.restored && at.is_none() && (*w - size).abs().max_elem() > 1.0) {
            ctx.send_viewport_cmd_to(id, egui::ViewportCommand::InnerSize(want));
        }
        t.rest = t.restored.then_some((at, size));
        ctx.request_repaint_after_secs((t.until - now).max(0.0) as f32);
        return;
    }
    let same = |a: Spot| {
        (a.1 - size).abs().max_elem() <= 1.0 && match (a.0, at) {
            (Some(a), Some(b)) => (a - b).abs().max_elem() <= 2.0,
            (a, b) => a == b,
        }
    };
    if !t.rest.is_some_and(same) {
        t.rest = Some((at, size));
        t.moved = Some(now);
        ctx.request_repaint_after_secs(SETTLE_S as f32);
    } else if t.moved.is_some_and(|m| now - m >= SETTLE_S) {
        // Only once at rest. When a display is unplugged, the desktop may move
        // the window before we hear of it; that is not the user's choice.
        t.moved = None;
        remember(app, idx, at, size, ppp);
        app.side_dirty = true;
    }
}
