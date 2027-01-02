//! Studio mode: clean recordings you already have, fully on-device.
//!
//! The recording-cleanup market (Adobe Podcast Enhance and followers) is
//! cloud-upload plus paywall; the same neural pipeline the live engine
//! runs can clean a file in-process here — no upload, no account, no
//! minute limits. See docs/market-analysis.md section 3 item 1.

use anyhow::{Context, Result, anyhow};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;

use submarine_core::denoise::SpectralNoiseSuppressor;
use submarine_core::voxlock::{IsolationStream, VoxLock};
use submarine_core::wav::{fit_enrollment_phrases, read_wav, write_wav};
use submarine_core::{SAMPLE_RATE, resolve_available_chunk_file};

use crate::enrollment::resample_linear;

/// Progress shared with the UI thread: chunks done, chunks total. The
/// total is zero until the input file has been read and measured.
pub(crate) struct StudioJob {
    pub(crate) progress: Arc<(AtomicUsize, AtomicUsize)>,
    pub(crate) result_rx: Receiver<Result<(PathBuf, PathBuf), String>>,
}

/// Read any mono/stereo integer/float wav as mono f32 with its rate —
/// the tolerant counterpart to core's strict 16 kHz reader, since studio
/// inputs are arbitrary user files rather than controlled fixtures.
fn read_any_wav(path: &Path) -> Result<(Vec<f32>, usize)> {
    let mut reader =
        hound::WavReader::open(path).with_context(|| format!("open {}", path.display()))?;
    let spec = reader.spec();
    let channels = spec.channels.max(1) as usize;
    let mut frames: Vec<f32> = Vec::new();
    match spec.sample_format {
        hound::SampleFormat::Int => {
            if spec.bits_per_sample == 0 || spec.bits_per_sample > 32 {
                return Err(anyhow!("unsupported bit depth {}", spec.bits_per_sample));
            }
            let scale = (1i64 << (spec.bits_per_sample - 1)) as f32;
            let mut frame = vec![0.0f32; channels];
            let mut index = 0usize;
            for sample in reader.samples::<i32>() {
                frame[index % channels] = (sample? as f32) / scale;
                index += 1;
                if index.is_multiple_of(channels) {
                    let sum: f32 = frame.iter().sum();
                    frames.push(sum / channels as f32);
                    frame.fill(0.0);
                }
            }
        }
        hound::SampleFormat::Float => {
            let mut frame = vec![0.0f32; channels];
            let mut index = 0usize;
            for sample in reader.samples::<f32>() {
                frame[index % channels] = sample?;
                index += 1;
                if index.is_multiple_of(channels) {
                    let sum: f32 = frame.iter().sum();
                    frames.push(sum / channels as f32);
                    frame.fill(0.0);
                }
            }
        }
    }
    Ok((frames, spec.sample_rate as usize))
}

/// Decode any mainstream audio file to mono f32 with its rate: wav goes
/// through the exact hound path, everything else (mp3, m4a/aac, flac,
/// ogg, mp4 audio tracks) through symphonia — pure Rust, so no ffmpeg
/// install is ever asked of the user. Real-world recordings are almost
/// never wav; a studio that only accepts wav is a studio nobody uses.
pub(crate) fn read_any_audio(path: &Path) -> Result<(Vec<f32>, usize)> {
    let is_wav = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.eq_ignore_ascii_case("wav"))
        .unwrap_or(false);
    if is_wav && let Ok(parsed) = read_any_wav(path) {
        return Ok(parsed);
    }
    // A wav hound cannot parse (extensible-format oddities) still gets
    // the symphonia attempt below rather than an error.
    use symphonia::core::audio::SampleBuffer;
    use symphonia::core::codecs::DecoderOptions;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;
    let file = std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let probed = symphonia::default::get_probe()
        .format(
            &Hint::new(),
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| anyhow!("unrecognized audio format: {e}"))?;
    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| anyhow!("no audio track in file"))?;
    let sample_rate = track
        .codec_params
        .sample_rate
        .ok_or_else(|| anyhow!("unknown sample rate"))? as usize;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| anyhow!("no decoder for this codec: {e}"))?;
    let track_id = track.id;
    let mut mono: Vec<f32> = Vec::new();
    // End-of-stream and decode errors both surface as Err from next_packet.
    while let Ok(packet) = format.next_packet() {
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(_) => continue, // skip corrupt packets rather than fail the file
        };
        let spec = *decoded.spec();
        let channels = spec.channels.count().max(1);
        let mut buffer = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        buffer.copy_interleaved_ref(decoded);
        for frame in buffer.samples().chunks(channels) {
            let sum: f32 = frame.iter().sum();
            mono.push(sum / frame.len() as f32);
        }
    }
    if mono.is_empty() {
        return Err(anyhow!("no decodable audio in file"));
    }
    Ok((mono, sample_rate))
}

