//! JACK / PipeWire-JACK audio backend shim (Linux, PRIMARY OS).
//!
//! WINDOWS-PORT W5: ALL jack-crate vocabulary of the audio module lives in
//! this file (cfg'd out on Windows, where `wasapi.rs` provides the same `run`
//! entry point). Everything shared — `Cmd`/`Evt`, `Backend`, `Engine`,
//! `Proc::process_block`, `manager_loop`, `new_proc` — is in `mod.rs`; the
//! device-side contract is documented in `src/backend.rs` and on
//! `super::ManagerBackend`.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;

use ::jack::jack_sys as j;
use ::jack::{
    AsyncClient, AudioIn, AudioOut, Client, ClientOptions, ClientStatus, Control, MidiIn,
    NotificationHandler, Port, PortFlags, PortId, ProcessHandler, ProcessScope,
};

use super::*;
use super::rt_recovery;

pub const CLIENT_NAME: &str = "slooper";
const MIDI_PORT_SHORT: &str = "midi_in";
/// v298 (IGRAPH-1, Law 8.2): the graph read is capped at one per second
/// while the window is open — a registration storm must not turn into an
/// IPC flood (the v224 coalescing spirit).
const GRAPH_READ_INTERVAL_MS: u64 = 1000;

// one bundle per RT thread: command/event channels, master gain, transport
// mirrors and the v39 meter taps — every handle `run` owns for its lifetime.
// W12g: the channel ends come by reference (the Windows switch loop may call
// run again with the same ones); the Arcs are re-cloned per dispatch. The
// verdict tells that loop to park (`Unavailable` after an honest report),
// re-dispatch (`Switch`), or leave (`Quit` — also the null-audio path, so
// headless tests see the identical thread-death they always did).
#[allow(clippy::too_many_arguments)]
pub fn run(
    cmd_rx: &Receiver<Cmd>,
    evt_tx: &EvtTx,
    gain: Arc<AtomicU32>,
    peak: Arc<AtomicU32>,
    meter: Arc<crate::meter::MeterRing>,
    xruns: Arc<AtomicU64>,
    midi_drops: Arc<AtomicU64>,
    rt: Arc<RtStats>,
    engine: Arc<Engine>,
) -> ManagerExit {
    // Test-only kill switch: headless GUI tests must not open PipeWire-JACK
    // clients at all. Spawning and closing dozens of clients per suite races
    // libpipewire's own callback threads during teardown (UAF inside the
    // client library, reported as glibc heap corruption), and none of that
    // surface is what a headless UI test exercises. Behaves exactly like the
    // "no JACK server" path below.
    if std::env::var("SLOOPER_NULL_AUDIO").is_ok() {
        let _ = evt_tx.send(Evt::Unavailable("null audio (SLOOPER_NULL_AUDIO)".into()));
        return ManagerExit::Quit;
    }
    // W12f: on Windows EVERY entry into jack-sys triggers its dlopen, and
    // the lazy loader PANICS when the bare name (JACK_LIB) fails to
    // resolve — so an explicit-JACK choice without a discovered DLL must
    // report, never call. (Auto-selection only routes here after
    // discovery succeeded, so this is exactly the "user chose JACK and
    // JACK went away" path.)
    #[cfg(windows)]
    if dll::found().is_none() {
        let msg = format!(
            "native JACK selected but {} was not found — install jack for Windows \
             (jackbuilds), set SLOOPER_JACK_DLL, or choose WASAPI in \
             Settings > AUDIO BACKEND",
            dll::dll_name()
        );
        eprintln!("[slooper] {msg}");
        let _ = evt_tx.send(Evt::Unavailable(msg));
        return ManagerExit::Unavailable;
    }
    // Output slots carry independent L / R bits (see `Cmd::Apply`).
    let mask_in = Arc::new(AtomicU64::new(0));
    let mask_out_l = Arc::new(AtomicU64::new(0));
    let mask_out_r = Arc::new(AtomicU64::new(0));
    // v118 liveness slots: created ONCE per manager thread and re-handled
    // into every rebuild. The RT shim bumps `liveness` entering and leaving
    // each audio block (odd = inside, v1550);
    // the server's shutdown notification latches `server_dead`. The idle
    // tick watches both (pure rule: `rt_recovery::jack_beat`).
    let liveness = Arc::new(AtomicU64::new(0));
    let server_dead = Arc::new(AtomicBool::new(false));
    // v224 (OPT-R2): port-push coalescing slot. Registration notifications
    // from JACK's client-notification thread ONLY mark this flag; the
    // manager's idle tick drains it into one full Evt::Ports. A PipeWire
    // graph storm (browser tabs churning ports) then costs O(ticks)
    // enumerations instead of O(events), and the hidden-clients lookups
    // (pactl + 2× pw-cli spawns) never run off the notify thread.
    let ports_dirty = Arc::new(AtomicBool::new(false));
    let ctx = RecoverCtx {
        gain,
        peak,
        meter,
        midi_drops,
        xruns,
        rt,
        engine: engine.clone(),
        mask_in: mask_in.clone(),
        mask_out_l: mask_out_l.clone(),
        mask_out_r: mask_out_r.clone(),
        liveness: liveness.clone(),
        server_dead: server_dead.clone(),
        ports_dirty: ports_dirty.clone(),
    };
    let active = match bring_up(evt_tx, &ctx) {
        Ok(a) => a,
        Err(BringUpErr::NoServer(msg)) => {
            let msg = format!("No JACK/PipeWire-JACK server available: {msg}");
            eprintln!("[slooper] {}", msg);
            let _ = evt_tx.send(Evt::Unavailable(msg));
            return ManagerExit::Unavailable;
        }
        Err(BringUpErr::Setup(msg)) => {
            let _ = evt_tx.send(Evt::Error(msg));
            return ManagerExit::Unavailable;
        }
    };
    let sample_rate = active.as_client().sample_rate();
    announce_live(active.as_client(), evt_tx);

    // Remote MIDI sources currently wired into our midi_in port. Devices often
    // reappear on a fresh port name every connect, so this set is re-derived
    // periodically and on registration events (see rescan_midi_sources).
    let midi_sources: Vec<String> = Vec::new();

    // What each slot is currently connected to (manager-thread state only).
    let cur_in: Vec<Option<String>> = vec![None; MAX_SLOTS];
    let cur_out: Vec<Option<(String, u8)>> = vec![None; MAX_SLOTS];

    let mut session = JackSession {
        client: Some(active),
        cur_in,
        cur_out,
        mask_in,
        mask_out_l,
        mask_out_r,
        midi_sources,
        liveness,
        server_dead,
        ports_dirty,
        graph_watch: false,
        graph_due: false,
        last_graph_ms: 0,
        desired: None,
        loss: rt_recovery::JackLoss::new(0),
        t0: std::time::Instant::now(),
        recover: Some(ctx),
    };
    let exit = super::manager_loop(cmd_rx, evt_tx, &engine, sample_rate, &mut session);
    session.teardown();
    exit
}

/// The patch the user last asked for, kept so a server-loss rebuild can
/// replay it through the real apply seam (v118 R4): input port names +
/// (output port name, L/R route bitmask) pairs — same shapes `apply` takes.
type Patch = (Vec<String>, Vec<(String, u8)>);

/// Everything a rebuilt client needs, owned by the session so `idle` can
/// re-run the bootstrap without access to `run`'s locals (v118). Masks are
/// shared (not re-made): the live Proc and `apply_layout` must keep seeing
/// the same slots across rebuilds — rebuild zeroes and re-establishes them.
struct RecoverCtx {
    gain: Arc<AtomicU32>,
    peak: Arc<AtomicU32>,
    meter: Arc<crate::meter::MeterRing>,
    midi_drops: Arc<AtomicU64>,
    xruns: Arc<AtomicU64>,
    /// v306: served-block timing counters for `backend.stats` (into the
    /// ProcessHandler; survives server-loss rebuilds — same Arc).
    rt: Arc<RtStats>,
    engine: Arc<Engine>,
    mask_in: Arc<AtomicU64>,
    mask_out_l: Arc<AtomicU64>,
    mask_out_r: Arc<AtomicU64>,
    liveness: Arc<AtomicU64>,
    server_dead: Arc<AtomicBool>,
    ports_dirty: Arc<AtomicBool>,
}

