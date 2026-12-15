//! v298 (IGRAPH-1): the slooper instance registry — sibling-instance
//! DETECTION (docs/INTER-INSTANCE.md § 5).
//!
//! Every running slooper writes `<data_dir>/instances/<pid>.json`
//! (Law 5.2) as soon as its audio backend is live: pid, the ASSIGNED
//! client name after the server rename, backend, version, process start
//! time. Readers (the graph reader in `crate::igraph`) sweep dead entries
//! at every read (Law 5.3): a file whose pid is dead is deleted.
//!
//! Rejected alternatives (one card, per the design's decision style):
//! - named pipe / socket — the in-repo precedent for cross-process
//!   discovery is the `mcp-endpoint.json` file (atomic tmp+rename, pid
//!   inside), and a file carries identity data a mutex cannot;
//! - parsing the client NAME for identity — pipewire-jack's rename
//!   suffix is server-chosen and unpredictable (design spike 3);
//! - the liveness probe is cfg-split (Law 5.3): `/proc` on unix (pid
//!   existence + the stat starttime as the PID-reuse guard); Windows
//!   (v318, IGRAPH-3 § 10.2) `OpenProcess` + `GetExitCodeProcess` +
//!   `GetProcessTimes` creation time — both through the one
//!   [`start_matches`] verdict; the seam is `pid_alive`.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// File-name suffix of the instance files.
const ENTRY_EXT: &str = "json";
/// Tolerance (ms) between the recorded start time and the freshly read
/// `/proc` starttime before an entry is judged stale (PID reuse). The
/// recorded value IS the process starttime read at write time, so a live
/// entry always matches within clock rounding; a reused pid normally
/// lands minutes-to-hours later (pid-space wrap), hence the wide margin.
/// Residual (measured 2026-12-15: ~4.8k serial forks/s here, so a
/// 4194304-pid space wraps in ~14 min, a 32768-pid distro default in
/// ~7 s under a fork storm): an instance that died < 60 s after start,
/// its pid reissued inside that window, reads ALIVE until a later sweep —
/// one stale registry row, never a wrongful delete of a live entry.
/// Boundary pinned by `v318_start_matches_is_the_one_reuse_verdict`.
pub const START_TOLERANCE_MS: u64 = 60_000;

/// One registry entry (`instances/<pid>.json`, Law 5.2's format).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceEntry {
    pub pid: u32,
    /// The ASSIGNED JACK client name (after the server rename), or None
    /// for a non-JACK backend (WASAPI has no client name).
    pub name: Option<String>,
    /// `"jack"` or `"wasapi"`.
    pub backend: String,
    pub version: String,
    /// Process start time, wall-clock millis (the PID-reuse probe
    /// re-reads `/proc/<pid>/stat` and compares against this).
    pub started_at_ms: u64,
}

/// `<data_dir>/instances` — chained single-component joins (the W14
/// mixed-separator trap; `src/mcp/bridge.rs::endpoint_path` precedent).
pub fn instances_dir() -> PathBuf {
    crate::paths::data_dir().join("instances")
}

/// The registry file for `pid`.
#[cfg(test)] // v730: test-only (prod builds paths inline via ENTRY_EXT)
pub fn entry_path(pid: u32) -> PathBuf {
    instances_dir().join(format!("{pid}.{ENTRY_EXT}"))
}

/// Wall-clock millis now.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// This process's start time in wall-clock millis (unix: `/proc/self/stat`
/// field 22 + boot time; Windows: `GetProcessTimes` creation time), or
/// None when unreadable. Recorded INTO entries so the liveness probe is an
/// exact comparison, not a guess.
fn self_start_ms() -> Option<u64> {
    proc_start_ms(std::process::id())
}

/// The ONE liveness verdict shared by both OSes (Law 5.3): the process
/// exists (checked by the caller) and — when its start time is readable —
/// agrees with the recorded one within [`START_TOLERANCE_MS`] (the
/// PID-reuse guard). An unreadable start time is ALIVE: never crash the UI
/// over a probe.
fn start_matches(actual: Option<u64>, recorded: u64) -> bool {
    match actual {
        Some(t) => t.abs_diff(recorded) <= START_TOLERANCE_MS,
        None => true,
    }
}

/// 100-ns ticks between 1601-01-01 (FILETIME epoch) and 1970-01-01.
pub const FILETIME_UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;

