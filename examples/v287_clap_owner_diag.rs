// v287 diagnostic (card t_ac31c384): CLAP editor "blue sentinel, never
// paints" — reproduce through the PRODUCTION code path and find out WHY
// the JUCE child never shows content.
//
//   cargo run --example v287_clap_owner_diag -- /home/admin/.clap/CHOWTapeModel.clap
//
// Timeline (all censuses are SERVER-SIDE XGetImage pixel histograms of the
// container AND every child window — ground truth, not the host's blind
// `painted` flag which a merely-mapped sized child satisfies):
//   t=1s  baseline census + thread dump
//   t=3s  census (has anything painted by itself?)
//   t=4s  TRIGGER A: unmap+remap every child (forces server Expose flood)
//   t=6s  census (did JUCE see the Expose?)
//   t=7s  TRIGGER B: nudge container resize (Live phase -> gui.set_size)
//   t=9s  census
//   t=13s TRIGGER C: XClearWindow+XMapSubwindows+XRaiseWindow on container
//   t=15s census
//   t=16..21s thread CPU delta (is ANY JUCE thread alive/working?)
//   t=21s final census + capture; close.
// Env: V287_INLINE=1 forces the v259 single-thread shape (SLOOPER_EDITOR_PROBE
// + KEEP) for the pin-rig comparison — NOTE probe containers are
// override-redirect (capture-invisible by design) but the XGetImage census
// still reads server-side pixels.
use std::path::Path;
use std::time::{Duration, Instant};

use slooper::vsthost::{open, VstKind};

// ---- minimal Xlib (offsets pinned by v102_xattr_offsets_pinned) ----
#[repr(C, align(8))]
struct XWindowAttrs {
    raw: [u8; 136],
}
impl XWindowAttrs {
    fn new() -> Self {
        XWindowAttrs { raw: [0u8; 136] }
    }
    fn width(&self) -> u32 {
        i32::from_ne_bytes(self.raw[8..12].try_into().unwrap()) as u32
    }
    fn height(&self) -> u32 {
        i32::from_ne_bytes(self.raw[12..16].try_into().unwrap()) as u32
    }
    fn map_state(&self) -> i32 {
        i32::from_ne_bytes(self.raw[92..96].try_into().unwrap())
    }
}
#[link(name = "X11")]
unsafe extern "C" {
    fn XOpenDisplay(name: *const i8) -> *mut u8;
    fn XCloseDisplay(d: *mut u8) -> i32;
    fn XGetWindowAttributes(d: *mut u8, w: u64, a: *mut XWindowAttrs) -> i32;
    fn XQueryTree(d: *mut u8, w: u64, root: *mut u64, parent: *mut u64, kids: *mut *mut u64, n: *mut i32) -> i32;
    fn XFree(p: *mut u8) -> i32;
    fn XGetImage(d: *mut u8, w: u64, x: i32, y: i32, ww: u32, hh: u32, plane: u64, hw: i32) -> *mut u8;
    fn XGetPixel(img: *mut u8, x: i32, y: i32) -> u64;
    fn XDestroyImage(img: *mut u8);
    fn XMapWindow(d: *mut u8, w: u64) -> i32;
    fn XUnmapWindow(d: *mut u8, w: u64) -> i32;
    fn XResizeWindow(d: *mut u8, w: u64, ww: i32, hh: i32) -> i32;
    fn XClearWindow(d: *mut u8, w: u64) -> i32;
    fn XMapSubwindows(d: *mut u8, w: u64) -> i32;
    fn XRaiseWindow(d: *mut u8, w: u64) -> i32;
    fn XSync(d: *mut u8, chk: i32) -> i32;
    fn XFlush(d: *mut u8) -> i32;
}
const CONTAINER_BG: u64 = 0x2A16B4;

