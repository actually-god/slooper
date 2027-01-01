//! v3680 (card t_ab6fd057): Settings shows the global crossfade switch and its
//! curve dropdown. The pins click the painted controls and start the app again
//! on the config file they left behind.
use super::tests::{headless_app, test_time};
use super::*;
use crate::xfcurve::XfCurve;
use egui::{accesskit::{Role, Toggled}, Event, Key, Modifiers, Pos2, Rect};

const SWITCH: &str = "Auto crossfade";

struct Rig {
    app: App,
    ctx: egui::Context,
    /// Visible texts of the last frame, in paint order.
    texts: Vec<(String, Rect)>,
    height: f32,
    /// The switch of the last frame: its state, and whether it is enabled.
    switch: Option<(bool, bool)>,
    /// Whether the curve dropdown can be used.
    curve_enabled: bool,
}

impl Rig {
    fn new(tag: &str) -> Self {
        let app = headless_app(tag);
        // The test app starts from a config file of its own.
        let _ = std::fs::remove_file(crate::config::Config::path());
        let mut r = Rig { app, ctx: egui::Context::default(), texts: vec![], height: 853.0, switch: None, curve_enabled: false };
        r.restart();
        r
    }

    /// Start the app again on the saved config, with Settings open on the
    /// crossfade section.
    fn restart(&mut self) {
        self.app = App::new(Backend::start());
        self.app.drain_events();
        self.app.show_settings = true;
        self.app.sett_filter = "crossfade".into();
        self.ctx = egui::Context::default();
        self.ctx.enable_accesskit();
        self.ctx.global_style_mut(|s| s.animation_time = 0.0);
        self.settle();
    }

    fn frame(&mut self, events: Vec<Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1440.0, self.height))),
            time: Some(test_time()),
            events,
            ..Default::default()
        };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| {
            app.handle_shortcuts(ui.ctx());
            app.ui_root(ui);
        });
        out.textures_delta.clear();
        self.texts = out
            .shapes
            .iter()
            .filter_map(|cs| {
                let egui::Shape::Text(t) = &cs.shape else { return None };
                let r = t.galley.rect.translate(t.pos.to_vec2());
                cs.clip_rect.contains_rect(r.shrink(1.0)).then(|| (t.galley.text().trim().to_string(), r))
            })
            .collect();
        let tree = out.platform_output.accesskit_update.expect("accessible controls").nodes;
        let nodes = || tree.iter().map(|(_, n)| n);
        self.switch = nodes()
            .find(|n| n.role() == Role::CheckBox && n.label() == Some(SWITCH))
            .map(|n| (n.toggled() == Some(Toggled::True), !n.is_disabled()));
        let names = XfCurve::BUILTINS.map(|c| Some(c.label()));
        self.curve_enabled = nodes()
            .find(|n| n.role() == Role::ComboBox && names.contains(&n.value()))
            .is_some_and(|n| !n.is_disabled());
    }

    fn settle(&mut self) {
        (0..4).for_each(|_| self.frame(vec![]));
    }

    fn at(&self, text: &str) -> Option<Rect> {
        self.texts.iter().rev().find(|(t, _)| t == text).map(|(_, r)| *r)
    }

    fn click(&mut self, text: &str) {
        let pos = self.at(text).unwrap_or_else(|| panic!("no {text:?} in {:?}", self.texts)).center();
        for pressed in [true, false] {
            let (button, modifiers) = (egui::PointerButton::Primary, Modifiers::NONE);
            self.frame(vec![
                Event::PointerMoved(pos),
                Event::PointerButton { pos, button, pressed, modifiers },
            ]);
        }
        self.settle();
    }

    fn key(&mut self, key: Key, text: Option<&str>) {
        self.key_with(key, text, Modifiers::NONE);
    }

    fn key_with(&mut self, key: Key, text: Option<&str>, modifiers: Modifiers) {
        for pressed in [true, false] {
            let (physical_key, repeat) = (None, false);
            let mut events = vec![Event::ModifiersChanged(modifiers), Event::Key { key, physical_key, pressed, repeat, modifiers }];
            events.extend(text.filter(|_| pressed).map(|t| Event::Text(t.into())));
            self.frame(events);
        }
        self.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        self.settle();
    }

    /// The curve names on screen: the closed dropdown shows the chosen one.
    fn curves(&self) -> Vec<&str> {
        let names = XfCurve::BUILTINS.map(|c| c.label());
        self.texts.iter().map(|(t, _)| t.as_str()).filter(|t| names.contains(t)).collect()
    }

    /// Settings, the config file and the engine all say this.
    fn assert_is(&mut self, on: bool, curve: XfCurve, when: &str) {
        self.settle();
        assert_eq!(self.switch, Some((on, true)), "{when}: the switch");
        assert_eq!(self.curves(), [curve.label()], "{when}: the closed dropdown");
        assert_eq!(self.curve_enabled, on, "{when}: the dropdown is greyed out only while off");
        let saved = crate::config::Config::load();
        assert_eq!((saved.auto_xf, saved.auto_xf_curve), (on, curve), "{when}: saved");
        let heard = self.app.backend.engine.clip_xf_cfg().curve(0).map(|c| c.0);
        assert_eq!(heard, on.then_some(curve), "{when}: what a track without its own curve plays");
    }
}

