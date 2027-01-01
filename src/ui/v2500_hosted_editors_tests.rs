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

    /// The audio server comes back, and with it the instrument of track `t`
    /// once the returned channel says so.
    fn restart(&mut self, sample_rate: u32, t: usize) -> Loader {
        self.app.handle_evt(Evt::Ready { client_name: "slooper".into(), sample_rate });
        let (tx, rx) = std::sync::mpsc::channel();
        self.app.vst_synth_open[t].as_mut().expect("the instrument loads again").1 = rx;
        tx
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
        "Lowering **tracks:** in Settings only hides tracks. All their windows close; their instruments and effects \
         keep their settings. MASTER's windows stay.",
        "If the JACK server restarts, instrument plugins load again. Their own windows close while they load and then \
         open again. One you had closed stays closed.",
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
    let load = rig.restart(48_000, 1);
    assert_eq!(count(&mut rig), (1, 1, 2, 1, 1), "its own window closes, no other");
    load.send(Ok(again.clone())).unwrap();
    assert_eq!(count(&mut rig), (2, 1, 2, 1, 1), "and opens again");
    assert!(again.is_open() && !synth.is_open(), "on the new instance");

    let tracks = std::mem::replace(&mut rig.app.n_tracks, 1);
    assert_eq!(count(&mut rig), (0, 0, 0, 0, 0), "tracks hidden");
    assert!(!effect.is_open() && !again.is_open());
    rig.app.n_tracks = tracks;
    assert_eq!(count(&mut rig), (0, 0, 0, 0, 0), "nothing opens by itself");
    rig.app.vst_row_gui(1, 0);
    rig.app.toggle_synth_gui(1);
    rig.app.open_fx_editor(1, 1);
    open_rest(&mut rig.app);
    assert_eq!(count(&mut rig), (2, 1, 2, 1, 1), "shown again");

    // A project with the same tracks, instruments and effects.
    let (dir, project) = (rig.dir.clone(), rig.app.build_project("v2730".into()));
    rig.app.apply_load(&dir, &project, &LoadSel { fx: false, ..LoadSel::all() });
    assert_eq!(count(&mut rig), (1, 1, 1, 0, 1), "without its effects: the windows of the effects stay");
    rig.app.apply_load(&dir, &project, &LoadSel::all());
    assert_eq!(count(&mut rig), (0, 0, 0, 0, 0), "a whole project");
}

/// v2780 (card t_e6cfd1b4): an instrument's own window that was open when the
/// audio server restarted opens again on the new instance, whatever the format.
/// One the user closed stays closed, even if it closed a moment before.
#[test]
fn v2780_instrument_windows_come_back_after_a_restart() {
    let mut rig = Rig::new("v2780");
    let kinds = [("a.so", VstKind::V2), ("b.vst3", VstKind::V3), ("c.clap", VstKind::Clap)];
    for (t, (file, kind)) in kinds.into_iter().enumerate() {
        let w = 100 * (t as i32 + 1);
        let [old, new, newer, last] = [w, w + 1, w + 2, w + 3].map(|w| rig.plugin(file, kind, w));
        rig.bind_synth(t, &old);
        rig.app.toggle_synth_gui(t);
        assert_eq!(rig.open(), [(t, None, w)], "{}", rig.app.status);

        let load = rig.restart(44_100, t);
        assert!(rig.open().is_empty(), "{file}: closed while it loads");
        assert!(!old.is_open());
        load.send(Ok(new.clone())).unwrap();
        assert_eq!(rig.open(), [(t, None, w + 1)], "{file}: {}", rig.app.status);

        // The server goes again before the plugin is back.
        let _loading = rig.restart(48_000, t);
        assert!(rig.open().is_empty());
        rig.restart(44_100, t).send(Ok(newer.clone())).unwrap();
        assert_eq!(rig.open(), [(t, None, w + 2)], "{file}, twice: {}", rig.app.status);

        // The user closes it; the restart comes before the next frame.
        rig.app.toggle_synth_gui(t);
        rig.restart(48_000, t).send(Ok(last.clone())).unwrap();
        assert!(rig.open().is_empty(), "{file}: {:?}", rig.open());
        rig.restart(44_100, t).send(Ok(last.clone())).unwrap();
        assert!(rig.open().is_empty(), "{file}: {:?}", rig.open());
        rig.app.set_track_synth_stem(t, "");
    }
}

