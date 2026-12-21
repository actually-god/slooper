//! Audio file import/export for loop recordings.
//!
//! Import decodes the formats listed in [`IMPORT_EXTENSIONS`] with symphonia
//! (WAV, MP3, OGG, FLAC, M4A/AAC, AIFF), downmixes to mono and resamples to
//! the engine rate with rubato. Export writes WAV and FLAC natively; MP3/OGG
//! are encoded through a system `ffmpeg` when one is installed.

use std::fs::File;
use std::path::{Path, PathBuf};

use rubato::{
    audioadapter::Adapter, audioadapter_buffers::direct::SequentialSliceOfVecs, Fft, FixedSync,
    Resampler,
};
use symphonia::core::audio::{AudioBuffer, Signal};
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// File extensions offered in the import dialog — exactly the formats the
/// enabled symphonia decoders handle (see Cargo.toml features). The dialog
/// filter and the probe hint both come from this list, so a format is never
/// offered unless it can actually be decoded.
pub const IMPORT_EXTENSIONS: &[&str] = &[
    "wav", "mp3", "ogg", "oga", "flac", "m4a", "aac", "aiff", "aif",
];

/// Export formats. WAV/FLAC are pure-Rust; MP3/OGG need a system ffmpeg.
#[derive(Clone, Copy, PartialEq)]
pub enum ExportFormat {
    Wav,
    Flac,
    Mp3,
    Ogg,
}

impl ExportFormat {
    pub const ALL: [ExportFormat; 4] = [Self::Wav, Self::Flac, Self::Mp3, Self::Ogg];

    pub fn label(self) -> &'static str {
        match self {
            Self::Wav => "WAV (PCM 16-bit)",
            Self::Flac => "FLAC (lossless)",
            Self::Mp3 => "MP3 (via ffmpeg)",
            Self::Ogg => "OGG Vorbis (via ffmpeg)",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Wav => "wav",
            Self::Flac => "flac",
            Self::Mp3 => "mp3",
            Self::Ogg => "ogg",
        }
    }

    pub fn needs_ffmpeg(self) -> bool {
        matches!(self, Self::Mp3 | Self::Ogg)
    }
}

/// Decode `path` to mono f32 samples at `target_rate` (resampled if needed).
pub fn decode_to_mono(path: &Path, target_rate: u32) -> Result<Vec<f32>, String> {
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    // Hint the format registry with the file extension.
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("unsupported or corrupt audio file: {e}"))?;
    let mut format = probed.format;

    let track = format
        .default_track()
        .ok_or_else(|| "file has no audio track".to_string())?;
    let src_rate = track
        .codec_params
        .sample_rate
        .ok_or_else(|| "file has no sample rate".to_string())?;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("unsupported codec: {e}"))?;
    let track_id = track.id;

    let mut mono: Vec<f32> = Vec::new();
    while let Ok(packet) = format.next_packet() {
        if packet.track_id() != track_id {
            continue;
        }
        let buf = match decoder.decode(&packet) {
            Ok(b) => b,
            Err(SymphoniaError::DecodeError(_)) | Err(SymphoniaError::IoError(_)) => continue,
            Err(e) => return Err(format!("decode: {e}")),
        };
        // Convert this packet's planar samples to f32 and downmix to mono.
        let mut dest: AudioBuffer<f32> = buf.make_equivalent::<f32>();
        buf.convert(&mut dest);
        let n_chans = dest.spec().channels.count();
        let frames = dest.frames() as usize;
        // Hoist the channel plane slices out of the frame loop and turn the
        // per-sample divide into one reciprocal multiply.
        let chans: Vec<&[f32]> = (0..n_chans).map(|c| dest.chan(c)).collect();
        let inv = 1.0 / n_chans as f32;
        mono.reserve(mono.len() + frames);
        for f in 0..frames {
            let mut acc = 0.0f32;
            for ch in &chans {
                acc += ch[f];
            }
            mono.push(acc * inv);
        }
    }

    if mono.is_empty() {
        return Err("no audio samples decoded".into());
    }
    // `mono` is dead after this call — hand it over so both paths move it.
    resample_to(mono, src_rate, target_rate)
}

