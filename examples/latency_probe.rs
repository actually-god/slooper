//! v281 latency audit — the reproducible measurement rig (card t_0c0fffb4).
//!
//! `docs/LATENCY.md` carries the findings this tool produced; this file is
//! the METHODOLOGY made executable. One impulse, two questions.
//!
//! MEASUREMENT MODEL (what the numbers mean):
//! - `latency_ms_*` = the measured graph-traversal delta: emit timestamp ->
//!   arrival timestamp, both on the server clock (µs). On a same-cycle
//!   topological graph this is ~0 cycles (plus processing jitter): it is what
//!   a route ADDS on top of the server's period structure.
//! - `period_floor_ms` = the STRUCTURAL one-way floor: one observed server
//!   period. Every client's output queues behind the current period boundary,
//!   so capture->playback can never beat it. End-to-end route latency =
//!   period_floor + traversal delta. This is the term the JACK buffer-size
//!   negotiation moves.
//!
//! 1. **Server cycle floor** (default mode): TWO probe clients — a source
//!    client emitting a 1-sample impulse and a sink client detecting it —
//!    wired A:out -> B:in. Two clients are mandatory: a single-client
//!    self-patch ALIASES the in/out port buffers on this host's pipewire-jack
//!    (the graph passes the buffer pointer straight through — measured
//!    2026-12-06: the probe read its own write back in the same callback,
//!    delta=0 for 8/8 impulses, zero information), and a single client that
//!    is both source and sink can never observe same-cycle delivery (its own
//!    callback already ran this cycle).
//!
//! 2. **Full live route** (`--via-slooper`): start slooper's OWN backend
//!    (`slooper::audio::Backend::start()` — the same seam the app and the
//!    e2e suite use), patch the probe source into slooper's `in0` slot and
//!    capture slooper's `out0` into the probe sink: external source -> JACK
//!    cycle -> slooper monitor -> (track chain -> routing -> master chain) ->
//!    JACK cycle -> sink. The engine's own contribution is pinned to ZERO
//!    blocks by `v281_monitor_route_same_block` in src/audio/mod.rs; this
//!    mode measures what the route adds on top of the period floor.
//!
//! `--set-buf N` additionally proves the negotiation lever: it requests a
//! quantum after the baseline measurement, re-measures, and RESTORES the
//! original buffer size on the way out (the probe must never leave the
//! system's audio graph changed).
//!
//! Usage:
//!   cargo run --example latency_probe
//!   cargo run --example latency_probe -- --via-slooper
//!   cargo run --example latency_probe -- --set-buf 256
//!
//! Output is KEY=*** lines (parseable by `scripts/latency-audit.sh`) plus a
//! human summary. No JACK server -> a clear message and exit 2 (NO_START:
//! the probe never spawns a server, same ethos as the app).
//!
//! Ownership note: `jack::Client::activate_async` CONSUMES the client, so the
//! negotiation proof goes through `AsyncClient::deactivate` (which hands the
//! Client and the handler back) -> `set_buffer_size` -> reactivate. During
//! an activation, client queries go through `AsyncClient::as_client`.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ::jack::jack_sys as j;
use ::jack::{
    AsyncClient, AudioIn, AudioOut, Client, ClientOptions, Control, ProcessHandler, ProcessScope,
};

/// One measured impulse: (emitted_at_us, arrived_at_us, peak_amplitude).
/// Both timestamps are server-clock microseconds, comparable across clients.
type Delta = (u64, u64, f32);

