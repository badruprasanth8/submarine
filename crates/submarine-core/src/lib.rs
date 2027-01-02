//! Submarine core: the platform-independent audio processing library.
//!
//! Everything in this crate is pure Rust with no audio-device access —
//! sample-rate conversion, spectral noise suppression, voice enrichment,
//! neural voice isolation, and the hardware/runtime detection that picks
//! between them. The live engine (submarine-live) owns device I/O and
//! threading; this crate owns the math.
//!
//! Real-time rules: no allocation in per-sample paths, no inference in
//! audio callbacks — callers drive processing from a worker thread.

pub mod acceleration;
pub mod denoise;
pub mod enrich;
pub mod gain;
pub mod hardware;
#[cfg(feature = "neural-cleanup")]
pub mod neural_cleanup;
pub mod resample;
pub mod runtime;
pub mod speaker_verify;
pub mod vad;
pub mod voxlock;
pub mod wav;

/// The model's native sample rate — all neural inference happens at 16 kHz
/// regardless of the microphone's rate; resampling lives in resample.rs.
pub const SAMPLE_RATE: usize = 16_000;
/// STFT window size for the spectral processing stages.
pub const FFT_SIZE: usize = 512;
/// Leading zero-padding the streaming model contract requires before the
/// first inference — part of the VoxLock/REAL-TSE inference contract.
pub const STARTUP_PADDING: usize = 256;
/// Default STFT hop — half the FFT window, the standard 50% overlap.
pub const HOP_DEFAULT: usize = 256;
// The x7 network is trained with a scale-invariant loss and returns an
// inverted, approximately 2x-amplitude signal. This scale restores polarity and level.
/// Polarity/level correction applied to raw model output (see above).
pub const MODEL_OUTPUT_SCALE: f32 = -0.5;

pub use acceleration::{
    PerformanceProfile, RuntimePlan, RuntimeTier, recommend_runtime_plan,
    resolve_available_chunk_file, resolve_profile_plan,
};
pub use gain::OutputGain;
pub use hardware::{HardwareInfo, detect_hardware};
pub use resample::{FixedInputSincResampler, FixedOutputSincResampler, StreamingLinearResampler};
pub use vad::InputVad;
pub use voxlock::{InferenceStats, InferenceSummary, IsolationStream, VoxLock};
pub use wav::{
    ENROLLMENT_SAMPLES, fit_enrollment_phrases, fit_enrollment_sample, read_wav, write_wav,
    write_wav_rate,
};
