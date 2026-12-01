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
// DSP: partitioned convolution (overlap-save, N = 2048 / hop = 1024,
// radix-2 FFT in f32; per-stage twiddle tables are built ONCE per
// process and the pipeline runs on fixed-length split re/im streams so
// the inner loops vectorize on the baseline SSE2 target — the old
// scalar f64 walk with strided table reads was the priciest bundled
// effect. The IR load/normalize path stays f64; only the hot spectral
// pipeline is f32). Latency = one hop (~21 ms at 48k) — irrelevant for
// a reverb tail. Output = dry*(1-mix) + wet*gain,
// with an optional input low-pass (damping: a dark room needs a dark IR
// feed, exactly like the hardware units this models).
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

const FN: usize = 2048; // FFT size
const FL: usize = 1024; // hop (block size); latency = FL samples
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
// f32 split re/im core with per-stage twiddle tables. Stage `size` uses
// twiddles exp(-/+2*pi*i*m/size), m < size/2, stored at flat-table offset
// (size-1 .. size-1+size/2) — Σsize/2 = FN-1, so the table spans
// 2*FN - 2 entries (FN/2 unused slack) and every stage is ONE contiguous
// slice (the old strided rc[k*step] read killed auto-vectorization).
// The 1/N inverse scale is folded into the OLA at the call site (INV_FN
// is a power of two — bit-exact multiply).

const INV_FN: f32 = 1.0 / FN as f32;
/// Max flat index = (FN-1) + (FN/2-1); round span up to a clean size.
const NTT: usize = 2 * FN;

