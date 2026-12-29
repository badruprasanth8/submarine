//! Voice enrichment chain: makes the isolated voice more intelligible and
//! natural without the pumping artifacts that adaptive processing caused in
//! noise-only regions (see `gain.rs` module docs for the measured failure).
//!
//! Chain order: high-pass → presence EQ → compressor. Every stage is a
//! small constant-coefficient biquad or envelope follower — no adaptation to
//! the noise floor, so noise-only regions receive exactly the same processing
//! as speech and cannot be pumped upward.
//!
//! CPU cost is a handful of multiply-accumulates per sample, negligible next
//! to neural inference.

use crate::SAMPLE_RATE;

/// RBJ biquad in Direct Form II transposed — numerically well-behaved for
/// f32 streaming audio.
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }

    /// Second-order Butterworth high-pass.
    fn high_pass(cutoff: f32, rate: f32) -> Self {
        let w = 2.0 * std::f32::consts::PI * cutoff / rate;
        let cosw = w.cos();
        let alpha = w.sin() / (2.0_f32.sqrt());
        let a0 = 1.0 + alpha;
        let b0 = ((1.0 + cosw) / 2.0) / a0;
        let b1 = (-(1.0 + cosw)) / a0;
        let b2 = b0;
        let a1 = (-2.0 * cosw) / a0;
        let a2 = (1.0 - alpha) / a0;
        Self {
            b0,
            b1,
            b2,
            a1,
            a2,
            z1: 0.0,
            z2: 0.0,
        }
    }

    /// Peaking EQ with gain in dB.
    fn peaking(center: f32, gain_db: f32, q: f32, rate: f32) -> Self {
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w = 2.0 * std::f32::consts::PI * center / rate;
        let alpha = w.sin() / (2.0 * q);
        let cosw = w.cos();
        let a0 = 1.0 + alpha / a;
        Self {
            b0: (1.0 + alpha * a) / a0,
            b1: (-2.0 * cosw) / a0,
            b2: (1.0 - alpha * a) / a0,
            a1: (-2.0 * cosw) / a0,
            a2: (1.0 - alpha / a) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }
}

/// Simple feed-forward compressor with independent attack/release smoothing
/// on the gain computer. Fixed coefficients: threshold −18 dBFS, ratio 3:1,
/// attack 5 ms, release 80 ms — speech-appropriate constants that do not
/// adapt to content, so noise regions cannot modulate the gain differently
/// from speech regions.
struct Compressor {
    envelope: f32,
    attack: f32,
    release: f32,
    threshold_db: f32,
    ratio: f32,
}

impl Compressor {
    fn new(rate: f32) -> Self {
        Self {
            envelope: 0.0,
            attack: (-1.0 / (0.005 * rate)).exp(),
            release: (-1.0 / (0.080 * rate)).exp(),
            threshold_db: -18.0,
            ratio: 3.0,
        }
    }

    fn process(&mut self, x: f32) -> f32 {
        let magnitude = x.abs();
        let coeff = if magnitude > self.envelope {
            self.attack
        } else {
            self.release
        };
        self.envelope = coeff * self.envelope + (1.0 - coeff) * magnitude;
        let level_db = 20.0 * self.envelope.max(1e-9).log10();
        if level_db <= self.threshold_db {
            return x;
        }
        let compressed = self.threshold_db + (level_db - self.threshold_db) / self.ratio;
        let gain = 10.0_f32.powf((compressed - level_db) / 20.0);
        x * gain
    }
}

/// The enrichment chain. Construct once per stream; `process` mutates frames
/// in place.
pub struct EnrichmentChain {
    high_pass: Biquad,
    presence: Biquad,
    compressor: Compressor,
    enabled: bool,
}

impl EnrichmentChain {
    /// 80 Hz high-pass removes rumble/handling noise the isolation model
    /// sometimes passes; +2 dB presence at 3 kHz restores intelligibility
    /// lost to model smoothing; the compressor evens out syllable dynamics.
    pub fn new() -> Self {
        let rate = SAMPLE_RATE as f32;
        Self {
            high_pass: Biquad::high_pass(80.0, rate),
            presence: Biquad::peaking(3_000.0, 2.0, 1.0, rate),
            compressor: Compressor::new(rate),
            enabled: true,
        }
    }

    /// SUBMARINE_ENRICH=off disables the chain for A/B testing — every block
    /// must be bypassable per the enrichment issue constraints.
    pub fn from_environment() -> Self {
        let mut chain = Self::new();
        if std::env::var("SUBMARINE_ENRICH").as_deref() == Ok("off") {
            chain.enabled = false;
        }
        chain
    }

