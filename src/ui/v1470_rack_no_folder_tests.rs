// v1470 (card t_989cb420): a rack row shows its name and kind badge only. Two
// rack folders share the base name `samples`; each holds `kick.wav` at its
// root and in `drums/`, and two project assets share the name `take`.

type V1470Text = Vec<(String, egui::Rect)>;

fn v1470_frame(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> V1470Text {
    // egui reads `InputState::modifiers` from this event, as winit sends it.
    let held = events
        .iter()
        .find_map(|e| match e {
            egui::Event::Key { modifiers, .. } => Some(*modifiers),
            _ => None,
        })
        .unwrap_or_default();
    let mut events = events;
    events.insert(0, egui::Event::ModifiersChanged(held));
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 1400.0))),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    ctx.global_style_mut(|s| {
        s.animation_time = 0.0;
        s.interaction.tooltip_delay = 0.0;
        s.interaction.tooltip_grace_time = 0.0;
        s.interaction.show_tooltips_only_when_still = false;
    });
    let mut out = ctx.run_ui(raw, |ui| {
        app.handle_shortcuts(ui.ctx());
        app.ui_root(ui);
    });
    let seen = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                let r = t.galley.rect.translate(t.pos.to_vec2());
                cs.clip_rect.intersects(r).then(|| (t.galley.text().trim().to_string(), r))
            }
            _ => None,
        })
        .collect();
    drop(ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point));
    out.textures_delta.clear();
    seen
}

struct V1470Rig {
    app: App,
    ctx: egui::Context,
    root: std::path::PathBuf,
}

const V1470_LONG: &str = "snare-with-a-very-long-descriptive-studio-name-pass-07";

fn v1470_open(tag: &str, width: f32, group_dir: bool) -> V1470Rig {
    let mut app = headless_app(tag);
    let root = std::env::temp_dir().join(format!("sp-v1470-{tag}"));
    let _ = std::fs::remove_dir_all(&root);
    app.rack.clear();
    for drive in ["drive-a", "drive-b"] {
        let folder = root.join(drive).join("samples");
        std::fs::create_dir_all(folder.join("drums")).unwrap();
        for file in [
            folder.join("kick.wav"),
            folder.join("drums").join("kick.wav"),
            folder.join("drums").join(V1470_LONG).with_extension("wav"),
        ] {
            crate::audio_io::export(&file, 48000, &[0.25; 64], crate::audio_io::ExportFormat::Wav)
                .unwrap();
        }
        let mut f = RackFolder::new(folder.to_string_lossy().into_owned());
        f.rescan();
        app.rack.push(f);
    }
    app.rack_files_gen = app.rack_files_gen.wrapping_add(1);
    app.rack_group_by_dir = group_dir;
    for bounce in ["bounce-1", "bounce-2"] {
        let asset = crate::assets::Asset::audio(
            app.assets.len() as u32,
            "take".into(),
            root.join(bounce).join("take.wav"),
            Arc::from(vec![0.0f32; 16]),
            true,
        );
        app.assets.push(asset.mark_project());
    }
    let projects = root.join("projects");
    std::fs::create_dir_all(&projects).unwrap();
    app.project_dir = projects.to_string_lossy().into_owned();
    app.show_rack = true;
    app.side_wins.dock[0] = [0, 0, 0];
    app.side_wins.rack = [20.0, 20.0, width, 1200.0];
    app.request_float_rect(0, [20.0, 20.0, width, 1200.0]);
    let ctx = egui::Context::default();
    for _ in 0..4 {
        v1470_frame(&mut app, &ctx, vec![]);
    }
    V1470Rig { app, ctx, root }
}

/// The rack's name galleys starting with `name`, top to bottom.
fn v1470_names(seen: &V1470Text, name: &str) -> V1470Text {
    let mut rows: Vec<_> = seen
        .iter()
        // Row names start at the rack's leading edge; the search box does not.
        .filter(|(s, r)| s.starts_with(name) && r.min.x < 60.0)
        .cloned()
        .collect();
    rows.sort_by(|a, b| a.1.min.y.total_cmp(&b.1.min.y));
    rows
}

/// Everything painted in the rack on the same line as `row`, right of the name.
fn v1470_line(seen: &V1470Text, row: egui::Rect) -> V1470Text {
    seen.iter()
        .filter(|(_, r)| (r.center().y - row.center().y).abs() < 8.0)
        .filter(|(_, r)| r.min.x > row.min.x && r.max.x < 400.0 && *r != row)
        .cloned()
        .collect()
}

fn v1470_assert_bare_rows(seen: &V1470Text, name: &str, count: usize, tag: &str) {
    let rows = v1470_names(seen, name);
    assert_eq!(rows.len(), count, "{tag}: {name} rows: {rows:?}");
    for (_, rect) in rows {
        let line: Vec<String> = v1470_line(seen, rect).into_iter().map(|(s, _)| s).collect();
        assert_eq!(line, ["AUDIO"], "{tag}: {name} row paints only its badge beside the name");
    }
}