/// `bring_up` failure stage. The distinction drives the v118 budget:
/// `NoServer` means the reconnect PROBE itself failed (server absent —
/// retry forever, paced), `Setup` means the server answered but the
/// client could not come up (budgeted).
enum BringUpErr {
    NoServer(String),
    Setup(String),
}

/// THE client bootstrap (v118 consolidation): fresh client -> register the
/// fixed slot pool + MIDI port -> activate with handlers sharing the
/// session's liveness slots. ONE entry for first boot AND every
/// post-server-loss rebuild, so the reconnect can never drift from the
/// boot path (the unique-call-site pins v118/w5 enforce it). Registration
/// order and failure wording match the pre-v118 `run` byte-for-byte.
fn bring_up(
    evt_tx: &EvtTx,
    ctx: &RecoverCtx,
) -> Result<AsyncClient<Notif, JackProc>, BringUpErr> {
    let RecoverCtx {
        gain,
        peak,
        meter,
        midi_drops,
        xruns,
        rt,
        engine,
        mask_in,
        mask_out_l,
        mask_out_r,
        liveness,
        server_dead,
        ports_dirty,
    } = ctx;
    let (client, status) = match Client::new(CLIENT_NAME, ClientOptions::NO_START_SERVER) {
        Ok(c) => c,
        Err(e) => return Err(BringUpErr::NoServer(describe_err(e))),
    };
    if status.contains(ClientStatus::NAME_NOT_UNIQUE) {
        eprintln!("[slooper] client renamed to '{}'", client.name());
    }

    // Register the fixed slot pool + MIDI port before activation. Pool ports
    // live for the whole client lifetime, so their raw pointers are stable and
    // can be cached in the realtime handler (no lookups, no allocation in RT).
    let mut ins_raw = [std::ptr::null_mut(); MAX_SLOTS];
    let mut outs_raw = [std::ptr::null_mut(); MAX_SLOTS];
    for i in 0..MAX_SLOTS {
        match client.register_port(&format!("in{i}"), AudioIn::default()) {
            Ok(p) => ins_raw[i] = p.raw(),
            Err(e) => {
                return Err(BringUpErr::Setup(format!(
                    "failed to register input slot in{i}: {}",
                    describe_err(e)
                )))
            }
        }
        match client.register_port(&format!("out{i}"), AudioOut::default()) {
            Ok(p) => outs_raw[i] = p.raw(),
            Err(e) => {
                return Err(BringUpErr::Setup(format!(
                    "failed to register output slot out{i}: {}",
                    describe_err(e)
                )))
            }
        }
    }

    let midi_port = match client.register_port(MIDI_PORT_SHORT, MidiIn::default()) {
        Ok(p) => p,
        Err(e) => {
            return Err(BringUpErr::Setup(format!(
                "failed to create MIDI input port: {}",
                describe_err(e)
            )))
        }
    };

    // Sample rate is queryable before activation; the metronome grid is
    // sized from it, and setting it HERE is what re-tunes the engine after
    // a reconnect at a different server rate.
    let sr = client.sample_rate();
    engine.set_sample_rate(sr);
    let notif = Notif {
        tx: evt_tx.clone(),
        xruns: xruns.clone(),
        server_dead: server_dead.clone(),
        ports_dirty: ports_dirty.clone(),
    };
    let proc = JackProc {
        proc: new_proc(
            evt_tx.clone(),
            gain.clone(),
            peak.clone(),
            meter.clone(),
            midi_drops.clone(),
            mask_in.clone(),
            mask_out_l.clone(),
            mask_out_r.clone(),
            engine.clone(),
            sr,
        ),
        midi_in: midi_port,
        ports: RawPorts {
            ins: ins_raw,
            outs: outs_raw,
        },
        midi_ev_scratch: Vec::new(),
        liveness: liveness.clone(),
        rt: rt.clone(),
    };
    // The death flag is per-client: a fresh client starts alive. Store
    // BEFORE activate so a death racing activation can only set it after.
    server_dead.store(false, Ordering::SeqCst);
    // v1550: the beat is shared across rebuilds, and a torn-down client may
    // have died mid-callback. Start outside (even).
    liveness.fetch_and(!1, Ordering::Relaxed);
    match client.activate_async(notif, proc) {
        Ok(a) => {
            // v298 (IGRAPH-1, Laws 5.2/5.4): announce this instance to its
            // siblings — registry file + startup sweep + server-side
            // marker. ONE call site for first boot AND every v118 rebuild.
            announce_identity(a.as_client());
            Ok(a)
        }
        Err(e) => Err(BringUpErr::Setup(format!(
            "failed to activate JACK client: {}",
            describe_err(e)
        ))),
    }
}

/// v298 (IGRAPH-1): registry write + dead-entry sweep + the server-side
/// JACK marker, once per client activation. The registry carries the
/// ASSIGNED name (post-rename — Law 5.1/5.2); the marker is the identity
/// a sibling on ANOTHER user's data dir can still see (Law 5.4).
fn announce_identity(client: &Client) {
    // v318: the shared announce path (registry write + sweep) lives in
    // `instances::announce`, used by the WASAPI entry too (Law 10.1).
    crate::instances::announce("jack", Some(client.name().to_string()));
    set_instance_marker(client);
}

/// v298 (Law 5.4): stamp the client-uuid property
/// `https://slooper.app/ns#instance` = "pid=<pid>;v=<version>". All calls
/// are jack-sys whitelist entries (design spike 4); failures log and move
/// on — the marker is the SECOND identity, the registry is primary.
fn set_instance_marker(client: &Client) {
    use std::ffi::CString;
    let value = format!(
        "pid={};v={}",
        std::process::id(),
        env!("CARGO_PKG_VERSION")
    );
    let (Ok(key), Ok(val)) = (
        CString::new(crate::igraph::MARKER_KEY),
        CString::new(value),
    ) else {
        return;
    };
    let raw = unsafe { j::jack_client_get_uuid(client.raw()) };
    if raw.is_null() {
        eprintln!("[slooper] instance marker: server gave no client uuid");
        return;
    }
    let text = unsafe { std::ffi::CStr::from_ptr(raw) }
        .to_string_lossy()
        .into_owned();
    unsafe { j::jack_free(raw as *mut _) };
    let Ok(cs) = CString::new(text) else {
        return;
    };
    let mut uuid: j::jack_uuid_t = 0;
    if unsafe { j::jack_uuid_parse(cs.as_ptr(), &mut uuid) } != 0 {
        eprintln!("[slooper] instance marker: uuid parse failed");
        return;
    }
    let rc = unsafe {
        j::jack_set_property(
            client.raw(),
            uuid,
            key.as_ptr(),
            val.as_ptr(),
            std::ptr::null(),
        )
    };
    if rc != 0 {
        eprintln!("[slooper] instance marker: set_property rc={rc}");
    }
}

/// v298 (Law 5.4): read ANOTHER client's marker value. None when the
/// client is gone, has no uuid, or carries no marker (rc=-1 — the exact
/// spike-4 behavior for foreign clients).
fn read_marker_raw(client: &Client, name: &str) -> Option<String> {
    use std::ffi::{CStr, CString};
    let cname = CString::new(name).ok()?;
    let raw = unsafe { j::jack_get_uuid_for_client_name(client.raw(), cname.as_ptr()) };
    if raw.is_null() {
        return None;
    }
    let text = unsafe { CStr::from_ptr(raw) }.to_string_lossy().into_owned();
    unsafe { j::jack_free(raw as *mut _) };
    let cs = CString::new(text).ok()?;
    let mut uuid: j::jack_uuid_t = 0;
    if unsafe { j::jack_uuid_parse(cs.as_ptr(), &mut uuid) } != 0 {
        return None;
    }
    let mut value: *mut std::os::raw::c_char = std::ptr::null_mut();
    let mut typ: *mut std::os::raw::c_char = std::ptr::null_mut();
    let key = CString::new(crate::igraph::MARKER_KEY).ok()?;
    let rc = unsafe { j::jack_get_property(uuid, key.as_ptr(), &mut value, &mut typ) };
    if rc != 0 || value.is_null() {
        return None;
    }
    let out = unsafe { CStr::from_ptr(value) }.to_string_lossy().into_owned();
    unsafe {
        j::jack_free(value as *mut _);
        if !typ.is_null() {
            j::jack_free(typ as *mut _);
        }
    }
    Some(out)
}

