//! Minimal WAV read/write and enrollment-window selection.
//!
//! Enrollment recordings are plain 16 kHz mono s16 WAV — no metadata
//! tricks, so any audio tool can inspect them. `fit_enrollment_phrases`
//! picks the loudest non-overlapping 3-second windows for multi-phrase
//! enrollment, preferring speech-rich moments over silence.

use anyhow::{Context, Result, anyhow};
use std::path::Path;

use crate::SAMPLE_RATE;

/// One enrollment phrase is exactly three seconds at the model rate —
/// the unit the multi-phrase conditioning concatenates along time.
pub const ENROLLMENT_SAMPLES: usize = 3 * SAMPLE_RATE;

/// Read a mono wav as normalized f32 at any integer bit depth (8/16/24
/// scaled by PCM depth, float passed through). Stereo files are downmixed.
/// Resampling to the model rate is the caller's job — see resample.rs.
pub fn read_wav(path: &Path) -> Result<Vec<f32>> {
    let mut reader =
        hound::WavReader::open(path).with_context(|| format!("open {}", path.display()))?;
    let spec = reader.spec();
    if spec.sample_rate != SAMPLE_RATE as u32 || spec.channels != 1 {
        return Err(anyhow!(
            "{} must be 16 kHz mono, got {:?} ch/Hz",
            path.display(),
            (spec.channels, spec.sample_rate)
        ));
    }
    let mut out = Vec::new();
    match spec.sample_format {
        hound::SampleFormat::Int => {
            if spec.bits_per_sample == 0 || spec.bits_per_sample > 32 {
                return Err(anyhow!(
                    "{} has unsupported integer bit depth {}",
                    path.display(),
                    spec.bits_per_sample
                ));
            }
            let scale = (1i64 << (spec.bits_per_sample - 1)) as f32;
            for sample in reader.samples::<i32>() {
                out.push((sample? as f32) / scale);
            }
        }
        hound::SampleFormat::Float => {
            for sample in reader.samples::<f32>() {
                out.push(sample?);
            }
        }
    }
    Ok(out)
}

/// Write mono f32 samples as a 16-bit PCM wav at the model rate.
pub fn write_wav(path: &Path, samples: &[f32]) -> Result<()> {
    write_wav_rate(path, samples, SAMPLE_RATE as u32)
}

pub fn write_wav_rate(path: &Path, samples: &[f32], rate: u32) -> Result<()> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut writer = hound::WavWriter::create(path, spec)?;
    for &sample in samples {
        writer.write_sample(sample)?;
    }
    writer.finalize()?;
    Ok(())
}

fn loud_sample(audio: &[f32], seconds: f32, within_seconds: f32) -> Vec<f32> {
    let segment = &audio[..audio
        .len()
        .min((within_seconds * SAMPLE_RATE as f32) as usize)];
    let frame = 160usize;
    let frames = segment.len() / frame;
    let wanted_frames = (seconds * SAMPLE_RATE as f32) as usize / frame;
    if frames <= wanted_frames {
        return segment.to_vec();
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
    segment[begin..begin + (seconds * SAMPLE_RATE as f32) as usize].to_vec()
}

/// Fit an arbitrary recording to a single enrollment phrase: exact-length
/// input passes through; longer takes crop to their loudest 3-second window
/// so quiet padding never dilutes the conditioning.
pub fn fit_enrollment_sample(sample: &[f32]) -> Result<Vec<f32>> {
    if sample.len() < ENROLLMENT_SAMPLES {
        return Err(anyhow!("voice sample must be at least 3 seconds"));
    }
    if sample.len() == ENROLLMENT_SAMPLES {
        Ok(sample.to_vec())
    } else {
        Ok(loud_sample(sample, 3.0, 30.0)[..ENROLLMENT_SAMPLES].to_vec())
    }
}

/// Multi-phrase enrollment: the published conditioning mechanism runs each
/// phrase through the enroll graph on its own and concatenates the outputs
/// along time — measured in the upstream long-call harness at +5.3 dB median
/// background suppression for five phrases against one (32.3 to 37.6 dB,
/// x7-longcall). Pick up to five loud non-overlapping 3-second windows in
/// chronological order; fewer when the recording is short. The returned
/// buffer is always a whole number of ENROLLMENT_SAMPLES phrases.
pub fn fit_enrollment_phrases(sample: &[f32]) -> Result<Vec<f32>> {
    if sample.len() < ENROLLMENT_SAMPLES {
        return Err(anyhow!("voice sample must be at least 3 seconds"));
    }
    let available = sample.len() / ENROLLMENT_SAMPLES;
    let phrase_count = available.min(5);
    if phrase_count <= 1 {
        return fit_enrollment_sample(sample);
    }
    // Score each non-overlapping 3-second window by energy, keep the loudest
    // phrase_count of them in recording order so quiet stretches and the
    // inevitable trailing silence never dilute the conditioning.
    let mut scored: Vec<(usize, f32)> = (0..available)
        .map(|index| {
            let begin = index * ENROLLMENT_SAMPLES;
            let window = &sample[begin..begin + ENROLLMENT_SAMPLES];
            let energy = window.iter().map(|x| x * x).sum::<f32>();
            (index, energy)
        })
        .collect();
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let mut picked: Vec<usize> = scored[..phrase_count]
        .iter()
        .map(|(index, _)| *index)
        .collect();
    picked.sort_unstable();
    let mut out = Vec::with_capacity(phrase_count * ENROLLMENT_SAMPLES);
    for index in picked {
        let begin = index * ENROLLMENT_SAMPLES;
        out.extend_from_slice(&sample[begin..begin + ENROLLMENT_SAMPLES]);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_wavs_use_pcm_bit_depth_scaling() {
        for (bits, raw, expected) in [(8u16, 64i32, 0.5f32), (24, 4_194_304, 0.5)] {
            let path = std::env::temp_dir().join(format!("submarine-core-{bits}-bit-test.wav"));
            {
                let spec = hound::WavSpec {
                    channels: 1,
                    sample_rate: SAMPLE_RATE as u32,
                    bits_per_sample: bits,
                    sample_format: hound::SampleFormat::Int,
                };
                let mut writer = hound::WavWriter::create(&path, spec).unwrap();
                writer.write_sample(raw).unwrap();
                writer.finalize().unwrap();
            }
            let samples = read_wav(&path).unwrap();
            assert!((samples[0] - expected).abs() < 1e-6);
            let _ = std::fs::remove_file(path);
        }
    }
}
