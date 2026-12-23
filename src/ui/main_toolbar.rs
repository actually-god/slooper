//! Optional action shortcuts in the arranger header. The checklist never runs
//! a command; hiding an armed editing mode also clears that mode.

use super::{key_display, App, MidiAction};
use egui::{pos2, Painter, Popup, PopupCloseBehavior, Rect, SetOpenCommand, Stroke, Ui};

struct Action {
    // Stable preference key, independent of label, order, and key binding.
    id: &'static str,
    label: &'static str,
    help: &'static str,
    default_visible: bool,
    paint: fn(&Painter, Rect, Stroke),
    shortcut: fn(&App) -> Option<String>,
    disabled_reason: fn(&App) -> Option<&'static str>,
    run: fn(&mut App),
}

const CLIP_COLOR: &str = "clip_color";
const PAINT_NOTES: &str = "paint_notes";
const PAINT: &str = "paint";

const ACTIONS: &[Action] = &[
    Action {
        id: "split",
        label: "Split",
        help: "Split the selected clip(s) at the playhead. The two halves keep playing seamlessly.",
        default_visible: true,
        paint: paint_split,
        shortcut: |app| app.short_keys[MidiAction::idx(MidiAction::SplitSelection)].map(key_display),
        disabled_reason: |_| None,
        run: App::split_selection,
    },
    Action {
        id: CLIP_COLOR,
        label: "Clip color",
        help: "Paint the selected clip(s) a palette color, or pick Track / default to clear it. Same palette as right-click > Color.",
        default_visible: true,
        paint: paint_clip_color,
        shortcut: |_| None,
        disabled_reason: |app| app.sel_clips.is_empty().then_some("Select one or more clips first."),
        run: |_| {}, // No command on click: only a palette pick edits the selection.
    },
    Action {
        id: "copy",
        label: "Copy",
        help: "Copy the selected clip(s) as a group; with no clip selected, copies the selected rack asset. Paste puts it at the playhead.",
        // Opt-in like the other extra tools: the existing toolbar defaults stay.
        default_visible: false,
        paint: paint_copy,
        // Ctrl+C is the always-live route; an extra bound key is appended.
        shortcut: |app| {
            Some(match app.short_keys[MidiAction::idx(MidiAction::CopyClips)] {
                Some(k) => format!("Ctrl+C / {}", key_display(k)),
                None => "Ctrl+C".to_owned(),
            })
        },
        disabled_reason: |_| None,
        run: App::clipboard_copy,
    },
    Action {
        id: "merge",
        label: "Merge",
        help: "Replace the selected audio or MIDI clips with one new asset, keeping their timeline positions.",
        default_visible: false,
        paint: paint_merge,
        shortcut: |_| Some("Ctrl+M".to_owned()),
        disabled_reason: |app| app.merge_selection_info().err(),
        run: App::merge_selection,
    },
    Action {
        id: "cut",
        label: "Cut",
        help: "Copy the selected clip(s) to the clip clipboard, then remove them from the arrangement. Rack audio files stay; Ctrl+Z restores them.",
        default_visible: false,
        paint: paint_cut,
        shortcut: |_| Some("Ctrl+X".into()),
        disabled_reason: |app| app.sel_clips.is_empty().then_some("Select clips to cut first."),
        run: App::clipboard_cut,
    },
    Action {
        id: "paste",
        label: "Paste",
        help: "Paste the copied clips at the playhead on the target track, keeping their relative offsets.",
        default_visible: false,
        paint: paint_paste,
        shortcut: |app| Some(app.short_keys[MidiAction::idx(MidiAction::PasteClips)]
            .map_or_else(|| "Ctrl+V".into(), |key| format!("Ctrl+V / {}", key_display(key)))),
        disabled_reason: |app| app.clipboard.as_ref().is_none_or(|cb| cb.items.is_empty())
            .then_some("Paste: clipboard is empty. Select and copy clips first."),
        run: App::clipboard_paste,
    },
    Action {
        id: "redo",
        label: "Redo",
        help: "Redo the latest undone project edit (clips, tempo, bindings). The piano roll and curve editors keep their own redo.",
        default_visible: false,
        paint: paint_redo,
        // The history pair is a Ctrl/Cmd combo on the rebindable Redo key.
        shortcut: |app| {
            app.short_keys[MidiAction::idx(MidiAction::Redo)].map(|k| format!("Ctrl+{}", key_display(k)))
        },
        disabled_reason: |app| app.redo_unavailable().then_some("Nothing to redo."),
        run: App::redo_project,
    },
    Action {
        id: "select_all_clips",
        label: "Select all clips",
        help: "Replace the selection with every placed clip on every arranger track.",
        default_visible: false,
        paint: paint_select_all,
        shortcut: |app| Some(app.short_keys[MidiAction::idx(MidiAction::SelectAllClips)]
            .map_or_else(|| "Ctrl+A".into(), |key| format!("Ctrl+A / {}", key_display(key)))),
        disabled_reason: |app| app.arr.tracks.iter().take(app.n_tracks)
            .all(|t| t.lanes.iter().all(|l| l.clips.is_empty()))
            .then_some("No clips to select on the arranger."),
        run: App::select_all_clips,
    },
    Action {
        id: "deselect",
        label: "Deselect",
        help: "Clear the clip selection without changing selected assets, tracks or notes.",
        default_visible: false,
        paint: paint_empty_marquee,
        shortcut: |_| Some("Esc".into()),
        disabled_reason: |app| app.sel_clips.is_empty().then_some("No clips selected."),
        run: |app| {
            app.deselect_clips();
        },
    },
    Action {
        id: "duplicate",
        label: "Duplicate",
        help: "Duplicate the selected clips at the playhead on the target track.",
        default_visible: false,
        paint: paint_duplicate,
        shortcut: |_| Some("Ctrl+D".into()),
        disabled_reason: |app| app.sel_clips.is_empty().then_some("Select clips first."),
        run: App::duplicate_selection,
    },
    Action {
        id: "delete",
        label: "Delete",
        help: "Remove the selected arranger clips. The source assets stay in the rack.",
        default_visible: false,
        paint: paint_delete,
        shortcut: |_| Some(key_display(egui::Key::Delete)),
        disabled_reason: |app| app.sel_clips.is_empty().then_some("Select arranger clips first to delete them."),
        run: App::delete_selection,
    },
    Action {
        id: "undo",
        label: "Undo",
        help: "Undo the latest project edit (clips, tempo, bindings). The piano roll and curve editors keep their own undo.",
        default_visible: false,
        paint: paint_undo,
        // The history pair is a Ctrl/Cmd combo on the rebindable Undo key.
        shortcut: |app| {
            app.short_keys[MidiAction::idx(MidiAction::Undo)].map(|k| format!("Ctrl+{}", key_display(k)))
        },
        disabled_reason: |app| app.undo_unavailable().then_some("Nothing to undo."),
        run: App::undo_project,
    },
    Action {
        id: "palette",
        label: "Command palette",
        help: "Search windows, layouts and settings categories.",
        default_visible: false,
        paint: paint_palette,
        shortcut: |app| Some(app.short_keys[MidiAction::idx(MidiAction::CommandPalette)]
            .map_or_else(|| "Ctrl+K".into(), |key| format!("Ctrl+K / {}", key_display(key)))),
        disabled_reason: |_| None,
        run: App::toggle_palette,
    },
    Action {
        id: "add_lane",
        label: "Add child lane",
        help: "Add a child lane to the selected track. Stacked lanes play additively through the same instrument and effect chain.",
        default_visible: false,
        paint: paint_add_lane,
        shortcut: |_| None,
        disabled_reason: |app| (app.n_tracks == 0 || app.selected >= app.n_tracks)
            .then_some("No track selected."),
        run: |app| app.add_child_lane(app.selected),
    },
    Action {
        id: "remove_lane",
        label: "Remove child lane",
        help: "Remove the selected track's last child lane. Clips on that lane are removed too; their assets stay in the rack.",
        default_visible: false,
        paint: paint_remove_lane,
        shortcut: |_| None,
        disabled_reason: |app| app.arr.tracks.get(app.selected)
            .is_none_or(|t| t.lanes.len() <= 1)
            .then_some("Track has no child lane."),
        run: |app| {
            let t = app.selected;
            app.request_lane_removal(t);
        },
    },
    Action {
        id: "unsolo_all",
        label: "Unsolo all",
        help: "Clear every track's solo so the audition filter turns off. Mutes, levels and routing are untouched.",
        default_visible: false,
        paint: paint_unsolo_all,
        shortcut: |_| None,
        disabled_reason: |app| (!app.backend.engine.solo_active()).then_some("No track is soloed."),
        run: App::unsolo_all,
    },
    Action {
        id: "select_all_tracks",
        label: "Select all tracks",
        help: "Select every arranger track (Ctrl+A over the mixer does the same). Clip selection is unchanged.",
        default_visible: false,
        paint: paint_select_all_tracks,
        shortcut: |_| Some("Ctrl+A".into()),
        disabled_reason: |app| if app.n_tracks == 0 {
            Some("No tracks to select.")
        } else {
            (0..app.n_tracks).all(|t| app.track_sel.contains(&t)).then_some("All tracks already selected.")
        },
        run: App::select_all_tracks,
    },
    Action {
        id: "nudge_earlier",
        label: "Nudge earlier",
        help: "Move the selected clips one snap step earlier (1 sample with snap off). Shift+key moves one bar.",
        default_visible: false,
        paint: |p, r, stroke| paint_nudge(p, r, stroke, -1.0),
        shortcut: |app| app.short_keys[MidiAction::idx(MidiAction::NudgeLeft)].map(key_display),
        disabled_reason: |app| {
            if app.sel_clips.is_empty() {
                Some("Select clips first.")
            } else if app.drag_clip.is_some() || app.clip_resize.is_some() {
                Some("Finish the current drag first.")
            } else {
                None
            }
        },
        // Arranger-scoped seam, NOT nudge_selection: that retargets a focused roll.
        run: |app| app.nudge_clips(-1, false),
    },
    Action {
        id: "nudge_later",
        label: "Nudge later",
        help: "Move the selected clip(s) one snap step later (snap off = 1 sample). Clips only; piano-roll notes are untouched.",
        default_visible: false,
        paint: |p, r, stroke| paint_nudge(p, r, stroke, 1.0),
        shortcut: |app| app.short_keys[MidiAction::idx(MidiAction::NudgeRight)].map(key_display),
        disabled_reason: |app| if app.sel_clips.is_empty() {
            Some("Select clips first.")
        } else if app.drag_clip.is_some() || app.clip_resize.is_some() {
            Some("Finish the current clip drag first.")
        } else {
            None
        },
        // Arranger seam, not nudge_selection: that one retargets a focused roll.
        run: |app| app.nudge_clips(1, false),
    },
    Action {
        id: "place_asset",
        label: "Place asset",
        help: "Place the asset selected in the rack at the playhead on the target track.",
        default_visible: false,
        paint: paint_place_asset,
        shortcut: |_| None,
        disabled_reason: App::place_asset_blocker,
        run: App::place_selected_asset,
    },
    Action {
        id: "rack",
        label: "Rack",
        help: "Show the asset rack.",
        default_visible: false,
        paint: paint_rack,
        shortcut: |_| None,
        disabled_reason: |_| None,
        run: |app| toggle_window(app, 0, "Rack"),
    },
    Action {
        id: "mixer",
        label: "Mixer",
        help: "Show the mixer window. MIX is a separate layout control.",
        default_visible: false,
        paint: paint_mixer,
        shortcut: |_| None,
        disabled_reason: |_| None,
        run: |app| toggle_window(app, 3, "Mixer"),
    },
    Action {
        id: PAINT_NOTES,
        label: "Paint notes",
        help: "Paint notes by dragging along a piano-roll row. Shift+drag also works with this mode off.",
        default_visible: false,
        paint: paint_pencil,
        shortcut: |_| None,
        disabled_reason: |app| roll_paint_state(app).is_none().then_some("Open or expand the piano roll to paint notes."),
        run: toggle_paint_notes,
    },
    Action {
        id: PAINT,
        label: "Paint",
        help: "Drag along an arranger lane to place copies of the selected rack asset back to back. Esc turns it off.",
        // Opt-in like the other extra tools.
        default_visible: false,
        paint: paint_brush,
        shortcut: |_| None,
        // An armed tool can always be turned off.
        disabled_reason: |app| (!app.asset_paint && app.paint_asset().is_none())
            .then_some("Select an asset in the rack first."),
        run: |app| app.set_asset_paint(!app.asset_paint),
    },
    Action {
        id: "audition_asset",
        label: "Audition asset",
        help: "Preview the asset selected in the rack. Click again to stop.",
        default_visible: false,
        paint: paint_audition,
        shortcut: |_| None,
        disabled_reason: |app| {
            if audition_target(app).is_none() {
                Some("Select an audio or MIDI asset in the rack.")
            } else {
                (app.sample_rate == 0).then_some("Wait for the audio engine.")
            }
        },
        run: audition_selected,
    },
];