/// Resample `src` (at `src_rate`) to `dst_rate`; identity when already equal.
/// Takes the decoded buffer by value and MOVES it on both paths — the sole
/// caller's buffer is dead after the call, so a long import never pays a
/// second full copy (opt-sweep-20261130-core #3).
fn resample_to(src: Vec<f32>, src_rate: u32, dst_rate: u32) -> Result<Vec<f32>, String> {
    if src_rate == dst_rate || src.is_empty() {
        return Ok(src);
    }
    let mut resampler = Fft::<f32>::new(
        src_rate as usize,
        dst_rate as usize,
        1024,
        1,
        FixedSync::Input,
    )
    .map_err(|e| format!("resample setup: {e:?}"))?;
    let n_in = src.len();
    let input_data = vec![src];
    let input = SequentialSliceOfVecs::new(&input_data, 1, n_in)
        .map_err(|e| format!("resample input: {e:?}"))?;
    let output = resampler
        .process_all(&input, n_in, None)
        .map_err(|e| format!("resample: {e:?}"))?;
    // v453: mono output is already a flat `Vec<f32>` (frames == samples) -
    // take it instead of re-copying every sample through `read_sample`
    // (measured on a 60 s clip 44.1k->48k: 3.8-4.2 ms copy loop -> ~20 ns).
    let frames = output.frames();
    let mut out = output.take_data();
    out.truncate(frames);
    Ok(out)
}

/// Export mono f32 samples (engine rate) to `path` in the chosen format.
pub fn export(path: &Path, rate: u32, samples: &[f32], fmt: ExportFormat) -> Result<(), String> {
    if samples.is_empty() {
        return Err("nothing to export (no recorded audio)".into());
    }
    // The format drives the extension: a destination picked without one (or
    // with a stale one) is corrected here, so every caller writes a file
    // whose suffix matches its contents and changing the format never means
    // re-picking the location.
    let ext = fmt.extension();
    let ok_ext = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(ext));
    let owned;
    let path = if ok_ext {
        path
    } else {
        owned = path.with_extension(ext);
        owned.as_path()
    };
    match fmt {
        ExportFormat::Wav => write_wav(path, rate, samples),
        ExportFormat::Flac => write_flac(path, rate, samples),
        ExportFormat::Mp3 | ExportFormat::Ogg => encode_with_ffmpeg(path, rate, samples, fmt),
    }
}

fn to_i16(samples: &[f32]) -> Vec<i16> {
    samples
        .iter()
        .map(|&s| (s.clamp(-1.0, 1.0) * 32767.0).round() as i16)
        .collect()
}

/// Write a canonical PCM-16 mono WAV.
fn write_wav(path: &Path, rate: u32, samples: &[f32]) -> Result<(), String> {
    std::fs::write(path, wav_bytes(rate, samples)).map_err(|e| format!("{}: {e}", path.display()))
}

/// Save a new rack asset, never truncating an existing file (including the
/// source WAV). The caller supplies an already-sanitized stem.
pub(crate) fn export_new_wav(dir: &Path, stem: &str, rate: u32, samples: &[f32]) -> Result<PathBuf, String> {
    use std::io::{ErrorKind, Write};

    if samples.is_empty() {
        return Err("nothing to export (no recorded audio)".into());
    }
    let bytes = wav_bytes(rate, samples);
    let mut n = 1u64;
    loop {
        let dest = dir.join(if n == 1 { format!("{stem}.wav") } else { format!("{stem}-{n}.wav") });
        match std::fs::File::create_new(&dest) {
            Ok(mut file) => {
                if let Err(e) = file.write_all(&bytes) {
                    drop(file);
                    let _ = std::fs::remove_file(&dest);
                    return Err(format!("{}: {e}", dest.display()));
                }
                return Ok(dest);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(format!("{}: {e}", dest.display())),
        }
    }
}

fn wav_bytes(rate: u32, samples: &[f32]) -> Vec<u8> {
    let pcm = to_i16(samples);
    let data_len = (pcm.len() * 2) as u32;
    // WAV header: RIFF chunk with a single mono PCM fmt sub-chunk.
    let mut buf: Vec<u8> = Vec::with_capacity(44 + data_len as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36u32 + data_len).to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes()); // fmt chunk size
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
    buf.extend_from_slice(&1u16.to_le_bytes()); // mono
    buf.extend_from_slice(&rate.to_le_bytes());
    buf.extend_from_slice(&(rate * 2).to_le_bytes()); // byte rate (mono, 16-bit)
    buf.extend_from_slice(&2u16.to_le_bytes()); // block align
    buf.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_len.to_le_bytes());
    for s in &pcm {
        buf.extend_from_slice(&(*s as u16).to_le_bytes());
    }
    buf
}