/// A window still on its way opens too: its plugin was loading, or its first
/// window check was running and ends before or after the plugin is back.
#[test]
fn v2780_a_window_on_its_way_survives_a_restart() {
    for check_first in [None, Some(true), Some(false)] {
        let mut rig = Rig::new("v2780way");
        let [old, new] = [101, 102].map(|w| rig.plugin("a.so", VstKind::V2, w));
        rig.bind_synth(0, &old);
        let mut check = None;
        if check_first.is_some() {
            check = Some(rig.checking(0, 0, &old));
            rig.app.editor_probes[0].0 = GuiTarget::Synth(0);
        } else {
            let stem = rig.app.track_synth[0].clone().unwrap();
            rig.app.set_track_synth_stem(0, &stem); // the user picks it
        }
        let load = rig.restart(44_100, 0);
        if check_first == Some(true) {
            check.take().unwrap().send(EditorProbe::Safe).unwrap();
            assert!(rig.open().is_empty(), "nothing opens before the plugin is there");
        }
        load.send(Ok(new.clone())).unwrap();
        rig.frames();
        if let Some(check) = check {
            assert!(rig.open().is_empty(), "nothing opens before the check is done");
            check.send(EditorProbe::Safe).unwrap();
        }
        assert_eq!(rig.open(), [(0, None, 102)], "{check_first:?}: {}", rig.app.status);
        assert!(!old.is_open());
    }
}

/// Only the restart brings a window back: not a load that fails, nor a project
/// or another instrument that arrives before the plugin does.
#[test]
fn v2780_nothing_else_reopens_the_window() {
    let mut rig = Rig::new("v2780not");
    let [old, new] = [101, 102].map(|w| rig.plugin("a.so", VstKind::V2, w));
    for case in ["broken", "project", "other"] {
        rig.bind_synth(0, &old);
        rig.app.vst_synth_open[0] = None;
        rig.app.toggle_synth_gui(0);
        assert_eq!(rig.open(), [(0, None, 101)], "{case}: {}", rig.app.status);
        let project = rig.app.build_project("v2780".into());
        let load = rig.restart(44_100, 0);
        match case {
            "broken" => load.send(Err("broken".into())).unwrap(),
            "project" => {
                let dir = rig.dir.clone();
                rig.app.apply_load(&dir, &project, &LoadSel::all());
                let (tx, rx) = std::sync::mpsc::channel();
                rig.app.vst_synth_open[0].as_mut().expect("the project loads it").1 = rx;
                tx.send(Ok(new.clone())).unwrap();
            }
            _ => rig.app.set_track_synth_stem(0, "piano"),
        }
        assert!(rig.open().is_empty(), "{case}: {:?} {}", rig.open(), rig.app.status);
    }
}

