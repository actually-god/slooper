// v1313 (card t_d3d38369): live MIDI plays EVERY selected track.
// Included at the end of `audio::tests` (engine internals are private).

/// A plugin instrument that logs its MIDI and sounds at level 1 while any
/// key is down.
#[derive(Default)]
struct V1313Synth {
    got: std::sync::Mutex<Vec<[u8; 3]>>,
    held: std::sync::Mutex<std::collections::BTreeSet<u8>>,
    panics: std::sync::atomic::AtomicUsize,
}

impl V1313Synth {
    /// Everything received since the last call.
    fn take(&self) -> Vec<[u8; 3]> {
        std::mem::take(&mut *self.got.lock().unwrap())
    }
}

impl crate::vsthost::StageEntry for V1313Synth {
    fn name(&self) -> &str {
        "v1313-synth"
    }
    fn path(&self) -> &std::path::Path {
        std::path::Path::new("/")
    }
    fn spec(&self) -> &(std::path::PathBuf, crate::vsthost::VstKind) {
        static S: std::sync::OnceLock<(std::path::PathBuf, crate::vsthost::VstKind)> =
            std::sync::OnceLock::new();
        S.get_or_init(|| (std::path::PathBuf::from("/"), crate::vsthost::VstKind::V2))
    }
    fn kind(&self) -> crate::vsthost::VstKind {
        crate::vsthost::VstKind::V2
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn descs(&self) -> &[crate::vsthost::VstParamDesc] {
        &[]
    }
    fn params(&self) -> &std::sync::Arc<crate::vsthost::VstParams> {
        static P: std::sync::OnceLock<std::sync::Arc<crate::vsthost::VstParams>> =
            std::sync::OnceLock::new();
        P.get_or_init(|| crate::vsthost::VstParams::new(&[]))
    }
    fn has_editor(&self) -> bool {
        false
    }
    fn set_param(&self, _i: usize, _v: f32) {}
    fn set_param_rt(&self, _i: usize, _v: f32) {}
    fn process(&self, _i: &[f32], o: &mut [f32]) {
        let level = if self.held.lock().unwrap().is_empty() {
            0.0
        } else {
            1.0
        };
        o.fill(level);
    }
    fn process_with_midi(&self, i: &[f32], o: &mut [f32], events: &[(usize, [u8; 3])]) {
        for &(_, m) in events {
            self.got.lock().unwrap().push(m);
            let mut held = self.held.lock().unwrap();
            match m[0] & 0xF0 {
                0x90 if m[2] > 0 => {
                    held.insert(m[1]);
                }
                0x90 | 0x80 => {
                    held.remove(&m[1]);
                }
                _ => {}
            }
        }
        self.process(i, o);
    }
    fn all_notes_off(&self) {
        self.panics.fetch_add(1, Ordering::Relaxed);
        self.held.lock().unwrap().clear();
    }
    fn flush(&self) {}
    fn midi_drops(&self) -> u64 {
        0
    }
}

const V1313_ON: [u8; 3] = [0x90, 60, 100];
const V1313_OFF: [u8; 3] = [0x80, 60, 0];

/// Tracks 0, 1, 2 and 100 (high mask word), each with its own instrument.
struct V1313Rig {
    e: Arc<Engine>,
    p: Proc,
    io: V1306Io,
    synth: [Arc<V1313Synth>; 4],
}

const V1313_TRACKS: [usize; 4] = [0, 1, 2, 100];

fn v1313_rig() -> V1313Rig {
    let e = v1306_engine();
    e.set_monitor_on(false);
    let synth: [Arc<V1313Synth>; 4] = Default::default();
    for (s, t) in synth.iter().zip(V1313_TRACKS) {
        e.set_track_synth(t, Some(Arc::new(SynthHandle::Vst(s.clone()))));
    }
    let p = v1306_proc(&e);
    let io = v1306_io();
    V1313Rig { e, p, io, synth }
}

impl V1313Rig {
    fn select(&self, ts: &[usize]) {
        self.e.set_selection(ts[0], v1306_set(ts));
    }
    fn run(&mut self, msgs: &[[u8; 3]]) {
        let mut evs: Vec<(u32, Vec<u8>)> = msgs.iter().map(|m| (0, m.to_vec())).collect();
        self.p.process_block(v1306_n(), &mut evs, &self.io);
    }
    /// What each instrument received since the last call.
    fn take(&self) -> [Vec<[u8; 3]>; 4] {
        std::array::from_fn(|i| self.synth[i].take())
    }
    /// Level settled: exactly tracks `ts` reach the outputs.
    fn assert_sounding(&mut self, ts: &[usize], what: &str) {
        self.run(&[]);
        self.run(&[]);
        v1306_assert_level(&self.io, v1306_expect(&self.e, ts), what);
    }
    fn assert_no_key_counted(&self) {
        assert_eq!(self.p.live_notes, [0; MAX_LOOPS], "held-key counts leak");
    }
}

#[test]
fn v1313_live_note_sounds_on_every_selected_instrument() {
    let mut r = v1313_rig();
    r.select(&[0, 2, 100]);
    r.run(&[V1313_ON]);
    let on = vec![V1313_ON];
    assert_eq!(r.take(), [on.clone(), vec![], on.clone(), on]);
    r.assert_sounding(&[0, 2, 100], "key down");
    r.run(&[V1313_OFF]);
    let off = vec![V1313_OFF];
    assert_eq!(r.take(), [off.clone(), vec![], off.clone(), off]);
    r.assert_sounding(&[], "key up");
    r.assert_no_key_counted();
}

#[test]
fn v1313_release_follows_the_note_after_the_selection_changes() {
    let mut r = v1313_rig();
    r.select(&[0, 1]);
    r.run(&[V1313_ON]);
    r.take();
    r.select(&[2]);
    r.assert_sounding(&[0, 1], "a held key keeps ringing where it started");
    r.run(&[V1313_OFF]);
    let off = vec![V1313_OFF];
    assert_eq!(r.take(), [off.clone(), off, vec![], vec![]]);
    r.assert_sounding(&[], "no hung note");
    r.assert_no_key_counted();
    r.run(&[V1313_ON]);
    assert_eq!(r.take(), [vec![], vec![], vec![V1313_ON], vec![]]);
}

#[test]
fn v1313_one_release_ends_a_key_struck_again_after_reselecting() {
    let mut r = v1313_rig();
    r.select(&[0]);
    r.run(&[V1313_ON]);
    r.select(&[1]);
    r.run(&[V1313_ON]);
    r.take();
    // Note-on with velocity 0 is a release too.
    r.run(&[[0x90, 60, 0]]);
    let off = vec![V1313_OFF];
    assert_eq!(r.take(), [off.clone(), off, vec![], vec![]]);
    r.assert_sounding(&[], "both released");
    r.assert_no_key_counted();
}

#[test]
fn v1313_armed_unselected_track_still_receives() {
    let mut r = v1313_rig();
    r.select(&[0]);
    r.e.set_midi_rec_arm(100, true);
    r.run(&[V1313_ON]);
    let on = vec![V1313_ON];
    assert_eq!(r.take(), [on.clone(), vec![], vec![], on]);
    r.e.set_midi_rec_arm(100, false);
    r.run(&[V1313_OFF]);
    let off = vec![V1313_OFF];
    assert_eq!(r.take(), [off.clone(), vec![], vec![], off]);
    r.assert_no_key_counted();
}

/// Pedal, wheel and pressure come back to rest on the tracks they moved.
#[test]
fn v1313_controller_releases_follow_after_the_selection_changes() {
    for (engage, rest) in [
        ([0xB0, 64, 127], [0xB0, 64, 0]),
        ([0xB0, 66, 127], [0xB0, 66, 0]),
        ([0xE0, 0, 100], [0xE0, 0, 64]),
        ([0xD0, 90, 0], [0xD0, 0, 0]),
    ] {
        let mut r = v1313_rig();
        r.e.set_mpe(true);
        r.select(&[0, 1]);
        r.run(&[engage]);
        r.take();
        r.select(&[2]);
        r.run(&[rest]);
        let got = r.take();
        for i in [0, 1, 2] {
            assert_eq!(got[i].len(), 1, "{rest:?} on instrument {i}: {got:?}");
        }
        assert!(got[3].is_empty(), "{rest:?}: {got:?}");
        // Once at rest, the old tracks hear no more of it.
        r.run(&[rest]);
        let got = r.take();
        assert!(got[0].is_empty() && got[1].is_empty(), "{rest:?}: {got:?}");
        assert_eq!(got[2].len(), 1, "{rest:?}: {got:?}");
    }
}

#[test]
fn v1313_poly_pressure_follows_its_key() {
    let mut r = v1313_rig();
    r.e.set_mpe(true);
    r.select(&[0]);
    r.run(&[V1313_ON]);
    r.take();
    r.select(&[2]);
    r.run(&[[0xA0, 60, 80]]);
    let got = r.take();
    assert_eq!(got[0].len(), 1, "{got:?}");
    assert!(got[2].is_empty(), "{got:?}");
}

/// Selected tracks sharing ONE instance play it once, not once per track.
#[test]
fn v1313_shared_instrument_gets_each_message_once() {
    let mut r = v1313_rig();
    let shared = r.synth[0].clone();
    r.e
        .set_track_synth(1, Some(Arc::new(SynthHandle::Vst(shared))));
    r.e.set_track_synth(0, r.e.synths()[1].clone());
    r.select(&[0, 1]);
    r.run(&[V1313_ON]);
    r.run(&[V1313_OFF]);
    assert_eq!(r.take()[0], vec![V1313_ON, V1313_OFF]);
    r.assert_no_key_counted();
}
