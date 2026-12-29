pub mod acceleration;
pub mod hardware;
pub mod resample;
pub mod voxlock;
pub mod wav;

pub const SAMPLE_RATE: usize = 16_000;
pub const FFT_SIZE: usize = 512;
pub const STARTUP_PADDING: usize = 256;
pub const HOP_DEFAULT: usize = 256;
pub const OUTPUT_GAIN: f32 = -0.5;

pub use acceleration::{
    RuntimePlan, RuntimeTier, recommend_runtime_plan, resolve_available_chunk_file,
};
pub use hardware::{HardwareInfo, detect_hardware};
pub use resample::{FixedInputSincResampler, FixedOutputSincResampler, StreamingLinearResampler};
pub use voxlock::{InferenceStats, InferenceSummary, IsolationStream, VoxLock};
pub use wav::{ENROLLMENT_SAMPLES, fit_enrollment_sample, read_wav, write_wav};
