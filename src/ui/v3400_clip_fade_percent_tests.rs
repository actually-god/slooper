// v3400 (card t_14ed7807): a clip's own fades show and take a percentage of the
// sound in the clip, so they reach all of it at any length. Rigs: v2010 (rail
// and box), v2290 (render), v3050 (sample on disk).

/// Select the clip, show both of its own fade controls, and zoom so that the
/// whole clip is on screen.
fn v3400_select(app: &mut App, ctx: &egui::Context) {
    app.sample_header_tools.extend(["clip-fade-in", "clip-fade-out"].map(str::to_owned));
    let end = v3400_clip(app).end(v3400_source(app));
    app.px_per_sec = ((600.0 * 48_000.0 / end as f64) as f32).clamp(ZOOM_MIN, ZOOM_MAX);
    app.select_one((0, 0, 0));
    for _ in 0..3 {
        frame(app, ctx, vec![]);
    }
}

fn v3400_rig(tag: &str, midi: bool, samples: usize, clip: Clip) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    clear_canvas(&mut app);
    frame(&mut app, &ctx, vec![]);
    app.sample_rate = 48_000;
    app.backend.engine.set_sample_rate(48_000);
    let id = app.assets.len() as u32;
    let asset = if midi {
        let mut pat = crate::midipat::Pattern::new(120);
        pat.len_ticks = (samples as u64 * 2 * u64::from(crate::midipat::PPQ) / 48_000) as u32;
        crate::assets::Asset::midi(id, "riff".into(), std::path::PathBuf::new(), std::sync::Arc::new(pat), false)
    } else {
        crate::assets::Asset::audio(id, "take".into(), std::path::PathBuf::new(), vec![0.5; samples].into(), true)
    };
    app.assets.push(asset);
    assert_eq!(app.asset_len(id), samples as u64);
    app.arr.insert(0, 0, Clip { asset: id, ..clip });
    v3400_select(&mut app, &ctx);
    (app, ctx)
}

fn v3400_labels(midi: bool) -> [(bool, &'static str); 2] {
    if midi { [(true, "fade in"), (false, "fade out")] } else { [(true, "clip fade in"), (false, "clip fade out")] }
}

fn v3400_clip(app: &App) -> Clip {
    app.arr.tracks[0].lanes[0].clips[0]
}

fn v3400_source(app: &App) -> u64 {
    app.asset_len(v3400_clip(app).asset)
}

fn v3400_fade(app: &App, is_in: bool) -> u64 {
    let clip = v3400_clip(app);
    if is_in { clip.fade_in } else { clip.fade_out }
}

/// A clip's fade: rail, box, then its label on the right.
fn v3400_number(app: &mut App, ctx: &egui::Context, label: &str) -> V2010Number {
    let f = v2010_frame(app, ctx, V2010_SCREEN, vec![]);
    let (_, cap, clip) = f.texts.iter().find(|(s, _, _)| s == label).unwrap_or_else(|| panic!("no {label:?}"));
    let on_row = |r: &egui::Rect| r.max.x <= cap.min.x && (r.center().y - cap.center().y).abs() <= 4.0;
    // The box's number and unit are the two texts before the label.
    let mut before: Vec<_> = f.texts.iter().filter(|(_, r, _)| on_row(r)).collect();
    before.sort_by(|a, b| b.1.max.x.total_cmp(&a.1.max.x));
    assert_eq!(before[0].0, "%", "{label}: {before:?}");
    let (value, text, _) = before[1];
    let rail_h = ctx.style_of(ctx.theme()).spacing.slider_rail_height;
    // egui paints the full rail, its fill, then the knob.
    let (i, (rail, _)) = f.rects.iter().enumerate()
        .filter(|(_, (r, _))| on_row(r) && r.max.x < text.min.x && (r.height() - rail_h).abs() < 0.1)
        .max_by(|a, b| a.1.0.max.x.total_cmp(&b.1.0.max.x).then(b.0.cmp(&a.0)))
        .unwrap_or_else(|| panic!("{label:?} has no slider"));
    let (field, _) = f.rects.iter().filter(|(r, _)| r.contains_rect(*text) && r.max.x <= cap.min.x)
        .min_by(|a, b| a.0.area().total_cmp(&b.0.area())).expect("a box");
    V2010Number {
        rail: *rail,
        knob_x: f.rects[i + 2].0.center().x,
        value: value.parse().unwrap_or_else(|_| panic!("{label:?} box reads {value:?}")),
        text: *text,
        field: *field,
        clip: *clip,
    }
}

/// The painted triangles must be the gain the engine plays, drawn over the
/// samples it plays it on.
#[track_caller]
fn v3400_ramps_match(app: &mut App, ctx: &egui::Context) {
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, V2010_SCREEN)),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let lane = app.lane_rects.iter().find(|(id, _)| *id == (0, 0)).expect("lane painted").1;
    let wedges: Vec<Vec<egui::Pos2>> = out.shapes.iter().filter_map(|s| match &s.shape {
        egui::Shape::Path(p) if p.closed && p.fill == COL_FADE_WEDGE && p.points.iter().all(|q| lane.y_range().contains(q.y)) => {
            Some(p.points.clone())
        }
        _ => None,
    }).collect();
    drop(ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point));
    out.textures_delta.clear();

    let (clip, source) = (v3400_clip(app), v3400_source(app));
    assert_eq!(wedges.len(), usize::from(clip.fade_in > 0) + usize::from(clip.fade_out > 0), "{clip:?}");
    let len = clip.playable_len(source);
    let x = |s: u64| lane.min.x - app.hscroll + (s as f64 / 48_000.0 * f64::from(app.px_per_sec)) as f32;
    let (top, bottom) = (lane.min.y + 1.0, lane.max.y - 1.0);
    let (start, end) = (clip.data_start(), clip.data_start() + len);
    // (silent end, full-level end and its corner, this fade on its own)
    let mut want = Vec::new();
    if clip.fade_in > 0 {
        want.push((start, start + clip.fade_in.min(len), top, Clip { fade_out: 0, ..clip }));
    }
    if clip.fade_out > 0 {
        want.push((end, end - clip.fade_out.min(len), bottom, Clip { fade_in: 0, ..clip }));
    }
    for (pts, (silent, full, full_y, alone)) in wedges.iter().zip(want) {
        let has = |s: u64, y: f32| pts.iter().any(|p| (p.x - x(s)).abs() < 0.6 && (p.y - y).abs() < 0.6);
        assert!(pts.len() == 3 && has(silent, top) && has(silent, bottom) && has(full, full_y),
            "{pts:?}: want silence at {}, full level at {}, {clip:?}", x(silent), x(full));
        for part in [0.25, 0.5, 0.75] {
            let s = egui::lerp(silent as f64..=full as f64, part) as u64;
            assert!((alone.fade_at(s, source) - part as f32).abs() < 0.001, "gain at {s}, {clip:?}");
        }
    }
}

