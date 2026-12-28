// v1044 (card t_8c1a4cd6, UI sweep dialogs-misc-ALIGN): labels and their
// sliders/buttons share one aligned column / baseline per row group on the
// small dialogs and popups (Rename asset, New sub-folder, Set value, Learn
// knob, drums commit, value menu), measured on painted frames at the default
// 1440x853. Same measurement law as v1042 (card t_0b6e014d): LABEL left edge
// = galley rect (layout origin; glyph bearings are not layout), CONTROL rect
// = the painted widget frame, baseline = vertical centre; tolerance 1 px.
//
// ROW GROUPS (x = left edge, cy = vertical centre; measured before -> after):
//   Rename asset     note / name box / Apply all at ONE left edge (the window
//                    inner edge); unchanged.
//   New sub-folder   name box and Create frame share one left edge; unchanged.
//   Set value        note / mono box / Apply share one left edge; unchanged.
//   drums commit     note and OK frame share one left edge; unchanged.
//   value menu       the two stacked buttons share one left column; unchanged.
//   Learn knob       step rows: info captions share one left edge, each row's
//                    control sits on the caption baseline, footer Cancel /
//                    Restart share one baseline; unchanged.
//   Instance routing degraded copy rows share one left edge; unchanged.
//   window menu / command palette: every entry is a bare stacked `ui.button` /
//                    full-width row (no horizontal row, no absolute layout),
//                    so the column is shared by construction - pinned by
//                    source below.
//
// The probes that produced the BEFORE numbers were measurement scaffolding
// (deleted with this card); the pins below are the permanent record.

type V1044 = (Vec<(String, egui::Rect)>, Vec<(egui::Color32, egui::Rect)>);

/// One settled frame -> (galley text + LAYOUT rect, filled-rect fill + rect).
fn v1044_frame(app: &mut App, ctx: &egui::Context, sz: egui::Vec2) -> V1044 {
    let mut out_v: V1044 = (Vec::new(), Vec::new());
    for _ in 0..4 {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, sz)),
            time: Some(test_time()),
            ..Default::default()
        };
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
        out_v = (Vec::new(), Vec::new());
        for cs in out.shapes.iter() {
            match &cs.shape {
                egui::epaint::Shape::Text(t) => {
                    let g = t.galley.rect;
                    let r = egui::Rect::from_min_max(t.pos + g.min.to_vec2(), t.pos + g.max.to_vec2());
                    out_v.0.push((t.galley.text().trim().to_string(), r));
                }
                egui::epaint::Shape::Rect(r) if r.rect.width() > 4.0 && r.rect.height() > 4.0 => {
                    out_v.1.push((r.fill, r.rect));
                }
                _ => {}
            }
        }
        let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        drop(prims);
        out.textures_delta.clear();
    }
    out_v
}

/// The LAST galley whose trimmed text STARTS with `prefix` (windows paint
/// last; the main GUI has its own text).
fn v1044_label<'a>(v: &'a V1044, prefix: &str) -> &'a egui::Rect {
    &v.0
        .iter()
        .rev()
        .find(|(s, _)| s.starts_with(prefix))
        .unwrap_or_else(|| panic!("label {prefix:?} not painted"))
        .1
}

/// The painted widget frame enclosing a label's centre (button / text box /
/// checkbox frame): the control's true left edge, not the glyph bearing.
/// Width guard (same as `v1044_below` / the v1042 law): a control frame is a
/// narrow widget rect; the main GUI behind the dialog paints WIDE background
/// strips (the arrangement ruler bed, COL_RULER_BG, ~864 px) whose y-span can
/// swallow a label centre too. Without the guard the `min_by(height)` pick is
/// decided by a 1 px height margin (TextEdit 19 vs ruler 20) and flips on
/// runners where that margin inverts - CI measured the ruler at x=8 for the
/// newsub field. The guard excludes any background rect >= 400 px wide.
/// A short arranger row can still sit entirely behind a dialog field, so
/// prefer the topmost matching frame (the dialog paints after the arranger).
fn v1044_frame_of(v: &V1044, label: &egui::Rect) -> egui::Rect {
    let c = label.center();
    v.1
        .iter()
        .rev()
        .map(|(_, r)| *r)
        .find(|r| r.min.x <= c.x && r.max.x >= c.x && r.min.y <= c.y && r.max.y >= c.y && r.height() < 40.0 && r.width() < 400.0)
        .unwrap_or_else(|| panic!("no control frame around {label:?}"))
}

