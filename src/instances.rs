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
//!   gets an honest stub until IGRAPH-3 lands the OpenProcess probe
//!   (§ 10.2) — the seam is this one function.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// File-name suffix of the instance files.
pub const ENTRY_EXT: &str = "json";
/// Tolerance (ms) between the recorded start time and the freshly read
/// `/proc` starttime before an entry is judged stale (PID reuse). The
/// recorded value IS the process starttime read at write time, so a live
/// entry always matches within clock rounding; a reused pid lands
/// minutes-to-hours later (pid-space wrap), hence the wide margin.
pub const START_TOLERANCE_MS: u64 = 60_000;

/// One registry entry (`instances/<pid>.json`, Law 5.2's format).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceEntry {
    pub pid: u32,
    /// The ASSIGNED JACK client name (after the server rename), or None
    /// for a non-JACK backend (WASAPI — IGRAPH-3 fills it in).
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

/// This process's start time in wall-clock millis (`/proc/self/stat`
/// field 22 + boot time), or None when unreadable. Recorded INTO
/// entries so the liveness probe is an exact comparison, not a guess.
#[cfg(unix)]
pub fn self_start_ms() -> Option<u64> {
    proc_start_ms(std::process::id())
}

/// Parse one entry file's body. Malformed / foreign files are `None`
/// (swept — Law 5.5: the graph shows what IS).
pub fn parse_entry(text: &str) -> Option<InstanceEntry> {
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
/// Unix: `/proc/<pid>` exists AND — when the starttime is readable — it
/// agrees with the recorded `started_at_ms` within [`START_TOLERANCE_MS`]
/// (the PID-reuse guard). An unreadable starttime is treated as ALIVE:
/// never crash the UI over a probe.
///
/// Windows: honest stub — pid existence cannot be probed without the
/// `windows` crate's threading feature; IGRAPH-3 (§ 10.2) replaces this
/// with `OpenProcess` + creation-time comparison. Until then entries are
/// kept (the registry self-heals when that lands).
pub fn pid_alive(pid: u32, started_at_ms: u64) -> bool {
    #[cfg(unix)]
    {
        if !Path::new(&format!("/proc/{pid}")).exists() {
            return false;
        }
        match proc_start_ms(pid) {
            Some(t) => t.abs_diff(started_at_ms) <= START_TOLERANCE_MS,
            None => true,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (pid, started_at_ms);
        true // IGRAPH-3: OpenProcess + GetProcessTimes creation-time check
    }
}

/// Unix: starttime of `pid` in wall-clock millis — `/proc/<pid>/stat`
/// field 22 (ticks since boot) + boot wall time. None when unreadable.
#[cfg(unix)]
fn proc_start_ms(pid: u32) -> Option<u64> {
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
        #[allow(unused_mut)] // mutated on unix only (Windows probe is the IGRAPH-3 stub)
        let mut me = ent(std::process::id(), Some("slooper"));
        // The live entry must carry the REAL start time: the pid-reuse
        // guard (±60 s) rightly rejects a "started just now" claim for a
        // test process that has been running for minutes (CI: 800 s).
        #[cfg(unix)]
        {
            me.started_at_ms = self_start_ms().expect("self starttime readable");
        }
        // A pid that can never be alive: near the top of the pid space,
        // 2^31-2 is never a live pid in practice. The Windows liveness
        // probe is the IGRAPH-3 stub (always alive), so the dead-pid half
        // of this pin is unix-only; the shape-sweep half runs everywhere.
        let dead_pid = 0x7FFF_FFFE_u32;
        write_entry(&d, &me).unwrap();
        #[cfg(unix)]
        {
            assert!(!pid_alive(dead_pid, now_ms()));
            write_entry(&d, &ent(dead_pid, Some("slooper-1"))).unwrap();
        }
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
        #[cfg(unix)]
        assert!(!d.join(format!("{dead_pid}.{ENTRY_EXT}")).exists(), "dead pid swept");
        let _ = dead_pid;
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
        // A name-less (WASAPI-shaped) entry still parses (IGRAPH-3).
        assert!(parse_entry(
            r#"{"pid":7,"name":null,"backend":"wasapi","version":"0.22.0","started_at_ms":9}"#
        )
        .is_some());
    }

    #[cfg(unix)]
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
}