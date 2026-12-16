// v1004 (card t_a5e4a960, UI sweep dialogs-misc-header): the small-dialogs /
// popups surface carries exactly ONE header row (the window title bar) on
// every one of its 9 windows — audit verdict + per-window inventory in the
// card comment. Nothing was there to consolidate, so this card ships NO pixel
// change; this pin LOCKS the minimal geometry so a future second header row
// (tab/preset/section-title row above the body) cannot regress in silently.
//
// The two 2-row surfaces are deliberately NOT merged (card intake, reading
// check 1): Instance routing's top row is the law-3 (v273) config row — a
// functional toolbar, body content; Learn knob's "Bind knob: {subject}" is a
// dynamic state banner naming the capture target, not a title repeat.
//
// Contract per surface, at default 1440x853 / 853 px fold / 560x380 min:
//   (a) the title galley sits at the window's top edge and its band is ONE
//       row tall (<= 30 px) — the title bar IS the header;
//   (b) a known body ANCHOR sits within CAP px of the window top — any header
//       row inserted between title bar and body pushes the anchor down and
//       turns the pin red (the "cannot regrow" tripwire);
//   (c) the window's key controls still paint (reachable);
//   (d) fixed-default windows keep their default height and nothing is
//       clipped below the window bottom.
// Family idiom: v594 header pins (band/offset ceilings) + v602 dialog seeds.
//
// Measured geometry (2026-12-15, identical on all three screens per surface):
//   title bar band +7..+28 px on ALL 9 windows (one row, family-aligned);
//   anchor offsets from the window top (cap = measured + ~9 px):
//     igraph Refresh +42.5 (50) · learn banner +41.0 (50) · palette hint
//     +43.0 (50) · valuemenu "Create automation clip" +63.5 (72) · drums OK
//     +60.5 (70) · setvalue Apply +80.5 (90, window 280x104) · rename Apply
//     +90.5 (100, window 300x114) · newsub Create +90.5 (100) · winmenu
//     "close this window" +228.5 (240). A regrown header row (~21 px, one
//     title band) pushes every anchor past its cap.

/// One painted frame -> every text galley (trimmed string, galley rect,
/// clip rect — carried for diagnostics; window membership below is
/// geometric, see v1004_in).
fn v1004_texts(app: &mut App, ctx: &egui::Context, screen: egui::Vec2) -> Vec<(String, egui::Rect, egui::Rect)> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
        time: Some(test_time()),
        ..Default::default()
    };
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let v: Vec<(String, egui::Rect, egui::Rect)> = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                let g = t.galley.rect;
                let r = egui::Rect::from_min_max(t.pos + g.min.to_vec2(), t.pos + g.max.to_vec2());
                Some((t.galley.text().trim().to_string(), r, cs.clip_rect))
            }
            _ => None,
        })
        .collect();
    let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    drop(prims);
    out.textures_delta.clear();
    v
}

/// Settle a few frames (window/animation settle) and return the galleys.
fn v1004_settle(app: &mut App, ctx: &egui::Context, sz: egui::Vec2) -> Vec<(String, egui::Rect, egui::Rect)> {
    let mut t = v1004_texts(app, ctx, sz);
    for _ in 0..3 {
        t = v1004_texts(app, ctx, sz);
    }
    t
}

/// Outer rect of the window whose layer sits under `at` (title-bar galley).
fn v1004_win_rect(ctx: &egui::Context, at: egui::Pos2) -> Option<egui::Rect> {
    let layer = ctx.layer_id_at(at)?;
    ctx.memory(|m| m.area_rect(layer.id))
}

/// Galleys whose center lies inside the window rect. NOTE: dialogs float
/// OVER the canvas and docked panels, so this is geometric, not layered —
/// fine for the UNIQUE-needle lookups below (windows paint LAST, so
/// next_back() lands on the dialog's own galley) and for the title/band
/// geometry; it must never feed a COUNT assertion (panel galleys
/// geometrically overlap and would be counted too).
fn v1004_in(t: &[(String, egui::Rect, egui::Rect)], win: egui::Rect) -> Vec<(String, egui::Rect, egui::Rect)> {
    t.iter()
        .filter(|(_, r, _)| win.contains(r.center()))
        .cloned()
        .collect()
}

/// Last in-window galley whose text CONTAINS `needle` (windows paint last).
fn v1004_find(t: &[(String, egui::Rect, egui::Rect)], win: egui::Rect, needle: &str) -> Option<egui::Rect> {
    v1004_in(t, win)
        .iter()
        .filter(|(s, _, _)| s.contains(needle))
        .map(|(_, r, _)| *r)
        .next_back()
}

