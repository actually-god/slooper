// ============================================================ slooper ==
// convolver.rs — convolution reverb.
//
// Capability: fixed-folder impulse scan (docs/EFFECT-SUITE.md capability log).
// Any .wav file dropped into the impulses folder becomes an IR:
//
//     $SLOOPER_IMPULSES_DIR   (env override, tests/dev)
//     Linux:   $XDG_DATA_HOME/slooper/impulses  or  ~/.local/share/...
//     Windows: %LOCALAPPDATA%\slooper\impulses
//
// The folder (plus a README) is created on first use. The editor offers
// what loaded by file name. Index 0 is ALWAYS the built-in synthetic
// hall so the effect works with zero files. Up to
// 7 files load (sorted by file name); they are parsed (PCM 16/24/32,
// IEEE float 32, mono/stereo), resampled to the engine rate, faded, and
// energy-normalized at create — nothing allocates in `process`.
//
// DSP: partitioned convolution (overlap-save, N = 2048 / hop = 1024) in
// f32, using the REAL-SIGNAL (Hermitian) form throughout: a length-N
// real FFT is done as one length-M=N/2 complex FFT (pack even samples
// into re / odd into im) and every stored spectrum keeps only the
// non-redundant half N/2+1 bins. Both signal paths get it: the IR
// spectra, the input-window ring, and the per-partition kernel run the
// M-point engine — the inverse leg fuses the spectral product with the
// inverse half-spectrum unpack in one sweep, so the per-partition cost
// is ~55% of the old scalar f64 full-complex walk (the effect was the
// priciest in the suite; measured 2.4x faster end to end, see card).
// Latency = one hop (~21 ms at 48k) — irrelevant for a reverb tail.
// The M-point FFT tables are built ONCE per process (shared by all
// instances). The IR load/normalize path stays f64; only the hot
// spectral pipeline is f32. Output = dry*(1-mix) + wet*gain,
// with an optional input low-pass (damping: a dark room needs a dark IR
// feed, exactly like the hardware units this models).
//
// Half-spectrum algebra (window w[0..N], z[m] = w[2m] + i*w[2m+1],
// V = FFT_M(z), X = half-spectrum of w, k = 0..M, theta_k = e^{-i*2pi*k/N}):
//   forward:  X[k]    = Ze - (i/2)*theta*Zo
//             X[M-k]  = conj(Ze + (i/2)*theta*Zo),  Ze=(V[k]+conj(V[M-k]))/2
//                                                       Zo = V[k]-conj(V[M-k])
//   inverse:  V[k]    = E + i*conj(theta)*D
//             V[M-k]  = conj(E) - i*theta*D2
//             E = (A+conj(B))/2, D = (A-conj(B))/2, D2 = -conj(D),
//             A = Xp[k], B = Xp[M-k] (Xp = the fused product Xring*H)
// k=0 pairs bin M (X[0], X[M] real); k=M/2 is a self-pair; every branch
// of the general kernels degenerates to the correct endpoint value, so
// there is one code path. Unnormalized both directions: the 1/M inverse
// scale rides the OLA multiply (power of two — exact).
//
// Params:
//   impulse — index into the loaded impulses (0 = built-in hall)
//   mix     — dry/wet (0 = dry, 1 = wet)
//   gain    — wet trim
//   damp    — input low-pass Hz feeding the convolver (100..20000)
//
// No sidechain (v1). NaN-guarded; a non-finite blast resets the engine.
// ---------------------------------------------------------------------------

include!("effect_api.rs");

use core::ffi::{c_void, CStr};
use std::ffi::CString;
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use level_history::{palette::{AXIS, GRID, INPUT as IMPULSE, OUTPUT as WET}, DbPlot, History, PeakCapture, Peaks, Rgba};

const FN: usize = 2048; // real-FFT size
const FL: usize = 1024; // hop (block size); latency = FL samples
const FM: usize = FN / 2; // work-horse complex FFT size
const NB: usize = FM + 1; // stored half-spectrum bins k = 0..=FM
const MAX_IR: usize = 8; // incl. built-in slot 0
const IR_MAX_S: f64 = 1.2; // IR truncation cap (fade-out applied)

// ---------------------------------------------------------------- WAV ----

fn rd_u16(b: &[u8], p: usize) -> u16 {
    u16::from_le_bytes([b[p], b[p + 1]])
}
fn rd_u32(b: &[u8], p: usize) -> u32 {
    u32::from_le_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]])
}

