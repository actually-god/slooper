// v2500 (card t_e585bd80): the windows of hosted plugins stay open side by
// side, whatever their format. A window closes only when the user closes it or
// its own plugin goes. The windows are stand-ins, so this runs without a
// display; everything that opens, moves and closes them is the app's own code.

use super::tests::headless_app;
use super::*;
use crate::vstedit::EditorWindow;
use crate::vsthost::{EditorProbe, StageEntry, VstEntry, VstKind, VstParamDesc, VstParams};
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

type Loader = std::sync::mpsc::Sender<Result<Arc<dyn StageEntry>, String>>;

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

    /// Pick the plugin from the list, as the user does. It is loaded once the
    /// returned channel says so; what the real loader makes of the file is not
    /// used.
    fn pick_effect(&mut self, t: usize, e: &Arc<Windowed>) -> Loader {
        let (path, kind) = e.spec.clone();
        let name = format!("plugin {}", e.width);
        self.app.add_fx_plugin(
            t,
            &VstEntry { path, kind, name, vendor: String::new(), instrument: false, plugin_id: None, error: None },
        );
        let slot = self.app.fx_rows[t].len() - 1;
        self.loader(t, slot)
    }

    /// Take over the load of a slot.
    fn loader(&mut self, t: usize, slot: usize) -> Loader {
        let (tx, rx) = std::sync::mpsc::channel();
        let ChainRow::Vst { open_rx, .. } = &mut self.app.fx_rows[t][slot] else { panic!("no plugin in {t}/{slot}") };
        *open_rx = Some(rx);
        tx
    }

    /// The plugin's window has never been checked; the check of the copy in
    /// `t`/`slot` is running and ends when the returned channel says so.
    fn checking(&mut self, t: usize, slot: usize, e: &Arc<Windowed>) -> std::sync::mpsc::Sender<EditorProbe> {
        self.app.editor_probe.clear();
        let (tx, rx) = std::sync::mpsc::channel();
        self.app.editor_probes.push((GuiTarget::Chain(t, slot), e.spec.0.clone(), rx, e.clone()));
        tx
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

/// v2650 (card t_58813463): every copy the user adds opens its own window,
/// once, whatever other windows of the same plugin are open.
#[test]
fn v2650_every_added_copy_opens_its_own_window() {
    let mut rig = Rig::new("v2650copies");
    let [synth, a, b, c] = [100, 101, 102, 103].map(|w| rig.plugin("a.so", VstKind::V2, w));
    rig.bind_synth(2, &synth);
    rig.app.toggle_synth_gui(2);
    let mut want = vec![(2, None, 100)];
    assert_eq!(rig.open(), want);
    for (t, slot, e) in [(0, 0, &a), (1, 0, &b), (0, 1, &c)] {
        let load = rig.pick_effect(t, e);
        assert_eq!(rig.open(), want, "nothing opens before the plugin is there");
        load.send(Ok(e.clone())).unwrap();
        want.push((t, Some(slot), e.width));
        want.sort_unstable();
        assert_eq!(rig.open(), want, "{}", rig.app.status);
    }
    for e in [&synth, &a, &b, &c] {
        assert!(e.is_open(), "window {} closed on the way", e.width);
    }
    // The user closes one: it stays closed.
    rig.app.vst_row_gui(1, 0);
    closes(&b);
    want.retain(|w| w.2 != 102);
    assert_eq!(rig.open(), want);
}

/// Copies picked in a row load side by side; whichever is ready first, each
/// opens. One that fails to load opens nothing.
#[test]
fn v2650_copies_loading_together_each_open() {
    let mut rig = Rig::new("v2650together");
    let [a, b, c] = [101, 102, 103].map(|w| rig.plugin("a.so", VstKind::V2, w));
    let loads = [&a, &b, &c].map(|e| rig.pick_effect(0, e));
    loads[1].send(Ok(b.clone())).unwrap();
    assert_eq!(rig.open(), [(0, Some(1), 102)], "{}", rig.app.status);
    loads[2].send(Err("broken".into())).unwrap();
    assert_eq!(rig.open(), [(0, Some(1), 102)]);
    loads[0].send(Ok(a.clone())).unwrap();
    assert_eq!(rig.open(), [(0, Some(0), 101), (0, Some(1), 102)], "{}", rig.app.status);
    assert!(rig.app.vst_pending_gui.is_empty());
}

/// The first window of a plugin is checked in a child process. Copies added
/// meanwhile open when the check is done, unless they are gone by then.
#[test]
fn v2650_a_copy_added_during_the_window_check_opens_after_it() {
    let mut rig = Rig::new("v2650check");
    let [a, b, c] = [101, 102, 103].map(|w| rig.plugin("a.so", VstKind::V2, w));
    rig.add_effect(0, &a);
    let check = rig.checking(0, 0, &a);
    for (t, e) in [(0, &b), (1, &c)] {
        rig.pick_effect(t, e).send(Ok(e.clone())).unwrap();
    }
    assert!(rig.open().is_empty());
    assert!(rig.app.status.contains("check still running"), "{}", rig.app.status);
    rig.app.remove_fx_row(1, 0);
    check.send(EditorProbe::Safe).unwrap();
    assert_eq!(rig.open(), [(0, Some(0), 101), (0, Some(1), 102)], "{}", rig.app.status);
    assert!(rig.app.vst_pending_gui.is_empty());
}

/// A loaded project opens no plugin window, not even for a plugin that was
/// being added, checked or shown in the same slot before.
#[test]
fn v2650_loading_a_project_opens_no_window() {
    let mut rig = Rig::new("v2650project");
    let [old, new] = [101, 102].map(|w| rig.plugin("a.so", VstKind::V2, w));
    rig.add_effect(0, &old);
    let project = rig.app.build_project("v2650".into());
    let verdicts = rig.app.editor_probe.clone();
    for before in ["idle", "adding", "checked", "shown"] {
        rig.app.remove_fx_row(0, 0);
        rig.app.editor_probe = verdicts.clone();
        match before {
            "adding" => drop(rig.pick_effect(0, &old)),
            _ => rig.add_effect(0, &old),
        }
        let check = (before == "checked").then(|| rig.checking(0, 0, &old));
        if before == "shown" {
            rig.app.vst_row_gui(0, 0);
            assert_eq!(rig.open(), [(0, Some(0), 101)]);
        }
        let dir = rig.dir.clone();
        rig.app.apply_load(&dir, &project, &LoadSel::all());
        rig.loader(0, 0).send(Ok(new.clone())).unwrap();
        assert!(rig.open().is_empty(), "{before}: {:?} {}", rig.open(), rig.app.status);
        if let Some(check) = check {
            check.send(EditorProbe::Safe).unwrap();
        }
        assert!(rig.open().is_empty(), "{before}: {:?} {}", rig.open(), rig.app.status);
        assert!(rig.app.target_entry(GuiTarget::Chain(0, 0)).is_some(), "{before}: the plugin is there");
    }
    closes(&old);
}

/// v2730 (card t_a80782ed): USAGE.md, "Synth, effect and chain windows": all
/// kinds open together, then a JACK restart, hidden tracks and a project load.
#[test]
fn v2730_usage_says_what_closes_a_window() {
    use super::tests::frame_keys;
    let usage = include_str!("../../docs/USAGE.md");
    let (_, s) = usage.split_once("\n#### Synth, effect and chain windows\n").expect("section");
    let s = s.split_once("\n**Custom themes**").expect("next topic").0.split_whitespace().collect::<Vec<_>>().join(" ");
    for claim in [
        "Any number of these can be open at once",
        "Loading a project replaces the tracks with their instruments and effects, so all these windows close. \
         If you untick **Effects setup** when you import it, your effects and their windows stay.",
        "Lowering **tracks:** in Settings only hides tracks. It closes their synth, **PARAMETERS** and chain windows. \
         Effect editors and plugins' own windows stay.",
        "If the JACK server restarts, instrument plugins load again and their own windows close.",
    ] {
        assert!(s.contains(claim), "USAGE.md lost: {claim}");
    }
    assert_eq!(usage.matches("(#synth-effect-and-chain-windows)").count(), 3, "links from synths, chains and editors");

    let mut rig = Rig::new("v2730");
    let ctx = rig.ctx.clone();
    let [effect, synth, again] = [("a.so", VstKind::V2, 101), ("b.vst3", VstKind::V3, 102), ("b.vst3", VstKind::V3, 103)]
        .map(|(file, kind, w)| rig.plugin(file, kind, w));
    rig.add_effect(1, &effect);
    rig.app.add_fx_script(1, "chorus");
    rig.bind_synth(1, &synth);
    rig.app.set_track_synth_stem(2, "piano");
    rig.app.vst_row_gui(1, 0);
    rig.app.toggle_synth_gui(1);
    rig.app.open_fx_editor(1, 1);
    let open_rest = |app: &mut App| {
        app.open_params_window(GuiTarget::Synth(1));
        app.open_params_window(GuiTarget::Chain(1, 0));
        app.open_synth_window(2);
        app.open_chain_window(1);
    };
    open_rest(&mut rig.app);
    // (plugins' own, effect editors, PARAMETERS, synths, chains)
    let count = |rig: &mut Rig| {
        for _ in 0..3 {
            frame_keys(&mut rig.app, &ctx, vec![]);
        }
        let own = rig.open().len();
        let a = &rig.app;
        (own, a.fx_editors.len(), a.params_wins.len(), a.synth_wins.len(), a.chain_wins.len())
    };
    assert_eq!(count(&mut rig), (2, 1, 2, 1, 1), "all open at once");

    // The server is back: the instrument loads again.
    rig.app.handle_evt(Evt::Ready { client_name: "slooper".into(), sample_rate: 48_000 });
    let (load, rx) = std::sync::mpsc::channel();
    let stem = rig.app.track_synth[1].clone().unwrap();
    rig.app.vst_synth_open[1] = Some((stem, rx, false));
    assert_eq!(count(&mut rig), (1, 1, 2, 1, 1), "its own window closes, no other");
    load.send(Ok(again.clone())).unwrap();
    assert_eq!(count(&mut rig), (1, 1, 2, 1, 1), "and stays closed");
    rig.app.toggle_synth_gui(1);
    assert_eq!(count(&mut rig), (2, 1, 2, 1, 1), "the GUI button reopens it");

    let tracks = std::mem::replace(&mut rig.app.n_tracks, 1);
    assert_eq!(count(&mut rig), (2, 1, 0, 0, 0), "tracks hidden");
    rig.app.n_tracks = tracks;
    open_rest(&mut rig.app);
    assert_eq!(count(&mut rig), (2, 1, 2, 1, 1), "shown again");

    // A project with the same tracks, instruments and effects.
    let (dir, project) = (rig.dir.clone(), rig.app.build_project("v2730".into()));
    rig.app.apply_load(&dir, &project, &LoadSel { fx: false, ..LoadSel::all() });
    assert_eq!(count(&mut rig), (1, 1, 1, 0, 1), "without its effects: the windows of the effects stay");
    rig.app.apply_load(&dir, &project, &LoadSel::all());
    assert_eq!(count(&mut rig), (0, 0, 0, 0, 0), "a whole project");
}
