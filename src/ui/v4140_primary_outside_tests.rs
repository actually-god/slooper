//! v4140: the bindings, the MIDI monitor and the mixer leave the main window
//! by the same title drag as the asset rack, and work there.
use super::tests::moved;
use super::v3920_dynamic_host_pins::{Rig, button};
use super::*;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, ViewportId, vec2};

const MAIN: ViewportId = ViewportId::ROOT;

fn rig(tag: &str, idx: usize, docked: bool) -> Rig {
    let mut r = Rig::new(tag);
    set_visible(&mut r.app, idx, true);
    r.app.side_wins.dock[idx][0] = i16::from(docked);
    *win_rect_mut(&mut r.app, idx) = [200.0, 120.0, 520.0, 500.0];
    r
}

fn has(text: &[(String, Pos2)], label: &str) -> bool {
    text.iter().any(|(t, _)| t.contains(label))
}

fn outside(r: &Rig, id: ViewportId, label: &str) -> bool {
    has(&r.desktop.borrow().windows[&id], label)
}

fn starts(r: &Rig, id: ViewportId, label: &str) -> Pos2 {
    let d = r.desktop.borrow();
    d.windows[&id].iter().find(|(t, _)| t.starts_with(label)).unwrap_or_else(|| panic!("no {label}")).1
}

fn right_click(r: &mut Rig, id: ViewportId, pos: Pos2) {
    let right = |pressed| Event::PointerButton {
        pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE,
    };
    r.frame(id, vec![moved(pos), right(true)]);
    r.frame(id, vec![right(false)]);
    for _ in 0..3 { r.frame(id, vec![]); }
}

fn bindings(docked: bool) {
    let mut r = rig(if docked { "v4140bd" } else { "v4140bf" }, 1, docked);
    for (k, kind) in [(20, 0), (21, 0), (22, 1)] {
        r.app.value_binds.push(crate::config::ValueBind {
            target: crate::automation::TARGET_TRACK_VOL.into(), track: 0,
            bind: MidiBind { ty: 1, ch: 0, d1: k }, kind, lo: 0, hi: 127,
        });
    }
    let bound = |r: &Rig| r.app.value_binds.iter().map(|b| b.bind.d1).collect::<Vec<_>>();
    let id = r.carry_out("binds");
    assert!(outside(&r, id, "CC 20") && !has(&r.root, "CC 20"));
    // Delete takes the row under this window's pointer, and only from here.
    let row = starts(&r, id, "CC 20");
    r.frame(MAIN, vec![moved(row)]);
    r.key(MAIN, Key::Delete, Modifiers::NONE);
    assert_eq!(bound(&r), [20, 21, 22], "the main window has no row there");
    r.frame(id, vec![moved(row)]);
    r.key(id, Key::Delete, Modifiers::NONE);
    assert_eq!(bound(&r), [21, 22]);
    // Both learners end from the keyboard of the window that started them,
    // and that press does nothing else: the pointer is on a row.
    let relearn = |r: &Rig, last: bool| {
        let d = r.desktop.borrow();
        let hits: Vec<Pos2> = d.windows[&id].iter().filter(|(t, _)| t == "relearn").map(|h| h.1).collect();
        if last { *hits.last().unwrap() } else { hits[0] }
    };
    let p = relearn(&r, true);
    r.click(id, p);
    assert!(r.app.value_learning.is_some());
    r.key(id, Key::Escape, Modifiers::NONE);
    assert!(r.app.value_learning.is_none(), "{}", r.app.status);
    let (p, before) = (relearn(&r, false), r.focused);
    r.click(id, p);
    assert!(r.app.knob_learn.is_some());
    assert_eq!(r.focused, before + 1, "the wizard is in the main window");
    r.key(id, Key::Delete, Modifiers::NONE);
    assert!(r.app.knob_learn.is_none());
    assert_eq!(bound(&r), [22], "one binding per press");
    r.click(id, r.at(id, "dock"));
    r.returned(id, "binds");
    assert!(has(&r.root, "CC 22"));
}

#[test]
fn v4140_bindings_from_the_dock() { bindings(true); }

#[test]
fn v4140_bindings_from_a_float() { bindings(false); }

fn monitor(docked: bool) {
    let mut r = rig(if docked { "v4140md" } else { "v4140mf" }, 2, docked);
    r.app.midi_sources = vec!["keys:out".into()];
    let line = |s: &str| MidiLine {
        ts: "12:34:56".into(), type_name: "Note On", describe: s.into(), raw_hex: "90 3C 64".into(),
    };
    r.app.midi_log.push_front(line("first"));
    let id = r.carry_out("monitor");
    assert!(outside(&r, id, "first") && !has(&r.root, "first"));
    r.click(id, r.at(id, "Clear"));
    assert!(r.app.midi_log.is_empty() && !outside(&r, id, "first"));
    r.app.midi_log.push_front(line("second"));
    r.settle();
    assert!(outside(&r, id, "second"));
    r.desktop.borrow_mut().close = Some(id);
    r.settle();
    r.returned(id, "monitor");
    assert!(has(&r.root, "second"));
}

#[test]
fn v4140_monitor_from_the_dock() { monitor(true); }

#[test]
fn v4140_monitor_from_a_float() { monitor(false); }

