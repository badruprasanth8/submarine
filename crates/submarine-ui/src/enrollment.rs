//! Voice enrollment recording and quality grading, plus the shared capture
//! abstraction the test panel reuses. Linux capture goes through parec
//! because cpal cannot see individual PulseAudio sources.

use crate::settings::{IsolationMode, private_config_dir};
use std::path::PathBuf;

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
/// Voice-active frame selection for enrollment saves. Measured motivation
/// (docs/office-babble.md, fullband probes): a speech-babble bed 10 dB
/// below the voice in the enrollment recording costs 11 dB of interferer
/// suppression — the embedding learns the bed as part of the target — but
/// selecting only voice-dominant frames recovers most of it (-6.1 dB back
/// to -11.9 dB in the measured experiment) because speech bursts are
/// locally voice-dominant even when the bed is constant. For clean
/// recordings nearly every speech frame passes anyway, so the selection
/// is a no-op where it is not needed and half a repair where it is.
///
/// Adaptive threshold: three times the noise-floor window RMS (~10 dB
/// above the bed). A constant bed defines the floor directly, speech
/// bursts rise far above it, and in a quiet room the near-zero floor
/// passes almost everything — a no-op exactly where no repair is needed.
/// Falls back to the full recording when too little voice-active audio
/// exists: a noisy full take still embeds better than a fragment.
pub(crate) fn select_voice_active_frames(samples: &[f32]) -> Vec<f32> {
    let window = 800; // 50 ms at 16 kHz — after resampling, always 16 kHz here
    if samples.len() < window * 20 {
        return samples.to_vec();
    }
    let frames: Vec<&[f32]> = samples
        .chunks(window)
        .filter(|c| c.len() == window)
        .collect();
    let energies: Vec<f32> = frames
        .iter()
        .map(|f| (f.iter().map(|s| s * s).sum::<f32>() / window as f32).sqrt())
        .collect();
    let mut sorted = energies.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let floor = sorted[sorted.len() / 10];
    let threshold = floor * 3.0;
    let mut out = Vec::new();
    for (frame, energy) in frames.iter().zip(energies.iter()) {
        if *energy > threshold {
            out.extend_from_slice(frame);
        }
    }
    // Need at least 3 seconds of voice-active audio — the embedding
    // conditioning phrase length — otherwise the selection was too
    // aggressive or the take too sparse, and the full recording embeds
    // better than a fragment.
    if out.len() < 3 * 16_000 {
        return samples.to_vec();
    }
    out
}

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
    if let Some(name) = device
        && name != "default"
        && !name.is_empty()
    {
        let dir = private_config_dir();
        let slot = dir.join(format!("enrollment_dev_{}.wav", device_key(name)));
        if slot.exists() {
            return slot;
        }
    }
    enrollment_path()
}

/// The continually refined auto-learned voiceprint for a device. Written by
/// the engine as it learns (never by recording), keyed per input device like
/// explicit enrollments — learning on the Bluetooth mic must not overwrite
/// what the wired mic taught it.
pub(crate) fn auto_enrollment_path_for(device: Option<&str>) -> PathBuf {
    let dir = private_config_dir();
    if let Some(name) = device
        && name != "default"
        && !name.is_empty()
    {
        return dir.join(format!("enrollment_auto_dev_{}.wav", device_key(name)));
    }
    dir.join("enrollment_auto.wav")
}

