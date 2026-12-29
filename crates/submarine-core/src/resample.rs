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
        self.correction_ppm = ppm.clamp(-1000.0, 1000.0);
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
}