/// Pixel histogram of one window (grid-sampled): sentinel-blue / black /
/// content, plus the first content pixel seen.
unsafe fn census(d: *mut u8, w: u64, label: &str) -> (u64, u64, u64) {
    let mut a = XWindowAttrs::new();
    if XGetWindowAttributes(d, w, &mut a) == 0 {
        eprintln!("[census] {label} {w:x}: XGetWindowAttributes FAILED");
        return (0, 0, 0);
    }
    let map = a.map_state(); // 0=Unmapped 1=AttributeOnly 2=Viewable
    let (ww, hh) = (a.width(), a.height());
    eprintln!("[census] {label} {w:x}: map_state={map} size={ww}x{hh}");
    if map == 0 || ww == 0 || hh == 0 {
        return (0, 0, 0);
    }
    let img = XGetImage(d, w, 0, 0, ww, hh, !0u64, 2);
    if img.is_null() {
        eprintln!("[census] {label}: XGetImage null");
        return (0, 0, 0);
    }
    let mut blue = 0u64;
    let mut black = 0u64;
    let mut other = 0u64;
    let mut other_sample = 0u64;
    let step = 7;
    let mut y = 0;
    while y < hh as i32 {
        let mut x = 0;
        while x < ww as i32 {
            let p = XGetPixel(img, x, y);
            if p == CONTAINER_BG { blue += 1; }
            else if p == 0 { black += 1; }
            else { other += 1; if other_sample == 0 { other_sample = p; } }
            x += step;
        }
        y += step;
    }
    XDestroyImage(img);
    let total = blue + black + other;
    eprintln!(
        "[census] {label}: sampled={total} sentinel_blue={blue} black={black} CONTENT={other} ({:.1}%) first_content_px={other_sample:#x}",
        if total > 0 { 100.0 * other as f64 / total as f64 } else { 0.0 }
    );
    (blue, black, other)
}

unsafe fn child_ids(d: *mut u8, w: u64) -> Vec<u64> {
    let mut root = 0u64;
    let mut parent = 0u64;
    let mut kids: *mut u64 = std::ptr::null_mut();
    let mut n = 0i32;
    if XQueryTree(d, w, &mut root, &mut parent, &mut kids, &mut n) != 0 {
        let list = if kids.is_null() { Vec::new() } else { std::slice::from_raw_parts(kids, n.max(0) as usize).to_vec() };
        if !kids.is_null() { XFree(kids as *mut u8); }
        return list;
    }
    Vec::new()
}

unsafe fn census_tree(d: *mut u8, container: u64, tag: &str) {
    census(d, container, &format!("{tag}/CONTAINER"));
    for (i, k) in child_ids(d, container).iter().enumerate() {
        census(d, *k, &format!("{tag}/child[{i}]"));
    }
}

/// (name, utime+stime in clock ticks) for every thread of this process.
fn task_cpu() -> Vec<(String, u64)> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir("/proc/self/task") {
        for t in entries.flatten() {
            let name = std::fs::read_to_string(t.path().join("comm"))
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|_| "?".into());
            // /proc/PID/task/TID/stat: utime=field14 stime=field15 (1-indexed);
            // comm may contain spaces — split AFTER the last ')'.
            if let Ok(stat) = std::fs::read_to_string(t.path().join("stat")) {
                if let Some(rest) = stat.rsplit_once(')').map(|(_, r)| r) {
                    let f: Vec<&str> = rest.split_whitespace().collect();
                    let ut = f.get(11).and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
                    let st = f.get(12).and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
                    out.push((name, ut + st));
                }
            }
        }
    }
    out.sort();
    out
}

fn task_dump(tag: &str) {
    let t = task_cpu();
    eprintln!(
        "[tasks@{tag}] {} threads: {}",
        t.len(),
        t.iter().map(|(n, c)| format!("{n}:{c}")).collect::<Vec<_>>().join(" ")
    );
}

fn task_delta(tag: &str) {
    let a = task_cpu();
    std::thread::sleep(Duration::from_secs(5));
    let b = task_cpu();
    eprintln!("[task-delta@{tag}] 5s CPU burn:");
    for (name, base) in &a {
        if let Some((_, now)) = b.iter().find(|(n, _)| n == name) {
            let d = now.saturating_sub(*base);
            if d > 0 {
                eprintln!("  {name}: +{d} ticks");
            }
        }
    }
    let only_a: Vec<&str> = a.iter().map(|(n, _)| n.as_str()).filter(|n| !b.iter().any(|(m, _)| m == n)).collect();
    if !only_a.is_empty() {
        eprintln!("  vanished: {only_a:?}");
    }
}

