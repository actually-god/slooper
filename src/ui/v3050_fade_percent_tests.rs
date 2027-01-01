// v3050 (card t_8cf95895): the clip row and the sample editor show and take a
// sample fade as a percentage of the whole sample. Rigs: v2010 (rail and box),
// v2290 (rows, curve menus), v1105 (selected clip).

const V3050_BOTH: [(bool, &str); 2] = [(true, "fade in"), (false, "fade out")];

fn v3050_ms(app: &App, key: &str, is_in: bool) -> f32 {
    let ed = app.sample_edits.get(key).cloned().unwrap_or_default();
    if is_in { ed.fade_in_ms } else { ed.fade_out_ms }
}

/// A selected clip of a `secs` long recording on disk, all at one level.
fn v3050_file(tag: &str, secs: usize) -> (App, egui::Context, String) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    clear_canvas(&mut app);
    frame(&mut app, &ctx, vec![]);
    app.sample_rate = 48_000;
    let dir = std::env::temp_dir().join(format!("sp-uity-{tag}")).join("samples");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("long.wav");
    crate::audio_io::export(&path, 48_000, &vec![0.5; secs * 48_000], crate::audio_io::ExportFormat::Wav).unwrap();
    let a = app.ensure_asset(&path).unwrap();
    assert_eq!(app.assets[a].data.len(), secs * 48_000);
    app.arr.insert(0, 0, Clip::new(a as u32, 0));
    app.select_one((0, 0, 0));
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    (app, ctx, path.to_string_lossy().into_owned())
}

#[test]
fn v3050_a_75_percent_fade_lasts_75_of_100_seconds_after_reload() {
    let (mut app, ctx, key) = v3050_file("v3050-long", 100);
    for (is_in, label) in V3050_BOTH {
        app.se_commit(&key, SampleEdit::default(), false);
        v2290_pick(&mut app, &ctx, label, true, "linear");
        v2290_type(&mut app, &ctx, label, true, "75");
        assert_eq!(v3050_ms(&app, &key, is_in), 75_000.0, "{}", app.status);
        assert!(app.status.contains(&format!("{label} 75 % (75000 ms) \u{b7} linear")), "{}", app.status);

        let name = format!("v3050-{is_in}");
        app.do_save_now(&name);
        let file = crate::project::project_path(&app.projects_dir(), &name);
        app.test_load_all(&file);
        app.select_one((0, 0, 0));
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]);
        }
        assert_eq!(v2290_shown(&mut app, &ctx, label, true), (75.0, "linear".to_owned()), "{}", app.status);
        // Seconds from the silent end of the fade, and the gain there.
        let heard = &app.assets[app.se_asset(&key).expect("reloaded")].data;
        for (secs, gain) in [(15, 0.2), (37, 37.0 / 75.0), (60, 0.8), (70, 70.0 / 75.0), (76, 1.0), (99, 1.0)] {
            let at = if is_in { secs * 48_000 } else { heard.len() - 1 - secs * 48_000 };
            assert!((heard[at] / 0.5 - gain).abs() < 0.01, "{label}, {secs} s in: {} of {gain}", heard[at] / 0.5);
        }
    }
}

#[test]
fn v3050_every_control_covers_0_to_100_percent_on_short_and_long_samples() {
    for frames in [4_800usize, 48_000, 90 * 48_000] {
        let len_ms = frames as f32 / 48.0;
        let (mut app, ctx, key) = v2010_rig("v3050-range", frames);
        for editor in [false, true] {
            if editor {
                app.sample_edits.clear();
                v2010_open(&mut app, &ctx, &key, V2010_SCREEN);
            }
            for (is_in, label) in V3050_BOTH {
                // The box: any percentage, and nothing outside 0 to 100.
                for (typed, kept) in [("100", 100.0), ("33.3", 33.3), ("250", 100.0), ("75", 75.0), ("-5", 0.0), ("50", 50.0)] {
                    let n = v2010_number(&mut app, &ctx, V2010_SCREEN, label);
                    v2010_type(&mut app, &ctx, &n, typed);
                    let n = v2010_number(&mut app, &ctx, V2010_SCREEN, label);
                    assert_eq!(n.value, kept, "{label}, {len_ms} ms, editor={editor}: typing {typed}");
                    let ms = v3050_ms(&app, &key, is_in);
                    assert!((ms - len_ms * kept / 100.0).abs() <= len_ms * 1e-6, "{label}: {kept} % of {len_ms} ms is {ms}");
                }
                // The slider: nothing at one end, the whole sample at the other.
                let n = v2010_number(&mut app, &ctx, V2010_SCREEN, label);
                for (end, kept) in [(1.0, 100.0), (0.0, 0.0)] {
                    v2010_drag_rail(&mut app, &ctx, &n, end, egui::PointerButton::Primary);
                    assert_eq!(v2010_number(&mut app, &ctx, V2010_SCREEN, label).value, kept, "{label}, editor={editor}");
                    assert_eq!(v3050_ms(&app, &key, is_in), len_ms * kept / 100.0, "{label}, editor={editor}");
                }
            }
        }
    }
}

