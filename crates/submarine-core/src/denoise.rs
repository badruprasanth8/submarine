//! Spectral noise suppression for the no-voice-filter mode.
//!
//! The x7 isolation model cannot run without an enrolled voice — it is a
//! target-speaker extractor, not a speaker-agnostic denoiser. The group
//! no-filter mode still owes the user noise removal (office hum, fan noise,
//! background chatter beds), so this module implements classical spectral
//! subtraction: short-time Fourier analysis, per-bin noise-floor tracking
//! by minima statistics, over-subtraction gain with a floor, and
//! overlap-add reconstruction.
//!
//! What it does well: stationary and slowly varying noise — exactly the
//! loud-office bed the product targets. What it cannot do: remove a nearby
//! competing talker (that is what voice enrollment is for). Musical-noise
//! artifacts are limited by the gain floor and the temporal smoothing of
//! the noise estimate.
//!
//! CPU cost: two 320-point FFTs per 10 ms hop — tens of microseconds on
//! anything remotely modern, negligible even for the Athlon legacy mode.

use rustfft::{Fft, num_complex::Complex32};
use std::collections::VecDeque;
use std::sync::Arc;

/// Noise minima window: about 1.5 s of hops.
const MINIMA_FRAMES: usize = 150;
/// Over-subtraction factor: classic spectral subtraction trades a little
/// speech distortion for much less residual noise.
const ALPHA: f32 = 6.0;
/// Gain floor: at most -20 dB of suppression. Limits musical noise and
/// keeps the voice bed natural.
const GAIN_FLOOR: f32 = 0.1;
/// Gain smoothing per hop: instant gain jumps cause musical noise.
const GAIN_SMOOTHING: f32 = 0.4;
/// Minimum statistics underestimate the mean noise magnitude; scale back up.
const BIAS_COMPENSATION: f32 = 2.0;
/// Hops of history required before suppression engages (~300 ms).
const MIN_HISTORY: usize = 30;

fn hann_sqrt(len: usize) -> Vec<f32> {
    (0..len)
        .map(|i| {
            let x = (i as f64 + 0.5) / len as f64;
            (std::f64::consts::PI * x).sin() as f32
        })
        .collect()
}

/// Streaming spectral noise suppressor. Feed contiguous audio in chunks of
/// any size with `process`; output is delayed by the pipeline latency.
pub struct SpectralNoiseSuppressor {
    forward: Arc<dyn Fft<f32>>,
    inverse: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    input_buffer: VecDeque<f32>,
    output_pending: VecDeque<f32>,
    ola: Vec<f32>,
    noise_history: Vec<VecDeque<f32>>,
    gains: Vec<f32>,
    spectrum: Vec<Complex32>,
    scratch: Vec<Complex32>,
    fft_size: usize,
    hop: usize,
    bins: usize,
    alpha: f32,
    gain_floor: f32,
    /// Test-only bypass: validates the windowing/OLA pipeline without the
    /// noise estimator engaged.
    bypass_gains: bool,
}

impl SpectralNoiseSuppressor {
    /// Constructs a suppressor for the given sample rate. The 20 ms
    /// window / 10 ms hop scale with the rate, so full-bandwidth passthrough
    /// keeps its high frequencies instead of being squeezed through 16 kHz.
    pub fn new(sample_rate: u32) -> Self {
        Self::tuned(sample_rate, ALPHA, GAIN_FLOOR)
    }

    /// Tuning-experiment constructor: measurement harnesses probe the
    /// aggressiveness trade-off curve without recompiling constants.
    /// Production uses `new`, which keeps the shipped defaults.
    pub fn tuned(sample_rate: u32, alpha: f32, gain_floor: f32) -> Self {
        let fft_size = (sample_rate as usize) / 50; // 20 ms
        let hop = fft_size / 2;
        let bins = fft_size / 2 + 1;
        let mut planner = rustfft::FftPlanner::new();
        let forward = planner.plan_fft_forward(fft_size);
        let inverse = planner.plan_fft_inverse(fft_size);
        let scratch_len = forward
            .get_inplace_scratch_len()
            .max(inverse.get_inplace_scratch_len());
        Self {
            forward,
            inverse,
            window: hann_sqrt(fft_size),
            input_buffer: VecDeque::new(),
            output_pending: VecDeque::new(),
            ola: vec![0.0; fft_size],
            noise_history: vec![VecDeque::new(); bins],
            gains: vec![1.0; bins],
            spectrum: vec![Complex32::ZERO; fft_size],
            scratch: vec![Complex32::ZERO; scratch_len],
            fft_size,
            hop,
            bins,
            alpha,
            gain_floor,
            bypass_gains: false,
        }
    }

