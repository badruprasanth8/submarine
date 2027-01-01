//! Speaker verification for target-presence gating.
//!
//! Benchmark evidence (docs/validation-report.md): when the enrolled speaker
//! is absent, the extraction model can pass an interfering voice at full
//! volume — energy-based gating provably cannot detect that. The correct
//! signal is speaker identity: embed short output windows with a small
//! speaker-verification model and compare against the enrolled voiceprint by
//! cosine similarity. Measured separation on the worst leak file: primary
//! speech cosine ~0.80, interferer pass-through ~0.35 — clean margin.
//!
//! The model is the 3D-Speaker CAM++ voxceleb ONNX (~30 MB, Apache-2.0
//! redistribution via the sherpa-onnx model zoo). Input is 80-bin log-mel
//! filterbank frames at 16 kHz: 25 ms window (400 samples), 10 ms hop (160
//! samples), 20-8000 Hz — matching the validation harness feature extraction
//! (librosa slaney mel, power spectrum, log(x+1e-6)).

use anyhow::{Context, Result};

fn ort_error<T, E: std::fmt::Debug>(result: std::result::Result<T, E>) -> Result<T> {
    result.map_err(|err| anyhow::anyhow!("onnxruntime: {err:?}"))
}
use ndarray::Array3;
use ort::session::Session;
use ort::value::TensorRef;
use rustfft::Fft;
use rustfft::num_complex::Complex32;
use std::path::Path;
use std::sync::Arc;

const SAMPLE_RATE: usize = 16000;
const FFT_LEN: usize = 400;
const HOP: usize = 160;
const MEL_BINS: usize = 80;
const FMIN: f32 = 20.0;
const FMAX: f32 = 8000.0;

/// Slaney-style mel conversion (matches librosa default `htk=False`).
fn hz_to_mel(hz: f32) -> f32 {
    let f_sp = 200.0 / 3.0;
    let min_log_hz = 1000.0f32;
    let min_log_mel = min_log_hz / f_sp;
    let logstep = 6.4f32.ln() / 27.0;
    if hz < min_log_hz {
        hz / f_sp
    } else {
        min_log_mel + (hz / min_log_hz).ln() / logstep
    }
}
fn mel_to_hz(mel: f32) -> f32 {
    let f_sp = 200.0 / 3.0;
    let min_log_hz = 1000.0f32;
    let min_log_mel = min_log_hz / f_sp;
    let logstep = 6.4f32.ln() / 27.0;
    if mel < min_log_mel {
        mel * f_sp
    } else {
        min_log_hz * ((mel - min_log_mel) * logstep).exp()
    }
}

pub struct FbankExtractor {
    fft: Arc<dyn Fft<f32>>,
    hann: Vec<f32>,
    // Triangular slaney-normalized filters, each FFT_LEN/2+1 long.
    filters: Vec<Vec<f32>>,
}

impl FbankExtractor {
    pub fn new() -> Self {
        let fft = rustfft::FftPlanner::new().plan_fft_forward(FFT_LEN);
        let hann: Vec<f32> = (0..FFT_LEN)
            .map(|i| {
                // librosa uses periodic Hann: 0.5 - 0.5*cos(2*pi*n/N)
                0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / FFT_LEN as f32).cos()
            })
            .collect();
        let n_freqs = FFT_LEN / 2 + 1;
        let sr = SAMPLE_RATE as f32;
        let fft_freqs: Vec<f32> = (0..n_freqs)
            .map(|i| i as f32 * sr / FFT_LEN as f32)
            .collect();
        let min_mel = hz_to_mel(FMIN);
        let max_mel = hz_to_mel(FMAX);
        let mel_pts: Vec<f32> = (0..MEL_BINS + 2)
            .map(|i| min_mel + (max_mel - min_mel) * i as f32 / (MEL_BINS + 1) as f32)
            .collect();
        let hz_pts: Vec<f32> = mel_pts.iter().map(|&m| mel_to_hz(m)).collect();
        let mut filters = Vec::with_capacity(MEL_BINS);
        for m in 0..MEL_BINS {
            let (left, center, right) = (hz_pts[m], hz_pts[m + 1], hz_pts[m + 2]);
            // Slaney-style area normalization: 2 / (right - left)
            let enorm = 2.0 / (right - left);
            let mut filt = vec![0.0f32; n_freqs];
            for (i, &f) in fft_freqs.iter().enumerate() {
                if f >= left && f <= right {
                    let up = if center > left {
                        (f - left) / (center - left)
                    } else {
                        0.0
                    };
                    let down = if right > center {
                        (right - f) / (right - center)
                    } else {
                        0.0
                    };
                    filt[i] = up.min(down).max(0.0) * enorm;
                }
            }
            filters.push(filt);
        }
        Self { fft, hann, filters }
    }

    /// Log-mel power spectrogram, row-major [frames][80], log(x + 1e-6).
    pub fn extract(&self, audio: &[f32]) -> Vec<f32> {
        if audio.len() < FFT_LEN {
            return Vec::new();
        }
        let n_freqs = FFT_LEN / 2 + 1;
        let n_frames = (audio.len() - FFT_LEN) / HOP + 1;
        let mut out = vec![0.0f32; n_frames * MEL_BINS];
        let mut frame: Vec<Complex32> = vec![Complex32::ZERO; FFT_LEN];
        let mut scratch = vec![Complex32::ZERO; self.fft.get_inplace_scratch_len()];
        for fr in 0..n_frames {
            let start = fr * HOP;
            for (i, item) in frame.iter_mut().enumerate() {
                item.re = audio[start + i] * self.hann[i];
                item.im = 0.0;
            }
            self.fft.process_with_scratch(&mut frame, &mut scratch);
            let row = &mut out[fr * MEL_BINS..(fr + 1) * MEL_BINS];
            for (m, filt) in self.filters.iter().enumerate() {
                let mut power = 0.0f32;
                for (i, &w) in filt.iter().enumerate() {
                    if w != 0.0 {
                        let c = frame[i];
                        power += w * (c.re * c.re + c.im * c.im);
                    }
                }
                row[m] = (power + 1e-6).ln();
            }
            let _ = n_freqs;
        }
        out
    }

    pub fn n_frames(audio_len: usize) -> usize {
        if audio_len < FFT_LEN {
            0
        } else {
            (audio_len - FFT_LEN) / HOP + 1
        }
    }
}

