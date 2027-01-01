// v2130 (card t_01196c5b): the convolver's impulse is a dropdown of file names.
// Pins drive the real editor window through `ui_root`, and the real DSP.

use super::tests::{click_pt, frame, headless_app, moved, test_time};
use super::*;

const SR: u32 = 48_000;
const HALL: &str = "Built-in hall";
const UNIT: &str = " - IR peak (dBFS)";

/// The app with an impulse folder of its own.
struct Rig {
    app: App,
    ctx: egui::Context,
    dir: PathBuf,
    prior: Option<std::ffi::OsString>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        match self.prior.take() {
            Some(v) => std::env::set_var("SLOOPER_IMPULSES_DIR", v),
            None => std::env::remove_var("SLOOPER_IMPULSES_DIR"),
        }
    }
}

impl Rig {
    /// Every file holds one tap, `at` samples in, so the sound tells them
    /// apart. The silence after it keeps the tap clear of the tail fade.
    fn new(tag: &str, files: &[(&str, usize)]) -> Self {
        let app = headless_app(tag);
        let dir = std::env::temp_dir().join(format!("sp-uity-{tag}")).join("impulses");
        std::fs::create_dir_all(&dir).unwrap();
        for (name, at) in files {
            let mut x = vec![0.0; at * 2];
            x[*at] = 0.5;
            crate::audio_io::export(&dir.join(name), SR, &x, crate::audio_io::ExportFormat::Wav).unwrap();
        }
        let prior = std::env::var_os("SLOOPER_IMPULSES_DIR");
        std::env::set_var("SLOOPER_IMPULSES_DIR", &dir);
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        Self { app, ctx, dir, prior }
    }

    fn open_with(&mut self, impulse: f32) {
        self.app.fx_rows[0].clear();
        self.app.add_fx_script(0, "convolver");
        if let ChainRow::Script { params, .. } = &mut self.app.fx_rows[0][0] {
            params[0] = impulse;
            params[1] = 1.0; // all wet
        }
        self.app.rebuild_fx(0);
        self.app.open_fx_editor(0, 0);
        self.pump();
    }

    fn pump(&mut self) {
        for _ in 0..5 {
            frame(&mut self.app, &self.ctx, vec![]);
        }
    }

    /// Every painted text as shown (cut names included), with its color.
    fn texts(&mut self) -> Vec<(String, egui::Rect, egui::Color32)> {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
            time: Some(test_time()),
            ..Default::default()
        };
        let mut out = self.ctx.run_ui(raw, |ui| self.app.ui_root(ui));
        out.textures_delta.clear();
        out.shapes
            .iter()
            .filter_map(|s| {
                let egui::Shape::Text(t) = &s.shape else { return None };
                let color = match t.galley.job.sections.first().map(|s| s.format.color) {
                    Some(c) if c != egui::Color32::PLACEHOLDER => c,
                    _ => t.fallback_color,
                };
                let shown: String = t.galley.rows.iter().map(|r| r.text()).collect();
                Some((shown, t.galley.rect.translate(t.pos.to_vec2()), color))
            })
            .collect()
    }

    /// The one control for the impulse, wherever it is drawn.
    fn slot(&mut self) -> egui::Rect {
        crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
        frame(&mut self.app, &self.ctx, vec![]);
        let mut probe = crate::fxgui::KIT_PROBE.lock().unwrap().borrow().clone();
        // The master meter panel records its spectrum in the same probe.
        probe.retain(|(l, _)| l != "spectrum");
        let labels: Vec<_> = probe.iter().map(|(l, _)| l.as_str()).collect();
        assert_eq!(labels, ["impulse", "mix", "gain", "damp Hz"]);
        probe[0].1
    }

    /// (closed dropdown, plot title without its unit)
    fn shown(&mut self) -> (String, String) {
        let slot = self.slot();
        let texts = self.texts();
        let name = texts.iter().find(|(s, r, _)| slot.contains_rect(*r) && s != "impulse").expect("dropdown text");
        let title = texts.iter().find_map(|(s, ..)| s.strip_suffix(UNIT)).expect("plot title");
        (name.0.clone(), title.to_string())
    }

    /// Open the dropdown; its entries from top to bottom, without the search box.
    fn open_list(&mut self) -> Vec<(String, egui::Rect)> {
        let slot = self.slot();
        let before = self.texts();
        click_pt(&mut self.app, &self.ctx, egui::pos2(slot.left() + 20.0, slot.center().y));
        self.pump();
        let after = self.texts();
        assert!(after.len() > before.len(), "the list opens");
        // Popups paint last.
        let list = after[before.len()..].iter().map(|(s, r, _)| (s.clone(), *r));
        let mut list = list.filter(|(s, _)| !s.is_empty());
        assert_eq!(list.next().expect("search box").0, "search");
        list.collect()
    }

    fn params(&self) -> Vec<f32> {
        match &self.app.fx_rows[0][0] {
            ChainRow::Script { params, .. } => params.clone(),
            _ => panic!("script row"),
        }
    }

    /// Where the tap of the impulse that plays sits, in samples; None for the hall.
    fn tap(&self) -> Option<usize> {
        let inst = &self.app.fx_editors.last().expect("editor open").inst;
        let mut top = (0, 0.0f32);
        for i in 0..40_000 {
            let x = if i == 12_000 { 1.0 } else { 0.0 };
            let y = inst.process_private_st(x, x).0.abs();
            if y > top.1 {
                top = (i, y);
            }
        }
        assert!(top.1 > 0.001, "the effect is silent");
        // The hall spreads its energy: no sample comes near a single tap's level.
        (top.1 > 0.3).then(|| top.0 - 12_000)
    }

    /// The file with its tap at `want` plays, up to one block late.
    fn plays(&self, want: usize) {
        let at = self.tap().expect("a file, not the hall");
        assert!((want..=want + 1100).contains(&at), "tap at {at}, want {want}");
    }
}

