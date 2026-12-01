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
// The folder (plus a README) is created on first use. Index 0 is ALWAYS
// the built-in synthetic hall so the effect works with zero files. Up to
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
//   ir   — impulse index (see the editor list; 0 = built-in hall)
//   mix  — dry/wet (0 = dry, 1 = wet)
//   gain — wet trim
//   damp — input low-pass Hz feeding the convolver (100..20000)
//
// No sidechain (v1). NaN-guarded; a non-finite blast resets the engine.
// ---------------------------------------------------------------------------

include!("effect_api.rs");

use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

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

struct Ir {
    name: String,
    spectra: Vec<(Box<[f32; NB]>, Box<[f32; NB]>)>, // half-spectrum per FL-hop partition
}

struct Conv {
    sr: f64,
    irs: Vec<Ir>,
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
    Some(Ir {
        name: name.to_string(),
        spectra,
    })
}

extern "C" fn create(sample_rate: f64) -> *mut core::ffi::c_void {
    let sr = if sample_rate > 1.0 { sample_rate } else { 48000.0 };

    // Folder capability: create + drop a README so users can find it.
    let dir = impulses_dir();
    let _ = std::fs::create_dir_all(&dir);
    let readme = dir.join("README.txt");
    if !readme.exists() {
        let _ = std::fs::write(
            &readme,
            "slooper convolver impulses\n\
             \n\
             Drop any .wav file here and rescan the effects (or reopen the\
             convolver editor): the convolver effect lists every file and the\
             `ir` slider picks one. Files are resampled to the engine rate\
             and truncated to 1.2 s (with a fade), then energy-normalized\
             so a short and a long IR sit at the same loudness (the peak\
             level is NOT equalized between files).\n\
             \n\
             Index 0 is always the built-in synthetic hall. The first 7 .wav\
             files in this folder (sorted by name) load as indexes 1..7.\n\
             Stereo IRs are summed to mono. PCM 8/16/24/32 and IEEE float.\n",
        );
    }

    let mut irs = Vec::new();
    // Index 0: built-in hall.
    let hall = tidy(builtin_ir(sr), sr);
    if let Some(ir) = make_ir("built-in hall", &hall) {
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
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "ir".into());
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
    let c = Box::new(Conv {
        sr,
        irs,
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
    });
    Box::into_raw(c) as *mut core::ffi::c_void
}