/// With a real plugin and window: the new window is up on the new instance, and
/// a change the plugin never reported is not lost.
#[cfg(unix)]
#[test]
#[ignore = "slow-tier: loads VST3 fixture and waits for X11 editor windows"]
fn v2780_a_real_window_comes_back_with_its_patch() {
    if !crate::vstedit::x11_available() {
        eprintln!("skip: needs X11 (use xvfb-run locally)");
        return;
    }
    let mut rig = Rig::new("v2780real");
    let path = rig.dir.join("silent-vst3.so"); // a private copy has its own globals
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v1590/silent-vst3.so");
    std::fs::copy(fixture, &path).unwrap();
    let lib = std::mem::ManuallyDrop::new(unsafe { libloading::Library::new(&path) }.unwrap());
    let set_bank = unsafe { lib.get::<unsafe extern "C" fn(i32)>(b"FixtureSilentBank") }.unwrap();
    let wait = |rig: &mut Rig, what: &str, done: &dyn Fn(&App) -> bool| {
        let end = Instant::now() + Duration::from_secs(20);
        while !done(&rig.app) {
            assert!(Instant::now() < end, "{what}: {}", rig.app.status);
            rig.frames();
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let up = |a: &App| a.vst_editors.get(&0).is_some_and(|w| w.painted() && !w.is_closed());
    rig.app.set_track_synth_stem_opt(0, &vst_synth_encode(VstKind::V3, &path.to_string_lossy(), None), false);
    wait(&mut rig, "load", &|a| a.target_entry(GuiTarget::Synth(0)).is_some());
    let old = rig.app.target_entry(GuiTarget::Synth(0)).unwrap();
    let mtime = App::plugin_mtime(&path.to_string_lossy()).unwrap();
    rig.app.editor_probe.insert(App::entry_probe_key(&*old), (mtime, true));
    rig.app.toggle_synth_gui(0);
    wait(&mut rig, "open", &up);
    let xid = rig.app.vst_editors[&0].xid();
    unsafe { set_bank(7) };

    rig.app.handle_evt(Evt::Ready { client_name: "slooper".into(), sample_rate: 44_100 });
    unsafe { set_bank(3) }; // what a plugin without its saved patch would hold
    // Before the new one is up: X gives it the id of the old one again.
    wait(&mut rig, "the old window goes", &|_| crate::vstedit::container_is_viewable(xid) != Some(true));
    wait(&mut rig, "back", &up);
    eprintln!("v2780 ids: old {xid:#x} new {:#x}", rig.app.vst_editors[&0].xid());
    let new = rig.app.target_entry(GuiTarget::Synth(0)).unwrap();
    assert!(!Arc::ptr_eq(&old, &new), "a new instance");
    let rt = new.as_any().downcast_ref::<crate::vsthost::RtStageEntry>().unwrap();
    assert_eq!(rt.save_state().unwrap()[28..32], 7i32.to_le_bytes(), "with the patch of the old one");
}

/// v2820 (card t_7a2e0804): type a track count in Settings. The new count holds
/// once the field is left, not after each digit.
#[test]
fn v2820_fewer_tracks_in_settings_close_every_window_of_the_hidden_ones() {
    use super::tests::{click_pt, frame_keys, v135_frame_texts};
    let mut rig = Rig::new("v2820");
    let ctx = rig.ctx.clone();
    rig.app.show_rack = false;
    rig.app.show_mixer = false;
    let plugins: Vec<_> = (0..3)
        .map(|t| {
            let [effect, synth] = [("a.so", VstKind::V2, 0), ("b.clap", VstKind::Clap, 1)]
                .map(|(file, kind, n)| rig.plugin(file, kind, 100 + 10 * t as i32 + n));
            rig.add_effect(t, &effect);
            rig.app.add_fx_script(t, "chorus");
            rig.bind_synth(t, &synth);
            rig.app.vst_row_gui(t, 0);
            rig.app.toggle_synth_gui(t);
            rig.app.open_fx_editor(t, 1);
            rig.app.open_params_window(GuiTarget::Synth(t));
            rig.app.open_params_window(GuiTarget::Chain(t, 0));
            rig.app.open_chain_window(t);
            [effect, synth]
        })
        .collect();
    for t in [3, 4] {
        rig.app.set_track_synth_stem(t, "piano");
        rig.app.open_synth_window(t);
    }
    rig.app.add_fx_script(FX_MASTER, "chorus");
    rig.app.open_fx_editor(FX_MASTER, 0);
    rig.app.open_chain_window(FX_MASTER);
    // Tracks of the open windows: plugins' own, effect editors, PARAMETERS,
    // synths, chains.
    let open = |rig: &mut Rig| -> [Vec<usize>; 5] {
        for _ in 0..3 {
            frame_keys(&mut rig.app, &ctx, vec![]);
        }
        let own = rig.open().into_iter().map(|w| w.0).collect();
        let a = &rig.app;
        let editors = a.fx_editors.iter().map(|e| e.loop_i).collect();
        let params = a.params_wins.iter().map(|w| w.target.track()).collect();
        [own, editors, params, a.synth_tracks(), a.chain_tracks()].map(|mut v: Vec<usize>| {
            v.sort_unstable();
            v
        })
    };
    let m = FX_MASTER;
    let all = [vec![0, 0, 1, 1, 2, 2], vec![0, 1, 2, m], vec![0, 0, 1, 1, 2, 2], vec![3, 4], vec![0, 1, 2, m]];
    assert_eq!(open(&mut rig), all);
    // Off the Settings panel, on the left.
    for i in 4..win_count(&rig.app) {
        let to = [800.0, 80.0, 500.0, 500.0];
        *win_rect_mut(&mut rig.app, i) = to;
        rig.app.request_float_rect(i, to);
    }

    let key = |key, modifiers| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, -3.0),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
    };
    super::tests::dock_settings(&mut rig.app);
    // The number next to "tracks:".
    let field = |rig: &mut Rig| {
        for _ in 0..200 {
            let texts = v135_frame_texts(&mut rig.app, &ctx, vec![]);
            let label = texts.iter().find(|(t, p)| t == "tracks:" && (120.0..700.0).contains(&p.y)).map(|(_, p)| *p);
            if let Some(l) = label {
                let number = rig.app.n_tracks.to_string();
                let same_row = |p: &egui::Pos2| (p.y - l.y).abs() < 8.0 && p.x > l.x;
                return texts.iter().find(|(t, p)| *t == number && same_row(p)).expect("the count").1;
            }
            let over = egui::Event::PointerMoved(egui::pos2(100.0, 500.0));
            frame_keys(&mut rig.app, &ctx, vec![over, wheel.clone()]);
        }
        panic!("no tracks: field")
    };
    let type_count = |rig: &mut Rig, digits: &str| {
        let at = field(rig);
        click_pt(&mut rig.app, &ctx, at);
        frame_keys(&mut rig.app, &ctx, vec![key(egui::Key::Home, egui::Modifiers::NONE)]);
        frame_keys(&mut rig.app, &ctx, vec![key(egui::Key::End, egui::Modifiers::SHIFT)]);
        for c in digits.chars() {
            frame_keys(&mut rig.app, &ctx, vec![egui::Event::Text(c.to_string())]);
        }
    };
    let enter = |rig: &mut Rig| frame_keys(&mut rig.app, &ctx, vec![key(egui::Key::Enter, egui::Modifiers::NONE)]);

    // On the way to 12 the field reads 1.
    assert_eq!(rig.app.n_tracks, 16);
    type_count(&mut rig, "12");
    assert_eq!(open(&mut rig), all, "while typing");
    enter(&mut rig);
    assert_eq!((rig.app.n_tracks, open(&mut rig)), (12, all.clone()));

    type_count(&mut rig, "4");
    enter(&mut rig);
    let four = [all[0].clone(), all[1].clone(), all[2].clone(), vec![3], all[4].clone()];
    assert_eq!((rig.app.n_tracks, open(&mut rig)), (4, four));
    type_count(&mut rig, "1");
    enter(&mut rig);
    let one = [vec![0, 0], vec![0, m], vec![0, 0], vec![], vec![0, m]];
    assert_eq!((rig.app.n_tracks, open(&mut rig)), (1, one.clone()));
    // Hidden, not removed.
    for (t, pair) in plugins.iter().enumerate() {
        for (target, e) in [GuiTarget::Chain(t, 0), GuiTarget::Synth(t)].into_iter().zip(pair) {
            assert_eq!(e.is_open(), t == 0, "window {}", e.width);
            let here = rig.app.target_entry(target).expect("the plugin stays");
            assert!(std::ptr::addr_eq(Arc::as_ptr(&here), Arc::as_ptr(e)), "{}: the same instance", e.width);
        }
    }
    type_count(&mut rig, "16");
    enter(&mut rig);
    assert_eq!((rig.app.n_tracks, open(&mut rig)), (16, one), "nothing opens by itself");
}

