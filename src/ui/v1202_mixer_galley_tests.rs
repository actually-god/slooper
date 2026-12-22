use super::tests::{frame, v197_mix, mixer_galley_centers};

#[test]
fn v1202_mixer_probe_uses_exact_labels_in_column_order() {
    let (mut app, ctx) = v197_mix("v1202mixergalley");
    assert!(mixer_galley_centers(&mut app, &ctx, "Rout").is_empty(), "partial labels must not match");
    let buttons = mixer_galley_centers(&mut app, &ctx, "Route");
    assert_eq!(buttons.len(), 4, "one Route button per mixer column: {buttons:?}");
    assert!(buttons.windows(2).all(|pair| pair[0].x < pair[1].x), "column order: {buttons:?}");

    let click = |app: &mut super::App, pos| {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(app, &ctx, vec![egui::Event::PointerMoved(pos), button(true)]);
        frame(app, &ctx, vec![button(false)]);
    };
    click(&mut app, buttons[2]);
    for _ in 0..2 {
        frame(&mut app, &ctx, vec![]);
    }
    let destinations = mixer_galley_centers(&mut app, &ctx, "Track 4");
    assert_eq!(destinations.len(), 1, "the Route popup lists Track 4: {destinations:?}");
    click(&mut app, destinations[0]);
    assert_eq!(&app.trk_route[..4], &[0, 0, 1 << 3, 0], "only the clicked Route column changes");
}
