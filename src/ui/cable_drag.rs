//! v387 (card t_b470fb82): drag a patch cable between track jack plates,
//! then choose Route or Sidechain (and which effect) in a chooser at the
//! drop point.
//!
//! SEAM (docs/themes/analog.md § Patch cables — Interactivity): the theme
//! engine stays input-free (the cable layer allocates no widget, pinned by
//! `v358_cables_never_intercept_input_and_yield_to_popups`). The gesture
//! lives HERE, App-side: `ui.interact` zones over the RECORDED jack-plate
//! rects (`MixGeom::strip_jack` / `column_jack`), the rubber band + target
//! rings painted on a Foreground layer painter (no widget), and the chooser
//! rows ARE the Route / SC popup rows (`route_track_row`, `sc_track_row`,
//! `sc_slot_row` — law 6, one renderer) so every write rides the existing
//! seams (`route_apply_toggle`, `sc_apply_toggle`, `sc_slot_apply_toggle`)
//! and echoes their ONE status line. Gated on the active overlay drawing
//! jack plates (`OverlayDoc::draws_jacks`): built-in = no zone, no state.
//! Sender = the OUT side, receiver = the IN side, whichever way it is
//! dragged. The normalled track -> master route stays on the Route popup.

use super::*;
use crate::arrange::LabelForm;

/// A cable being dragged: the pressed track + which half of its plate was
/// pressed (OUT = the sender side). `frame` = the last frame a mixer body
/// serviced it (stale-state guard, see `cable_drag_stale_guard`).
#[derive(Clone, Copy, Debug)]
pub(super) struct Drag {
    pub from: usize,
    pub from_out: bool,
    pub frame: u64,
}

/// The chooser opened by a drop: sender track, receiver track, drop point.
#[derive(Clone, Copy, Debug)]
pub(super) struct Choose {
    pub snd: usize,
    pub rcv: usize,
    pub at: egui::Pos2,
    pub frame: u64,
}

/// The two halves of a jack plate: (OUT half, IN half). Strip plates are
/// vertical (OUT on top), column plates horizontal (OUT on the left) —
/// exactly where the analog theme paints the two sockets.
fn plate_halves(plate: egui::Rect, columns: bool) -> (egui::Rect, egui::Rect) {
    if columns {
        let c = plate.center().x;
        (
            egui::Rect::from_min_max(plate.min, egui::pos2(c, plate.max.y)),
            egui::Rect::from_min_max(egui::pos2(c, plate.min.y), plate.max),
        )
    } else {
        let c = plate.center().y;
        (
            egui::Rect::from_min_max(plate.min, egui::pos2(plate.max.x, c)),
            egui::Rect::from_min_max(egui::pos2(plate.min.x, c), plate.max),
        )
    }
}

/// The plug point of one socket (the theme's anchor: center +/- 8 k
/// along the long axis, k = plate long side / 30 pt).
fn socket_point(plate: egui::Rect, columns: bool, out: bool) -> egui::Pos2 {
    let long = if columns { plate.width() } else { plate.height() };
    let k = (long / MIX_JACK_PLATE_H).clamp(0.25, 4.0);
    let d = if out { -1.0 } else { 1.0 };
    if columns {
        plate.center() + egui::vec2(d * 7.0 * k, 0.0)
    } else {
        plate.center() + egui::vec2(0.0, d * 8.0 * k)
    }
}

/// Which OTHER track does the pointer sit on — its jack plate (a little
/// generous) or its strip / column body (the coarse target). The point
/// must be in the mixer viewport and owned by the mixer's UI layer.
fn target_at(ui: &egui::Ui, app: &App, p: egui::Pos2, from: usize, columns: bool) -> Option<usize> {
    if !app.mix_geom.mixer_view.contains(p) || ui.ctx().layer_id_at(p) != Some(ui.layer_id()) {
        return None;
    }
    let (plates, bodies) = if columns {
        (&app.mix_geom.column_jack, &app.mix_geom.column)
    } else {
        (&app.mix_geom.strip_jack, &app.mix_geom.strip)
    };
    // v3430: on short tracks the generous plates overlap; the nearest wins.
    let near = |t: usize| {
        let away = |r: Option<&egui::Rect>| r.map_or(f32::INFINITY, |r| r.distance_to_pos(p));
        away(plates.get(t)).min(away(bodies.get(t)))
    };
    (0..app.n_tracks.min(MAX_LOOPS))
        .filter(|&t| {
            plates.get(t).is_some_and(|r| r.expand(6.0).contains(p))
                || bodies.get(t).is_some_and(|r| r.contains(p))
        })
        .min_by(|&a, &b| near(a).total_cmp(&near(b)))
        .filter(|&t| t != from)
}

