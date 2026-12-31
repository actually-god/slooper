//! Optional icon toolbars: action shortcuts in the arranger header, and the
//! piano roll's own row (note tools only). Both bars share one button renderer
//! and one show/hide checklist, with separate saved choices. The checklist
//! never runs a command; hiding an armed editing mode also clears that mode.

use super::roll_commands::{join_blocker, split_blocker};
use super::{key_display, App, KeyBind, MidiAction, PianoRoll, RollTool};
use egui::{pos2, Painter, Popup, PopupCloseBehavior, Rect, Response, SetOpenCommand, Stroke, Ui};
use std::collections::BTreeMap;

/// A toolbar and what its tools read and edit.
pub(super) trait Bar: 'static {
    type Cx<'a>;
}

/// The arranger header.
impl Bar for App {
    type Cx<'a> = App;
}

/// The piano roll's row. The open roll is moved out of `App` while its window
/// draws, so roll tools get both halves.
impl Bar for PianoRoll {
    type Cx<'a> = RollCx<'a>;
}

pub(super) struct RollCx<'a> {
    app: &'a mut App,
    roll: &'a mut PianoRoll,
}

struct Action<B: Bar = App> {
    // Stable preference key, independent of label, order, and key binding.
    id: &'static str,
    label: &'static str,
    help: &'static str,
    default_visible: bool,
    paint: fn(&Painter, Rect, Stroke),
    shortcut: for<'a> fn(&B::Cx<'a>) -> Option<String>,
    disabled_reason: for<'a> fn(&B::Cx<'a>) -> Option<&'static str>,
    run: for<'a> fn(&mut B::Cx<'a>),
}

const CLIP_COLOR: &str = "clip_color";
const PAINT_NOTES: &str = "paint_notes";
const SELECT_NOTES: &str = "select_notes";
const ERASE_NOTES: &str = "erase_notes";
const PITCH_CURVE: &str = "pitch_curve";
const PAINT: &str = "paint";
const QUANTIZE_NOTES: &str = "quantize_notes";
const VEL_CURVE: &str = "vel_curve";