/// v298 (IGRAPH-1): the ports of ONE slooper client, with flags/type/
/// connections (Law 6.1: `port_by_name` + `get_connections` work on
/// REMOTE ports — design spike 1, re-verified by the v298 e2e pin).
fn observe_client(
    client: &Client,
    name: &str,
    grouped: &std::collections::HashMap<String, Vec<String>>,
    pid: Option<u32>,
    version: Option<String>,
    backend: Option<String>,
    with_conns: bool,
) -> crate::igraph::ObsClient {
    let mut ports = Vec::new();
    for full in grouped.get(name).into_iter().flatten() {
        let Some(p) = client.port_by_name(full) else {
            continue; // raced away between enumeration and lookup
        };
        let is_output = p.flags().contains(PortFlags::IS_OUTPUT);
        let ty = p.port_type().unwrap_or_default();
        let midi = ty == "midi";
        // v430: anything that is neither audio nor midi (video…) is shown
        // as its own kind, never mislabeled audio. An unreadable type
        // (raced away) stays audio — the next read corrects it.
        let other_type = !ty.is_empty() && !midi && ty != "audio";
        let physical = p.flags().contains(PortFlags::IS_PHYSICAL);
        let short = p
            .short_name()
            .unwrap_or_else(|_| crate::igraph::split_endpoint(full).map_or(full.as_str(), |x| x.1).to_string());
        // v430: foreign clients skip the per-port connection IPC (wires
        // come from the slooper side, Law 6.1).
        let conns = if with_conns { p.get_connections() } else { Vec::new() };
        ports.push(crate::igraph::ObsPort {
            short,
            is_output,
            midi,
            physical,
            other_type,
            conns,
        });
    }
    crate::igraph::ObsClient {
        name: name.to_string(),
        pid,
        version,
        backend,
        ports,
    }
}

/// v298 (IGRAPH-1): one whole graph read — the reader half of
/// docs/INTER-INSTANCE.md § 7. MANAGER THREAD ONLY (Law 8.4): every call
/// here is server IPC or a file read; the RT thread never sees this
/// feature. Built entirely from existing primitives (no new FFI, no
/// vendoring — design § 7): `Client::ports` + `port_by_name` +
/// `Port::get_connections` + the jack-sys whitelist marker/uuid calls.
fn observe_graph(client: &Client) -> crate::igraph::ObsGraph {
    use crate::igraph::split_endpoint;
    let self_name = client.name().to_string();
    // Law 5.2/5.3: sweep dead registry entries at every registry read.
    let mut by_name: std::collections::HashMap<String, crate::instances::InstanceEntry> =
        std::collections::HashMap::new();
    for e in crate::instances::sweep(&crate::instances::instances_dir()) {
        if let Some(n) = e.name.clone() {
            by_name.entry(n).or_insert(e);
        }
    }
    // One enumeration of every port on the server (single IPC), grouped
    // by client. Full names are "client:port" in the server's separator.
    let mut grouped: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    for full in client.ports(None, None, PortFlags::empty()) {
        if let Some((c, _)) = split_endpoint(&full) {
            grouped.entry(c.to_string()).or_default().push(full);
        }
    }
    let hidden = hidden_clients_cached();
    let is_hidden =
        |c: &str| hidden.as_ref().is_some_and(|s| s.contains(c));
    // Identity (Law 5.4): registry name match OR the server-side marker.
    // Marker checks run ONLY for slooper-named candidates the registry did
    // not match (cost budget § 7); a name-lookalike failing both checks is
    // never a node candidate — it can only appear as an edge endpoint
    // (Law 5.6, the "sloppertv" case).
    let mut names: Vec<&String> = grouped.keys().collect();
    names.sort();
    let mut clients = Vec::new();
    for name in names {
        if name == &self_name {
            clients.push(observe_client(
                client,
                name,
                &grouped,
                Some(std::process::id()),
                Some(env!("CARGO_PKG_VERSION").to_string()),
                Some("jack".to_string()),
                true,
            ));
            continue;
        }
        if is_hidden(name) {
            continue; // Law 6.2 (the builder re-checks; cheap here)
        }
        if let Some(e) = by_name.get(name) {
            clients.push(observe_client(
                client,
                name,
                &grouped,
                Some(e.pid),
                Some(e.version.clone()),
                Some(e.backend.clone()),
                true,
            ));
            continue;
        }
        if name.starts_with(CLIENT_NAME) {
            if let Some(raw) = read_marker_raw(client, name) {
                let (pid, ver) = crate::igraph::parse_marker(&raw)
                    .map(|(p, v)| (Some(p), Some(v)))
                    .unwrap_or((None, None));
                clients.push(observe_client(
                    client,
                    name,
                    &grouped,
                    pid,
                    ver,
                    Some("jack".to_string()),
                    true,
                ));
            }
        }
    }
    // External pids (weak symbol — absent on servers that do not export
    // it): one query per distinct external client name seen in connections.
    let known: std::collections::HashSet<&str> =
        clients.iter().map(|c| c.name.as_str()).collect();
    let mut externals: std::collections::HashSet<String> = std::collections::HashSet::new();
    for c in &clients {
        for p in &c.ports {
            for conn in &p.conns {
                if let Some((c2, _)) = split_endpoint(conn) {
                    if !known.contains(c2) && !is_hidden(c2) {
                        externals.insert(c2.to_string());
                    }
                }
            }
        }
    }
    let mut external_pids = std::collections::HashMap::new();
    for name in &externals {
        if let Ok(cn) = std::ffi::CString::new(name.clone()) {
            if let Some(pid) = unsafe { j::jack_get_client_pid(cn.as_ptr()) } {
                if pid > 0 {
                    external_pids.insert(name.clone(), pid as u32);
                }
            }
        }
    }
    // v430 (ROUTE-ALL-1): every OTHER client on the server — hardware
    // system/alsa nodes, MIDI bridges, app clients — with its full port
    // list, so the routing window shows ALL devices, not just wire
    // endpoints. Visibility (Law 6.2) + the dummy rule are the PURE
    // builder's job; skipping hidden here only saves the per-port IPC.
    // `conns` stays empty: wires come from the slooper side (Law 6.1), and
    // a `get_connections` per foreign port would multiply the IPC.
    let slooper_names: std::collections::HashSet<String> =
        clients.iter().map(|c| c.name.clone()).collect();
    let mut others = Vec::new();
    let mut other_names: Vec<&String> = grouped
        .keys()
        .filter(|n| !slooper_names.contains(*n) && !is_hidden(n))
        .collect();
    other_names.sort();
    for name in other_names {
        others.push(observe_client(client, name, &grouped, None, None, None, false));
    }
    crate::igraph::ObsGraph {
        self_client: self_name,
        clients,
        others,
        hidden,
        external_pids,
        taken_at_ms: crate::instances::now_ms(),
    }
}

/// v298 (Law 6.5 transport): read the graph and push it to the GUI.
/// Called from the manager thread only (idle tick / watch / Refresh).
fn read_graph(client: &Client, tx: &EvtTx) {
    let obs = observe_graph(client);
    let snap = crate::igraph::build_snapshot(&obs);
    let _ = tx.send(Evt::Graph(snap));
}

