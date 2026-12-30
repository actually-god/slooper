// v2500 (card t_e585bd80): the windows of hosted plugins stay open side by
// side, whatever their format. A window closes only when the user closes it or
// its own plugin goes. The windows are stand-ins, so this runs without a
// display; everything that opens, moves and closes them is the app's own code.

use super::tests::headless_app;
use super::*;
use crate::vstedit::EditorWindow;
use crate::vsthost::{StageEntry, VstKind, VstParamDesc, VstParams};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// A hosted plugin whose window is a stand-in `width` wide.
struct Windowed {
    params: Arc<VstParams>,
    spec: (PathBuf, VstKind),
    width: i32,
    closed: std::sync::Mutex<Option<Arc<AtomicBool>>>,
}

impl Windowed {
    fn open(&self, title: &str) -> Result<EditorWindow, String> {
        let (window, closed) = EditorWindow::stand_in(&self.spec.0.to_string_lossy(), title, self.width);
        *self.closed.lock().unwrap() = Some(closed);
        Ok(window)
    }
    fn is_open(&self) -> bool {
        self.closed.lock().unwrap().as_ref().is_some_and(|c| !c.load(Ordering::SeqCst))
    }
}

impl StageEntry for Windowed {
    fn name(&self) -> &str {
        "windowed"
    }
    fn path(&self) -> &Path {
        &self.spec.0
    }
    fn spec(&self) -> &(PathBuf, VstKind) {
        &self.spec
    }
    fn kind(&self) -> VstKind {
        self.spec.1
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn descs(&self) -> &[VstParamDesc] {
        &[]
    }
    fn params(&self) -> &Arc<VstParams> {
        &self.params
    }
    fn has_editor(&self) -> bool {
        true
    }
    fn set_param(&self, _i: usize, _v: f32) {}
    fn set_param_rt(&self, _i: usize, _v: f32) {}
    fn process(&self, i: &[f32], o: &mut [f32]) {
        o.copy_from_slice(i);
    }
    fn process_with_midi(&self, i: &[f32], o: &mut [f32], _e: &[(usize, [u8; 3])]) {
        self.process(i, o);
    }
    fn all_notes_off(&self) {}
    fn flush(&self) {}
    fn midi_drops(&self) -> u64 {
        0
    }
    // A VST2 plugin without a dispatch handle opens through this one too.
    fn open_vst3_editor(&self, _sr: u32, title: &str) -> Result<EditorWindow, String> {
        self.open(title)
    }
    fn open_clap_editor(&self, _sr: u32, title: &str) -> Result<EditorWindow, String> {
        self.open(title)
    }
}

struct Rig {
    app: App,
    ctx: egui::Context,
    dir: PathBuf,
}

impl Rig {
    fn new(tag: &str) -> Self {
        let mut app = headless_app(tag);
        app.vst_scanned = true;
        let dir = std::env::temp_dir().join(format!("sp-uity-{tag}")).join("plugins");
        std::fs::create_dir_all(&dir).unwrap();
        let mut rig = Self { app, ctx: egui::Context::default(), dir };
        rig.frames();
        rig
    }

    /// A plugin whose window has passed the crash check.
    fn plugin(&mut self, file: &str, kind: VstKind, width: i32) -> Arc<Windowed> {
        let path = self.dir.join(file);
        std::fs::write(&path, b"stand-in").unwrap();
        let entry = Windowed { params: VstParams::new(&[]), spec: (path, kind), width, closed: Default::default() };
        let mtime = App::plugin_mtime(&entry.spec.0.to_string_lossy()).unwrap();
        self.app.editor_probe.insert(App::entry_probe_key(&entry), (mtime, true));
        Arc::new(entry)
    }

    fn add_effect(&mut self, t: usize, e: &Arc<Windowed>) {
        self.app.fx_rows[t].push(ChainRow::Vst {
            bypass: false,
            sc_srcs: 0,
            path: e.spec.0.to_string_lossy().into_owned(),
            kind: e.spec.1,
            plugin_id: None,
            name: format!("plugin {}", e.width),
            params: Vec::new(),
            entry: Some(e.clone()),
            state: None,
            open_rx: None,
            program: None,
        });
        self.app.rebuild_fx(t);
    }

    fn bind_synth(&mut self, t: usize, e: &Arc<Windowed>) {
        self.app.track_synth[t] = Some(vst_synth_encode(e.spec.1, &e.spec.0.to_string_lossy(), None));
        self.app.track_synth_inst[t] = Some(Arc::new(SynthHandle::Vst(e.clone())));
    }

