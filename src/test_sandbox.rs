//! Keeps cargo test binaries out of the account's own slooper folders.
//!
//! Lib and e2e tests run with the developer's real `HOME`. Opening the
//! default synth folder from such a test re-seeds it with the scripts of
//! whatever checkout is under test, so an older branch downgraded the
//! installed piano. Only a test binary is affected: a folder that a test
//! chose itself (its own `HOME`/`XDG_*`/`SLOOPER_*_DIR`) is used as-is,
//! and the app never takes this path.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// `dir`, unless a test binary resolved one of the folders it was launched
/// with; then a per-process scratch folder named after `kind`.
pub(crate) fn keep_off_account(dir: PathBuf, kind: &str) -> PathBuf {
    static HARNESS: OnceLock<bool> = OnceLock::new();
    let harness = *HARNESS
        .get_or_init(|| std::env::current_exe().is_ok_and(|exe| is_test_binary(&exe)));
    if !harness || !account_dirs().contains(&dir) {
        return dir;
    }
    static SCRATCH: OnceLock<PathBuf> = OnceLock::new();
    SCRATCH
        .get_or_init(|| {
            std::env::temp_dir().join(format!("slooper-test-account-{}", std::process::id()))
        })
        .join(kind)
}

/// Cargo names unit and integration test binaries `<name>-<16 hex>`; the
/// app has no such suffix. The folder is not checked because it differs
/// between cargo versions (`deps/`, or `build/<package>/<hash>/out/`).
fn is_test_binary(exe: &Path) -> bool {
    exe.file_stem()
        .and_then(|s| s.to_str())
        .and_then(|s| s.rsplit_once('-'))
        .is_some_and(|(_, h)| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The data and config folders of the environment this process started
/// with. Read from `/proc`, which `set_var` does not change, because tests
/// swap `HOME` in-process.
#[cfg(not(windows))]
fn account_dirs() -> &'static [PathBuf] {
    use std::os::unix::ffi::OsStrExt;
    static DIRS: OnceLock<Vec<PathBuf>> = OnceLock::new();
    DIRS.get_or_init(|| {
        let env = std::fs::read("/proc/self/environ").unwrap_or_default();
        let var = |name: &str| {
            env.split(|b| *b == 0).find_map(|kv| {
                let value = kv.strip_prefix(name.as_bytes())?.strip_prefix(b"=")?;
                (!value.is_empty()).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(value)))
            })
        };
        let mut dirs = Vec::new();
        dirs.extend(var("SLOOPER_DATA_DIR"));
        dirs.extend(var("SLOOPER_CONFIG_DIR"));
        dirs.extend(var("XDG_DATA_HOME").map(|d| d.join("slooper")));
        dirs.extend(var("XDG_CONFIG_HOME").map(|d| d.join("slooper")));
        if let Some(home) = var("HOME") {
            dirs.push(home.join(".local").join("share").join("slooper"));
            dirs.push(home.join(".config").join("slooper"));
        }
        dirs
    })
}

/// Windows has no record of the launch environment, but no test keeps
/// `USERPROFILE` swapped, so the profile's AppData folders are the
/// account's.
#[cfg(windows)]
fn account_dirs() -> Vec<PathBuf> {
    let profile = std::env::var_os("USERPROFILE").filter(|p| !p.is_empty());
    profile.map_or_else(Vec::new, |p| {
        let app_data = PathBuf::from(p).join("AppData");
        ["Local", "Roaming"]
            .iter()
            .map(|d| app_data.join(d).join("slooper"))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHILD: &str = "SLOOPER_V1900_CHILD";
    const SENTINEL: &str = "// ==== slooper ==\n// slooper-synth-version: 1\n// v1900 sentinel\n";

    fn account_data_dir(home: &Path) -> PathBuf {
        if cfg!(windows) {
            home.join("AppData").join("Local").join("slooper")
        } else {
            home.join(".local").join("share").join("slooper")
        }
    }

    #[test]
    fn v1900_only_test_binaries_are_redirected() {
        let yes = [
            "t/citest/deps/slooper-1eb11f5f48bab1c2",
            "t/debug/deps/e2e-df86e1fd58455bcd.exe",
            "t/citest/build/slooper/c67aa79c7b7422ff/out/slooper-c67aa79c7b7422ff",
        ];
        let no = ["/usr/bin/slooper", "t/release/slooper", "bin/slooper-bin", "t/release/examples/plugin_audit"];
        assert!(yes.iter().all(|p| is_test_binary(Path::new(p))));
        assert!(!no.iter().any(|p| is_test_binary(Path::new(p))));
    }

    /// A second copy of this harness is started with a fake account and
    /// seeds the default synth folder, as `Registry::open` does.
    #[test]
    fn v1900_test_run_leaves_the_account_synths_alone() {
        if let Some(home) = std::env::var_os(CHILD).map(PathBuf::from) {
            let dir = crate::synth::default_dir();
            crate::synth::seed_folder(&dir);
            assert!(!dir.starts_with(&home), "synths: {}", dir.display());
            let config = crate::paths::config_dir();
            assert!(!config.starts_with(&home), "config: {}", config.display());
            // A folder the test picks itself is still used.
            let own = home.join("own");
            std::env::set_var(crate::paths::DATA_DIR_ENV, &own);
            assert_eq!(crate::paths::data_dir(), own);
            return;
        }
        let home = std::env::temp_dir().join(format!("v1900-home-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let synths = account_data_dir(&home).join("synths");
        std::fs::create_dir_all(&synths).unwrap();
        std::fs::write(synths.join("piano.rs"), SENTINEL).unwrap();
        let out = std::process::Command::new(std::env::current_exe().expect("harness exe"))
            .args(["--exact", "test_sandbox::tests::v1900_test_run_leaves_the_account_synths_alone"])
            .args(["--nocapture", "--test-threads=1"])
            .env(CHILD, &home)
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env("LOCALAPPDATA", home.join("AppData").join("Local"))
            .env("APPDATA", home.join("AppData").join("Roaming"))
            .env_remove("XDG_DATA_HOME")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("SLOOPER_DATA_DIR")
            .env_remove("SLOOPER_CONFIG_DIR")
            .env_remove("SLOOPER_SYNTHS_DIR")
            .output()
            .expect("spawn harness");
        let log = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        assert_eq!(
            std::fs::read_to_string(synths.join("piano.rs")).unwrap(),
            SENTINEL,
            "a test run rewrote the account's piano.rs\n{log}"
        );
        assert!(out.status.success() && log.contains("1 passed"), "{log}");
        std::fs::remove_dir_all(&home).unwrap();
    }
}
