// v1044 measurement probe 2 (TEMP) - self-contained.
type V2 = (Vec<(String, egui::Rect)>, Vec<(egui::Color32, egui::Rect)>);

fn v1044b_frame(app: &mut App, ctx: &egui::Context, sz: egui::Vec2) -> V2 {
    let mut out_v: V2 = (Vec::new(), Vec::new());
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

fn v1044b_open(tag: &str, sz: egui::Vec2, seed: &dyn Fn(&mut App)) -> V2 {
    let ctx = egui::Context::default();
    let mut app = headless_app(&format!("v1044b-{tag}"));
    app.show_rack = false;
    app.show_binds = false;
    app.show_midi = false;
    app.show_mixer = false;
    seed(&mut app);
    v1044b_frame(&mut app, &ctx, sz)
}

fn v1044b_show(v: &V2, needles: &[&str]) {
    for (s, r) in &v.0 {
        if needles.iter().any(|n| s.contains(n)) {
            println!("  T {:>8.1} {:>8.1} {:>8.1} {:>8.1}  {s:?}", r.min.x, r.max.x, r.min.y, r.max.y);
        }
    }
}

#[test]
fn v1044_probe_learn_steps() {
    let v = v1044b_open("learn15", egui::vec2(1440.0, 853.0), &|a: &mut App| {
        a.arm_knob_learn(0);
        if let Some(k) = a.knob_learn.as_mut() { k.has_axis = true; k.axis_locked = false; k.locked = false; }
    });
    println!("== learn step1.5 ==");
    v1044b_show(&v, &["Axis found", "Lock axis", "then capture", "last message", "Cancel", "Restart"]);
    let v = v1044b_open("learn2", egui::vec2(1440.0, 853.0), &|a: &mut App| {
        a.arm_knob_learn(0);
        if let Some(k) = a.knob_learn.as_mut() { k.has_axis = true; k.axis_locked = true; k.locked = false; k.lo = 7; k.hi = 0; }
    });
    println!("== learn step2 ==");
    v1044b_show(&v, &["Axis locked", "minimum raw", "Lock min", "Cancel", "Restart"]);
}

#[test]
fn v1044_probe_setvalue_newsub_drums() {
    let v = v1044b_open("setvalue", egui::vec2(1440.0, 853.0), &|a: &mut App| {
        a.value_dialog = Some((0, "track.vol".into(), "50".into()));
        a.value_dialog_focus = true;
    });
    println!("== setvalue ==");
    v1044b_show(&v, &["Set value", "Value in", "Apply"]);
    let v = v1044b_open("newsub", egui::vec2(1440.0, 853.0), &|a: &mut App| {
        a.rack_newsub = Some((0, "kit".into()));
    });
    println!("== newsub ==");
    v1044b_show(&v, &["New sub-folder", "Create"]);
    let v = v1044b_open("drums", egui::vec2(1440.0, 853.0), &|a: &mut App| {
        a.show_drums = true;
        a.drum_commit_note = Some("kick - step 3".into());
    });
    println!("== drums ==");
    v1044b_show(&v, &["drums: commit", "kick - step", "OK"]);
}

#[test]
fn v1044_probe_igraph_degraded() {
    let v = v1044b_open("igraphdeg", egui::vec2(1440.0, 853.0), &|a: &mut App| {
        a.igraph_os_windows = true;
        a.win_backend = "wasapi".into();
        a.set_igraph_open(true);
    });
    println!("== igraph degraded ==");
    v1044b_show(&v, &["Instance routing", "other slooper", "No other", "start another", "pid"]);
}