#[test]
fn v1470_no_row_paints_a_folder() {
    for group_dir in [false, true] {
        let tag = if group_dir { "bare-folder" } else { "bare-type" };
        let mut rig = v1470_open(tag, 340.0, group_dir);
        let seen = v1470_frame(&mut rig.app, &rig.ctx, vec![]);
        v1470_assert_bare_rows(&seen, "kick", 4, tag);
        v1470_assert_bare_rows(&seen, "snare", 2, tag);
        v1470_assert_bare_rows(&seen, "take *", 2, tag);
        // Search results: Ctrl+F, then type, through the real box.
        for (query, name, count) in [("kick", "kick", 4), ("take", "take *", 2)] {
            // Press and release, so a second query is not a held key.
            for (key, modifiers) in [
                (egui::Key::Escape, egui::Modifiers::NONE),
                (egui::Key::F, egui::Modifiers::COMMAND),
            ] {
                for pressed in [true, false] {
                    let event = egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers,
                    };
                    v1470_frame(&mut rig.app, &rig.ctx, vec![event]);
                }
                v1470_frame(&mut rig.app, &rig.ctx, vec![]);
            }
            v1470_frame(&mut rig.app, &rig.ctx, vec![egui::Event::Text(query.into())]);
            v1470_frame(&mut rig.app, &rig.ctx, vec![]);
            let seen = v1470_frame(&mut rig.app, &rig.ctx, vec![]);
            assert!(v1470_names(&seen, "snare").is_empty(), "{tag}: {query:?} is filtering");
            v1470_assert_bare_rows(&seen, name, count, &format!("{tag} search {query}"));
        }
        let _ = std::fs::remove_dir_all(&rig.root);
    }
}

#[test]
fn v1470_names_get_the_freed_width() {
    for width in [340.0_f32, 240.0] {
        let mut rig = v1470_open(&format!("width-{width}"), width, false);
        let seen = v1470_frame(&mut rig.app, &rig.ctx, vec![]);
        let rows = v1470_names(&seen, "snare");
        assert_eq!(rows.len(), 2, "{width}px: {rows:?}");
        for (shown, rect) in rows {
            let badge = v1470_line(&seen, rect)
                .into_iter()
                .find(|(s, _)| s == "AUDIO")
                .expect("kind badge")
                .1;
            let gap = badge.min.x - rect.max.x;
            if width > 300.0 {
                // The whole name fits once no folder shares the line.
                assert_eq!(shown, V1470_LONG, "{width}px: the name is cut");
                assert!(gap >= 0.0, "{width}px: the name runs under the badge");
            } else {
                // Cut only by the badge reserve, within one character of it.
                assert!(
                    (0.0..55.0).contains(&gap),
                    "{width}px: {shown:?} stops {gap:.0}px short of the badge"
                );
            }
        }
        let _ = std::fs::remove_dir_all(&rig.root);
    }
}

#[test]
fn v1470_same_name_rows_hover_audition_and_drag_their_own_file() {
    for group_dir in [false, true] {
        let tag = if group_dir { "pick-folder" } else { "pick-type" };
        let mut rig = v1470_open(tag, 340.0, group_dir);
        let mut kicks = Vec::new();
        for drive in ["drive-a", "drive-b"] {
            let folder = rig.root.join(drive).join("samples");
            kicks.push(folder.join("kick.wav"));
            kicks.push(folder.join("drums").join("kick.wav"));
        }
        let takes = vec![
            rig.root.join("bounce-1").join("take.wav"),
            rig.root.join("bounce-2").join("take.wav"),
        ];
        for (name, files) in [("kick", kicks), ("take *", takes)] {
            let seen = v1470_frame(&mut rig.app, &rig.ctx, vec![]);
            let rows = v1470_names(&seen, name);
            assert_eq!(rows.len(), files.len(), "{tag}: {rows:?}");
            let mut found = Vec::new();
            for (_, rect) in rows {
                let at = rect.center();
                let button = |pos, pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                // Hover: the tooltip names the row's own file.
                v1470_frame(&mut rig.app, &rig.ctx, vec![egui::Event::PointerGone]);
                v1470_frame(&mut rig.app, &rig.ctx, vec![]);
                v1470_frame(&mut rig.app, &rig.ctx, vec![egui::Event::PointerMoved(at)]);
                v1470_frame(&mut rig.app, &rig.ctx, vec![]);
                let hover = v1470_frame(&mut rig.app, &rig.ctx, vec![]);
                let want = files
                    .iter()
                    .find(|f| {
                        let path = f.display().to_string();
                        hover.iter().any(|(s, _)| s.replace('\n', "").contains(&path))
                    })
                    .unwrap_or_else(|| panic!("{tag}: {name} hover shows no full path: {hover:?}"))
                    .clone();
                // Audition.
                v1470_frame(&mut rig.app, &rig.ctx, vec![button(at, true)]);
                v1470_frame(&mut rig.app, &rig.ctx, vec![button(at, false)]);
                let picked = rig.app.sel_asset.map(|k| rig.app.assets[k].path.clone());
                assert_eq!(picked, Some(want.clone()), "{tag}: audition");
                // Drag, after the double-click window has closed.
                rig.app.sel_asset = None;
                for _ in 0..30 {
                    v1470_frame(&mut rig.app, &rig.ctx, vec![]);
                }
                v1470_frame(&mut rig.app, &rig.ctx, vec![button(at, true)]);
                let off = at + egui::vec2(60.0, 4.0);
                v1470_frame(&mut rig.app, &rig.ctx, vec![egui::Event::PointerMoved(off)]);
                v1470_frame(&mut rig.app, &rig.ctx, vec![egui::Event::PointerMoved(off)]);
                let carried = egui::DragAndDrop::payload::<usize>(&rig.ctx)
                    .map(|k| rig.app.assets[*k].path.clone());
                assert_eq!(carried, Some(want.clone()), "{tag}: drag");
                egui::DragAndDrop::clear_payload(&rig.ctx);
                v1470_frame(&mut rig.app, &rig.ctx, vec![button(off, false)]);
                for _ in 0..30 {
                    v1470_frame(&mut rig.app, &rig.ctx, vec![]);
                }
                found.push(want);
            }
            found.sort();
            let mut all = files.clone();
            all.sort();
            assert_eq!(found, all, "{tag}: one {name} row per file");
        }
        let _ = std::fs::remove_dir_all(&rig.root);
    }
}