/// Parse a WAV file into mono f64 samples + its sample rate.
fn load_wav(path: &std::path::Path) -> Option<(Vec<f64>, f64)> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut pos = 12usize;
    let mut fmt = 1u16;
    let mut ch = 1u16;
    let mut hz = 44100u32;
    let mut bits = 16u16;
    let mut data: Option<(usize, usize)> = None;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let sz = rd_u32(&bytes, pos + 4) as usize;
        let body = pos + 8;
        if id == b"fmt " && body + 16 <= bytes.len() {
            fmt = rd_u16(&bytes, body);
            ch = rd_u16(&bytes, body + 2).max(1);
            hz = rd_u32(&bytes, body + 4).max(1);
            bits = rd_u16(&bytes, body + 14);
        } else if id == b"data" {
            data = Some((body, (body + sz).min(bytes.len())));
        }
        pos = body + sz + (sz & 1);
    }
    let (mut p, end) = data?;
    let ch = ch.min(8).max(1) as usize;
    let bytes_per = (bits / 8) as usize;
    if bytes_per == 0 || p >= end {
        return None;
    }
    let mut out: Vec<f64> = Vec::new();
    let frame = bytes_per * ch;
    while p + frame <= end {
        let mut acc = 0.0f64;
        for c in 0..ch {
            let q = p + c * bytes_per;
            let s = match (fmt, bits) {
                (3, 32) => f32::from_le_bytes([bytes[q], bytes[q + 1], bytes[q + 2], bytes[q + 3]]) as f64,
                (3, 64) => f64::from_le_bytes([
                    bytes[q], bytes[q + 1], bytes[q + 2], bytes[q + 3],
                    bytes[q + 4], bytes[q + 5], bytes[q + 6], bytes[q + 7],
                ]),
                (1, 16) => i16::from_le_bytes([bytes[q], bytes[q + 1]]) as f64 / 32768.0,
                (1, 32) => i32::from_le_bytes([bytes[q], bytes[q + 1], bytes[q + 2], bytes[q + 3]]) as f64 / 2147483648.0,
                (1, 8) => (bytes[q] as f64 - 128.0) / 128.0,
                (1, 24) => {
                    let v = (bytes[q] as i32) | ((bytes[q + 1] as i32) << 8) | ((bytes[q + 2] as i32) << 16);
                    (if v & 0x800000 != 0 { v | !0xFFFFFF } else { v }) as f64 / 8388608.0
                }
                _ => return None,
            };
            acc += s;
        }
        out.push(acc / ch as f64);
        p += frame;
    }
    Some((out, hz as f64))
}

fn resample(x: &[f64], sr_from: f64, sr_to: f64) -> Vec<f64> {
    if x.is_empty() || (sr_from - sr_to).abs() < 0.5 {
        return x.to_vec();
    }
    let n_out = ((x.len() as f64) * sr_to / sr_from) as usize;
    let mut out = Vec::with_capacity(n_out);
    let ratio = sr_from / sr_to;
    for i in 0..n_out {
        let pos = i as f64 * ratio;
        let i0 = pos as usize;
        let f = pos - i0 as f64;
        let a = x[i0.min(x.len() - 1)];
        let b = x[(i0 + 1).min(x.len() - 1)];
        out.push(a + (b - a) * f);
    }
    out
}

/// Fade the tail (only long IRs need it) and energy-normalize. Energy
/// normalization — not peak — keeps the wet path at dry-like loudness
/// whatever the IR length: a delta stays itself, a 1 s hall stays at
/// the input's level. Returns the (possibly shortened) IR.
fn tidy(mut x: Vec<f64>, sr: f64) -> Vec<f64> {
    let cap = (IR_MAX_S * sr) as usize;
    x.truncate(cap.max(FL));
    if x.len() >= 4 * FL {
        let fade = (x.len() / 7).max(1);
        let n = x.len();
        for k in 0..fade {
            let i = n - 1 - k;
            let t = k as f64 / fade as f64;
            x[i] *= 0.5 - 0.5 * (std::f64::consts::PI * t).cos();
        }
    }
    let e = x.iter().fold(0.0f64, |m, v| m + v * v).sqrt();
    if e > 1.0e-9 {
        let g = 1.0 / e;
        for v in x.iter_mut() {
            *v *= g;
        }
    }
    x
}

/// Built-in hall: lowpassed noise with an 8 ms rise and 1 s T60, plus a
/// 12 ms pre-delay. Deterministic (seeded LCG) so it is the same "room"
/// everywhere.
fn builtin_ir(sr: f64) -> Vec<f64> {
    let n = (1.15 * sr) as usize;
    let mut out = Vec::with_capacity(n);
    let mut rng: u32 = 0x2545_F491;
    let mut lp1 = 0.0;
    let mut lp2 = 0.0;
    let att = (0.008 * sr) as usize;
    let pre = (0.012 * sr) as usize;
    let k = (-9.21034 / (1.0 * sr)).exp();
    for i in 0..n {
        rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = ((rng >> 8) as f64 / 8_388_608.0) - 1.0;
        lp1 += (noise - lp1) * 0.25;
        lp2 += (lp1 - lp2) * 0.55;
        let env = if i < pre {
            0.0
        } else if i < pre + att {
            (i - pre) as f64 / att as f64
        } else {
            k.powi((i - pre - att) as i32)
        };
        out.push(lp2 * env * 0.6);
    }
    out
}

