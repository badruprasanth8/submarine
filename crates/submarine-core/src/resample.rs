//! Streaming sample-rate conversion via windowed-sinc interpolation.
//!
//! Audio devices rarely run at the model's 16 kHz; these resamplers convert
//! mic input down and engine output back up while carrying fractional-delay
//! state across chunks so no discontinuities appear at chunk boundaries.
//! Measured cost is about 0.05 ms per 40 ms frame per direction — cheap
//! enough that even the Low profile never drops them.

use anyhow::{Result, anyhow};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{
    Adjustable, Async, FixedAsync, Resampler, SincInterpolationParameters, Slip, WindowFunction,
};
use std::collections::VecDeque;

/// Continuous streaming linear resampler.
///
/// This is intentionally small and dependency-free for the first live prototype.
/// It is not the final high-quality polyphase resampler.
pub struct StreamingLinearResampler {
    input_rate: u32,
    output_rate: u32,
    base_step: f64,
    correction_ppm: f64,
    position: f64,
    pending: VecDeque<f32>,
}

impl StreamingLinearResampler {
    pub fn new(input_rate: u32, output_rate: u32) -> Self {
        Self {
            input_rate,
            output_rate,
            base_step: input_rate as f64 / output_rate as f64,
            correction_ppm: 0.0,
            position: 0.0,
            pending: VecDeque::new(),
        }
    }

    pub fn input_rate(&self) -> u32 {
        self.input_rate
    }

    pub fn output_rate(&self) -> u32 {
        self.output_rate
    }

    /// Positive correction consumes input faster and therefore produces fewer
    /// output samples; negative correction does the opposite.
    pub fn set_correction_ppm(&mut self, ppm: f64) {
        self.correction_ppm = ppm.clamp(-5000.0, 5000.0);
    }

    pub fn process(&mut self, input: &[f32], output: &mut Vec<f32>) {
        if input.is_empty() {
            return;
        }
        if self.input_rate == self.output_rate && self.correction_ppm.abs() < f64::EPSILON {
            if !self.pending.is_empty() {
                output.extend(self.pending.drain(..));
            }
            output.extend_from_slice(input);
            return;
        }

        self.pending.extend(input.iter().copied());
        let step = self.base_step * (1.0 + self.correction_ppm * 1e-6);
        loop {
            let index = self.position.floor();
            let index = index as usize;
            if index + 1 >= self.pending.len() {
                break;
            }
            let fraction = (self.position - index as f64) as f32;
            let first = self.pending[index];
            let second = self.pending[index + 1];
            output.push(first + (second - first) * fraction);
            self.position += step;
        }

        let removable = self.position.floor() as isize - 1;
        if removable > 0 {
            let removable = (removable as usize).min(self.pending.len().saturating_sub(1));
            self.pending.drain(..removable);
            self.position -= removable as f64;
        }
    }
}

fn sinc_parameters() -> SincInterpolationParameters {
    SincInterpolationParameters::new(64, WindowFunction::BlackmanHarris2)
}

/// Streaming resampler that accepts variable-size input chunks and produces
/// fixed-size output frames internally. Used for device-input conversion.
pub struct FixedOutputSincResampler {
    resampler: Box<dyn Adjustable<f32>>,
    base_ratio: f64,
    correction_ppm: f64,
    pending: Vec<f32>,
    input_scratch: Vec<f32>,
    output_scratch: Vec<f32>,
}

impl FixedOutputSincResampler {
    pub fn new(input_rate: u32, output_rate: u32, output_chunk: usize) -> Result<Self> {
        let base_ratio = output_rate as f64 / input_rate as f64;
        let resampler: Box<dyn Adjustable<f32>> = if input_rate == output_rate {
            Box::new(Slip::<f32>::new(output_chunk, 1, FixedAsync::Output)?)
        } else {
            Box::new(Async::<f32>::new_sinc(
                base_ratio,
                1.02,
                &sinc_parameters(),
                output_chunk,
                1,
                FixedAsync::Output,
            )?)
        };
        let output_scratch = vec![0.0; resampler.output_frames_max()];
        Ok(Self {
            resampler,
            base_ratio,
            correction_ppm: 0.0,
            pending: Vec::new(),
            input_scratch: Vec::new(),
            output_scratch,
        })
    }

    /// Positive correction consumes input faster and therefore produces fewer
    /// output samples; negative correction does the opposite.
    pub fn set_correction_ppm(&mut self, ppm: f64) {
        let ppm = ppm.clamp(-5000.0, 5000.0);
        if (ppm - self.correction_ppm).abs() < 0.01 {
            return;
        }
        self.correction_ppm = ppm;
        let ratio = self.base_ratio * (1.0 - ppm * 1e-6);
        let _ = self.resampler.set_resample_ratio(ratio, true);
    }

