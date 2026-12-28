use super::tests::{headless_app, v135_frame_texts};
use egui::{Context, Event, PointerButton, Pos2};

#[test]
fn v1188_tempo_denominator_shows_its_own_hover() {
    let mut app = headless_app("v1188-tempo-hover");
    app.sample_rate = 48_000;
    app.metro_bpm = "120".into();
    app.metro_num = "4".into();
    let ctx = Context::default();
    let mut draw = |events| v135_frame_texts(&mut app, &ctx, events);
    let center = |texts: &[(String, Pos2)], label: &str| {
        texts.iter().rev().find(|(t, _)| t == label)
            .unwrap_or_else(|| panic!("{label:?} not painted")).1
    };
    let click_events = |pos, pressed| vec![
        Event::PointerMoved(pos),
        Event::PointerButton {
            pos, button: PointerButton::Primary, pressed,
            modifiers: egui::Modifiers::NONE,
        },
    ];
    draw(vec![]);
    app.backend.engine.seek_to(96_000);
    let mut draw = |events| v135_frame_texts(&mut app, &ctx, events);
    let add = center(&draw(vec![]), "+ time");
    draw(click_events(add, true));
    draw(click_events(add, false));
    let marker = center(&draw(vec![]), "120 4/4");
    draw(click_events(marker, true));
    draw(click_events(marker, false));
    draw(vec![]);
    let den = center(&draw(vec![]), "1/8");
    draw(vec![Event::PointerMoved(den)]);
    // Match this choice's own hover, not the neighboring remove button.
    assert!((0..64).any(|_| draw(vec![]).iter().any(|(t, _)| {
        t.contains("Time-signature denominator: the beat is a 1/8 note")
    })), "hovering 1/8 did not show that choice's denominator explanation");
}