    /// The app's own work between paints: reaping, titles, saving, loads.
    fn frames(&mut self) {
        use eframe::App as _;
        for _ in 0..3 {
            self.app.logic(&self.ctx, &mut eframe::Frame::_new_kittest());
        }
    }

    /// Track and slot of every open window (`None` = the instrument), with the
    /// width that names its plugin.
    fn open(&mut self) -> Vec<(usize, Option<usize>, i32)> {
        self.frames();
        let synths = self.app.vst_editors.iter().map(|(&t, w)| (t, None, w));
        let slots = self.app.fx_vst_editors.iter().map(|(&(t, r), w)| (t, Some(r), w));
        let mut open: Vec<_> =
            synths.chain(slots).filter(|(_, _, w)| !w.is_closed()).map(|(t, r, w)| (t, r, w.width())).collect();
        open.sort_unstable();
        open
    }
}

/// The window closes on a worker thread.
fn closes(e: &Windowed) {
    let end = Instant::now() + Duration::from_secs(10);
    while e.is_open() {
        assert!(Instant::now() < end, "window {} never closed", e.width);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn v2500_hosted_editors_stay_open_side_by_side() {
    let mut rig = Rig::new("v2500");
    let vst2 = rig.plugin("a.so", VstKind::V2, 101);
    let vst3 = rig.plugin("b.vst3", VstKind::V3, 102);
    let clap = rig.plugin("c.clap", VstKind::Clap, 103);
    let copy = rig.plugin("a.so", VstKind::V2, 104); // the first one again
    let synth = rig.plugin("d.vst3", VstKind::V3, 105);
    let synth2 = rig.plugin("e.clap", VstKind::Clap, 106);
    rig.add_effect(0, &vst2);
    rig.add_effect(0, &vst3);
    rig.add_effect(1, &clap);
    rig.add_effect(1, &copy);
    rig.bind_synth(0, &synth);
    rig.bind_synth(1, &synth2);

    // Every window opened leaves the ones before it alone.
    for (n, (t, r)) in [(0, 0), (0, 1), (1, 0), (1, 1)].into_iter().enumerate() {
        rig.app.vst_row_gui(t, r);
        assert_eq!(rig.open().len(), n + 1, "{}", rig.app.status);
    }
    for t in 0..2 {
        rig.app.toggle_synth_gui(t);
        assert_eq!(rig.open().len(), 5 + t, "{}", rig.app.status);
    }
    let all = [(0, None, 105), (0, Some(0), 101), (0, Some(1), 102), (1, None, 106), (1, Some(0), 103), (1, Some(1), 104)];
    assert_eq!(rig.open(), all);

    // Another effect comes, moves to the top and goes again.
    rig.app.add_fx_script(0, "chorus");
    assert_eq!(rig.open(), all, "added");
    rig.app.move_fx_row(0, 2, -1);
    rig.app.move_fx_row(0, 1, -1);
    let below = [(0, None, 105), (0, Some(1), 101), (0, Some(2), 102), (1, None, 106), (1, Some(0), 103), (1, Some(1), 104)];
    assert_eq!(rig.open(), below, "each window follows its plugin");
    rig.app.remove_fx_row(0, 0);
    assert_eq!(rig.open(), all, "removed");
    // Two plugins with open windows trade places.
    rig.app.move_fx_row(1, 0, 1);
    assert_eq!(rig.open()[4..], [(1, Some(0), 104), (1, Some(1), 103)]);
    for e in [&vst2, &vst3, &clap, &copy, &synth, &synth2] {
        assert!(e.is_open(), "window {} closed on the way", e.width);
    }

    // Removing a plugin closes its window and no other, not even the one of
    // its second copy.
    rig.app.remove_fx_row(0, 0);
    closes(&vst2);
    assert_eq!(rig.open(), [(0, None, 105), (0, Some(0), 102), (1, None, 106), (1, Some(0), 104), (1, Some(1), 103)]);
    rig.app.remove_fx_row(1, 1);
    closes(&clap);
    assert_eq!(rig.open(), [(0, None, 105), (0, Some(0), 102), (1, None, 106), (1, Some(0), 104)]);
    rig.app.set_track_synth_stem(1, "");
    closes(&synth2);
    assert_eq!(rig.open(), [(0, None, 105), (0, Some(0), 102), (1, Some(0), 104)]);

    // The user closes one.
    rig.app.vst_row_gui(0, 0);
    closes(&vst3);
    assert_eq!(rig.open(), [(0, None, 105), (1, Some(0), 104)]);
    assert!(synth.is_open() && copy.is_open());
}