    pub fn process(&mut self, input: &[f32], output: &mut Vec<f32>) -> Result<()> {
        let resampler = &mut self.resampler;
        self.pending.extend_from_slice(input);
        while self.pending.len() >= resampler.input_frames_next() {
            let needed = resampler.input_frames_next();
            self.input_scratch.clear();
            self.input_scratch.extend(self.pending.drain(..needed));
            let out_frames = resampler.output_frames_max();
            if self.output_scratch.len() < out_frames {
                self.output_scratch.resize(out_frames, 0.0);
            }
            let input_adapter = InterleavedSlice::new(&self.input_scratch, 1, needed)?;
            let mut output_adapter =
                InterleavedSlice::new_mut(&mut self.output_scratch, 1, out_frames)?;
            let (_, written) =
                resampler.process_into_buffer(&input_adapter, &mut output_adapter, None)?;
            output.extend_from_slice(&self.output_scratch[..written]);
        }
        Ok(())
    }
}

/// Streaming resampler that accepts fixed-size input frames and produces a
/// variable number of output frames. Used for model-output conversion and
/// clock-drift correction.
pub struct FixedInputSincResampler {
    resampler: Option<Async<f32>>,
    base_ratio: f64,
    correction_ppm: f64,
    output_scratch: Vec<f32>,
}

impl FixedInputSincResampler {
    pub fn new(input_rate: u32, output_rate: u32, input_chunk: usize) -> Result<Self> {
        let base_ratio = output_rate as f64 / input_rate as f64;
        if input_rate == output_rate {
            return Ok(Self {
                resampler: None,
                base_ratio,
                correction_ppm: 0.0,
                output_scratch: Vec::new(),
            });
        }
        let resampler = Async::<f32>::new_sinc(
            base_ratio,
            1.02,
            &sinc_parameters(),
            input_chunk,
            1,
            FixedAsync::Input,
        )?;
        let output_scratch = vec![0.0; resampler.output_frames_max()];
        Ok(Self {
            resampler: Some(resampler),
            base_ratio,
            correction_ppm: 0.0,
            output_scratch,
        })
    }

    /// Positive correction consumes input faster and therefore produces fewer
    /// output samples; negative correction does the opposite.
    pub fn set_correction_ppm(&mut self, ppm: f64) {
        let ppm = ppm.clamp(-5000.0, 5000.0);
        if (ppm - self.correction_ppm).abs() < 0.01 {
            return;
        }
        self.correction_ppm = ppm;
        if let Some(resampler) = self.resampler.as_mut() {
            let ratio = self.base_ratio * (1.0 - ppm * 1e-6);
            let _ = resampler.set_resample_ratio(ratio, true);
        }
    }

