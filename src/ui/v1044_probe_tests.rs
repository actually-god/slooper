// v1044 measurement probe (TEMP — deleted after measuring).
type V = (Vec<(String, egui::Rect)>, Vec<(egui::Color32, egui::Rect)>);

fn v1044f(app: &mut App, ctx: &egui::Context, sz: egui::Vec2) -> V {
    let mut out_v: V = (Vec::new(), Vec::new());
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

fn dump(tag: &str, v: &V) {
    println!("== {tag} galley rects (x0..x1 y0..y1) ==");
    for (s, r) in &v.0 {
        println!("  T {:>8.1} {:>8.1} {:>8.1} {:>8.1}  {s:?}", r.min.x, r.max.x, r.min.y, r.max.y);
    }
    println!("== {tag} filled rects ==");
    for (f, r) in &v.1 {
        println!("  R {:>8.1} {:>8.1} {:>8.1} {:>8.1}  fill=({},{},{})", r.min.x, r.max.x, r.min.y, r.max.y, f.r(), f.g(), f.b());
    }
}

fn open(tag: &str, sz: egui::Vec2, seed: &dyn Fn(&mut App)) -> V {
    let ctx = egui::Context::default();
    let mut app = headless_app(&format!("v1044m-{tag}"));
    app.show_rack = false;
    app.show_binds = false;
    app.show_midi = false;
    app.show_mixer = false;
    seed(&mut app);
    v1044f(&mut app, &ctx, sz)
}

#[test]
fn v1044_probe_learn() {
    // step-2 state: axis found + locked -> min row (label + Lock min button)
    let v = open("learn2", egui::vec2(1440.0, 853.0), &|a: &mut App| {
        a.arm_knob_learn(0);
        if let Some(k) = a.knob_learn.as_mut() {
            k.has_axis = true;
            k.axis_locked = true;
            k.locked = true; // step 3: max row (label + Finish button)
            k.lo = 12;
            k.hi = 127;
        }
    });
    dump("learn-step3", &v);
}

#[test]
fn v1044_probe_winmenu() {
    let v = open("winmenu", egui::vec2(1440.0, 853.0), &|a: &mut App| {
        a.show_rack = true;
        a.win_menu = Some((0, [300.0, 120.0]));
        a.win_menu_armed = true;
    });
    dump("winmenu", &v);
}

#[test]
fn v1044_probe_palette() {
    let v = open("palette", egui::vec2(1440.0, 853.0), &|a: &mut App| {
        a.palette = Some((String::new(), 0));
        a.palette_armed = true;
    });
    dump("palette", &v);
}

#[test]
fn v1044_probe_valuemenu() {
    let v = open("valuemenu", egui::vec2(1440.0, 853.0), &|a: &mut App| {
        a.value_menu = Some((0, "track.vol".into(), 100.0, egui::pos2(300.0, 120.0)));
        a.value_menu_armed = true;
    });
    dump("valuemenu", &v);
}

#[test]
fn v1044_probe_rename() {
    let v = open("rename", egui::vec2(1440.0, 853.0), &|a: &mut App| {
        a.rack_rename = Some(("/x/kick.wav".into(), "kick2".into(), false));
    });
    dump("rename", &v);
}

#[test]
fn v1044_probe_igraph() {
    let v = open("igraph", egui::vec2(1440.0, 853.0), &|a: &mut App| {
        a.igraph_os_windows = false;
        a.win_backend = "jack".into();
        a.set_igraph_open(true);
    });
    dump("igraph", &v);
}