fn mixer(tag: &str, columns: bool, docked: bool) -> (Rig, ViewportId) {
    let mut r = rig(tag, 3, docked);
    r.app.n_tracks = 12;
    r.app.mixer_view.float = if columns { MixerView::Columns } else { MixerView::Strip };
    let id = r.carry_out("mixer");
    (r, id)
}

#[test]
fn v4140_mixer_works_outside_and_returns() {
    for docked in [true, false] {
        let (mut r, id) = mixer("v4140mix", false, docked);
        assert!(!r.root.iter().any(|(t, _)| t.trim() == "vol"));
        assert!(!r.app.mix_panel_rect.is_positive(), "the main window has no mixer to scroll");
        // One drag, one undo step.
        let fader = r.at(id, "vol") + vec2(60.0, 0.0);
        let (vol, steps) = (r.app.trk_vol[0], r.app.hist.undo_len());
        r.frame(id, vec![moved(fader), button(fader, true)]);
        for dx in [15.0, 30.0, 45.0] { r.frame(id, vec![moved(fader + vec2(dx, 0.0))]); }
        r.frame(id, vec![button(fader + vec2(45.0, 0.0), false)]);
        r.settle();
        let set = r.app.trk_vol[0];
        assert_ne!(set, vol);
        assert_eq!(r.app.hist.undo_len(), steps + 1, "one drag is one undo step");
        r.frame(id, vec![Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, -6.0),
            phase: egui::TouchPhase::Move, modifiers: Modifiers::NONE,
        }]);
        for _ in 0..30 { r.frame(id, vec![]); }
        assert!(r.app.mixer_scroll > 20.0, "{}", r.app.mixer_scroll);
        let linked = r.app.mixer_follow_tracks;
        r.click(id, r.at(id, "link: own layout"));
        assert_ne!(r.app.mixer_follow_tracks, linked);
        r.click(id, r.at(id, "dock"));
        r.returned(id, "mixer");
        assert_eq!(r.app.trk_vol[0], set);
        assert!(r.root.iter().any(|(t, _)| t.trim() == "vol"));
    }
}

#[test]
fn v4140_value_menu_opens_in_the_window_it_was_asked_in() {
    let (mut r, id) = mixer("v4140menu", false, false);
    let fader = r.at(id, "vol") + vec2(60.0, 0.0);
    let away = fader + vec2(440.0, 400.0);
    for how in ["beside", "main", "escape"] {
        right_click(&mut r, id, fader);
        let item = starts(&r, id, "Set value");
        assert!(item.distance(fader) < 260.0, "at the pointer: {item:?}, {fader:?}");
        assert!(!has(&r.root, "Set value") && r.desktop.borrow().windows.len() == 1);
        match how {
            "beside" => r.click(id, away),
            "main" => r.click(MAIN, away),
            _ => r.key(id, Key::Escape, Modifiers::NONE),
        }
        r.settle();
        assert!(r.app.value_menu.is_none() && !outside(&r, id, "Set value"), "{how}");
    }
    // Its dialog is in the main window, which takes the keyboard.
    right_click(&mut r, id, fader);
    let (item, before) = (starts(&r, id, "Set value"), r.focused);
    r.click(id, item);
    assert!(r.app.value_dialog.take().is_some() && r.app.value_menu.is_none());
    assert_eq!(r.focused, before + 1);
    // A hidden panel takes its menu along.
    right_click(&mut r, id, fader);
    assert!(r.app.value_menu.is_some());
    r.app.show_mixer = false;
    r.settle();
    assert!(r.app.value_menu.is_none());
}

/// A theme's cables are drawn over the mixer in its own window, and can be
/// patched there.
#[test]
fn v4140_theme_cables_go_outside_with_the_mixer() {
    for columns in [false, true] {
        let (mut r, id) = mixer("v4140cable", columns, false);
        r.app.ui_theme = "analog".into();
        r.app.set_track_route(1, 1 << 2, false);
        r.settle();
        let cream = egui::epaint::ColorMode::Solid(egui::Color32::from_rgb(0xec, 0xe0, 0xbf));
        // The two ends of each route cable a window painted.
        let cables = |r: &Rig, id: ViewportId| -> Vec<(Pos2, Pos2)> {
            r.desktop.borrow().shapes[&id].iter().filter_map(|s| match &s.shape {
                egui::Shape::Path(p) if !p.closed && p.stroke.color == cream => Some((p.points[0], *p.points.last()?)),
                _ => None,
            }).collect()
        };
        assert!(cables(&r, MAIN).is_empty(), "columns={columns}: none in the main window");
        let ends = cables(&r, id);
        assert!(!ends.is_empty(), "columns={columns}: in the mixer's window");
        // Drag the same cable again: its chooser takes the route away.
        let (from, to) = ends[0];
        r.frame(id, vec![moved(from)]);
        r.frame(id, vec![button(from, true)]);
        for k in 1..=4 { r.frame(id, vec![moved(from.lerp(to, k as f32 / 4.0))]); }
        assert!(r.app.cable_drag.is_some(), "columns={columns}");
        r.frame(id, vec![button(to, false)]);
        r.settle();
        r.click(id, r.at(id, "Route (audio)"));
        assert_eq!(r.app.trk_route[1], 0, "columns={columns}: {}", r.app.status);
        crate::kit::set_active_palette(None);
        crate::theme::set_active_theme(None);
    }
}
