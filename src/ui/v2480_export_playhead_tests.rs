//! v2480 (card t_5201689c): an export is the same wherever the playhead is or
//! was. Playback writes curve values onto the live controls; an export starts
//! from the values the user set. The real audio callback plays, the real UI
//! frames run, and the real export files are compared.
use super::tests::{clear_canvas, frame, headless_app};
use super::*;
use crate::automation::{self as au, Automation, Node};

pub(super) const SR: u32 = 48_000;
/// Every clip starts here, so a file also proves where it begins.
pub(super) const AT: u64 = 4_800;
const CLIP: u64 = 24_000;
/// overdrive "out" (0..2) and fm "gain" (0..1).
pub(super) const FX_OUT: &str = "fx:0:5";
pub(super) const SYNTH_GAIN: &str = "synth:0";

pub(super) struct Rig {
    pub app: App,
    pub ctx: egui::Context,
    pub block: Box<dyn FnMut() -> f32>,
    out: PathBuf,
    /// The clips of the "selection" scope.
    pub sel: Vec<(usize, usize, usize)>,
}

fn fixture(kind: crate::vsthost::VstKind) -> Arc<dyn crate::vsthost::StageEntry> {
    use crate::vsthost::VstKind::*;
    let win = cfg!(windows);
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures");
    let path = match kind {
        V2 => dir.join("v1890").join(if win { "v1890-program.dll" } else { "v1890-program.so" }),
        Clap => dir.join("v1890").join(if win { "v1890-patch-win.clap" } else { "v1890-patch.clap" }),
        V3 => unreachable!("no VST3 fixture makes sound"),
    };
    crate::vsthost::open_pid(&path, kind, None, SR, None, None).expect("fixture opens").entry
}

/// A tone on track 1 (through overdrive), a note on track 2 (`synth`, else the
/// built-in FM), and on track 1's or 2's second lane one curve per target.
pub(super) fn rig(tag: &str, targets: &[(usize, &str)], synth: Option<Arc<dyn crate::vsthost::StageEntry>>) -> Rig {
    let mut app = headless_app(tag);
    app.sample_rate = SR;
    app.backend.engine.set_sample_rate(SR);
    clear_canvas(&mut app);
    // Off, or the playhead never gets past the end.
    app.loop_tl = false;
    app.backend.engine.set_loop_tl(false);
    app.assets.clear();
    let tone: Arc<[f32]> = (0..CLIP).map(|i| (i as f32 * 0.05).sin() * 0.4).collect();
    app.assets.push(Asset::audio(0, "tone".into(), PathBuf::from("tone.wav"), tone, false));
    let mut pat = Pattern::new(120);
    pat.len_ticks = 480;
    pat.notes.push(crate::midipat::Note { ch: 0, note: 60, vel: 110, press: 0, start: 0, len: 400, bend: None });
    app.assets.push(Asset::midi(1, "note".into(), PathBuf::from("note.mid"), Arc::new(pat), false));
    app.arr.insert(0, 0, Clip::new(0, AT));
    app.arr.insert(1, 0, Clip::new(1, AT));

    app.add_fx_script(0, "overdrive");
    let inst = app.fx_live[0][0].clone().expect("overdrive runs");
    let slot = crate::audio::FxSlot::scripted(inst.clone(), inst.editor_desc().clone());
    app.backend.engine.set_track_fx(0, TrackFx { slots: Arc::new(vec![slot]) });
    let handle = Arc::new(match synth {
        Some(e) => SynthHandle::Vst(e),
        None => SynthHandle::Script(app.synth_registry.create_instance("fm", SR as f64, &[]).expect("bundled fm")),
    });
    app.track_synth_inst[1] = Some(handle.clone());
    app.backend.engine.set_track_synth(1, Some(handle));

    for &(t, target) in targets {
        let (from, to) = match target {
            au::TARGET_MASTER_TEMPO => (90.0, 200.0),
            au::TARGET_TRACK_PAN => (0.9, 0.7),
            _ => (0.5, 0.1),
        };
        let id = app.assets.len() as u32;
        let curve = Automation {
            target: target.into(),
            len_samples: CLIP as i64,
            nodes: vec![Node { t: 0, v: from, c: 0.0 }, Node { t: CLIP as i64, v: to, c: 0.0 }],
        };
        app.assets.push(Asset::automation_asset(id, target.into(), PathBuf::new(), Arc::new(curve), false));
        let lane = app.arr.add_lane(t);
        app.arr.insert(t, lane, Clip::new(id, AT));
    }
    let out = std::env::temp_dir().join(format!("sp-uity-{tag}")).join("out");
    std::fs::create_dir_all(&out).unwrap();
    let block = Box::new(crate::audio::test_output_pump(&app.backend.engine, 512));
    let ctx = egui::Context::default();
    let mut r = Rig { app, ctx, block, out, sel: vec![(0, 0, 0), (1, 0, 0)] };
    r.publish();
    r
}

