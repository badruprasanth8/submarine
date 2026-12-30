//! Voice enrollment recording and quality grading, plus the shared capture
//! abstraction the test panel reuses. Linux capture goes through parec
//! because cpal cannot see individual PulseAudio sources.

use crate::settings::{IsolationMode, private_config_dir};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
/// Records enrollment audio at 16 kHz mono — the exact format the engine's
/// enrollment path requires. Runs in the background; `stop` writes the wav.
pub(crate) struct EnrollmentRecorder {
    pub(crate) stream: cpal::Stream,
    pub(crate) samples: Arc<Mutex<Vec<f32>>>,
    pub(crate) source_rate: usize,
    /// Peak absolute amplitude of the most recent capture chunk, as f32
    /// bits. Updated by the capture callback, read by the UI for the live
    /// level meter — the feedback that tells the user the microphone
    /// actually hears them before they save five seconds of silence.
    pub(crate) level: Arc<std::sync::atomic::AtomicU32>,
    /// Pre-downmix clipping tallies: averaging channels halves a single
    /// channel's clipped peaks, so clip detection must see the raw frames.
    pub(crate) clipped_samples: Arc<std::sync::atomic::AtomicU64>,
    pub(crate) total_samples: Arc<std::sync::atomic::AtomicU64>,
}

/// Engine warning tokens are machine-stable identifiers; users need the
/// plain-language meaning and the action that fixes it. Unknown tokens render
/// nothing rather than a wrong guess — the raw token remains visible in the
/// engine log for diagnosis.
/// Raw cpal/ALSA capture errors are misleading for the commonest real-world
/// case: there simply is no working microphone. "The requested device is no
/// longer available … unplugged" suggests hardware was removed mid-session,
/// which confuses users who never had a usable device at all (E2E evidence).
pub(crate) fn friendly_capture_error(error: &str) -> String {
    let lower = error.to_lowercase();
    if lower.contains("no longer available")
        || lower.contains("unplugged")
        || lower.contains("device not found")
        || lower.contains("no device")
    {
        return "no working microphone was found — connect one or choose another input device"
            .to_string();
    }
    if lower.contains("permission") || lower.contains("access") {
        return "the microphone is blocked — check microphone permissions for this app".to_string();
    }
    format!("microphone error: {error}")
}

pub(crate) fn friendly_input_warning(token: &str) -> Option<&'static str> {
    match token.trim() {
        "bluetooth_bandwidth_risk" => Some(
            "wireless headset detected — Bluetooth bandwidth limits voice quality; a wired or USB microphone sounds better",
        ),
        "clipping" => Some("microphone is clipping — move farther away or lower the input volume"),
        "low_input_level" => {
            Some("microphone signal is very quiet — move closer or raise the input volume")
        }
        "high_noise_floor" => {
            Some("high noise even in quiet moments — check the room or lower microphone gain")
        }
        _ => None,
    }
}

/// Crude but adequate resampling for enrollment speech: linear interpolation.
/// Aliasing risk is acceptable here because microphone speech is already
/// band-limited in practice, and enrollment tolerates minor spectral error.
pub(crate) fn resample_to_16k(samples: &[f32], source_rate: usize) -> Vec<f32> {
    if source_rate == 16_000 {
        return samples.to_vec();
    }
    let ratio = source_rate as f64 / 16_000.0;
    let out_len = (samples.len() as f64 / ratio) as usize;
    let mut out = Vec::with_capacity(out_len);
    for index in 0..out_len {
        let position = index as f64 * ratio;
        let base = position.floor() as usize;
        let frac = (position - base as f64) as f32;
        let a = samples.get(base).copied().unwrap_or(0.0);
        let b = samples.get(base + 1).copied().unwrap_or(a);
        out.push(a + (b - a) * frac);
    }
    out
}

pub(crate) fn enrollment_path() -> PathBuf {
    let mut dir = private_config_dir();
    dir.push("enrollment.wav");
    dir
}