fn audition_target(app: &App) -> Option<(usize, &super::Asset)> {
    let k = app.sel_asset?;
    let asset = app.assets.get(k)?;
    (!asset.is_auto() && (asset.is_midi() || !asset.data.is_empty())).then_some((k, asset))
}

/// Same seam as a rack row click; resolve the target at click time.
fn audition_selected(app: &mut App) {
    let Some((k, asset)) = audition_target(app) else { return };
    let audio_preview_off = !app.preview_enabled && !asset.is_midi();
    app.preview_asset(k);
    if audio_preview_off {
        app.status = "audition: click-audition is off in Settings".into();
    }
}

fn paint_audition(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    let at = |x, y| pos2(c.x + x, c.y + y);
    // Speaker: box, cone, and one sound-wave bar.
    let body = [at(-6.0, -2.0), at(-3.0, -2.0), at(1.0, -5.0), at(1.0, 5.0), at(-3.0, 2.0), at(-6.0, 2.0), at(-6.0, -2.0)];
    for edge in body.windows(2) {
        p.line_segment([edge[0], edge[1]], stroke);
    }
    p.line_segment([at(4.0, -3.0), at(4.0, 3.0)], stroke);
}

/// Selected state for toggle actions, keyed by stable id so adding a toggle
/// never touches the other actions' literals. Absent id = a plain command.
struct Toggle {
    id: &'static str,
    active: fn(&App) -> bool,
    /// Hover help while active (the state the click will cause).
    active_help: &'static str,
}