fn main() {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "/home/admin/.clap/CHOWTapeModel.clap".to_string());
    if std::env::var_os("V287_INLINE").is_some() {
        std::env::set_var("SLOOPER_EDITOR_PROBE", "1");
        std::env::set_var("SLOOPER_VSTEDIT_KEEP", "1");
        eprintln!("[diag] INLINE mode (pin-rig shape: caller thread = owner)");
    }
    eprintln!("[diag] open {path}");
    let load = open(Path::new(&path), VstKind::Clap, 48_000, None)
        .unwrap_or_else(|e| panic!("open {path}: {e}"));
    let entry = load.entry;
    eprintln!("[diag] loaded name={} has_editor={}", entry.name(), entry.has_editor());
    let mut win = entry
        .open_clap_editor(48_000, entry.name())
        .unwrap_or_else(|e| panic!("open_clap_editor: {e}"));

    let t0 = Instant::now();
    let cap_path = std::env::var("V287_CAP_PATH")
        .unwrap_or_else(|_| "/home/admin/.hermes/profiles/bug-fixer/cache/scratch/v287/selfcap.png".into());
    let mut captured = false;
    let d = unsafe { XOpenDisplay(std::ptr::null()) };
    assert!(!d.is_null(), "no X display — run on the desktop session");
    let mut last_log = 0u128;
    loop {
        std::thread::sleep(Duration::from_millis(100));
        let el = t0.elapsed().as_millis();
        if el >= 1000 && el < 1100 {
            unsafe { census_tree(d, win.xid(), "t1-baseline") };
            task_dump("1s");
        }
        if el >= 3000 && el < 3100 {
            unsafe { census_tree(d, win.xid(), "t3") };
        }
        if el >= 4000 && el < 4100 {
            eprintln!("[diag] TRIGGER A: unmap+remap children");
            unsafe {
                for k in child_ids(d, win.xid()) {
                    XUnmapWindow(d, k);
                    XSync(d, 0);
                    XMapWindow(d, k);
                }
                XMapSubwindows(d, win.xid());
                XSync(d, 0);
            }
        }
        if el >= 5000 && !captured {
            captured = true;
            eprintln!("[diag] capture -> {cap_path}");
            let _ = std::process::Command::new("spectacle").args(["-b", "-n", "-o", &cap_path]).status();
            unsafe { census_tree(d, win.xid(), "t5-postA") };
        }
        if el >= 6000 && el < 6100 {
            unsafe { census_tree(d, win.xid(), "t6-postA") };
        }
        if el >= 7000 && el < 7100 {
            eprintln!("[diag] TRIGGER B: nudge resize 721x621 -> 720x620");
            unsafe {
                XResizeWindow(d, win.xid(), 721, 621);
                XSync(d, 0);
            }
            std::thread::sleep(Duration::from_millis(400));
            unsafe {
                XResizeWindow(d, win.xid(), 720, 620);
                XSync(d, 0);
            }
        }
        if el >= 9000 && el < 9100 {
            unsafe { census_tree(d, win.xid(), "t9-postB") };
        }
        if el >= 13000 && el < 13100 {
            eprintln!("[diag] TRIGGER C: clear+mapsub+raise container");
            unsafe {
                XClearWindow(d, win.xid());
                XMapSubwindows(d, win.xid());
                XRaiseWindow(d, win.xid());
                XSync(d, 0);
            }
        }
        if el >= 15000 && el < 15100 {
            unsafe { census_tree(d, win.xid(), "t15-postC") };
        }
        if el >= 16000 && el < 16100 {
            task_delta("16-21s");
        }
        if el >= 21000 && el < 21100 {
            unsafe { census_tree(d, win.xid(), "t21-final") };
            task_dump("21s");
            eprintln!(
                "[diag] FINAL handle: painted={} failed={} closed={} children={} size={:?} xid={:x}",
                win.painted(),
                win.open_failed(),
                win.is_closed(),
                win.child_count(),
                win.editor_size(),
                win.xid()
            );
            let _ = std::process::Command::new("spectacle")
                .args(["-b", "-n", "-o", &cap_path.replace(".png", "-final.png")])
                .status();
            break;
        }
        if el >= 24000 {
            eprintln!("[diag] 24s cap");
            break;
        }
        if win.is_closed() {
            eprintln!("[diag] editor closed at {el}ms");
            break;
        }
        if el >= last_log {
            last_log = el + 2000;
            eprintln!(
                "[diag] t={el}ms painted={} failed={} closed={} children={} size={:?} xid={:x}",
                win.painted(),
                win.open_failed(),
                win.is_closed(),
                win.child_count(),
                win.editor_size(),
                win.xid()
            );
        }
    }
    unsafe { XCloseDisplay(d) };
    win.close();
    std::thread::sleep(Duration::from_millis(500));
}