#[test]
fn v3680_switch_and_curve_work_and_reopen_as_saved() {
    let mut r = Rig::new("v3680work");
    r.assert_is(true, XfCurve::Root, "first start");

    r.click(SWITCH);
    assert_eq!(r.app.status, "auto crossfade: off");
    r.assert_is(false, XfCurve::Root, "switched off");
    // A greyed out dropdown does not open.
    r.click("root");
    assert_eq!(r.curves(), ["root"]);
    r.restart();
    r.assert_is(false, XfCurve::Root, "off, after a restart");

    r.click(SWITCH);
    assert_eq!(r.app.status, "auto crossfade: on \u{b7} root");
    r.assert_is(true, XfCurve::Root, "switched on");
    for curve in XfCurve::BUILTINS {
        let now = r.curves()[0].to_string();
        r.click(&now);
        r.click(curve.label());
        r.assert_is(true, curve, "picked");
        r.app.show_settings = false;
        r.settle();
        assert_eq!(r.switch, None, "Settings is closed");
        r.app.show_settings = true;
        r.assert_is(true, curve, "picked, Settings reopened");
        r.restart();
        r.assert_is(true, curve, "picked, after a restart");
    }

    // The curve outlives being switched off.
    r.click("root");
    r.click("log");
    assert_eq!(r.app.status, "auto crossfade: on \u{b7} log");
    r.click(SWITCH);
    r.restart();
    r.assert_is(false, XfCurve::Log, "off with another curve, after a restart");
    r.click(SWITCH);
    r.assert_is(true, XfCurve::Log, "on again");
}

#[test]
fn v3680_dropdown_lists_every_curve_and_has_the_search_box() {
    let mut r = Rig::new("v3680find");
    r.click("root");
    let mut all = r.curves();
    // The closed dropdown stays in view above its list.
    assert_eq!(all.remove(0), "root");
    assert_eq!(all, XfCurve::BUILTINS.map(|c| c.label()));
    for (key, c) in [(Key::E, "e"), (Key::X, "x"), (Key::P, "p")] {
        r.key(key, Some(c));
    }
    assert_eq!(r.curves(), ["root", "exp in", "exp out"]);
    r.click("exp out");
    r.assert_is(true, XfCurve::ExpOut, "picked from the narrowed list");
    r.click("exp out");
    r.key(Key::Escape, None);
    assert!(r.app.show_settings, "Escape closes the list, not Settings");
    r.assert_is(true, XfCurve::ExpOut, "left without a pick");
}

#[test]
fn v3680_settings_search_and_palette_find_the_controls() {
    let mut r = Rig::new("v3680search");
    for query in ["auto crossfade", "fade curve", "overlap"] {
        r.app.sett_filter = query.into();
        r.settle();
        assert!(r.switch.is_some() && r.at("CROSSFADE").is_some(), "{query:?}");
    }
    for query in ["automation", "tuning", "gui", "midi", "ports"] {
        r.app.sett_filter = query.into();
        r.settle();
        assert_eq!(r.switch, None, "{query:?} is another category");
    }

    // Without a search the section is in the full list, below the bindings.
    r.app.sett_filter.clear();
    r.height = 3400.0;
    super::tests::dock_settings(&mut r.app);
    r.settle();
    let (bindings, own) = (r.at("MIDI + KEYBOARD BINDINGS").unwrap(), r.at("CROSSFADE").unwrap());
    assert!(r.at(SWITCH).is_some() && own.top() > bindings.bottom());

    r.height = 853.0;
    r.app.show_settings = false;
    r.key_with(Key::K, None, Modifiers::CTRL);
    for (key, c) in [(Key::O, "o"), (Key::S, "s"), (Key::S, "s"), (Key::F, "f"), (Key::A, "a")] {
        r.key(key, Some(c));
    }
    r.key(Key::Enter, None);
    assert!(r.app.show_settings && r.app.sett_filter == "crossfade", "{:?}", r.texts);
    r.assert_is(true, XfCurve::Root, "opened from the palette");
}
