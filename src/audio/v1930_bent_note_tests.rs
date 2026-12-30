// v1930 (card t_410c0abd): a bent note is rendered on a private plugin copy that
// never hears about the bend; the pitch comes from reading its audio at a varying
// speed.

use super::bent_note::BentNote;
use crate::midipat::{Cc, Poly, Press};

/// Plays the held key as a full-level sine times CC 7, `lat` samples late, with
/// a linear release. Records every message.
struct V1930Synth {
    lat: usize,
    release: usize,
    /// The sound of a note at some Hz, after some seconds.
    tone: fn(f64, f64) -> f64,
    state: std::sync::Mutex<V1930State>,
    /// v2550: every transport it was given.
    tps: std::sync::Mutex<Vec<crate::vsthost::HostTransport>>,
    /// v2550: can feed another track's instrument.
    emits: bool,
}
struct V1930State {
    now: usize,
    msgs: Vec<(usize, [u8; 3])>,
    level: f32,
    /// (key, start, note-off)
    note: Option<(u8, usize, Option<usize>)>,
    line: std::collections::VecDeque<f32>,
}

impl V1930Synth {
    fn new(lat: usize, release: usize) -> Self {
        let state = V1930State { now: 0, msgs: Vec::new(), level: 1.0, note: None, line: vec![0.0; lat].into() };
        let tone = |hz: f64, t: f64| (std::f64::consts::TAU * hz * t).sin();
        V1930Synth { lat, release, tone, state: state.into(), tps: Default::default(), emits: false }
    }
    /// Messages since the last call, timed from the note-on.
    fn heard(&self) -> Vec<(i64, [u8; 3])> {
        let msgs = std::mem::take(&mut self.state.lock().unwrap().msgs);
        let on = msgs.iter().find(|m| m.1[0] & 0xF0 == 0x90).expect("note-on").0 as i64;
        msgs.into_iter().map(|(at, m)| (at as i64 - on, m)).collect()
    }
}