/// (sender, receiver) of a cable pressed on `from`'s OUT or IN half and
/// dropped on `to`: the OUT side is always the sender.
fn roles(from: usize, from_out: bool, to: usize) -> (usize, usize) {
    if from_out {
        (from, to)
    } else {
        (to, from)
    }
}

fn hint(app: &App, from: usize, from_out: bool, over: Option<usize>) -> String {
    match over {
        Some(to) => {
            let (s, r) = roles(from, from_out, to);
            format!(
                "patch: {} OUT > {} IN \u{b7} release to choose Route or Sidechain \u{b7} Esc cancels",
                app.trk_tag(s),
                app.trk_tag(r)
            )
        }
        None => format!(
            "patch: drag {} {} onto another track \u{b7} Esc cancels",
            app.trk_tag(from),
            if from_out { "OUT" } else { "IN" }
        ),
    }
}

/// The main window's count: a mixer in its own window has another one.
fn frame_nr(ctx: &egui::Context) -> u64 {
    ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT)
}

/// Safety net run once per frame at the top of `ui_root`: a drag or chooser
/// whose mixer stopped painting (window closed mid-gesture) must not linger
/// and reappear. Both states are serviced EVERY frame by a live mixer body.
pub(super) fn cable_drag_stale_guard(app: &mut App, ctx: &egui::Context) {
    let now = frame_nr(ctx);
    if app.cable_drag.is_some_and(|d| d.frame + 2 < now) {
        app.cable_drag = None;
    }
    if app.cable_choose.is_some_and(|c| c.frame + 2 < now) {
        app.cable_choose = None;
    }
}

