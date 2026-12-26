// v1580 (card t_1627cb0a): a plugin nobody references any more is destroyed
// on the vst2-gui thread. The fixture records which thread terminated it.

type Count = unsafe extern "C" fn() -> i32;
type Thread = unsafe extern "C" fn() -> u64;

struct V1580 {
    path: PathBuf,
    lib: &'static libloading::Library,
}

impl V1580 {
    /// A private copy, so every test has its own counters.
    fn new(tag: &str) -> Self {
        let file = if cfg!(windows) { "v1580-vst3.dll" } else { "v1580-vst3.so" };
        let dir = std::env::temp_dir().join(format!("slooper-v1580-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("fixture dir");
        let path = dir.join(file);
        std::fs::copy(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests")
                .join("fixtures")
                .join("v1580")
                .join(file),
            &path,
        )
        .expect("v1580 fixture (scripts/porting/v66_build_fixtures.sh)");
        let lib = unsafe { libloading::Library::new(&path) }.expect("dlopen");
        Self { path, lib: Box::leak(Box::new(lib)) }
    }

    fn open(&self) -> Arc<dyn StageEntry> {
        open(&self.path, VstKind::V3, 48_000, None).expect("fixture opens").entry
    }

    fn count(&self, name: &str) -> i32 {
        unsafe { self.lib.get::<Count>(name.as_bytes()).expect("export")() }
    }

    fn slow_teardown(&self, ms: i32) {
        type Set = unsafe extern "C" fn(i32);
        unsafe { self.lib.get::<Set>(b"FixtureSetTeardownDelay").expect("export")(ms) }
    }

    /// Wait for teardown number `n` and check who ran it.
    fn assert_destroyed_by_plugin_thread(&self, n: i32) {
        let t0 = std::time::Instant::now();
        while self.count("FixtureTeardownsDone") < n && t0.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(self.count("FixtureTeardownsDone"), n, "the plugin was never destroyed");
        let lib = self.lib;
        let thread_id = move || unsafe { lib.get::<Thread>(b"FixtureThreadId").expect("export")() };
        let ran_on = unsafe { self.lib.get::<Thread>(b"FixtureTeardownThread").expect("export")() };
        assert_eq!(ran_on, on_gui_thread(thread_id).unwrap(), "destroyed off the vst2-gui thread");
    }
}

fn v1580_level(e: &Arc<dyn StageEntry>) -> f32 {
    let mut out = [0.0f32; VST_BLOCK];
    for _ in 0..4 {
        e.process(&[0.0; VST_BLOCK], &mut out);
    }
    out[VST_BLOCK - 1]
}

/// The dropping thread neither runs nor waits for the destructor, and a
/// second instance of the same plugin plays on.
#[test]
fn v1580_dropping_a_vst3_destroys_it_on_the_plugin_thread() {
    let fx = V1580::new("drop");
    let (gone, stays) = (fx.open(), fx.open());
    assert_eq!(v1580_level(&stays), 0.25, "fixture sounds");
    fx.slow_teardown(1500);
    let t0 = std::time::Instant::now();
    let allocs = crate::testing_alloc::allocs_during(move || drop(gone));
    let took = t0.elapsed();
    assert!(took.as_millis() < 750, "the drop waited for the destructor: {took:?}");
    assert_eq!(allocs, 0, "the last reference can die on the audio thread");
    assert_eq!(v1580_level(&stays), 0.25, "plays while the other is being destroyed");
    fx.assert_destroyed_by_plugin_thread(1);
    fx.slow_teardown(0);
    assert_eq!(v1580_level(&stays), 0.25, "plays after the other is gone");
    assert_eq!(fx.count("FixtureModuleExits"), 0, "a loaded module is never exited");

    // Offline renders drop their private copies on their own thread.
    let copy = fx.open();
    std::thread::spawn(move || drop(copy)).join().unwrap();
    fx.assert_destroyed_by_plugin_thread(2);
    assert_eq!(v1580_level(&fx.open()), 0.25, "the plugin opens again");
}

/// Both ways a plugin leaves a track: an effect goes through the engine's
/// held list, an instrument's last reference dies in the audio callback.
#[test]
fn v1580_plugins_removed_from_a_track_are_destroyed_on_the_plugin_thread() {
    use crate::audio::{FxSlot, SynthHandle, TrackFx};
    let fx = V1580::new("track");
    let engine = crate::audio::Engine::new();
    engine.set_track_fx(0, TrackFx { slots: Arc::new(vec![FxSlot::vst(fx.open())]) });
    engine.set_track_synth(1, Some(Arc::new(SynthHandle::Vst(fx.open()))));
    let mut block = crate::audio::test_synth_pump(&engine, 512);
    let mut events = Vec::new();
    block(&mut events);

    engine.set_track_fx(0, TrackFx::default());
    assert!(engine.drain_vst_held().is_empty(), "the audio thread still uses it");
    block(&mut events);
    let held = engine.drain_vst_held();
    assert_eq!(held.len(), 1);
    assert_eq!(fx.count("FixtureTeardownsBegun"), 0);
    drop(held);
    fx.assert_destroyed_by_plugin_thread(1);

    engine.set_track_synth(1, None);
    block(&mut events);
    fx.assert_destroyed_by_plugin_thread(2);
}

/// At quit a running destructor may finish, and no further one starts.
#[test]
fn v1580_quit_waits_for_a_running_destructor_and_starts_no_more() {
    let list: &'static Teardown = Box::leak(Box::new(Teardown {
        head: AtomicPtr::new(std::ptr::null_mut()),
        quitting: AtomicBool::new(false),
        busy: Mutex::new(()),
    }));
    let fx = V1580::new("quit");
    let core = |e: Arc<dyn StageEntry>| {
        // Take the core out of the entry: this test has its own list.
        let rt: &RtStageEntry = e.as_any().downcast_ref().unwrap();
        // SAFETY: the entry is forgotten, so the core has one owner.
        let core = unsafe { std::ptr::read(&*rt.core) };
        std::mem::forget(e);
        core
    };
    let (first, second, third) = (core(fx.open()), core(fx.open()), core(fx.open()));
    fx.slow_teardown(300);
    list.retire(second); // last in, first out: `first` goes first
    list.retire(first);
    post(|| list.reap());
    while fx.count("FixtureTeardownsBegun") == 0 {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    list.quit();
    assert_eq!(fx.count("FixtureTeardownsDone"), 1, "quit let the running one finish");
    list.retire(third);
    on_gui_thread(|| list.reap()).unwrap();
    assert_eq!(fx.count("FixtureTeardownsBegun"), 1, "nothing is destroyed after quit");
}