/// The control frame directly BELOW a label, overlapping its left edge
/// (stacked single-column dialogs: note / box / button rows).
fn v1044_below(v: &V1044, label: &egui::Rect) -> egui::Rect {
    v.1
        .iter()
        .map(|(_, r)| *r)
        .filter(|r| {
            r.min.y >= label.max.y - 0.5
                && r.min.y <= label.max.y + 48.0
                && r.min.x <= label.min.x + 1.0
                && r.max.x >= label.min.x
                && r.height() < 40.0
                && r.width() < 400.0
        })
        .min_by(|a, b| a.min.y.total_cmp(&b.min.y))
        .unwrap_or_else(|| panic!("no control below {label:?}"))
}

fn v1044_open(tag: &str, seed: &dyn Fn(&mut App)) -> V1044 {
    let ctx = egui::Context::default();
    let mut app = headless_app(&format!("v1044-{tag}"));
    // isolate: the asset rack / mixer panels sit behind the dialog's rows.
    app.show_rack = false;
    app.show_binds = false;
    app.show_midi = false;
    app.show_mixer = false;
    seed(&mut app);
    v1044_frame(&mut app, &ctx, egui::vec2(1440.0, 853.0))
}

/// Rename asset: the path note, the name box and Apply all start on the
/// window's one inner column.
#[test]
fn v1044_rename_rows_share_one_column() {
    let v = v1044_open("rename", &|a: &mut App| {
        a.rack_rename = Some(("/x/kick.wav".into(), "kick2".into(), false));
    });
    let note = *v1044_label(&v, "/x/kick.wav");
    let box_ = v1044_below(&v, &note);
    let apply = v1044_frame_of(&v, v1044_label(&v, "Apply"));
    eprintln!(
        "v1044 rename note x {:.1} box x {:.1} apply x {:.1}",
        note.min.x, box_.min.x, apply.min.x
    );
    assert!((note.min.x - box_.min.x).abs() <= 1.0, "note vs box column");
    assert!((note.min.x - apply.min.x).abs() <= 1.0, "note vs Apply column");
}

/// New sub-folder: the name box and Create share one left column.
#[test]
fn v1044_newsub_field_and_create_share_column() {
    let v = v1044_open("newsub", &|a: &mut App| {
        a.rack_newsub = Some((0, "kit".into()));
    });
    let draft = *v1044_label(&v, "kit");
    let field = v1044_frame_of(&v, &draft);
    let create = v1044_frame_of(&v, v1044_label(&v, "Create"));
    eprintln!("v1044 newsub field x {:.1} create x {:.1}", field.min.x, create.min.x);
    assert!((field.min.x - create.min.x).abs() <= 1.0, "field vs Create column");
}

/// Set value: the unit note, the mono box and Apply share one left column.
#[test]
fn v1044_setvalue_rows_share_one_column() {
    let v = v1044_open("setvalue", &|a: &mut App| {
        a.value_dialog = Some((0, "track.vol".into(), "50".into()));
        a.value_dialog_focus = true;
    });
    let note = *v1044_label(&v, "Value in");
    let box_ = v1044_below(&v, &note);
    let apply = v1044_frame_of(&v, v1044_label(&v, "Apply"));
    eprintln!(
        "v1044 setvalue note x {:.1} box x {:.1} apply x {:.1}",
        note.min.x, box_.min.x, apply.min.x
    );
    assert!((note.min.x - box_.min.x).abs() <= 1.0, "note vs box column");
    assert!((note.min.x - apply.min.x).abs() <= 1.0, "note vs Apply column");
}

/// drums commit: the notice line and OK share one left column.
#[test]
fn v1044_drums_note_and_ok_share_column() {
    let v = v1044_open("drums", &|a: &mut App| {
        a.show_drums = true;
        a.drum_commit_note = Some("kick - step 3".into());
    });
    let note = *v1044_label(&v, "kick - step 3");
    let ok = v1044_frame_of(&v, v1044_label(&v, "OK"));
    eprintln!("v1044 drums note x {:.1} ok x {:.1}", note.min.x, ok.min.x);
    assert!((note.min.x - ok.min.x).abs() <= 1.0, "note vs OK column");
}

/// value menu: the two stacked entries share one left column.
#[test]
fn v1044_valuemenu_buttons_share_one_column() {
    let v = v1044_open("valuemenu", &|a: &mut App| {
        a.value_menu = Some((0, "track.vol".into(), 100.0, egui::pos2(300.0, 120.0)));
        a.value_menu_armed = true;
    });
    let first = v1044_frame_of(&v, v1044_label(&v, "Set value"));
    let second = v1044_frame_of(&v, v1044_label(&v, "Create automation clip"));
    eprintln!(
        "v1044 valuemenu btn1 x {:.1} btn2 x {:.1}",
        first.min.x, second.min.x
    );
    assert!((first.min.x - second.min.x).abs() <= 1.0, "menu entries share one column");
}