/// The per-frame cable-drag pass, called from BOTH mixer renderings after
/// their strips / columns are laid out (so the zones allocate LAST and win
/// the hit-test — a press on a plate never reaches a fader or the window
/// drag). `columns` = which jack vec was recorded this frame.
pub(super) fn cable_drag_pass(ui: &mut egui::Ui, app: &mut App, columns: bool) {
    // Built-in (and any theme without jack plates): no zone, no state.
    if !crate::theme::active_overlay().is_some_and(|d| d.draws_jacks()) {
        app.cable_drag = None;
        app.cable_choose = None;
        return;
    }
    let ctx = ui.ctx().clone();
    let now = frame_nr(&ctx);
    let view = app.mix_geom.mixer_view;
    let plates: Vec<egui::Rect> = if columns {
        app.mix_geom.column_jack.clone()
    } else {
        app.mix_geom.strip_jack.clone()
    };
    let n = app.n_tracks.min(MAX_LOOPS).min(plates.len());

    // --- hit zones over the recorded plates --------------------------------
    let mut started: Option<(usize, bool)> = None;
    for (t, plate) in plates.iter().enumerate().take(n) {
        if !view.intersects(*plate) || !view.contains(plate.center()) {
            continue; // off-screen plates anchor cables only, never a zone
        }
        let (out_r, in_r) = plate_halves(*plate, columns);
        for (half, out) in [(out_r, true), (in_r, false)] {
            let resp = ui
                .interact(
                    half.intersect(view),
                    egui::Id::new(("cable_jack", columns, t, out)),
                    Sense::drag(),
                )
                .on_hover_cursor(egui::CursorIcon::Grab)
                .on_hover_text(format!(
                    "patch cable: drag from {} {} to another track, then choose Route or Sidechain",
                    app.arr.track_label(t, LabelForm::Tag),
                    if out { "OUT (sender)" } else { "IN (receiver)" }
                ));
            if resp.drag_started_by(egui::PointerButton::Primary) {
                started = Some((t, out));
            }
        }
    }
    if let Some((from, from_out)) = started {
        app.cable_drag = Some(Drag { from, from_out, frame: now });
        app.cable_choose = None;
    }

    // --- the live gesture ---------------------------------------------------
    if let Some(mut d) = app.cable_drag {
        d.frame = now;
        app.cable_drag = Some(d);
        let (down, pos, esc) = ctx.input(|i| {
            (
                i.pointer.primary_down(),
                i.pointer.latest_pos(),
                i.key_pressed(egui::Key::Escape),
            )
        });
        let over = pos.and_then(|p| target_at(ui, app, p, d.from, columns));
        if esc {
            app.cable_drag = None;
            app.status = "patch: cancelled \u{b7} nothing changed".to_string();
        } else if down {
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            let h = hint(app, d.from, d.from_out, over);
            if app.status != h {
                app.status = h; // one line, rewritten only when it changes
            }
            if let (Some(p), Some(plate)) = (pos, plates.get(d.from)) {
                paint_band(&ctx, app, columns, *plate, d, p, over, &plates, n);
            }
        } else {
            // Released: a valid target opens the chooser at the drop point;
            // anything else (empty space, own track) is a clean no-op.
            app.cable_drag = None;
            match (over, pos) {
                (Some(to), Some(at)) => {
                    let (snd, rcv) = roles(d.from, d.from_out, to);
                    app.cable_choose = Some(Choose { snd, rcv, at, frame: now });
                    app.status = format!(
                        "patch: {} OUT > {} IN \u{b7} pick Route or Sidechain",
                        app.trk_tag(snd),
                        app.trk_tag(rcv)
                    );
                }
                _ => {
                    app.status = "patch: cancelled \u{b7} nothing changed".to_string();
                }
            }
        }
    }

    // --- the chooser ----------------------------------------------------------
    if let Some(mut c) = app.cable_choose {
        c.frame = now;
        app.cable_choose = Some(c);
        if c.snd >= MAX_LOOPS || c.rcv >= MAX_LOOPS || c.snd == c.rcv {
            app.cable_choose = None;
            return;
        }
        let mut open = true;
        let mut picked = false;
        crate::kit::own_popup(&ctx, &mut open, |open| {
            egui::Popup::new(
                egui::Id::new("cable_chooser"),
                ctx.clone(),
                c.at,
                ui.layer_id(),
            )
            .kind(egui::PopupKind::Menu)
            .layout(egui::Layout::top_down_justified(egui::Align::Min))
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .open_bool(open)
            .show(crate::kit::scrolled(|ui| picked = chooser_items(ui, app, c.snd, c.rcv)));
        });
        if picked {
            // The seams already echoed their ONE status line; persist like
            // every sidechain/route edit and close.
            app.fx_save_pending = true;
            open = false;
        }
        if !open {
            app.cable_choose = None;
        }
    }
}

/// The chooser rows — the Route / SC popup rows themselves (law 6), shown
/// for sender `snd` (OUT) and receiver `rcv` (IN). Returns true when a row
/// was clicked (an existing edge shows checked and removes on click).
/// v3320: the title names the cable and always stays; the search box below it
/// narrows the rows, and "sidechain" finds every row under that heading.
fn chooser_items(ui: &mut egui::Ui, app: &mut App, snd: usize, rcv: usize) -> bool {
    // v1291: short spellings, so a long name never widens the chooser.
    let (out, into) = (
        app.arr.track_label(snd, LabelForm::Compact),
        app.arr.track_label(rcv, LabelForm::Compact),
    );
    ui.label(RichText::new(format!("patch {out} OUT > {into} IN")).weak().small());
    let rows = |ui: &mut egui::Ui, find: &crate::kit::MenuFilter| chooser_rows(ui, app, snd, rcv, find);
    crate::kit::searchable(rows)(ui)
}