// ----------------------------------------------------------------- FFT ---
//
// Complex radix-2 Cooley-Tukey at size FM with per-stage twiddle tables
// built ONCE per process. Stage `size` uses exp(-/+2*pi*i*m/size),
// m < size/2, stored at flat-table offset (size-1 .. size-1+size/2):
// strictly non-overlapping, so every stage is one contiguous slice.
// The 1/M inverse scale is NOT applied here — it rides the OLA multiply
// (INV_FM is a power of two, exact). f64 twiddles computed then cast to
// f32: identical table VALUES to the old f64 tables after rounding.

const INV_FM: f32 = 1.0 / FM as f32;
/// Stage table span upper bound: (FM-1) + (FM/2-1) + 1 < 2*FM.
const NTT: usize = 2 * FM;

fn rev_table() -> &'static [u32; FM] {
    static T: std::sync::OnceLock<[u32; FM]> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let log2n = FM.trailing_zeros() as usize;
        let mut r = [0u32; FM];
        for i in 0..FM {
            let mut rr = 0usize;
            let mut x = i;
            for _ in 0..log2n {
                rr = (rr << 1) | (x & 1);
                x >>= 1;
            }
            r[i] = rr as u32;
        }
        r
    })
}

struct Tw {
    wr: [f32; NTT],
    wi: [f32; NTT],
}

fn tw(inverse: bool) -> &'static Tw {
    static F: std::sync::OnceLock<Tw> = std::sync::OnceLock::new();
    static I: std::sync::OnceLock<Tw> = std::sync::OnceLock::new();
    let slot = if inverse { &I } else { &F };
    slot.get_or_init(|| {
        let mut wr = [0.0f32; NTT];
        let mut wi = [0.0f32; NTT];
        let mut size = 2usize;
        while size <= FM {
            let half = size >> 1;
            let base = size - 1;
            for m in 0..half {
                let a = 2.0 * core::f64::consts::PI * m as f64 / size as f64;
                wr[base + m] = a.cos() as f32;
                wi[base + m] = if inverse { a.sin() as f32 } else { -(a.sin() as f32) };
            }
            size <<= 1;
        }
        Tw { wr, wi }
    })
}

fn fft(re: &mut [f32; FM], im: &mut [f32; FM], inverse: bool) {
    let rev = rev_table();
    for i in 0..FM {
        let j = rev[i] as usize;
        if j > i {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let t = tw(inverse);
    let mut size = 2usize;
    while size <= FM {
        let half = size >> 1;
        let base = size - 1;
        for start in (0..FM).step_by(size) {
            let end = start + size;
            let (ar, br) = re[start..end].split_at_mut(half);
            let (ai, bi) = im[start..end].split_at_mut(half);
            for m in 0..half {
                let wr = t.wr[base + m];
                let wi = t.wi[base + m];
                let ar_ = ar[m];
                let ai_ = ai[m];
                let br_ = br[m];
                let bi_ = bi[m];
                let tr = br_ * wr - bi_ * wi;
                let ti = br_ * wi + bi_ * wr;
                ar[m] = ar_ + tr;
                ai[m] = ai_ + ti;
                br[m] = ar_ - tr;
                bi[m] = ai_ - ti;
            }
        }
        size <<= 1;
    }
}

/// theta_k = e^{-i*2*pi*k/FN} for k = 0..=FM/2 (the half-spectrum
/// unpacks only need this span; theta_{FM-k} = -conj(theta_k)).
struct Theta {
    c: [f32; FM / 2 + 1],
    s: [f32; FM / 2 + 1],
}

fn theta() -> &'static Theta {
    static T: std::sync::OnceLock<Theta> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut t = Theta {
            c: [0.0; FM / 2 + 1],
            s: [0.0; FM / 2 + 1],
        };
        for k in 0..=FM / 2 {
            let a = 2.0 * core::f64::consts::PI * k as f64 / FN as f64;
            t.c[k] = a.cos() as f32;
            t.s[k] = -(a.sin() as f32);
        }
        t
    })
}