/// One surface case: seed -> settle -> probe the header contract.
/// `cap` = max px from the window top to the anchor galley's top; `fixed_h`
/// = expected default window height when the window ships a default size.
#[allow(clippy::too_many_arguments)]
fn v1004_probe(
    label: &str,
    sz: egui::Vec2,
    seed: &dyn Fn(&mut App),
    title: &str,
    anchor: &str,
    cap: f32,
    fixed_h: Option<f32>,
    controls: &[&str],
) {
    let mut app = headless_app(&format!("v1004-{label}"));
    let ctx = egui::Context::default();
    seed(&mut app);
    let t = v1004_settle(&mut app, &ctx, sz);
    let title_rect = t
        .iter()
        .filter(|(s, _, _)| s.contains(title))
        .map(|(_, r, _)| *r)
        .next_back()
        .unwrap_or_else(|| panic!("{label}: title {title:?} not painted at {sz:?}"));
    let win = v1004_win_rect(&ctx, title_rect.center())
        .unwrap_or_else(|| panic!("{label}: no window rect under the title"));
    let in_win = v1004_in(&t, win);
    // (a) title bar = the header, at the window's top edge.
    assert!(
        title_rect.min.y - win.min.y <= 8.0,
        "{label}: title bar not at the window top ({:.1} px down): {title_rect:?} vs {win:?}",
        title_rect.min.y - win.min.y
    );

    // header HEIGHT: the title bar band is ONE row (<= 30 px incl. padding;
    // measured 28 px identically on all 9 surfaces — same row height, same
    // placement, the family alignment the card asked for).
    let title_band = title_rect.max.y - win.min.y;
    assert!(
        title_band <= 30.0,
        "{label}: header band {title_band:.1} px is more than one row at {sz:?}"
    );
    // header band height = title bar bottom -> first body row (report + tripwire floor)
    let first_body = in_win
        .iter()
        .filter(|(_, r, _)| r.min.y > title_rect.max.y - 0.5)
        .min_by(|a, b| a.1.min.y.partial_cmp(&b.1.min.y).unwrap());

    // (b) the anchor sits within `cap` px of the window top: a header row
    //     inserted above the body shifts it and turns this red.
    let anchor_rect = v1004_find(&t, win, anchor)
        .unwrap_or_else(|| panic!("{label}: anchor {anchor:?} not painted at {sz:?}"));
    let anchor_off = anchor_rect.min.y - win.min.y;
    assert!(
        anchor_off <= cap,
        "{label}: header regrew — anchor {anchor:?} sits {anchor_off:.1} px under the window top (cap {cap:.0}) at {sz:?}"
    );
    assert!(
        anchor_rect.min.y >= title_rect.max.y - 0.5,
        "{label}: anchor {anchor:?} overlaps the title bar {title_rect:?}"
    );

    // (c) key controls still paint inside the window (reachable).
    for c in controls {
        assert!(
            v1004_find(&t, win, c).is_some(),
            "{label}: control {c:?} no longer paints at {sz:?}"
        );
    }

    // (d) fixed-default windows keep their height; nothing clips out.
    if let Some(h) = fixed_h {
        assert!(
            (win.height() - h).abs() <= 1.0,
            "{label}: window height {} != default {h} at {sz:?} (a regrown header would stretch it)",
            win.height()
        );
        assert!(
            anchor_rect.max.y <= win.max.y + 0.5,
            "{label}: anchor {anchor:?} clipped below the window bottom {win:?}"
        );
    }

    eprintln!(
        "v1004 {label} {sz:?}: win {:.0}x{:.0} title +{:.1}..{:.1} first-body +{:.1} anchor[{anchor:?}] +{anchor_off:.1} (cap {cap:.0})",
        win.width(),
        win.height(),
        title_rect.min.y - win.min.y,
        title_rect.max.y - win.min.y,
        first_body.map(|(_, r, _)| r.min.y - win.min.y).unwrap_or(-1.0),
    );
}

/// The three probe screens: default, the 853 px fold, the minimum size.
fn v1004_screens() -> [(&'static str, egui::Vec2); 3] {
    [
        ("default", egui::vec2(1440.0, 853.0)),
        ("fold853", egui::vec2(853.0, 600.0)),
        ("min", egui::vec2(560.0, 380.0)),
    ]
}

/// Rack dialogs (Rename asset / New sub-folder / Set value): seed the draft
/// state directly (v602 harness idiom), real wav so the path caption is honest.
fn v1004_rack_seed(label: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("sp-uity-v1004-{label}")).join("samples");
    std::fs::create_dir_all(&dir).unwrap();
    v28_wav(&dir, "kick.wav");
    dir
}