impl Rig {
    /// Hand the arrangement to the audio engine (no manager thread here).
    pub fn publish(&mut self) {
        self.app.push_project();
        let (app, e) = (&self.app, &self.app.backend.engine);
        let assets = Arc::new(app.assets.iter().map(|a| a.data.clone()).collect());
        e.set_project(assets, Arc::new(app.arr.clone()), app.total_len());
        e.set_midi_assets(Arc::new(app.assets.iter().map(|a| a.pattern.clone()).collect()));
        e.set_auto_assets(Arc::new(app.assets.iter().map(|a| a.automation.clone()).collect()));
    }

    /// Play from `from` to about `to`, with UI frames in between.
    pub fn play(&mut self, from: u64, to: u64) {
        self.app.backend.engine.seek_to(from);
        self.app.backend.engine.set_transport(true);
        let mut n = 0_usize;
        while self.app.backend.engine.pos() < to {
            (self.block)();
            n += 1;
            assert!(n < 2_000, "the transport does not move");
            if n.is_multiple_of(16) {
                frame(&mut self.app, &self.ctx, vec![]);
            }
        }
        frame(&mut self.app, &self.ctx, vec![]);
    }

    pub fn stop(&mut self) {
        self.app.backend.engine.set_transport(false);
        (self.block)();
        frame(&mut self.app, &self.ctx, vec![]);
    }

    /// The bytes of every file of one export scope.
    pub fn export(&mut self, scope: &str) -> Vec<(String, Vec<u8>)> {
        let _ = std::fs::remove_dir_all(&self.out);
        std::fs::create_dir_all(&self.out).unwrap();
        let app = &mut self.app;
        (app.export_sel, app.export_whole, app.export_tracks) =
            (scope == "selection", scope == "project", scope == "every track");
        app.selected = if scope == "track 2" { 1 } else { 0 };
        app.sel_clips = self.sel.clone();
        let to = if app.export_tracks { self.out.clone() } else { self.out.join("mix.wav") };
        app.export_path = to.to_string_lossy().into_owned();
        app.do_export();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while matches!(app.export_job, ExportJob::Rendering { .. }) {
            assert!(std::time::Instant::now() < end, "{scope}: export never finished");
            std::thread::sleep(std::time::Duration::from_millis(5));
            app.drain_events();
        }
        assert!(app.status.starts_with("exported"), "{scope}: {}", app.status);
        let mut files: Vec<_> = std::fs::read_dir(&self.out).unwrap().map(|f| f.unwrap()).collect();
        files.sort_by_key(|f| f.file_name());
        assert_eq!(files.len(), if app.export_tracks { 2 } else { 1 }, "{scope}");
        files.iter().map(|f| (f.file_name().to_string_lossy().into_owned(), std::fs::read(f.path()).unwrap())).collect()
    }

