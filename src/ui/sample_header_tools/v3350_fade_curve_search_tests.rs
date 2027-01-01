//! v3350 (card t_74a1c663): a sample fade's curve dropdown has the shared search
//! box. Pins drive both fades in the clip row and in the sample editor, with the
//! app's own key handling.

use super::tests::{edit, picker, rig, show};
use super::{dir, path};
use crate::sample_edit::{Curve, SampleEdit};
use crate::ui::App;
use crate::ui::tests::{click_pt, frame_keys, test_time};
use egui::{Context, Event, Key, Rect, Shape, vec2};

type Texts = Vec<(String, Rect)>;

/// One app frame: the texts of the open curve list from top to bottom, and the
/// painted rectangles.
fn look(app: &mut App, ctx: &Context) -> (Texts, Vec<Rect>) {
    let view = Rect::from_min_size(egui::Pos2::ZERO, vec2(1440.0, 853.0));
    let raw = egui::RawInput { screen_rect: Some(view), time: Some(test_time()), ..Default::default() };
    let mut list = vec![];
    let mut out = ctx.run_ui(raw, |ui| {
        app.ui_root(ui);
        let layers: Vec<_> = ui.memory(|m| m.layer_ids().filter(|l| l.order == egui::Order::Foreground).collect());
        list = ui.ctx().graphics(|g| layers.iter().filter_map(|l| g.get(*l)).flat_map(|p| p.all_entries()).filter_map(|s| {
            let Shape::Text(t) = &s.shape else { return None };
            let rect = t.galley.rect.translate(t.pos.to_vec2());
            // An empty text box paints an empty text beside its hint.
            let shown = !t.galley.text().is_empty() && s.clip_rect.contains(rect.center());
            shown.then(|| (t.galley.text().to_owned(), rect))
        }).collect());
    });
    out.textures_delta.clear();
    let rects = out.shapes.iter().filter_map(|s| match &s.shape {
        Shape::Rect(r) => Some(r.rect),
        _ => None,
    });
    (list, rects.collect())
}

fn listed(app: &mut App, ctx: &Context) -> Vec<String> {
    look(app, ctx).0.into_iter().map(|(t, _)| t).collect()
}

/// Click the text `want` in the open list.
#[track_caller]
fn click(app: &mut App, ctx: &Context, want: &str) {
    let list = look(app, ctx).0;
    let at = list.iter().rfind(|(t, _)| t == want).unwrap_or_else(|| panic!("no {want:?} in {list:?}")).1;
    click_pt(app, ctx, at.center());
    frame_keys(app, ctx, vec![]);
}

fn press(app: &mut App, ctx: &Context, key: Key, text: Option<String>) {
    for pressed in [true, false] {
        let mut events = vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() }];
        events.extend(text.clone().filter(|_| pressed).map(Event::Text));
        frame_keys(app, ctx, events);
    }
    frame_keys(app, ctx, vec![]);
}

fn type_text(app: &mut App, ctx: &Context, text: &str) {
    for c in text.chars().map(String::from) {
        press(app, ctx, Key::from_name(&c).expect("a letter key"), Some(c));
    }
}

/// The closed dropdown of the fade called `label`: what it reads, and its frame.
fn closed(app: &mut App, ctx: &Context, label: &str) -> (String, Rect) {
    let (shown, at) = picker(app, ctx, label);
    let frames = look(app, ctx).1.into_iter().filter(|r| r.contains(at) && r.height() > 12.0);
    (shown, frames.min_by(|a, b| a.area().total_cmp(&b.area())).expect("the dropdown's frame"))
}

/// The size of the same dropdown drawn by plain egui.
fn plain_size(ctx: &Context, shown: &str) -> egui::Vec2 {
    let plain = Context::default();
    plain.set_global_style(ctx.global_style());
    let mut size = egui::Vec2::ZERO;
    let mut out = plain.run_ui(Default::default(), |ui| {
        let combo = egui::ComboBox::from_id_salt("plain").wrap_mode(egui::TextWrapMode::Extend);
        let text = egui::RichText::new(format!("curve: {shown}")).small();
        size = combo.selected_text(text).show_ui(ui, |_| {}).response.rect.size();
    });
    out.textures_delta.clear();
    size
}

const SAVE_ROW: [&str; 2] = ["new curve name", "save curve"];

