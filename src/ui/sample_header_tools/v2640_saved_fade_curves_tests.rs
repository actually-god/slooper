// v2640 (card t_dd2b9987): save a custom fade curve by name and use it on any
// sample. The pins drive the curve menu itself, in the clip row and in the
// sample editor.

use super::{dir, path};
use crate::sample_edit::{Curve, SampleEdit};
use crate::ui::tests::{click_pt, frame, moved, rmb, test_time, v1105_selected_sample, v377_combo};
use crate::ui::{App, Backend};
use egui::{Context, Event, Pos2, Rect, vec2};

/// The curvature the pins save, as an edit record holds it.
const BENT: Option<f32> = Some(-0.62);

/// Text on screen in one app frame, last painted last.
fn texts(app: &mut App, ctx: &Context) -> Vec<(String, Rect)> {
    let view = Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 853.0));
    let raw = egui::RawInput { screen_rect: Some(view), time: Some(test_time()), ..Default::default() };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    out.textures_delta.clear();
    out.shapes.iter().filter_map(|s| {
        let egui::Shape::Text(t) = &s.shape else { return None };
        let rect = t.galley.rect.translate(t.pos.to_vec2());
        s.clip_rect.expand(0.5).contains_rect(rect).then(|| (t.galley.text().to_owned(), rect))
    }).collect()
}

fn on_screen(app: &mut App, ctx: &Context, want: &str) -> Option<Pos2> {
    texts(app, ctx).into_iter().rev().find(|(t, _)| t == want).map(|(_, r)| r.center())
}

#[track_caller]
fn click(app: &mut App, ctx: &Context, want: &str) {
    let at = on_screen(app, ctx, want).unwrap_or_else(|| panic!("no {want:?} on screen; {}", app.status));
    click_pt(app, ctx, at);
    frame(app, ctx, vec![]);
}

/// Show the fades of asset `k` in the clip row or in the editor, not both.
pub(super) fn show(app: &mut App, ctx: &Context, k: usize, strip: bool) {
    let clips = &app.arr.tracks[0].lanes[0].clips;
    let clip = clips.iter().position(|c| c.asset as usize == k).expect("a clip of this asset");
    app.sel_clips.clear();
    app.sample_edit_win = None;
    if strip {
        app.select_one((0, 0, clip));
    } else {
        app.sample_edit_win = Some(app.assets[k].edit_key(k));
    }
    for _ in 0..4 {
        frame(app, ctx, vec![]);
    }
}

/// The curve picker of the fade called `label`: what it reads, and where.
#[track_caller]
pub(super) fn picker(app: &mut App, ctx: &Context, label: &str) -> (String, Pos2) {
    let all = texts(app, ctx);
    let cap = all.iter().rev().find(|(t, _)| t == label).expect("the fade's caption").1;
    all.iter().filter(|(_, r)| r.min.x > cap.max.x && (r.center().y - cap.center().y).abs() < 4.0)
        .find_map(|(t, r)| Some((t.strip_prefix("curve: ")?.to_owned(), r.center())))
        .expect("the fade's curve picker")
}

fn open(app: &mut App, ctx: &Context, label: &str) {
    let at = picker(app, ctx, label).1;
    click_pt(app, ctx, at);
    frame(app, ctx, vec![]);
}

/// Is the open menu still open? Its save row is always there.
fn is_open(app: &mut App, ctx: &Context) -> bool {
    on_screen(app, ctx, "save curve").is_some()
}

fn close(app: &mut App, ctx: &Context) {
    click_pt(app, ctx, egui::pos2(1430.0, 600.0));
    frame(app, ctx, vec![]);
    assert!(!is_open(app, ctx), "a click outside closes the menu");
}

/// Type `name` into the open menu and press its button.
fn save_as(app: &mut App, ctx: &Context, name: &str) {
    click(app, ctx, "new curve name");
    frame(app, ctx, vec![Event::Text(name.to_owned())]);
    assert!(is_open(app, ctx), "typing leaves the menu open");
    app.status.clear();
    click(app, ctx, "save curve");
}

pub(super) fn edit(app: &App, k: usize) -> SampleEdit {
    app.sample_edits.get(&app.assets[k].edit_key(k)).cloned().unwrap_or_default()
}