#[test]
fn v3050_a_new_length_keeps_the_curve() {
    let (mut app, ctx, key) = v2010_rig("v3050-curve", 48_000);
    let bent = SampleEdit {
        fade_in_ms: 100.0, fade_in_curvature: Some(0.7), fade_out_ms: 100.0, fade_out: SeCurve::Log,
        ..Default::default()
    };
    app.se_commit(&key, bent.clone(), false);
    v2290_type(&mut app, &ctx, "fade in", true, "75");
    v2290_type(&mut app, &ctx, "fade out", true, "40");
    assert_eq!(app.sample_edits[&key], SampleEdit { fade_in_ms: 750.0, fade_out_ms: 400.0, ..bent });
    assert_eq!(v2290_shown(&mut app, &ctx, "fade in", true), (75.0, "custom".to_owned()));
    v2290_pick(&mut app, &ctx, "fade in", true, "exp");
    assert_eq!(v2290_shown(&mut app, &ctx, "fade in", true), (75.0, "exp".to_owned()), "and a curve keeps the length");
    assert_eq!(v3050_ms(&app, &key, true), 750.0);
}

/// Lengths an older project saved: off the readout's grid, or longer than the
/// sample.
#[test]
fn v3050_saved_fades_stay_exact_until_edited() {
    let (mut app, ctx, key) = v2010_rig("v3050-saved", 48_000);
    let saved = SampleEdit { fade_in_ms: 123.456, fade_out_ms: 60_000.0, ..Default::default() };
    app.sample_edits.insert(key.clone(), saved.clone());
    for (label, shown) in [("fade in", 12.3), ("fade out", 100.0)] {
        for editor in [false, true] {
            if editor {
                v2010_open(&mut app, &ctx, &key, V2010_SCREEN);
            }
            let n = v2010_number(&mut app, &ctx, V2010_SCREEN, label);
            assert_eq!(n.value, shown, "{label}, editor={editor}");
            // Into the box and out again without typing.
            click_pt(&mut app, &ctx, n.text.center());
            frame(&mut app, &ctx, vec![]);
            assert!(ctx.memory(|m| m.focused()).is_some(), "{label}: the box takes the keyboard");
            let none = egui::Modifiers::NONE;
            frame(&mut app, &ctx, vec![key_ev(egui::Key::Enter, none), key_up(egui::Key::Enter, none)]);
            for _ in 0..3 {
                frame(&mut app, &ctx, vec![]);
            }
            assert_eq!(app.sample_edits[&key], saved, "{label}, editor={editor}: looking is not an edit");
        }
        app.sample_edit_win = None;
        frame(&mut app, &ctx, vec![]);
    }
}

/// The handle on the waveform is the same fade, so it has the same range.
#[test]
fn v3050_the_waveform_handle_reaches_the_whole_sample() {
    let (mut app, ctx, key) = v2010_rig("v3050-handle", 90 * 48_000);
    v2010_open(&mut app, &ctx, &key, V2010_SCREEN);
    for (is_in, label) in V3050_BOTH {
        let g = app.se_geom.expect("canvas");
        let y = g.rect.min.y + 6.5;
        let (from, far) = if is_in { (g.fi_x, g.rect.max.x + 40.0) } else { (g.fo_x, g.rect.min.x - 40.0) };
        v63_drag(&mut app, &ctx, egui::pos2(from, y), egui::pos2(far, y));
        assert!((v3050_ms(&app, &key, is_in) - 90_000.0).abs() < 1.0, "{label}: {}", app.status);
        assert_eq!(v2010_number(&mut app, &ctx, V2010_SCREEN, label).value, 100.0, "{label}");
        app.se_commit(&key, SampleEdit::default(), false);
        frame(&mut app, &ctx, vec![]);
    }
}
