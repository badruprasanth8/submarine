//! Output gain staging (first piece of voice enrichment, issue #10).
//!
//! The isolation model's output level drops sharply while interference is
//! active, which makes the user sound quiet on calls. `OutputGain` applies a
//! fixed boost with a soft limiter. A fixed boost is deliberate: adaptive
//! gain measured during validation pumped noise-only regions up by over 15 dB,
//! badly degrading noise attenuation, so enrichment beyond this needs a
//! speech-aware design rather than classic AGC.

/// Fixed output boost with soft limiting. Cheap per-sample arithmetic only;
/// used in the worker thread, never needed in audio callbacks.
pub struct OutputGain {
    gain: f32,
}

impl Default for OutputGain {
    fn default() -> Self {
        Self::new()
    }
}

impl OutputGain {
    pub fn new() -> Self {
        Self { gain: 2.0 }
    }

    /// Explicit starting gain. The 2.0 default compensates the level loss
    /// of full voiceprint isolation; the strength dial scales it down
    /// toward unity as the blend approaches the unattenuated dry path —
    /// otherwise denoise-only speech would sit inside the tanh limiter
    /// knee permanently.
    pub fn with_gain(gain: f32) -> Self {
        Self { gain }
    }

    /// Apply the boost in place with a tanh knee beyond 0.8 that asymptotes
    /// below full scale, so boosted speech cannot clip.
    pub fn apply(&mut self, frame: &mut [f32]) {
        for sample in frame.iter_mut() {
            let scaled = *sample * self.gain;
            *sample = if scaled.abs() > 0.8 {
                scaled.signum() * (0.8 + 0.19 * ((scaled.abs() - 0.8) / 0.2).tanh())
            } else {
                scaled
            };
        }
    }

    pub fn current_gain(&self) -> f32 {
        self.gain
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_output_is_boosted() {
        let mut gain = OutputGain::new();
        let mut frame = vec![0.01f32; 1600];
        gain.apply(&mut frame);
        assert!((frame[0] - 0.02).abs() < 1e-6);
    }

    #[test]
    fn peaks_are_soft_limited() {
        let mut gain = OutputGain::new();
        let mut frame = vec![0.5f32; 160];
        gain.apply(&mut frame);
        assert!(frame.iter().all(|s| s.abs() < 1.0));
    }

    #[test]
    fn small_signals_pass_through_unclipped() {
        let mut gain = OutputGain::new();
        let mut frame = vec![0.3f32; 160];
        gain.apply(&mut frame);
        assert!((frame[0] - 0.6).abs() < 1e-6);
    }
}
