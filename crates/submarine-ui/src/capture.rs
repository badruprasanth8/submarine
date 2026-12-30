//! Capture hardware interaction: recording streams, device opening, sample
//! format conversion, and the capture handle types. Split from enrollment.rs
//! — enrollment policy (paths, quality gates, member files) lives there.

use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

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