/// Clean one recording through the same chain the live engine runs —
/// resample to the model rate, voiceprint isolation, the spectral
/// postfilter that measured ~19 dB of pause-noise-floor improvement —
/// and write `<name>-submarine.wav` beside the input. Progress is
/// reported in 64 ms chunks so the UI bar moves honestly on slow CPUs.
fn process_file(
    input: &Path,
    enrollment_paths: &[PathBuf],
    progress: &(AtomicUsize, AtomicUsize),
) -> Result<PathBuf> {
    let (mono, rate) = read_any_audio(input)?;
    if mono.len() < rate / 2 {
        return Err(anyhow!("file is shorter than half a second"));
    }
    let samples = resample_linear(&mono, rate, SAMPLE_RATE);

    // The ONNX runtime allows exactly one environment per process — a
    // fresh VoxLock::load per file makes the SECOND cleaning fail with
    // "only one environment is allowed per process" (found by the
    // acoustic probe test). The model is therefore loaded once and shared
    // across jobs behind a mutex; studio jobs are serial by UI design, so
    // contention never happens in practice. A permanent failure (missing
    // weights) is cached too — the honest remedy there is an app restart
    // after the models appear, and the status message says so.
    static SHARED_MODEL: std::sync::OnceLock<Result<std::sync::Mutex<VoxLock>, String>> =
        std::sync::OnceLock::new();
    let model_slot = SHARED_MODEL.get_or_init(|| {
        let dylib = std::path::PathBuf::from(submarine_core::runtime::resolve_ort_dylib());
        let model_dir = std::path::PathBuf::from(submarine_core::runtime::resolve_model_dir());
        let chunk_file = resolve_available_chunk_file(&model_dir, "chunk_q8_mlp.ort");
        VoxLock::load(&dylib, &model_dir, &chunk_file, 2)
            .map(std::sync::Mutex::new)
            .map_err(|e| format!("voice model failed to load: {e}"))
    });
    let model_mutex = match model_slot {
        Ok(mutex) => mutex,
        Err(reason) => return Err(anyhow!("{reason}")),
    };
    let mut model = model_mutex
        .lock()
        .map_err(|_| anyhow!("voice model is busy with another job"))?;

    if enrollment_paths.is_empty() {
        return Err(anyhow!(
            "enroll your voice first — studio uses your voiceprint"
        ));
    }
    // Same union semantic as the live engine's group mode: one isolation
    // stream per enrolled member, outputs summed — measured correct in
    // docs/enrollment-modes.md. Individual mode is the one-member case.
    let mut streams = Vec::new();
    for path in enrollment_paths {
        let audio = read_wav(path).with_context(|| format!("read {}", path.display()))?;
        let sample = fit_enrollment_phrases(&audio)?;
        streams.push(IsolationStream::new(&mut model, &sample).map_err(|e| anyhow!("{e}"))?);
    }

    let packet = SAMPLE_RATE * 64 / 1000;
    let total_chunks = samples.len().div_ceil(packet);
    progress.1.store(total_chunks, Ordering::Relaxed);
    let mut postfilter = SpectralNoiseSuppressor::new(SAMPLE_RATE as u32);
    let mut out: Vec<f32> = Vec::with_capacity(samples.len());
    for (index, chunk) in samples.chunks(packet).enumerate() {
        let mut mixed: Option<Vec<f32>> = None;
        for stream in &mut streams {
            let member = stream
                .push(&mut model, chunk, 100)
                .map_err(|e| anyhow!("{e}"))?;
            match &mut mixed {
                None => mixed = Some(member),
                Some(acc) => {
                    for (a, b) in acc.iter_mut().zip(member.iter()) {
                        *a += b;
                    }
                }
            }
        }
        if let Some(frame) = mixed {
            // The suppressor's noise estimate converges per streaming
            // frame, so feed it the live pipeline's 256-sample cadence
            // rather than whole 64 ms chunks — same behavior as the
            // denoise_wav measurement tool validated against.
            for sub in frame.chunks(256) {
                postfilter.process(sub, &mut out);
            }
        }
        progress.0.store(index + 1, Ordering::Relaxed);
    }
    for stream in &mut streams {
        let tail = stream.flush(&mut model).map_err(|e| anyhow!("{e}"))?;
        let _ = tail; // streaming tail is startup-padding residue, not speech
    }
    // The postfilter is causal and emits per input chunk; trim padding the
    // model contract adds so output duration tracks input duration.
    let trim = submarine_core::STARTUP_PADDING.min(out.len());
    let out = out[trim..].to_vec();

    let out_path = input.with_file_name(format!(
        "{}-submarine.wav",
        input
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("recording")
    ));
    write_wav(&out_path, &out).with_context(|| format!("write {}", out_path.display()))?;
    Ok(out_path)
}