    pub fn process(&mut self, input: &[f32], output: &mut Vec<f32>) {
        self.input_buffer.extend(input.iter().copied());
        while self.input_buffer.len() >= self.fft_size {
            let frame: Vec<f32> = self
                .input_buffer
                .iter()
                .take(self.fft_size)
                .copied()
                .collect();
            self.process_window(&frame);
            self.input_buffer.drain(..self.hop);
            for _ in 0..self.hop {
                if let Some(sample) = self.output_pending.pop_front() {
                    output.push(sample);
                }
            }
        }
    }

    fn process_window(&mut self, frame: &[f32]) {
        for (i, value) in self.spectrum.iter_mut().enumerate() {
            *value = Complex32::new(frame[i] * self.window[i], 0.0);
        }
        self.forward
            .process_with_scratch(&mut self.spectrum, &mut self.scratch);

        // Per-bin noise floor as the sliding minimum of recent magnitudes:
        // speech is sparse in time-frequency, so a bin's minimum over
        // ~1.5 s is dominated by the noise bed.
        let mut mags = vec![0.0f32; self.bins];
        // Noise floors from PAST frames only: including the current frame
        // would pin the floor at the current magnitude and suppress every
        // bin immediately regardless of content. Bias compensation corrects
        // the minimum statistic's underestimate of the mean noise level.
        let mut floors = vec![0.0f32; self.bins];
        let mut converged = vec![false; self.bins];
        for (bin, mag) in mags.iter_mut().enumerate() {
            *mag = self.spectrum[bin].norm();
            let history = &mut self.noise_history[bin];
            let minimum = history.iter().copied().fold(f32::INFINITY, f32::min);
            floors[bin] = minimum * BIAS_COMPENSATION;
            converged[bin] = history.len() >= MIN_HISTORY;
            history.push_back(*mag);
            if history.len() > MINIMA_FRAMES {
                history.pop_front();
            }
        }

        for bin in 0..self.bins {
            let mag = mags[bin];
            let subtraction = if converged[bin] && mag > 1e-10 {
                1.0 - self.alpha * floors[bin] / mag
            } else {
                1.0
            };
            let target = subtraction.clamp(self.gain_floor, 1.0);
            self.gains[bin] += GAIN_SMOOTHING * (target - self.gains[bin]);
            if !self.bypass_gains {
                self.spectrum[bin] *= self.gains[bin];
                // Mirror the gain onto the negative-frequency bins. The
                // condition 2*bin < N covers every positive-frequency bin
                // for odd transform sizes — bin < bins-1 would leave the
                // top bin's mirror unattenuated at e.g. 22050 Hz — while
                // still excluding DC and, for even sizes, the unmirrored
                // Nyquist bin.
                if bin > 0 && 2 * bin < self.fft_size {
                    self.spectrum[self.fft_size - bin] *= self.gains[bin];
                }
            }
        }

        self.inverse
            .process_with_scratch(&mut self.spectrum, &mut self.scratch);
        // rustfft's inverse is unnormalized (scales by N). The squared
        // sqrt-Hann windows sum to one across the 50% overlap, so the only
        // correction needed is the 1/N.
        for (i, value) in self.spectrum.iter().enumerate() {
            self.ola[i] += value.re * self.window[i] / self.fft_size as f32;
        }
        for i in 0..self.hop {
            self.output_pending.push_back(self.ola[i]);
        }
        self.ola.copy_within(self.hop.., 0);
        for value in self.ola.iter_mut().skip(self.fft_size - self.hop) {
            *value = 0.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SAMPLE_RATE;

    fn run(suppressor: &mut SpectralNoiseSuppressor, input: &[f32]) -> Vec<f32> {
        let mut output = Vec::new();
        for chunk in input.chunks(320) {
            suppressor.process(chunk, &mut output);
        }
        output
    }

    fn rms(samples: &[f32]) -> f32 {
        if samples.is_empty() {
            return 0.0;
        }
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    fn white_noise(seed: u32, len: usize, amplitude: f32) -> Vec<f32> {
        let mut state = seed;
        (0..len)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((state >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * amplitude
            })
            .collect()
    }

    #[test]
    fn reconstruction_is_close_to_transparent_without_noise() {
        // With the noise estimator bypassed, output must reconstruct the
        // input nearly exactly — this validates the window/COLA/
        // normalization arithmetic independent of gain behavior.
        let mut suppressor = SpectralNoiseSuppressor::new(SAMPLE_RATE as u32);
        suppressor.bypass_gains = true;
        let input: Vec<f32> = (0..3200)
            .map(|i| {
                0.5 * (i as f32 * 440.0 * 2.0 * std::f32::consts::PI / SAMPLE_RATE as f32).sin()
            })
            .collect();
        let output = run(&mut suppressor, &input);
        assert!(output.len() > 2000, "output len {}", output.len());
        // Compare output against input delayed by the pipeline latency.
        let start = 640usize; // skip the first hops' edge effects
        let mut error = 0.0f32;
        let mut energy = 0.0f32;
        for i in start..output.len().min(input.len()) {
            let expected = input[i];
            error += (output[i] - expected).powi(2);
            energy += expected.powi(2);
        }
        let ratio = (error / energy.max(1e-9)).sqrt();
        assert!(ratio < 0.1, "reconstruction error ratio {ratio}");
    }

    #[test]
    fn stationary_noise_is_attenuated() {
        let mut suppressor = SpectralNoiseSuppressor::new(SAMPLE_RATE as u32);
        let noise = white_noise(12345, SAMPLE_RATE * 5, 0.4);
        let output = run(&mut suppressor, &noise);
        let tail = &output[output.len().saturating_sub(SAMPLE_RATE * 2)..];
        let in_tail = &noise[noise.len() - SAMPLE_RATE * 2..];
        let reduction = 20.0 * (rms(in_tail) / rms(tail).max(1e-9)).log10();
        // Classical spectral subtraction on white noise measures ~9 dB here;
        // deeper suppression is what the neural isolation modes are for.
        // The gate exists to catch regression to a no-op, not to ratchet
        // aggressiveness — speech distortion is guarded by the
        // intermittent-tone test.
        assert!(reduction > 8.0, "noise reduction {reduction:.1} dB");
    }

    #[test]
    fn intermittent_tone_survives_stationary_noise() {
        // Speech is sparse in time-frequency: model it as a tone beeping
        // 100 ms on / 100 ms off. Sustained tones do NOT survive minima
        // statistics — by design, since sustained tones are exactly the
        // hum/whine the suppressor exists to remove.
        let mut suppressor = SpectralNoiseSuppressor::new(SAMPLE_RATE as u32);
        let noise = white_noise(999, SAMPLE_RATE * 8, 0.06);
        let mut input = noise;
        for i in SAMPLE_RATE * 2..SAMPLE_RATE * 8 {
            let phase = (i / 1600) % 2 == 0; // 100 ms on, 100 ms off
            if phase {
                input[i] += 0.4
                    * (i as f32 * 440.0 * 2.0 * std::f32::consts::PI / SAMPLE_RATE as f32).sin();
            }
        }
        let output = run(&mut suppressor, &input);
        assert!(output.iter().all(|s| s.is_finite()));
        // Level in tone-on segments of the last two seconds must remain
        // substantial relative to the tone amplitude.
        let tail = &output[output.len().saturating_sub(SAMPLE_RATE * 2)..];
        let mut on_peak = 0.0f32;
        for chunk in tail.chunks(160) {
            let rms = rms(chunk);
            if rms > on_peak {
                on_peak = rms;
            }
        }
        assert!(
            on_peak > 0.05,
            "tone-on rms {on_peak:.4} — suppression must not eat sparse signal"
        );
    }

    #[test]
    fn odd_rate_noise_is_attenuated_symmetrically() {
        // 22050 Hz produces an odd transform size (441): the mirror-bin
        // coverage bug this guards leaked the highest frequencies.
        let mut suppressor = SpectralNoiseSuppressor::new(22_050);
        let noise = white_noise(31337, 22_050 * 5, 0.4);
        let output = run(&mut suppressor, &noise);
        let tail = &output[output.len().saturating_sub(22_050 * 2)..];
        let in_tail = &noise[noise.len() - 22_050 * 2..];
        let reduction = 20.0 * (rms(in_tail) / rms(tail).max(1e-9)).log10();
        assert!(
            reduction > 8.0,
            "odd-rate noise reduction {reduction:.1} dB"
        );
    }

    #[test]
    fn silence_stays_silent() {
        let mut suppressor = SpectralNoiseSuppressor::new(SAMPLE_RATE as u32);
        let output = run(&mut suppressor, &vec![0.0f32; 3200]);
        assert!(output.iter().all(|s| s.abs() < 1e-6));
    }
}