    fn all(&mut self) -> Vec<Vec<(String, Vec<u8>)>> {
        SCOPES.iter().map(|s| self.export(s)).collect()
    }

    pub fn live(&self, target: &str) -> f32 {
        let e = &self.app.backend.engine;
        match target {
            au::TARGET_TRACK_VOL => e.loop_vol(0),
            au::TARGET_TRACK_GAIN => e.loop_gain(0),
            au::TARGET_TRACK_PAN => e.loop_pan(0),
            au::TARGET_MASTER_TEMPO => self.app.metro_bpm_parsed() as f32,
            FX_OUT => self.app.fx_live[0][0].as_ref().unwrap().param(5),
            SYNTH_GAIN => match self.app.track_synth_inst[1].as_deref().unwrap() {
                SynthHandle::Script(i) => i.values()[0],
                SynthHandle::Vst(v) => v.params().get(0),
            },
            other => panic!("{other}"),
        }
    }
}

pub(super) const SCOPES: [&str; 5] = ["project", "selection", "track 1", "track 2", "every track"];

/// 16-bit mono samples after the 44-byte header.
pub(super) fn pcm(wav: &[u8]) -> Vec<i16> {
    wav[44..].as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect()
}

/// Export at a fresh start, then with the playhead in the middle, past the end,
/// back at the start and rolling. `Err` names every scope that changed.
fn moves(r: &mut Rig, target: &str) -> Result<(), String> {
    let set = r.live(target);
    let want = r.all();
    let end = r.app.total_len();
    let mut bad = Vec::new();
    let mut check = |r: &mut Rig, place: &str| {
        for (scope, (got, want)) in SCOPES.iter().zip(r.all().iter().zip(&want)) {
            if got != want {
                bad.push(format!("{scope}, playhead {place}"));
            }
        }
    };
    r.play(0, AT + 12_000);
    assert!((r.live(target) - set).abs() > 0.05, "{target}: the curve moves the live control");
    check(r, "rolling");
    r.stop();
    check(r, "in the middle");
    r.play(AT + 12_000, end + 5_000);
    r.stop();
    check(r, "past the end");
    r.app.backend.engine.seek_to(0);
    (r.block)();
    frame(&mut r.app, &r.ctx, vec![]);
    check(r, "back at the start");
    if bad.is_empty() { Ok(()) } else { Err(format!("{target}: {}", bad.join("; "))) }
}

#[test]
fn v2480_export_is_the_same_wherever_the_playhead_is() {
    let targets = [
        (0, au::TARGET_TRACK_VOL),
        (0, au::TARGET_TRACK_GAIN),
        (0, au::TARGET_TRACK_PAN),
        (0, au::TARGET_MASTER_TEMPO),
        (0, FX_OUT),
        (1, SYNTH_GAIN),
    ];
    let bad: Vec<String> = targets
        .iter()
        .filter_map(|t| moves(&mut rig("v2480-each", &[*t], None), t.1).err())
        .collect();
    assert!(bad.is_empty(), "the export follows the playhead:\n{}", bad.join("\n"));
    // All of them in one project.
    moves(&mut rig("v2480-all", &targets, None), au::TARGET_TRACK_VOL).unwrap();
}

#[test]
fn v2480_export_with_a_hosted_instrument_is_the_same_too() {
    use crate::vsthost::VstKind::*;
    // The VST3 fixtures are silent: `audio::tests::v2480_*` reads that copy.
    let bad: Vec<String> = [V2, Clap]
        .into_iter()
        .filter_map(|k| {
            let mut r = rig("v2480-hosted", &[(1, SYNTH_GAIN)], Some(fixture(k)));
            moves(&mut r, SYNTH_GAIN).err().map(|e| format!("{k:?} {e}"))
        })
        .collect();
    assert!(bad.is_empty(), "the export follows the playhead:\n{}", bad.join("\n"));
}