/// V (packed FFT of the real window, slots 0..FM-1) -> half-spectrum X
/// (bins 0..=FM). One symmetric sweep; k=0 and k=FM/2 fall out of the
/// general kernels (self/duplicate pairs), so all FM/2+1 outputs are
/// written exactly once each.
fn half_forward(vr: &[f32; FM], vi: &[f32; FM], xr: &mut [f32; NB], xi: &mut [f32; NB]) {
    let th = theta();
    for k in 0..=FM / 2 {
        let (ar, ai) = (vr[k], vi[k]);
        let (br, bi) = if k == 0 { (ar, ai) } else { (vr[FM - k], vi[FM - k]) };
        let (cr, ci) = (th.c[k], th.s[k]);
        let zer = 0.5 * (ar + br);
        let zei = 0.5 * (ai - bi);
        let zor = ar - br;
        let zoi = ai + bi;
        // t = theta * Zo
        let tx = cr * zor - ci * zoi;
        let ty = cr * zoi + ci * zor;
        // X[k] = Ze - (i/2)*t = (zer + ty/2, zei - tx/2)
        xr[k] = zer + 0.5 * ty;
        xi[k] = zei - 0.5 * tx;
        // X[FM-k] = conj(Ze + (i/2)*t). k=0 pairs bin FM (REAL, its own
        // stored bin — must be written); only k=FM/2 is a self-pair.
        if k != FM / 2 {
            xr[FM - k] = zer - 0.5 * ty;
            xi[FM - k] = -(zei + 0.5 * tx);
        }
    }
}

// ----------------------------------------------------------- Convolver ---

// Immutable after create. Keep the display data with the same IR the DSP
// uses, in compact peak bins of the resampled, trimmed, normalized samples.
struct Ir {
    name: CString, // the dropdown entry and the plot title
    spectra: Vec<(Box<[f32; NB]>, Box<[f32; NB]>)>, // half-spectrum per FL-hop partition
    samples: usize,
    peaks: Box<[f32]>,
}

struct Instance {
    irs: Box<[Ir]>,
    // Effective rate used to build the IR (48 kHz fallback if unset).
    ir_sample_rate: f64,
    dsp: Conv,
    capture: PeakCapture,
    history: History,
}

// Audio-only. The GUI borrows just irs and history, never the DSP state.
struct Conv {
    sr: f64,
    cur: AtomicUsize,
    // Runtime history: half-spectra of the last PBUF input windows.
    pbuf: usize,
    xring: Vec<(Box<[f32; NB]>, Box<[f32; NB]>)>,
    slot: usize,
    xbuf: [f32; FN], // last FN input samples (circular)
    wp: usize,
    block: [f32; FL], // FL wet outputs for the current hop
    bk: usize,
    // Scratch for the packed complex domain (V / products / IFFT out).
    vr: [f32; FM],
    vi: [f32; FM],
    lp: f32, // damping one-pole state
    // k_* guard (limiter.rs idiom): the damping coefficient is a pure
    // function of the `damp` param, so the libm exp runs on CHANGE only —
    // it used to run every sample. NaN sentinel forces first recompute.
    k_damp: f32,
    k_a: f32,
    // smoothed params
    mix: f32,
    gain: f32,
}

fn impulses_dir() -> std::path::PathBuf {
    if let Ok(d) = std::env::var("SLOOPER_IMPULSES_DIR") {
        if !d.is_empty() {
            return std::path::PathBuf::from(d);
        }
    }
    // Keep in sync with crate::paths::impulses_dir() in the host (this
    // script compiles standalone and cannot call host code).
    #[cfg(windows)]
    let base = std::env::var("LOCALAPPDATA")
        .ok()
        .filter(|p| !p.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var("USERPROFILE")
                .ok()
                .filter(|p| !p.is_empty())
                .map(|h| std::path::PathBuf::from(h).join("AppData").join("Local"))
        })
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    #[cfg(not(windows))]
    let base = std::env::var("XDG_DATA_HOME")
        .ok()
        .filter(|p| !p.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()))
                .join(".local")
                .join("share")
        });
    base.join("slooper").join("impulses")
}

fn make_ir(name: &str, x: &[f64]) -> Option<Ir> {
    if x.is_empty() {
        return None;
    }
    // The IR arrives f64 (tidy() normalized it there); it is rounded to
    // f32 exactly once, at the packed-spectrum boundary.
    let mut vr = [0.0f32; FM];
    let mut vi = [0.0f32; FM];
    let mut spectra = Vec::new();
    let mut p = 0usize;
    while p * FL < x.len() {
        let start = p * FL;
        let end = ((p + 1) * FL).min(x.len());
        for m in 0..FM {
            let i0 = start + 2 * m;
            vr[m] = if i0 < end { x[i0] as f32 } else { 0.0 };
            vi[m] = if i0 + 1 < end { x[i0 + 1] as f32 } else { 0.0 };
        }
        fft(&mut vr, &mut vi, false);
        let mut xr = Box::new([0.0f32; NB]);
        let mut xi = Box::new([0.0f32; NB]);
        half_forward(&vr, &vi, &mut xr, &mut xi);
        spectra.push((xr, xi));
        p += 1;
    }
    // Pick the largest absolute sample in each time bin, so narrow taps
    // survive downsampling. In particular, don't trim off leading silence.
    let n = x.len().min(240);
    let peaks = (0..n).map(|i| {
        x[i * x.len() / n..(i + 1) * x.len() / n]
            .iter().map(|v| (*v as f32).abs()).fold(0.0, f32::max)
    }).collect();
    Some(Ir { name: CString::new(name).unwrap_or_default(), spectra, samples: x.len(), peaks })
}