/// Filesystem-safe key for a capture device name. Device names carry
/// spaces and punctuation (PulseAudio source names especially); the key
/// keeps only alphanumerics so enrollment filenames stay portable.
fn device_key(device: &str) -> String {
    use std::hash::{Hash, Hasher};
    let key: String = device
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
        .take(40)
        .collect();
    // Distinct microphones can collapse to the same filtered prefix —
    // "Mic (USB)" versus "Mic USB", or long names diverging only past the
    // cutoff — so the key carries a short hash of the full original name.
    // Without it the second enrollment silently overwrites the first and
    // switching back loads the wrong voiceprint.
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    device.hash(&mut hasher);
    let suffix = hasher.finish() as u32;
    let base = if key.is_empty() {
        "unknown".to_string()
    } else {
        key
    };
    format!("{base}_{suffix:08x}")
}

/// Enrollment files are per-device: microphone identity changes the
/// channel (Bluetooth narrowband versus wired full-band, different noise
/// floors and frequency responses), so a voiceprint captured on one mic
/// does not perfectly describe the same voice on another. The primary
/// enrollment for the currently selected input device wins when present;
/// the shared default enrollment.wav is the fallback so legacy setups and
/// the no-explicit-device path keep working unchanged.
pub(crate) fn enrollment_path_for(device: Option<&str>) -> PathBuf {
    if let Some(name) = device {
        if name != "default" && !name.is_empty() {
            let dir = private_config_dir();
            let slot = dir.join(format!("enrollment_dev_{}.wav", device_key(name)));
            if slot.exists() {
                return slot;
            }
        }
    }
    enrollment_path()
}

/// Where a new enrollment recording belongs: the device-specific slot when
/// recording through an explicitly selected device, the shared default
/// otherwise. Recording on a new mic never overwrites the enrollment made
/// on another — switching back restores the better match automatically.
pub(crate) fn enrollment_write_path(device: Option<&str>) -> PathBuf {
    if let Some(name) = device {
        if name != "default" && !name.is_empty() {
            let dir = private_config_dir();
            return dir.join(format!("enrollment_dev_{}.wav", device_key(name)));
        }
    }
    enrollment_path()
}

/// The highest-energy `seconds`-long window of the take, mirroring what the
/// engine's `fit_enrollment_sample` actually consumes: takes longer than
/// three seconds are cropped to their loudest excerpt, so quality grading
/// must grade that excerpt — otherwise quiet padding can hide distortion in
/// the excerpt, or dead air outside it can condemn a usable take.
pub(crate) fn loudest_window(samples: &[f32], source_rate: usize, seconds: f32) -> &[f32] {
    let wanted = (seconds * source_rate as f32) as usize;
    let segment = &samples[..samples.len().min(30 * source_rate)];
    if segment.len() <= wanted {
        return segment;
    }
    let frame = source_rate / 100; // 10 ms hops, as in the engine
    let frames = segment.len() / frame;
    let wanted_frames = wanted / frame;
    if frames <= wanted_frames || wanted_frames == 0 {
        return segment;
    }
    let mut best_start = 0usize;
    let mut best_energy = f32::NEG_INFINITY;
    for start in 0..=(frames - wanted_frames) {
        let mut energy = 0.0f32;
        for frame_index in 0..wanted_frames {
            let begin = (start + frame_index) * frame;
            energy += segment[begin..begin + frame]
                .iter()
                .map(|sample| sample * sample)
                .sum::<f32>()
                / frame as f32;
        }
        if energy > best_energy {
            best_energy = energy;
            best_start = start;
        }
    }
    let begin = best_start * frame;
    &segment[begin..begin + wanted.min(segment.len() - begin)]
}