/// Where a new enrollment recording belongs: the device-specific slot when
/// recording through an explicitly selected device, the shared default
/// otherwise. Recording on a new mic never overwrites the enrollment made
/// on another — switching back restores the better match automatically.
pub(crate) fn enrollment_write_path(device: Option<&str>) -> PathBuf {
    if let Some(name) = device
        && name != "default"
        && !name.is_empty()
    {
        let dir = private_config_dir();
        return dir.join(format!("enrollment_dev_{}.wav", device_key(name)));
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

/// Noise-floor estimate of a recording: the 10th-percentile 20 ms-window
/// RMS in dBFS. Speech recorded in a quiet room has near-silent pauses, so
/// its floor sits far below -50 dB; a constant loud bed (office babble, fan,
/// traffic) fills every pause and lifts the floor. Above -35 dB there is no
/// quiet moment anywhere in the take — the embedding learns noise as part of
/// the voice and isolation measurably weakens, so the UI warns at save time. The -40 dB threshold sits below the measured floor of the validated loud-office mixture (-36.7 dB) and above the -50 dB-or-deeper floor of normal room tone.
pub(crate) fn enrollment_noise_floor_db(samples: &[f32], source_rate: usize) -> f32 {
    if samples.is_empty() || source_rate == 0 {
        return -100.0;
    }
    let window = source_rate / 50;
    let mut windows: Vec<f32> = samples
        .chunks(window.max(1))
        .filter(|chunk| !chunk.is_empty())
        .map(|chunk| {
            let mean_sq: f32 = chunk.iter().map(|s| s * s).sum::<f32>() / chunk.len() as f32;
            mean_sq.sqrt()
        })
        .collect();
    if windows.is_empty() {
        return -100.0;
    }
    windows.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p10 = windows[windows.len() / 10].max(1e-9);
    20.0 * p10.log10()
}

/// Voice-to-room ratio in dB: how far speech moments (90th-percentile
/// window level) sit above the noise bed (10th-percentile floor). This is
/// the single quantity that decides whether the extraction can work at
/// all: the pipeline isolates voices, but only when the voice is louder
/// than the room at the microphone. Measured anchors from the fullband
/// listening pass (docs/office-babble.md): a quiet room yields 40+ dB,
/// voice-over-office-bed at working levels 25+ dB, and a bed nearly as
/// loud as the voice collapses toward 10 dB — exactly where extraction
/// fails. Below 15 dB the recording cannot teach the model a clean
/// voiceprint and the live chain has too little to work with, so the UI
/// pushes the one fix that always works: microphone closer to the mouth.
pub(crate) fn enrollment_voice_to_room_db(samples: &[f32], source_rate: usize) -> f32 {
    if samples.is_empty() || source_rate == 0 {
        return 100.0;
    }
    let window = source_rate / 50;
    let mut windows: Vec<f32> = samples
        .chunks(window.max(1))
        .filter(|chunk| !chunk.is_empty())
        .map(|chunk| {
            let mean_sq: f32 = chunk.iter().map(|s| s * s).sum::<f32>() / chunk.len() as f32;
            mean_sq.sqrt()
        })
        .collect();
    if windows.len() < 10 {
        return 100.0;
    }
    windows.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p10 = windows[windows.len() / 10].max(1e-9);
    let p90 = windows[windows.len() * 9 / 10].max(1e-9);
    20.0 * (p90 / p10).log10()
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
pub(crate) fn enrollment_argument(mode: IsolationMode, device: Option<&str>) -> PathBuf {
    match mode {
        IsolationMode::Individual => {
            let path = enrollment_path_for(device);
            // Enrollment-free fallback: with no voiceprint on disk the
            // engine runs in "auto" mode — denoise from the first frame
            // while it learns the dominant voice live and hot-installs
            // isolation. Explicit enrollment still wins when present:
            // measured interferer rejection is far stronger for a clean
            // enrollment (docs/auto-enrollment.md).
            if path.exists() {
                path
            } else {
                // "auto" covers both cold start and continuity: when a
                // voiceprint the engine auto-learned on this device in an
                // earlier session exists at auto_enrollment_path_for(), the
                // engine itself loads it as the starting conditioning and
                // keeps refining it — learning compounds across restarts.
                PathBuf::from("auto")
            }
        }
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
    if let Ok(explicit) = std::env::var("MODEL_DIR")
        && !explicit.is_empty()
    {
        return !PathBuf::from(explicit).join("enroll_fp16.onnx").exists();
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
        && dir.join("models/svd-7.49m/enroll.onnx").exists()
    {
        return false;
    }
    !PathBuf::from("models/svd-7.49m/enroll.onnx").exists()
}

// ---- enrollment recording ----

#[cfg(test)]
mod tests {
    use super::enrollment_noise_floor_db;

    #[test]
    fn continuous_noise_lifts_the_floor() {
        // Constant babble-like bed at -25 dBFS: no quiet moment anywhere.
        let amp = 10f32.powf(-25.0 / 20.0);
        let samples: Vec<f32> = (0..16_000 * 5)
            .map(|i| amp * if i % 2 == 0 { 0.9 } else { -0.9 })
            .collect();
        let floor = enrollment_noise_floor_db(&samples, 16_000);
        assert!(
            floor > -30.0,
            "noise bed floor {floor:.1} dB should be loud"
        );
    }

    #[test]
    fn speech_with_pauses_keeps_the_floor_low() {
        // Loud bursts separated by true silence: the quiet pause windows
        // dominate the 10th percentile and the floor stays deep.
        let mut samples = vec![0.0f32; 16_000 * 5];
        for burst in 0..4 {
            let begin = 16_000 + burst * 800;
            for i in 0..400 {
                samples[begin + i] = 0.3 * if i % 2 == 0 { 1.0 } else { -1.0 };
            }
        }
        let floor = enrollment_noise_floor_db(&samples, 16_000);
        assert!(
            floor < -80.0,
            "paused speech floor {floor:.1} dB should be near silence"
        );
    }

    use super::enrollment_voice_to_room_db;

    fn speech_bursts_over_bed(bed_amp: f32, voice_amp: f32) -> Vec<f32> {
        // Eight seconds: continuous noise bed plus loud speech bursts half
        // the time — the shape of talking in a room. Needs 3+ seconds of
        // voice content or the sparse-selection fallback legitimately keeps
        // everything, which is what this helper exists to test against.
        let mut samples = vec![0.0f32; 16_000 * 8];
        for (i, sample) in samples.iter_mut().enumerate() {
            let bed = bed_amp * if i % 2 == 0 { 0.7 } else { -0.7 };
            let voice = if (i / 4000) % 2 == 0 {
                voice_amp * if i % 2 == 0 { 0.9 } else { -0.9 }
            } else {
                0.0
            };
            *sample = bed + voice;
        }
        samples
    }

    #[test]
    fn close_mic_in_loud_room_keeps_ratio_high() {
        // Voice at -14 dBFS over a bed at -34 dBFS: the loud office with a
        // headset mic near the mouth. Extraction works here.
        let samples = speech_bursts_over_bed(0.02, 0.2);
        let ratio = enrollment_voice_to_room_db(&samples, 16_000);
        assert!(ratio > 15.0, "close-mic ratio {ratio:.1} dB should pass");
    }

    #[test]
    fn room_as_loud_as_voice_collapses_the_ratio() {
        // Voice at -20 dBFS over a bed at -22 dBFS: the measured failure
        // mode — the room competing at the voice's own level.
        let samples = speech_bursts_over_bed(0.08, 0.1);
        let ratio = enrollment_voice_to_room_db(&samples, 16_000);
        assert!(
            ratio < 15.0,
            "competing-room ratio {ratio:.1} dB should trigger guidance"
        );
    }

    #[test]
    fn quiet_room_has_wide_margin() {
        let samples = speech_bursts_over_bed(0.0005, 0.2);
        let ratio = enrollment_voice_to_room_db(&samples, 16_000);
        assert!(ratio > 30.0, "quiet-room ratio {ratio:.1} dB");
    }

    use super::select_voice_active_frames;

    #[test]
    fn selection_drops_constant_bed_pauses() {
        // Speech bursts over a constant bed: the pause windows carry only
        // the bed, and selection should remove most of them.
        let samples = speech_bursts_over_bed(0.02, 0.2);
        let selected = select_voice_active_frames(&samples);
        assert!(
            selected.len() < samples.len(),
            "selection should drop pause frames: {} vs {}",
            selected.len(),
            samples.len()
        );
        // But keeps multiple seconds of the voice-active content.
        assert!(
            selected.len() >= 3 * 16_000,
            "kept {} samples — voice content must survive",
            selected.len()
        );
    }

    #[test]
    fn selection_passes_continuous_speech_unchanged_enough() {
        // Continuous loud speech with no pauses: every window is
        // voice-active in spirit, and even where percentile thresholding
        // drops the quietest speech windows, several seconds remain.
        let samples: Vec<f32> = (0..16_000 * 8)
            .map(|i| 0.2 * ((i as f32 * 0.1).sin()) * if (i / 800) % 3 == 0 { 0.6 } else { 1.0 })
            .collect();
        let selected = select_voice_active_frames(&samples);
        assert!(
            selected.len() >= 3 * 16_000,
            "continuous speech kept only {} samples",
            selected.len()
        );
    }

    #[test]
    fn selection_falls_back_when_too_sparse() {
        // Almost entirely silence with a single short burst: the selection
        // would produce a fragment, so the full recording must come back.
        let mut samples = vec![0.001f32; 16_000 * 5];
        for i in 0..800 {
            samples[16_000 + i] = 0.2 * if i % 2 == 0 { 1.0 } else { -1.0 };
        }
        let selected = select_voice_active_frames(&samples);
        assert_eq!(
            selected.len(),
            samples.len(),
            "sparse take must fall back to the full recording"
        );
    }
}

/// Persisted quality metrics for an enrollment recording, written at save
/// time. The saved wav is voice-selected frames only, so the honest
/// noise measurements must be captured from the raw recording before
/// selection — the sidecar is the only place they survive.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct EnrollmentQuality {
    pub(crate) noise_floor_db: f32,
    pub(crate) voice_to_room_db: f32,
    pub(crate) voice_seconds: f32,
}

pub(crate) fn quality_sidecar_path(enrollment_path: &std::path::Path) -> std::path::PathBuf {
    enrollment_path.with_extension("quality.json")
}

pub(crate) fn write_quality_sidecar(
    enrollment_path: &std::path::Path,
    quality: &EnrollmentQuality,
) {
    if let Ok(json) = serde_json::to_string(quality) {
        let _ = std::fs::write(quality_sidecar_path(enrollment_path), json);
    }
}

pub(crate) fn read_quality_sidecar(enrollment_path: &std::path::Path) -> Option<EnrollmentQuality> {
    let text = std::fs::read_to_string(quality_sidecar_path(enrollment_path)).ok()?;
    serde_json::from_str(&text).ok()
}

/// The protection-score grammar: one word a non-technical user can act on.
/// Thresholds are the measured ones — noise floor above -40 dB or a voice
/// ratio under 15 dB is where interferer rejection measurably collapses
/// (docs/office-babble.md); the fair band is the approach to it.
pub(crate) fn quality_grade(quality: &EnrollmentQuality) -> &'static str {
    let weak = quality.noise_floor_db > -40.0 || quality.voice_to_room_db < 15.0;
    let fair = quality.noise_floor_db > -50.0 || quality.voice_to_room_db < 20.0;
    if weak {
        "weak"
    } else if fair {
        "fair"
    } else {
        "strong"
    }
}

/// Phonetically balanced reading script shown during enrollment recording.
/// Adapted from the classic Harvard sentences — wide phoneme coverage in
/// ~15 seconds at a natural reading pace, so the voiceprint learns the
/// user's full sound range rather than the narrow band of whatever they
/// improvise. Reading is guidance, not a requirement: natural speech works.
pub const ENROLLMENT_SCRIPT: &str = "The birch canoe slid on the smooth planks. \
Glue the sheet to the dark blue background. \
It's easy to tell the depth of a well. \
Rice is often served in round bowls. \
The juice of lemons makes fine punch.";