#[test]
fn v2130_convolver_lists_impulses_by_name() {
    if !fx::rustc_available() {
        return;
    }
    let mut rig = Rig::new("v2130-list", &[("big room.wav", 4_000), ("plate.WAV", 8_000)]);
    std::fs::write(rig.dir.join("broken.wav"), b"not audio").unwrap();
    std::fs::write(rig.dir.join("notes.txt"), b"not audio").unwrap();
    rig.open_with(0.0);
    assert_eq!(rig.shown(), (HALL.into(), HALL.into()));
    assert_eq!(rig.tap(), None, "the hall plays");

    let before = rig.params();
    for (i, name, tap) in [(1, "big room.wav", 4_000), (2, "plate.WAV", 8_000)] {
        let list = rig.open_list();
        let names: Vec<_> = list.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(names, [HALL, "big room.wav", "plate.WAV"], "only what loaded is offered");
        click_pt(&mut rig.app, &rig.ctx, list[i].1.center());
        rig.pump();
        assert_eq!(rig.shown(), (name.into(), name.into()));
        assert_eq!(rig.app.status, format!("convolver: impulse: {name}"));
        let after = rig.params();
        assert_eq!((after[0], &after[1..]), (i as f32, &before[1..]), "only the impulse changed");
        rig.plays(tap);
    }
    let list = rig.open_list();
    click_pt(&mut rig.app, &rig.ctx, list[0].1.center());
    rig.pump();
    assert_eq!(rig.shown(), (HALL.into(), HALL.into()));
    assert_eq!(rig.tap(), None, "back to the hall");

    // Right-click opens the automation menu, as it did on the slider.
    let at = rig.slot().left_center() + egui::vec2(20.0, 0.0);
    for pressed in [true, false] {
        let button = egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Default::default(),
        };
        frame(&mut rig.app, &rig.ctx, vec![moved(at), button]);
    }
    let (track, target, v, _) = rig.app.value_menu.clone().expect("value menu");
    assert_eq!((track, target.as_str(), v), (0, "fx:0:0", 0.0));
}

#[test]
fn v2130_convolver_saved_index_shows_what_plays() {
    if !fx::rustc_available() {
        return;
    }
    let mut rig = Rig::new("v2130-saved", &[("a.wav", 4_000), ("b.wav", 8_000), ("c.wav", 12_000)]);
    // A value between two files plays the lower one, as it always did.
    rig.open_with(2.9);
    assert_eq!(rig.shown(), ("b.wav".into(), "b.wav".into()));
    assert_eq!(rig.params()[0], 2.9, "opening the window changes nothing");
    rig.plays(8_000);

    rig.open_with(3.0);
    rig.app.do_save("v2130");
    let path = crate::project::project_path(&rig.app.projects_dir(), "v2130");
    let reload = |rig: &mut Rig| {
        rig.app.fx_editors.clear();
        rig.app.fx_rows[0].clear();
        rig.app.test_load_all(&path);
        rig.app.open_fx_editor(0, 0);
        rig.pump();
    };
    reload(&mut rig);
    assert_eq!(rig.shown(), ("c.wav".into(), "c.wav".into()));
    rig.plays(12_000);

    // Its file is gone: the last one that loaded plays, and is named.
    std::fs::remove_file(rig.dir.join("c.wav")).unwrap();
    reload(&mut rig);
    assert_eq!(rig.shown(), ("b.wav".into(), "b.wav".into()));
    assert_eq!(rig.params()[0], 3.0, "the project keeps its own choice");
    rig.plays(8_000);
    for name in ["a.wav", "b.wav"] {
        std::fs::remove_file(rig.dir.join(name)).unwrap();
    }
    reload(&mut rig);
    assert_eq!(rig.shown(), (HALL.into(), HALL.into()));
    assert_eq!(rig.tap(), None);
}