/// Hard-failure quality gates for an enrollment recording. A silent or
/// clipped enrollment still "saves" without these checks, and the user then
/// gets garbage isolation with no hint why — the worst kind of failure for
/// a voice product. `clip_ratio` is the pre-downmix clipped-sample fraction
/// counted in the recording callback: channel averaging halves a single
/// channel's clipped peaks, so counting here would miss real distortion.
/// Returns the user-facing reason when unusable.
pub(crate) fn enrollment_quality_failure(
    samples: &[f32],
    source_rate: usize,
    clip_ratio: f32,
) -> Option<String> {
    if samples.is_empty() || source_rate == 0 {
        return Some("no audio captured".to_string());
    }
    let seconds = samples.len() as f32 / source_rate as f32;
    if seconds < 3.0 {
        return Some(format!(
            "too short ({seconds:.1}s) — speak for at least 3 s"
        ));
    }
    let excerpt = loudest_window(samples, source_rate, 3.0);
    let sum_sq: f64 = excerpt
        .iter()
        .map(|sample| (*sample as f64) * (*sample as f64))
        .sum();
    let rms = (sum_sq / excerpt.len() as f64).sqrt() as f32;
    let rms_db = 20.0 * rms.max(1e-9).log10();
    if rms_db < -45.0 {
        return Some(format!(
            "too quiet ({rms_db:.0} dB) — speak louder or move the microphone closer"
        ));
    }
    if clip_ratio > 0.01 {
        return Some("clipping — move farther from the microphone or lower its gain".to_string());
    }
    // Mostly-silence guard on the excerpt the model consumes: windows of
    // 20 ms below -50 dBFS. Dead air there teaches the embedding more room
    // tone than voice.
    let window = source_rate / 50;
    let windows: Vec<f32> = excerpt
        .chunks(window)
        .filter(|chunk| !chunk.is_empty())
        .map(|chunk| {
            let mean_sq: f32 = chunk.iter().map(|s| s * s).sum::<f32>() / chunk.len() as f32;
            mean_sq.sqrt()
        })
        .collect();
    let silent = windows
        .iter()
        .filter(|rms| **rms < 10f32.powf(-50.0 / 20.0))
        .count();
    if !windows.is_empty() && silent as f32 / windows.len() as f32 > 0.5 {
        return Some("mostly silence — speak continuously while recording".to_string());
    }
    None
}

/// Existing enrollment recordings as (member index, path), primary first.
/// Member numbering matches the engine's enrollment_2..8.wav slot scheme.
pub(crate) fn enrollment_members() -> Vec<(u32, PathBuf)> {
    let mut members = Vec::new();
    let primary = enrollment_path();
    if primary.exists() {
        members.push((1, primary));
    }
    let dir = private_config_dir();
    for index in 2..=8u32 {
        let candidate = dir.join(format!("enrollment_{index}.wav"));
        if candidate.exists() {
            members.push((index, candidate));
        }
    }
    members
}