/// A window still on its way to a track that gets hidden does not open: its
/// plugin was loading, or its first window check was running.
#[test]
fn v2820_no_window_arrives_on_a_hidden_track() {
    type Verdict = fn() -> EditorProbe;
    let banned: Verdict = || EditorProbe::Banned { why: "crashed".into(), persist: false };
    let verdicts: [(&str, Option<Verdict>); 4] = [
        ("loading", None),
        ("safe", Some(|| EditorProbe::Safe)),
        ("unchecked", Some(|| EditorProbe::Skip)),
        ("banned", Some(banned)),
    ];
    for (case, verdict) in verdicts {
        let mut rig = Rig::new("v2820way");
        let [effect, synth] = [("a.so", 101), ("b.so", 102)].map(|(file, w)| rig.plugin(file, VstKind::V2, w));
        if let Some(verdict) = verdict {
            rig.add_effect(1, &effect);
            rig.bind_synth(1, &synth);
            let checks = [rig.checking(1, 0, &effect), rig.checking(1, 0, &synth)];
            rig.app.editor_probes[1].0 = GuiTarget::Synth(1);
            rig.app.n_tracks = 1;
            for check in checks {
                check.send(verdict()).unwrap();
            }
        } else {
            let effect_load = rig.pick_effect(1, &effect);
            let stem = vst_synth_encode(VstKind::V2, &synth.spec.0.to_string_lossy(), None);
            rig.app.set_track_synth_stem(1, &stem);
            let (synth_load, rx) = std::sync::mpsc::channel();
            rig.app.vst_synth_open[1].as_mut().expect("it loads").1 = rx;
            rig.app.n_tracks = 1;
            effect_load.send(Ok(effect.clone())).unwrap();
            synth_load.send(Ok(synth.clone())).unwrap();
        }
        assert!(rig.open().is_empty(), "{case}: {:?}", rig.open());
        for e in [&effect, &synth] {
            assert!(e.closed.lock().unwrap().is_none(), "{case}: window {} was up for a moment", e.width);
        }
        assert!(rig.app.params_wins.is_empty(), "{case}");
        assert!(rig.app.vst_pending_gui.is_empty() && rig.app.editor_probes.is_empty(), "{case}");
        for target in [GuiTarget::Chain(1, 0), GuiTarget::Synth(1)] {
            assert!(rig.app.target_entry(target).is_some(), "{case}: the plugin is there");
        }
    }
}

