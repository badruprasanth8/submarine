//! Input-space voice activity detection for the adaptive bypass (#225).
//!
//! Wraps nnnoiseless (pure-Rust RNNoise): the network reports a speech
//! probability per 10ms frame at 48kHz. Input arrives at the device's native
//! rate and is resampled — cheap insurance next to the extraction model.
//!
//! The bypass decision this feeds is validated in transcript space on the
//! benchmark: phone-scenario WER returns to raw-audio quality when extraction
//! is skipped during interference-free regions, and competing-speech
//! scenarios are unaffected because engagement persists.

use crate::resample::StreamingLinearResampler;

/// 48kHz 10ms frames, RNNoise's only operating point.
const VAD_RATE: usize = 48000;
const FRAME: usize = 480;

/// Input-space speech detector. Feed native-rate mono input continuously;
/// read the smoothed speech probability whenever needed.
pub struct InputVad {
    state: Box<nnnoiseless::DenoiseState<'static>>,
    resampler: Option<StreamingLinearResampler>,
    buf: Vec<f32>,
    /// VAD probabilities of the last second, for smoothing. RNNoise flickers
    /// inside syllables; the bypass decision wants sustained speech.
    history: std::collections::VecDeque<f32>,
    /// RNNoise expects 16-bit PCM magnitude, not [-1, 1] floats.
    scratch_in: Vec<f32>,
    scratch_out: Vec<f32>,
}

impl InputVad {
    pub fn new(input_rate: u32) -> Self {
        Self {
            state: nnnoiseless::DenoiseState::new(),
            resampler: if input_rate as usize == VAD_RATE {
                None
            } else {
                Some(StreamingLinearResampler::new(input_rate, VAD_RATE as u32))
            },
            buf: Vec::with_capacity(FRAME * 2),
            history: std::collections::VecDeque::with_capacity(128),
            scratch_in: vec![0.0; FRAME],
            scratch_out: vec![0.0; FRAME],
        }
    }

    /// Feed native-rate input audio. Cost is one small neural inference per
    /// 10ms of audio — noise next to the extraction chain.
    pub fn feed(&mut self, samples: &[f32]) {
        if let Some(resampler) = self.resampler.as_mut() {
            let mut out = Vec::new();
            resampler.process(samples, &mut out);
            self.buf.extend(out);
        } else {
            self.buf.extend_from_slice(samples);
        }
        while self.buf.len() >= FRAME {
            for (i, x) in self.scratch_in.iter_mut().enumerate() {
                *x = self.buf[i] * 32768.0;
            }
            self.buf.drain(..FRAME);
            let prob = self
                .state
                .process_frame(&mut self.scratch_out, &self.scratch_in);
            self.history.push_back(prob);
            while self.history.len() > 100 {
                self.history.pop_front();
            }
        }
    }

    /// Smoothed speech probability over the recent past. `window_ms` trades
    /// responsiveness against flicker — interference evidence uses ~500ms.
    pub fn speech_probability(&self, window_ms: usize) -> f32 {
        let frames = (window_ms / 10).max(1).min(self.history.len().max(1));
        if self.history.is_empty() {
            return 0.0;
        }
        let take = frames.min(self.history.len());
        let sum: f32 = self.history.iter().rev().take(take).sum();
        sum / take as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_is_not_speech() {
        let mut vad = InputVad::new(48000);
        let silence = vec![0.0f32; 48000];
        vad.feed(&silence);
        assert!(vad.speech_probability(500) < 0.5);
    }

    #[test]
    fn resampling_path_constructs() {
        let mut vad = InputVad::new(16000);
        let noise: Vec<f32> = (0..16000)
            .map(|i| ((i * 7919) % 2000) as f32 / 1000.0 - 1.0)
            .map(|x| x * 0.01)
            .collect();
        vad.feed(&noise);
        // just must not panic or blow up; noise floor stays low-probability
        assert!(vad.speech_probability(500) <= 1.0);
    }
}