/// Tell the GUI the client is live: status log, `Evt::Ready` (name + rate —
/// the GUI re-derives its grid from it) and the current port list. Shared
/// by first boot and every rebuild, so both report identically.
fn announce_live(client: &Client, tx: &EvtTx) {
    let client_name = client.name().to_string();
    let sample_rate = client.sample_rate();
    eprintln!(
        "[slooper] JACK client '{}' active @ {} Hz",
        client_name, sample_rate
    );
    let _ = tx.send(Evt::Ready {
        client_name,
        sample_rate,
    });
    send_ports(client, tx);
}

/// Connect with retries: PipeWire-JACK does not accept connections on a
/// freshly-activated client's ports until its activation has settled into the
/// graph, so a just-started remote client needs a few cycles before its ports
/// can be wired up. Runs on the manager thread (sleeping is fine).
fn connect_retry(client: &Client, src: &str, dst: &str) -> Result<(), ::jack::Error> {
    let mut last_err = None;
    for _ in 0..10 {
        match client.connect_ports_by_name(src, dst) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
        }
    }
    Err(last_err.expect("loop runs at least once"))
}

/// Connect / disconnect external ports against the fixed slot pool, updating
/// the RT-visible masks. Runs on the manager thread (may block/allocate).
#[allow(clippy::too_many_arguments)] // one arg per slot-pool state piece; a wrapper struct is pure ceremony
fn apply_layout(
    client: &Client,
    ins: &[String],
    outs: &[(String, u8)],
    cur_in: &mut [Option<String>],
    cur_out: &mut [Option<(String, u8)>],
    mask_in: &AtomicU64,
    mask_out_l: &AtomicU64,
    mask_out_r: &AtomicU64,
    tx: &EvtTx,
) {
    if ins.len() > MAX_SLOTS || outs.len() > MAX_SLOTS {
        let _ = tx.try_send(Evt::Error(format!(
            "too many ports selected: max {MAX_SLOTS} inputs and {MAX_SLOTS} outputs"
        )));
    }

    let mut applied_in = 0usize;
    for (i, slot) in cur_in.iter_mut().enumerate() {
        let new_in = ins.get(i).cloned();
        if *slot == new_in {
            continue; // unchanged: keep the existing connection
        }
        let pool_name = format!("{}:in{i}", client.name());
        if slot.take().is_some() {
            // Stop reading before disconnecting, so RT never reads a slot that
            // is mid-teardown (unconnected input buffers hold stale data).
            mask_in.fetch_and(!(1u64 << i), Ordering::Relaxed);
            if let Some(pool) = client.port_by_name(&pool_name) {
                if let Err(e) = client.disconnect(&pool) {
                    let _ = tx.try_send(Evt::Error(format!(
                        "could not disconnect input slot in{i}: {}",
                        describe_err(e)
                    )));
                }
            }
        }
        if let Some(src) = new_in {
            // v216: slooper's own output ports are never wired back into an
            // input slot. Such a patch (persisted from a pre-v216 setup)
            // made EVERY 'aud' fan run capture the master mix as an extra
            // "slooper-out0" take — and the picker cannot even untick it,
            // because `enumerate_visible_ports` hides own ports. Echo by
            // name so the user can clear the stale entry in Settings.
            // (Another slooper instance keeps its renamed ports:
            // `is_self_output_port` is keyed to THIS client's live name.)
            if is_self_output_port(client.name(), &src) {
                let msg = format!(
                    "ignoring input {src}: slooper's own output is never captured (use the 'prev' recording source)"
                );
                eprintln!("[slooper] {msg}");
                let _ = tx.try_send(Evt::Notice(msg));
                continue;
            }
            match connect_retry(client, &src, &pool_name) {
                Ok(()) => {
                    // Only start reading once the connection exists.
                    mask_in.fetch_or(1u64 << i, Ordering::Relaxed);
                    *slot = Some(src);
                    applied_in += 1;
                }
                Err(e) => {
                    let msg = format!(
                        "could not connect input {src} -> {pool_name}: {}",
                        describe_err(e)
                    );
                    eprintln!("[slooper] {msg}");
                    let _ = tx.try_send(Evt::Error(msg));
                }
            }
        }
    }

    let mut applied_out = 0usize;
    for (i, slot) in cur_out.iter_mut().enumerate() {
        // Route bits: 1 = L bus, 2 = R bus; 0 counts as both (mono downmix
        // — the historical behaviour, and the default for fresh selections).
        let new_out = outs
            .get(i)
            .map(|(n, lr)| (n.clone(), if lr & 3 == 0 { 3 } else { lr & 3 }));
        let same_name = slot.as_ref().map(|s| &s.0) == new_out.as_ref().map(|s| &s.0);
        if same_name && slot.is_some() {
            // Still connected to the same port: only the L/R routing can
            // have moved — retarget the masks without touching the link.
            if let Some((_, lr)) = &new_out {
                if slot.as_ref().map(|s| s.1) != Some(*lr) {
                    mask_out_l.fetch_and(!(1u64 << i), Ordering::Relaxed);
                    mask_out_r.fetch_and(!(1u64 << i), Ordering::Relaxed);
                    if lr & 1 != 0 {
                        mask_out_l.fetch_or(1u64 << i, Ordering::Relaxed);
                    }
                    if lr & 2 != 0 {
                        mask_out_r.fetch_or(1u64 << i, Ordering::Relaxed);
                    }
                    *slot = new_out;
                }
            }
            continue;
        }
        if *slot == new_out {
            continue;
        }
        let pool_name = format!("{}:out{i}", client.name());
        if slot.take().is_some() {
            // Keep writing until the disconnect completes, then stop.
            if let Some(pool) = client.port_by_name(&pool_name) {
                if let Err(e) = client.disconnect(&pool) {
                    let _ = tx.try_send(Evt::Error(format!(
                        "could not disconnect output slot out{i}: {}",
                        describe_err(e)
                    )));
                }
            }
            mask_out_l.fetch_and(!(1u64 << i), Ordering::Relaxed);
            mask_out_r.fetch_and(!(1u64 << i), Ordering::Relaxed);
        }
        if let Some((dst, lr)) = new_out {
            match connect_retry(client, &pool_name, &dst) {
                Ok(()) => {
                    if lr & 1 != 0 {
                        mask_out_l.fetch_or(1u64 << i, Ordering::Relaxed);
                    }
                    if lr & 2 != 0 {
                        mask_out_r.fetch_or(1u64 << i, Ordering::Relaxed);
                    }
                    *slot = Some((dst, lr));
                    applied_out += 1;
                }
                Err(e) => {
                    let msg = format!(
                        "could not connect output {pool_name} -> {dst}: {}",
                        describe_err(e)
                    );
                    // v21: input failures already printed; output failures
                    // only reached the status line, which made "no audio"
                    // debugging blind in headless/launch-log runs.
                    eprintln!("[slooper] {msg}");
                    let _ = tx.try_send(Evt::Error(msg));
                }
            }
        }
    }

    eprintln!("[slooper] applied {applied_in} input(s), {applied_out} output(s)");
    let _ = tx.send(Evt::Applied {
        ins: applied_in,
        outs: applied_out,
    });
}

/// Enumerate remote audio ports, hiding those whose client belongs to a
/// disabled device (see [`crate::ports`]), and push them to the GUI.
/// Manager-thread only (v224): may allocate the full list and — on the
/// hidden-clients cache expiry — run the pactl/pw-cli lookups.
fn send_ports(client: &Client, tx: &EvtTx) {
    let (ins, outs) = enumerate_visible_ports(client);
    let _ = tx.send(Evt::Ports { ins, outs });
    // v322 (card t_f69fcfb4): tell the GUI WHICH devices the hidden filter
    // removed, so the AUDIO PORTS panel can offer a one-click recovery
    // instead of a silent dummy-only world. Unix-only (pactl is a
    // PipeWire-Pulse tool); Windows' native-JACK path keeps the old shape.
    if cfg!(unix) {
        let _ = tx.send(Evt::IoHealth(crate::ports::disabled_cards_cached()));
    }
}