const ACTIONS: &[Action] = &[
    Action {
        id: "split",
        label: "Split",
        help: "Split the selected clip(s) at the playhead. The two halves keep playing seamlessly.",
        default_visible: true,
        paint: paint_split,
        shortcut: |app| app.short_keys[MidiAction::idx(MidiAction::SplitSelection)].map(KeyBind::label),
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
        shortcut: |app| app.short_keys[MidiAction::idx(MidiAction::CopyClips)].map(KeyBind::label),
        disabled_reason: |_| None,
        run: App::clipboard_copy,
    },
    Action {
        id: "merge",
        label: "Merge",
        help: "Replace the selected audio or MIDI clips with one new asset, keeping their timeline positions.",
        default_visible: false,
        paint: paint_merge,
        shortcut: |app| app.short_keys[MidiAction::idx(MidiAction::MergeSelection)].map(KeyBind::label),
        disabled_reason: |app| app.merge_selection_info().err(),
        run: App::merge_selection,
    },
    Action {
        id: "cut",
        label: "Cut",
        help: "Copy the selected clip(s) to the clip clipboard, then remove them from the arrangement. Rack audio files stay; undo restores them.",
        default_visible: false,
        paint: paint_cut,
        shortcut: |app| app.short_keys[MidiAction::idx(MidiAction::CutClips)].map(KeyBind::label),
        disabled_reason: |app| app.sel_clips.is_empty().then_some("Select clips to cut first."),
        run: App::clipboard_cut,
    },
    Action {
        id: "paste",
        label: "Paste",
        help: "Paste the copied clips at the playhead on the target track, keeping their relative offsets.",
        default_visible: false,
        paint: paint_paste,
        shortcut: |app| app.short_keys[MidiAction::idx(MidiAction::PasteClips)].map(KeyBind::label),
        disabled_reason: |app| app.clipboard.as_ref().is_none_or(|cb| cb.items.is_empty())
            .then_some("Paste: clipboard is empty. Select and copy clips first."),
        run: App::clipboard_paste,
    },
    Action {
        id: "redo",
        label: "Redo",
        help: "Redo the latest undone edit: clips, piano roll notes, effect chains, tempo, bindings. The automation editor keeps its own redo.",
        default_visible: false,
        paint: paint_redo,
        shortcut: |app| {
            app.short_keys[MidiAction::idx(MidiAction::Redo)].map(KeyBind::label)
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
        shortcut: |app| app.short_keys[MidiAction::idx(MidiAction::SelectAllClips)].map(KeyBind::label),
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
        shortcut: |app| app.short_keys[MidiAction::idx(MidiAction::DuplicateSelection)].map(KeyBind::label),
        disabled_reason: |app| app.sel_clips.is_empty().then_some("Select clips first."),
        run: App::duplicate_selection,
    },
    Action {
        id: "delete",
        label: "Delete",
        help: "Remove the selected arranger clips. The source assets stay in the rack.",
        default_visible: false,
        paint: paint_delete,
        shortcut: |app| app.short_keys[MidiAction::idx(MidiAction::DeleteSelection)].map(KeyBind::label),
        disabled_reason: |app| app.sel_clips.is_empty().then_some("Select arranger clips first to delete them."),
        run: App::delete_selection,
    },
    Action {
        id: "undo",
        label: "Undo",
        help: "Undo the latest change, whichever window it was made in: clips, notes, automation curves, mixer, effects, samples, tempo, bindings.",
        default_visible: false,
        paint: paint_undo,
        shortcut: |app| {
            app.short_keys[MidiAction::idx(MidiAction::Undo)].map(KeyBind::label)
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
        shortcut: |app| app.short_keys[MidiAction::idx(MidiAction::CommandPalette)].map(KeyBind::label),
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
        help: "Select every arranger track. The key does this while the pointer is on the mixer. Clip selection is unchanged.",
        default_visible: false,
        paint: paint_select_all_tracks,
        shortcut: |app| app.short_keys[MidiAction::idx(MidiAction::SelectAllClips)].map(KeyBind::label),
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
        shortcut: |app| app.short_keys[MidiAction::idx(MidiAction::NudgeLeft)].map(KeyBind::label),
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
        shortcut: |app| app.short_keys[MidiAction::idx(MidiAction::NudgeRight)].map(KeyBind::label),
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
        id: PAINT,
        label: "Paint",
        help: "Drag along an arranger lane to place copies of the selected rack asset back to back. Right-drag deletes the clips you cross. Esc turns it off.",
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
    Action {
        id: "quantize_clips",
        label: "Quantize clips",
        help: "Snap the selected clip starts to the nearest snap grid line. Lengths do not change.",
        default_visible: false,
        paint: paint_quantize_clips,
        shortcut: |_| None,
        disabled_reason: |app| {
            if app.sel_clips.is_empty() {
                Some("Select clips first.")
            } else if !app.snap_on {
                Some("Turn snap on first.")
            } else if app.drag_clip.is_some() || app.clip_resize.is_some() {
                Some("Finish the current clip drag first.")
            } else {
                None
            }
        },
        run: App::quantize_clips,
    },
];

fn paint_quantize_clips(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    let at = |x, y| pos2(c.x + x, c.y + y);
    // Two grid lines, with a clip block sitting flush against the left one.
    for x in [-6.0, 6.0] {
        p.line_segment([at(x, -6.0), at(x, 6.0)], stroke);
    }
    let block = [at(-6.0, -2.5), at(2.0, -2.5), at(2.0, 2.5), at(-6.0, 2.5)];
    for edge in block.windows(2) {
        p.line_segment([edge[0], edge[1]], stroke);
    }
}

/// Why a selection tool is off; same words as the right-click menu's rows.
pub(super) const NO_NOTES_SELECTED: &str = "no notes selected \u{b7} click a note or ctrl+drag a box first";

pub(super) const NO_NOTES_IN_PATTERN: &str = "no notes in this pattern";

/// The piano roll's row. Note tools only: nothing that acts on arranger clips,
/// and no roll tool in the arranger bar above. A command is one entry here;
/// tools that paste anchor at `roll.playhead_tick`, as the paste key does.
const ROLL_ACTIONS: &[Action<PianoRoll>] = &[Action {
    id: PAINT_NOTES,
    label: RollTool::Paint.name(),
    help: "Paint notes by dragging along a piano-roll row. Shift+drag also works with this mode off.",
    default_visible: true,
    paint: paint_pencil,
    shortcut: |_| None,
    disabled_reason: |_| None,
    run: |cx| toggle_roll_tool(cx, RollTool::Paint),
}, Action {
    id: SELECT_NOTES,
    label: RollTool::Select.name(),
    help: "Drag a box over empty grid to select notes. Click empty grid to clear the selection. Notes still move and resize. Ctrl+drag also works with this mode off.",
    default_visible: true,
    paint: |p, r, stroke| paint_strokes(p, r, stroke, crate::kit::SELECT_STROKES),
    shortcut: |_| None,
    disabled_reason: |_| None,
    run: |cx| toggle_roll_tool(cx, RollTool::Select),
}, Action {
    id: ERASE_NOTES,
    label: RollTool::Erase.name(),
    help: "Click a note to delete it, or drag to delete every note you cross. Shift+right-drag also works with this mode off.",
    default_visible: true,
    paint: |p, r, stroke| paint_strokes(p, r, stroke, crate::kit::ERASER_STROKES),
    shortcut: |_| None,
    disabled_reason: |_| None,
    run: |cx| toggle_roll_tool(cx, RollTool::Erase),
}, Action {
    id: PITCH_CURVE,
    label: RollTool::PitchCurve.name(),
    help: "Drag across a note to draw its pitch curve, using the continuous / simple setting below. Z+drag also works with this mode off.",
    default_visible: true,
    paint: |p, r, stroke| paint_strokes(p, r, stroke, crate::kit::PITCH_CURVE_STROKES),
    shortcut: |_| None,
    disabled_reason: |_| None,
    run: |cx| toggle_roll_tool(cx, RollTool::PitchCurve),
}, Action {
    id: "cut_notes",
    label: "Cut notes",
    help: "Copy the selected notes to the note clipboard, then remove them. Paste works in any track's roll.",
    default_visible: true,
    paint: paint_cut,
    shortcut: |cx| cx.app.short_keys[MidiAction::idx(MidiAction::CutClips)].map(KeyBind::label),
    disabled_reason: |cx| cx.roll.sel_notes.is_empty().then_some(NO_NOTES_SELECTED),
    run: |cx| cx.app.roll_cut_notes(cx.roll),
}, Action {
    id: "copy_notes",
    label: "Copy notes",
    help: "Copy the selected notes to the note clipboard. Paste works in any track's roll.",
    default_visible: true,
    paint: paint_copy,
    shortcut: |cx| cx.app.short_keys[MidiAction::idx(MidiAction::CopyClips)].map(KeyBind::label),
    disabled_reason: |cx| cx.roll.sel_notes.is_empty().then_some(NO_NOTES_SELECTED),
    run: |cx| cx.app.roll_copy_notes(cx.roll),
}, Action {
    id: "paste_notes",
    label: "Paste notes",
    help: "Paste the note clipboard at the playhead, including notes copied in another track's roll.",
    default_visible: true,
    paint: paint_paste,
    shortcut: |cx| cx.app.short_keys[MidiAction::idx(MidiAction::PasteClips)].map(KeyBind::label),
    disabled_reason: |cx| cx.app.roll_clip.as_ref().is_none_or(|c| c.is_empty())
        .then_some("note clipboard is empty \u{b7} copy some notes first"),
    run: |cx| cx.app.roll_paste_notes(cx.roll, cx.roll.playhead_tick),
}, Action {
    id: "duplicate_notes",
    label: "Duplicate notes",
    help: "Copy the selected notes and place the copy right after them. The originals stay.",
    default_visible: true,
    paint: paint_duplicate,
    shortcut: |cx| cx.app.short_keys[MidiAction::idx(MidiAction::DuplicateSelection)].map(KeyBind::label),
    disabled_reason: |cx| cx.roll.sel_notes.is_empty().then_some(NO_NOTES_SELECTED),
    run: |cx| cx.app.roll_duplicate_notes(cx.roll),
}, Action {
    id: "delete_notes",
    label: "Delete notes",
    help: "Delete the selected notes, or the selected legacy glide. A selected curve point goes before its note.",
    default_visible: true,
    paint: paint_delete,
    shortcut: |cx| cx.app.short_keys[MidiAction::idx(MidiAction::DeleteSelection)].map(KeyBind::label),
    // A selected curve point always has its note selected.
    disabled_reason: |cx| (cx.roll.sel_notes.is_empty() && cx.roll.selected_glide().is_none())
        .then_some("nothing selected \u{b7} select notes or a legacy glide first"),
    run: |cx| cx.app.roll_delete(cx.roll),
}, Action {
    id: "undo_notes",
    label: "Undo",
    help: "Undo the latest edit, in this piano roll or anywhere else in the project.",
    default_visible: true,
    paint: paint_undo,
    shortcut: |cx| cx.app.short_keys[MidiAction::idx(MidiAction::Undo)].map(KeyBind::label),
    disabled_reason: |cx| (cx.app.undo_unavailable() && !super::roll_history::roll_hist_dirty(cx.roll)).then_some("nothing to undo"),
    run: |cx| cx.roll.hist.step = Some(false),
}, Action {
    id: "redo_notes",
    label: "Redo",
    help: "Redo the latest undone edit, in this piano roll or anywhere else in the project.",
    default_visible: true,
    paint: paint_redo,
    shortcut: |cx| cx.app.short_keys[MidiAction::idx(MidiAction::Redo)].map(KeyBind::label),
    disabled_reason: |cx| (cx.app.redo_unavailable() || super::roll_history::roll_hist_dirty(cx.roll)).then_some("nothing to redo"),
    run: |cx| cx.roll.hist.step = Some(true),
}, Action {
    id: "select_all_notes",
    label: "Select all notes",
    help: "Select every note in the pattern.",
    default_visible: true,
    paint: paint_select_all,
    shortcut: |cx| cx.app.short_keys[MidiAction::idx(MidiAction::SelectAllClips)].map(KeyBind::label),
    disabled_reason: |cx| cx.roll.pat.notes.is_empty().then_some(NO_NOTES_IN_PATTERN),
    run: |cx| cx.app.roll_select_all(cx.roll),
}, Action {
    id: "deselect_notes",
    label: "Deselect notes",
    help: "Clear the selection in the piano roll. Notes and active tools stay as they are; Esc turns an active tool off first.",
    default_visible: true,
    paint: paint_empty_marquee,
    shortcut: |_| Some("Esc".into()),
    disabled_reason: |cx| (cx.roll.sel_notes.is_empty() && cx.roll.selected_glide().is_none())
        .then_some("nothing selected"),
    run: |cx| {
        let r = &mut *cx.roll;
        if let Some(echo) = super::roll_deselect(&mut r.sel_notes, &mut r.sel_bend, &mut r.sel_nb_pt) {
            cx.app.status = echo;
        }
    },
}, Action {
    id: "invert_notes",
    label: "Invert selection",
    help: "Select the notes that are not selected and deselect the rest. With none selected, selects them all.",
    // Opt-in: the least used of the selection tools.
    default_visible: false,
    paint: paint_invert_selection,
    shortcut: |_| None,
    disabled_reason: |cx| cx.roll.pat.notes.is_empty().then_some(NO_NOTES_IN_PATTERN),
    run: |cx| cx.app.roll_invert_selection(cx.roll),
}, Action {
    id: "nudge_notes_earlier",
    label: "Nudge notes earlier",
    help: "Move the selected notes one snap step earlier (1 tick with snap off). Shift+key moves one beat.",
    // Opt-in, like the other five note-movement tools below.
    default_visible: false,
    paint: |p, r, stroke| paint_nudge(p, r, stroke, -1.0),
    shortcut: |cx| cx.app.short_keys[MidiAction::idx(MidiAction::NudgeLeft)].map(KeyBind::label),
    disabled_reason: |cx| cx.roll.sel_notes.is_empty().then_some(NO_NOTES_SELECTED),
    run: |cx| cx.app.roll_nudge(cx.roll, -1, 0, false),
}, Action {
    id: "nudge_notes_later",
    label: "Nudge notes later",
    help: "Move the selected notes one snap step later (1 tick with snap off). Shift+key moves one beat.",
    default_visible: false,
    paint: |p, r, stroke| paint_nudge(p, r, stroke, 1.0),
    shortcut: |cx| cx.app.short_keys[MidiAction::idx(MidiAction::NudgeRight)].map(KeyBind::label),
    disabled_reason: |cx| cx.roll.sel_notes.is_empty().then_some(NO_NOTES_SELECTED),
    run: |cx| cx.app.roll_nudge(cx.roll, 1, 0, false),
}, Action {
    id: "transpose_notes_down",
    label: "Transpose down",
    help: "Move the selected notes one row (a semitone) down.",
    default_visible: false,
    paint: |p, r, stroke| paint_pitch_step(p, r, stroke, 1.0, false),
    shortcut: |cx| cx.app.short_keys[MidiAction::idx(MidiAction::NudgeDown)].map(KeyBind::label),
    disabled_reason: |cx| cx.roll.sel_notes.is_empty().then_some(NO_NOTES_SELECTED),
    run: |cx| cx.app.roll_nudge(cx.roll, 0, -1, false),
}, Action {
    id: "transpose_notes_up",
    label: "Transpose up",
    help: "Move the selected notes one row (a semitone) up.",
    default_visible: false,
    paint: |p, r, stroke| paint_pitch_step(p, r, stroke, -1.0, false),
    shortcut: |cx| cx.app.short_keys[MidiAction::idx(MidiAction::NudgeUp)].map(KeyBind::label),
    disabled_reason: |cx| cx.roll.sel_notes.is_empty().then_some(NO_NOTES_SELECTED),
    run: |cx| cx.app.roll_nudge(cx.roll, 0, 1, false),
}, Action {
    id: "octave_notes_down",
    label: "Octave down",
    help: "Move the selected notes an octave (12 rows) down. A note with no room below stays where it is.",
    default_visible: false,
    paint: |p, r, stroke| paint_pitch_step(p, r, stroke, 1.0, true),
    shortcut: |_| Some(key_display(egui::Key::PageDown)),
    disabled_reason: |cx| cx.roll.sel_notes.is_empty().then_some(NO_NOTES_SELECTED),
    run: |cx| cx.app.roll_octave(cx.roll, -12),
}, Action {
    id: "octave_notes_up",
    label: "Octave up",
    help: "Move the selected notes an octave (12 rows) up. A note with no room above stays where it is.",
    default_visible: false,
    paint: |p, r, stroke| paint_pitch_step(p, r, stroke, -1.0, true),
    shortcut: |_| Some(key_display(egui::Key::PageUp)),
    disabled_reason: |cx| cx.roll.sel_notes.is_empty().then_some(NO_NOTES_SELECTED),
    run: |cx| cx.app.roll_octave(cx.roll, 12),
}, Action {
    id: "split_notes",
    label: "Split notes",
    help: "Cut the selected notes in two at the playhead, or every note it crosses when none is selected. Each half keeps its part of the pitch curve.",
    // Opt-in, like Join, Legato and Zoom to fit below.
    default_visible: false,
    paint: paint_split,
    shortcut: |_| None,
    // A moving playhead would make the button flicker; the click answers then.
    disabled_reason: |cx| if cx.app.preview_running() { None } else { split_blocker(cx.roll) },
    run: |cx| cx.app.roll_split_notes(cx.roll),
}, Action {
    id: "join_notes",
    label: "Join notes",
    help: "Join the selected notes of the same pitch into one, gaps included. Velocity and pitch curve come from the first note.",
    default_visible: false,
    paint: paint_merge,
    shortcut: |_| None,
    disabled_reason: |cx| join_blocker(cx.roll),
    run: |cx| cx.app.roll_join_notes(cx.roll),
}, Action {
    id: "legato_notes",
    label: "Legato",
    help: "Make each selected note end where the next one starts, or every note when none is selected. The last notes keep their length.",
    default_visible: false,
    paint: paint_legato,
    shortcut: |_| None,
    disabled_reason: |cx| cx.roll.pat.notes.is_empty().then_some(NO_NOTES_IN_PATTERN),
    run: |cx| cx.app.roll_legato(cx.roll),
}, Action {
    id: QUANTIZE_NOTES,
    label: "Quantize notes",
    help: "Snap every note onto the quantize grid",
    default_visible: true,
    paint: paint_quantize,
    shortcut: |_| None,
    disabled_reason: |_| None,
    run: |cx| cx.app.quantize_roll_notes(cx.roll),
}, Action {
    id: VEL_CURVE,
    label: "Velocity curve",
    help: "Velocity lane is in bars mode: drag a bar to set its velocity. Click for curve mode (draw one freehand curve and every bar under it snaps to it), or hold Z while dragging in the lane.",
    default_visible: true,
    paint: paint_vel_curve,
    shortcut: |_| None,
    disabled_reason: |_| None,
    run: |cx| commit_vel_curve(cx.app, cx.app.vel_edit_mode != 1),
}, Action {
    id: "zoom_fit",
    label: "Zoom to fit",
    help: "Zoom and scroll so the selected notes fill the grid, or every note when none is selected.",
    default_visible: false,
    paint: paint_zoom_fit,
    shortcut: |_| None,
    disabled_reason: |cx| cx.roll.pat.notes.is_empty().then_some(NO_NOTES_IN_PATTERN),
    run: |cx| cx.app.roll_zoom_to_fit(cx.roll),
}];

const ROLL_TOGGLES: &[Toggle<PianoRoll>] = &[Toggle {
    id: PAINT_NOTES,
    active: |cx| cx.roll.tool == Some(RollTool::Paint),
    active_help: "Paint notes is on. Drag along a piano-roll row to paint, or click (or Esc) to turn off.",
}, Toggle {
    id: SELECT_NOTES,
    active: |cx| cx.roll.tool == Some(RollTool::Select),
    active_help: "Select is on. Drag a box over notes, click empty grid to clear the selection, or click here (or Esc) to turn off.",
}, Toggle {
    id: ERASE_NOTES,
    active: |cx| cx.roll.tool == Some(RollTool::Erase),
    active_help: "Erase is on. Click or drag over notes to delete them, or click here (or Esc) to turn off.",
}, Toggle {
    id: PITCH_CURVE,
    active: |cx| cx.roll.tool == Some(RollTool::PitchCurve),
    active_help: "Pitch curve is on. Drag across a note to draw its curve. Click here (or Esc) to turn off, then drag the curve's points to edit it.",
}, Toggle {
    id: VEL_CURVE,
    active: |cx| cx.app.vel_edit_mode == 1,
    active_help: "Velocity lane is in curve mode: drag across the lane to draw one freehand curve; on release every bar under the stroke snaps to its height at the bar's midpoint (only selected notes when a selection exists). One undo step per stroke. Click (or Esc) to return to bars.",
}];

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
struct Toggle<B: Bar = App> {
    id: &'static str,
    active: for<'a> fn(&B::Cx<'a>) -> bool,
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
        id: PAINT,
        active: |app| app.asset_paint,
        active_help: "Paint is on. Drag along a lane to place copies, right-drag to delete clips, or click (or Esc) to turn off.",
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

/// The nudge arrow stood upright (`dir` 1 = down, -1 = up). An octave gets a
/// second arrowhead.
fn paint_pitch_step(p: &Painter, r: Rect, stroke: Stroke, dir: f32, octave: bool) {
    let c = r.center();
    let at = |x, y: f32| pos2(c.x + x, c.y + dir * y);
    p.line_segment([at(0.0, -6.0), at(0.0, 6.0)], stroke);
    for tip in [6.0, 1.5].into_iter().take(1 + usize::from(octave)) {
        for x in [-4.0, 4.0] {
            p.line_segment([at(0.0, tip), at(x, tip - 4.0)], stroke);
        }
    }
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
    paint_strokes(p, r, stroke, crate::kit::PENCIL_STROKES);
}

/// An icon whose strokes the tool cursor draws too (`kit::ToolCursor`).
fn paint_strokes(p: &Painter, r: Rect, stroke: Stroke, lines: crate::kit::IconStrokes) {
    let c = r.center();
    for line in lines {
        for edge in line.windows(2) {
            p.line_segment([c + edge[0].into(), c + edge[1].into()], stroke);
        }
    }
}

fn paint_quantize(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    let at = |x, y| pos2(c.x + x, c.y + y);
    // The `paint_quantize_clips` family, for notes: two grid lines, with two
    // note blocks sitting flush against the left one.
    for x in [-6.0, 6.0] {
        p.line_segment([at(x, -6.0), at(x, 6.0)], stroke);
    }
    for (top, right) in [(-4.0, 0.0), (1.0, 3.0)] {
        let block = [at(-6.0, top), at(right, top), at(right, top + 3.0), at(-6.0, top + 3.0)];
        for edge in block.windows(2) {
            p.line_segment([edge[0], edge[1]], stroke);
        }
    }
}

/// Two notes end to end under a slur.
fn paint_legato(p: &Painter, r: Rect, stroke: Stroke) {
    paint_strokes(p, r, stroke, &[
        &[(-6.0, 1.0), (0.0, 1.0), (0.0, 5.0), (-6.0, 5.0), (-6.0, 1.0)],
        &[(0.0, 1.0), (6.0, 1.0), (6.0, 5.0), (0.0, 5.0)],
        &[(-4.0, -2.0), (-2.0, -4.0), (2.0, -4.0), (4.0, -2.0)],
    ]);
}

/// Four arrows from the middle out to the corners.
fn paint_zoom_fit(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let at = |dx: f32, dy: f32| pos2(c.x + x * dx, c.y + y * dy);
        for from in [at(1.5, 1.5), at(2.5, 6.0), at(6.0, 2.5)] {
            p.line_segment([from, at(6.0, 6.0)], stroke);
        }
    }
}

/// A paint brush: handle up-right, bristle tip down-left.
fn paint_brush(p: &Painter, r: Rect, stroke: Stroke) {
    paint_strokes(p, r, stroke, crate::kit::BRUSH_STROKES);
}

/// Arm a roll editing mode in place of the current one, or turn it off.
fn toggle_roll_tool(cx: &mut RollCx, tool: RollTool) {
    let Some(current) = cx.roll.tool.as_mut() else { return };
    let on = *current != tool;
    *current = if on { tool } else { RollTool::Draw };
    cx.app.status = if on {
        let how = match tool {
            RollTool::Select => "drag a box over notes",
            RollTool::Erase => "click or drag over notes to delete them",
            RollTool::PitchCurve => "drag across a note",
            RollTool::Paint | RollTool::Draw => "drag in the piano roll",
        };
        format!("{} on: {how}", tool.name())
    } else {
        format!("{} off", tool.name())
    };
}

/// Three velocity bars under one freehand stroke.
fn paint_vel_curve(p: &Painter, r: Rect, stroke: Stroke) {
    paint_strokes(p, r, stroke, crate::kit::VEL_CURVE_STROKES);
}

/// Velocity curve is a saved preference, not roll state.
pub(super) fn commit_vel_curve(app: &mut App, on: bool) {
    app.vel_edit_mode = u8::from(on);
    app.save_config();
    app.status = if on {
        "velocity lane: curve \u{b7} drag across the lane \u{b7} every bar under the stroke snaps to it"
    } else {
        "velocity lane: bars \u{b7} drag a bar to set its velocity"
    }
    .into();
}

/// Keep only overrides for registry IDs that differ from the action default:
/// unknown IDs (removed/future tools) are ignored, and the stored map stays sparse.
fn sanitize_for<B: Bar>(actions: &[Action<B>], raw: &BTreeMap<String, bool>) -> BTreeMap<String, bool> {
    actions
        .iter()
        .filter_map(|a| raw.get(a.id).filter(|&&v| v != a.default_visible).map(|&v| (a.id.to_owned(), v)))
        .collect()
}

pub(super) fn sanitize(raw: &BTreeMap<String, bool>) -> BTreeMap<String, bool> {
    sanitize_for(ACTIONS, raw)
}

pub(super) fn sanitize_roll(raw: &BTreeMap<String, bool>) -> BTreeMap<String, bool> {
    sanitize_for(ROLL_ACTIONS, raw)
}

impl<B: Bar> Action<B> {
    fn visible(&self, choices: &BTreeMap<String, bool>) -> bool {
        choices.get(self.id).copied().unwrap_or(self.default_visible)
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

/// A square split corner to corner, one half shaded: the two halves swap.
fn paint_invert_selection(p: &Painter, r: Rect, stroke: Stroke) {
    let c = r.center();
    let at = |x, y| c + egui::vec2(x, y);
    let square = [at(-5.0, -5.0), at(5.0, -5.0), at(5.0, 5.0), at(-5.0, 5.0), at(-5.0, -5.0)];
    for edge in square.windows(2) {
        p.line_segment([edge[0], edge[1]], stroke);
    }
    for k in [0.0, 3.5, 7.0] {
        p.line_segment([at(k - 5.0, 5.0), at(5.0, k - 5.0)], stroke);
    }
}

#[test]
fn v1101_toolbar_action_ids_are_unique() {
    let mut ids = std::collections::HashSet::new();
    for id in ACTIONS.iter().map(|a| a.id).chain(ROLL_ACTIONS.iter().map(|a| a.id)) {
        assert!(!id.is_empty() && ids.insert(id), "invalid or duplicate toolbar ID: {id}");
    }
}

/// A roll command as a later button would register it: it reads and calls the
/// app through its entry alone. Drawn by the roll toolbar's own renderer.
#[cfg(test)]
pub(super) fn roll_probe_strip(ui: &mut Ui, app: &mut App, roll: &mut PianoRoll) {
    const PROBE: Action<PianoRoll> = Action {
        id: "probe_paste",
        label: "Probe paste",
        help: "Paste the note clipboard at the playhead",
        default_visible: true,
        paint: paint_paste,
        shortcut: |cx| cx.app.short_keys[MidiAction::idx(MidiAction::PasteClips)].map(KeyBind::label),
        disabled_reason: |cx| cx.app.roll_clip.is_none().then_some("Copy notes first."),
        run: |cx| cx.app.roll_paste_notes(cx.roll, cx.roll.playhead_tick),
    };
    roll_strip(ui, app, roll, vec![&PROBE]);
}

#[cfg(test)]
pub(super) fn show_all_for_layout_test(app: &mut App) -> Vec<&'static str> {
    ACTIONS.iter().map(|action| {
        app.main_toolbar_visibility.insert(action.id.to_owned(), true);
        action.label
    }).collect()
}

/// The one toolbar button row: icon, hover help, selected state and
/// accessibility. `act` gets each response and decides what a click does.
fn strip<B: Bar>(
    ui: &mut Ui,
    cx: &mut B::Cx<'_>,
    actions: Vec<&'static Action<B>>,
    toggles: &'static [Toggle<B>],
    mut act: impl FnMut(&mut B::Cx<'_>, &Action<B>, Response),
) {
    for action in actions {
        let key = (action.shortcut)(cx);
        let disabled_reason = (action.disabled_reason)(cx);
        let toggle = toggles.iter().find(|t| t.id == action.id);
        let selected = toggle.is_some_and(|t| (t.active)(cx));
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
        act(cx, action, response);
    }
}

/// Draw into a wrapping row, after the grid controls when there is room.
pub(super) fn action_strip(ui: &mut Ui, app: &mut App) {
    let shown = ACTIONS.iter().filter(|a| a.visible(&app.main_toolbar_visibility)).collect();
    strip(ui, app, shown, TOGGLES, |app, action, response| {
        // Popup tools are keyed separately so command rows keep Action::run.
        if action.id == CLIP_COLOR {
            let pick = Popup::menu(&response)
                .id(egui::Id::new(("main_toolbar_palette", action.id)))
                .show(crate::kit::scrolled(super::clip_color_items))
                .and_then(|popup| popup.inner);
            if let Some(col) = pick {
                app.color_selection(col);
            }
        } else if response.clicked() {
            (action.run)(app);
        }
    });
}

/// The right-click menu shell every configurable toolbar shares: it opens at
/// the pointer and stays open while boxes are ticked.
pub(super) fn checklist(band: &Response, over_toolbar: bool, id: &'static str, rows: impl FnOnce(&mut Ui)) {
    let id = egui::Id::new(id);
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
        .show(crate::kit::scrolled(rows));
}

/// The right-click show/hide checklist. Returns the tool whose visibility the
/// user just changed, already written into `choices`.
fn picker<B: Bar>(
    band: &Response,
    over_toolbar: bool,
    id: &'static str,
    actions: &'static [Action<B>],
    choices: &mut BTreeMap<String, bool>,
    row_help: fn(&str) -> &'static str,
) -> Option<(&'static Action<B>, bool)> {
    let mut changed = None;
    checklist(band, over_toolbar, id, |ui| {
        for action in actions {
            let mut visible = action.visible(choices);
            if ui.checkbox(&mut visible, action.label).on_hover_text(row_help(action.id)).changed() {
                if visible == action.default_visible {
                    choices.remove(action.id);
                } else {
                    choices.insert(action.id.to_owned(), visible);
                }
                changed = Some((action, visible));
            }
        }
    });
    changed
}

pub(super) fn visibility_picker(app: &mut App, band: &Response, over_toolbar: bool) {
    let changed = picker(band, over_toolbar, "main_toolbar_tool_picker", ACTIONS,
        &mut app.main_toolbar_visibility, |id| if id == PAINT {
            "Show or hide this toolbar icon. Hiding it turns off Paint."
        } else {
            "Show or hide this toolbar icon. Does not run the action."
        });
    if let Some((action, visible)) = changed {
        let disarmed = !visible && action.id == PAINT && app.asset_paint;
        if disarmed {
            app.set_asset_paint(false);
        }
        let visibility = if visible { "shown" } else if disarmed { "hidden (mode off)" } else { "hidden" };
        app.status = format!("Toolbar: {} {visibility}", action.label);
        app.save_config();
    }
}

fn roll_strip(ui: &mut Ui, app: &mut App, roll: &mut PianoRoll, shown: Vec<&'static Action<PianoRoll>>) {
    strip(ui, &mut RollCx { app, roll }, shown, ROLL_TOGGLES, |cx, action, response| {
        if response.clicked() {
            (action.run)(cx);
        }
    });
}

/// The piano roll's own icon row, above its config row; the docked and floating
/// roll share it. The row keeps one button of height with every tool hidden, so
/// the right-click that brings them back still has somewhere to land.
pub(super) fn roll_toolbar(ui: &mut Ui, app: &mut App, roll: &mut PianoRoll) {
    let band = ui
        .horizontal_wrapped(|ui| {
            ui.set_min_height(ui.spacing().interact_size.y);
            let shown = ROLL_ACTIONS
                .iter()
                .filter(|a| a.visible(&app.roll_toolbar_visibility))
                .collect();
            roll_strip(ui, app, roll, shown);
            // The row's unused tail is toolbar too (right-click lands there).
            if ui.available_width().is_finite() {
                ui.allocate_space(egui::vec2(ui.available_size_before_wrap().x, 0.0));
            }
        })
        .response
        .on_hover_text("Right-click the toolbar to choose visible tools.");
    let over = ui.rect_contains_pointer(band.rect.intersect(ui.clip_rect()));
    let changed = picker(&band, over, "roll_toolbar_tool_picker", ROLL_ACTIONS,
        &mut app.roll_toolbar_visibility, |id| match id {
            PAINT_NOTES => "Show or hide this toolbar icon. Hiding it turns off Paint notes.",
            SELECT_NOTES => "Show or hide this toolbar icon. Hiding it turns off Select.",
            ERASE_NOTES => "Show or hide this toolbar icon. Hiding it turns off Erase.",
            PITCH_CURVE => "Show or hide this toolbar icon. Hiding it turns off Pitch curve.",
            VEL_CURVE => "Show or hide this toolbar icon. Hiding it returns the velocity lane to bars.",
            _ => "Show or hide this toolbar icon. Does not run the action.",
        });
    if let Some((action, visible)) = changed {
        // A hidden icon could not show or clear its mode, so hiding disarms it.
        let mut cx = RollCx { app: &mut *app, roll };
        let disarmed = !visible && ROLL_TOGGLES.iter().any(|t| t.id == action.id && (t.active)(&cx));
        if disarmed {
            (action.run)(&mut cx);
        }
        let visibility = if visible { "shown" } else if disarmed { "hidden (mode off)" } else { "hidden" };
        app.status = format!("Roll toolbar: {} {visibility}", action.label);
        app.save_config();
    }
}