/// Two samples with fades, each with a clip. The first one's fade in is bent.
pub(super) fn rig(tag: &str) -> (App, Context, [usize; 2]) {
    let (mut app, ctx, first, key) = v1105_selected_sample(tag);
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let _ = std::fs::remove_dir_all(dir());
    let first = first as usize;
    let file = std::path::PathBuf::from(&key).with_file_name("snare.wav");
    crate::audio_io::export(&file, 48_000, &vec![0.5; 48_000], crate::audio_io::ExportFormat::Wav).unwrap();
    let second = app.ensure_asset(&file).expect("the second sample loads");
    app.arr.insert(0, 0, crate::arrange::Clip::new(second as u32, 480_000));
    let fades = SampleEdit { fade_in_ms: 400.0, fade_out_ms: 300.0, ..Default::default() };
    for (k, bent) in [(first, BENT), (second, None)] {
        let key = app.assets[k].edit_key(k);
        app.se_commit(&key, SampleEdit { fade_in_curvature: bent, ..fades.clone() }, false);
    }
    app.hist.reset();
    (app, ctx, [first, second])
}

#[test]
fn v2640_a_saved_curve_is_in_every_curve_menu_after_a_restart_too() {
    let (mut app, ctx, [first, second]) = rig("v2640-reuse");
    show(&mut app, &ctx, first, true);
    open(&mut app, &ctx, "fade in");
    save_as(&mut app, &ctx, "slow swell");
    assert!(app.status.contains("\u{201c}slow swell\u{201d} saved"), "{}", app.status);
    assert!(on_screen(&mut app, &ctx, "slow swell").is_some(), "listed at once, in the menu that saved it");
    close(&mut app, &ctx);
    app.do_save_now("v2640");
    let project = crate::project::project_path(&app.projects_dir(), "v2640");
    drop(app);

    let mut app = App::new(Backend::start());
    let ctx = Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    app.sample_rate = 48_000;
    crate::ui::tests::clear_canvas(&mut app);
    app.test_load_all(&project);
    for k in [first, second] {
        for strip in [true, false] {
            for label in ["fade in", "fade out"] {
                let at = format!("asset {k}, strip={strip}, {label}");
                show(&mut app, &ctx, k, strip);
                let key = app.assets[k].edit_key(k);
                let built_in = SampleEdit { fade_in_curvature: None, fade_out_curvature: None, ..edit(&app, k) };
                app.se_commit(&key, built_in.clone(), false);
                app.hist.reset();
                assert_eq!(picker(&mut app, &ctx, label).0, "sine", "{at}");
                open(&mut app, &ctx, label);
                click(&mut app, &ctx, "slow swell");
                let want = if label == "fade in" {
                    SampleEdit { fade_in_curvature: BENT, ..built_in.clone() }
                } else {
                    SampleEdit { fade_out_curvature: BENT, ..built_in.clone() }
                };
                assert_eq!(edit(&app, k), want, "{at}: {}", app.status);
                assert_eq!(app.status, format!("{label}: curve \u{201c}slow swell\u{201d} applied \u{b7} custom -0.62"), "{at}");
                assert!(!is_open(&mut app, &ctx), "{at}: a pick closes the menu");
                assert_eq!(picker(&mut app, &ctx, label).0, "custom", "{at}");
                let source = app.se_source[&key].clone();
                assert_eq!(app.assets[k].data.as_ref(), crate::sample_edit::render(&source, 48_000, &want).as_slice(), "{at}");
                v377_combo(&mut app, &ctx, egui::Key::Z, false);
                assert_eq!(edit(&app, k), built_in, "{at}: one step to undo; {}", app.status);
            }
        }
    }
    assert!(!crate::automation::presets_dir().join("slow swell.json").exists(), "not an automation preset");
}

