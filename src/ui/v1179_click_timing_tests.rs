use super::tests::test_time;
use egui::{Context, Event, PointerButton, Pos2, RawInput};

#[test]
fn v1179_headless_double_click_recovers_after_an_unrelated_click() {
    let ctx = Context::default();
    let mut time = test_time();
    let mut click = |pos, delay| {
        let mut counts = (false, false);
        for pressed in [true, false] {
            time += if pressed { delay } else { 1.0 / 64.0 };
            let mut out = ctx.run_ui(
                RawInput {
                    time: Some(time),
                    events: vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    counts = ui.input(|i| {
                        (
                            i.pointer.button_double_clicked(PointerButton::Primary),
                            i.pointer.button_triple_clicked(PointerButton::Primary),
                        )
                    });
                },
            );
            out.textures_delta.clear();
        }
        counts
    };

    let target = Pos2::new(140.0, 80.0);
    // The pair is close together, but the unrelated first click is outside
    // egui's triple-click window by the time the pair is released.
    assert_eq!(click(Pos2::new(20.0, 20.0), 0.0), (false, false));
    assert_eq!(click(target, 1.0), (false, false));
    assert_eq!(click(target, 0.125), (true, false));
    // A second pair works after a pause as well; there is no poisoned state.
    assert_eq!(click(target, 2.0), (false, false));
    assert_eq!(click(target, 0.125), (true, false));
    // Three clicks within the counting window are reported as a triple.
    assert_eq!(click(target, 0.125), (false, true));
}
