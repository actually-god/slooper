// v598 (card t_0fcaecd0, UI sweep settings-overlap): pairwise galley-overlap
// sweep over the SETTINGS / MIDI BINDINGS / MIDI MONITOR surfaces at
// default (1440x853) / 853 fold / 560x380 min, scrolled to each extreme,
// plus narrow-window cases for the two floats. Reports every intersecting
// galley pair and every galley clipped past the surface's right edge.

/// One painted frame -> every text galley (trimmed string, absolute rect).
fn v598_texts(
    app: &mut App,
    ctx: &egui::Context,
    screen: egui::Vec2,
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Rect)> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let v: Vec<(String, egui::Rect)> = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                let g = t.galley.rect;
                let r =
                    egui::Rect::from_min_max(t.pos + g.min.to_vec2(), t.pos + g.max.to_vec2());
                Some((t.galley.text().trim().to_string(), r))
            }
            _ => None,
        })
        .collect();
    let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    drop(prims);
    out.textures_delta.clear();
    v
}

fn v598_settle(
    app: &mut App,
    ctx: &egui::Context,
    sz: egui::Vec2,
) -> Vec<(String, egui::Rect)> {
    let mut t = v598_texts(app, ctx, sz, vec![]);
    for _ in 0..3 {
        t = v598_texts(app, ctx, sz, vec![]);
    }
    t
}

fn v598_wheel(p: egui::Pos2, dy: f32) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(p),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, dy),
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

/// Report every intersecting galley pair + right-edge clips inside `region`.
fn v598_report(tag: &str, region: egui::Rect, t: &[(String, egui::Rect)]) {
    let inr: Vec<&(String, egui::Rect)> = t
        .iter()
        .filter(|(_, r)| region.intersects(*r))
        .collect();
    let mut pairs = 0;
    for i in 0..inr.len() {
        for j in (i + 1)..inr.len() {
            let (sa, ra) = inr[i];
            let (sb, rb) = inr[j];
            if ra.shrink(1.5).intersects(rb.shrink(1.5)) {
                pairs += 1;
                eprintln!("v598 OVERLAP {tag}: {sa:?} {ra:?}  <>  {sb:?} {rb:?}");
            }
        }
    }
    for (s, r) in &inr {
        if r.max.x > region.max.x - 1.0 && r.min.x < region.max.x - 1.0 {
            eprintln!("v598 CLIP-R {tag}: {s:?} right {:.1} > {:.1} rect {r:?}", r.max.x, region.max.x);
        }
    }
    eprintln!("v598 {tag}: {} galleys in region, {pairs} overlap pairs", inr.len());
}

fn v598_seed_binds(app: &mut App) {
    let mk = |target: &str, ty: u8, d1: u8, kind: u8| crate::config::ValueBind {
        target: target.into(),
        track: 0,
        bind: MidiBind { ty, ch: 0, d1 },
        kind,
        lo: 0,
        hi: 127,
    };
    app.value_binds.push(mk("track.vol", 1, 5, 0));
    app.value_binds.push(mk("track.mute", 1, 20, 1));
    app.value_binds.push(mk("master.vol", 1, 7, 0));
    app.value_binds.push(mk("fx:0:1", 2, 3, 0));
    app.value_binds.push(mk("synth:0", 1, 74, 1));
    app.value_binds.push(mk("track.pan", 1, 10, 0));
}

fn v598_seed_monitor(app: &mut App) {
    app.last_midi = Some(MidiLine {
        ts: "12:34:56".into(),
        type_name: "Note On".into(),
        describe: "C4 vel 100 ch 0".into(),
        raw_hex: "90 3C 64".into(),
    });
    app.midi_sources = vec!["Launchpad Pro MK3".into(), "nanoKONTROL2".into()];
    for i in 0..14 {
        app.midi_log.push_front(MidiLine {
            ts: format!("12:3{:02}", i % 60),
            type_name: if i % 3 == 0 { "Control Change".into() } else { "Note On".into() },
            describe: if i % 3 == 0 {
                format!("CC {} val {} ch {}", i, 100 - i, i % 16)
            } else {
                format!("C{} vel {} ch {}", 2 + i % 5, 64 + i % 60, i % 16)
            },
            raw_hex: format!("90 {:02X} {:02X}", 60 + i, 64 + i),
        });
    }
}