extern "C" fn destroy(state: *mut core::ffi::c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state as *mut Conv) });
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
fn process_block(c: &mut Conv) {
    let cur = c.cur.load(Relaxed).min(c.irs.len() - 1);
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
    let n_part = c.irs[cur].spectra.len().min(c.pbuf);
    let th = theta();
    for i in 0..n_part {
        let slot = (c.slot + c.pbuf - i) % c.pbuf;
        let (hr, hi) = &c.irs[cur].spectra[i];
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
    let c = unsafe { &mut *(state as *mut Conv) };
    let mix_t = unsafe { *params.add(1) }.clamp(0.0, 1.0);
    let gain_t = unsafe { *params.add(2) }.clamp(0.0, 2.0);
    let damp = unsafe { *params.add(3) }.clamp(100.0, 20000.0);
    let want = unsafe { *params.add(0) } as usize;
    let want = want.min(c.irs.len() - 1);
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
        process_block(c);
    }
    let wet = c.block[c.bk];
    c.bk += 1;

    // Smooth mix/gain within the hop so slider steps never click.
    c.mix += (mix_t - c.mix) * 0.002;
    c.gain += (gain_t - c.gain) * 0.002;

    let out = (1.0 - c.mix) * input + c.mix * wet * c.gain;
    if out.is_finite() {
        out
    } else {
        reset(c);
        0.0
    }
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
    c"Convolution reverb. Drop .wav impulses into %LOCALAPPDATA%\\slooper\\impulses - index 0 is a built-in hall. Editor lists what loaded.";
#[cfg(not(windows))]
const DESC_TEXT: &core::ffi::CStr =
    c"Convolution reverb. Drop .wav impulses into ~/.local/share/slooper/impulses - index 0 is a built-in hall. Editor lists what loaded.";

static PARAMS: [EffectParamV1; 4] = [
    EffectParamV1 { label: c"ir (index)".as_ptr(), min: 0.0, max: (MAX_IR - 1) as f32, default: 0.0 },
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

// ------------------------------------------------------------ child GUI --

extern "C" fn gui_create(_sample_rate: f64) -> *mut core::ffi::c_void {
    std::ptr::null_mut()
}

extern "C" fn gui_destroy(_gs: *mut core::ffi::c_void) {}

fn cstr(s: &str) -> std::ffi::CString {
    std::ffi::CString::new(s.chars().filter(|c| c.is_ascii()).collect::<String>()).unwrap()
}

extern "C" fn gui_draw(
    _gs: *mut core::ffi::c_void,
    state: *mut core::ffi::c_void,
    frame: *const GuiFrameV1,
    api: *const GuiApiV1,
) {
    if state.is_null() || api.is_null() {
        return;
    }
    let f = unsafe { &*frame };
    let api = unsafe { &*api };
    let c = unsafe { &*(state as *const Conv) }; // immutable reads + atomics only
    let cur = c.cur.load(Relaxed).min(c.irs.len() - 1);

    let head = cstr(&format!("Convolver - {} impulse(s) loaded", c.irs.len()));
    (api.text)(api.ctx, 14.0, 18.0, 15.0, 0, 0.95, 0.95, 0.95, 1.0, head.as_ptr());
    let sel = cstr(&format!("IR {}: {}", cur, c.irs[cur].name));
    (api.text)(api.ctx, 14.0, 40.0, 13.0, 0, 0.6, 0.85, 0.6, 1.0, sel.as_ptr());
    let dir = cstr(&format!("folder: {}", impulses_dir().display()));
    (api.text)(api.ctx, 14.0, 58.0, 11.0, 0, 0.6, 0.6, 0.65, 1.0, dir.as_ptr());
    (api.text)(
        api.ctx,
        14.0,
        74.0,
        11.0,
        0,
        0.55,
        0.55,
        0.6,
        1.0,
        c"drop .wav files there, then Rescan the Effects window".as_ptr(),
    );

    // Slider row: ir, mix, gain, damp.
    let mut v = (api.get_param)(api.ctx, 0);
    if (api.slider)(
        api.ctx, 14.0, 100.0, f.width - 30.0, 26.0,
        c"ir index".as_ptr(), &mut v, 0.0, (c.irs.len() - 1) as f32, 1.0,
    ) == 1
    {
        (api.set_param)(api.ctx, 0, v.round().max(0.0));
    }
    let mut v = (api.get_param)(api.ctx, 1);
    if (api.slider)(api.ctx, 14.0, 132.0, f.width - 30.0, 26.0, c"mix".as_ptr(), &mut v, 0.0, 1.0, 1.0) == 1 {
        (api.set_param)(api.ctx, 1, v);
    }
    let mut v = (api.get_param)(api.ctx, 2);
    if (api.slider)(api.ctx, 14.0, 164.0, f.width - 30.0, 26.0, c"gain".as_ptr(), &mut v, 0.0, 2.0, 1.0) == 1 {
        (api.set_param)(api.ctx, 2, v);
    }
    let mut v = (api.get_param)(api.ctx, 3);
    if (api.slider)(api.ctx, 14.0, 196.0, f.width - 30.0, 26.0, c"damp Hz".as_ptr(), &mut v, 100.0, 20000.0, 0.0) == 1 {
        (api.set_param)(api.ctx, 3, v);
    }

    // IR name list.
    for (i, ir) in c.irs.iter().enumerate().take(MAX_IR) {
        let y = 236.0 + i as f32 * 16.0;
        if y > f.height - 8.0 {
            break;
        }
        let nm = cstr(&format!("{}  {}", if i == cur { ">" } else { " " }, ir.name));
        if i == cur {
            (api.text)(api.ctx, 14.0, y, 12.0, 0, 0.95, 0.9, 0.5, 1.0, nm.as_ptr());
        } else {
            (api.text)(api.ctx, 14.0, y, 12.0, 0, 0.7, 0.7, 0.75, 1.0, nm.as_ptr());
        }
    }
}

pub static GUI: EffectGuiV1 = EffectGuiV1 {
    abi: SLOOPER_EFFECT_GUI_ABI,
    want_width: 460.0,
    want_height: 400.0,
    create: gui_create,
    draw: gui_draw,
    destroy: gui_destroy,
};

#[no_mangle]
pub extern "C" fn slooper_effect_gui() -> *const EffectGuiV1 {
    &GUI
}

#[no_mangle]
pub extern "C" fn slooper_effect_info_v4() -> *const EffectInfoV4 {
    &DESC4
}
