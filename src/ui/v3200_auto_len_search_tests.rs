//! v3200 (card t_560a4758): the length unit dropdown of the automation editor
//! has the shared search box. The pin drives the editor through `ui_root`, with
//! the app's own key handling.
use super::v3140_param_choice_search_pins::Rig;

impl Rig {
    /// Text of the closed unit dropdown, right of the "length" caption.
    fn unit(&self) -> (String, egui::Rect) {
        let cap = self.caption("length");
        let row = self.texts.iter().filter(|(_, r)| {
            (r.center().y - cap.center().y).abs() < 6.0 && r.left() > cap.right()
        });
        row.min_by(|a, b| a.1.left().total_cmp(&b.1.left())).expect("dropdown text").clone()
    }

    /// The closed dropdown's box, with the pointer away from it.
    fn unit_box(&mut self) -> egui::Rect {
        self.step(vec![super::tests::moved(egui::pos2(1400.0, 840.0))]);
        self.settle();
        let text = self.unit().1;
        let around = self.boxes.iter().filter(|b| b.contains_rect(text));
        *around.min_by(|a, b| a.area().total_cmp(&b.area())).expect("button")
    }

    fn open_unit(&mut self) {
        let at = self.unit().1.center();
        self.click(at, egui::PointerButton::Primary);
    }

    /// In bars, the length, the undo steps and the status line.
    fn length(&self) -> (bool, i64, usize, &str) {
        let ed = self.app.auto_edit.as_ref().expect("the editor stays open");
        (ed.len_bars, ed.len_samples, self.app.hist.undo_len(), self.app.status.as_str())
    }
}

#[test]
fn v3200_auto_length_unit_search_picks_the_original_unit() {
    let bar = 96_000; // 120 bpm in 4/4 at 48 kHz
    let mut rig = Rig::new("v3200");
    rig.app.metro_bpm = "120".into();
    rig.app.metro_num = "4".into();
    rig.app.open_auto_editor(None);
    let ed = rig.app.auto_edit.as_mut().expect("automation editor");
    // The row is wider in bars, which moves the window: measure both closed.
    (ed.len_bars, ed.len_samples) = (true, bar);
    rig.settle();
    let closed_bars = rig.unit_box();
    let ed = rig.app.auto_edit.as_mut().expect("automation editor");
    (ed.len_bars, ed.len_samples) = (false, bar + 4_000);
    rig.settle();
    let (bars, len, steps, status) = rig.length();
    let status = status.to_string();
    let start = (bars, len, steps, status.as_str());
    assert_eq!((start.0, start.1, rig.unit().0.as_str()), (false, bar + 4_000, "sec"));
    let closed = rig.unit_box();
    let mut plain = egui::Vec2::ZERO;
    let mut out = egui::Context::default().run_ui(Default::default(), |ui| {
        ui.ctx().set_global_style(rig.ctx.global_style());
        plain = egui::ComboBox::from_id_salt("plain").selected_text("sec").show_ui(ui, |_| ()).response.rect.size();
    });
    out.textures_delta.clear();
    assert!((closed.size() - plain).abs().max_elem() < 0.1, "a plain dropdown's size: {closed} / {plain}");

    rig.open_unit();
    assert_eq!(rig.listed(), ["search", "sec", "bars"], "a click opens the search box above both units");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");

    // Typing narrows, Enter and the app's own keys do nothing, Escape cancels.
    rig.type_text("BA");
    assert_eq!(rig.listed(), ["BA", "bars"]);
    assert_eq!(rig.length(), start, "typing changes no length");
    rig.key(egui::Key::Enter, None);
    assert_eq!(rig.listed(), ["BA", "bars"], "Enter picks nothing");
    rig.type_text("X");
    assert_eq!(rig.listed(), ["BAX", "no matches"]);
    rig.key(egui::Key::Escape, None);
    assert!(rig.list.is_empty(), "Escape closes the list: {:?}", rig.listed());
    assert!(!rig.ctx.text_edit_focused(), "and gives the keyboard back");
    assert_eq!((rig.length(), rig.unit().0.as_str()), (start, "sec"), "nothing was picked");
    assert_eq!(rig.unit_box(), closed, "the closed dropdown keeps its place and size");

    // The next opening starts clean. The one match is the original unit.
    rig.open_unit();
    assert_eq!(rig.listed(), ["search", "sec", "bars"], "no search left from the last time");
    rig.type_text("BA");
    let hit = rig.list.last().expect("a match").1.center();
    rig.click(hit, egui::PointerButton::Primary);
    assert!(rig.list.is_empty(), "a pick closes the list");
    let (bars, len, ..) = rig.length();
    assert_eq!((bars, len, rig.unit().0.as_str()), (true, bar, "bars"), "bars round the length to whole bars");
    assert_eq!(rig.unit_box(), closed_bars, "the closed dropdown keeps its place and size");
    assert_eq!(closed_bars.size(), closed.size());

    // And back: seconds keep the length.
    rig.open_unit();
    rig.type_text("SE");
    assert_eq!(rig.listed(), ["SE", "sec"]);
    let hit = rig.list[1].1.center();
    rig.click(hit, egui::PointerButton::Primary);
    let (bars, len, ..) = rig.length();
    assert_eq!((bars, len, rig.unit().0.as_str()), (false, bar, "sec"));
}
