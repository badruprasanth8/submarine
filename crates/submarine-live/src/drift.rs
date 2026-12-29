//! Output-queue drift measurement: the worker compares produced and
//! consumed sample counts against device rates to steer the resampler.

pub(crate) const MAX_DRIFT_CORRECTION_PPM: f64 = 5_000.0;

pub(crate) struct QueueDrift {
    pub(crate) target_seconds: f64,
    pub(crate) filtered_error: f64,
    pub(crate) integral_ppm: f64,
    pub(crate) correction_ppm: f64,
}

impl QueueDrift {
    pub(crate) fn new(target_samples: usize, output_rate: u32) -> Self {
        Self {
            target_seconds: target_samples as f64 / output_rate as f64,
            filtered_error: 0.0,
            integral_ppm: 0.0,
            correction_ppm: 0.0,
        }
    }

    pub(crate) fn correction(&self) -> f64 {
        self.correction_ppm
    }

    pub(crate) fn update(&mut self, queued: usize, output_rate: u32, elapsed_seconds: f64) -> f64 {
        let error = queued as f64 / output_rate as f64 - self.target_seconds;
        let alpha = elapsed_seconds / (2.0 + elapsed_seconds);
        self.filtered_error += alpha * (error - self.filtered_error);
        self.integral_ppm = (self.integral_ppm + 700.0 * self.filtered_error * elapsed_seconds)
            .clamp(-MAX_DRIFT_CORRECTION_PPM, MAX_DRIFT_CORRECTION_PPM);
        let desired = (50_000.0 * self.filtered_error + self.integral_ppm)
            .clamp(-MAX_DRIFT_CORRECTION_PPM, MAX_DRIFT_CORRECTION_PPM);
        let limit = (100.0 * elapsed_seconds).max(0.1);
        self.correction_ppm += (desired - self.correction_ppm).clamp(-limit, limit);
        self.correction_ppm
    }
}