const README: &str = "\
slooper convolver impulses

Drop .wav files here, then rescan the effects or restart slooper. The
impulse dropdown in the convolver window lists the built-in hall and the
first 7 .wav files in this folder, sorted by name.

Files are resampled to the engine rate, cut to 1.2 s with a fade and
then energy-normalized, so a short and a long IR sit at the same loudness
(the peak level is NOT equalized between files). Stereo files are summed
to mono. PCM 8/16/24/32 and IEEE float.
";

/// FNV-1a of every README earlier versions wrote. Those are replaced; a
/// file the user edited matches none of them and stays.
const OLD_READMES: [u64; 3] = [0xa6d0_5963_0271_cc47, 0xba79_76e2_0914_3d89, 0x2a86_0a43_3314_aee9];

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

extern "C" fn create(sample_rate: f64) -> *mut core::ffi::c_void {
    let sr = if sample_rate > 1.0 { sample_rate } else { 48000.0 };

    // Folder capability: create + drop a README so users can find it.
    let dir = impulses_dir();
    let _ = std::fs::create_dir_all(&dir);
    let readme = dir.join("README.txt");
    let write = match std::fs::read(&readme) {
        Ok(old) => OLD_READMES.contains(&fnv1a(&old)),
        Err(_) => !readme.exists(),
    };
    if write {
        let _ = std::fs::write(&readme, README);
    }

    let mut irs = Vec::new();
    // Index 0: built-in hall.
    let hall = tidy(builtin_ir(sr), sr);
    if let Some(ir) = make_ir("Built-in hall", &hall) {
        irs.push(ir);
    }
    // Files.
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| {
                    p.extension()
                        .and_then(|x| x.to_str())
                        .map(|x| x.to_ascii_lowercase() == "wav")
                        .unwrap_or(false)
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    for path in files.into_iter().take(MAX_IR - 1) {
        if let Some((x, hz)) = load_wav(&path) {
            let mono = resample(&x, hz, sr);
            let mono = tidy(mono, sr);
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if let Some(ir) = make_ir(&name, &mono) {
                irs.push(ir);
            }
        }
    }
    if irs.is_empty() {
        return core::ptr::null_mut();
    }

    let max_parts = irs.iter().map(|i| i.spectra.len()).max().unwrap_or(1);
    let pbuf = max_parts + 1;
    let dsp = Conv {
        sr,
        cur: AtomicUsize::new(0),
        pbuf,
        xring: (0..pbuf)
            .map(|_| (Box::new([0.0f32; NB]), Box::new([0.0f32; NB])))
            .collect(),
        slot: 0,
        xbuf: [0.0; FN],
        wp: 0,
        block: [0.0; FL],
        bk: FL,
        vr: [0.0; FM],
        vi: [0.0; FM],
        lp: 0.0,
        k_damp: f32::NAN,
        k_a: 0.0,
        mix: 0.35,
        gain: 1.0,
    };
    Box::into_raw(Box::new(Instance {
        irs: irs.into_boxed_slice(),
        ir_sample_rate: sr,
        dsp,
        capture: PeakCapture::new(sr),
        history: History::new(),
    })).cast()
}

extern "C" fn destroy(state: *mut core::ffi::c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state.cast::<Instance>()) });
    }
}

fn reset(c: &mut Conv) {
    c.xbuf.fill(0.0);
    c.block.fill(0.0);
    for (re, im) in c.xring.iter_mut() {
        re.fill(0.0);
        im.fill(0.0);
    }
    c.lp = 0.0;
}