/// The whole list: the search, the built-in curves, the saved ones, the save row.
fn full(saved: &[&'static str]) -> Vec<&'static str> {
    let built_in = Curve::ALL.map(Curve::name);
    [&["search"], &built_in[..], saved, &SAVE_ROW].concat()
}

fn each_place(tag: &str, check: impl Fn(&mut App, &Context, usize, &str, &str)) {
    for strip in [true, false] {
        for label in ["fade in", "fade out"] {
            let at = format!("strip={strip}, {label}");
            let (mut app, ctx, [k, _]) = rig(&format!("{tag}-{strip}-{}", &label[5..]));
            std::fs::create_dir_all(dir()).unwrap();
            for (name, c) in [("expand", 0.4), ("swell", 1.25)] {
                std::fs::write(path(name), format!("{{\"curvature\": {c}}}")).unwrap();
            }
            // Both fades have a custom curve, so both can save one.
            let bent = edit(&app, k);
            let key = app.assets[k].edit_key(k);
            app.se_commit(&key, SampleEdit { fade_out_curvature: bent.fade_in_curvature, ..bent }, false);
            show(&mut app, &ctx, k, strip);
            app.status.clear();
            check(&mut app, &ctx, k, label, &at);
        }
    }
}

#[test]
fn v3350_fade_curve_search_narrows_cancels_and_picks_the_original_curve() {
    each_place("v3350-search", |app, ctx, k, label, at| {
        let all = full(&["expand", "swell"]);
        let (before, selected) = (edit(app, k), app.sel_clips.clone());
        let (shown, frame) = closed(app, ctx, label);
        assert_eq!(shown, "custom", "{at}");
        let plain = plain_size(ctx, &shown);
        assert!((frame.size() - plain).length() < 2.5, "{at}: closed size {} vs {plain}", frame.size());

        click_pt(app, ctx, frame.center());
        frame_keys(app, ctx, vec![]);
        assert_eq!(listed(app, ctx), all, "{at}: a click opens the search box above every curve");
        assert!(ctx.text_edit_focused(), "{at}: the search box has the keyboard");

        // Typing narrows both kinds of curve and picks nothing. Nor does Enter.
        type_text(app, ctx, "EXP");
        press(app, ctx, Key::Enter, None);
        assert_eq!(listed(app, ctx), ["EXP", "exp", "expand", "new curve name", "save curve"], "{at}");
        type_text(app, ctx, "Z");
        assert_eq!(listed(app, ctx), ["EXPZ", "no matches", "new curve name", "save curve"], "{at}");
        assert_eq!((edit(app, k), app.status.as_str()), (before.clone(), ""), "{at}");

        // Escape cancels.
        press(app, ctx, Key::Escape, None);
        assert!(listed(app, ctx).is_empty(), "{at}: Escape closes the list");
        assert!(!ctx.text_edit_focused(), "{at}: and gives the keyboard back");
        assert_eq!((edit(app, k), app.status.as_str()), (before.clone(), ""), "{at}: nothing was picked");
        assert_eq!(app.sel_clips, selected, "{at}: the clips stay selected");
        assert_eq!(closed(app, ctx, label), (shown, frame), "{at}: the closed dropdown keeps its size");

        // Every opening starts clean. A pick is the original curve, saved or built-in.
        for (typed, name, curve, curvature) in
            [("SWE", "swell", None, Some(1.25)), ("SQ", "sqrt", Some(Curve::Sqrt), None), ("AND", "expand", None, Some(0.4))]
        {
            click_pt(app, ctx, frame.center());
            frame_keys(app, ctx, vec![]);
            assert_eq!(listed(app, ctx), all, "{at}: no search left from the last time");
            type_text(app, ctx, typed);
            let mut want = edit(app, k);
            let (preset, bend) = if label == "fade in" {
                (&mut want.fade_in, &mut want.fade_in_curvature)
            } else {
                (&mut want.fade_out, &mut want.fade_out_curvature)
            };
            (*preset, *bend) = (curve.unwrap_or(*preset), curvature);
            click(app, ctx, name);
            assert!(listed(app, ctx).is_empty(), "{at}: a pick closes the list");
            assert_eq!(edit(app, k), want, "{at}: {name}; {}", app.status);
            let reads = curve.map_or("custom", Curve::name);
            assert_eq!(closed(app, ctx, label), (reads.to_owned(), frame), "{at}: the size is kept");
        }
    });
}

#[test]
fn v3350_saving_a_curve_is_separate_from_the_search() {
    each_place("v3350-save", |app, ctx, k, label, at| {
        let before = edit(app, k);
        let button = closed(app, ctx, label).1.center();
        click_pt(app, ctx, button);
        frame_keys(app, ctx, vec![]);
        // What is typed in the search is not a name to save under.
        type_text(app, ctx, "EXP");
        click(app, ctx, "save curve");
        assert!(app.status.contains("type a name first"), "{at}: {}", app.status);
        // And the name does not search: the list stays as the search left it.
        click(app, ctx, "new curve name");
        type_text(app, ctx, "EXPO");
        assert_eq!(listed(app, ctx), ["EXP", "exp", "expand", "EXPO", "save curve"], "{at}");
        click(app, ctx, "save curve");
        assert!(path("EXPO").exists() && app.status.contains("\u{201c}EXPO\u{201d} saved"), "{at}: {}", app.status);
        let found = ["EXP", "exp", "expand", "EXPO", "new curve name", "save curve"];
        let mut now = listed(app, ctx);
        assert_eq!(now.len(), found.len(), "{at}: {now:?}");
        now.sort();
        let mut want = found.map(String::from);
        want.sort();
        assert_eq!(now, want, "{at}: the new curve is listed, and the search is kept");
        assert_eq!(edit(app, k), before, "{at}: saving changes no sample");
    });
}