/// (MIDI, source samples, clip, samples that sound)
fn v3400_clips() -> Vec<(bool, usize, Clip, u64)> {
    let whole = Clip::new(0, 0);
    // Silence before the sound, and a cut start.
    let padded = Clip { pre_pad: 12_000, cut: 4_800, ..whole };
    vec![
        (true, 4_800, whole, 4_800),
        (true, 90 * 48_000, whole, 90 * 48_000),
        (false, 4_800, whole, 4_800),
        (false, 90 * 48_000, whole, 90 * 48_000),
        // Trimmed at the end, then longer than its source.
        (false, 48_000, Clip { play_len: Some(24_000), ..padded }, 24_000),
        (false, 48_000, Clip { play_len: Some(60_000), ..padded }, 43_200),
    ]
}

#[test]
fn v3400_clip_fades_cover_0_to_100_percent_of_any_clip() {
    for (midi, samples, clip, len) in v3400_clips() {
        let (mut app, ctx) = v3400_rig("v3400-range", midi, samples, clip);
        for (is_in, label) in v3400_labels(midi) {
            let what = format!("{label} of {len} samples");
            for (typed, kept) in [("100", 100.0f32), ("33.3", 33.3), ("250", 100.0), ("75", 75.0), ("-5", 0.0), ("50", 50.0)] {
                let n = v3400_number(&mut app, &ctx, label);
                v2010_type(&mut app, &ctx, &n, typed);
                assert_eq!(v3400_number(&mut app, &ctx, label).value, kept, "{what}: typing {typed}");
                let want = (len as f64 * f64::from(kept) / 100.0).round() as u64;
                assert_eq!(v3400_fade(&app, is_in), want, "{what}: {kept} %");
                let ms = (want as f64 / 4.8).round() / 10.0;
                assert!(app.status.ends_with(&format!("{label} {kept} % ({ms} ms)")), "{what}: {}", app.status);
                v3400_ramps_match(&mut app, &ctx);
            }
            let n = v3400_number(&mut app, &ctx, label);
            for (end, kept, want) in [(1.0, 100.0, len), (0.0, 0.0, 0), (1.0, 100.0, len)] {
                v2010_drag_rail(&mut app, &ctx, &n, end, egui::PointerButton::Primary);
                assert_eq!(v3400_fade(&app, is_in), want, "{what}: slider at {end}");
                let n = v3400_number(&mut app, &ctx, label);
                assert_eq!(n.value, kept, "{what}: slider at {end}");
                assert!((n.knob_x - egui::lerp(n.rail.x_range(), end)).abs() < 10.0, "{what}: knob {n:?}");
                assert!(app.status.contains(&format!("{label} {kept} % (")), "{what}: {}", app.status);
                v3400_ramps_match(&mut app, &ctx);
            }
        }
        assert!(app.sample_edits.is_empty(), "the sample's own fades stay as they were");
    }
}