pub(crate) fn write_wav16(path: &std::path::Path, samples: &[f32]) -> anyhow::Result<()> {
    // Write beside the target and rename atomically, so a failure never
    // destroys a previously saved enrollment.
    let tmp = path.with_extension("wav.tmp");
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16_000,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    {
        let mut writer = hound::WavWriter::create(&tmp, spec)?;
        for sample in samples {
            writer.write_sample(*sample)?;
        }
        writer.finalize()?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// cpal 0.15 does not expose the negotiated sample format back out of the
/// stream config — the format lives on the SupportedStreamConfig we already
/// consumed. Re-ask the device for its default and match the config we are
/// about to build against the supported list, falling back to the default's
/// format. (Kept small: the caller passes the config derived from the same
/// default, so this is the default's format in practice.)
fn supported_sample_format(
    device: &cpal::Device,
    _config: &cpal::StreamConfig,
) -> anyhow::Result<cpal::SampleFormat> {
    Ok(device.default_input_config()?.sample_format())
}

fn build_recording_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: usize,
    samples: &Arc<Mutex<Vec<f32>>>,
    level: &Arc<std::sync::atomic::AtomicU32>,
    clipped_samples: &Arc<std::sync::atomic::AtomicU64>,
    total_samples: &Arc<std::sync::atomic::AtomicU64>,
) -> anyhow::Result<cpal::Stream>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    use cpal::{FromSample, Sample};
    let writer = samples.clone();
    let level_writer = level.clone();
    let clipped_writer = clipped_samples.clone();
    let total_writer = total_samples.clone();
    let stream = device.build_input_stream(
        config,
        move |data: &[T], _| {
            use std::sync::atomic::Ordering;
            let mut peak = 0.0f32;
            let mut clipped = 0u64;
            if let Ok(mut guard) = writer.lock() {
                for frame in data.chunks_exact(channels) {
                    let mut mono = 0.0f32;
                    for sample in frame {
                        let value = f32::from_sample(*sample);
                        peak = peak.max(value.abs());
                        if value.abs() > 0.98 {
                            clipped += 1;
                        }
                        mono += value;
                    }
                    guard.push(mono / channels as f32);
                }
            } else {
                // lock poisoned or contested — still account the level so the
                // meter does not freeze silently
                for sample in data.iter() {
                    let value = f32::from_sample(*sample);
                    peak = peak.max(value.abs());
                }
            }
            // Peak-hold semantics: positive f32 bit patterns order like the
            // values they encode, so fetch_max accumulates the loudest chunk
            // since the last UI read instead of overwriting a loud syllable
            // with whatever quieter chunk happened to arrive last.
            level_writer.fetch_max(peak.to_bits(), Ordering::Relaxed);
            clipped_writer.fetch_add(clipped, Ordering::Relaxed);
            total_writer.fetch_add(data.len() as u64, Ordering::Relaxed);
        },
        move |error| eprintln!("enrollment stream error: {error}"),
        None,
    )?;
    Ok(stream)
}

pub(crate) fn start_enrollment_recording(
    device_name: Option<&str>,
) -> anyhow::Result<EnrollmentRecorder> {
    let host = cpal::default_host();
    let device = match device_name {
        Some(name) => host
            .input_devices()?
            .find(|device| device.name().map(|n| n == name).unwrap_or(false))
            .ok_or_else(|| anyhow::anyhow!("input device {name} not found"))?,
        None => host
            .default_input_device()
            .ok_or_else(|| anyhow::anyhow!("no default input device"))?,
    };
    // Most microphones cannot capture 16 kHz mono directly, so record in the
    // device's default configuration and resample/downmix to what the
    // enrollment model needs.
    let supported = device.default_input_config()?;
    let channels = supported.channels() as usize;
    let source_rate = supported.sample_rate().0 as usize;
    let config: cpal::StreamConfig = supported.into();
    let samples = Arc::new(Mutex::new(Vec::new()));
    let level = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let clipped_samples = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let total_samples = Arc::new(std::sync::atomic::AtomicU64::new(0));
    // The callback used to be hard-coded to f32 — fine on Linux/PulseAudio,
    // but Windows (WASAPI) microphones commonly default to i16, and cpal
    // refuses to build an f32 stream there: enrollment recording — and the
    // test-your-isolation capture that shares this recorder — failed before
    // the meter could ever move. Dispatch on the device's real format the
    // same way the engine does.
    let stream = match supported_sample_format(&device, &config)? {
        cpal::SampleFormat::F32 => build_recording_stream::<f32>(
            &device,
            &config,
            channels,
            &samples,
            &level,
            &clipped_samples,
            &total_samples,
        )?,
        cpal::SampleFormat::I16 => build_recording_stream::<i16>(
            &device,
            &config,
            channels,
            &samples,
            &level,
            &clipped_samples,
            &total_samples,
        )?,
        cpal::SampleFormat::U16 => build_recording_stream::<u16>(
            &device,
            &config,
            channels,
            &samples,
            &level,
            &clipped_samples,
            &total_samples,
        )?,
        format => anyhow::bail!("unsupported enrollment input format {format:?}"),
    };
    stream.play()?;
    Ok(EnrollmentRecorder {
        stream,
        samples,
        source_rate,
        level,
        clipped_samples,
        total_samples,
    })
}

