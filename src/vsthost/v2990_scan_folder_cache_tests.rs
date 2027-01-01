// v2990 (card t_dc004d68): a rescan reuses the saved result of an unchanged
// plugin folder.
use std::path::{Path, PathBuf};

thread_local! {
    /// Probes this thread has started (bumped by both `probe_isolated` twins).
    pub(super) static PROBES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// One folder layout this OS scans, holding a committed fixture.
struct Layout {
    folder: &'static str,
    inner: &'static str,
    fixture: &'static str,
    kind: VstKind,
}

const LAYOUTS: &[Layout] = if cfg!(windows) {
    &[Layout {
        folder: "Foo.vst3",
        inner: "Contents/x86_64-win/Foo.vst3",
        fixture: "v66/v66-vst3.dll",
        kind: VstKind::V3,
    }]
} else {
    &[
        Layout {
            folder: "Foo.vst",
            inner: "Contents/x86_64-linux.so",
            fixture: "w6/w6-vst2.so",
            kind: VstKind::V2,
        },
        // A synth that also takes audio: scan and load must agree on it.
        Layout {
            folder: "Keys.vst",
            inner: "Contents/x86_64-linux.so",
            fixture: "v2990/synth-in.so",
            kind: VstKind::V2,
        },
        Layout {
            folder: "Foo.vst3",
            inner: "Contents/x86_64-linux/Foo.so",
            fixture: "v66/v66-vst3.so",
            kind: VstKind::V3,
        },
    ]
};

/// A private scan root with one bundle; returns the root and the inner file.
fn bundle(tag: &str, l: &Layout) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir().join(format!(
        "slooper-v2990-{tag}-{}-{}",
        l.folder.replace('.', "-"),
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let mut inner = root.join(l.folder);
    for part in l.inner.split('/') {
        inner.push(part);
    }
    std::fs::create_dir_all(inner.parent().unwrap()).unwrap();
    let mut src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures");
    for part in l.fixture.split('/') {
        src.push(part);
    }
    std::fs::copy(src, &inner).unwrap();
    (root, inner)
}

/// The path the bundle's row carries (and the one a load opens): the inner
/// file, except for a Linux `.vst3`, whose loader takes the folder.
fn row_path(root: &Path, inner: &Path, l: &Layout) -> PathBuf {
    if !cfg!(windows) && l.kind == VstKind::V3 {
        root.join(l.folder)
    } else {
        inner.to_path_buf()
    }
}

/// Scan one root: its single clean row and the number of probes started.
fn scan_one(root: &Path) -> (VstEntry, u32) {
    let before = PROBES.get();
    let mut rows = scan_with(&[root.to_path_buf()], false);
    assert_eq!(rows.len(), 1, "one bundle = one row: {rows:?}");
    let row = rows.remove(0);
    assert!(row.error.is_none(), "fixture must probe clean: {row:?}");
    (row, PROBES.get() - before)
}

/// What the picker shows and stores about a row.
fn shown(e: &VstEntry) -> (VstKind, &str, &str, bool, Option<&str>) {
    (e.kind, &e.name, &e.vendor, e.instrument, e.plugin_id.as_deref())
}

#[test]
fn v2990_rescan_reuses_an_unchanged_plugin_folder() {
    for l in LAYOUTS {
        let (root, inner) = bundle("rescan", l);
        let (first, probes) = scan_one(&root);
        assert_eq!(probes, 1, "{}: the first scan probes", l.folder);
        assert_eq!(first.path, row_path(&root, &inner, l), "{}", l.folder);

        let (again, probes) = scan_one(&root);
        assert_eq!(probes, 0, "{}: an unchanged folder is not probed again", l.folder);
        assert_eq!(again.path, first.path);
        assert_eq!(shown(&again), shown(&first));

        // A replaced build: same name, new content.
        let mut bytes = std::fs::read(&inner).unwrap();
        bytes.push(0);
        std::fs::remove_file(&inner).unwrap();
        std::fs::write(&inner, bytes).unwrap();
        let (replaced, probes) = scan_one(&root);
        assert_eq!(probes, 1, "{}: a replaced inner file is probed", l.folder);
        assert_eq!(replaced.path, first.path);
        assert_eq!(shown(&replaced), shown(&first));
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[test]
fn v2990_rescan_after_a_load_keeps_the_scanned_row() {
    for l in LAYOUTS {
        // The control: an identical bundle nothing has loaded.
        let (clean_root, _) = bundle("control", l);
        let (clean, _) = scan_one(&clean_root);

        let (root, inner) = bundle("loaded", l);
        let path = row_path(&root, &inner, l);
        let _load = open(&path, l.kind, 48_000, None).expect("open fixture");
        let (row, probes) = scan_one(&root);
        assert_eq!(probes, 0, "{}: a loaded plugin is not probed again", l.folder);
        assert_eq!(row.path, path);
        assert_eq!(shown(&row), shown(&clean), "{}", l.folder);
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&clean_root);
    }
}