#[test]
fn v2480_export_starts_at_the_earliest_point_of_its_region() {
    let mut r = rig("v2480-start", &[(0, au::TARGET_TRACK_VOL)], None);
    r.play(0, AT + 12_000);
    let len = r.app.total_len() as usize;
    for (scope, lead) in [("project", AT as usize), ("track 1", AT as usize), ("every track", AT as usize), ("selection", 0)] {
        for (name, wav) in r.export(scope) {
            let s = pcm(&wav);
            assert!(s[..lead].iter().all(|v| *v == 0), "{scope} {name}: silent until the first clip");
            assert!(s[lead..lead + 200].iter().any(|v| v.abs() > 500), "{scope} {name}: the clip starts there");
            if scope != "selection" {
                assert_eq!(s.len(), len, "{scope} {name}: the whole project");
            }
        }
    }
}

/// Not frozen either: what the user does after playing is in the next export,
/// and once a curve is gone the value it left on screen is the one exported.
#[test]
fn v2480_edits_by_hand_and_a_removed_curve_reach_the_export() {
    let targets = [(0, au::TARGET_TRACK_VOL), (0, FX_OUT), (0, au::TARGET_MASTER_TEMPO)];
    let mut r = rig("v2480-hand", &targets, None);
    // The volume and effect curves start late: the values set by hand are heard
    // before them (v2510, v2540).
    let late = AT + 8_000;
    for lane in &mut r.app.arr.tracks[0].lanes[1..3] {
        lane.clips[0].pos = late;
    }
    r.publish();
    let peak = |files: Vec<(String, Vec<u8>)>| {
        pcm(&files[0].1)[..late as usize - 256].iter().map(|v| v.unsigned_abs()).max().unwrap() as f32
    };
    let first = peak(r.export("track 1"));
    r.play(0, AT + 12_000);
    r.stop();

    r.app.apply_fx_script_native(0, 0, 5, 0.4); // from 0.8
    let half = peak(r.export("track 1"));
    assert!((half / first - 0.5).abs() < 0.02, "effect level halved: {first} -> {half}");
    r.app.set_trk_vol(0, 0);
    let down = pcm(&r.export("track 1")[0].1);
    assert!(down[..late as usize - 256].iter().all(|v| *v == 0), "fader down");
    assert!(down[late as usize..].iter().any(|v| v.abs() > 500), "the curve takes over");

    // Remove the curves: playback and the screen stay where they were left.
    r.play(0, AT + 12_000);
    r.stop();
    r.app.arr.tracks[0].lanes.truncate(1);
    r.publish();
    let (vol, out) = (r.live(au::TARGET_TRACK_VOL), r.live(FX_OUT));
    assert!(vol > 0.1 && (out - 0.4).abs() > 0.05, "left by the curves: {vol} {out}");
    let (left, tempo) = (r.export("track 1"), r.app.metro_bpm.clone());
    let left_len = pcm(&left[0].1).len() as u64;
    assert!(peak(left) > 0.0, "the volume on screen, not the fader from before");
    assert_eq!(left_len, r.app.total_len(), "the tempo on screen: {tempo}");
}

/// v2450 undoes a typed tempo: the export goes back with the box, also when a
/// curve moved the box in between.
#[test]
fn v2480_an_undone_tempo_reaches_the_export() {
    let mut r = rig("v2480-undo", &[(0, au::TARGET_MASTER_TEMPO)], None);
    r.app.metro_bpm = "140".into();
    r.app.tempo_typed(tempo_undo::Part::Bpm, 120);
    r.app.commit_tempo_box();
    assert_eq!(r.app.bpm_by_hand(), 140);
    r.play(0, AT + 12_000);
    r.stop();
    assert_ne!(r.app.metro_bpm_parsed(), 140, "the curve moves the box");
    assert_eq!(r.app.bpm_by_hand(), 140);
    r.app.undo_project();
    assert_eq!(r.app.metro_bpm, "120");
    assert_eq!(r.app.bpm_by_hand(), 120, "the export takes the undone tempo");
}