/// Generalized linear-interpolation resampling for UI-side audio (test
/// captures, playback). Enrollment uses the 16 kHz wrapper below; the same
/// aliasing caveat applies.
pub(crate) fn resample_linear(samples: &[f32], from_rate: usize, to_rate: usize) -> Vec<f32> {
    if from_rate == to_rate {
        return samples.to_vec();
    }
    let ratio = from_rate as f64 / to_rate as f64;
    let out_len = (samples.len() as f64 / ratio) as usize;
    let mut out = Vec::with_capacity(out_len);
    for index in 0..out_len {
        let position = index as f64 * ratio;
        let base = position.floor() as usize;
        let frac = (position - base as f64) as f32;
        let a = samples.get(base).copied().unwrap_or(0.0);
        let b = samples.get(base + 1).copied().unwrap_or(a);
        out.push(a + (b - a) * frac);
    }
    out
}

/// One side of the test recording. cpal covers platforms where the virtual
/// device enumerates as an ordinary input; on Linux/PulseAudio cpal exposes
/// only "default"/"pulse" — individual sources are invisible to it — so the
/// isolated side falls back to a parec subprocess, the same mechanism the
/// validation harness uses.
pub(crate) enum Capture {
    Cpal(EnrollmentRecorder),
    Parec(ParecRecorder),
}

impl Capture {
    pub(crate) fn take_samples(&self) -> Vec<f32> {
        match self {
            Self::Cpal(recorder) => recorder
                .samples
                .lock()
                .map(|s| s.clone())
                .unwrap_or_default(),
            Self::Parec(recorder) => recorder
                .samples
                .lock()
                .map(|s| s.clone())
                .unwrap_or_default(),
        }
    }

    pub(crate) fn source_rate(&self) -> usize {
        match self {
            Self::Cpal(recorder) => recorder.source_rate,
            Self::Parec(recorder) => recorder.source_rate,
        }
    }

    pub(crate) fn swap_level(&self) -> f32 {
        use std::sync::atomic::Ordering;
        let bits = match self {
            Self::Cpal(recorder) => recorder.level.swap(0, Ordering::Relaxed),
            Self::Parec(recorder) => recorder.level.swap(0, Ordering::Relaxed),
        };
        f32::from_bits(bits)
    }

    pub(crate) fn clip_counters(&self) -> (u64, u64) {
        use std::sync::atomic::Ordering;
        match self {
            Self::Cpal(recorder) => (
                recorder.clipped_samples.load(Ordering::Relaxed),
                recorder.total_samples.load(Ordering::Relaxed),
            ),
            Self::Parec(recorder) => (
                recorder.clipped_samples.load(Ordering::Relaxed),
                recorder.total_samples.load(Ordering::Relaxed),
            ),
        }
    }
}

pub(crate) struct ParecRecorder {
    pub(crate) child: std::process::Child,
    pub(crate) samples: Arc<Mutex<Vec<f32>>>,
    pub(crate) source_rate: usize,
    pub(crate) level: Arc<std::sync::atomic::AtomicU32>,
    pub(crate) clipped_samples: Arc<std::sync::atomic::AtomicU64>,
    pub(crate) total_samples: Arc<std::sync::atomic::AtomicU64>,
}