const TOGGLES: &[Toggle] = &[
    Toggle {
        id: "palette",
        active: |app| app.palette.is_some(),
        active_help: "Close the command palette.",
    },
    Toggle {
        id: PAINT_NOTES,
        active: |app| roll_paint_state(app) == Some(true),
        active_help: "Paint notes is on. Drag along a piano-roll row to paint, or click to turn off.",
    },
    Toggle {
        id: PAINT,
        active: |app| app.asset_paint,
        active_help: "Paint is on. Drag along a lane to place copies, or click (or Esc) to turn off.",
    },
    Toggle {
        id: "rack",
        active: |app| super::win_visible(app, 0),
        active_help: "Hide the asset rack.",
    },
    Toggle {
        id: "mixer",
        active: |app| super::win_visible(app, 3),
        active_help: "Hide the mixer window. MIX is a separate layout control.",
    },
];

/// Same route as the Ctrl+K palette ToggleWin row: one setter (sets
/// side_dirty), one config save, one status echo.
fn toggle_window(app: &mut App, idx: usize, label: &str) {
    let show = !super::win_visible(app, idx);
    super::set_visible(app, idx, show);
    app.save_config();
    app.status = format!("{label} {}", if show { "shown" } else { "hidden" });
}

fn paint_mixer(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    // Three faders with staggered handles, not a dock-side panel outline.
    for (x, y) in [(-5.0, -2.0), (0.0, 2.0), (5.0, -0.5)] {
        let at = |dx, dy| pos2(c.x + x + dx, c.y + dy);
        p.line_segment([at(0.0, -5.5), at(0.0, 5.5)], stroke);
        p.line_segment([at(-1.5, y), at(1.5, y)], stroke);
    }
}