/// Rename asset: ONE title row; the Apply button rides within the default
/// 110 px window (caption + draft row below the title, nothing else).
#[test]
fn v1004_rename_asset_single_header_row() {
    for (_, sz) in v1004_screens() {
        let dir = v1004_rack_seed("rename");
        let path = dir.join("kick.wav").to_string_lossy().into_owned();
        v1004_probe(
            "rename",
            sz,
            &move |app: &mut App| {
                app.rack_rename = Some((path.clone(), "kick2".to_string(), false));
            },
            "Rename asset",
            "Apply",
            100.0,
            Some(114.0),
            &["Apply"],
        );
    }
}

/// New sub-folder: ONE title row; Create rides the auto-sized window.
#[test]
fn v1004_new_subfolder_single_header_row() {
    for (_, sz) in v1004_screens() {
        v1004_probe(
            "newsub",
            sz,
            &|app: &mut App| {
                app.rack_newsub = Some((0, "new-folder".to_string()));
            },
            "New sub-folder",
            "Create",
            100.0,
            None,
            &["Create"],
        );
    }
}

/// Set value dialog: ONE title row (the dynamic subject is already IN the
/// title — family idiom); Apply rides the default 90 px window.
#[test]
fn v1004_set_value_dialog_single_header_row() {
    for (_, sz) in v1004_screens() {
        v1004_probe(
            "setvalue",
            sz,
            &|app: &mut App| {
                app.value_dialog = Some((0, "track.vol".to_string(), "50".to_string()));
                app.value_dialog_focus = true;
            },
            "Set value",
            "Apply",
            90.0,
            Some(104.0),
            &["Apply"],
        );
    }
}

/// Set value mini menu (v541): title = the target description, ONE row; the
/// menu items ride directly below it.
#[test]
fn v1004_set_value_menu_single_header_row() {
    for (_, sz) in v1004_screens() {
        let title = crate::automation::describe_target("track.vol");
        v1004_probe(
            "valuemenu",
            sz,
            &|app: &mut App| {
                app.value_menu = Some((0, "track.vol".to_string(), 100.0, egui::pos2(300.0, 120.0)));
                app.value_menu_armed = true;
            },
            &title,
            "Create automation clip",
            72.0,
            None,
            &["Create automation clip"],
        );
    }
}

/// Learn knob: title bar + the "Bind knob: {subject}" STATE BANNER as the
/// first body row directly beneath it (banner = dynamic capture target,
/// excluded from consolidation per reading check 1 — but it must stay the
/// FIRST body row: no hidden header may grow between title and banner).
#[test]
fn v1004_learn_knob_banner_is_first_body_row() {
    for (_, sz) in v1004_screens() {
        v1004_probe(
            "learn",
            sz,
            &|app: &mut App| {
                app.arm_knob_learn(0);
            },
            "Learn knob",
            "Bind knob:",
            50.0,
            None,
            &["Bind knob:", "1. Move the knob"],
        );
    }
}

/// Command palette: usage hints already live IN the title; the query box is
/// the first body row directly beneath it.
#[test]
fn v1004_command_palette_single_header_row() {
    for (_, sz) in v1004_screens() {
        v1004_probe(
            "palette",
            sz,
            &|app: &mut App| {
                app.palette = Some((String::new(), 0));
                app.palette_armed = true;
            },
            "Enter run",
            "type to filter",
            50.0,
            None,
            &["type to filter"],
        );
    }
}

/// Window menu (slot menu): ONE title row; the dock/tab/float/close controls
/// ride below it, "close this window" last and still reachable.
#[test]
fn v1004_window_menu_single_header_row() {
    for (_, sz) in v1004_screens() {
        v1004_probe(
            "winmenu",
            sz,
            &|app: &mut App| {
                app.show_rack = true;
                app.win_menu = Some((0, [300.0, 120.0]));
                app.win_menu_armed = true;
            },
            "window menu",
            "close this window",
            240.0,
            None,
            &["close this window"],
        );
    }
}

/// Instance routing: title bar + the law-3 (v273) top CONFIG ROW directly
/// beneath it (Refresh first) — the established family idiom; a section
/// title must never grow between title and config row.
#[test]
fn v1004_igraph_config_row_rides_below_title() {
    for (_, sz) in v1004_screens() {
        v1004_probe(
            "igraph",
            sz,
            &|app: &mut App| {
                app.set_igraph_open(true);
            },
            "Instance routing",
            "Refresh",
            50.0,
            None,
            &["Refresh"],
        );
    }
}

/// drums commit notice: ONE title row; note label + OK ride below it.
#[test]
fn v1004_drums_commit_single_header_row() {
    for (_, sz) in v1004_screens() {
        v1004_probe(
            "drums",
            sz,
            &|app: &mut App| {
                // the notice window rides inside the DRUM MACHINE window
                // body (drum_win_body) — open the host first (v52 idiom).
                app.show_drums = true;
                app.drum_commit_note = Some("kick · step 3".to_string());
            },
            "drums: commit to track",
            "OK",
            70.0,
            None,
            &["OK"],
        );
    }
}