/// The process handler. `emit_raw` null => pure sink (no emit side);
/// `detect_raw` null => pure source (no detect side). Baseline mode runs two
/// of these on two clients; via-slooper mode runs one with both sides live.
///
/// State discipline: atomics + two brief mutexes (the emit-time FIFO is
/// shared between the two clients' handlers in baseline mode). JACK runs
/// client process callbacks serialized per quantum, so the pusher (source
/// client) and the popper (sink client) never run concurrently; should a
/// lock ever be poisoned, the `if let Ok` guards SKIP that sample — a lost
/// delta, never a stall (lock sites :129/:155/:157). `prev_peak` is
/// RT-thread-only state.
struct Probe {
    emit_raw: *mut j::jack_port_t,
    detect_raw: *mut j::jack_port_t,
    cycle: AtomicU64,
    emit_at: AtomicU64,
    gap: u64,
    /// FIFO of emit timestamps (server-clock µs). The emit side pushes; the
    /// detect side pops the oldest on each rising edge — pairing an arrival
    /// with the OLDEST pending emit is correct for ANY fixed server delay
    /// (the naive "emit cycle vs last emit" guard breaks as soon as the delay
    /// exceeds the emit gap — measured 2026-12-06 on this pipewire-jack
    /// host, where every delta was silently lost).
    times: Arc<Mutex<VecDeque<u64>>>,
    deltas: Arc<Mutex<Vec<Delta>>>,
    /// Observed process-buffer length (frames). PipeWire-JACK may hand the
    /// client a different buffer than `Client::buffer_size()` reports — the
    /// cycle-equivalent conversion MUST use this, not the reported figure.
    obs_n: Arc<AtomicU64>,
    /// LATENCY_DEBUG=1: trace cycles/emit/peak on stderr (diagnostic only).
    debug: bool,
    /// Rising-edge detector: an impulse can sit in the input buffer for
    /// several consecutive callbacks; only the FIRST callback that sees it
    /// records an arrival (later callbacks still seeing it are the same
    /// impulse, not a new one).
    prev_peak: bool,
}

// The raw port pointers are registered BEFORE activation and live for the
// whole client lifetime (the app's RawPorts law: the jack crate's Port has no
// Drop-unregister, and the client outlives every local Port value here); they
// are only ever touched from the client's RT callback thread.
unsafe impl Send for Probe {}

impl ProcessHandler for Probe {
    fn process(&mut self, client: &Client, ps: &ProcessScope) -> Control {
        let n = ps.n_frames() as usize;
        let cycle = self.cycle.fetch_add(1, Relaxed);
        self.obs_n.store(n as u64, Relaxed);
        let now_us: u64 = client.time();
        unsafe {
            // ---- emit side ----
            if !self.emit_raw.is_null() {
                let out = std::slice::from_raw_parts_mut(
                    j::jack_port_get_buffer(self.emit_raw, ps.n_frames()) as *mut f32,
                    n,
                );
                // Fully overwrite every cycle (a stale tail would fake arrivals).
                out.fill(0.0);
                if cycle == self.emit_at.load(Relaxed) {
                    out[0] = 1.0;
                    self.emit_at.store(cycle + self.gap, Relaxed);
                    if let Ok(mut t) = self.times.lock() {
                        t.push_back(now_us);
                        while t.len() > 16 {
                            t.pop_front();
                        }
                    }
                }
            }
            // ---- detect side ----
            if !self.detect_raw.is_null() {
                let detect = std::slice::from_raw_parts(
                    j::jack_port_get_buffer(self.detect_raw, ps.n_frames()) as *const f32,
                    n,
                );
                let mut peak = 0.0f32;
                let mut now_peak = false;
                for &v in detect.iter() {
                    let a = v.abs();
                    if a > peak {
                        peak = a;
                    }
                    if a > 0.25 {
                        now_peak = true;
                    }
                }
                if now_peak && !self.prev_peak {
                    if let Ok(mut t) = self.times.lock() {
                        if let Some(em) = t.pop_front() {
                            if let Ok(mut d) = self.deltas.lock() {
                                d.push((em, now_us, peak));
                            }
                        }
                    }
                }
                self.prev_peak = now_peak;
                if self.debug && cycle.is_multiple_of(16) {
                    let backlog = self.times.lock().map(|t| t.len()).unwrap_or(0);
                    eprintln!(
                        "[dbg] cycle={cycle} times_backlog={backlog} detect_peak={peak:.4} buf_n={n}"
                    );
                }
            }
        }
        Control::Continue
    }
}