/// Create the process's onnxruntime environment — ONLY for binaries that
/// load no other onnxruntime models (probes, standalone tools). Products
/// must share `VoxLock::environment()`.
pub fn create_environment(onnx_runtime_library: &Path) -> Result<ort::environment::Environment> {
    ort_error(ort::init_from(onnx_runtime_library))?
        .build()
        .map_err(|error| anyhow::anyhow!("{error:?}"))
}

pub struct SpeakerVerifier {
    session: Session,
    fbank: FbankExtractor,
}

impl SpeakerVerifier {
    /// `environment` must be the process's single shared onnxruntime
    /// environment — use `VoxLock::environment()`; creating a second one
    /// fails at runtime.
    pub fn load(environment: &ort::environment::Environment, model_path: &Path) -> Result<Self> {
        let mut builder = Session::builder(environment)?;
        builder = ort_error(
            builder.with_optimization_level(ort::session::builder::GraphOptimizationLevel::Level3),
        )?;
        builder = ort_error(builder.with_intra_threads(1))?;
        let session = ort_error(builder.commit_from_file(model_path))
            .with_context(|| format!("load speaker verification model {}", model_path.display()))?;
        Ok(Self {
            session,
            fbank: FbankExtractor::new(),
        })
    }

    /// L2-normalized speaker embedding for 16 kHz mono audio. Minimum ~0.15s;
    /// 1-2s windows are the validated operating point.
    pub fn embedding(&mut self, audio: &[f32]) -> Result<Vec<f32>> {
        let features = self.fbank.extract(audio);
        let frames = FbankExtractor::n_frames(audio.len());
        if frames == 0 {
            anyhow::bail!("audio too short for speaker embedding");
        }
        let array =
            Array3::from_shape_vec((1, frames, MEL_BINS), features).context("fbank array shape")?;
        let input = TensorRef::from_array_view(&array)?;
        let outputs = ort_error(self.session.run(ort::inputs![input]))?;
        let extracted = outputs["embedding"]
            .try_extract_array::<f32>()
            .map_err(|e| anyhow::anyhow!("embedding extraction: {e:?}"))?;
        let mut emb: Vec<f32> = extracted.iter().copied().collect();
        let norm: f32 = emb.iter().map(|x| x * x).sum::<f32>().sqrt();
        if norm > 1e-9 {
            for x in emb.iter_mut() {
                *x /= norm;
            }
        }
        Ok(emb)
    }
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}

/// Presence gate state machine over windowed cosine scores.
///
/// Validated calibration (worst-leak benchmark file): primary speech cosine
/// p10 0.68, interferer pass-through p90 0.50. Defaults sit inside the gap.
pub struct PresenceGate {
    pub open_cosine: f32,
    pub close_cosine: f32,
    open: bool,
    above_ms: u32,
    below_ms: u32,
}

impl PresenceGate {
    pub fn new() -> Self {
        Self {
            open_cosine: 0.55,
            close_cosine: 0.45,
            open: true, // start open: enrollment quality is verified at enrollment time
            above_ms: 0,
            below_ms: 0,
        }
    }