/// SETTINGS docked panel: default / fold / min, top + scrolled to bottom.
#[test]
fn v598_diag_settings() {
    for (label, sz) in [
        ("default", egui::vec2(1440.0, 853.0)),
        ("fold853", egui::vec2(853.0, 600.0)),
        ("min", egui::vec2(560.0, 380.0)),
    ] {
        let mut app = headless_app("v598set");
        let ctx = egui::Context::default();
        app.show_settings = true;
        let t = v598_settle(&mut app, &ctx, sz);
        let title = t
            .iter()
            .find(|(s, _)| s == "SETTINGS")
            .map(|(_, r)| *r)
            .expect("SETTINGS title");
        let region = egui::Rect::from_min_max(
            egui::pos2(0.0, title.min.y - 6.0),
            egui::pos2(412.0, sz.y),
        );
        v598_report(&format!("settings-{label}-top"), region, &t);
        // scroll to the very bottom
        let mid = egui::pos2(200.0, sz.y * 0.5);
        for _ in 0..40 {
            let ev = v598_wheel(mid, -60.0);
            let t2 = v598_texts(&mut app, &ctx, sz, ev);
            // keep the last frame as the state
            let _ = t2;
        }
        let t = v598_settle(&mut app, &ctx, sz);
        v598_report(&format!("settings-{label}-bottom"), region, &t);
    }
}

/// MIDI BINDINGS float: default / fold / min + narrow widths, top + bottom.
#[test]
fn v598_diag_binds() {
    for (label, sz, rect) in [
        ("default", egui::vec2(1440.0, 853.0), [620.0, 60.0, 780.0, 460.0]),
        ("fold853", egui::vec2(853.0, 600.0), [40.0, 40.0, 520.0, 520.0]),
        ("min", egui::vec2(560.0, 380.0), [20.0, 30.0, 520.0, 330.0]),
        ("narrow300", egui::vec2(1440.0, 853.0), [620.0, 60.0, 300.0, 460.0]),
        ("narrow200", egui::vec2(1440.0, 853.0), [620.0, 60.0, 200.0, 460.0]),
    ] {
        let mut app = headless_app("v598bnd");
        let ctx = egui::Context::default();
        app.show_binds = true;
        frame(&mut app, &ctx, vec![]);
        float_out(&mut app, 1);
        app.side_wins.binds = rect;
        v598_seed_binds(&mut app);
        let region = egui::Rect::from_min_size(egui::pos2(rect[0], rect[1]), egui::vec2(rect[2], rect[3]));
        let t = v598_settle(&mut app, &ctx, sz);
        v598_report(&format!("binds-{label}-top"), region, &t);
        for _ in 0..30 {
            let ev = v598_wheel(region.center(), -60.0);
            v598_texts(&mut app, &ctx, sz, ev);
        }
        let t = v598_settle(&mut app, &ctx, sz);
        v598_report(&format!("binds-{label}-bottom"), region, &t);
    }
}

/// MIDI MONITOR float: default / fold / min + narrow widths, top + bottom.
#[test]
fn v598_diag_monitor() {
    for (label, sz, rect) in [
        ("default", egui::vec2(1440.0, 853.0), [620.0, 490.0, 780.0, 350.0]),
        ("fold853", egui::vec2(853.0, 600.0), [40.0, 40.0, 520.0, 520.0]),
        ("min", egui::vec2(560.0, 380.0), [20.0, 30.0, 520.0, 330.0]),
        ("narrow300", egui::vec2(1440.0, 853.0), [620.0, 490.0, 300.0, 350.0]),
        ("narrow200", egui::vec2(1440.0, 853.0), [620.0, 490.0, 200.0, 350.0]),
    ] {
        let mut app = headless_app("v598mon");
        let ctx = egui::Context::default();
        app.show_midi = true;
        frame(&mut app, &ctx, vec![]);
        float_out(&mut app, 2);
        app.side_wins.monitor = rect;
        v598_seed_monitor(&mut app);
        let region = egui::Rect::from_min_size(egui::pos2(rect[0], rect[1]), egui::vec2(rect[2], rect[3]));
        let t = v598_settle(&mut app, &ctx, sz);
        v598_report(&format!("monitor-{label}-top"), region, &t);
        for _ in 0..30 {
            let ev = v598_wheel(region.center(), -60.0);
            v598_texts(&mut app, &ctx, sz, ev);
        }
        let t = v598_settle(&mut app, &ctx, sz);
        v598_report(&format!("monitor-{label}-bottom"), region, &t);
    }
}