fn paint_rack(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    let at = |x, y| pos2(c.x + x, c.y + y);
    // A panel outline whose left column (the rack) is divided off.
    let corners = [at(-6.0, -5.0), at(6.0, -5.0), at(6.0, 5.0), at(-6.0, 5.0), at(-6.0, -5.0)];
    for edge in corners.windows(2) {
        p.line_segment([edge[0], edge[1]], stroke);
    }
    p.line_segment([at(-2.0, -5.0), at(-2.0, 5.0)], stroke);
    for y in [-2.0, 1.0] {
        p.line_segment([at(-4.5, y), at(-3.5, y)], stroke);
    }
}

fn paint_palette(p: &Painter, r: Rect, stroke: Stroke) {
    // Magnifier: lens up-left, handle running to the lower right.
    let c = r.center();
    let lens = pos2(c.x - 1.5, c.y - 1.5);
    p.circle_stroke(lens, 4.0, stroke);
    p.line_segment([pos2(lens.x + 2.9, lens.y + 2.9), pos2(c.x + 5.5, c.y + 5.5)], stroke);
}

/// Vector arrow, mirrored by direction without changing the toolbar chrome.
fn paint_nudge(p: &Painter, r: Rect, stroke: Stroke, dir: f32) {
    let c = r.center();
    let at = |x: f32, y| pos2(c.x + dir * x, c.y + y);
    p.line_segment([at(-6.0, 0.0), at(6.0, 0.0)], stroke);
    p.line_segment([at(6.0, 0.0), at(2.0, -4.0)], stroke);
    p.line_segment([at(6.0, 0.0), at(2.0, 4.0)], stroke);
}