impl crate::vsthost::StageEntry for V1930Synth {
    fn name(&self) -> &str {
        "v1930"
    }
    fn path(&self) -> &std::path::Path {
        std::path::Path::new("v1930")
    }
    fn spec(&self) -> &(std::path::PathBuf, crate::vsthost::VstKind) {
        unreachable!()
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
    fn params(&self) -> &Arc<crate::vsthost::VstParams> {
        static P: std::sync::OnceLock<Arc<crate::vsthost::VstParams>> = std::sync::OnceLock::new();
        P.get_or_init(|| crate::vsthost::VstParams::new(&[]))
    }
    fn has_editor(&self) -> bool {
        false
    }
    fn latency_samples(&self) -> u32 {
        self.lat as u32
    }
    fn set_transport(&self, t: &crate::vsthost::HostTransport) {
        self.tps.lock().unwrap().push(*t);
    }
    fn emits_notes(&self) -> bool {
        self.emits
    }
    fn set_param(&self, _: usize, _: f32) {}
    fn set_param_rt(&self, _: usize, _: f32) {}
    fn process(&self, _: &[f32], _: &mut [f32]) {}
    fn process_with_midi(&self, _: &[f32], out: &mut [f32], events: &[(usize, [u8; 3])]) {
        let s = &mut *self.state.lock().unwrap();
        for (i, o) in out.iter_mut().enumerate() {
            for &(_, m) in events.iter().filter(|e| e.0 == i) {
                s.msgs.push((s.now, m));
                match (m[0] & 0xF0, m[1]) {
                    (0x90, key) => {
                        assert!(s.note.is_none_or(|n| n.2.is_some()), "a held note is released first");
                        s.note = Some((key, s.now, None));
                    }
                    (0x80, _) => s.note = s.note.map(|n| (n.0, n.1, Some(s.now))),
                    (0xB0, 7) => s.level = m[2] as f32 / 127.0,
                    _ => {}
                }
            }
            let sound = s.note.map_or(0.0, |(key, from, off)| {
                let hz = 440.0 * ((key as f64 - 69.0) / 12.0).exp2();
                let env = match off {
                    Some(_) if self.release == 0 => 0.0,
                    Some(off) => (1.0 - (s.now - off) as f64 / self.release as f64).max(0.0),
                    None => 1.0,
                };
                (self.tone)(hz, (s.now - from) as f64 / 48_000.0) * env
            });
            s.line.push_back(sound as f32 * s.level);
            *o = s.line.pop_front().unwrap();
            s.now += 1;
        }
    }
    fn all_notes_off(&self) {
        self.state.lock().unwrap().note = None;
    }
    fn flush(&self) {}
    fn midi_drops(&self) -> u64 {
        0
    }
}

/// One note of `len` ticks (120 BPM, 48 kHz: 50 samples a tick) from tick 480.
fn v1930_pattern(key: u8, len: u32, curve: &[(f32, f32)]) -> Pattern {
    let mut p = Pattern::new(120);
    p.len_ticks = 480 * 32;
    p.notes = vec![Note { ch: 0, note: key, vel: 100, press: 0, start: 480, len, bend: None }];
    if !curve.is_empty() {
        p.notes[0].bend = Some(0);
        p.note_bends = vec![NoteBend::new(curve.iter().copied())];
    }
    p
}

fn v1930_note(p: &Pattern) -> BentNote {
    let n = BentNote::new(p, &Clip::new(0, 0), 0, 48_000, crate::tempo::TickCtx::legacy());
    n.expect("the clip plays the note")
}

fn v1930_render(p: &Pattern, copy: &dyn crate::vsthost::StageEntry) -> Vec<f32> {
    v1930_note(p).render(copy, &crate::vsthost::HostTransport::idle(), Shifter::Tape).expect("the plugin is alive")
}

/// Rising zero crossings of a sine, between samples.
fn v1930_crossings(x: &[f32]) -> Vec<f64> {
    (1..x.len())
        .filter(|&i| x[i - 1] < 0.0 && x[i] >= 0.0)
        .map(|i| i as f64 - x[i] as f64 / (x[i] - x[i - 1]) as f64)
        .collect()
}

#[test]
fn v1930_pitch_follows_holds_and_glides_over_the_whole_range() {
    // Holds, glides and near-instant jumps, as in the design probe.
    let curve = [
        (0.0, 0.0), (0.12, 0.0), (0.24, 1200.0), (0.32, 1200.0), (0.44, 0.0), (0.48, 0.0), (0.482, -1200.0),
        (0.56, -1200.0), (0.70, -2400.0), (0.78, -2400.0), (0.782, 2400.0), (0.86, 2400.0), (1.0, 0.0),
    ];
    for (f, key) in [(V1890::Program, 48), (V1890::Program, 69), (V1890::Clap, 60), (V1890::Clap, 72)] {
        let p = v1930_pattern(key, 480 * 8, &curve);
        let len = 192_000;
        let live = v1890_open(f);
        let y = v1930_render(&p, &*v1890_copy(&live));
        assert!((y.len() as i64 - len as i64).abs() <= 8, "{f:?} {key}: ends with the note, at {}", y.len());
        let hz = 440.0 * ((key as f64 - 69.0) / 12.0).exp2();
        let (mut worst, mut low, mut high, mut seen) = (0.0f64, 0.0f64, 0.0f64, [0; 10]);
        for w in v1930_crossings(&y[..len - 100]).windows(2) {
            let (a, b) = (w[0] / len as f64, w[1] / len as f64);
            // One cycle has no single pitch across a jump.
            if [(0.48, 0.482), (0.78, 0.782)].iter().any(|j| a < j.1 && b > j.0) {
                continue;
            }
            let got = 1200.0 * (48_000.0 / (w[1] - w[0]) / hz).log2();
            let want = p.note_bends[0].cents_at(((a + b) / 2.0) as f32) as f64;
            worst = worst.max((got - want).abs());
            (low, high) = (low.min(got), high.max(got));
            seen[(a * 10.0) as usize] += 1;
        }
        eprintln!("v1930 {f:?} key {key}: worst {worst:.3} cents, {low:.1}..{high:.1}");
        assert!(worst < 5.0, "{f:?} {key}: {worst:.2} cents off");
        assert!(low < -2395.0 && high > 2395.0, "{f:?} {key}: reached {low:.0} and {high:.0}");
        assert!(seen.iter().all(|n| *n > 5), "{f:?} {key}: measured all along the note, {seen:?}");
    }
}

#[test]
fn v1930_the_copy_never_hears_the_bend() {
    let copy = V1930Synth::new(0, 0);
    let mut glide = v1930_pattern(60, 480, &[]);
    glide.bend_segs = vec![BendSeg { t0: 480, v0: 0.0, t1: 900, v1: 12.0, curve: 0.0 }];
    glide.bake_bends();
    for p in [v1930_pattern(60, 480, &[(0.0, -2400.0), (1.0, 2400.0)]), glide] {
        v1930_render(&p, &copy);
        let got: Vec<_> = copy.heard().iter().map(|m| m.1).collect();
        assert_eq!(got, [[0x90, 60, 100], [0x80, 60, 0]], "the note and nothing else");
    }

    // Through the real host, which announces the bend range by itself (RPN 0)
    // when a plugin opens and widens it for a curve sent as a wheel.
    let file = if cfg!(windows) { "w6-vst2.dll" } else { "w6-vst2.so" };
    let dir = std::env::temp_dir().join(format!("sp-v1930-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(file); // the fixture counts per file
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join("w6").join(file);
    std::fs::copy(fixture, &path).unwrap();
    let e = crate::vsthost::open(&path, crate::vsthost::VstKind::V2, 48_000, None).expect("w6 fixture").entry;
    v1930_render(&v1930_pattern(60, 480, &[(0.0, -2400.0), (1.0, 2400.0)]), &*e);
    let rt = e.as_any().downcast_ref::<crate::vsthost::RtStageEntry>().unwrap();
    assert_eq!(rt.v2_probe(9007), 1, "it played the note");
    assert_eq!(rt.v2_probe(9003), 0, "no wheel message");
    assert_eq!((rt.v2_probe(9000), rt.v2_probe(9001)), (1, 2), "only the opening announcement, of the default range");
}

/// Semitones above `key` that the render plays around sample `at`, over 10 ms.
fn v1930_st(y: &[f32], at: usize, key: u8) -> f64 {
    let c = v1930_crossings(&y[at - 240..at + 240]);
    let hz = 48_000.0 * (c.len() - 1) as f64 / (c[c.len() - 1] - c[0]);
    12.0 * (hz / 440.0).log2() + 69.0 - key as f64
}

#[test]
fn v1930_glides_bend_the_notes_without_a_curve() {
    let mut p = v1930_pattern(72, 960, &[]);
    p.bend_segs = vec![
        BendSeg { t0: 0, v0: 0.0, t1: 240, v1: 5.0, curve: 0.0 }, // over before the note starts
        BendSeg { t0: 720, v0: -3.0, t1: 960, v1: 9.0, curve: 0.0 },
    ];
    p.bake_bends();
    let play = |p: &Pattern| v1930_render(p, &V1930Synth::new(0, 9600));
    let y = play(&p);
    for (at, want, what) in [
        (6_000, 5.0, "the last glide's value holds"),
        (11_500, 5.0, "until the next one starts"),
        (18_000, 3.0, "halfway up the second"),
        (36_000, 9.0, "held again"),
        (50_000, 9.0, "and through the release"),
    ] {
        let got = v1930_st(&y, at, 72);
        assert!((got - want).abs() < 0.05, "{what}: {got:.3} st at {at}");
    }
    // A glide on another channel is not this note's.
    let mut other = p.clone();
    other.glide_ch = 3;
    other.bake_bends();
    assert!(v1930_st(&play(&other), 36_000, 72).abs() < 0.05);
    // A curve drawn on the note replaces the glide.
    p.notes[0].bend = Some(0);
    p.note_bends = vec![NoteBend::new([(0.0, 700.0), (1.0, 700.0)])];
    let y = play(&p);
    for at in [6_000, 18_000, 36_000] {
        assert!((v1930_st(&y, at, 72) - 7.0).abs() < 0.05);
    }
}

#[test]
fn v1930_tuning_is_added_to_the_curve() {
    struct Restore((u32, u8), f64);
    impl Drop for Restore {
        fn drop(&mut self) {
            crate::tune::set(self.0 .0, self.0 .1);
            crate::tune::set_ref(self.1);
        }
    }
    let _restore = Restore(crate::tune::get(), crate::tune::get_ref());
    crate::tune::set(24, 60);
    crate::tune::set_ref(432.0);
    // Key 63 in 24-EDO sounds 1.5 st above key 60.
    let mut p = v1930_pattern(63, 960, &[(0.0, 700.0), (1.0, 700.0)]);
    p.polys = vec![Poly { ch: 0, note: 63, val: 50, at: 600 }, Poly { ch: 0, note: 64, val: 9, at: 600 }];
    let copy = V1930Synth::new(0, 0);
    let y = v1930_render(&p, &copy);
    let want = 1.5 + 7.0 + 12.0 * (432.0f64 / 440.0).log2();
    let got = v1930_st(&y, 24_000, 60);
    assert!((got - want).abs() < 0.05, "{got:.3} st, not {want:.3}");
    let heard: Vec<_> = copy.heard().iter().map(|m| m.1).collect();
    assert_eq!(heard, [[0x90, 61, 100], [0xA0, 61, 50], [0x80, 61, 0]], "nearest key, its aftertouch, no wheel");
}

#[test]
fn v1930_expression_arrives_at_its_time_despite_the_speed() {
    let cc = |at, num, val| Cc { ch: 0, num, val, at };
    // An octave up: the copy's clock runs twice as fast as the note.
    let mut p = v1930_pattern(60, 960, &[(0.0, 1200.0), (1.0, 1200.0)]);
    p.ccs = vec![cc(100, 101, 0), cc(100, 100, 0), cc(100, 6, 7), cc(300, 7, 127), cc(960, 7, 32), cc(1500, 1, 90)];
    p.press = vec![Press { ch: 0, val: 40, at: 720 }];
    p.bends = vec![Bend { ch: 0, val: 70 << 7 | 40, at: 200 }, Bend { ch: 0, val: 8192, at: 1200 }];
    let copy = V1930Synth::new(0, 9600);
    let y = v1930_render(&p, &copy);
    let (before, during): (Vec<_>, Vec<_>) = copy.heard().into_iter().partition(|m| m.0 < 0);
    assert_eq!(
        before.iter().map(|m| m.1).collect::<Vec<_>>(),
        [[0xB0, 101, 0], [0xB0, 100, 0], [0xB0, 6, 7], [0xE0, 40, 70], [0xB0, 7, 127]],
        "everything from before the note, in order"
    );
    assert_eq!(
        during,
        [
            (0, [0x90, 60, 100]),
            (24_000, [0xD0, 40, 0]),
            (48_000, [0xB0, 7, 32]),
            (72_000, [0xE0, 0, 64]), // a recorded wheel stays a wheel
            (96_000, [0x80, 60, 0]),
            (102_000, [0xB0, 1, 90]), // in the release
        ],
    );
    let peak = |r: std::ops::Range<usize>| v1890_peak(&y[r]);
    assert!(peak(23_000..23_900) > 0.99 && peak(24_100..25_000) < 0.26, "heard at tick 960");
}

#[test]
fn v1930_audio_starts_and_ends_with_the_note() {
    let steady = v1930_pattern(69, 480, &[(0.0, 0.0), (1.0, 0.0)]);
    let plain = v1930_render(&steady, &V1930Synth::new(0, 4_800));
    assert_eq!(v1930_note(&steady).on, 24_000);
    for (i, x) in plain.iter().enumerate().take(24_000) {
        let want = (std::f64::consts::TAU * 440.0 * i as f64 / 48_000.0).sin();
        assert!((*x as f64 - want).abs() < 1e-3, "sample {i}: {x}, not {want}");
    }
    assert!((28_700..=28_800).contains(&plain.len()), "note plus release: {}", plain.len());
    assert_eq!(v1930_render(&steady, &V1930Synth::new(700, 4_800)), plain, "latency is removed");
    // At half speed the note is as long, and the release twice.
    let down = v1930_render(&v1930_pattern(69, 480, &[(0.0, -1200.0), (1.0, -1200.0)]), &V1930Synth::new(700, 4_800));
    assert!((33_400..=33_600).contains(&down.len()), "{}", down.len());
    // A copy that still rings from the note before gives the same audio.
    let copy = V1930Synth::new(700, 4_800);
    v1930_render(&v1930_pattern(50, 100, &[]), &copy);
    crate::vsthost::StageEntry::process_with_midi(&copy, &[0.0; 512], &mut [0.0; 512], &[(0, [0x90, 40, 100])]);
    assert_eq!(v1930_render(&steady, &copy), plain);
    // A release that never ends is faded out after 10 s.
    let long = v1930_render(&steady, &V1930Synth::new(0, usize::MAX));
    assert_eq!(long.len(), 24_000 + 480_000);
    assert!(v1890_peak(&long[503_000..503_700]) > 0.9 && long[503_999] == 0.0);
}

/// Two octaves above this key is past what 48 kHz can hold: silence, not a
/// wrong tone.
#[test]
fn v1930_fast_reads_do_not_alias() {
    let top = v1930_render(&v1930_pattern(120, 480, &[(0.0, 0.0), (0.4, 0.0), (0.6, 2400.0)]), &V1930Synth::new(0, 0));
    let peak = |r: std::ops::Range<usize>| v1890_peak(&top[r]);
    assert!(peak(1_000..9_000) > 0.99);
    assert!(peak(15_000..23_900) < 0.001, "{}", peak(15_000..23_900));
}

/// Without a bend it is the export's note: velocity, trim and tempo included.
#[test]
fn v1930_unbent_note_equals_the_export() {
    let map = {
        let mut m = crate::tempo::TempoMap::single(120, 4, 3);
        let b = m.insert(1).unwrap();
        m.set(b, 90, 4, 4, 3).unwrap();
        m.compile(48_000)
    };
    let mut cl = Clip { cut: 10_000, gain: 0.5, fade_in: 40_000, ..Clip::new(0, 60_000) };
    cl.follow = crate::tempo::Follow::Rhythm;
    let tc = crate::tempo::TickCtx::new(Some(&map), 48_000);
    let mut p = v1930_pattern(64, 960, &[]);
    p.notes.push(Note { start: 0, ..p.notes[0] }); // before the clip's cut
    assert!(BentNote::new(&p, &cl, 1, 48_000, tc).is_none(), "a trimmed note is not rendered");
    let n = BentNote::new(&p, &cl, 0, 48_000, tc).unwrap();
    let tp = crate::vsthost::HostTransport::idle();
    let (a, b) = (V1930Synth::new(700, 4_800), V1930Synth::new(700, 4_800));
    let bent = n.render(&a, &tp, Shifter::Tape).unwrap();
    let mut ev = Vec::new();
    stage_midi_events(&p, &cl, 48_000, tc, &mut ev);
    let mut export = vec![0.0; 300_000];
    render_midi_vst_aligned(&b, &ev, 0, 300_000, &mut export, &|_| tp, &[]);
    let on = n.on as usize;
    let off = v1890_off(&bent, &export[on..on + bent.len()]);
    assert!(bent.len() > 40_000 && off < 1e-6, "{} samples, off by {off}", bent.len());
    let rest = v1890_peak(&export[..on]).max(v1890_peak(&export[on + bent.len()..]));
    assert!(rest < 1e-5, "nothing is missing: {rest}");
    let vel = |s: &V1930Synth| s.heard().iter().map(|m| m.1).find(|m| m[0] == 0x90);
    assert_eq!(vel(&a), vel(&b));
}
