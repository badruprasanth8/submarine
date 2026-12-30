//! Input/output signal quality analysis — levels, clipping, noise floor
//! estimation — analyzed in the worker thread, never in real-time callbacks.

use cpal::{FromSample, Sample, SizedSample};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use submarine_core::SAMPLE_RATE;
/// Input quality measurements for headset/audio-chain warnings (#26).
/// Analyzed in the worker thread only; never in the real-time callback.
pub(crate) struct InputQuality {
    pub(crate) samples: u64,
    pub(crate) sumsq: f64,
    pub(crate) peak: f32,
    pub(crate) window_sumsq: f64,
    pub(crate) window_count: u64,
    pub(crate) window_rms: Vec<f32>,
    pub(crate) window_write: usize,
}

/// Noise-floor percentile windows: 50 ms each, so 12 000 entries cover the
/// most recent 10 minutes. Long calls used to append one entry per window
/// forever (~1 MB/hour) — meaningful on the 4 GB machines this product
/// targets, and useless anyway because the noise environment of hour one
/// says nothing about hour three. Ring semantics keep the distribution
/// fresh at bounded memory.
pub(crate) const WINDOW_RMS_CAPACITY: usize = 12_000;

impl InputQuality {
    pub(crate) fn new() -> Self {
        Self {
            samples: 0,
            sumsq: 0.0,
            peak: 0.0,
            window_sumsq: 0.0,
            window_count: 0,
            window_rms: Vec::new(),
            window_write: 0,
        }
    }

    pub(crate) fn observe(&mut self, frame: &[f32]) {
        let window = (SAMPLE_RATE / 20) as u64; // 50 ms windows
        for &sample in frame {
            let magnitude = sample.abs();
            self.peak = self.peak.max(magnitude);
            self.sumsq += (sample as f64) * (sample as f64);
            self.window_sumsq += (sample as f64) * (sample as f64);
            self.samples += 1;
            self.window_count += 1;
            if self.window_count == window {
                let rms = (self.window_sumsq / window as f64).sqrt() as f32;
                if self.window_rms.len() < WINDOW_RMS_CAPACITY {
                    self.window_rms.push(rms);
                } else {
                    self.window_rms[self.window_write] = rms;
                    self.window_write = (self.window_write + 1) % WINDOW_RMS_CAPACITY;
                }
                self.window_sumsq = 0.0;
                self.window_count = 0;
            }
        }
    }

    pub(crate) fn dbfs(value: f64) -> f64 {
        20.0 * value.max(1e-9).log10()
    }

    /// The most recent `count` window RMS values in time order. The ring
    /// writes circularly once full, so raw vector order is not time order.
    fn recent_windows(&self, count: usize) -> Vec<f32> {
        let len = self.window_rms.len();
        let take = count.min(len);
        if len < WINDOW_RMS_CAPACITY {
            return self.window_rms[len - take..].to_vec();
        }
        // Full ring: window_write is the oldest slot; the newest entry sits
        // just before it. Walk backwards from the newest.
        let mut out = Vec::with_capacity(take);
        for i in 0..take {
            let index = (self.window_write + WINDOW_RMS_CAPACITY - 1 - i) % WINDOW_RMS_CAPACITY;
            out.push(self.window_rms[index]);
        }
        out
    }

    /// Live voice-to-room ratio in dB: the 90th-percentile 50 ms window
    /// level minus the 10th-percentile noise floor, over the most recent
    /// 45 seconds of input. This is the single dominant variable for
    /// whether extraction can work mid-call (docs/office-babble.md,
    /// fullband listening pass): the pipeline isolates voices only when
    /// the voice is louder than the room at the microphone. None until
    /// enough audio exists to judge.
    pub(crate) fn voice_to_room_db(&self) -> Option<f64> {
        // 45 seconds of 50 ms windows. Speech pauses recur every few
        // seconds, so this is plenty for percentile stability — and the
        // trailing length sets the reaction time when the room changes
        // mid-call: measured on the validation rig, a two-minute window
        // took 75-115 s to notice a sudden loud bed, too slow to act on;
        // 45 s flushes in roughly half a minute. Below ~20 s the
        // percentiles themselves are noise rather than distribution.
        let windows = self.recent_windows(900);
        if windows.len() < 400 {
            return None;
        }
        let mut sorted = windows.clone();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let p10 = sorted[sorted.len() / 10] as f64;
        let p90 = sorted[sorted.len() * 9 / 10] as f64;
        // Meaningless in silence: with nobody talking and a quiet room the
        // distribution collapses and the ratio is near zero regardless of
        // how good the mic position is. Only judge when loud-enough windows
        // exist — either speech or a genuinely loud room bed, both of which
        // are exactly the conditions the warning is for.
        if Self::dbfs(p90) < -45.0 {
            return None;
        }
        Some(Self::dbfs(p90) - Self::dbfs(p10))
    }