/// One hop boundary: forward-transform the newest window (real -> half
/// spectrum via the packed M-point FFT), push it into the ring, then
/// accumulate all partition contributions into `block` (the wet outputs
/// for the NEXT hop). The per-partition kernel is the FUSED inverse:
/// the spectral product X*H and the inverse half-spectrum -> V unpack
/// run in one symmetric sweep (pairs (k, FM-k) need each other anyway),
/// then one unnormalized IFFT_M and the de-interleaved OLA of the
/// second half of the window (overlap-save valid region).
fn process_block(c: &mut Conv, irs: &[Ir]) {
    let cur = c.cur.load(Relaxed).min(irs.len() - 1);
    // Pack the newest FN window (circular xbuf) into even/odd streams.
    let wp = c.wp;
    {
        let (vr, vi, xbuf) = (&mut c.vr, &mut c.vi, &c.xbuf);
        for m in 0..FM {
            vr[m] = xbuf[(wp + 2 * m) & (FN - 1)];
            vi[m] = xbuf[(wp + 2 * m + 1) & (FN - 1)];
        }
    }
    fft(&mut c.vr, &mut c.vi, false);
    c.slot = (c.slot + 1) % c.pbuf;
    {
        let (xr, xi) = &mut c.xring[c.slot];
        half_forward(&c.vr, &c.vi, xr, xi);
    }
    c.block.fill(0.0);
    let n_part = irs[cur].spectra.len().min(c.pbuf);
    let th = theta();
    for i in 0..n_part {
        let slot = (c.slot + c.pbuf - i) % c.pbuf;
        let (hr, hi) = &irs[cur].spectra[i];
        let (gr, gi) = &c.xring[slot];
        {
            let (vr, vi) = (&mut c.vr, &mut c.vi);
            // Fused product + inverse half-spectrum unpack. k pairs with
            // FM-k; k=0 pairs with FM; the general kernels are correct
            // at k=0 and at the k=FM/2 self-pair (see header algebra).
            for k in 0..=FM / 2 {
                let (ar, ai) = (gr[k] * hr[k] - gi[k] * hi[k], gr[k] * hi[k] + gi[k] * hr[k]);
                let (br, bi) = if k == 0 {
                    (gr[FM] * hr[FM] - gi[FM] * hi[FM], gr[FM] * hi[FM] + gi[FM] * hr[FM])
                } else {
                    let j = FM - k;
                    (gr[j] * hr[j] - gi[j] * hi[j], gr[j] * hi[j] + gi[j] * hr[j])
                };
                let (cr, ci) = (th.c[k], th.s[k]);
                // E = (A + conj B)/2 ; D = (A - conj B)/2
                let er = 0.5 * (ar + br);
                let ei = 0.5 * (ai - bi);
                let dr = 0.5 * (ar - br);
                let di = 0.5 * (ai + bi);
                // V[k] = E + i*conj(theta)*D
                let cx = cr * dr + ci * di;
                let cy = cr * di - ci * dr;
                vr[k] = er - cy;
                vi[k] = ei + cx;
                // V[FM-k] = conj(E) - i*theta*D2 with D2 = (-dr, di)
                if k != 0 {
                    let tx = cr * -dr - ci * di;
                    let ty = cr * di + ci * -dr;
                    vr[FM - k] = er + ty;
                    vi[FM - k] = -ei - tx;
                }
            }
            fft(vr, vi, true);
            // De-interleave + OLA of the valid half (window positions
            // FL..FN), with the exact 1/M inverse scale folded in.
            for m in FM / 2..FM {
                let n = 2 * m - FL;
                c.block[n] += vr[m] * INV_FM;
                c.block[n + 1] += vi[m] * INV_FM;
            }
        }
    }
    c.bk = 0;
}

extern "C" fn process(state: *mut core::ffi::c_void, input: f32, params: *const f32) -> f32 {
    if state.is_null() {
        return input;
    }
    let state = state.cast::<Instance>();
    // Keep the &mut borrows disjoint from the shared fields GUI draw reads.
    let (c, irs, capture, history) = unsafe {
        (&mut (*state).dsp, &(*state).irs, &mut (*state).capture, &(*state).history)
    };
    let mix_t = unsafe { *params.add(1) }.clamp(0.0, 1.0);
    let gain_t = unsafe { *params.add(2) }.clamp(0.0, 2.0);
    let damp = unsafe { *params.add(3) }.clamp(100.0, 20000.0);
    let want = ir_index(unsafe { *params.add(0) }, irs);
    if want != c.cur.load(Relaxed) {
        c.cur.store(want, Relaxed);
    }

    // Input damping (true-Hz one-pole) feeds the convolver; dry stays
    // clean. k_* guard: the exp() runs only when the damp param changes.
    if damp != c.k_damp {
        c.k_damp = damp;
        let g = (-(2.0 * core::f64::consts::PI) * damp as f64 / c.sr).exp();
        c.k_a = (1.0 - g) as f32;
    }
    c.lp += (input - c.lp) * c.k_a;
    c.xbuf[c.wp] = c.lp;
    c.wp = (c.wp + 1) & (FN - 1);

    if c.bk >= FL {
        process_block(c, irs);
    }
    let wet = c.block[c.bk];
    c.bk += 1;

    // Smooth mix/gain within the hop so slider steps never click.
    c.mix += (mix_t - c.mix) * 0.002;
    c.gain += (gain_t - c.gain) * 0.002;

    let wet_out = c.mix * wet * c.gain;
    let out = (1.0 - c.mix) * input + wet_out;
    // Meter only what the effect actually adds to the mix, before dry.
    // No meter math or publishing while the editor is closed.
    capture.record(history, || Peaks {
        output: if out.is_finite() { wet_out } else { 0.0 },
        ..Peaks::default()
    });
    if out.is_finite() {
        out
    } else {
        reset(c);
        0.0
    }
}