/// Re-derive which remote MIDI source ports feed `slooper:midi_in` and
/// make the actual connections. Devices often get a brand-new port name on
/// every connect (and may use any channel), so a single manually-made link
/// is not enough: we wire *every* remote MIDI source port into our input,
/// drop links whose source vanished, and report the live set to the GUI.
/// Runs on the manager thread only (connects may block). Returns true if the
/// connected set changed.
fn rescan_midi_sources(client: &Client, tx: &EvtTx, known: &mut Vec<String>) -> bool {
    let mine = client.name().to_string();
    let prefix = format!("{mine}:");
    let dst = format!("{prefix}midi_in");

    // Remote MIDI source ports (any client, any channel — channels are
    // irrelevant for transport-level binding; the device picks its own).
    let found: Vec<String> = client
        .ports(None, Some("midi"), PortFlags::IS_OUTPUT)
        .into_iter()
        .filter(|n| !n.starts_with(&prefix))
        .collect();

    // Nothing to do if the set is unchanged (connect_retry would still work,
    // but skipping avoids pointless connect calls every 250 ms).
    if found == *known {
        return false;
    }

    // Drop links whose source port no longer exists.
    for name in known.iter() {
        if !found.contains(name) {
            let _ = client.disconnect_ports_by_name(name, &dst);
        }
    }
    // (Re)connect everything currently present. connect_retry absorbs the
    // PipeWire-JACK "freshly activated" delay for ports that just appeared.
    for name in found.iter() {
        if let Err(e) = connect_retry(client, name, &dst) {
            eprintln!("[slooper] MIDI link {name} → {dst}: {e}");
        }
    }
    *known = found.clone();
    eprintln!(
        "[slooper] MIDI sources: {}",
        if known.is_empty() {
            "none".into()
        } else {
            known.join(", ")
        }
    );
    let _ = tx.try_send(Evt::MidiSources(known.clone()));
    true
}

/// Shared port enumeration: candidates = other clients' audio ports, minus
/// any client that belongs to a disabled device.
fn enumerate_visible_ports(client: &Client) -> (Vec<PortInfo>, Vec<PortInfo>) {
    let mine = client.name().to_string();
    let prefix = format!("{mine}:");
    let hidden = hidden_clients_cached();

    // Candidate inputs = other clients' OUTPUT (source) audio ports.
    let ins: Vec<PortInfo> = client
        .ports(None, Some("audio"), PortFlags::IS_OUTPUT)
        .into_iter()
        .filter(|n| !n.starts_with(&prefix))
        .filter(|n| port_visible(n, hidden.as_ref()))
        .map(|name| port_info(&name))
        .collect();

    // Candidate outputs = other clients' INPUT (sink) audio ports.
    let outs: Vec<PortInfo> = client
        .ports(None, Some("audio"), PortFlags::IS_INPUT)
        .into_iter()
        .filter(|n| !n.starts_with(&prefix))
        .filter(|n| port_visible(n, hidden.as_ref()))
        .map(|name| port_info(&name))
        .collect();

    (ins, outs)
}

/// True when a full port name (`client:port`) should be shown.
fn port_visible(full_name: &str, hidden: Option<&std::collections::HashSet<String>>) -> bool {
    match hidden {
        Some(set) => !set.contains(full_name.split(':').next().unwrap_or("")),
        None => true, // can't determine device state → show everything
    }
}

/// Cached "hidden clients" set. The pactl/pw-cli lookups cost a few process
/// spawns, so the result is cached for two seconds (device state rarely
/// changes, and port lists refresh on registration events anyway).
fn hidden_clients_cached() -> Option<std::collections::HashSet<String>> {
    // pactl/pw-cli are PipeWire-on-Linux tools. On Windows (native JACK
    // mode, W12f) there is no such state to consult — and spawning two
    // missing processes every 2 s would be rude. Show everything.
    if !cfg!(unix) {
        return None;
    }
    use std::time::{Duration, Instant};
    static CACHE: std::sync::Mutex<Option<(Instant, Option<std::collections::HashSet<String>>)>> =
        std::sync::Mutex::new(None);

    // Fresh enough? (The lock is released at the end of this statement.)
    if let Some((t, set)) = CACHE.lock().unwrap().as_ref() {
        if t.elapsed() < Duration::from_secs(2) {
            return set.clone();
        }
    }

    // Compute outside the lock (it spawns processes), then store.
    let fresh = crate::ports::hidden_clients();
    *CACHE.lock().unwrap() = Some((Instant::now(), fresh.clone()));
    fresh
}

fn port_info(full_name: &str) -> PortInfo {
    let client = full_name.split(':').next().unwrap_or("").to_string();
    PortInfo {
        name: full_name.to_string(),
        client,
    }
}

/// Live jack backend for `manager_loop` (WINDOWS-PORT W5): owns the
/// activated client + the manager-thread patch state `apply_layout` keeps.
struct JackSession {
    client: Option<AsyncClient<Notif, JackProc>>,
    cur_in: Vec<Option<String>>,
    cur_out: Vec<Option<(String, u8)>>,
    mask_in: Arc<AtomicU64>,
    mask_out_l: Arc<AtomicU64>,
    mask_out_r: Arc<AtomicU64>,
    midi_sources: Vec<String>,
    // v118 server-loss recovery. `liveness`/`server_dead` are the RT-side
    // signals (process beat / shutdown latch); `loss` is the reconnect
    // bookkeeping decided by `rt_recovery`; `desired` is the last patch the
    // user asked for — the blueprint a rebuild replays; `t0` is the single
    // clock origin for all `*_ms` table fields; `recover` is Some for the
    // whole life of the manager thread (teardown drops the client itself),
    // and its Option-ness marks a session that may still come back.
    liveness: Arc<AtomicU64>,
    server_dead: Arc<AtomicBool>,
    // v224: registration-storm slot (see run() and the idle drain).
    ports_dirty: Arc<AtomicBool>,
    // v298 (IGRAPH-1): routing-graph window watch (Laws 8.1/8.2).
    // `graph_watch` = the window is open; `graph_due` forces the next
    // tick's read (opened / Refresh button); `last_graph_ms` is the
    // 1 s-cap clock (session-origin ms, same as every *_ms field).
    graph_watch: bool,
    graph_due: bool,
    last_graph_ms: u64,
    loss: rt_recovery::JackLoss,
    desired: Option<Patch>,
    t0: std::time::Instant,
    recover: Option<RecoverCtx>,
}

impl JackSession {
    fn client(&self) -> &Client {
        self.client
            .as_ref()
            .expect("jack session used after teardown")
            .as_client()
    }

    /// The single clock origin for every `JackLoss` *_ms field.
    fn now_ms(&self) -> u64 {
        self.t0.elapsed().as_millis() as u64
    }

    /// Server-death transition (v118), entered exactly once per loss event
    /// (the only caller runs with a `Some` client and this immediately
    /// takes it out). Announce once, then disarm every callback BEFORE the
    /// handler memory can die, let any already-dispatched callback drain
    /// (same UAF rule as `teardown`), and close the dead client. The fresh
    /// `JackLoss` re-arms the full budget: a new death is a new story.
    fn mourn(&mut self, now: u64, tx: &EvtTx) {
        if let Some(client) = self.client.take() {
            unsafe { clear_all_callbacks(client.as_client().raw()) };
            let msg = "JACK server lost — reconnecting…";
            eprintln!("[slooper] {msg}");
            let _ = tx.try_send(Evt::Error(msg.into()));
            std::thread::sleep(std::time::Duration::from_millis(250));
            drop(client);
        }
        self.loss = rt_recovery::JackLoss::new(now);
        // Every remote MIDI link died with the client; force a full rescan
        // once the new one is up.
        self.midi_sources.clear();
    }