    pub(crate) fn report(
        &self,
        callback_samples: u64,
        callback_clipped: u64,
        bluetooth_input: bool,
    ) -> (f64, f64, f64, f64, Vec<&'static str>) {
        let rms = if self.samples > 0 {
            (self.sumsq / self.samples as f64).sqrt()
        } else {
            0.0
        };
        let clipped_ratio = if callback_samples > 0 {
            callback_clipped as f64 / callback_samples as f64
        } else {
            0.0
        };
        let noise_floor = if self.window_rms.is_empty() {
            0.0
        } else {
            let mut sorted = self.window_rms.clone();
            sorted.sort_by(|a, b| a.total_cmp(b));
            let index = (sorted.len() / 10).min(sorted.len() - 1);
            sorted[index] as f64
        };
        let mut warnings = Vec::new();
        if bluetooth_input {
            warnings.push("bluetooth_bandwidth_risk");
        }
        if clipped_ratio > 0.001 {
            warnings.push("clipping");
        }
        if self.samples > 0 && Self::dbfs(rms) < -45.0 {
            warnings.push("low_input_level");
        }
        // Only meaningful when genuinely quiet windows exist: with continuous
        // speech the lowest-percentile window is still speech, not noise.
        let quiet_windows_exist = noise_floor < rms * 0.5;
        if Self::dbfs(noise_floor) > -35.0 && self.window_rms.len() > 10 && quiet_windows_exist {
            warnings.push("high_noise_floor");
        }
        (
            Self::dbfs(rms),
            Self::dbfs(self.peak as f64),
            clipped_ratio,
            Self::dbfs(noise_floor),
            warnings,
        )
    }
}

#[derive(Clone)]
pub(crate) struct OutputStats {
    pub(crate) underruns: Arc<AtomicU64>,
    pub(crate) stale_drops: Arc<AtomicU64>,
    pub(crate) callback_frames: Arc<AtomicU64>,
    pub(crate) consumed_frames: Arc<AtomicU64>,
    pub(crate) first_underrun_frame: Arc<AtomicU64>,
    pub(crate) last_underrun_frame: Arc<AtomicU64>,
}

impl OutputStats {
    pub(crate) fn new() -> Self {
        Self {
            underruns: Arc::new(AtomicU64::new(0)),
            stale_drops: Arc::new(AtomicU64::new(0)),
            callback_frames: Arc::new(AtomicU64::new(0)),
            consumed_frames: Arc::new(AtomicU64::new(0)),
            first_underrun_frame: Arc::new(AtomicU64::new(u64::MAX)),
            last_underrun_frame: Arc::new(AtomicU64::new(0)),
        }
    }
}

/// Per-channel plateau/full-scale clipping detector. State persists across
/// callbacks so plateaus spanning input buffers are not split, and channels
/// are tracked independently so interleaving cannot break flat runs.
pub(crate) struct ClippingDetector {
    pub(crate) prev: Vec<f32>,
    pub(crate) runs: Vec<u32>,
}

impl ClippingDetector {
    pub(crate) fn new(channels: usize) -> Self {
        Self {
            prev: vec![0.0; channels],
            runs: vec![0; channels],
        }
    }

    /// Observe one interleaved buffer; returns the number of clipped samples.
    pub(crate) fn observe<T: SizedSample>(&mut self, data: &[T], channels: usize) -> u64
    where
        f32: FromSample<T>,
    {
        let mut clipped = 0u64;
        for frame in data.chunks_exact(channels) {
            for (channel, sample) in frame.iter().enumerate() {
                let value = f32::from_sample(*sample);
                let magnitude = value.abs();
                // Two clipping signatures, counted disjointly: brief spikes
                // reaching full scale are counted individually, while
                // attenuated clipping appears as sustained flat plateaus at a
                // hot level. Saturated samples reset plateau runs, so a sample
                // can never be counted by both rules.
                if magnitude >= 0.999 {
                    clipped += 1;
                    self.runs[channel] = 0;
                } else {
                    let flat = (value - self.prev[channel]).abs() < 1e-4 && magnitude > 0.4;
                    if flat {
                        self.runs[channel] += 1;
                        if self.runs[channel] == 3 {
                            // Plateau confirmed: three matching transitions span
                            // four samples, none previously counted.
                            clipped += 4;
                        } else if self.runs[channel] > 3 {
                            clipped += 1;
                        }
                    } else {
                        self.runs[channel] = 0;
                    }
                }
                self.prev[channel] = value;
            }
        }
        clipped
    }
}

#[derive(Clone)]
pub(crate) struct InputCallbackStats {
    pub(crate) total: Arc<AtomicU64>,
    pub(crate) clipped: Arc<AtomicU64>,
}

impl InputCallbackStats {
    pub(crate) fn new() -> Self {
        Self {
            total: Arc::new(AtomicU64::new(0)),
            clipped: Arc::new(AtomicU64::new(0)),
        }
    }
}