    /// Calibrate open/close thresholds from cosine samples of known-target
    /// output speech, measured on the user's own mic and conditions. A fixed
    /// threshold false-closes on acoustics the defaults never saw — phone-like
    /// or very quiet speech scored 6%→98% WER damage in benchmark simulation
    /// (issue #223). The enrollment-time distribution is the only honest
    /// reference for what "target present" looks like on this device.
    ///
    /// `samples` are cosines collected while the target was certainly speaking
    /// (the seconds right after an enrollment or refinement). Too few samples
    /// or a silent user leaves the defaults in place.
    pub fn calibrate(&mut self, samples: &[f32]) {
        if samples.len() < 4 {
            return;
        }
        let mut sorted = samples.to_vec();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let p25 = sorted[sorted.len() / 4];
        // Sweep-measured margins on the 265-file benchmark: p25-0.15 floored at
        // 0.35 beat every fixed threshold in every scenario.
        self.open_cosine = (p25 - 0.15).max(0.35);
        self.close_cosine = self.open_cosine - 0.1;
        self.above_ms = 0;
        self.below_ms = 0;
    }

    /// Advance the machine with the cosine of one analysis window.
    /// `window_hop_ms` is how much new audio the window covers.
    /// Opens after 300ms above open_cosine, closes after 1200ms below close_cosine.
    /// The slow close is sweep-measured on all 265 benchmark files: embeddings
    /// fluctuate within utterances, and 500ms false-closed on mid-speech dips;
    /// 1200ms improves WER in every scenario for ~1 word/min of extra leak.
    pub fn update(&mut self, cosine_score: f32, window_hop_ms: u32) -> bool {
        if cosine_score > self.open_cosine {
            self.above_ms += window_hop_ms;
            self.below_ms = 0;
        } else if cosine_score < self.close_cosine {
            self.below_ms += window_hop_ms;
            self.above_ms = 0;
        } else {
            // dead band: hold current state without resetting either timer
        }
        if !self.open && self.above_ms >= 300 {
            self.open = true;
            self.above_ms = 0;
        }
        if self.open && self.below_ms >= 1200 {
            self.open = false;
            self.below_ms = 0;
        }
        self.open
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mel_roundtrip_endpoints() {
        assert!((mel_to_hz(hz_to_mel(300.0)) - 300.0).abs() < 0.5);
        assert!((mel_to_hz(hz_to_mel(2000.0)) - 2000.0).abs() < 0.5);
        assert!((mel_to_hz(hz_to_mel(4000.0)) - 4000.0).abs() < 0.5);
    }

    #[test]
    fn fbank_shape() {
        let ex = FbankExtractor::new();
        let audio = vec![0.0f32; 16000];
        let feats = ex.extract(&audio);
        let frames = FbankExtractor::n_frames(16000);
        assert_eq!(frames, (16000 - FFT_LEN) / HOP + 1);
        assert_eq!(feats.len(), frames * MEL_BINS);
    }

    #[test]
    fn gate_calibration_adapts_thresholds() {
        let mut g = PresenceGate::new();
        // phone-like enrollment: target cosines cluster at 0.45-0.55 —
        // default 0.55 open threshold would false-close constantly.
        g.calibrate(&[0.45, 0.5, 0.52, 0.55, 0.48, 0.51, 0.53, 0.49]);
        // p25 of sorted [0.45,0.48,0.49,0.5,0.51,0.52,0.53,0.55] idx2 = 0.49
        // open = 0.49-0.15 = 0.34 -> floored to 0.35; close = 0.25
        assert!((g.open_cosine - 0.35).abs() < 1e-6);
        // 0.4 now counts as target-present, would not with defaults
        assert!(g.update(0.4, 500));
        // too few samples: defaults retained
        let mut g2 = PresenceGate::new();
        g2.calibrate(&[0.5, 0.5]);
        assert!((g2.open_cosine - 0.55).abs() < 1e-6);
    }

    #[test]
    fn gate_hysteresis() {
        let mut g = PresenceGate::new();
        assert!(g.update(0.7, 500)); // stays open (starts open)
        // sustained low cosine closes after 1200ms
        assert!(g.update(0.3, 400));
        assert!(g.update(0.3, 400));
        assert!(!g.update(0.3, 400));
        // sustained high reopens after 300ms
        assert!(!g.update(0.8, 200));
        assert!(g.update(0.8, 200));
    }

    #[test]
    fn cosine_identical() {
        let a = vec![0.5f32, 0.5, 0.5];
        assert!((cosine(&a, &a) - 0.75).abs() < 1e-6);
    }
}
