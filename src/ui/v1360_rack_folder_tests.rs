// v1360 (card t_6d83ae05): every rack row names its folder. Two rack folders
// share the base name `samples`; each holds `kick.wav` at its root and in
// `drums/`, and two project assets share the name `take`.

type V1360Text = Vec<(String, egui::Rect)>;

fn v1360_frame(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> V1360Text {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 1400.0))),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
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

struct V1360Rig {
    app: App,
    ctx: egui::Context,
    root: std::path::PathBuf,
}

fn v1360_open(tag: &str, width: f32, group_dir: bool) -> V1360Rig {
    let mut app = headless_app(tag);
    let root = std::env::temp_dir().join(format!("sp-v1360-{tag}"));
    let _ = std::fs::remove_dir_all(&root);
    app.rack.clear();
    for drive in ["drive-a", "drive-b"] {
        let folder = root.join(drive).join("samples");
        std::fs::create_dir_all(folder.join("drums")).unwrap();
        for file in [folder.join("kick.wav"), folder.join("drums").join("kick.wav")] {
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
        v1360_frame(&mut app, &ctx, vec![]);
    }
    V1360Rig { app, ctx, root }
}

/// The rows named `name`, top to bottom: (name rect, folder text on that line).
fn v1360_rows(seen: &V1360Text, name: &str) -> Vec<(egui::Rect, String)> {
    let mut rows: Vec<_> = seen
        .iter()
        .filter(|(s, _)| s == name)
        .map(|(_, r)| {
            let folder = seen
                .iter()
                .filter(|(_, f)| (f.center().y - r.center().y).abs() < 6.0 && f.min.x >= r.max.x)
                .filter(|(s, _)| !["AUDIO", "edit", "pref"].contains(&s.as_str()))
                .min_by(|a, b| a.1.min.x.total_cmp(&b.1.min.x))
                .map(|(s, _)| s.clone())
                .unwrap_or_default();
            (*r, folder)
        })
        .collect();
    rows.sort_by(|a, b| a.0.min.y.total_cmp(&b.0.min.y));
    rows
}

#[test]
fn v1360_same_name_rows_show_their_own_folder_and_use_their_own_file() {
    for group_dir in [false, true] {
        let tag = if group_dir { "pick-folder" } else { "pick-type" };
        let mut rig = v1360_open(tag, 340.0, group_dir);
        let seen = v1360_frame(&mut rig.app, &rig.ctx, vec![]);
        let kicks = v1360_rows(&seen, "kick");
        let folders: Vec<&str> = kicks.iter().map(|k| k.1.as_str()).collect();
        let mut sorted = folders.clone();
        sorted.sort_unstable();
        assert_eq!(
            sorted,
            ["drive-a/samples", "drive-a/samples/drums", "drive-b/samples", "drive-b/samples/drums"],
            "{tag}: each row names its folder without hovering; painted {folders:?}"
        );
        // Outside the rack folders the whole folder is the label.
        let takes = v1360_rows(&seen, "take *");
        assert_eq!(takes.len(), 2, "{tag}: both project assets are listed");
        assert!(
            takes[0].1.ends_with("bounce-1") && takes[1].1.ends_with("bounce-2"),
            "{tag}: project rows name their folder, got {takes:?}"
        );
        for (rect, folder) in &kicks {
            let want = rig
                .root
                .join(folder.split('/').collect::<std::path::PathBuf>())
                .join("kick.wav");
            let at = rect.center();
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            // Audition.
            v1360_frame(&mut rig.app, &rig.ctx, vec![egui::Event::PointerMoved(at)]);
            v1360_frame(&mut rig.app, &rig.ctx, vec![button(at, true)]);
            v1360_frame(&mut rig.app, &rig.ctx, vec![button(at, false)]);
            let picked = rig.app.sel_asset.map(|k| rig.app.assets[k].path.clone());
            assert_eq!(picked, Some(want.clone()), "{tag}: audition of {folder}");
            // Drag, after the double-click window has closed.
            rig.app.sel_asset = None;
            for _ in 0..30 {
                v1360_frame(&mut rig.app, &rig.ctx, vec![]);
            }
            v1360_frame(&mut rig.app, &rig.ctx, vec![button(at, true)]);
            let off = at + egui::vec2(60.0, 4.0);
            v1360_frame(&mut rig.app, &rig.ctx, vec![egui::Event::PointerMoved(off)]);
            v1360_frame(&mut rig.app, &rig.ctx, vec![egui::Event::PointerMoved(off)]);
            let carried = egui::DragAndDrop::payload::<usize>(&rig.ctx)
                .map(|k| rig.app.assets[*k].path.clone());
            assert_eq!(carried, Some(want), "{tag}: drag of {folder}");
            egui::DragAndDrop::clear_payload(&rig.ctx);
            v1360_frame(&mut rig.app, &rig.ctx, vec![button(off, false)]);
            for _ in 0..30 {
                v1360_frame(&mut rig.app, &rig.ctx, vec![]);
            }
        }
        let _ = std::fs::remove_dir_all(&rig.root);
    }
}

#[test]
fn v1360_narrow_rack_keeps_folders_apart() {
    for width in [340.0_f32, 240.0, 190.0] {
        let mut rig = v1360_open(&format!("narrow-{width}"), width, false);
        let seen = v1360_frame(&mut rig.app, &rig.ctx, vec![]);
        for (name, count) in [("kick", 4), ("take *", 2)] {
            let rows = v1360_rows(&seen, name);
            let folders: std::collections::BTreeSet<&str> =
                rows.iter().map(|r| r.1.as_str()).collect();
            assert_eq!(folders.len(), count, "{width}px {name}: folders stay distinct: {rows:?}");
            assert!(!folders.contains(""), "{width}px {name}: a row lost its folder: {rows:?}");
        }
        let _ = std::fs::remove_dir_all(&rig.root);
    }
}

#[test]
fn v1360_labels_elide_from_the_left_without_merging() {
    use super::rack_folder::{fit_label, folder_label, root_labels};
    let w = |s: &str| s.chars().count() as f32;
    let set = |v: &[&str]| {
        v.iter().map(|s| s.to_string()).collect::<std::collections::BTreeSet<_>>()
    };
    let labels = root_labels(["/x/drive-a/samples", "/x/drive-b/samples", "/x/loops"].into_iter());
    let got: Vec<&str> = labels.iter().map(|(_, l)| l.as_str()).collect();
    assert_eq!(got, ["drive-a/samples", "drive-b/samples", "loops"]);
    let base = std::path::Path::new("/users/me");
    let under = folder_label(std::path::Path::new("/users/me/takes"), &labels, base);
    assert_eq!(under, "~/takes");
    // Unambiguous: plain left elision.
    let one = set(&["pack/drums/kicks"]);
    assert_eq!(fit_label("pack/drums/kicks", &one, 8.0, w), "\u{2026}s/kicks");
    // Two folders ending alike: the differing name survives the cut.
    let two = set(&["drive-a/samples/drums", "drive-b/samples/drums"]);
    let fitted: Vec<String> = two.iter().map(|l| fit_label(l, &two, 12.0, w)).collect();
    assert_eq!(fitted, ["drive-a/sam\u{2026}", "drive-b/sam\u{2026}"]);
    // A long differing name cut at the far end still shows the difference.
    let long = set(&["kit-1-studio-session/oh", "kit-2-studio-session/oh"]);
    let fitted: std::collections::BTreeSet<String> =
        long.iter().map(|l| fit_label(l, &long, 10.0, w)).collect();
    assert_eq!(fitted.len(), 2, "{fitted:?}");
    assert!(fitted.iter().all(|s| w(s) <= 10.0), "{fitted:?}");
}

#[test]
fn v1360_folder_tone_clears_3_to_1_in_every_row_state() {
    use super::rack_folder::tone;
    use crate::kit::composited_contrast_ratio as ratio;
    for v in [crate::kit::dark_visuals(), crate::kit::light_visuals()] {
        let rest = tone(&v, false, false);
        for bg in [v.panel_fill, v.window_fill] {
            assert!(ratio(rest, bg) >= 3.0, "rest {:.2}", ratio(rest, bg));
        }
        let hot = ratio(tone(&v, false, true), v.widgets.hovered.weak_bg_fill);
        assert!(hot >= 3.0, "hovered {hot:.2}");
        let sel = ratio(tone(&v, true, false), v.selection.bg_fill);
        assert!(sel >= 3.0, "selected {sel:.2}");
    }
}