fn paint_select_all_tracks(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    // Three stacked track rows, outlined in the kit tone.
    for y in [-5.5, -1.5, 2.5] {
        let (a, b) = (c + egui::vec2(-6.0, y), c + egui::vec2(6.0, y + 3.0));
        p.rect_stroke(Rect::from_min_max(a, b), 0.0, stroke, egui::StrokeKind::Inside);
    }
}

fn paint_unsolo_all(p: &Painter, r: Rect, stroke: Stroke) {
    // Struck-through S, matching the per-track Solo label without using a font.
    let c = r.center();
    let at = |x, y| pos2(c.x + x, c.y + y);
    let s = [at(4.0, -4.0), at(-3.0, -4.0), at(-3.0, 0.0), at(3.0, 0.0), at(3.0, 4.0), at(-4.0, 4.0)];
    for edge in s.windows(2) {
        p.line_segment([edge[0], edge[1]], stroke);
    }
    p.line_segment([at(-6.0, 6.0), at(6.0, -6.0)], stroke);
}

fn paint_place_asset(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    let at = |x, y| pos2(c.x + x, c.y + y);
    // Playhead line at the left, a down arrow dropping a clip block beside it.
    p.line_segment([at(-6.0, -6.0), at(-6.0, 6.0)], stroke);
    p.line_segment([at(1.0, -6.0), at(1.0, -1.0)], stroke);
    p.line_segment([at(-1.5, -3.5), at(1.0, -1.0)], stroke);
    p.line_segment([at(3.5, -3.5), at(1.0, -1.0)], stroke);
    let block = [at(-4.0, 1.5), at(6.0, 1.5), at(6.0, 6.0), at(-4.0, 6.0), at(-4.0, 1.5)];
    for edge in block.windows(2) {
        p.line_segment([edge[0], edge[1]], stroke);
    }
}

fn paint_duplicate(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    let at = |x, y| pos2(c.x + x, c.y + y);
    // The rear sheet peeks out above and to the left of the front sheet.
    let rear = [at(-5.0, 2.0), at(-5.0, -5.0), at(2.0, -5.0), at(2.0, -2.0)];
    let front = [at(-2.0, -2.0), at(5.0, -2.0), at(5.0, 5.0), at(-2.0, 5.0), at(-2.0, -2.0)];
    for edge in rear.windows(2).chain(front.windows(2)) {
        p.line_segment([edge[0], edge[1]], stroke);
    }
    p.line_segment([rear[0], at(-2.0, 2.0)], stroke);
}

fn paint_delete(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    let at = |x, y| c + egui::vec2(x, y);
    // Bin lid, handle, and body (vector, not a font glyph).
    p.line_segment([at(-6.0, -3.5), at(6.0, -3.5)], stroke);
    p.line_segment([at(-2.0, -5.5), at(2.0, -5.5)], stroke);
    p.line_segment([at(-4.5, -1.5), at(-3.5, 5.5)], stroke);
    p.line_segment([at(-3.5, 5.5), at(3.5, 5.5)], stroke);
    p.line_segment([at(3.5, 5.5), at(4.5, -1.5)], stroke);
}

fn paint_pencil(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    let at = |x, y| pos2(c.x + x, c.y + y);
    let outline = [at(-5.0, 5.0), at(-4.0, 1.0), at(2.5, -5.5), at(5.5, -2.5), at(-1.0, 4.0), at(-5.0, 5.0)];
    for edge in outline.windows(2) {
        p.line_segment([edge[0], edge[1]], stroke);
    }
    p.line_segment([at(0.5, -3.5), at(3.5, -0.5)], stroke);
}