fn rev_table() -> &'static [u32; FN] {
    static T: std::sync::OnceLock<[u32; FN]> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let log2n = FN.trailing_zeros() as usize;
        let mut r = [0u32; FN];
        for i in 0..FN {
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
        // Angles evaluated in f64 then stored as f32 — identical table
        // VALUES to the old f64 tables after cast, so no new error enters.
        let mut wr = [0.0f32; NTT];
        let mut wi = [0.0f32; NTT];
        let mut size = 2usize;
        while size <= FN {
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

/// In-place radix-2 Cooley-Tukey on fixed-length split arrays (lengths
/// static => bounds checks elide => the butterfly stream vectorizes).
/// `tw(inverse)` carries conjugate twiddles; the 1/N scale is the
/// CALLER's OLA multiply (INV_FN), never applied here.
fn fft(re: &mut [f32; FN], im: &mut [f32; FN], inverse: bool) {
    let rev = rev_table();
    for i in 0..FN {
        let j = rev[i] as usize;
        if j > i {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let t = tw(inverse);
    let mut size = 2usize;
    while size <= FN {
        let half = size >> 1;
        let base = size - 1;
        for start in (0..FN).step_by(size) {
            let end = start + size;
            let (ar, br) = re[start..end].split_at_mut(half);
            let (ai, bi) = im[start..end].split_at_mut(half);
            let (wr_s, wi_s) = (&t.wr[base..base + half], &t.wi[base..base + half]);
            // 4-wide chunked butterflies: the production rustc flag is
            // -O2, where the loop vectorizer is OFF and only the SLP
            // vectorizer packs straight-line blocks — but it needs
            // CHECK-FREE constant-length accesses, which `as_chunks`
            // gives (scalar bounds-checked loops stay scalar here;
            // measured). `half` is a power of two, so the chunked loop
            // covers the block or half < 4 and the tail runs (stages
            // size 2 and 4 only).
            let (ar4, ar_t) = ar.as_chunks_mut::<4>();
            let (br4, br_t) = br.as_chunks_mut::<4>();
            let (ai4, ai_t) = ai.as_chunks_mut::<4>();
            let (bi4, bi_t) = bi.as_chunks_mut::<4>();
            let (wr4, _) = wr_s.as_chunks::<4>();
            let (wi4, _) = wi_s.as_chunks::<4>();
            for (((ax, bx), (aix, bix)), (wx, wix)) in ar4
                .iter_mut()
                .zip(br4.iter_mut())
                .zip(ai4.iter_mut().zip(bi4.iter_mut()))
                .zip(wr4.iter().zip(wi4.iter()))
            {
                // FULLY straight-line: 4 butterflies, no inner loop — the
                // -O2 pipeline will not unroll-before-SLP, so the pack has
                // to be visible as one acyclic block.
                let w0r = wx[0];
                let w0i = wix[0];
                let w1r = wx[1];
                let w1i = wix[1];
                let w2r = wx[2];
                let w2i = wix[2];
                let w3r = wx[3];
                let w3i = wix[3];
                let a0r = ax[0];
                let a0i = aix[0];
                let a1r = ax[1];
                let a1i = aix[1];
                let a2r = ax[2];
                let a2i = aix[2];
                let a3r = ax[3];
                let a3i = aix[3];
                let b0r = bx[0];
                let b0i = bix[0];
                let b1r = bx[1];
                let b1i = bix[1];
                let b2r = bx[2];
                let b2i = bix[2];
                let b3r = bx[3];
                let b3i = bix[3];
                let t0r = b0r * w0r - b0i * w0i;
                let t0i = b0r * w0i + b0i * w0r;
                let t1r = b1r * w1r - b1i * w1i;
                let t1i = b1r * w1i + b1i * w1r;
                let t2r = b2r * w2r - b2i * w2i;
                let t2i = b2r * w2i + b2i * w2r;
                let t3r = b3r * w3r - b3i * w3i;
                let t3i = b3r * w3i + b3i * w3r;
                ax[0] = a0r + t0r;
                ax[1] = a1r + t1r;
                ax[2] = a2r + t2r;
                ax[3] = a3r + t3r;
                aix[0] = a0i + t0i;
                aix[1] = a1i + t1i;
                aix[2] = a2i + t2i;
                aix[3] = a3i + t3i;
                bx[0] = a0r - t0r;
                bx[1] = a1r - t1r;
                bx[2] = a2r - t2r;
                bx[3] = a3r - t3r;
                bix[0] = a0i - t0i;
                bix[1] = a1i - t1i;
                bix[2] = a2i - t2i;
                bix[3] = a3i - t3i;
            }
            let tstart = 4 * ar4.len();
            for m in 0..ar_t.len() {
                let wr = wr_s[tstart + m];
                let wi = wi_s[tstart + m];
                let (ar_, ai_, br_, bi_) = (ar_t[m], ai_t[m], br_t[m], bi_t[m]);
                let tr = br_ * wr - bi_ * wi;
                let ti = br_ * wi + bi_ * wr;
                ar_t[m] = ar_ + tr;
                ai_t[m] = ai_ + ti;
                br_t[m] = ar_ - tr;
                bi_t[m] = ai_ - ti;
            }
        }
        size <<= 1;
    }
}

// ----------------------------------------------------------- Convolver ---

struct Ir {
    name: String,
    spectra: Vec<(Vec<f32>, Vec<f32>)>, // one FFT-spectrum per FL-hop partition
}

struct Conv {
    sr: f64,
    irs: Vec<Ir>,
    cur: AtomicUsize,
    // Runtime history: spectra of the last PBUF input windows.
    pbuf: usize,
    xring: Vec<(Box<[f32; FN]>, Box<[f32; FN]>)>,
    slot: usize,
    xbuf: [f32; FN], // last FN input samples (circular)
    wp: usize,
    block: [f32; FL], // FL wet outputs for the current hop
    bk: usize,
    // Scratch
    tr: [f32; FN],
    ti: [f32; FN],
    wr: [f32; FN],
    wi: [f32; FN],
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
    // f32 exactly once, at the spectrum boundary.
    let mut re = [0.0f32; FN];
    let mut im = [0.0f32; FN];
    let mut spectra = Vec::new();
    let mut p = 0usize;
    while p * FL < x.len() {
        re.fill(0.0);
        im.fill(0.0);
        let start = p * FL;
        let end = ((p + 1) * FL).min(x.len());
        for (d, s) in re[..end - start].iter_mut().zip(&x[start..end]) {
            *d = *s as f32;
        }
        fft(&mut re, &mut im, false);
        spectra.push((re.to_vec(), im.to_vec()));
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
             Drop any .wav file here and rescan the effects (or reopen the\n\
             convolver editor): the convolver effect lists every file and the\n\
             `ir` slider picks one. Files are resampled to the engine rate\n\
             and truncated to 1.2 s (with a fade), then energy-normalized\n\
             so a short and a long IR sit at the same loudness (the peak\n\
             level is NOT equalized between files).\n\
             \n\
             Index 0 is always the built-in synthetic hall. The first 7 .wav\n\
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
            .map(|_| (Box::new([0.0f32; FN]), Box::new([0.0f32; FN])))
            .collect(),
        slot: 0,
        xbuf: [0.0; FN],
        wp: 0,
        block: [0.0; FL],
        bk: FL,
        tr: [0.0; FN],
        ti: [0.0; FN],
        wr: [0.0; FN],
        wi: [0.0; FN],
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

/// One hop boundary: FFT the newest window, accumulate all partition
/// contributions into `block` (the wet outputs for the NEXT hop).
fn process_block(c: &mut Conv) {
    let cur = c.cur.load(Relaxed).min(c.irs.len() - 1);
    // newest FN samples -> window: the circular xbuf rotates out as TWO
    // straight slices (memcpy) instead of the old masked element walk.
    let wp = c.wp;
    let (wa, wb) = c.wr.split_at_mut(FN - wp);
    wa.copy_from_slice(&c.xbuf[wp..]);
    wb.copy_from_slice(&c.xbuf[..wp]);
    c.wi.fill(0.0);
    fft(&mut c.wr, &mut c.wi, false);
    c.slot = (c.slot + 1) % c.pbuf;
    {
        let (re, im) = &mut c.xring[c.slot];
        re.copy_from_slice(&c.wr);
        im.copy_from_slice(&c.wi);
    }
    c.block.fill(0.0);
    let n_part = c.irs[cur].spectra.len().min(c.pbuf);
    for i in 0..n_part {
        let slot = (c.slot + c.pbuf - i) % c.pbuf;
        let (hr, hi) = &c.irs[cur].spectra[i];
        // Fixed-length views: the multiply/OLA loops below lose their
        // bounds checks and vectorize. (Spectra rows are ALWAYS FN long —
        // make_ir pushes [f32; FN].to_vec(); the unwrap is cold-proof.)
        let hr: &[f32; FN] = hr[..].try_into().unwrap();
        let hi: &[f32; FN] = hi[..].try_into().unwrap();
        let (xr, xi) = (&*c.xring[slot].0, &*c.xring[slot].1);
        {
            let (tr, ti) = (&mut c.tr, &mut c.ti);
            // 4-wide check-free chunks (SLP-packs at -O2; see fft()).
            let (tr4, _) = tr.as_chunks_mut::<4>();
            let (ti4, _) = ti.as_chunks_mut::<4>();
            let (xr4, _) = xr.as_chunks::<4>();
            let (xi4, _) = xi.as_chunks::<4>();
            let (hr4, _) = hr.as_chunks::<4>();
            let (hi4, _) = hi.as_chunks::<4>();
            for (((tz, iz), (xz, jz)), (hz, kz)) in tr4
                .iter_mut()
                .zip(ti4.iter_mut())
                .zip(xr4.iter().zip(xi4.iter()))
                .zip(hr4.iter().zip(hi4.iter()))
            {
                // straight-line 4-bin complex mul (see fft() — SLP only
                // packs acyclic blocks at -O2).
                let x0r = xz[0];
                let x0i = jz[0];
                let x1r = xz[1];
                let x1i = jz[1];
                let x2r = xz[2];
                let x2i = jz[2];
                let x3r = xz[3];
                let x3i = jz[3];
                let h0r = hz[0];
                let h0i = kz[0];
                let h1r = hz[1];
                let h1i = kz[1];
                let h2r = hz[2];
                let h2i = kz[2];
                let h3r = hz[3];
                let h3i = kz[3];
                tz[0] = x0r * h0r - x0i * h0i;
                iz[0] = x0r * h0i + x0i * h0r;
                tz[1] = x1r * h1r - x1i * h1i;
                iz[1] = x1r * h1i + x1i * h1r;
                tz[2] = x2r * h2r - x2i * h2i;
                iz[2] = x2r * h2i + x2i * h2r;
                tz[3] = x3r * h3r - x3i * h3i;
                iz[3] = x3r * h3i + x3i * h3r;
            }
            fft(tr, ti, true);
        }
        // Inverse unnormalized: the 1/FN folds into this stream (exact
        // power-of-two multiply), imaginary half discarded as before.
        for (b, t) in c.block.iter_mut().zip(c.tr[FL..].iter()) {
            *b += *t * INV_FN;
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