    pub fn process(&mut self, input: &[f32], output: &mut Vec<f32>) -> Result<()> {
        let Some(resampler) = self.resampler.as_mut() else {
            output.extend_from_slice(input);
            return Ok(());
        };
        let needed = resampler.input_frames_next();
        if input.len() != needed {
            return Err(anyhow!(
                "fixed-input resampler expected {needed} samples, got {}",
                input.len()
            ));
        }
        let out_frames = resampler.output_frames_max();
        if self.output_scratch.len() < out_frames {
            self.output_scratch.resize(out_frames, 0.0);
        }
        let input_adapter = InterleavedSlice::new(input, 1, needed)?;
        let mut output_adapter =
            InterleavedSlice::new_mut(&mut self.output_scratch, 1, out_frames)?;
        let (_, written) =
            resampler.process_into_buffer(&input_adapter, &mut output_adapter, None)?;
        output.extend_from_slice(&self.output_scratch[..written]);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_approximate_stream_duration() {
        let mut resampler = StreamingLinearResampler::new(16_000, 48_000);
        let mut output = Vec::new();
        for _ in 0..10 {
            let input = vec![0.25f32; 320];
            resampler.process(&input, &mut output);
        }
        let expected = 10.0 * 320.0 * 48_000.0 / 16_000.0;
        let error = (output.len() as f64 - expected).abs();
        assert!(error <= 3.0, "len={} expected={expected}", output.len());
    }

    #[test]
    fn identity_rate_passes_samples_through() {
        let mut resampler = StreamingLinearResampler::new(16_000, 16_000);
        let input = [0.1, -0.2, 0.3];
        let mut output = Vec::new();
        resampler.process(&input, &mut output);
        assert_eq!(output, input);
    }

    #[test]
    fn high_rate_input_does_not_overdrain_pending_samples() {
        let mut resampler = StreamingLinearResampler::new(96_000, 16_000);
        let input = vec![0.25f32; 2048];
        let mut output = Vec::new();
        resampler.process(&input, &mut output);
        assert!(output.len() > 300);
    }

    #[test]
    fn sinc_output_resampler_preserves_stream_rate() {
        let mut resampler = FixedInputSincResampler::new(16_000, 48_000, 320).unwrap();
        let input = vec![0.25f32; 320];
        let mut output = Vec::new();
        for _ in 0..20 {
            resampler.process(&input, &mut output).unwrap();
        }
        let error = (output.len() as isize - 20 * 960).abs();
        assert!(error <= 20, "len={}", output.len());
    }

    #[test]
    fn sinc_input_resampler_preserves_stream_rate() {
        let mut resampler = FixedOutputSincResampler::new(48_000, 16_000, 320).unwrap();
        let input = vec![0.25f32; 960];
        let mut output = Vec::new();
        for _ in 0..20 {
            resampler.process(&input, &mut output).unwrap();
        }
        assert!(
            output.len() >= 19 * 320 && output.len() <= 20 * 320,
            "len={}",
            output.len()
        );
    }

    #[test]
    fn small_output_chunks_do_not_wait_for_a_full_inference_frame() {
        let mut resampler = FixedOutputSincResampler::new(16_000, 48_000, 240).unwrap();
        let input = vec![0.25f32; 256];
        let mut output = Vec::new();
        resampler.process(&input, &mut output).unwrap();
        assert!(
            output.len() >= 240,
            "expected first small output block, got {}",
            output.len()
        );
    }

    #[test]
    fn identity_rate_output_still_applies_drift_correction() {
        let input = vec![0.25f32; 320];
        let mut neutral = FixedOutputSincResampler::new(16_000, 16_000, 320).unwrap();
        let mut faster = FixedOutputSincResampler::new(16_000, 16_000, 320).unwrap();
        faster.set_correction_ppm(1000.0);
        let mut neutral_out = Vec::new();
        let mut faster_out = Vec::new();
        for _ in 0..200 {
            neutral.process(&input, &mut neutral_out).unwrap();
            faster.process(&input, &mut faster_out).unwrap();
        }
        assert!(
            faster_out.len() < neutral_out.len(),
            "neutral={} faster={}",
            neutral_out.len(),
            faster_out.len()
        );
    }

    #[test]
    fn sinc_correction_changes_output_rate_in_expected_direction() {
        let input = vec![0.25f32; 320];
        let mut neutral = FixedInputSincResampler::new(16_000, 48_000, 320).unwrap();
        let mut faster = FixedInputSincResampler::new(16_000, 48_000, 320).unwrap();
        let mut slower = FixedInputSincResampler::new(16_000, 48_000, 320).unwrap();
        faster.set_correction_ppm(1000.0);
        slower.set_correction_ppm(-1000.0);
        let mut neutral_out = Vec::new();
        let mut faster_out = Vec::new();
        let mut slower_out = Vec::new();
        for _ in 0..40 {
            neutral.process(&input, &mut neutral_out).unwrap();
            faster.process(&input, &mut faster_out).unwrap();
            slower.process(&input, &mut slower_out).unwrap();
        }
        assert!(faster_out.len() < neutral_out.len());
        assert!(slower_out.len() > neutral_out.len());
    }

    #[test]
    fn same_rate_linear_is_passthrough() {
        let mut resampler = StreamingLinearResampler::new(16_000, 16_000);
        let input: Vec<f32> = (0..100).map(|i| i as f32 * 0.01).collect();
        let mut output = Vec::new();
        resampler.process(&input, &mut output);
        assert_eq!(output, input);
    }

    #[test]
    fn downsample_ratio_is_correct() {
        // 48 kHz -> 16 kHz over many small chunks must produce almost
        // exactly one third as many samples — drift here would break the
        // engine's real-time pacing.
        let mut resampler = StreamingLinearResampler::new(48_000, 16_000);
        let mut total_out = 0usize;
        let mut total_in = 0usize;
        for _ in 0..100 {
            let input = vec![0.1f32; 480];
            total_in += input.len();
            let mut output = Vec::new();
            resampler.process(&input, &mut output);
            total_out += output.len();
        }
        let ratio = total_out as f64 / total_in as f64;
        assert!((ratio - 1.0 / 3.0).abs() < 0.01, "ratio {ratio}");
    }

    #[test]
    fn correction_is_clamped() {
        let mut resampler = StreamingLinearResampler::new(48_000, 16_000);
        resampler.set_correction_ppm(999_999.0);
        // Clamped at +5000 ppm: still consumes input faster than base.
        let input = vec![0.1f32; 4800];
        let mut output = Vec::new();
        resampler.process(&input, &mut output);
        // Must not panic, explode, or produce absurd sample counts.
        assert!(output.len() < 4800, "len {}", output.len());
    }

    #[test]
    fn sine_survives_resampling_continuously() {
        // Feeding a sine in small chunks must yield finite output with
        // roughly the input amplitude — no amplitude collapse or NaN.
        let mut resampler = StreamingLinearResampler::new(44_100, 16_000);
        let mut all = Vec::new();
        for chunk in 0..50 {
            let input: Vec<f32> = (0..441)
                .map(|i| {
                    ((chunk * 441 + i) as f32 * 200.0 * 2.0 * std::f32::consts::PI / 44_100.0).sin()
                })
                .collect();
            resampler.process(&input, &mut all);
        }
        assert!(all.iter().all(|s| s.is_finite()));
        let peak = all.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        assert!(peak > 0.5, "peak {peak}");
    }
}
