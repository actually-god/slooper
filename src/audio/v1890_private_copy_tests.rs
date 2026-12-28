
// v1890 (card t_72cc7128): a private plugin copy (export, bent notes) plays the
// patch the live plugin plays. In the fixtures a preset also changes `partial`,
// which no parameter shows, and the host's parameter cells do not hear about
// the change.

type V1890Entry = Arc<dyn crate::vsthost::StageEntry>;

#[derive(Clone, Copy, Debug, PartialEq)]
enum V1890 {
    Program,
    Chunk,
    Clap,
}
const V1890_FORMATS: [V1890; 3] = [V1890::Program, V1890::Chunk, V1890::Clap];

fn v1890_open(f: V1890) -> V1890Entry {
    use crate::vsthost::VstKind;
    let win = cfg!(windows);
    let (file, kind) = match f {
        V1890::Program => (if win { "v1890-program.dll" } else { "v1890-program.so" }, VstKind::V2),
        V1890::Chunk => (if win { "v1890-chunk.dll" } else { "v1890-chunk.so" }, VstKind::V2),
        V1890::Clap => (if win { "v1890-patch-win.clap" } else { "v1890-patch.clap" }, VstKind::Clap),
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests").join("fixtures").join("v1890").join(file);
    crate::vsthost::open_pid(&path, kind, None, 48_000, None, None).expect("v1890 fixture").entry
}

/// Load a preset in the plugin's own window; the host is not told.
fn v1890_preset(f: V1890, e: &V1890Entry) {
    match f {
        V1890::Program => {
            e.vst2_handle().unwrap().dispatch(2, 0, 2, std::ptr::null_mut(), 0.0);
        }
        V1890::Chunk => {
            let rt = e.as_any().downcast_ref::<crate::vsthost::RtStageEntry>().unwrap();
            assert_eq!(rt.v2_probe(9002), 1);
        }
        V1890::Clap => {
            e.load_preset_location(crate::vsthost::PRESET_KIND_PLUGIN, None, Some("2")).unwrap()
        }
    }
}

/// One held note.
fn v1890_note(e: &V1890Entry) -> Vec<f32> {
    const N: usize = crate::vsthost::VST_BLOCK;
    let mut out = vec![0.0; 4 * N];
    e.process_with_midi(&[0.0; 4 * N], &mut out, &[(0, [0x90, 69, 100])]);
    e.process_with_midi(&[0.0; N], &mut [0.0; N], &[(0, [0x80, 69, 0])]);
    out
}

fn v1890_off(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max)
}

fn v1890_peak(a: &[f32]) -> f32 {
    v1890_off(a, &vec![0.0; a.len()])
}

fn v1890_copy(e: &V1890Entry) -> V1890Entry {
    super::spawn_entry_private(&**e, 48_000).expect("private copy")
}

#[test]
fn v1890_private_copy_plays_the_live_preset() {
    for f in V1890_FORMATS {
        let live = v1890_open(f);
        let default = v1890_note(&live);
        v1890_preset(f, &live);
        let (copy, want) = (v1890_note(&v1890_copy(&live)), v1890_note(&live));
        assert!(v1890_off(&default, &want) > 0.1, "{f:?}: the preset is audible");
        let off = v1890_off(&copy, &want);
        assert!(off < 1e-4, "{f:?}: copy off by {off}");
    }
}

/// A knob moved after the preset change wins, whether or not the plugin has
/// received it yet (a stopped audio engine delivers nothing).
#[test]
fn v1890_private_copy_keeps_later_knob_moves() {
    for f in V1890_FORMATS {
        for delivered in [false, true] {
            let live = v1890_open(f);
            v1890_note(&live);
            v1890_preset(f, &live);
            live.set_param(0, 0.125);
            if delivered {
                v1890_note(&live);
            }
            let (copy, want) = (v1890_note(&v1890_copy(&live)), v1890_note(&live));
            let level = v1890_peak(&want);
            assert!((level - 0.125).abs() < 0.01, "{f:?}: live level {level}");
            let off = v1890_off(&copy, &want);
            assert!(off < 1e-4, "{f:?}, delivered {delivered}: copy off by {off}");
        }
        // Zero is a value like any other.
        let live = v1890_open(f);
        live.set_param(0, 0.0);
        assert_eq!(v1890_peak(&v1890_note(&v1890_copy(&live))), 0.0, "{f:?}: level 0");
    }
}

/// A patch restored without parameter values (a saved project) keeps the
/// state's own: the open used to send the plugin's defaults over it.
#[test]
fn v1890_clap_state_alone_restores_its_parameters() {
    let live = v1890_open(V1890::Clap);
    v1890_preset(V1890::Clap, &live);
    let patch = crate::vsthost::VstPatch { chunk: live.chunk().unwrap(), ..Default::default() };
    let (path, kind) = live.spec().clone();
    let again = crate::vsthost::open_pid(&path, kind, None, 48_000, None, Some(&patch)).unwrap().entry;
    assert_eq!(again.params().get(0), 0.75, "the slider shows the restored level");
    let off = v1890_off(&v1890_note(&again), &v1890_note(&live));
    assert!(off < 1e-4, "off by {off}");
}

/// Taking a copy leaves the live plugin and its host cells alone.
#[test]
fn v1890_private_copy_does_not_disturb_the_live_plugin() {
    for f in V1890_FORMATS {
        let live = v1890_open(f);
        v1890_note(&live);
        v1890_preset(f, &live);
        let seen = |e: &V1890Entry| (v1890_note(e), e.params().get(0), e.params().generation());
        let before = seen(&live);
        let copy = v1890_copy(&live);
        copy.set_param(0, 0.9);
        v1890_note(&copy);
        assert_eq!(before, seen(&live), "{f:?}");
    }
}

#[test]
fn v1890_export_matches_live_playback_after_a_preset_change() {
    const N: usize = crate::vsthost::VST_BLOCK;
    for f in V1890_FORMATS {
        let live = v1890_open(f);
        let e = v1650_song(live.clone(), &[(0, 60), (1447, 65)], false);
        let mut p = v117_proc(&e);
        v117_run_blocks(&mut p, 4 * N, N);
        v1890_preset(f, &live);
        e.set_transport(true);
        let heard = v117_run_blocks(&mut p, 96_256, N);
        assert!(v1890_peak(&heard) > 0.05, "{f:?}: heard");
        for (what, file) in [("mix", e.render_project()), ("stem", e.render_track(0))] {
            // Block 1 is skipped: live playback fades a starting track in over it.
            let off = v1890_off(&file.expect("content")[N..96_000], &heard[N..96_000]);
            assert!(off < 1e-3, "{f:?} {what}: off by {off}");
        }
    }
}