#[test]
fn v3400_lengths_labels_and_ramps_survive_a_reload() {
    for midi in [false, true] {
        let (mut app, ctx) = if midi {
            v3400_rig("v3400-reload-midi", true, 20 * 48_000, Clip::new(0, 0))
        } else {
            let (mut app, ctx, _) = v3050_file("v3400-reload", 20);
            app.backend.engine.set_sample_rate(48_000);
            v3400_select(&mut app, &ctx);
            (app, ctx)
        };
        let labels = v3400_labels(midi);
        for ((_, label), typed) in labels.into_iter().zip(["75", "12.5"]) {
            let n = v3400_number(&mut app, &ctx, label);
            v2010_type(&mut app, &ctx, &n, typed);
        }
        for round in 0..3 {
            if round > 0 {
                let name = format!("v3400-{midi}-{round}");
                app.do_save_now(&name);
                let file = crate::project::project_path(&app.projects_dir(), &name);
                app.arr.tracks[0].lanes[0].clips.clear();
                app.test_load_all(&file);
                v3400_select(&mut app, &ctx);
            }
            let clip = v3400_clip(&app);
            assert_eq!((clip.fade_in, clip.fade_out), (720_000, 120_000), "midi={midi}, round {round}: {}", app.status);
            let shown = labels.map(|(_, label)| v3400_number(&mut app, &ctx, label).value);
            assert_eq!(shown, [75.0, 12.5], "midi={midi}, round {round}");
            v3400_ramps_match(&mut app, &ctx);
        }
        if !midi {
            let heard = v2290_heard(&mut app);
            let level = heard[16 * 48_000];
            for (secs, gain) in [(3usize, 0.2), (6, 0.4), (12, 0.8), (19, 0.4)] {
                assert!((heard[secs * 48_000] / level - gain).abs() < 0.01, "{secs} s: {}", heard[secs * 48_000] / level);
            }
        }
    }
}

/// Lengths an older project saved: between two readouts, and longer than the
/// clip.
#[test]
fn v3400_saved_clip_fades_stay_exact_until_edited() {
    for midi in [false, true] {
        let saved = Clip { fade_in: 1_001, fade_out: 480_000, ..Clip::new(0, 0) };
        let (mut app, ctx) = v3400_rig("v3400-saved", midi, 48_000, saved);
        let fades = |app: &App| {
            let clip = v3400_clip(app);
            (clip.fade_in, clip.fade_out)
        };
        let none = egui::Modifiers::NONE;
        for ((_, label), shown) in v3400_labels(midi).into_iter().zip([2.1, 100.0]) {
            let n = v3400_number(&mut app, &ctx, label);
            assert_eq!(n.value, shown, "{label}");
            // Into the box and out again without typing.
            click_pt(&mut app, &ctx, n.text.center());
            frame(&mut app, &ctx, vec![]);
            assert!(ctx.memory(|m| m.focused()).is_some(), "{label}: the box takes the keyboard");
            frame(&mut app, &ctx, vec![key_ev(egui::Key::Enter, none), key_up(egui::Key::Enter, none)]);
            for _ in 0..3 {
                frame(&mut app, &ctx, vec![]);
            }
            assert_eq!(fades(&app), (1_001, 480_000), "{label}: looking is not an edit");
        }
        v3400_ramps_match(&mut app, &ctx);
        let file = serde_json::to_string(&app.build_project("old".into())).unwrap();
        let file: crate::project::Project = serde_json::from_str(&file).unwrap();
        let kept = &file.tracks[0].lanes[0][0];
        assert_eq!((kept.fade_in, kept.fade_out), (1_001, 480_000), "saving converts nothing");

        // Editing one leaves the other exact.
        let n = v3400_number(&mut app, &ctx, v3400_labels(midi)[0].1);
        v2010_type(&mut app, &ctx, &n, "40");
        assert_eq!(fades(&app), (19_200, 480_000));
    }
}