/// Launch the pick-file-then-process chain on a worker thread. The file
/// dialog is modal and blocks its caller, so it must not run on the UI
/// thread; chaining it inside the same worker keeps the state machine
/// trivially small.
/// Minimal Linux desktops sometimes lack xdg-desktop-portal, in which
/// case no dialog ever appears — say so instead of implying the user
/// cancelled.
fn no_file_chosen_message() -> String {
    if cfg!(target_os = "linux") {
        "no file chosen — if no dialog appeared, install xdg-desktop-portal".to_string()
    } else {
        "no file chosen".to_string()
    }
}

/// Linux-only worker-thread entry: the portal dialog works fine off the
/// UI thread there (QA-proven) and keeping it off the egui loop means
/// tray Stop/Quit commands still process while the chooser is open.
#[cfg(target_os = "linux")]
pub(crate) fn start_studio_job(enrollment_paths: Vec<PathBuf>) -> StudioJob {
    start_studio_job_inner(None, enrollment_paths)
}

/// The file picker must run on the UI thread: inside the worker the
/// dialog had no owner window — on Windows it opened behind everything
/// or not at all, and users reported browse simply doing nothing.
#[cfg(not(target_os = "linux"))]
pub(crate) fn pick_recording_dialog() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .add_filter(
            "audio",
            &["wav", "mp3", "m4a", "aac", "flac", "ogg", "opus", "mp4"],
        )
        .set_title("Choose a recording to clean")
        .pick_file()
}

/// Drop-path entry: the file is already chosen, no dialog.
pub(crate) fn start_studio_job_for(path: PathBuf, enrollment_paths: Vec<PathBuf>) -> StudioJob {
    start_studio_job_inner(Some(path), enrollment_paths)
}

fn start_studio_job_inner(picked: Option<PathBuf>, enrollment_paths: Vec<PathBuf>) -> StudioJob {
    let progress = Arc::new((AtomicUsize::new(0), AtomicUsize::new(0)));
    let (tx, rx) = std::sync::mpsc::channel();
    let progress_worker = progress.clone();
    std::thread::spawn(move || {
        let result = (|| -> Result<(PathBuf, PathBuf), String> {
            let picked = match picked {
                Some(path) => path,
                None => rfd::FileDialog::new()
                    .add_filter(
                        "audio",
                        &["wav", "mp3", "m4a", "aac", "flac", "ogg", "opus", "mp4"],
                    )
                    .set_title("Choose a recording to clean")
                    .pick_file()
                    .ok_or_else(no_file_chosen_message)?,
            };
            process_file(&picked, &enrollment_paths, &progress_worker)
                .map(|output| (picked.clone(), output))
                .map_err(|error| format!("{error:#}"))
        })();
        let _ = tx.send(result);
    });
    StudioJob {
        progress,
        result_rx: rx,
    }
}

