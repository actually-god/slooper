//! Test-only: effect builds shared by every [`super::Registry`] in one test
//! process. Most effect tests open a registry on a new folder just to get a
//! working effect, and each new folder used to cost ~24 rustc runs.
//!
//! A build is reused only for the exact same file name, script text and
//! `effect_api.rs` text, so an edited script always compiles. Failed builds
//! are never kept. The cache lives in this process only, so a different
//! compiler or different rustc flags can never meet an old build.
//!
//! Every folder gets its own COPY: dlopen treats a hard link as the same
//! library, which would share the effect's statics between tests.
//!
//! Tests about compiling itself use [`super::Registry::real_builds`]: rustc
//! runs for their own scripts, and only the bundled effects are shared.

use super::{compile_effect, API_FILE, EXAMPLES};
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// File name, script text, API text.
type Key = (OsString, Vec<u8>, Vec<u8>);

/// Script -> bytes of its library (4-5 MB each on Linux).
static BUILDS: Mutex<Option<HashMap<Key, Arc<Vec<u8>>>>> = Mutex::new(None);

/// Same contract as [`compile_effect`].
pub(super) fn build(src: &Path, out: &Path) -> Result<(), String> {
    let Ok(text) = std::fs::read(src) else {
        return compile_effect(src, out); // reports the missing file
    };
    let api = std::fs::read(src.with_file_name(API_FILE)).unwrap_or_default();
    let key = (src.file_name().unwrap_or_default().to_owned(), text, api);
    let known = BUILDS.lock().unwrap().get_or_insert_default().get(&key).cloned();
    if known.is_some_and(|lib| store(&lib, out).is_ok()) {
        return Ok(());
    }
    compile_effect(src, out)?;
    if let Ok(lib) = std::fs::read(out) {
        BUILDS.lock().unwrap().get_or_insert_default().insert(key, Arc::new(lib));
    }
    Ok(())
}

/// [`build`] for an unmodified bundled effect, rustc for any other script.
/// The template counts as a test's own script.
pub(super) fn build_own(src: &Path, out: &Path) -> Result<(), String> {
    let bundled = EXAMPLES.iter().any(|(name, text)| {
        src.file_name().is_some_and(|f| f == *name) && std::fs::read(src).is_ok_and(|s| s == text.as_bytes())
    });
    if bundled {
        build(src, out)
    } else {
        compile_effect(src, out)
    }
}

/// Same lock and staging file as a real compile of `out`.
fn store(lib: &[u8], out: &Path) -> std::io::Result<()> {
    let mu = crate::scriptbuild::compile_mutex_for(out);
    let _serial = mu.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = crate::paths::build_sidecar(out, "tmp");
    std::fs::write(&tmp, lib)?;
    std::fs::rename(&tmp, out)
}

#[cfg(test)]
mod tests {
    use super::super::{rustc_available, Registry, API_SRC, TEMPLATE_SRC};
    use super::*;
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime};

    /// A folder with one script, stamped `age` seconds after the epoch.
    fn folder(tag: &str, script: &str, age: u64) -> PathBuf {
        let d = std::env::temp_dir().join(format!("slooper-v1840-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let src = d.join("v1840fx.rs");
        std::fs::write(&src, script).unwrap();
        let f = std::fs::OpenOptions::new().write(true).open(&src).unwrap();
        f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000 + age)).unwrap();
        d
    }

    /// Scan the folder and return the effect's declared name.
    fn scan(mut reg: Registry) -> String {
        reg.rescan();
        reg.desc("v1840fx").expect("v1840fx loads").name.clone()
    }

    /// The library a first scan of this folder built for one script.
    fn artifact(dir: &Path, stem: &str) -> Vec<u8> {
        let mut built = std::fs::read_dir(dir.join(".build")).unwrap().flatten().map(|e| e.path()).filter(|p| {
            // By extension: MSVC leaves .lib/.pdb files beside the library.
            p.extension().is_some_and(|x| x == crate::paths::dylib_ext())
                && p.file_name().unwrap().to_string_lossy().starts_with(&format!("{stem}-"))
        });
        let lib = built.next().expect("a built library");
        assert!(built.next().is_none(), "a first scan builds one library");
        std::fs::read(lib).unwrap()
    }

    /// The crate name carries the script's mtime stamp and rustc embeds it:
    /// real compiles of these folders differ, so equal bytes = reused build.
    #[test]
    fn v1840_same_script_reuses_the_build_and_real_builds_opts_out() {
        if !rustc_available() {
            return;
        }
        let dirs = [("one", 1), ("two", 2), ("real", 3)].map(|(t, age)| folder(t, TEMPLATE_SRC, age));
        scan(Registry::open(dirs[0].clone()));
        scan(Registry::open(dirs[1].clone()));
        scan(Registry::open(dirs[2].clone()).real_builds());
        let [one, two, real] = [0, 1, 2].map(|i| artifact(&dirs[i], "v1840fx"));
        assert!(one == two, "the same script in a new folder must reuse the build");
        assert!(one != real, "real_builds() must run rustc for the test's own script");
        let [shared, bundled] = [0, 2].map(|i| artifact(&dirs[i], "crush"));
        assert!(shared == bundled, "real_builds() must reuse the bundled effects");
        for d in dirs {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn v1840_changed_script_never_loads_an_old_build() {
        if !rustc_available() {
            return;
        }
        // Same stem, size and mtime: only the text tells the two apart.
        let edited = TEMPLATE_SRC.replace("Template Tremolo", "Template Edited!");
        assert_ne!(edited, TEMPLATE_SRC);
        assert_eq!(edited.len(), TEMPLATE_SRC.len());
        let a = folder("chg-a", TEMPLATE_SRC, 9);
        let b = folder("chg-b", &edited, 9);
        assert_eq!(scan(Registry::open(a.clone())), "Template Tremolo");
        assert_eq!(scan(Registry::open(b.clone())), "Template Edited!");
        // And an edit inside a folder that is already built.
        std::fs::write(a.join("v1840fx.rs"), format!("{edited}\n")).unwrap();
        assert_eq!(scan(Registry::open(a.clone())), "Template Edited!");
        for d in [a, b] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// The API file is included into every script, so it is part of the build.
    #[test]
    fn v1840_changed_api_and_failed_builds_compile_again() {
        if !rustc_available() {
            return;
        }
        let dir = folder("api", TEMPLATE_SRC, 1);
        let src = dir.join("v1840fx.rs");
        let out = |n: &str| dir.join(format!("{n}.{}", crate::paths::dylib_ext()));
        std::fs::write(dir.join(API_FILE), API_SRC).unwrap();
        build(&src, &out("good")).unwrap();
        std::fs::write(dir.join(API_FILE), "this is not rust").unwrap();
        for n in ["bad1", "bad2"] {
            let e = build(&src, &out(n)).unwrap_err();
            assert!(e.contains("compile failed"), "{e}");
            assert!(!out(n).exists());
        }
        std::fs::write(dir.join(API_FILE), API_SRC).unwrap();
        build(&src, &out("again")).unwrap();
        assert!(out("again").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