    pub fn process(&mut self, frame: &mut [f32]) {
        if !self.enabled {
            return;
        }
        for sample in frame.iter_mut() {
            let mut x = self.high_pass.process(*sample);
            x = self.presence.process(x);
            x = self.compressor.process(x);
            *sample = x;
        }
    }
}

impl Default for EnrichmentChain {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn high_pass_removes_dc_offset() {
        let mut chain = EnrichmentChain::new();
        // DC input: after settling, output must decay toward zero.
        let mut frame = vec![0.5f32; SAMPLE_RATE as usize];
        chain.process(&mut frame);
        let tail_rms: f32 = (frame[frame.len() - 1600..]
            .iter()
            .map(|v| v * v)
            .sum::<f32>()
            / 1600.0)
            .sqrt();
        assert!(
            tail_rms < 0.05,
            "DC should be strongly attenuated, got rms {tail_rms}"
        );
    }

    #[test]
    fn compressor_reduces_loud_peaks() {
        let mut chain = EnrichmentChain::new();
        // Loud sustained tone well above threshold.
        let mut peaks = Vec::new();
        for _ in 0..40 {
            let mut frame: Vec<f32> = (0..320).map(|i| 0.8 * (i as f32 * 0.3).sin()).collect();
            chain.process(&mut frame);
            peaks.push(frame.iter().map(|v| v.abs()).fold(0.0f32, f32::max));
        }
        let late = peaks[peaks.len() - 1];
        // Input peaks at 0.8, well above the −18 dBFS threshold: steady-state
        // output must sit far below the uncompressed level.
        assert!(
            late < 0.45,
            "compressor should reduce loud peaks well below input 0.8, got {late}"
        );
    }

    #[test]
    fn bypass_leaves_samples_untouched() {
        let mut chain = EnrichmentChain::new();
        chain.enabled = false;
        let mut frame = vec![0.123f32; 100];
        chain.process(&mut frame);
        assert!(frame.iter().all(|&v| v == 0.123));
    }

    #[test]
    fn silence_produces_silence() {
        // Noise-only regions must not be pumped upward: zero input has to
        // stay exactly zero through the whole chain.
        let mut chain = EnrichmentChain::new();
        let mut frame = vec![0.0f32; 320];
        chain.process(&mut frame);
        assert!(frame.iter().all(|s| *s == 0.0));
    }

    #[test]
    fn high_pass_removes_dc() {
        // A constant DC offset is inaudible rumble: after the high-pass
        // settles, output must decay toward zero.
        let mut chain = EnrichmentChain::new();
        let mut frame = vec![0.5f32; SAMPLE_RATE as usize];
        chain.process(&mut frame);
        let tail_rms = (frame[frame.len() - 1600..]
            .iter()
            .map(|s| s * s)
            .sum::<f32>()
            / 1600.0)
            .sqrt();
        assert!(tail_rms < 0.01, "dc tail rms {tail_rms}");
    }

    #[test]
    fn loud_sine_is_compressed() {
        // A sustained loud tone must come out quieter than it went in once
        // the compressor envelope has engaged.
        let mut chain = EnrichmentChain::new();
        let mut peak = 0.0f32;
        let rate = SAMPLE_RATE as usize;
        for block in 0..20 {
            let mut frame: Vec<f32> = (0..320)
                .map(|i| {
                    0.9 * ((block * 320 + i) as f32 * 440.0 * 2.0 * std::f32::consts::PI
                        / rate as f32)
                        .sin()
                })
                .collect();
            chain.process(&mut frame);
            if block == 19 {
                peak = frame.iter().map(|s| s.abs()).fold(0.0, f32::max);
            }
        }
        assert!(peak < 0.9, "compressed peak {peak}");
    }

    #[test]
    fn disabled_chain_is_transparent() {
        let mut chain = EnrichmentChain::new();
        chain.enabled = false;
        let original: Vec<f32> = (0..320).map(|i| (i as f32) * 0.001).collect();
        let mut frame = original.clone();
        chain.process(&mut frame);
        assert_eq!(frame, original);
    }

    #[test]
    fn output_is_finite_for_extreme_input() {
        // Clipped/garbage input must never produce NaN or inf downstream.
        let mut chain = EnrichmentChain::new();
        let mut frame = vec![1.0f32; 320];
        frame[0] = 10.0;
        frame[1] = -10.0;
        chain.process(&mut frame);
        assert!(frame.iter().all(|s| s.is_finite()));
    }
}