impl Drop for ParecRecorder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Capture a PulseAudio source by exact source name through parec. The reader
/// thread batches bytes into the shared buffer; dropping the recorder kills
/// the subprocess, which stops the capture.
pub(crate) fn start_parec_recording(source_name: &str) -> anyhow::Result<ParecRecorder> {
    const RATE: usize = 48_000;
    let mut child = std::process::Command::new("parec")
        .arg(format!("--device={source_name}"))
        .arg("--format=float32le")
        .arg(format!("--rate={RATE}"))
        .arg("--channels=1")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow::anyhow!("parec stdout missing"))?;
    let samples = Arc::new(Mutex::new(Vec::new()));
    let writer = samples.clone();
    let level = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let level_writer = level.clone();
    let clipped_samples = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let total_samples = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let clipped_writer = clipped_samples.clone();
    let total_writer = total_samples.clone();
    std::thread::spawn(move || {
        use std::io::Read;
        use std::sync::atomic::Ordering;
        let mut reader = std::io::BufReader::new(stdout);
        let mut buffer = [0u8; 4096];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    let mut batch_peak = 0.0f32;
                    let mut batch_clipped = 0u64;
                    let mut batch_total = 0u64;
                    if let Ok(mut guard) = writer.lock() {
                        for chunk in buffer[..count].chunks_exact(4) {
                            let sample =
                                f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                            batch_peak = batch_peak.max(sample.abs());
                            if sample.abs() > 0.98 {
                                batch_clipped += 1;
                            }
                            batch_total += 1;
                            guard.push(sample);
                        }
                    }
                    if batch_peak > 0.0 {
                        level_writer.fetch_max(batch_peak.to_bits(), Ordering::Relaxed);
                    }
                    clipped_writer.fetch_add(batch_clipped, Ordering::Relaxed);
                    total_writer.fetch_add(batch_total, Ordering::Relaxed);
                }
            }
        }
    });
    Ok(ParecRecorder {
        child,
        samples,
        source_rate: RATE,
        level,
        clipped_samples,
        total_samples,
    })
}

pub(crate) fn enrollment_argument(mode: IsolationMode, device: Option<&str>) -> PathBuf {
    match mode {
        IsolationMode::Individual => enrollment_path_for(device),
        IsolationMode::GroupNoFilter => PathBuf::from("passthrough"),
        IsolationMode::Group => {
            // Every member is conditional, the primary included: users can
            // delete their own enrollment while keeping the group, and a
            // missing file in this list aborts engine startup.
            let mut members = Vec::new();
            let primary = enrollment_path_for(device);
            if primary.exists() {
                members.push(primary);
            }
            let dir = private_config_dir();
            for index in 2..=8 {
                let member = dir.join(format!("enrollment_{index}.wav"));
                if member.exists() {
                    members.push(member);
                }
            }
            PathBuf::from(
                members
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(","),
            )
        }
    }
}

/// Mirrors the engine's model-dir resolution (submarine_core::runtime::
/// resolve_model_dir): MODEL_DIR wins, then the exe-adjacent release layout,
/// then the development relative path. The engine executable sits next to
/// this one in both target/ and release archives, so current_exe() here is
/// the right anchor. Returns true when no enrollment model file exists at
/// any candidate.
pub(crate) fn model_files_missing() -> bool {
    // Mirror the engine resolver exactly: a nonempty MODEL_DIR wins
    // outright — the engine never falls back from it, so neither may the
    // check, or a broken override would be masked by a fallback copy.
    if let Ok(explicit) = std::env::var("MODEL_DIR") {
        if !explicit.is_empty() {
            return !PathBuf::from(explicit).join("enroll_fp16.onnx").exists();
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
        && dir.join("models/x7-longcall/enroll_fp16.onnx").exists()
    {
        return false;
    }
    !PathBuf::from("models/x7-longcall/enroll_fp16.onnx").exists()
}

// ---- enrollment recording ----

/// Start microphone capture for enrollment or the test panel. On Linux the
/// device picker values are PulseAudio source names, which cpal cannot
/// resolve — it only enumerates "default"/"pulse" — so a named route must
/// go through parec. Without a selection the cpal default input is correct
/// everywhere and keeps the native-rate resampling path.
pub(crate) fn start_capture(device_name: Option<&str>) -> anyhow::Result<Capture> {
    if cfg!(target_os = "linux") {
        if let Some(name) = device_name {
            if name != "default" && !name.is_empty() {
                return start_parec_recording(name).map(Capture::Parec);
            }
        }
    }
    start_enrollment_recording(device_name).map(Capture::Cpal)
}
