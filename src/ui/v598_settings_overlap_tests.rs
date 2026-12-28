// v598 (card t_0fcaecd0, UI sweep settings-overlap): pairwise overlap sweep
// over the SETTINGS / MIDI BINDINGS / MIDI MONITOR surfaces at the three
// card sizes — default (1440x853), 853 fold, minimum (560x380) — scrolled to
// each extreme (top + bottom).
//
// RESULT (2026-12-15 sweep, evidence in the card comment): ZERO overlapping
// painted-glyph pairs on all three surfaces at all three sizes x both scroll
// extremes. The "none found" branch of the card's acceptance criteria: this
// pin IS the checked-pair coverage — it re-runs the sweep and asserts the
// disjointness contract so any future layout drift on these surfaces turns it
// red. Every CLIPPED finding the sweep prints is a scroll-fold artifact (row
// half-visible at the ScrollArea fold — normal) or above-viewport content at
// the bottom scroll position (egui emits the shape; the tessellator clips
// it); the BINDINGS list overflow at minimum size is the documented
// `body_clipped` backstop and belongs to the scroll-axis sibling card
// (t_940aba7f), not this axis. v1028 UPDATE (SHIPPED): the binds body now
// rides the shared kit::floating_scroll — that overflow finding is FIXED and
// this pin's floors/pairs re-verify against the new layout.
//
// Measurement law (learned the hard way in this sweep): the overlap test
// compares PAINTED GLYPH MESHES (galley.mesh_bounds translated to absolute
// coords), NOT galley.rect. A Label inside a wrapping horizontal layout is
// allocated from the ROW's left edge with a `leading_space` indentation
// (egui 0.36 label.rs:201 `first_row_indentation = available_width -
// available_size_before_wrap().x`) so its wrapped continuation rows start at
// the left edge; galley.rect then spans the empty indentation and "overlaps"
// earlier widgets in the row while NOTHING painted overlaps (the settings
// theme row is exactly this — its response rect excludes the leading space).
//
// Surface ownership: a galley belongs to the surface iff its clip_rect lies
// INSIDE the surface's outer rect. Background main-GUI galleys (top bar,
// transport, meters) paint UNDER a floating window (correct z-order) but
// their clip is the central panel, never inside the window rect.
// Cross-window show-through is a separate, already-shipped family
// (t_04f29349) — the sweep isolates each surface (siblings closed).

/// One painted frame -> (trimmed text, absolute painted-glyph mesh, clip).
fn v598_meshes(
    app: &mut App,
    ctx: &egui::Context,
    screen: egui::Vec2,
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Rect, egui::Rect)> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let v: Vec<(String, egui::Rect, egui::Rect)> = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                let mb = t.galley.mesh_bounds;
                if mb.is_negative() || (mb.max.x - mb.min.x) < 0.5 {
                    return None; // invisible text (empty hint etc.)
                }
                let r = egui::Rect::from_min_max(
                    t.pos + mb.min.to_vec2(),
                    t.pos + mb.max.to_vec2(),
                );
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

fn v598_settle(
    app: &mut App,
    ctx: &egui::Context,
    sz: egui::Vec2,
) -> Vec<(String, egui::Rect, egui::Rect)> {
    let mut t = v598_meshes(app, ctx, sz, vec![]);
    for _ in 0..3 {
        t = v598_meshes(app, ctx, sz, vec![]);
    }
    t
}

fn v598_wheel(p: egui::Pos2, dy: f32) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(p),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, dy),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

/// Report every intersecting painted-glyph pair + every glyph clipped outside
/// its own clip. `owned` is already surface-filtered. Returns
/// (owned, overlap-pairs, clipped) and prints the evidence lines.
fn v598_report(tag: &str, owned: Vec<&(String, egui::Rect, egui::Rect)>) -> (usize, usize, usize) {
    let mut pairs = 0;
    for i in 0..owned.len() {
        for j in (i + 1)..owned.len() {
            let (sa, ra, _) = owned[i];
            let (sb, rb, _) = owned[j];
            if ra.shrink(0.5).intersects(rb.shrink(0.5)) {
                pairs += 1;
                eprintln!("v598 OVERLAP {tag}: {sa:?} {ra:?}  <>  {sb:?} {rb:?}");
            }
        }
    }
    let mut clipped: Vec<(String, egui::Rect, egui::Rect)> = Vec::new();
    for (s, r, clip) in &owned {
        if !clip.contains_rect(*r) {
            clipped.push((s.clone(), *r, *clip));
        }
    }
    for (s, r, c) in &clipped {
        eprintln!(
            "v598 CLIPPED {tag}: {s:?} glyph {r:?} outside clip {c:?} (dx {:.1} dy {:.1})",
            r.max.x - c.max.x,
            r.max.y - c.max.y
        );
    }
    eprintln!(
        "v598 {tag}: {} owned galleys, {pairs} overlap pairs, {} clipped",
        owned.len(),
        clipped.len()
    );
    (owned.len(), pairs, clipped.len())
}