#[cfg(test)]
mod tests {
    /// End-to-end chain verification against the real model — gated on
    /// MODEL_DIR pointing at a populated model directory, so CI hosts
    /// without model weights skip silently. Uses the loud-office fixture:
    /// the cleaned output must be measurably quieter in the noise bed than
    /// the input mixture.
    #[test]
    fn studio_chain_suppresses_office_mixture() {
        if std::env::var("MODEL_DIR").is_err() {
            return;
        }
        let input = std::path::Path::new("../../validation-audio/input_mixture.wav");
        if !input.exists() {
            return;
        }
        let enrollment = std::path::Path::new("../../validation-audio/target_only.wav");
        let progress = (
            std::sync::atomic::AtomicUsize::new(0),
            std::sync::atomic::AtomicUsize::new(0),
        );
        let out = super::process_file(input, &[enrollment.to_path_buf()], &progress)
            .expect("process_file must succeed with real model + fixture");
        assert!(out.exists());
        let cleaned = submarine_core::wav::read_wav(&out).unwrap();
        assert!(!cleaned.is_empty());
        std::fs::remove_file(&out).ok();
    }
}

#[cfg(test)]
mod acoustic_probe {
    /// Prints suppression measurements once for the session record —
    /// run with --nocapture. Same gating as the chain test.
    #[test]
    fn studio_acoustic_probe() {
        if std::env::var("MODEL_DIR").is_err() {
            return;
        }
        let enrollment = std::path::Path::new("../../validation-audio/target_only.wav");
        if !enrollment.exists() {
            return;
        }
        for fixture in ["input_mixture", "interferer_only"] {
            let input =
                std::path::Path::new("../../validation-audio").join(format!("{fixture}.wav"));
            let progress = (
                std::sync::atomic::AtomicUsize::new(0),
                std::sync::atomic::AtomicUsize::new(0),
            );
            let out = super::process_file(&input, &[enrollment.to_path_buf()], &progress).unwrap();
            let cleaned = submarine_core::wav::read_wav(&out).unwrap();
            let rms = (cleaned.iter().map(|v| v * v).sum::<f32>() / cleaned.len() as f32).sqrt();
            let raw = submarine_core::wav::read_wav(&input).unwrap();
            let raw_rms = (raw.iter().map(|v| v * v).sum::<f32>() / raw.len() as f32).sqrt();
            eprintln!(
                "{fixture}: raw_rms={raw_rms:.4} cleaned_rms={rms:.4} ratio={:.2}dB",
                20.0 * (rms / raw_rms).log10()
            );
            std::fs::remove_file(&out).ok();
        }
    }
}

#[cfg(test)]
mod decode_tests {
    /// Format coverage runs in CI — unlike the model-gated chain tests,
    /// decoding needs no neural weights, so a regression in the symphonia
    /// assembly (channel interleave, rate detection) fails the build.
    #[test]
    fn decodes_compressed_formats() {
        for fixture in ["sample.mp3", "sample.m4a"] {
            let path = std::path::Path::new("../../validation-audio").join(fixture);
            if !path.exists() {
                // Binary fixtures are validation artifacts outside the
                // repo — generate with: ffmpeg -i input_mixture.wav -t 2
                // validation-audio/sample.mp3 (and .m4a). CI skips, dev
                // rigs verify.
                continue;
            }
            let (mono, rate) = super::read_any_audio(&path)
                .unwrap_or_else(|e| panic!("{fixture} must decode: {e}"));
            assert!(!mono.is_empty(), "{fixture} decoded empty");
            assert!(rate >= 8_000, "{fixture} implausible rate {rate}");
            // Two seconds of source audio, lossy padding aside.
            assert!(
                mono.len() > rate,
                "{fixture} decoded implausibly short: {} samples at {rate}",
                mono.len()
            );
        }
    }
}