/// A paint brush: handle up-right, bristle tip down-left.
fn paint_brush(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    let at = |x, y| pos2(c.x + x, c.y + y);
    p.line_segment([at(6.0, -6.0), at(0.5, -0.5)], stroke);
    let tip = [at(-1.5, -1.5), at(1.5, 1.5), at(-1.5, 4.5), at(-6.0, 6.0), at(-4.5, 1.5), at(-1.5, -1.5)];
    for edge in tip.windows(2) {
        p.line_segment([edge[0], edge[1]], stroke);
    }
}

fn roll_paint_state(app: &App) -> Option<bool> {
    app.piano_roll.as_ref()?.toolbar_paint
}

fn toggle_paint_notes(app: &mut App) {
    if let Some(on) = app.piano_roll.as_mut().and_then(|roll| roll.toolbar_paint.as_mut()) {
        *on = !*on;
        app.status = if *on { "Paint notes on: drag in the piano roll" } else { "Paint notes off" }.into();
    }
}

/// Keep only overrides for registry IDs that differ from the action default:
/// unknown IDs (removed/future tools) are ignored, and the stored map stays sparse.
pub(super) fn sanitize(
    raw: &std::collections::BTreeMap<String, bool>,
) -> std::collections::BTreeMap<String, bool> {
    ACTIONS
        .iter()
        .filter_map(|a| raw.get(a.id).filter(|&&v| v != a.default_visible).map(|&v| (a.id.to_owned(), v)))
        .collect()
}

impl Action {
    fn visible(&self, app: &App) -> bool {
        app.main_toolbar_visibility.get(self.id).copied().unwrap_or(self.default_visible)
    }
    fn toggle(&self) -> Option<&'static Toggle> {
        TOGGLES.iter().find(|t| t.id == self.id)
    }
}

fn paint_clip_color(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let m = pos2(c.x + dx * 3.0, c.y + dy * 3.0);
        p.rect_stroke(Rect::from_center_size(m, egui::vec2(4.0, 4.0)), 0.0, stroke, egui::StrokeKind::Inside);
    }
}

fn paint_split(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    for dx in [-1.0, 1.0] {
        let inner = c.x + dx * 2.5;
        let outer = c.x + dx * 6.5;
        for y in [c.y - 3.5, c.y + 3.5] {
            p.line_segment([pos2(inner, y), pos2(outer, y)], stroke);
        }
        p.line_segment([pos2(outer, c.y - 3.5), pos2(outer, c.y + 3.5)], stroke);
    }
    p.line_segment([pos2(c.x, c.y - 5.5), pos2(c.x, c.y + 5.5)], stroke);
}

/// Curved arrow pointing back (left), vector strokes only.
fn paint_undo(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    let v = |x: f32, y: f32| c + egui::vec2(x, y);
    let path = [(-6.0, -2.0), (3.0, -2.0), (6.0, 0.0), (6.0, 3.0), (3.0, 5.0), (-2.0, 5.0)];
    for w in path.windows(2) {
        p.line_segment([v(w[0].0, w[0].1), v(w[1].0, w[1].1)], stroke);
    }
    p.line_segment([v(-6.0, -2.0), v(-3.0, -5.0)], stroke);
    p.line_segment([v(-6.0, -2.0), v(-3.0, 1.0)], stroke);
}

/// Two overlapping outlined squares (the front one offset down-right).
fn paint_copy(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    let back = Rect::from_min_max(pos2(c.x - 6.0, c.y - 6.0), pos2(c.x + 2.0, c.y + 2.0));
    let front = Rect::from_min_max(pos2(c.x - 2.0, c.y - 2.0), pos2(c.x + 6.0, c.y + 6.0));
    p.rect_stroke(back, 0.0, stroke, egui::StrokeKind::Inside);
    p.rect_stroke(front, 0.0, stroke, egui::StrokeKind::Inside);
}

fn paint_merge(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    // Two strokes converge into one, like the two clips into one asset.
    let join = pos2(c.x, c.y);
    for dy in [-4.0, 4.0] {
        let bend = pos2(c.x - 3.0, c.y + dy);
        p.line_segment([pos2(c.x - 6.5, bend.y), bend], stroke);
        p.line_segment([bend, join], stroke);
    }
    p.line_segment([join, pos2(c.x + 6.5, c.y)], stroke);
}