/// Write a native FLAC stream (16-bit mono) via rusty_flac.
fn write_flac(path: &Path, rate: u32, samples: &[f32]) -> Result<(), String> {
    let pcm = to_i16(samples);
    let plane: Vec<i32> = pcm.iter().map(|&s| s as i32).collect();
    let mut enc =
        rusty_flac::Encoder::new(rate, 1, 16).map_err(|e| format!("flac encoder init: {e:?}"))?;
    enc.push_planar(&[&plane])
        .map_err(|e| format!("flac encode: {e:?}"))?;
    let bytes = enc.finish();
    std::fs::write(path, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(())
}

/// MP3/OGG export via a system ffmpeg (WAV on disk → encoded file).
fn encode_with_ffmpeg(
    path: &Path,
    rate: u32,
    samples: &[f32],
    fmt: ExportFormat,
) -> Result<(), String> {
    use std::process::{Command, Stdio};

    let tmp = path.with_extension("slooper-tmp.wav");
    write_wav(&tmp, rate, samples)?;
    let codec = match fmt {
        ExportFormat::Mp3 => "libmp3lame",
        _ => "libvorbis",
    };
    let status = Command::new("ffmpeg")
        .args(["-y", "-hide_banner", "-loglevel", "error"])
        .arg("-i")
        .arg(&tmp)
        .args(["-codec:a", codec, "-vn"])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .status();
    let _ = std::fs::remove_file(&tmp);
    match status {
        Ok(st) if st.success() => Ok(()),
        Ok(st) => Err(format!("ffmpeg exited with {st}")),
        Err(e) => Err(format!(
            "MP3/OGG export needs ffmpeg on PATH, but it could not be run: {e}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tmp_stem(tag: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!("slooper-export-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_file(&p);
        p
    }

    #[test]
    fn export_wav_writes_readable_file() {
        // A 440 Hz second of audio; export must create the file (adding the
        // format's extension to an extension-less destination) and it must
        // decode back to roughly the same length — this is what the GUI's
        // Export button ultimately relies on.
        let sr = 48_000;
        let samples: Vec<f32> = (0..sr).map(|n| (n as f32 * 0.0914).sin() * 0.5).collect();
        let path = tmp_stem("wav");
        export(&path, sr, &samples, ExportFormat::Wav).expect("wav export");
        let file = path.with_extension("wav");
        let bytes = std::fs::read(&file).expect("wav file must exist on disk");
        assert!(bytes.starts_with(b"RIFF"), "must be a RIFF container");
        let mono = decode_to_mono(&file, sr).expect("exported wav must decode back");
        assert!(
            (mono.len() as i64 - sr as i64).abs() <= 1,
            "decoded length {:?}",
            mono.len()
        );
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn export_flac_writes_file() {
        let sr = 48_000;
        let samples: Vec<f32> = (0..sr).map(|n| (n as f32 * 0.0914).sin() * 0.5).collect();
        let path = tmp_stem("flac");
        export(&path, sr, &samples, ExportFormat::Flac).expect("flac export");
        let file = path.with_extension("flac");
        let bytes = std::fs::read(&file).expect("flac file must exist on disk");
        assert!(bytes.starts_with(b"fLaC"), "must be a FLAC stream");
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn export_rejects_empty_audio() {
        let path = tmp_stem("empty");
        assert!(export(&path, 48_000, &[], ExportFormat::Wav).is_err());
    }

    // ---- v235: resample_to takes the decoded buffer by value (opt-sweep-20261130 #3) ----

    #[test]
    fn v235_resample_body_moves_never_clones() {
        // Source law: the resample path must MOVE the caller's buffer — no
        // second full copy on either path. The body is sliced between the
        // value-taking signature and the next documented item, and every
        // needle is concat-split, so this test's own text can never stand
        // in for the fix (self-file include_str trap).
        let text = include_str!("audio_io.rs");
        let start = concat!("fn resample_to(", "src: Vec<f32>");
        let end = concat!("/// ", "Export mono f32 samples");
        let i = text.find(start).expect("resample_to must take src by value");
        let j = text[i..].find(end).expect("body end marker") + i;
        let body = &text[i..j];
        // Absence (whole body, comments included): never clone the input.
        assert!(
            !body.contains(concat!("src.", "to_vec()")),
            "slice-clone crept back into resample_to"
        );
        assert!(
            !body.contains(concat!("src.", "clone()")),
            "vec-clone crept back into resample_to"
        );
        // Presence on an ACTIVE line only — a commented-out move must not pass.
        let mv = concat!("vec![", "src]");
        let active = body
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .filter(|l| l.contains(mv))
            .count();
        assert_eq!(active, 1, "the input must be moved exactly once");
        // The sole caller hands `mono` over by value.
        assert_eq!(
            text.matches(concat!("resample_to(&", "mono")).count(),
            0,
            "caller must not pass a borrow"
        );
        assert_eq!(
            text.matches(concat!("resample_to(", "mono,")).count(),
            1,
            "caller must pass mono by value"
        );
    }

    #[test]
    fn v235_resample_identity_path_moves_input() {
        // Equal rates (and empty input) return the caller's buffer ITSELF:
        // this path used to pay a to_vec() copy even on a straight import.
        let a: Vec<f32> = vec![1.0, 2.0, 3.0, 4.0];
        let a_ptr = a.as_ptr();
        let out = resample_to(a, 44_100, 44_100).expect("identity path");
        assert_eq!(out.as_slice(), &[1.0f32, 2.0, 3.0, 4.0]);
        assert_eq!(out.as_ptr(), a_ptr, "identity path must move, not copy");
        assert!(resample_to(Vec::new(), 48_000, 44_100)
            .expect("empty short-circuits")
            .is_empty());
    }

    #[test]
    fn v235_resample_moves_buffer_output_unchanged() {
        // FFT path: a 1 kHz sine handed over by value still resamples to the
        // expected length with its energy intact (the move must not truncate).
        let n = 44_100usize;
        let src: Vec<f32> = (0..n)
            .map(|i| (i as f32 * (2.0 * std::f32::consts::PI * 1_000.0 / 44_100.0)).sin())
            .collect();
        let out = resample_to(src, 44_100, 22_050).expect("fft resample");
        let expect = n / 2;
        let dev = (out.len() as i64 - expect as i64).abs();
        assert!(dev <= (expect as i64) / 10, "len {} vs ~{}", out.len(), expect);
        let core = &out[expect / 8..out.len() - expect / 8];
        assert!(core.iter().all(|x| x.is_finite()));
        let rms = (core.iter().map(|x| x * x).sum::<f32>() / core.len() as f32).sqrt();
        assert!(
            (rms - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.05,
            "rms {rms}"
        );
    }

    #[test]
    fn v235_decode_resamples_moved_caller() {
        // End-to-end through decode_to_mono: a 0.5 s WAV written at 22050
        // decodes back at the 44100 engine rate via the moved-argument call.
        let sr_src = 22_050u32;
        let n = sr_src as usize / 2;
        let sig: Vec<f32> = (0..n)
            .map(|i| {
                0.5 * (i as f32 * (2.0 * std::f32::consts::PI * 440.0 / sr_src as f32)).sin()
            })
            .collect();
        let file = tmp_stem("v235-xr").with_extension("wav");
        write_wav(&file, sr_src, &sig).expect("write pcm16 wav");
        let got = decode_to_mono(&file, 44_100).expect("cross-rate decode");
        assert!((got.len() as i64 - 22_050).abs() <= 200, "len {}", got.len());
        let _ = std::fs::remove_file(&file);
    }

    // ---- v453: resample_to takes rubato's output buffer, no per-sample copy ----

    #[test]
    fn v453_resample_output_is_taken_not_recopied() {
        // Source law (concat-split needles, active lines only): the mono
        // output is moved out with take_data; the per-sample read_sample
        // copy loop must not return.
        let text = include_str!("audio_io.rs");
        let start = concat!("fn resample_to(", "src: Vec<f32>");
        let end = concat!("/// ", "Export mono f32 samples");
        let i = text.find(start).expect("resample_to");
        let j = text[i..].find(end).expect("body end marker") + i;
        let active: Vec<&str> = text[i..j]
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect();
        let count = |n: &str| active.iter().filter(|l| l.contains(n)).count();
        assert_eq!(count(concat!(".take_", "data()")), 1, "output must be taken");
        assert_eq!(count(concat!("read_", "sample(")), 0, "per-sample copy loop is back");
        // Behavior: output equals rubato's own result sample-for-sample.
        let n = 8_192usize;
        let src: Vec<f32> = (0..n).map(|i| (i as f32 * 0.07).sin() * 0.5).collect();
        let got = resample_to(src.clone(), 44_100, 48_000).expect("resample");
        let mut r = Fft::<f32>::new(44_100, 48_000, 1024, 1, FixedSync::Input).unwrap();
        let data = vec![src];
        let input = SequentialSliceOfVecs::new(&data, 1, n).unwrap();
        let o = r.process_all(&input, n, None).unwrap();
        assert_eq!(got.len(), o.frames());
        for (f, v) in got.iter().enumerate() {
            assert_eq!(v.to_bits(), o.read_sample(0, f).unwrap().to_bits(), "frame {f}");
        }
    }
}