fn chooser_rows(
    ui: &mut egui::Ui,
    app: &mut App,
    snd: usize,
    rcv: usize,
    find: &crate::kit::MenuFilter,
) -> bool {
    let mut picked = false;
    let (route, whole) = ("Route (audio)", "whole track");
    let sc_shows = |label: &str| find.shows(&format!("Sidechain {label}"));
    let mut slots: Vec<(usize, String)> = app
        .fx_rows
        .get(rcv)
        .map(|rows| {
            rows.iter()
                .enumerate()
                .filter(|&(k, r)| fx_row_sc_capable(app, rcv, k, r))
                .map(|(k, _)| (k, format!("effect {} \u{b7} {}", k + 1, app.fx_slot_name(rcv, k))))
                .collect()
        })
        .unwrap_or_default();
    // Only an empty search shows "": the note below is not a choice.
    let no_effects = slots.is_empty() && find.shows("");
    slots.retain(|(_, label)| sc_shows(label));
    let (route_on, whole_on) = (find.shows(route), sc_shows(whole));

    if route_on {
        picked |= route_track_row(ui, app, snd, rcv, route);
    }
    if whole_on || !slots.is_empty() {
        if route_on {
            ui.separator();
        }
        ui.label(RichText::new("Sidechain").weak().small());
    }
    if whole_on {
        picked |= sc_track_row(ui, app, rcv, snd, whole, 150.0);
    }
    if no_effects {
        let full = app.arr.track_label(rcv, crate::arrange::LabelForm::Full);
        let name = super::fit_title(ui.ctx(), &full, 150.0, egui::TextStyle::Small);
        ui.label(
            RichText::new(format!("no effects with sidechain on in {name}"))
                .weak()
                .small(),
        );
    }
    for (k, label) in slots {
        picked |= sc_slot_row(ui, app, rcv, k, snd, &label);
    }
    picked
}

/// The rubber band + target rings, on a Foreground layer painter (no widget
/// is allocated — hit-testing never sees it). Colors = the kit accent
/// (law 7); geometry = the placed-cable family (halo + 3.5 pt body + plug).
#[allow(clippy::too_many_arguments)]
fn paint_band(
    ctx: &egui::Context,
    app: &App,
    columns: bool,
    plate: egui::Rect,
    d: Drag,
    p: egui::Pos2,
    over: Option<usize>,
    plates: &[egui::Rect],
    n: usize,
) {
    let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::new("slooper-cable-drag"));
    let painter = ctx.layer_painter(layer).with_clip_rect(app.mix_geom.mixer_view);
    let accent = crate::kit::active_palette().accent;
    // Valid targets: every other visible plate rings faintly; the hovered
    // one rings solid.
    for (t, r) in plates.iter().enumerate().take(n) {
        if t == d.from || !app.mix_geom.mixer_view.contains(r.center()) {
            continue;
        }
        let hot = over == Some(t);
        let stroke = egui::Stroke::new(
            if hot { 2.0 } else { 1.0 },
            if hot { accent } else { accent.gamma_multiply(0.45) },
        );
        painter.rect_stroke(r.expand(3.0), 4.0, stroke, egui::StrokeKind::Outside);
    }
    let a = socket_point(plate, columns, d.from_out);
    let long = if columns { plate.width() } else { plate.height() };
    let k = (long / MIX_JACK_PLATE_H).clamp(0.25, 4.0);
    let (c0, c1) = if columns {
        (a + egui::vec2(0.0, 24.0 * k), p + egui::vec2(0.0, 24.0))
    } else {
        (a + egui::vec2(38.0 * k, 12.0 * k), p + egui::vec2(38.0, 12.0))
    };
    let pts = crate::theme::overlay::cubic_points(a, c0, c1, p);
    painter.add(egui::Shape::line(pts.clone(), egui::Stroke::new(8.0, accent.gamma_multiply(0.35))));
    painter.add(egui::Shape::line(pts, egui::Stroke::new(3.5, accent)));
    painter.circle_filled(a, 4.5 * k.min(1.5), accent);
    painter.circle_filled(p, 4.5, accent);
}

// Test-only seam (kept LAST: the source pin slices the prod text at the first cfg(test)).
#[cfg(test)]
pub(super) fn plate_halves_for_pins(r: egui::Rect, columns: bool) -> (egui::Rect, egui::Rect) {
    plate_halves(r, columns)
}