fn paint_cut(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    p.line_segment([pos2(c.x - 4.5, c.y - 6.0), pos2(c.x + 2.0, c.y + 2.0)], stroke);
    p.line_segment([pos2(c.x + 4.5, c.y - 6.0), pos2(c.x - 2.0, c.y + 2.0)], stroke);
    for dx in [-3.0, 3.0] {
        p.circle_stroke(pos2(c.x + dx, c.y + 5.0), 2.0, stroke);
    }
}

fn paint_paste(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    let at = |x, y| c + egui::vec2(x, y);
    // Clipboard outline with a top clip and two lines on the page.
    p.line(vec![at(-2.5, -4.5), at(-5.0, -4.5), at(-5.0, 6.0),
        at(5.0, 6.0), at(5.0, -4.5), at(2.5, -4.5)], stroke);
    p.line(vec![at(-2.5, -3.0), at(-2.5, -6.0), at(2.5, -6.0),
        at(2.5, -3.0), at(-2.5, -3.0)], stroke);
    for y in [0.0, 2.5] {
        p.line_segment([at(-2.5, y), at(2.5, y)], stroke);
    }
}

/// Curved arrow pointing forward (right), vector strokes only; the mirror of
/// the Undo icon.
fn paint_redo(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    let v = |x: f32, y: f32| c + egui::vec2(x, y);
    let path = [(6.0, -2.0), (-3.0, -2.0), (-6.0, 0.0), (-6.0, 3.0), (-3.0, 5.0), (2.0, 5.0)];
    for w in path.windows(2) {
        p.line_segment([v(w[0].0, w[0].1), v(w[1].0, w[1].1)], stroke);
    }
    p.line_segment([v(6.0, -2.0), v(3.0, -5.0)], stroke);
    p.line_segment([v(6.0, -2.0), v(3.0, 1.0)], stroke);
}

fn paint_add_lane(p: &Painter, r: Rect, stroke: Stroke) {
    paint_lane_action(p, r, stroke, true);
}

fn paint_remove_lane(p: &Painter, r: Rect, stroke: Stroke) {
    paint_lane_action(p, r, stroke, false);
}

fn paint_lane_action(p: &Painter, r: Rect, stroke: Stroke, add: bool) {
    let c = r.center();
    let at = |x, y| pos2(c.x + x, c.y + y);
    // Parent lane on top, a shorter child lane below, plus or minus beside it.
    p.rect_stroke(Rect::from_min_max(at(-6.0, -6.0), at(6.0, -2.5)), 0.0, stroke, egui::StrokeKind::Inside);
    p.rect_stroke(Rect::from_min_max(at(-6.0, 1.5), at(-0.5, 6.0)), 0.0, stroke, egui::StrokeKind::Inside);
    if add {
        p.line_segment([at(3.5, 2.0), at(3.5, 6.0)], stroke);
    }
    p.line_segment([at(1.5, 4.0), at(5.5, 4.0)], stroke);
}

// Deselect is the empty marquee; Select all adds the two clip marks.
fn paint_empty_marquee(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    for x in [-1.0, 1.0] {
        for y in [-1.0, 1.0] {
            let corner = c + egui::vec2(x * 6.0, y * 5.0);
            p.line_segment([corner, c + egui::vec2(x * 2.5, y * 5.0)], stroke);
            p.line_segment([corner, c + egui::vec2(x * 6.0, y * 2.0)], stroke);
        }
    }
}

fn paint_select_all(p: &Painter, r: Rect, stroke: Stroke) {
    paint_empty_marquee(p, r, stroke);
    let c = r.center();
    p.line_segment([c + egui::vec2(-3.5, -1.5), c + egui::vec2(1.5, -1.5)], stroke);
    p.line_segment([c + egui::vec2(-1.5, 1.5), c + egui::vec2(3.5, 1.5)], stroke);
}

#[test]
fn v1101_toolbar_action_ids_are_unique() {
    let mut ids = std::collections::HashSet::new();
    for action in ACTIONS {
        assert!(!action.id.is_empty() && ids.insert(action.id), "invalid or duplicate toolbar ID: {}", action.id);
    }
}