/// With a real plugin: a change it never reported is kept when its window
/// closes with its track, for an instrument and for an effect.
#[cfg(unix)]
#[test]
#[ignore = "slow-tier: loads VST3 fixture and waits for X11 editor windows"]
fn v2820_a_hidden_plugin_keeps_its_patch() {
    if !crate::vstedit::x11_available() {
        eprintln!("skip: needs X11 (use xvfb-run locally)");
        return;
    }
    let mut rig = Rig::new("v2820real");
    let path = rig.dir.join("silent-vst3.so"); // a private copy has its own globals
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v1590/silent-vst3.so");
    std::fs::copy(fixture, &path).unwrap();
    let lib = std::mem::ManuallyDrop::new(unsafe { libloading::Library::new(&path) }.unwrap());
    let set_bank = unsafe { lib.get::<unsafe extern "C" fn(i32)>(b"FixtureSilentBank") }.unwrap();
    let load = || crate::vsthost::open_pid(&path, VstKind::V3, None, 48_000, None, None).unwrap().entry;
    let (synth, effect) = (load(), load());
    let file = path.to_string_lossy().into_owned();
    rig.app.track_synth[1] = Some(vst_synth_encode(VstKind::V3, &file, None));
    rig.app.track_synth_inst[1] = Some(Arc::new(SynthHandle::Vst(synth.clone())));
    rig.app.fx_rows[1].push(ChainRow::Vst {
        bypass: false,
        sc_srcs: 0,
        path: file,
        kind: VstKind::V3,
        plugin_id: None,
        name: "silent".into(),
        params: Vec::new(),
        entry: Some(effect.clone()),
        state: None,
        open_rx: None,
        program: None,
    });
    rig.app.rebuild_fx(1);
    rig.app.open_plugin_gui_now(GuiTarget::Synth(1), &synth);
    rig.app.open_plugin_gui_now(GuiTarget::Chain(1, 0), &effect);
    let end = Instant::now() + Duration::from_secs(20);
    let up = |w: Option<&EditorWindow>| w.is_some_and(|w| w.painted() && !w.is_closed());
    while !(up(rig.app.vst_editors.get(&1)) && up(rig.app.fx_vst_editors.get(&(1, 0)))) {
        assert!(Instant::now() < end, "both windows open: {}", rig.app.status);
        rig.frames();
        std::thread::sleep(Duration::from_millis(10));
    }
    let xids = [rig.app.vst_editors[&1].xid(), rig.app.fx_vst_editors[&(1, 0)].xid()];
    unsafe { set_bank(7) };
    rig.app.n_tracks = 1;
    rig.frames();
    assert!(rig.app.vst_editors.is_empty() && rig.app.fx_vst_editors.is_empty());
    for xid in xids {
        assert_ne!(crate::vstedit::container_is_viewable(xid), Some(true), "the window is gone");
    }
    let bank = |state: Option<&Vec<u8>>| state.map(|s| i32::from_le_bytes(s[28..32].try_into().unwrap()));
    assert_eq!(bank(rig.app.track_synth_state[1].as_ref()), Some(7), "instrument");
    let ChainRow::Vst { state, .. } = &rig.app.fx_rows[1][0] else { panic!("the effect stays") };
    assert_eq!(bank(state.as_ref()), Some(7), "effect");
}