    /// Dead-state action decided by `rt_recovery::jack_loss_step`: attempt
    /// the full `bring_up`. Success re-seats all patch bookkeeping (the new
    /// client has zero connections — masks zero, cur_* cleared) and replays
    /// the desired patch through the REAL apply seam; failure is classified
    /// by stage so the budget only burns when the server is actually there
    /// and refusing (card t_0bba9aaa R3/R4).
    fn rebuild(&mut self, now: u64, tx: &EvtTx) {
        let Some(ctx) = self.recover.as_ref() else {
            return;
        };
        match bring_up(tx, ctx) {
            Ok(active) => {
                self.client = Some(active);
                self.cur_in = vec![None; MAX_SLOTS];
                self.cur_out = vec![None; MAX_SLOTS];
                self.mask_in.store(0, Ordering::Relaxed);
                self.mask_out_l.store(0, Ordering::Relaxed);
                self.mask_out_r.store(0, Ordering::Relaxed);
                announce_live(self.client(), tx);
                let ticks = self.liveness.load(Ordering::Relaxed);
                rt_recovery::jack_revive(&mut self.loss, ticks, now);
                let name = self.client().name();
                let sr = self.client().sample_rate();
                let _ = tx.try_send(Evt::Notice(format!(
                    "JACK server recovered — audio restored ({name} @ {sr} Hz)"
                )));
                if let Some((i, o)) = self.desired.clone() {
                    self.apply(&i, &o, tx);
                }
            }
            Err(BringUpErr::NoServer(_)) => {
                // Server still absent: never burns budget, keeps probing at
                // the paced cadence. Silence on the wire is deliberate —
                // the mourn message already told the story, and re-sending
                // it every second would only push other echoes off the bar.
                rt_recovery::jack_rebuild_failed(&mut self.loss, false, now);
            }
            Err(BringUpErr::Setup(msg)) => {
                eprintln!("[slooper] JACK reconnect refused: {msg}");
                if rt_recovery::jack_rebuild_failed(&mut self.loss, true, now) {
                    let _ = tx.try_send(Evt::Error(
                        "JACK server keeps refusing the client — reconnect attempts stopped; \
                         re-pick the ports in Settings or restart slooper to retry"
                            .into(),
                    ));
                }
            }
        }
    }
}

impl ManagerBackend for JackSession {
    /// v172: slot-major port names for the per-device take fan-out labels.
    fn input_names(&self) -> Vec<Option<String>> {
        self.cur_in.clone()
    }
    /// v216: own-output classification keyed to the LIVE client name, so a
    /// renamed second instance's ports ("slooper-1:out0") stay legitimate
    /// external inputs for this session.
    fn is_self_output(&self, name: &str) -> bool {
        self.client
            .as_ref()
            .is_some_and(|c| is_self_output_port(c.as_client().name(), name))
    }
    /// v298 (Laws 8.1/8.2): the graph window opened/closed. Opening
    /// forces the first read on the next idle tick ("immediate");
    /// closing stops ALL graph reads.
    fn set_graph_watch(&mut self, on: bool, _tx: &EvtTx) {
        self.graph_watch = on;
        if on {
            self.graph_due = true;
        }
    }
    /// v298: the window's Refresh button — read now (no-op while closed).
    fn graph_read(&mut self, _tx: &EvtTx) {
        if self.graph_watch {
            self.graph_due = true;
        }
    }
    fn refresh(&mut self, tx: &EvtTx) {
        // Dead-safe (v118): while the server is gone there is nothing to
        // enumerate; the live list returns with `announce_live` after a
        // successful rebuild.
        if let Some(c) = &self.client {
            send_ports(c.as_client(), tx);
        }
    }
    fn apply(&mut self, ins: &[String], outs: &[(String, u8)], tx: &EvtTx) {
        // v118: remember the blueprint a server-loss rebuild replays — in
        // EVERY case, live or dead (single site, so a dead session's fresh
        // selection is never lost).
        self.desired = Some((ins.to_vec(), outs.to_vec()));
        if self.client.is_none() {
            if self.recover.is_some() {
                // Server gone, session recoverable: an explicit user action
                // outranks a give-up and pulls the first attempt forward to
                // the next idle tick.
                let now = self.now_ms();
                rt_recovery::jack_rearm(&mut self.loss, now);
                let _ = tx.try_send(Evt::Notice(
                    "JACK server down — port selection queued for the next reconnect".into(),
                ));
            } else {
                let _ = tx.try_send(Evt::Error("audio backend already shut down".into()));
            }
            return;
        }
        // destructure so the client borrow stays field-disjoint from the patch
        // state `apply_layout` mutates (borrow-checker-visible, WINDOWS-PORT W5)
        let JackSession {
            client,
            cur_in,
            cur_out,
            mask_in,
            mask_out_l,
            mask_out_r,
            ..
        } = self;
        match client {
            Some(c) => apply_layout(
                c.as_client(),
                ins,
                outs,
                cur_in,
                cur_out,
                mask_in,
                mask_out_l,
                mask_out_r,
                tx,
            ),
            // client died between the guard and the destructuring: cannot
            // happen on this thread (no other writer), keep it loud anyway
            None => {
                let _ = tx.try_send(Evt::Error("audio backend already shut down".into()));
            }
        }
    }
    fn idle(&mut self, tx: &EvtTx) {
        // v118: every tick first checks the RT liveness pair — the
        // shutdown-callback flag (fast path, ~1 tick after the server dies)
        // and the process-block beat (backstop for a hard-killed server
        // that never fires it). A live client keeps its duties, also while
        // its callback is blocked (v1550); a dead one transitions once
        // (mourn) and then steps the reconnect table.
        let now = self.now_ms();
        if self.client.is_some() {
            let dead_flag = self.server_dead.load(Ordering::SeqCst);
            let ticks = self.liveness.load(Ordering::Relaxed);
            let beat = rt_recovery::jack_beat(&mut self.loss, ticks, now);
            if !dead_flag && beat != rt_recovery::JackBeat::Lost {
                if beat == (rt_recovery::JackBeat::Stalled { first: true }) {
                    let msg = "Audio thread blocked — a plugin call has not returned; \
                               waiting for it (JACK client kept)";
                    eprintln!("[slooper] {msg}");
                    let _ = tx.try_send(Evt::Notice(msg.into()));
                }
                let JackSession {
                    client,
                    midi_sources,
                    ports_dirty,
                    graph_watch,
                    graph_due,
                    last_graph_ms,
                    ..
                } = self;
                if let Some(c) = client.as_ref() {
                    rescan_midi_sources(c.as_client(), tx, midi_sources);
                    // v224: coalesced port push. Registration notifications
                    // (notify thread) only set the flag; one drain per idle
                    // tick enumerates the CURRENT graph and sends the full
                    // list — latest-wins: intermediate states may be
                    // skipped because every `Evt::Ports` is a full snapshot
                    // the GUI replaces wholesale (never a delta).
                    // The enumerate + hidden-clients (pactl/pw-cli) work
                    // therefore runs HERE, on the manager thread.
                    if ports_dirty.swap(false, Ordering::Relaxed) {
                        send_ports(c.as_client(), tx);
                    }
                    // v298 (Law 8.2): while the graph window is open, read
                    // at most once per second — a registration drain does
                    // NOT bypass the cap (the next <= 1 s read carries it,
                    // latest-wins). Only a forced read (window opened /
                    // Refresh button) fires immediately. Closed window =
                    // zero reads (Law 8.1). Pure rule: igraph::graph_read_due.
                    if *graph_watch {
                        let due = crate::igraph::graph_read_due(
                            *graph_watch,
                            *graph_due,
                            now,
                            *last_graph_ms,
                            GRAPH_READ_INTERVAL_MS,
                        );
                        if due {
                            *graph_due = false;
                            *last_graph_ms = now;
                            read_graph(c.as_client(), tx);
                        }
                    }
                }
                return;
            }
            self.mourn(now, tx);
        }
        if self.recover.is_some()
            && rt_recovery::jack_loss_step(&mut self.loss, now) == rt_recovery::JackRecovery::Rebuild
        {
            self.rebuild(now, tx);
        }
    }
    fn teardown(&mut self) {
        // v118: with server-loss recovery, a client can already be gone
        // here — take() first and skip everything if so (the expect()
        // accessor below this point once panicked on exactly that path).
        if let Some(client) = self.client.take() {
        // Teardown: null out every callback before the handler context is freed.
        // The jack crate's deactivate only clears thread-init/process, so without
        // this a late notification would call into freed memory on PipeWire-JACK.
        unsafe { clear_all_callbacks(client.as_client().raw()) };
        // Nulling the pointers does NOT cancel an invocation PipeWire-JACK has
        // already dispatched: its thread may have loaded the callback + context
        // pointer microseconds ago. Closing the client right now frees the jack
        // crate's Arc'd context underneath that in-flight call — a use-after-free
        // that glibc reports (in whichever thread frees first) as "corrupted size
        // vs. prev_size" and aborts. Let a dozen audio cycles elapse so every
        // dispatched callback runs against still-live state, then close.
        // TIME-BASED MITIGATION, not a proof: 250 ms ~ 12 cycles at 47
        // blocks/s (48k/1024); the race is inside libpipewire-jack and has
        // no deterministic repro or pin — the lib suite avoids it entirely
        // by never opening JACK (SLOOPER_NULL_AUDIO).
        std::thread::sleep(std::time::Duration::from_millis(250));

            drop(client); // deactivates + closes the client
        }
    }
}