/// A Windows FILETIME (100-ns ticks since 1601) as unix wall-clock millis;
/// 0 for a value before the unix epoch (never a panic). Pure + cfg-free so
/// the conversion is pinned on every OS.
pub fn filetime_to_unix_ms(ticks: u64) -> u64 {
    ticks.saturating_sub(FILETIME_UNIX_EPOCH_TICKS) / 10_000
}

/// Parse one entry file's body. Malformed / foreign files are `None`
/// (swept — Law 5.5: the graph shows what IS).
fn parse_entry(text: &str) -> Option<InstanceEntry> {
    let e: InstanceEntry = serde_json::from_str(text).ok()?;
    if e.pid == 0 {
        return None;
    }
    Some(e)
}

/// All well-formed entries in `dir`, sorted by pid (deterministic
/// snapshots for pins). Unreadable files are skipped.
pub fn read_all(dir: &Path) -> Vec<InstanceEntry> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    for ent in rd.filter_map(|e| e.ok()) {
        let name = ent.file_name().to_string_lossy().into_owned();
        let Some(stem) = name.strip_suffix(&format!(".{ENTRY_EXT}")) else {
            continue;
        };
        // Only files named like ours (<pid>.json); tmp droppings and
        // foreign files are left alone here (sweep cleans the former).
        if !stem.parse::<u32>().is_ok() {
            continue;
        }
        let Ok(body) = std::fs::read_to_string(ent.path()) else {
            continue;
        };
        if let Some(e) = parse_entry(&body) {
            out.push(e);
        }
    }
    out.sort_by_key(|e| e.pid);
    out
}

/// Atomic tmp+rename write, 0600 on unix (the `write_endpoint` pattern
/// verbatim — Law 5.2). A reader may see the file at any instant.
pub fn write_entry(dir: &Path, e: &InstanceEntry) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let body = serde_json::to_string(e)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let path = dir.join(format!("{}.{ENTRY_EXT}", e.pid));
    let tmp = dir.join(format!("{}.{ENTRY_EXT}.tmp-{}", e.pid, std::process::id()));
    {
        let mut f = std::fs::File::create(&tmp)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        f.write_all(body.as_bytes())?;
        f.flush()?;
    }
    // std::fs::rename replaces an existing target on both OSes.
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

/// Liveness of one pid (Law 5.3).
///
/// Unix: `/proc/<pid>` exists AND the starttime agrees ([`start_matches`]).
/// Windows (v318, IGRAPH-3 / § 10.2): `OpenProcess` +
/// `GetExitCodeProcess == STILL_ACTIVE` + the `GetProcessTimes` creation
/// time through the SAME [`start_matches`] verdict. A process we cannot
/// open for a reason other than "no such pid" (access denied: another
/// user's instance) exists, so it is ALIVE.
pub fn pid_alive(pid: u32, started_at_ms: u64) -> bool {
    #[cfg(unix)]
    {
        if !Path::new(&format!("/proc/{pid}")).exists() {
            return false;
        }
        start_matches(proc_start_ms(pid), started_at_ms)
    }
    #[cfg(windows)]
    {
        win_pid_alive(pid, started_at_ms)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (pid, started_at_ms);
        true
    }
}

/// Windows probe body (the seam of § 10.2).
#[cfg(windows)]
fn win_pid_alive(pid: u32, started_at_ms: u64) -> bool {
    use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, STILL_ACTIVE};
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let h = match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(h) => h,
        // Exists but not ours to open => alive (cannot verify start time).
        Err(e) => return e.code() == ERROR_ACCESS_DENIED.to_hresult(),
    };
    let mut code = 0u32;
    let running = unsafe { GetExitCodeProcess(h, &mut code) }.is_ok()
        && code == STILL_ACTIVE.0 as u32;
    let start = if running { win_start_ms(h) } else { None };
    let _ = unsafe { CloseHandle(h) };
    running && start_matches(start, started_at_ms)
}

/// Creation time of an open process handle in unix millis.
#[cfg(windows)]
fn win_start_ms(h: windows::Win32::Foundation::HANDLE) -> Option<u64> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::GetProcessTimes;
    let (mut c, mut x, mut k, mut u) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    unsafe { GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u) }.ok()?;
    let ticks = ((c.dwHighDateTime as u64) << 32) | c.dwLowDateTime as u64;
    Some(filetime_to_unix_ms(ticks))
}

