// v1099 (card t_378c671a, UI sweep panels-align-c): ASSET RACK label / control
// alignment, measured on the painted frames (the v1081/v1092 idiom).
type V1099Paint = Vec<(String, f32, egui::Color32, egui::Rect)>;

fn v1099_open(tag: &str, screen: egui::Vec2, w: f32, group_dir: bool) -> V1099Paint {
    let dir = std::env::temp_dir().join(format!("slooper-v1099-{tag}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("drums").join("kicks")).unwrap();
    for path in [
        dir.join("kick.wav"),
        dir.join("a-very-long-root-file-name.wav"),
        dir.join("hat.wav"),
        dir.join("drums").join("snare.wav"),
        dir.join("drums").join("clap-long-name.wav"),
        dir.join("drums").join("kicks").join("k1.wav"),
        dir.join("drums").join("kicks").join("kick-deep-and-long.wav"),
    ] {
        std::fs::write(path, b"x").unwrap();
    }
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    app.rack.clear();
    let mut f = RackFolder::new(dir.to_string_lossy().into_owned());
    f.rescan();
    app.rack.push(f);
    app.rack_files_gen = app.rack_files_gen.wrapping_add(1);
    app.rack_group_by_dir = group_dir;
    let pa = crate::assets::Asset::audio(
        app.assets.len() as u32,
        "project-take".into(),
        std::path::PathBuf::from("/nonexistent/proj-take.wav"),
        Arc::from(vec![0.0f32; 16]),
        true,
    );
    app.assets.push(pa.mark_project());
    app.sel_asset = Some(app.assets.len() - 1);
    // Private projects dir: the default (`paths::home_dir()/slooper-projects`)
    // is the shared runner profile on Windows (HOME swaps don't move it), where
    // sibling tests leave extra project files (rt, w12d). Those add rack rows,
    // push the selected-asset action row out of the 640 px float, and Quantize/
    // Trim/Remove vanish. A fixture-owned dir makes the row set deterministic.
    let projects = std::env::temp_dir().join(format!("slooper-v1099-proj-{tag}"));
    let _ = std::fs::remove_dir_all(&projects);
    std::fs::create_dir_all(&projects).unwrap();
    app.project_dir = projects.to_string_lossy().into_owned();
    for name in ["Mix.slooper", "Rough arrangement.slooper"] {
        std::fs::write(projects.join(name), b"{}").unwrap();
    }
    app.show_rack = true;
    app.side_wins.dock[0] = [0, 0, 0];
    app.side_wins.rack = [20.0, 20.0, w, 640.0];
    app.request_float_rect(0, [20.0, 20.0, w, 640.0]);
    let outer = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(w, 640.0));
    let mut v = Vec::new();
    for _ in 0..5 {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
            time: Some(test_time()),
            ..Default::default()
        };
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
        v.clear();
        for cs in out.shapes.iter() {
            match &cs.shape {
                egui::epaint::Shape::Text(t) => {
                    let g = t.galley.rect;
                    let r = egui::Rect::from_min_max(t.pos + g.min.to_vec2(), t.pos + g.max.to_vec2());
                    if !outer.expand(2.0).contains_rect(cs.clip_rect) || !cs.clip_rect.intersects(r) {
                        continue;
                    }
                    let f = &t.galley.job.sections[0].format;
                    v.push((t.galley.text().trim().to_string(), f.font_id.size, f.color, r));
                }
                egui::epaint::Shape::Rect(r)
                    if r.rect.width() > 6.0 && r.rect.width() < 450.0 && outer.expand(2.0).contains_rect(r.rect) =>
                {
                    v.push(("R".into(), r.corner_radius.nw as f32, r.fill, r.rect));
                }
                _ => {}
            }
        }
        let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        drop(prims);
        out.textures_delta.clear();
    }
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&projects);
    v
}

fn v1099_g(v: &V1099Paint, text: &str) -> egui::Rect {
    v.iter()
        .find(|(s, ..)| s == text)
        .map(|r| r.3)
        .unwrap_or_else(|| panic!("galley {text:?} not painted; have {:?}", v.iter().map(|(s, ..)| s.as_str()).collect::<Vec<_>>()))
}

#[test]
fn v1099_rack_labels_and_controls_share_one_column() {
    for (case, screen) in [("default", egui::vec2(1440.0, 853.0)), ("853", egui::vec2(853.0, 853.0))] {
        for group_dir in [false, true] {
            let mode = if group_dir { "folder" } else { "type" };
            let tag = format!("{case}-{mode}");
            let v = v1099_open(&tag, screen, 340.0, group_dir);
            let root = v1099_g(&v, "kick");
            let first = v1099_g(&v, "snare");
            let second = v1099_g(&v, "k1");
            let folder = v1099_g(&v, "- drums (4) *");
            let child = v1099_g(&v, "· - drums/kicks (2)");
            for (lead, names) in [
                (root.min.x, &["hat", "a-very-long-root-file-name", "project-take *", "Mix", "Rough arrangement"][..]),
                (first.min.x, &["clap-long-name"][..]),
                (second.min.x, &["kick-deep-and-long"][..]),
            ] {
                for name in names {
                    let r = v1099_g(&v, name);
                    assert!((r.min.x - lead).abs() <= 1.0, "{tag}: {name} at x={:.1}, column x={lead:.1}", r.min.x);
                }
            }
            for (r, offset) in [(first, 12.0), (second, 24.0), (folder, 0.0), (child, 12.0)] {
                assert!((r.min.x - root.min.x - offset).abs() <= 1.0, "{tag}: unexpected tree offset {r:?}, expected {offset}");
            }
            let roots = ["a-very-long-root-file-name", "hat", "kick"].map(|s| v1099_g(&v, s));
            for pair in roots.windows(2) {
                assert!((pair[1].center().y - pair[0].center().y - 23.0).abs() <= 1.0, "{tag}: root row spacing {pair:?}");
            }

            for names in [
                &["+ folder", "collapse all", "expand all", if group_dir { "group: folder" } else { "group: type" }][..],
                &["slooper-v1099-" /* folder title matched below */, "scan", "...", "+ sub", "x"][..],
                &["Quantize", "Trim", "Remove"][..],
            ] {
                let row: Vec<_> = names.iter().map(|&name| {
                    if name == "slooper-v1099-" {
                        v1099_g(&v, &format!("slooper-v1099-{tag} [primary]"))
                    } else {
                        v1099_g(&v, name)
                    }
                }).collect();
                for pair in row.windows(2) {
                    assert!((pair[1].center().y - pair[0].center().y).abs() <= 1.0, "{tag}: {names:?} off baseline {row:?}");
                    assert!(pair[0].max.x < pair[1].min.x, "{tag}: {names:?} overlap {row:?}");
                }
                eprintln!("v1099 {tag} {names:?}: {row:?}");
            }
            let asset = v1099_g(&v, "asset: project-take");
            let secs = v1099_g(&v, "0.00 s");
            let q = v1099_g(&v, "Quantize");
            let q_frame = v.iter().filter(|(s, _, _, r)| s == "R" && r.contains(q.center()))
                .map(|p| p.3).min_by(|a, b| a.area().total_cmp(&b.area()))
                .expect("Quantize frame");
            assert!((asset.min.x - secs.min.x).abs() <= 1.0 && (asset.min.x - q_frame.min.x).abs() <= 1.0, "{tag}: asset readout/action origin {asset:?} {secs:?} {q_frame:?}");
            eprintln!("v1099 {tag} aligned names: root={root:?}, first={first:?}, second={second:?}, folder={folder:?}, child={child:?}");
        }
    }
}