/// Notification handler: marks the GUI port list dirty, counts xruns, and
/// latches server death (v118) for the manager thread to act on. NOTHING
/// here enumerates or spawns processes (v224) — this runs on JACK's
/// client-notification thread.
struct Notif {
    tx: EvtTx,
    xruns: Arc<AtomicU64>,
    server_dead: Arc<AtomicBool>,
    // v224: registration storms land here — flag only; the manager's idle
    // tick turns the flag into ONE full list (see run()).
    ports_dirty: Arc<AtomicBool>,
}

impl NotificationHandler for Notif {
    fn port_registration(&mut self, _client: &Client, _port_id: PortId, _is_registered: bool) {
        // Remote ports appeared/disappeared — coalesce instead of reacting
        // (v224): the manager's idle tick pushes one fresh full list. The
        // old per-event `send_ports_try` cost a full remote-port enumeration
        // — 2 String allocs per port — and, on the 2 s hidden-clients cache
        // expiry, pactl + 2× pw-cli process spawns ON THE NOTIFY THREAD.
        // Latest-wins is safe because `Evt::Ports` always carries the FULL
        // current list (never a delta) and the GUI replaces its mirror
        // wholesale (ui.rs `Evt::Ports` arm); pinned by
        // v224_dirty_slot_single_origin / v224_notify_path_only_marks_dirty.
        self.ports_dirty.store(true, Ordering::Relaxed);
    }

    fn client_registration(&mut self, _client: &Client, _name: &str, _is_registered: bool) {
        // Same coalescing path as port_registration (v224).
        self.ports_dirty.store(true, Ordering::Relaxed);
    }

    fn xrun(&mut self, _client: &Client) -> Control {
        self.xruns.fetch_add(1, Ordering::Relaxed);
        // try_send: never block JACK's client thread on a full channel.
        let _ = self.tx.try_send(Evt::Xrun);
        Control::Continue
    }

    /// The server killed this client (jack crate's `jack_on_info_shutdown`,
    /// registered by `activate_async`). Fires on the client thread in an
    /// async-signal-ish context and libjack guarantees no further process
    /// callbacks afterwards — so latch the flag and let the manager's idle
    /// tick (<= 250 ms) do the mourning, messaging, and reconnect. Nothing
    /// here allocates, blocks, or talks to the channel.
    unsafe fn shutdown(&mut self, _status: ClientStatus, reason: &str) {
        eprintln!("[slooper] JACK shutdown notification: {reason}");
        self.server_dead.store(true, Ordering::SeqCst);
    }
}

/// Raw JACK port pointers of the fixed slot pool. The pool ports are never
/// unregistered, so the pointers stay valid for the whole client lifetime;
/// `Send` is safe to assert (they are only ever read from the RT thread).
/// `Copy` so the `BlockIo` shim can be built per cycle without borrowing
/// `Proc` (WINDOWS-PORT W4).
#[derive(Clone, Copy)]
struct RawPorts {
    ins: [*mut j::jack_port_t; MAX_SLOTS],
    outs: [*mut j::jack_port_t; MAX_SLOTS],
}

unsafe impl Send for RawPorts {}

/// The jack backend's `ProcessHandler`: pure plumbing around the neutral
/// engine core (W4 seam, W5 split). `Proc` holds ALL mix/transport state;
/// this struct only owns the port handles + event scratch the shim reads
/// per cycle.
struct JackProc {
    proc: Proc,
    midi_in: Port<MidiIn>,
    ports: RawPorts,
    midi_ev_scratch: Vec<(u32, Vec<u8>)>,
    // v118: blocks-served counter shared with the session (see run()).
    liveness: Arc<AtomicU64>,
    /// v306: served-block timing counters (backend.stats seam).
    rt: Arc<RtStats>,
}

/// JACK shim (WINDOWS-PORT W4): the ONLY job left here is JACK plumbing —
/// frame count, materializing borrowed MIDI events into the owned scratch,
/// and the slot-buffer addresses. All mix/transport/take logic lives in
/// `Proc::process_block`; WASAPI (W5) builds its own shim against the same
/// entry point and `crate::backend::BlockIo`.
impl ProcessHandler for JackProc {
    fn process(&mut self, _client: &Client, ps: &ProcessScope) -> Control {
        // v1560: jack_deactivate cancels this thread; a cancel taken inside
        // the callback aborts the process (see `CancelGuard`). Keep first.
        let _no_cancel = crate::ffiguard::CancelGuard::new();
        // v306: served-block timing — the wall time of the WHOLE callback
        // (the quantity an xrun overruns). Two clock reads + four relaxed
        // atomic stores per block: RT-safe, and the MCP backend.stats tool
        // reads them on the frame thread.
        let t0 = std::time::Instant::now();
        // Liveness beat for the manager's idle tick: an active client whose
        // server is alive receives this callback even with zero connections
        // and no traffic (measured on PipeWire-JACK: 47 blocks/s @
        // 48k/1024). Bumped once more on the way out: odd = inside (v1550).
        self.liveness.fetch_add(1, Ordering::Relaxed);
        // The borrowed `RawMidi`s die with this loop; the engine sees owned
        // events (same one-`Vec`-per-event allocation count as before W4).
        let mut evs = std::mem::take(&mut self.midi_ev_scratch);
        evs.clear();
        for e in self.midi_in.iter(ps) {
            evs.push((e.time, e.bytes.to_vec()));
        }
        let n = ps.n_frames() as usize;
        let io = JackIo {
            ports: self.ports,
            ps,
        };
        self.proc.process_block(n, &mut evs, &io);
        self.midi_ev_scratch = evs;
        self.rt.note_block(t0.elapsed().as_nanos() as u64, n as u64);
        self.liveness.fetch_add(1, Ordering::Relaxed);
        Control::Continue
    }
}

/// `BlockIo` over the fixed JACK port pool + this cycle's `ProcessScope`.
/// A null return means "no buffer for this slot" — the same signal the old
/// in-function null-port check produced. `jack_port_get_buffer` never
/// allocates per call (JACK API), so this stays RT-safe.
struct JackIo<'ps> {
    ports: RawPorts,
    ps: &'ps ProcessScope,
}

impl crate::backend::BlockIo for JackIo<'_> {
    fn in_buf(&self, slot: usize) -> *const f32 {
        let p = self.ports.ins[slot];
        if p.is_null() {
            std::ptr::null()
        } else {
            (unsafe { j::jack_port_get_buffer(p, self.ps.n_frames()) }) as *const f32
        }
    }
    fn out_buf(&self, slot: usize) -> *mut f32 {
        let p = self.ports.outs[slot];
        if p.is_null() {
            std::ptr::null_mut()
        } else {
            unsafe { j::jack_port_get_buffer(p, self.ps.n_frames()) as *mut f32 }
        }
    }
}