/// Parse the collected deltas into the KEY=*** report lines.
/// `client` is read for the CURRENT reported quantum; `obs_n` holds the
/// buffer length the process callback ACTUALLY receives — PipeWire-JACK may
/// hand out a different figure than `buffer_size()` reports, and the
/// cycle-equivalent conversion must use the observed cycle, not the reported
/// one. The latency itself comes from the server-clock deltas (µs).
fn report(
    label: &str,
    deltas: &Arc<Mutex<Vec<Delta>>>,
    client: &Client,
    obs_n: &Arc<AtomicU64>,
    want: u64,
) {
    let mut v: Vec<Delta> = deltas.lock().unwrap().clone();
    v.sort_by_key(|d| d.1.saturating_sub(d.0));
    if v.is_empty() {
        println!("{label}result=NO_IMPULSES_DETECTED");
        return;
    }
    let reported = client.buffer_size() as u64;
    let obs = obs_n.load(Relaxed).max(1);
    let sr = client.sample_rate() as f64;
    let us: Vec<u64> = v.iter().map(|d| d.1.saturating_sub(d.0)).collect();
    // Cycle-equivalent of the measured delay, in OBSERVED process buffers.
    let cyc: Vec<u64> = us
        .iter()
        .map(|&x| (x as f64 * sr / 1e6 / obs as f64).round() as u64)
        .collect();
    let peak = v.iter().map(|d| d.2).fold(0.0f32, f32::max);
    let med = us[us.len() / 2];
    let med_c = cyc[cyc.len() / 2];
    println!("{label}impulses={}/{}", v.len(), want);
    println!("{label}observed_cycle_frames={obs}");
    // The STRUCTURAL one-way floor: one server period. Every client's output
    // is queued behind the current period boundary, so capture->playback can
    // never beat one observed cycle — the graph traversal delta below is what
    // routes ADD on top of it. This is the term buffer negotiation moves.
    println!("{label}period_floor_ms={:.4}", obs as f64 * 1000.0 / sr);
    if obs != reported {
        println!(
            "{label}NOTE: server hands {obs}-frame process buffers while buffer_size() reports {reported} — cycle-equivalents use the OBSERVED cycle"
        );
    }
    println!(
        "{label}latency_us_min={}_median={}_max={}",
        us[0],
        med,
        us[us.len() - 1]
    );
    println!(
        "{label}latency_ms_min={:.4}_median={:.4}_max={:.4}",
        us[0] as f64 / 1000.0,
        med as f64 / 1000.0,
        us[us.len() - 1] as f64 / 1000.0
    );
    println!(
        "{label}delta_cycles_equiv_min={}_median={}_max={}",
        cyc[0],
        med_c,
        cyc[cyc.len() - 1]
    );
    println!("{label}peak_amplitude={peak:.6}");
    println!(
        "{label}summary: {} impulse(s), median {:.3} ms (= {} observed cycles of {} frames) ",
        v.len(),
        med as f64 / 1000.0,
        med_c,
        obs
    );
}