/// Windows: creation time of `pid` in unix millis. None when unreadable.
#[cfg(windows)]
pub(crate) fn proc_start_ms(pid: u32) -> Option<u64> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let t = win_start_ms(h);
    let _ = unsafe { CloseHandle(h) };
    t
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn proc_start_ms(_pid: u32) -> Option<u64> {
    None
}

/// Unix: starttime of `pid` in wall-clock millis — `/proc/<pid>/stat`
/// field 22 (ticks since boot) + boot wall time. None when unreadable.
#[cfg(unix)]
pub(crate) fn proc_start_ms(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The comm field can contain spaces and parens: cut at the LAST ") ".
    let rest = stat.rsplit_once(") ").map(|(_, r)| r)?;
    // After state (field 3): field 22 = index 19 in the remainder.
    let f: Vec<&str> = rest.split_whitespace().collect();
    let ticks: u64 = f.get(19)?.parse().ok()?;
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    let hz = if hz > 0 { hz as u64 } else { 100 };
    let up = std::fs::read_to_string("/proc/uptime").ok()?;
    let up_s: f64 = up.split_whitespace().next()?.parse().ok()?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_millis() as u64;
    let boot_ms = now.saturating_sub((up_s * 1000.0) as u64);
    Some(boot_ms.saturating_add(ticks * 1000 / hz))
}

/// v318 (IGRAPH-3, Law 10.1): write THIS process's registry entry and
/// sweep dead ones — the ONE announce path for every backend (JACK passes
/// its assigned client name, WASAPI has none: `name: None`). Failures
/// log and move on; the registry never blocks audio startup.
pub fn announce(backend: &str, name: Option<String>) -> InstanceEntry {
    let entry = InstanceEntry {
        pid: std::process::id(),
        name,
        backend: backend.into(),
        version: env!("CARGO_PKG_VERSION").into(),
        started_at_ms: self_start_ms().unwrap_or_else(now_ms),
    };
    announce_in(&instances_dir(), &entry);
    entry
}

/// [`announce`] against an explicit dir (pins use a scratch dir).
fn announce_in(dir: &Path, entry: &InstanceEntry) {
    if let Err(e) = write_entry(dir, entry) {
        eprintln!("[slooper] instance registry write failed: {e}");
    }
    sweep(dir);
}