// Match the existing truncate-and-clamp behavior, including unloaded indices.
fn ir_index(index: f32, irs: &[Ir]) -> usize {
    (index as usize).min(irs.len() - 1)
}

/// The impulses-folder hint in the effect-list description. The old
/// single literal baked the Linux path into EVERY OS's list — Windows
/// users were told to fill a directory that does not exist there. Each
/// OS now sees its real location; the editor additionally prints the
/// LIVE path (it honors $XDG_DATA_HOME and the test override, which no
/// static string can know). One const, shared by DESC and DESC4 — the
/// two copies drifted once already; they never get a second drift point.
#[cfg(windows)]
const DESC_TEXT: &core::ffi::CStr =
    c"Convolution reverb with a built-in hall. Drop your own .wav impulses into %LOCALAPPDATA%\\slooper\\impulses and rescan the effects.";
#[cfg(not(windows))]
const DESC_TEXT: &core::ffi::CStr =
    c"Convolution reverb with a built-in hall. Drop your own .wav impulses into ~/.local/share/slooper/impulses and rescan the effects.";

const IMPULSE_LABEL: &CStr = c"impulse";

static PARAMS: [EffectParamV1; 4] = [
    EffectParamV1 { label: IMPULSE_LABEL.as_ptr(), min: 0.0, max: (MAX_IR - 1) as f32, default: 0.0 },
    EffectParamV1 { label: c"mix".as_ptr(), min: 0.0, max: 1.0, default: 0.35 },
    EffectParamV1 { label: c"gain".as_ptr(), min: 0.0, max: 2.0, default: 1.0 },
    EffectParamV1 { label: c"damp Hz".as_ptr(), min: 100.0, max: 20000.0, default: 14000.0 },
];

pub static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI,
    name: c"convolver".as_ptr(),
    author: c"slooper".as_ptr(),
    description: DESC_TEXT.as_ptr(),
    n_params: 4,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
};

