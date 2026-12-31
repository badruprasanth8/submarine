//! Neural cleanup stage: DeepFilterNet (MIT/Apache-2.0, Rikorose/DeepFilterNet)
//! running the low-latency DeepFilterNet3 model through its official Rust
//! runtime as the second stage after voiceprint extraction. Extraction
//! removes competing voices by speaker identity; this stage mops up the
//! residual non-stationary leak that classical postfilters cannot reach.
//!
//! The model is strictly 48 kHz / 480-sample hops. This wrapper buffers
//! arbitrary input chunk sizes and emits what the model produces; the
//! model's algorithmic delay (fft − hop + lookahead hops) appears as
//! constant added latency, documented in docs/traffic-validation.md.

use anyhow::Result;
use df::tract::{DfParams, DfTract, RuntimeParams};
use ndarray15::Array2;

pub const NEURAL_CLEANUP_RATE: u32 = 48_000;

pub struct NeuralCleanup {
    model: DfTract,
    hop: usize,
    pending_in: Vec<f32>,
    pending_out: std::collections::VecDeque<f32>,
}

impl NeuralCleanup {
    /// `atten_lim_db` caps noise attenuation: lower values sound more
    /// natural but suppress less. 30 dB measured as the zero-leak /
    /// artifact balance on loud-office fixtures.
    pub fn new(atten_lim_db: f32) -> Result<Self> {
        let params = DfParams::default();
        let runtime = RuntimeParams::default_with_ch(1).with_atten_lim(atten_lim_db);
        let model = DfTract::new(params, &runtime)?;
        let hop = model.hop_size;
        Ok(Self {
            model,
            hop,
            pending_in: Vec::with_capacity(hop * 4),
            pending_out: std::collections::VecDeque::new(),
        })
    }

    pub fn hop_size(&self) -> usize {
        self.hop
    }

    /// Algorithmic delay in samples at 48 kHz: the model output lags its
    /// input by the windowing plus lookahead. Callers report this as
    /// added end-to-end latency.
    pub fn delay_samples(&self) -> usize {
        self.model.fft_size - self.hop + self.model.lookahead * self.hop
    }

    /// Streaming process: push arbitrary-length input at 48 kHz, receive
    /// whatever complete hops the model could emit this call.
    pub fn process(&mut self, input: &[f32], output: &mut Vec<f32>) -> Result<()> {
        self.pending_in.extend_from_slice(input);
        while self.pending_in.len() >= self.hop {
            let frame: Vec<f32> = self.pending_in.drain(..self.hop).collect();
            let frame = Array2::from_shape_vec((1, self.hop), frame)
                .map_err(|e| anyhow::anyhow!("df frame shape: {e}"))?;
            let mut out_frame = Array2::<f32>::zeros((1, self.hop));
            self.model.process(frame.view(), out_frame.view_mut())?;
            for sample in out_frame.iter() {
                self.pending_out.push_back(*sample);
            }
        }
        while let Some(sample) = self.pending_out.pop_front() {
            output.push(sample);
        }
        Ok(())
    }
}