/// SETTINGS ownership: every content galley shares the ScrollArea clip, which
/// equals the "SETTINGS" title's clip. Panel width is content/remembering
/// dependent (~515 px, NOT the 410 default_size), so key off the title clip.
/// The clip is captured ONCE (top scroll) and reused for the bottom report —
/// after scrolling, the title galley itself leaves the shape list.
fn v598_settings_title_clip(t: &[(String, egui::Rect, egui::Rect)]) -> egui::Rect {
    t.iter()
        .find(|(s, _, _)| s == "SETTINGS")
        .map(|(_, _, c)| *c)
        .expect("SETTINGS title galley")
}

fn v598_owned_clip(
    t: &[(String, egui::Rect, egui::Rect)],
    clip: egui::Rect,
) -> Vec<&(String, egui::Rect, egui::Rect)> {
    t.iter().filter(|(_, _, c)| *c == clip).collect()
}

/// Float ownership: galleys whose clip lies inside the float's outer rect.
fn v598_owned_in(
    t: &[(String, egui::Rect, egui::Rect)],
    outer: egui::Rect,
) -> Vec<&(String, egui::Rect, egui::Rect)> {
    t.iter()
        .filter(|(_, _, clip)| outer.contains_rect(*clip))
        .collect()
}

fn v598_seed_binds(app: &mut App) {
    // Isolate the surface: sibling windows default open and would paint under
    // the float (cross-window show-through is a separate, shipped family).
    app.show_rack = false;
    app.show_midi = false;
    app.show_mixer = false;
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
    app.show_rack = false;
    app.show_binds = false;
    app.show_mixer = false;
    app.last_midi = Some(MidiLine {
        ts: "12:34:56".into(),
        type_name: "Note On",
        describe: "C4 vel 100 ch 0".into(),
        raw_hex: "90 3C 64".into(),
    });
    app.midi_sources = vec!["Launchpad Pro MK3".into(), "nanoKONTROL2".into()];
    for i in 0..14 {
        app.midi_log.push_front(MidiLine {
            ts: format!("12:3{:02}", i % 60),
            type_name: if i % 3 == 0 {
                "Control Change"
            } else {
                "Note On"
            },
            describe: if i % 3 == 0 {
                format!("CC {} val {} ch {}", i, 100 - i, i % 16)
            } else {
                format!("C{} vel {} ch {}", 2 + i % 5, 64 + i % 60, i % 16)
            },
            raw_hex: format!("90 {:02X} {:02X}", 60 + i, 64 + i),
        });
    }
}