/// Sweep: delete entries whose pid is dead plus malformed own-named
/// droppings; return the survivors (sorted by pid). Called at startup
/// AND at every registry read (Laws 5.2 / 5.5).
pub fn sweep(dir: &Path) -> Vec<InstanceEntry> {
    let all = read_all(dir);
    let mut alive = Vec::new();
    for e in all {
        // Re-stat the file: it may have been replaced between read and
        // probe (a sibling re-writing its own entry).
        let path = dir.join(format!("{}.{ENTRY_EXT}", e.pid));
        if pid_alive(e.pid, e.started_at_ms) {
            alive.push(e);
        } else {
            let _ = std::fs::remove_file(&path);
        }
    }
    // Malformed own-named files (never parsed) go too — foreign files
    // and tmp droppings (different suffix shape) are never touched.
    if let Ok(rd) = std::fs::read_dir(dir) {
        let keep: std::collections::HashSet<u32> = alive.iter().map(|e| e.pid).collect();
        for ent in rd.filter_map(|e| e.ok()) {
            let name = ent.file_name().to_string_lossy().into_owned();
            let Some(stem) = name.strip_suffix(&format!(".{ENTRY_EXT}")) else {
                continue;
            };
            if !stem.parse::<u32>().is_ok() {
                continue;
            }
            let pid: u32 = stem.parse().unwrap();
            if keep.contains(&pid) {
                continue;
            }
            let body = std::fs::read_to_string(ent.path()).unwrap_or_default();
            if parse_entry(&body).is_none() {
                let _ = std::fs::remove_file(ent.path());
            }
        }
    }
    alive
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("sp-v298-reg-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn ent(pid: u32, name: Option<&str>) -> InstanceEntry {
        InstanceEntry {
            pid,
            name: name.map(|s| s.to_string()),
            backend: "jack".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            started_at_ms: now_ms(),
        }
    }

    #[test]
    fn v298_registry_roundtrip_and_dir() {
        let d = tmpdir("rt");
        let e = ent(4242, Some("slooper-115"));
        write_entry(&d, &e).unwrap();
        let p = d.join(format!("4242.{ENTRY_EXT}"));
        assert!(p.is_file(), "entry file is <pid>.json");
        assert_eq!(read_all(&d), vec![e.clone()]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let m = std::fs::metadata(&p).unwrap().permissions().mode();
            assert_eq!(m & 0o777, 0o600, "registry files are 0600 on unix");
        }
        write_entry(&d, &ent(4243, Some("slooper"))).unwrap();
        assert_eq!(
            read_all(&d).iter().map(|e| e.pid).collect::<Vec<_>>(),
            vec![4242, 4243],
            "read_all is pid-sorted"
        );
        // The registry dir hangs off data_dir with chained joins.
        assert!(instances_dir().ends_with("instances"));
        assert_eq!(entry_path(9).parent().unwrap(), &instances_dir());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn v298_registry_sweep_deletes_dead_pids_keeps_live() {
        let d = tmpdir("sweep");
        let mut me = ent(std::process::id(), Some("slooper"));
        // The live entry must carry the REAL start time: the pid-reuse
        // guard (±60 s) rightly rejects a "started just now" claim for a
        // test process that has been running for minutes (CI: 800 s).
        me.started_at_ms = self_start_ms().expect("self starttime readable");
        // A pid that cannot be alive: Linux caps pids at 2^22 (kernel
        // PID_MAX_LIMIT; pid_max measured 4194304) so 2^31-2 is out of
        // range. v318: the Windows probe is real (OpenProcess ->
        // invalid-parameter => dead), so the dead-pid half of this pin
        // runs on BOTH OSes.
        let dead_pid = 0x7FFF_FFFE_u32;
        write_entry(&d, &me).unwrap();
        assert!(!pid_alive(dead_pid, now_ms()));
        write_entry(&d, &ent(dead_pid, Some("slooper-1"))).unwrap();
        std::fs::write(d.join("garbage.txt"), b"nope").unwrap();
        // Foreign shapes (non-numeric stem): NEVER ours to delete.
        std::fs::write(d.join("junk-note.json"), b"{not json").unwrap();
        // Own-named but malformed (numeric stem): swept.
        std::fs::write(d.join("555.json"), b"{not json").unwrap();
        std::fs::write(d.join("9999.json.tmp-1"), b"tmp dropping").unwrap();
        let alive = sweep(&d);
        let me_pid = me.pid;
        assert_eq!(alive, vec![me], "only the live pid survives");
        assert!(d.join(format!("{me_pid}.{ENTRY_EXT}")).exists(), "live entry kept");
        assert!(!d.join(format!("{dead_pid}.{ENTRY_EXT}")).exists(), "dead pid swept");
        assert!(d.join("garbage.txt").is_file(), "foreign files untouched");
        assert!(
            d.join("junk-note.json").is_file(),
            "non-numeric-stem files are foreign, never touched"
        );
        assert!(!d.join("555.json").exists(), "malformed own-named file swept");
        assert!(
            d.join("9999.json.tmp-1").is_file(),
            "tmp droppings (other suffix shape) untouched"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn v298_registry_parse_rejects_foreign_shapes() {
        assert!(parse_entry(
            r#"{"pid":0,"name":null,"backend":"jack","version":"1","started_at_ms":1}"#
        )
        .is_none());
        assert!(parse_entry("[]").is_none());
        let e = parse_entry(
            r#"{"pid":7,"name":"slooper-115","backend":"jack","version":"0.22.0","started_at_ms":9}"#,
        )
        .unwrap();
        assert_eq!((e.pid, e.name.as_deref()), (7, Some("slooper-115")));
        // A name-less (WASAPI-shaped) entry still parses (v318 writes them).
        assert!(parse_entry(
            r#"{"pid":7,"name":null,"backend":"wasapi","version":"0.22.0","started_at_ms":9}"#
        )
        .is_some());
    }

    #[test]
    fn v298_registry_pid_reuse_guard() {
        // The recorded start time IS /proc/self/stat's starttime, so the
        // self-probe must agree exactly (within clock rounding).
        let t = self_start_ms().expect("self starttime readable");
        assert!(pid_alive(std::process::id(), t));
        // A start time far off (pid reuse) marks the entry stale even
        // while the pid exists.
        assert!(!pid_alive(std::process::id(), t.saturating_sub(10 * 60_000)));
        assert!(!pid_alive(std::process::id(), t.saturating_add(10 * 60_000)));
        // A recorded start of 0 means "never recorded" (corrupt entry):
        // with a real starttime on file it can never match -> stale.
        assert!(!pid_alive(std::process::id(), 0));
    }
    // ---------------- v318 (IGRAPH-3, card t_d73a6666) ----------------
    //
    // Windows adaptation: sibling detection through the registry for the
    // WASAPI backend (no server graph exists), a real OpenProcess liveness
    // probe, and honest degradation (the view itself is pinned by the
    // v301_igraph_wasapi_* family).

    /// The FILETIME -> unix-ms conversion the Windows probe leans on is
    /// pure, so it is pinned on every OS.
    #[test]
    fn v318_filetime_converts_to_unix_millis() {
        assert_eq!(filetime_to_unix_ms(FILETIME_UNIX_EPOCH_TICKS), 0, "the unix epoch");
        // 2001-09-09 01:46:40 UTC = unix 1_000_000_000 s.
        assert_eq!(
            filetime_to_unix_ms(FILETIME_UNIX_EPOCH_TICKS + 1_000_000_000 * 10_000_000),
            1_000_000_000_000
        );
        // 100-ns ticks truncate to whole millis.
        assert_eq!(filetime_to_unix_ms(FILETIME_UNIX_EPOCH_TICKS + 19_999), 1);
        // Pre-epoch / zero never underflows or panics.
        assert_eq!(filetime_to_unix_ms(0), 0);
    }

    /// The shared PID-reuse verdict: unreadable start = alive (never crash
    /// the UI over a probe); inside tolerance = alive; beyond = reused pid.
    #[test]
    fn v318_start_matches_is_the_one_reuse_verdict() {
        assert!(start_matches(None, 123), "unreadable => alive");
        assert!(start_matches(Some(1_000_000), 1_000_000));
        assert!(start_matches(Some(1_000_000 + START_TOLERANCE_MS), 1_000_000));
        assert!(!start_matches(Some(1_000_000 + START_TOLERANCE_MS + 1), 1_000_000));
        assert!(!start_matches(Some(1_000_000), 1_000_000 + START_TOLERANCE_MS + 1));
    }

    /// Liveness on the REAL OS probe (unix /proc, Windows OpenProcess):
    /// this very process is alive against its own start time, dead against
    /// a start time minutes off (pid reuse), and an impossible pid is dead.
    #[test]
    fn v318_pid_alive_probe_is_real_on_both_os() {
        let t = self_start_ms().expect("own start time readable on this OS");
        assert!(pid_alive(std::process::id(), t), "self is alive");
        assert!(!pid_alive(std::process::id(), t.saturating_sub(10 * 60_000)), "reused (older record)");
        assert!(!pid_alive(std::process::id(), t.saturating_add(10 * 60_000)), "reused (newer record)");
        assert!(!pid_alive(0x7FFF_FFFE, t), "impossible pid is dead");
        // The recorded start of a live process is wall-clock-sane (after
        // 2020, not in the future): a mis-scaled FILETIME would fail this.
        assert!(t > 1_577_836_800_000 && t <= now_ms() + START_TOLERANCE_MS, "start {t} is a real wall-clock time");
    }

    /// A WASAPI instance announces itself: name-less entry, backend
    /// "wasapi", real pid/version — and a sibling reading the registry
    /// sees exactly that (no fabricated name or graph data).
    #[test]
    fn v318_wasapi_announce_writes_a_nameless_entry() {
        let d = tmpdir("wasapi");
        let e = InstanceEntry {
            pid: std::process::id(),
            name: None,
            backend: "wasapi".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            started_at_ms: self_start_ms().unwrap(),
        };
        announce_in(&d, &e);
        let seen = sweep(&d);
        assert_eq!(seen, vec![e], "the live wasapi entry survives the sweep and reads back");
        assert!(seen[0].name.is_none() && seen[0].backend == "wasapi");
        std::fs::remove_dir_all(&d).ok();
    }

    /// The announce path is wired into BOTH backends' entry points (Law
    /// 10.1) — ACTIVE call lines only (a commented call keeps a contains
    /// pin green), needles split so this literal is not its own hit.
    #[test]
    fn v318_both_backends_announce_through_the_one_registry_path() {
        fn active(src: &str, needle: &str) -> bool {
            src.lines().any(|l| {
                let t = l.trim_start();
                l.contains(needle) && !t.starts_with("//")
            })
        }
        let w = include_str!("audio/wasapi.rs");
        let j = include_str!("audio/jack.rs");
        assert!(active(w, concat!("instances::announce(", "\"wasapi\", None)")), "WASAPI run entry announces");
        assert!(active(j, concat!("instances::announce(", "\"jack\"")), "JACK activation announces");
        // The WASAPI announce sits after Evt::Ready's sample-rate setup but
        // before the manager loop state is built (once per run entry).
        let a = w.find(concat!("instances::announce(", "\"wasapi\"")).unwrap();
        let s = w.find("let mut session = WasapiSession").unwrap();
        assert!(a < s, "announced before the session loop starts");
        // No jack vocabulary leaked into the Windows backend file by this seam.
        assert!(!w[a.saturating_sub(300)..a + 200].to_lowercase().contains("jack_"));
    }

    /// v730 (card t_9daebdd8) core-data dead-pub-surface pin: items with
    /// ZERO callers outside their own file stay crate-private (a `pub` on
    /// them is the invisible-surface mechanism that hid dead code), the
    /// dead `Config::midi_bind` accessor stays deleted (the ui binds by
    /// slot, `App::midi_bind_at`), and the four test-only seams stay
    /// `cfg(test)`-gated. Needles are concat-split so this literal never
    /// matches itself; each polarity is checked on its own file.
    #[test]
    fn v730_core_data_dead_pub_surface_stays_closed() {
        let ports = include_str!("ports.rs");
        let paths = include_str!("paths.rs");
        let inst = include_str!("instances.rs");
        let ft = include_str!("frametime.rs");
        let auto = include_str!("automation.rs");
        let cfg = include_str!("config.rs");
        let proj = include_str!("project.rs");
        let wake = include_str!("wake.rs");
        let not_pub = |src: &str, kind: &str, name: &str| {
            let needle = format!("{}{} {}", "pub ", kind, name);
            assert!(!src.contains(&needle), "{needle} must stay crate-private (v730)");
            let own = format!("{} {}", kind, name);
            assert!(src.contains(&own), "{kind} {name} must still exist");
        };
        for n in [
            "compute_hidden(", "enabled_cards(", "parse_pactl_cards(", "pw_devices(",
            "parse_pw_devices(", "pw_nodes(", "parse_pw_nodes(", "card_key_from_node(",
            "disabled_cards(", "enable_argv(",
        ] {
            not_pub(ports, "fn", n);
        }
        for n in ["self_start_ms(", "start_matches(", "parse_entry(", "announce_in("] {
            not_pub(inst, "fn", n);
        }
        not_pub(inst, "const", "ENTRY_EXT");
        not_pub(inst, "const", "START_TOLERANCE_MS");
        not_pub(paths, "const", "CONFIG_DIR_ENV");
        not_pub(paths, "fn", "home_dir(");
        not_pub(ft, "fn", "ui_mark(");
        not_pub(ft, "fn", "ui_mark_out(");
        not_pub(auto, "const", "PRESET_DIR");
        not_pub(auto, "fn", "preset_path(");
        not_pub(cfg, "fn", "drop_foreign_paths(");
        // Deleted (zero callers anywhere): the Config accessor.
        assert!(!cfg.contains(&format!("{}{}", "pub fn midi_", "bind(&self")), "dead accessor back");
        // Test-only seams stay gated.
        let gated = |src: &str, sig: &str| {
            let i = src.find(sig).unwrap_or_else(|| panic!("{sig} missing"));
            let head = &src[..i];
            let prev: Vec<&str> = head.lines().rev().take(3).collect();
            assert!(prev.iter().any(|l| l.contains("cfg(test)")), "{sig} lost its cfg(test) gate");
        };
        gated(proj, &format!("{}{}", "pub fn set_follow_", "default("));
        gated(paths, &format!("{}{}", "pub fn impulses_", "dir("));
        gated(inst, &format!("{}{}", "pub fn entry_", "path("));
        gated(wake, &format!("{}{}", "pub fn pi", "ngs("));
    }
}
