//! v3150 (card t_fed145e6): a VST3 or CLAP plugin may import a private DLL
//! shipped in its own folder. Windows does not search there by default (error
//! 126). The lookup must cover that one load only, not the whole process.

use super::*;

fn fixture_copy(from: &str, to: &Path) {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v3150");
    std::fs::copy(fixtures.join(from), to)
        .unwrap_or_else(|e| panic!("{from} (scripts/porting/v3150_build_fixtures.sh): {e}"));
}

/// Load by bare name or path with the default search order.
fn default_load(name: &std::ffi::OsStr) -> Result<(), String> {
    // SAFETY: the fixture DLLs have no initialisation of their own.
    match unsafe { libloading::Library::new(name) } {
        Ok(_) => Ok(()),
        Err(e) => Err(format!("{:?}", std::error::Error::source(&e))),
    }
}

/// `plugin` sits beside `dep`; `root` is the folder the user scans.
fn check(root: &Path, plugin: &Path, dep: &str, kind: VstKind) {
    let dir = plugin.parent().unwrap();
    fixture_copy(dep, &dir.join(dep));
    let unused = format!("unused-{dep}");
    fixture_copy(dep, &dir.join(&unused));
    let found_by_name = || default_load(unused.as_ref()).is_ok();
    assert!(!found_by_name(), "the plugin folder must start outside the search path");
    let plain = default_load(plugin.as_os_str()).expect_err("the fixture must need its folder");
    assert!(plain.contains("126"), "{plain}");

    // Isolated child process, then the live open in this process.
    let rows = scan_with(&[root.to_path_buf()], false);
    let row: Vec<_> = rows.iter().filter(|r| r.kind == kind).collect();
    assert_eq!(row.len(), 1, "one plugin expected: {rows:?}");
    assert_eq!(row[0].error, None, "isolated scan; a load with default flags gives {plain}");
    let load = open(&row[0].path, kind, 48_000, None).unwrap_or_else(|e| panic!("live open: {e}"));
    let mut out = [0.0f32; VST_BLOCK];
    for _ in 0..4 {
        load.entry.process(&[0.25; VST_BLOCK], &mut out);
    }
    assert!(out.iter().all(|s| (s - 0.25).abs() < 1e-4), "no audio: {:?}", &out[..4]);

    assert!(!found_by_name(), "the plugin folder leaked into the process search path");
}

fn temp_root(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("slooper-v3150-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// The installed layout: a bundle folder with the DLLs in `x86_64-win`.
#[test]
fn v3150_vst3_loads_private_dll_beside_plugin() {
    let root = temp_root("vst3");
    let dir = root.join("Sibling.vst3").join("Contents").join("x86_64-win");
    std::fs::create_dir_all(&dir).unwrap();
    let plugin = dir.join("Sibling.vst3");
    fixture_copy("v3150-sibling-vst3.dll", &plugin);
    check(&root, &plugin, "v3150-vst3-dep.dll", VstKind::V3);
}

#[test]
fn v3150_clap_loads_private_dll_beside_plugin() {
    let root = temp_root("clap");
    let plugin = root.join("Sibling.clap");
    fixture_copy("v3150-sibling-win.clap", &plugin);
    check(&root, &plugin, "v3150-clap-dep.dll", VstKind::Clap);
}