/// v598 ACCEPTANCE PIN (card t_0fcaecd0, "none found" branch): the pairwise
/// overlap sweep over SETTINGS / MIDI BINDINGS / MIDI MONITOR at the three
/// card sizes (default 1440x853, 853 fold, minimum 560x380), scrolled to each
/// extreme. It asserts that ownership is alive (a floor of owned galleys per
/// config — a silently empty filter can never pass vacuously) and that ZERO
/// painted-glyph pairs overlap (the disjoint-rect contract for every checked
/// pair — there were none to fix at the card's sizes).
/// Fold-clipped galleys are evidence-only (printed): a row half-visible at a
/// ScrollArea fold is normal scroll behavior, not an overlap defect.
#[test]
fn v598_overlap_sweep_clean() {
    // (label, screen size, min owned-galley floor)
    const SIZES: [(&str, egui::Vec2, usize); 3] = [
        ("default", egui::vec2(1440.0, 853.0), 20),
        ("fold853", egui::vec2(853.0, 600.0), 20),
        ("min", egui::vec2(560.0, 380.0), 20),
    ];

    // ---- SETTINGS (docked left panel; content shares the ScrollArea clip)
    for (label, sz, floor) in SIZES {
        let mut app = headless_app("v598set");
        let ctx = egui::Context::default();
        app.show_settings = true;
        app.show_rack = false;
        app.show_binds = false;
        app.show_midi = false;
        app.show_mixer = false;
        let t = v598_settle(&mut app, &ctx, sz);
        let title_clip = v598_settings_title_clip(&t);
        let (n, pairs, _) =
            v598_report(&format!("settings-{label}-top"), v598_owned_clip(&t, title_clip));
        assert!(n >= floor, "settings-{label}: ownership floor {floor}, got {n}");
        assert_eq!(pairs, 0, "settings-{label}-top: overlapping painted glyphs");
        let mid = egui::pos2(200.0, sz.y * 0.5);
        for _ in 0..40 {
            let ev = v598_wheel(mid, -60.0);
            v598_meshes(&mut app, &ctx, sz, ev);
        }
        let t = v598_settle(&mut app, &ctx, sz);
        let (n, pairs, _) =
            v598_report(&format!("settings-{label}-bottom"), v598_owned_clip(&t, title_clip));
        assert!(n >= floor, "settings-{label}-bottom: floor {floor}, got {n}");
        assert_eq!(pairs, 0, "settings-{label}-bottom: overlapping painted glyphs");
    }

    // ---- MIDI BINDINGS float: (label, screen, float rect [x,y,w,h], floor)
    for (label, sz, rect, floor) in [
        ("default", egui::vec2(1440.0, 853.0), [620.0, 60.0, 780.0, 460.0], 15),
        ("fold853", egui::vec2(853.0, 600.0), [40.0, 40.0, 520.0, 520.0], 15),
        ("min", egui::vec2(560.0, 380.0), [20.0, 30.0, 520.0, 330.0], 15),
    ] {
        let mut app = headless_app("v598bnd");
        let ctx = egui::Context::default();
        app.show_binds = true;
        frame(&mut app, &ctx, vec![]);
        float_out(&mut app, 1);
        app.side_wins.binds = rect;
        v598_seed_binds(&mut app);
        let outer =
            egui::Rect::from_min_size(egui::pos2(rect[0], rect[1]), egui::vec2(rect[2], rect[3]));
        let t = v598_settle(&mut app, &ctx, sz);
        let (n, pairs, _) = v598_report(&format!("binds-{label}-top"), v598_owned_in(&t, outer));
        assert!(n >= floor, "binds-{label}: ownership floor {floor}, got {n}");
        assert_eq!(pairs, 0, "binds-{label}-top: overlapping painted glyphs");
        for _ in 0..30 {
            let ev = v598_wheel(outer.center(), -60.0);
            v598_meshes(&mut app, &ctx, sz, ev);
        }
        let t = v598_settle(&mut app, &ctx, sz);
        let (n, pairs, _) =
            v598_report(&format!("binds-{label}-bottom"), v598_owned_in(&t, outer));
        assert!(n >= floor, "binds-{label}-bottom: floor {floor}, got {n}");
        assert_eq!(pairs, 0, "binds-{label}-bottom: overlapping painted glyphs");
    }

    // ---- MIDI MONITOR float
    for (label, sz, rect, floor) in [
        ("default", egui::vec2(1440.0, 853.0), [620.0, 490.0, 780.0, 350.0], 25),
        ("fold853", egui::vec2(853.0, 600.0), [40.0, 40.0, 520.0, 520.0], 25),
        ("min", egui::vec2(560.0, 380.0), [20.0, 30.0, 520.0, 330.0], 25),
    ] {
        let mut app = headless_app("v598mon");
        let ctx = egui::Context::default();
        app.show_midi = true;
        frame(&mut app, &ctx, vec![]);
        float_out(&mut app, 2);
        app.side_wins.monitor = rect;
        v598_seed_monitor(&mut app);
        let outer =
            egui::Rect::from_min_size(egui::pos2(rect[0], rect[1]), egui::vec2(rect[2], rect[3]));
        let t = v598_settle(&mut app, &ctx, sz);
        let (n, pairs, _) =
            v598_report(&format!("monitor-{label}-top"), v598_owned_in(&t, outer));
        assert!(n >= floor, "monitor-{label}: ownership floor {floor}, got {n}");
        assert_eq!(pairs, 0, "monitor-{label}-top: overlapping painted glyphs");
        for _ in 0..30 {
            let ev = v598_wheel(outer.center(), -60.0);
            v598_meshes(&mut app, &ctx, sz, ev);
        }
        let t = v598_settle(&mut app, &ctx, sz);
        let (n, pairs, _) =
            v598_report(&format!("monitor-{label}-bottom"), v598_owned_in(&t, outer));
        assert!(n >= floor, "monitor-{label}-bottom: floor {floor}, got {n}");
        assert_eq!(pairs, 0, "monitor-{label}-bottom: overlapping painted glyphs");
    }
}