/// Learn knob: every step keeps its info captions on ONE left edge, pairs
/// each row's control with the caption baseline, and keeps the footer on one
/// baseline. (Step rows are exclusive - one step paints per frame.)
#[test]
fn v1044_learn_step_rows_share_column_and_baseline() {
    // step 2: axis found, not locked yet -> [caption][caption][Lock axis + note]
    let v = v1044_open("learn2", &|a: &mut App| {
        a.arm_knob_learn(0);
        if let Some(k) = a.knob_learn.as_mut() {
            k.has_axis = true;
            k.axis_locked = false;
            k.locked = false;
        }
    });
    let l1 = *v1044_label(&v, "1. Axis found");
    let l2 = *v1044_label(&v, "last message seen");
    let lock = v1044_frame_of(&v, v1044_label(&v, "Lock axis"));
    let hint = *v1044_label(&v, "then capture");
    let cancel = v1044_frame_of(&v, v1044_label(&v, "Cancel"));
    let restart = v1044_frame_of(&v, v1044_label(&v, "Restart"));
    eprintln!(
        "v1044 learn2 captions x {:.1}/{:.1} lock x {:.1} cy lock/hint {:.1}/{:.1} cy cancel/restart {:.1}/{:.1}",
        l1.min.x, l2.min.x, lock.min.x, lock.center().y, hint.center().y, cancel.center().y, restart.center().y
    );
    assert!((l1.min.x - l2.min.x).abs() <= 1.0, "step-2 captions share one left edge");
    assert!((l1.min.x - lock.min.x).abs() <= 1.0, "Lock axis sits on the caption column");
    assert!((lock.center().y - hint.center().y).abs() <= 1.0, "Lock axis on its note baseline");
    assert!((cancel.center().y - restart.center().y).abs() <= 1.0, "footer on one baseline");
    // step 3: axis locked, min not locked yet -> [caption][label + Lock min]
    let v = v1044_open("learn3", &|a: &mut App| {
        a.arm_knob_learn(0);
        if let Some(k) = a.knob_learn.as_mut() {
            k.has_axis = true;
            k.axis_locked = true;
            k.locked = false;
            k.lo = 7;
            k.hi = 0;
        }
    });
    let s1 = *v1044_label(&v, "2. Axis locked");
    let s2 = *v1044_label(&v, "minimum raw value");
    let lock_min = v1044_frame_of(&v, v1044_label(&v, "Lock min"));
    eprintln!(
        "v1044 learn3 captions x {:.1}/{:.1} lock-min x {:.1} cy label/ctl {:.1}/{:.1}",
        s1.min.x, s2.min.x, lock_min.min.x, s2.center().y, lock_min.center().y
    );
    assert!((s1.min.x - s2.min.x).abs() <= 1.0, "step-3 captions share one left edge");
    assert!((s2.center().y - lock_min.center().y).abs() <= 1.0, "Lock min on the label baseline");
}

/// Instance routing (degraded view): the explanatory copy rows share one left
/// edge - the window's one inner column.
#[test]
fn v1044_igraph_copy_rows_share_one_column() {
    let v = v1044_open("igraph", &|a: &mut App| {
        a.igraph_os_windows = true;
        a.win_backend = "wasapi".into();
        a.set_igraph_open(true);
    });
    let r1 = *v1044_label(&v, "No other slooper instances");
    let r2 = *v1044_label(&v, "start another slooper instance");
    eprintln!(
        "v1044 igraph rows x {:.1}/{:.1} y {:.1}/{:.1}",
        r1.min.x, r2.min.x, r1.min.y, r2.min.y
    );
    assert!((r1.min.x - r2.min.x).abs() <= 1.0, "copy rows share one left edge");
}

/// Source pin (law 6/7): the window menu and the value menu paint every entry
/// as a bare stacked widget - no horizontal row, no absolute placement - so
/// their column is shared by construction. Needles concat-split (a source pin
/// inside ui.rs must not match its own literals).
#[test]
fn v1044_menu_entries_stack_in_one_column() {
    let ui = include_str!("../ui.rs");
    let prod = &ui[..ui.find("\nmod tests").unwrap_or(ui.len())];
    let i = prod.find("fn window_slot_menu(").unwrap();
    let seg = &prod[i..i + prod[i..].find("/// W8b p2-c: the live container HWND").unwrap()];
    assert!(seg.matches(".button(").count() >= 6, "window menu entries");
    assert_eq!(seg.matches("ui.horizontal(").count(), 0, "no horizontal menu row");
    assert_eq!(seg.matches("at_cursor(").count(), 0, "no absolute menu placement");
    let j = prod.find("fn value_menu_items(").unwrap();
    let seg2 = &prod[j..j + prod[j..].find("/// v29: click gestures for egui 0.36").unwrap()];
    assert!(seg2.matches(".button(").count() >= 2, "value menu entries");
    assert_eq!(seg2.matches("ui.horizontal(").count(), 0, "no horizontal menu row");
}