#[test]
fn v2640_a_missing_or_taken_name_saves_nothing_and_says_so() {
    let (mut app, ctx, [first, _]) = rig("v2640-names");
    std::fs::create_dir_all(dir()).unwrap();
    std::fs::write(path("Swell"), "{\"curvature\": 1.25}").unwrap();
    let key = app.assets[first].edit_key(first);
    let before = edit(&app, first);
    let files = || {
        let mut all: Vec<_> = std::fs::read_dir(dir()).unwrap().flatten()
            .map(|f| (f.file_name(), std::fs::read_to_string(f.path()).unwrap())).collect();
        all.sort();
        all
    };
    let one = files();
    for strip in [true, false] {
        show(&mut app, &ctx, first, strip);
        open(&mut app, &ctx, "fade in");
        for (typed, says) in [
            ("", "type a name first"),
            ("   ", "type a name first"),
            ("-.-", "type a name first"),
            ("Swell", "\u{201c}Swell\u{201d} already exists"),
            (" swell ", "\u{201c}swell\u{201d} already exists"),
            ("exp", "\u{201c}exp\u{201d} is a built-in curve"),
            ("Custom", "\u{201c}Custom\u{201d} is a built-in curve"),
        ] {
            save_as(&mut app, &ctx, typed);
            assert!(app.status.contains(says), "strip={strip}, {typed:?}: {:?}", app.status);
            assert_eq!(files(), one, "strip={strip}, {typed:?}");
            assert!(is_open(&mut app, &ctx), "the menu stays, to type another name");
            // The refused name is still in the box; clear it for the next one.
            let shown = if typed.is_empty() { "new curve name" } else { typed };
            let at = on_screen(&mut app, &ctx, shown).expect("the name box");
            click_pt(&mut app, &ctx, at);
            frame(&mut app, &ctx, vec![]);
            for _ in typed.chars() {
                for key in [egui::Key::End, egui::Key::Backspace] {
                    for pressed in [true, false] {
                        frame(&mut app, &ctx, vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() }]);
                    }
                }
            }
        }
        close(&mut app, &ctx);
    }
    assert_eq!(edit(&app, first), before);

    // A built-in curve is in the menu already, so there is nothing to save.
    app.se_commit(&key, SampleEdit { fade_in: Curve::Exp, fade_in_curvature: None, ..before }, false);
    show(&mut app, &ctx, first, true);
    open(&mut app, &ctx, "fade in");
    app.status.clear();
    let at = on_screen(&mut app, &ctx, "save curve").expect("the save row");
    frame(&mut app, &ctx, vec![moved(at)]);
    for _ in 0..90 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(texts(&mut app, &ctx).iter().any(|(t, _)| t.contains("drag the dot")), "the hover says how to get one");
    click_pt(&mut app, &ctx, at);
    frame(&mut app, &ctx, vec![]);
    assert_eq!((app.status.as_str(), files()), ("", one));
}

#[test]
fn v2640_deleting_a_curve_leaves_the_samples_that_use_it() {
    for strip in [true, false] {
        let (mut app, ctx, [first, second]) = rig(&format!("v2640-delete-{strip}"));
        std::fs::create_dir_all(dir()).unwrap();
        for (name, c) in [("arc", 0.4), ("bow", -1.1), ("swell", BENT.unwrap()), ("warp", 1.25)] {
            std::fs::write(path(name), format!("{{\"curvature\": {c}}}")).unwrap();
        }
        show(&mut app, &ctx, second, strip);
        open(&mut app, &ctx, "fade out");
        click(&mut app, &ctx, "swell");
        assert_eq!(edit(&app, second).fade_out_curvature, BENT, "{}", app.status);
        let sound = |app: &App| [first, second].map(|k| (edit(app, k), app.assets[k].data.clone()));
        let before = sound(&app);

        open(&mut app, &ctx, "fade out");
        // A right-click on another curve, below or above, moves the menu to it.
        for name in ["arc", "warp", "swell"] {
            let at = on_screen(&mut app, &ctx, name).expect("the saved curve");
            rmb(&mut app, &ctx, at);
            frame(&mut app, &ctx, vec![]);
            let menus = texts(&mut app, &ctx).iter().filter(|(t, _)| t == "delete curve").count();
            assert_eq!(menus, 1, "strip={strip}, {name}");
            assert!(path(name).exists(), "a right-click alone deletes nothing");
        }
        click(&mut app, &ctx, "delete curve");
        assert!(app.status.contains("\u{201c}swell\u{201d} deleted"), "strip={strip}: {}", app.status);
        assert!(!path("swell").exists() && path("warp").exists());
        assert_eq!(sound(&app), before, "strip={strip}");
        assert_eq!(picker(&mut app, &ctx, "fade out").0, "custom");
        if !is_open(&mut app, &ctx) {
            open(&mut app, &ctx, "fade out");
        }
        assert!(on_screen(&mut app, &ctx, "warp").is_some(), "strip={strip}");
        assert!(on_screen(&mut app, &ctx, "swell").is_none(), "strip={strip}");
        assert!(on_screen(&mut app, &ctx, "delete curve").is_none(), "the delete menu is gone");
        // Its shape is still there to be saved again.
        save_as(&mut app, &ctx, "swell");
        assert_eq!(super::load("swell"), BENT, "{}", app.status);
    }
}