#[cfg(test)]
pub(super) fn show_all_for_layout_test(app: &mut App) -> Vec<&'static str> {
    ACTIONS.iter().map(|action| {
        app.main_toolbar_visibility.insert(action.id.to_owned(), true);
        action.label
    }).collect()
}

/// Draw into a wrapping row, after the grid controls when there is room.
pub(super) fn action_strip(ui: &mut Ui, app: &mut App) {
    for action in ACTIONS {
        if !action.visible(app) {
            continue;
        }
        let key = (action.shortcut)(app);
        let disabled_reason = (action.disabled_reason)(app);
        let toggle = action.toggle();
        let selected = toggle.is_some_and(|t| (t.active)(app));
        let hover = |ui: &mut Ui| {
            let shortcut = key.as_ref().map_or_else(String::new, |key| format!(" (key: {key})"));
            let help = disabled_reason
                .or_else(|| toggle.filter(|_| selected).map(|t| t.active_help))
                .unwrap_or(action.help);
            ui.label(format!("{}{shortcut}\n{help}\nRight-click to choose visible tools.", action.label));
        };
        // The enabled-state scope cannot wrap as a single widget after its
        // contents are laid out. Reserve the next row before opening it.
        if ui.available_size_before_wrap().x < ui.spacing().interact_size.y {
            ui.end_row();
        }
        let response = ui.add_enabled_ui(disabled_reason.is_none(), |ui| {
            crate::kit::square_icon_toggle(ui, action.label, selected, hover, action.paint)
        }).inner;
        response.ctx.accesskit_node_builder(response.id, |node| {
            if let Some(key) = &key {
                node.set_keyboard_shortcut(key.as_str());
            }
            if let Some(reason) = disabled_reason {
                node.set_description(reason);
            }
        });
        // Popup tools are keyed separately so command rows keep Action::run.
        if action.id == CLIP_COLOR {
            let pick = Popup::menu(&response)
                .id(egui::Id::new(("main_toolbar_palette", action.id)))
                .show(super::clip_color_items)
                .and_then(|popup| popup.inner);
            if let Some(col) = pick {
                app.color_selection(col);
            }
        } else if response.clicked() {
            (action.run)(app);
        }
    }
}

pub(super) fn visibility_picker(app: &mut App, band: &egui::Response, over_toolbar: bool) {
    let id = egui::Id::new("main_toolbar_tool_picker");
    // A clipped band checks the layer without registering a click overlay.
    // If a child opened its own menu this frame, it gets first refusal.
    let ctx = &band.ctx;
    let open = over_toolbar
        && ctx.input(|i| i.pointer.button_clicked(egui::PointerButton::Secondary))
        && (!Popup::is_any_open(ctx) || Popup::is_id_open(ctx, id));
    Popup::menu(band)
        .id(id)
        .at_pointer_fixed()
        .open_memory(open.then_some(SetOpenCommand::Bool(true)))
        .close_behavior(if open {
            // Do not dismiss a repositioned picker on the click that moved it.
            PopupCloseBehavior::IgnoreClicks
        } else {
            PopupCloseBehavior::CloseOnClickOutside
        })
        .show(|ui| {
            for action in ACTIONS {
                let mut visible = action.visible(app);
                if ui.checkbox(&mut visible, action.label)
                    .on_hover_text(if action.id == PAINT_NOTES {
                        "Show or hide this toolbar icon. Hiding it turns off Paint notes."
                    } else if action.id == PAINT {
                        "Show or hide this toolbar icon. Hiding it turns off Paint."
                    } else {
                        "Show or hide this toolbar icon. Does not run the action."
                    })
                    .changed()
                {
                    if visible == action.default_visible {
                        app.main_toolbar_visibility.remove(action.id);
                    } else {
                        app.main_toolbar_visibility.insert(action.id.to_owned(), visible);
                    }
                    let notes = !visible && action.id == PAINT_NOTES && roll_paint_state(app) == Some(true);
                    if notes {
                        toggle_paint_notes(app);
                    }
                    let assets = !visible && action.id == PAINT && app.asset_paint;
                    if assets {
                        app.set_asset_paint(false);
                    }
                    let disarmed = notes || assets;
                    let visibility = if visible { "shown" } else if disarmed { "hidden (mode off)" } else { "hidden" };
                    app.status = format!("Toolbar: {} {visibility}", action.label);
                    app.save_config();
                }
            }
        });
}