// ---------------------------------------------------------------------------
// PARAM DISPLAY METADATA (ABI v4). Units drive the auto window + v53 kit
// tooltips; steps/pickers mirror the quantization `process` already applies.
// ---------------------------------------------------------------------------
static META: [ParamMetaV1; 4] = [
    ParamMetaV1 { unit: 0, flags: 0, step: 1.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_TIMES, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_HZ, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
];

pub static DESC4: EffectInfoV4 = EffectInfoV4 {
    abi: SLOOPER_EFFECT_ABI_V4,
    name: c"convolver".as_ptr(),
    author: c"slooper".as_ptr(),
    description: DESC_TEXT.as_ptr(),
    n_params: 4,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
    process_sc: None,
    process_st: None,
    stereo: 0,
    set_sync: None,
    param_meta: META.as_ptr(),
};

#[no_mangle]
pub extern "C" fn slooper_effect_info() -> *const EffectInfoV1 {
    &DESC
}

#[no_mangle]
pub extern "C" fn slooper_effect_info_v4() -> *const EffectInfoV4 {
    &DESC4
}
// The impulse dropdown and two plots, above the host's parameter rows. The
// dropdown is drawn here because only the instance knows which files loaded;
// the host leaves out its own row for that param.
// Shape and wet history have separate time axes.
extern "C" fn viz_create(_sr: f64) -> *mut c_void {
    Box::into_raw(Box::new(core::ptr::null::<History>())).cast()
}

extern "C" fn viz_destroy(gui: *mut c_void) {
    // FxEditor keeps the instance alive through this callback.
    let history = *unsafe { Box::from_raw(gui.cast::<*const History>()) };
    if let Some(history) = unsafe { history.as_ref() } {
        history.set_open(false);
    }
}

fn caption(api: &GuiApiV1, x: f32, y: f32, align: u32, [r, g, b, a]: Rgba, text: &CStr) {
    (api.text)(api.ctx, x, y, 12.0, align, r, g, b, a, text.as_ptr());
}

fn plot_grid(api: &GuiApiV1, bounds: [f32; 4], rows: &[&CStr]) -> Option<DbPlot> {
    let [left, top, _, height] = bounds;
    let steps = (rows.len() - 1) as u32;
    let plot = DbPlot::new(bounds, [-20.0 * steps as f32, 0.0])?;
    plot.draw_grid(api, [3, steps], GRID);
    for (i, label) in rows.iter().enumerate() {
        caption(api, left - 7.0, top + height * i as f32 / steps as f32, 2, AXIS, label);
    }
    Some(plot)
}

/// `name` cut short to `width` points at the caption size.
fn fit_name(api: &GuiApiV1, name: &CStr, width: f32) -> String {
    let full = name.to_string_lossy();
    let mut kept = full.chars().count();
    let mut text = full.to_string();
    while kept > 0 && CString::new(text.as_str()).is_ok_and(|s| (api.text_width)(api.ctx, 12.0, s.as_ptr()) > width) {
        kept -= 1;
        text = full.chars().take(kept).chain(['\u{2026}']).collect();
    }
    text
}

fn draw_impulse(api: &GuiApiV1, ir: &Ir, sr: f64, [left, top, width, height]: [f32; 4]) {
    if plot_grid(api, [left, top, width, height], &[c"0", c"-20", c"-40", c"-60", c"-80"]).is_none() {
        return;
    }
    let unit = c" - IR peak (dBFS)";
    let room = left + width - 10.0 - (api.text_width)(api.ctx, 12.0, unit.as_ptr());
    let title = fit_name(api, &ir.name, room) + &unit.to_string_lossy();
    if let Ok(text) = CString::new(title) {
        caption(api, 10.0, top - 17.0, 0, IMPULSE, &text);
    }
    caption(api, left, top + height + 12.0, 0, AXIS, c"0 ms");
    let ms = ir.samples as f64 * 1000.0 / sr;
    let places = if ms < 1.0 { 3 } else { 0 };
    if let Ok(text) = CString::new(format!("{ms:.places$} ms")) {
        caption(api, left + width, top + height + 12.0, 2, AXIS, &text);
    }
    let n = ir.peaks.len();
    let mut xy = Vec::with_capacity(2 * (n + 2));
    for (i, &peak) in ir.peaks.iter().enumerate() {
        let y = top + height * (-dsp::db(peak) / 80.0).clamp(0.0, 1.0);
        if i == 0 { xy.extend_from_slice(&[left, y]); }
        xy.extend_from_slice(&[left + width * (i as f32 + 0.5) / n as f32, y]);
        if i == n - 1 { xy.extend_from_slice(&[left + width, y]); }
    }
    let [r, g, b, a] = IMPULSE;
    (api.polyline)(api.ctx, xy.as_ptr(), (xy.len() / 2) as u32, 0, 1.4, r, g, b, a);
}

extern "C" fn viz_draw(gui: *mut c_void, state: *mut c_void, frame: *const GuiFrameV1, api_ptr: *const GuiApiV1) {
    if state.is_null() { return; }
    let state = state.cast::<Instance>();
    let (irs, history, frame, api, sr) = unsafe {
        (&(*state).irs, &(*state).history, &*frame, &*api_ptr, (*state).ir_sample_rate)
    };
    unsafe { *gui.cast::<*const History>() = history; }
    history.set_open(true);

    let left = 44.0;
    let right = frame.width - 12.0;
    let height = (frame.height - 134.0) * 0.5;
    // Shows what plays: the same rule `process` applies to a saved index.
    let mut index = ir_index((api.get_param)(api.ctx, 0), irs);
    let names: Vec<_> = irs.iter().map(|ir| ir.name.as_ptr()).collect();
    let slot = [10.0, 8.0, right - 10.0, 26.0];
    if let Some(i) = unsafe { gui_picker(api_ptr, slot, IMPULSE_LABEL, &names, index as u32) } {
        (api.set_param)(api.ctx, 0, i as f32);
        index = i as usize;
    }
    draw_impulse(api, &irs[index], sr, [left, 65.0, right - left, height]);

    let top = 110.0 + height;
    let bottom = top + height;
    let Some(plot) = plot_grid(api, [left, top, right - left, height], &[c"0", c"-20", c"-40", c"-60"]) else { return; };
    caption(api, 10.0, top - 17.0, 0, WET, c"Wet level (peak dBFS)");
    caption(api, left, bottom + 12.0, 0, AXIS, c"3 s ago");
    caption(api, right, bottom + 12.0, 2, AXIS, c"Now");
    plot.draw_history(api, &history.snapshot(), [None, Some(WET), None, None]);
}

static VIZ: EffectGuiV1 = EffectGuiV1 {
    abi: SLOOPER_EFFECT_GUI_ABI,
    want_width: 420.0,
    want_height: 292.0,
    create: viz_create,
    draw: viz_draw,
    destroy: viz_destroy,
};

#[no_mangle]
pub extern "C" fn slooper_effect_viz() -> *const EffectGuiV1 {
    &VIZ
}