#[test]
fn v2130_convolver_picker_fits_and_reads_in_both_themes() {
    if !fx::rustc_available() {
        return;
    }
    let medium = "Concert Hall Balcony Left 48k.wav";
    let long = format!("{}.wav", "A very long impulse name ".repeat(8).trim());
    let mut rig = Rig::new("v2130-fit", &[(long.as_str(), 10), (medium, 20)]);
    rig.open_with(2.0);
    assert_eq!(rig.shown(), (medium.into(), medium.into()), "an ordinary name is not cut");

    rig.open_with(1.0);
    let slot = rig.slot();
    let (name, title) = rig.shown();
    for s in [&name, &title] {
        assert!(s.starts_with("A very long") && s.ends_with('\u{2026}'), "{s:?}");
    }
    let texts = rig.texts();
    let rect = |s: &str| texts.iter().find(|t| t.0 == s).unwrap_or_else(|| panic!("{s:?}")).1;
    let (name, title, caption) = (rect(&name), rect(&format!("{title}{UNIT}")), rect("impulse"));
    assert!(name.right() < caption.left() && slot.contains_rect(caption), "{name:?} {caption:?} {slot:?}");
    assert!(slot.bottom() <= title.top(), "{slot:?} {title:?}");
    // The plots end where the "Now" caption does.
    let right = rect("Now").right() + 0.5;
    assert!(title.right() <= right && slot.right() <= right, "{title:?} {slot:?} {right}");

    for light in [false, true] {
        rig.app.light_theme = light;
        rig.pump();
        let color = rig.texts().iter().find(|t| t.0 == "impulse").expect("caption").2;
        let ratio = crate::kit::contrast_ratio(color, crate::kit::KIT_BG);
        assert!(ratio >= 3.0, "light {light}: caption {color:?} is {ratio:.2}:1 on the canvas");
    }
}

/// The folder README, as three earlier versions wrote it.
const OLD: [&str; 3] = [
    "slooper convolver impulses\n\nDrop any .wav file here and rescan the effects (or reopen the\nconvolver editor): the convolver effect lists every file and the\n`ir` slider picks one. Files are resampled to the engine rate,\ntruncated to 1.2 s (with a fade) and peak-normalized.\n\nIndex 0 is always the built-in synthetic hall. The first 7 .wav\nfiles in this folder (sorted by name) load as indexes 1..7.\nStereo IRs are summed to mono. PCM 8/16/24/32 and IEEE float.\n",
    "slooper convolver impulses\n\nDrop any .wav file here and rescan the effects (or reopen the\nconvolver editor): the convolver effect lists every file and the\n`ir` slider picks one. Files are resampled to the engine rate\nand truncated to 1.2 s (with a fade), then energy-normalized\nso a short and a long IR sit at the same loudness (the peak\nlevel is NOT equalized between files).\n\nIndex 0 is always the built-in synthetic hall. The first 7 .wav\nfiles in this folder (sorted by name) load as indexes 1..7.\nStereo IRs are summed to mono. PCM 8/16/24/32 and IEEE float.\n",
    "slooper convolver impulses\n\nDrop any .wav file here and rescan the effects (or reopen theconvolver editor): the convolver effect lists every file and the`ir` slider picks one. Files are resampled to the engine rateand truncated to 1.2 s (with a fade), then energy-normalizedso a short and a long IR sit at the same loudness (the peaklevel is NOT equalized between files).\n\nIndex 0 is always the built-in synthetic hall. The first 7 .wavfiles in this folder (sorted by name) load as indexes 1..7.\nStereo IRs are summed to mono. PCM 8/16/24/32 and IEEE float.\n",
];

#[test]
fn v2130_convolver_readme_names_the_dropdown() {
    if !fx::rustc_available() {
        return;
    }
    let mut rig = Rig::new("v2130-readme", &[]);
    let path = rig.dir.join("README.txt");
    rig.open_with(0.0);
    let fresh = std::fs::read_to_string(&path).unwrap();
    assert!(!fresh.contains("slider") && fresh.contains("impulse dropdown"), "{fresh}");
    for (i, old) in OLD.iter().enumerate() {
        std::fs::write(&path, old).unwrap();
        rig.app.rebuild_fx(0);
        assert!(std::fs::read_to_string(&path).unwrap() == fresh, "version {i} is replaced");
    }
    let mine = format!("{}my own note\n", OLD[0]);
    std::fs::write(&path, &mine).unwrap();
    rig.app.rebuild_fx(0);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), mine, "an edited README stays");
}