/// Null out every callback that `activate_async` registered (the non-slow-sync
/// set), so no notification can reach freed handler memory after the context
/// is dropped. The jack crate's own `clear_callbacks` only covers
/// thread-init/process — not enough on PipeWire-JACK.
unsafe fn clear_all_callbacks(client: *mut j::jack_client_t) {
    let null = std::ptr::null_mut();
    j::jack_set_thread_init_callback(client, None, null);
    j::jack_on_info_shutdown(client, None, null);
    j::jack_set_process_callback(client, None, null);
    j::jack_set_freewheel_callback(client, None, null);
    j::jack_set_buffer_size_callback(client, None, null);
    j::jack_set_sample_rate_callback(client, None, null);
    j::jack_set_client_registration_callback(client, None, null);
    j::jack_set_port_registration_callback(client, None, null);
    j::jack_set_port_connect_callback(client, None, null);
    j::jack_set_graph_order_callback(client, None, null);
    j::jack_set_xrun_callback(client, None, null);
}

/// Format a JACK error for display.
fn describe_err(e: ::jack::Error) -> String {
    e.to_string()
}

// ==========================================================================
// W12f: native JACK on Windows — DLL discovery.
//
// The jack crate loads libjack at RUNTIME on every OS (jack-sys' DEFAULT
// `dynamic_loading` feature dlopens `JACK_LIB` on first use — that is why
// the Linux binary never links libjack either — docs/WINDOWS-PORT.md W13a).
// Windows has no pkg-config and no rpath, so the only thing needed to make
// that runtime load work is making the BARE name (`libjack64.dll`)
// resolvable: find the DLL, prove it is really a JACK library, and point
// the process DLL search at its directory — all BEFORE the first jack-sys
// call (its lazy loader panics if the name lookup fails).
//
// The path logic is pure (explicit inputs) so Linux pins prove the rules;
// only the cfg(windows) leaves touch the OS. On Linux the only caller is the
// `found()` stub (ui.rs Settings paint is `cfg!(windows)`-gated at runtime) —
// JACK is THE backend — hence the blanket dead-code allow for the pure core.
#[allow(dead_code)] // W12f: the pure core is consumed on Windows + pinned on Linux
pub mod dll {
    use std::path::{Path, PathBuf};

    /// The DLL name jack-sys will LoadLibrary (arch-correct: x86 finds
    /// `libjack.dll`, x86_64 `libjack64.dll`).
    pub fn dll_name() -> &'static str {
        ::jack::jack_sys::JACK_LIB
    }

    /// Pure selection rule: the explicit override file (SLOOPER_JACK_DLL,
    /// a full path) wins; otherwise the first directory containing a file
    /// named EXACTLY `dll_name` (search order as given). The override must
    /// carry the expected file name: jack-sys loads by the BARE `JACK_LIB`
    /// name, so an override with any other file name could never be
    /// resolved back by the OS loader — reject it loudly instead of
    /// half-working.
    pub fn pick(override_file: Option<&Path>, dirs: &[PathBuf], dll_name: &str) -> Option<PathBuf> {
        if let Some(p) = override_file {
            if p.is_file() {
                if p.file_name().and_then(|n| n.to_str()) == Some(dll_name) {
                    return Some(p.to_path_buf());
                }
                eprintln!(
                    "[slooper] SLOOPER_JACK_DLL={} ignored: file name must be {dll_name} \
                     (jack-sys dlopens that bare name)",
                    p.display()
                );
            }
        }
        dirs.iter().map(|d| d.join(dll_name)).find(|c| c.is_file())
    }

    /// Candidate directories under a Program Files root for jack2 /
    /// jackbridge installs: every top-level `Jack*` dir plus the `lib64`,
    /// `bin` and `lib` subdirs its installers have historically used,
    /// sorted for deterministic order across machines.
    pub fn jack_dirs_in(program_files: &Path) -> Vec<PathBuf> {
        let Ok(rd) = std::fs::read_dir(program_files) else {
            return Vec::new();
        };
        let mut roots: Vec<PathBuf> = rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.is_dir()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .map(|n| n.to_ascii_lowercase().starts_with("jack"))
                        .unwrap_or(false)
            })
            .collect();
        roots.sort();
        let mut out = Vec::new();
        for r in roots {
            out.push(r.clone());
            for sub in ["lib64", "bin", "lib"] {
                out.push(r.join(sub));
            }
        }
        out
    }

    /// On-disk proof that `path` is a usable JACK library WITHOUT entering
    /// jack-sys (whose lazy loader would panic on a bad load): dlopen it
    /// and require the `jack_client_open` export. A good handle is LEAKED
    /// on purpose (repo rule: foreign audio libraries are never dlclosed).
    #[cfg(windows)]
    pub fn validate(path: &Path) -> bool {
        match unsafe { libloading::Library::new(path) } {
            Ok(lib) => {
                let ok = unsafe {
                    lib.get::<unsafe extern "C" fn()>(b"jack_client_open")
                        .is_ok()
                };
                if ok {
                    std::mem::forget(lib);
                } else {
                    eprintln!(
                        "[slooper] {} does not export jack_client_open",
                        path.display()
                    );
                }
                ok
            }
            Err(e) => {
                eprintln!("[slooper] {} does not load: {e}", path.display());
                false
            }
        }
    }

    /// Make the BARE-name `LoadLibraryW(JACK_LIB)` that jack-sys performs
    /// resolve to `path`: SetDllDirectoryW redirects the process-wide
    /// search immediately; the PATH prepend is belt-and-braces and carries
    /// the directory to child processes as well.
    #[cfg(windows)]
    fn make_findable(path: &Path) {
        use std::os::windows::ffi::OsStrExt;
        let Some(dir) = path.parent() else { return };
        let wide: Vec<u16> = dir
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let _ok = unsafe {
            windows::Win32::System::LibraryLoader::SetDllDirectoryW(windows::core::PCWSTR(
                wide.as_ptr(),
            ))
        };
        let dir_s = dir.display().to_string();
        let old = std::env::var("PATH").unwrap_or_default();
        if !old.split(';').any(|d| {
            d.trim_end_matches('\\')
                .eq_ignore_ascii_case(dir_s.trim_end_matches('\\'))
        }) {
            std::env::set_var("PATH", format!("{dir_s};{old}"));
        }
    }

    /// Discovery order on Windows: SLOOPER_JACK_DLL, then every PATH dir,
    /// then `%PROGRAMFILES%\Jack*` install layouts — first hit that
    /// `validate`s wins. No env reads beyond the caller-provided override
    /// and PATH/PROGRAMFILES (tests pass synthetic dirs via `pick`).
    #[cfg(windows)]
    pub fn discover(override_file: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
        let name = dll_name();
        let mut dirs: Vec<PathBuf> =
            std::env::split_paths(&std::env::var("PATH").unwrap_or_default())
                .filter(|d| !d.as_os_str().is_empty())
                .collect();
        if let Some(pf) = std::env::var_os("PROGRAMFILES") {
            dirs.extend(jack_dirs_in(Path::new(&pf)));
        }
        let hit = pick(override_file.map(Path::new), &dirs, name)?;
        if !validate(&hit) {
            eprintln!(
                "[slooper] {} found but is not a usable JACK library",
                hit.display()
            );
            return None;
        }
        eprintln!("[slooper] native JACK: {}", hit.display());
        Some(hit)
    }

    /// The one probe behind backend resolution AND the settings selector
    /// (they must agree). Runs at most once per process; its side effects
    /// (PATH prepend + leaked handle) happen only on success and only
    /// before any jack-sys call, which is exactly the contract the loader
    /// needs.
    #[cfg(windows)]
    pub fn found() -> Option<&'static Path> {
        static FOUND: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
        FOUND
            .get_or_init(|| {
                let p = discover(std::env::var_os("SLOOPER_JACK_DLL").as_deref())?;
                make_findable(&p);
                Some(p)
            })
            .as_deref()
    }

    /// Linux twin of the probe: discovery is a Windows concept (JACK is
    /// THE backend here), so it always reports "not found". Exists so the
    /// OS-neutral selector code compiles and pins identically on both.
    #[cfg(not(windows))]
    pub fn found() -> Option<&'static Path> {
        None
    }
}