/// Wait until `want` deltas are collected (or the budget burns down).
fn collect(deltas: &Arc<Mutex<Vec<Delta>>>, want: u64, secs: u64) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < deadline {
        if deltas.lock().map(|d| d.len()).unwrap_or(0) >= want as usize {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// pipewire-jack's port registration and client activation are ASYNC server-
/// side: an immediate connect_ports_by_name can fail with EINVAL ("port is
/// not part of an active client") even though the local call returned Ok.
/// Bounded retry until the server graph catches up.
fn connect_retry(client: &Client, from: &str, to: &str, secs: u64) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(secs);
    let mut last = String::from("not attempted");
    while Instant::now() < deadline {
        match client.connect_ports_by_name(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last = e.to_string();
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
    Err(last)
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut set_buf: Option<u32> = None;
    let mut via_slooper = false;
    let mut gap: u64 = 12;
    let mut want: u64 = 16;
    let mut i = 0;
    while i < argv.len() {
        match argv[i].as_str() {
            "--set-buf" => {
                set_buf = Some(argv.get(i + 1).and_then(|s| s.parse().ok()).unwrap_or_else(|| {
                    eprintln!("--set-buf needs a frame count");
                    std::process::exit(2)
                }));
                i += 1;
            }
            "--via-slooper" => via_slooper = true,
            "--gap" => {
                gap = argv
                    .get(i + 1)
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(12)
                    .max(2);
                i += 1;
            }
            "--impulses" => {
                want = argv
                    .get(i + 1)
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(16)
                    .max(1);
                i += 1;
            }
            other => {
                eprintln!("unknown arg: {other}");
                std::process::exit(2);
            }
        }
        i += 1;
    }

    let src_name = if via_slooper {
        "slooper-latency-probe"
    } else {
        "slooper-latency-src"
    };
    let (client_a, _status) = match Client::new(src_name, ClientOptions::NO_START_SERVER) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[latency-probe] no JACK/PipeWire-JACK server: {e}");
            std::process::exit(2);
        }
    };
    let sr = client_a.sample_rate();
    let buf0 = client_a.buffer_size();
    println!(
        "mode={}",
        if via_slooper { "via-slooper" } else { "server-floor" }
    );
    println!("sample_rate={sr}");
    println!("buffer_size={buf0}");
    println!("period_ms={:.4}", buf0 as f64 * 1000.0 / sr as f64);

    // ---- patch layout ----------------------------------------------------
    // server-floor: client A emits (lsrc), client B detects (lsnk), wired
    //   A:lsrc -> B:lsnk. Two clients because a self-patch aliases.
    // via-slooper: one client with a source (lsrc) + a sink (lsnk); the
    //   wiring into slooper happens through Backend Cmd::Apply below.
    let deltas: Arc<Mutex<Vec<Delta>>> = Arc::new(Mutex::new(Vec::new()));
    let times: Arc<Mutex<VecDeque<u64>>> = Arc::new(Mutex::new(VecDeque::new()));
    let obs_n: Arc<AtomicU64> = Arc::new(AtomicU64::new(0));
    let debug = std::env::var_os("LATENCY_DEBUG").is_some();
    let mk = |emit_raw, detect_raw| Probe {
        emit_raw,
        detect_raw,
        cycle: AtomicU64::new(0),
        emit_at: AtomicU64::new(8),
        gap,
        times: times.clone(),
        deltas: deltas.clone(),
        obs_n: obs_n.clone(),
        debug,
        prev_peak: false,
    };

    // BOTH modes run two clients (src emits, snk detects): a self-patch or a
    // single client that is both source and sink cannot see same-cycle graph
    // delivery — its own callback already ran this cycle. The two-client
    // topology measures what the graph + engine add on top of the structural
    // period floor (reported separately as period_floor_ms). Declared here,
    // assigned in the patch-layout block below.
    let mut client_b: Option<Client>;
    let (probe_a, probe_b, connect_pair) = {
        let cb = match Client::new("slooper-latency-snk", ClientOptions::NO_START_SERVER) {
            Ok((c, _st)) => c,
            Err(e) => {
                eprintln!("[latency-probe] no sink client: {e}");
                std::process::exit(2);
            }
        };
        let out = client_a
            .register_port("lsrc", AudioOut::default())
            .expect("register lsrc");
        let inp = cb.register_port("lsnk", AudioIn::default()).expect("register lsnk");
        let a_name = client_a.name().to_string();
        let b_name = cb.name().to_string();
        client_b = Some(cb);
        // server-floor: wire A:lsrc -> B:lsnk directly (post-activation).
        // via-slooper: no direct wire — Backend Cmd::Apply connects
        //   A:lsrc -> slooper in0 and slooper out0 -> B:lsnk instead.
        let pair = if via_slooper {
            None
        } else {
            Some((format!("{a_name}:lsrc"), format!("{b_name}:lsnk")))
        };
        (
            mk(out.raw(), std::ptr::null_mut()),
            Some(mk(std::ptr::null_mut(), inp.raw())),
            pair,
        )
    };
    let emit_name = Some(format!("{}:lsrc", client_a.name()));
    let detect_name = Some(format!("{}:lsnk", client_b.as_ref().unwrap().name()));

    // One activation per measurement phase; the clients ride inside.
    let mut act_a: Option<AsyncClient<(), Probe>> =
        Some(client_a.activate_async((), probe_a).expect("activate src client"));
    let mut act_b: Option<AsyncClient<(), Probe>> = None;
    if let Some(cb) = client_b.take() {
        let pb = probe_b.expect("sink handler");
        act_b = Some(cb.activate_async((), pb).expect("activate snk client"));
    }

    // Loopback wiring (post-activation; the first emit is 8 cycles out, so
    // nothing is lost in the wiring window).
    if let Some((src_port, snk_port)) = connect_pair {
        if let Err(e) = connect_retry(
            act_a.as_ref().unwrap().as_client(),
            &src_port,
            &snk_port,
            8,
        ) {
            eprintln!("[latency-probe] loopback connect failed: {e}");
            std::process::exit(2);
        }
    }

    // ---- via-slooper: start the real backend and wire the route ----------
    let mut backend: Option<slooper::audio::Backend> = None;
    if via_slooper {
        use slooper::audio::{Backend, Cmd, Evt};
        let b = Backend::start();
        // Wait for the app's own Ready (client name + rate) or an honest
        // Unavailable — the e2e bootstrap contract, same shapes.
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut slooper_name = None;
        while Instant::now() < deadline {
            match b.evt_rx.recv_timeout(Duration::from_millis(200)) {
                Ok(Evt::Ready { client_name, .. }) => {
                    slooper_name = Some(client_name);
                    break;
                }
                Ok(Evt::Unavailable(m)) | Ok(Evt::Error(m)) => {
                    eprintln!("[latency-probe] slooper backend unavailable: {m}");
                    std::process::exit(2);
                }
                Ok(_) => {}
                Err(_) => {}
            }
        }
        let Some(slooper_name) = slooper_name else {
            eprintln!("[latency-probe] slooper backend never came up");
            std::process::exit(2);
        };
        // in0 <- our source; our sink <- slooper out0 (slot 0, mono-downmix
        // routing bits = (L+R)/sqrt2, the bit-exact legacy fold).
        b.cmd(Cmd::Apply {
            ins: vec![emit_name.clone().expect("source port name")],
            outs: vec![(detect_name.clone().expect("sink port name"), 3u8)],
        });
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut applied = false;
        while Instant::now() < deadline {
            match b.evt_rx.recv_timeout(Duration::from_millis(200)) {
                Ok(Evt::Applied { ins, outs }) if ins == 1 && outs == 1 => {
                    applied = true;
                    break;
                }
                Ok(_) => {}
                Err(_) => {}
            }
        }
        if !applied {
            eprintln!("[latency-probe] slooper layout not applied");
            std::process::exit(2);
        }
        println!("slooper_client={slooper_name}");
        println!("route=in0->monitor->master->out0");
        // Emits that happened before the wiring landed are homeless: their
        // FIFO entries would pair with a later arrival and inflate its delta.
        // Clear both queues now — the next emit (<= gap cycles out) starts a
        // clean measurement.
        deltas.lock().unwrap().clear();
        times.lock().unwrap().clear();
        backend = Some(b);
    }

    // ---- baseline measurement ---------------------------------------------
    collect(&deltas, want, 20);
    report(
        "",
        &deltas,
        act_a.as_ref().unwrap().as_client(),
        &obs_n,
        want,
    );

    // ---- negotiation proof -------------------------------------------------
    // deactivate hands the Clients (and the handlers) back, so the quantum can
    // be changed and the measurement redone at the new period; the original
    // buffer size is restored on the way out.
    let mut clients_closed = false;
    if let Some(target) = set_buf {
        let (ca, _n, pa) = act_a.take().unwrap().deactivate().expect("deactivate src");
        let (cb_opt, pb_opt) = match act_b.take() {
            Some(ab) => {
                let (c, _n, p) = ab.deactivate().expect("deactivate snk");
                (Some(c), Some(p))
            }
            None => (None, None),
        };
        deltas.lock().unwrap().clear();
        println!("--- negotiation proof: requesting {target} frames ---");
        match ca.set_buffer_size(target) {
            Ok(()) => {}
            Err(e) => println!("set_buffer_size_refused={e}"),
        }
        // Give the server graph a moment to re-create at the new quantum.
        std::thread::sleep(Duration::from_millis(600));
        let now = ca.buffer_size();
        println!("requested={target}");
        println!("actual_buffer_size={now}");
        // The link may have been re-created; re-patch if nothing flows.
        // (via-slooper: a quantum change ALSO drops slooper's cross-client
        // wiring — the else-branch below re-issues Cmd::Apply to re-establish
        // it; measured 2026-12-06: the route went dead after the change.)
        // Re-patching must happen AFTER re-activation (pipewire-jack
        // refuses connections from inactive clients — same law as startup).
        act_a = Some(ca.activate_async((), pa).expect("reactivate src"));
        if let (Some(cb), Some(pb)) = (cb_opt, pb_opt) {
            act_b = Some(cb.activate_async((), pb).expect("reactivate snk"));
        }
        if !via_slooper {
            let _ = connect_retry(
                act_a.as_ref().unwrap().as_client(),
                "slooper-latency-src:lsrc",
                "slooper-latency-snk:lsnk",
                3,
            );
        } else if let Some(b) = backend.as_ref() {
            // A quantum change recreates the server graph and DROPS
            // cross-client connections (measured 2026-12-06: the via-slooper
            // route went dead after the change). Re-issue slooper's layout so
            // the after_ measurement runs on a live route.
            use slooper::audio::{Cmd, Evt};
            b.cmd(Cmd::Apply {
                ins: vec![emit_name.clone().expect("source port name")],
                outs: vec![(detect_name.clone().expect("sink port name"), 3u8)],
            });
            let deadline = Instant::now() + Duration::from_secs(8);
            let mut rewired = false;
            while Instant::now() < deadline {
                match b.evt_rx.recv_timeout(Duration::from_millis(200)) {
                    Ok(Evt::Applied { ins, outs }) if ins == 1 && outs == 1 => {
                        rewired = true;
                        break;
                    }
                    Ok(_) => {}
                    Err(_) => {}
                }
            }
            if !rewired {
                println!("after_result=REWIRE_FAILED");
            }
            // Clear any pre-rewire noise: after_ measures only the
            // post-change route.
            deltas.lock().unwrap().clear();
            times.lock().unwrap().clear();
        }
        collect(&deltas, want, 20);
        report(
            "after_",
            &deltas,
            act_a.as_ref().unwrap().as_client(),
            &obs_n,
            want,
        );
        // ---- restore (the probe must never leave the graph changed) -------
        let (ca2, _n1, _p1) = act_a.take().unwrap().deactivate().expect("deactivate for restore");
        if let Some(ab) = act_b.take() {
            let (_cb2, _n2, _p2) = ab.deactivate().expect("deactivate snk restore");
        }
        let _ = ca2.set_buffer_size(buf0);
        std::thread::sleep(Duration::from_millis(300));
        // VERIFY the restore by OBSERVING the process buffer (the reported
        // buffer_size() lied in both directions on this server class — the
        // process callback's n_frames is the only truth). A throwaway
        // observer client joins the graph at the current quantum and stores
        // n_frames every cycle; no connection or impulses needed. One retry,
        // then an honest warning. (The observer gets its own client: moving
        // ca2 into a verify activation would close it before the retry.)
        let mut restored_obs = 0u64;
        for attempt in 1..=2 {
            match Client::new("slooper-latency-verify", ClientOptions::NO_START_SERVER) {
                Ok((cv, _st)) => {
                    let act_v = cv
                        .activate_async((), mk(std::ptr::null_mut(), std::ptr::null_mut()))
                        .expect("activate observer");
                    std::thread::sleep(Duration::from_millis(400));
                    restored_obs = obs_n.load(Relaxed);
                    drop(act_v); // deactivate + close the observer client
                }
                Err(e) => {
                    eprintln!("[latency-probe] cannot verify restore (no client): {e}");
                    break;
                }
            }
            println!("restore_attempt={attempt} restored_observed_cycle_frames={restored_obs}");
            if restored_obs == buf0 as u64 {
                break;
            }
            if attempt == 1 {
                let _ = ca2.set_buffer_size(buf0);
                std::thread::sleep(Duration::from_millis(300));
            }
        }
        if restored_obs != buf0 as u64 {
            eprintln!(
                "[latency-probe] WARNING: quantum restore unverified (want {buf0}, observed {restored_obs}) — pipewire may re-adapt on its own"
            );
        } else {
            println!("restored_buffer_size={restored_obs}");
        }
        drop(ca2); // Client::Drop -> jack_client_close
        clients_closed = true;
    }

    drop(backend); // Cmd::Quit + bounded join (Backend's Drop law)
    if !clients_closed {
        drop(act_a.take()); // AsyncClient::Drop -> deactivate + close client
        drop(act_b.take());
    }
    println!("[latency-probe] done");
}