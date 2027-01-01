//! Neural voice isolation: enrollment-conditioned speech extraction.
//!
//! The model separates the enrolled voice from competing speech and noise
//! using an embedding produced at enrollment time. Conditioning tensors
//! (enrollment embedding, key/value state) feed every inference call; LSTM
//! state carries across chunks for temporal continuity.
//!
//! Measured capability (see docs/office-babble.md): cross-pitch voices are
//! suppressed 20-40 dB, stationary noise 20-27 dB, the enrolled voice is
//! fully retained — but same-pitch overlapping talkers pass through. That
//! limit is architectural to the model weights; it is documented rather
//! than hidden. Multi-phrase enrollment is auto-detected from the model
//! metadata and improves long-call robustness, not pitch selectivity.

use anyhow::{Result, anyhow};
use ndarray::{Array2, ArrayD, ArrayViewD};
use ort::session::{Session, builder::GraphOptimizationLevel};
use ort::value::TensorRef;
use std::path::Path;
use std::time::Instant;

use crate::wav::ENROLLMENT_SAMPLES;
use crate::{FFT_SIZE, HOP_DEFAULT, MODEL_OUTPUT_SCALE, STARTUP_PADDING};

fn ort_error<T, E: std::fmt::Debug>(result: std::result::Result<T, E>) -> Result<T> {
    result.map_err(|error| anyhow!("{error:?}"))
}

fn ceil_div_i64(a: i64, b: i64) -> i64 {
    let quotient = a / b;
    let remainder = a % b;
    if remainder != 0 && ((remainder > 0) == (b > 0)) {
        quotient + 1
    } else {
        quotient
    }
}

/// onnxruntime requires contiguous input tensors but hands outputs back in
/// whatever memory layout its kernels produced — with dynamic-shaped graphs
/// in particular the state outputs are not row-major contiguous, and a plain
/// `.to_owned()` preserves that layout, so the next iteration's input
/// construction fails. Rebuild in logical row-major order.
fn standard_layout(array: &ArrayD<f32>) -> ArrayD<f32> {
    let shape = array.shape().to_vec();
    let data: Vec<f32> = array.iter().copied().collect();
    ArrayD::from_shape_vec(shape.clone(), data)
        .unwrap_or_else(|_| ArrayD::zeros(ndarray::IxDyn(&shape)))
}

fn squared_hann_window() -> Vec<f32> {
    (0..FFT_SIZE)
        .map(|index| {
            let window =
                0.5 - 0.5 * (2.0 * std::f32::consts::PI * index as f32 / FFT_SIZE as f32).cos();
            window * window
        })
        .collect()
}

/// The loaded voice-isolation model: enrollment and chunk inference
/// sessions plus the tensor geometry they declare. Construction loads the
/// ONNX Runtime library and both model files, so failure here means missing
/// or incompatible runtime assets.
pub struct VoxLock {
    enroll: Session,
    chunk: Session,
    hop: usize,
    state_shape: Vec<usize>,
    environment: ort::environment::Environment,
}

/// LSTM state tensor dimensions vary across the published architectures:
/// the distilled students use [4, 32, 128] while the teacher uses [6, 32,
/// 256]. Read the shape the loaded chunk model actually declares for its `h`
/// input instead of hardcoding one architecture; fall back to the student
/// shape only when the metadata is dynamic.
fn read_state_shape(session: &Session, tensor_name: &str) -> Vec<usize> {
    for input in session.inputs() {
        if input.name() == tensor_name
            && let ort::value::ValueType::Tensor { shape, .. } = input.dtype()
        {
            let dims: Vec<usize> = shape
                .iter()
                .map(|dim| if *dim > 0 { *dim as usize } else { 0 })
                .collect();
            if !dims.is_empty() && dims.iter().all(|dim| *dim > 0) {
                return dims;
            }
        }
    }
    vec![4, 32, 128]
}

impl VoxLock {
    /// The shared onnxruntime environment — other model wrappers in the
    /// process (e.g. speaker verification) must reuse it: onnxruntime
    /// allows only one environment per process.
    pub fn environment(&self) -> &ort::environment::Environment {
        &self.environment
    }

    pub fn load(
        onnx_runtime_library: &Path,
        model_dir: &Path,
        chunk_file: &str,
        inference_threads: usize,
    ) -> Result<Self> {
        let environment = ort_error(ort::init_from(onnx_runtime_library))?
            .build()
            .map_err(|error| anyhow!("{error:?}"))?;

        let mut enroll_builder = Session::builder(&environment)?;
        enroll_builder =
            ort_error(enroll_builder.with_optimization_level(GraphOptimizationLevel::Level3))?;
        enroll_builder = ort_error(enroll_builder.with_intra_threads(1))?;
        let enroll_path = ["enroll.onnx", "enroll_fp16.onnx"]
            .iter()
            .map(|name| model_dir.join(name))
            .find(|path| path.exists())
            .unwrap_or_else(|| model_dir.join("enroll_fp16.onnx"));
        let enroll = ort_error(enroll_builder.commit_from_file(enroll_path))?;

        let mut chunk_builder = Session::builder(&environment)?;
        chunk_builder =
            ort_error(chunk_builder.with_optimization_level(GraphOptimizationLevel::Level3))?;
        chunk_builder = ort_error(chunk_builder.with_intra_threads(inference_threads.max(1)))?;
        chunk_builder = ort_error(chunk_builder.with_intra_op_spinning(false))?;
        chunk_builder = ort_error(chunk_builder.with_inter_op_spinning(false))?;
        let chunk = ort_error(chunk_builder.commit_from_file(model_dir.join(chunk_file)))?;
        let state_shape = read_state_shape(&chunk, "h");

        let hop = std::fs::read_to_string(model_dir.join("HOP"))
            .ok()
            .and_then(|text| text.trim().parse().ok())
            .unwrap_or(HOP_DEFAULT);

        Ok(Self {
            enroll,
            chunk,
            hop,
            state_shape,
            environment,
        })
    }

    pub fn hop(&self) -> usize {
        self.hop
    }

    pub fn state_shape(&self) -> &[usize] {
        &self.state_shape
    }

    /// Multi-phrase enrollment concatenates per-phrase enroll outputs along
    /// their time axes, which a statically-shaped chunk graph rejects. The
    /// published graphs declare fixed conditioning shapes; graphs patched or
    /// exported with dynamic conditioning declare a non-positive dimension
    /// for enroll_n's frame axis. Detect rather than assume so the same
    /// binary works with both.
    pub fn supports_multiphrase(&self) -> bool {
        for input in self.chunk.inputs() {
            if input.name() == "enroll_n"
                && let ort::value::ValueType::Tensor { shape, .. } = input.dtype()
                && let Some(dim) = shape.get(1)
            {
                return *dim <= 0;
            }
        }
        false
    }
}

#[derive(Clone, Debug, Default)]
/// Raw per-run inference timings and frame counts, collected for the
/// percentile summary printed in validation and CI metrics.
pub struct InferenceStats {
    pub run_times_ms: Vec<f32>,
    pub run_frames: Vec<usize>,
}

impl InferenceStats {
    pub fn summary(&self) -> InferenceSummary {
        let mut times = self.run_times_ms.clone();
        times.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        InferenceSummary {
            inference_runs: times.len(),
            frames_processed: self.run_frames.iter().sum(),
            p50_ms: times.get(times.len() / 2).copied().unwrap_or(0.0),
            p95_ms: times
                .get((times.len() as f32 * 0.95) as usize)
                .copied()
                .unwrap_or(0.0),
            max_ms: times.last().copied().unwrap_or(0.0),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
/// Percentile summary of inference cost: p50/p95/max milliseconds per
/// run — the feasibility evidence the validation requirements ask for.
pub struct InferenceSummary {
    pub inference_runs: usize,
    pub frames_processed: usize,
    pub p50_ms: f32,
    pub p95_ms: f32,
    pub max_ms: f32,
}

/// Streaming target-speaker isolation state.
///
/// The model interface and padding behavior are derived from the Apache-2.0
/// VoxLock/REAL-TSE inference contract, reimplemented here in Rust.
pub struct IsolationStream {
    enroll_n: ArrayD<f32>,
    k: ArrayD<f32>,
    v: ArrayD<f32>,
    h: ArrayD<f32>,
    c: ArrayD<f32>,
    head: Vec<f32>,
    buf: Option<Vec<f32>>,
    ola: Vec<f32>,
    env: Vec<f32>,
    window: Vec<f32>,
    dropped: usize,
    n_in: usize,
    n_out: usize,
    stats: InferenceStats,
}

impl IsolationStream {
    pub fn new(model: &mut VoxLock, enrollment: &[f32]) -> Result<Self> {
        if !enrollment.len().is_multiple_of(ENROLLMENT_SAMPLES) {
            return Err(anyhow!(
                "enrollment must be a whole number of {}-sample phrases after preparation",
                ENROLLMENT_SAMPLES
            ));
        }
        // Upstream's published conditioning mechanism: each phrase runs
        // through the enroll graph on its own and the outputs concatenate
        // along their time axes — measured there at +5.3 dB median background
        // suppression for five phrases against one. Statically-shaped chunk
        // graphs cannot accept concatenated conditioning, so they keep the
        // single-phrase behavior exactly as before.
        let available = enrollment.len() / ENROLLMENT_SAMPLES;
        let multiphase = model.supports_multiphrase();
        let phrase_count = if multiphase { available.clamp(1, 5) } else { 1 };
        // Single-phrase graphs must condition on the loudest phrase, not the
        // chronologically first: fit_enrollment_phrases returns its picks in
        // recording order, and enrolling on a quiet or noisy first window
        // measured far weaker interferer suppression (-4.9 dB on the
        // office-babble gate vs -13.3 dB with a loud window, same model).
        // Upstream's fit_sample does the same loud-window selection.
        let first_phrase = if multiphase || available <= 1 {
            0
        } else {
            (0..available)
                .max_by(|a, b| {
                    let energy = |index: usize| -> f32 {
                        let begin = index * ENROLLMENT_SAMPLES;
                        enrollment[begin..begin + ENROLLMENT_SAMPLES]
                            .iter()
                            .map(|x| x * x)
                            .sum()
                    };
                    energy(*a)
                        .partial_cmp(&energy(*b))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .unwrap_or(0)
        };
        let state_shape: Vec<usize> = model.state_shape().to_vec();
        let mut enroll_n_parts = Vec::new();
        let mut k_parts = Vec::new();
        let mut v_parts = Vec::new();
        for phrase in first_phrase..first_phrase + phrase_count {
            let begin = phrase * ENROLLMENT_SAMPLES;
            let sample = Array2::from_shape_vec(
                (1, ENROLLMENT_SAMPLES),
                enrollment[begin..begin + ENROLLMENT_SAMPLES].to_vec(),
            )?;
            let sample_input = TensorRef::from_array_view(&sample)?;
            let outputs = model.enroll.run(ort::inputs![sample_input])?;
            enroll_n_parts.push(outputs["enroll_n"].try_extract_array::<f32>()?.to_owned());
            k_parts.push(outputs["k"].try_extract_array::<f32>()?.to_owned());
            v_parts.push(outputs["v"].try_extract_array::<f32>()?.to_owned());
        }
        // Time axes: enroll_n frames at axis 1, k at axis 3, v at axis 2 —
        // matching the upstream concatenation the fine-tuned x7-longcall
        // conditioning expects.
        // onnxruntime requires contiguous input tensors; the enroll outputs
        // arrive in whatever layout the runtime produced, so normalize every
        // part before concatenating (and the single-phrase fast path too).
        // Rebuild in logical row-major order regardless of the memory layout
        // onnxruntime handed back — as_standard_layout alone still left the
        // concatenated tensors non-contiguous in practice.
        let standard = |array: &ArrayD<f32>| -> ArrayD<f32> { standard_layout(array) };
        let concatenate = |parts: &[ArrayD<f32>], axis: usize| -> Result<ArrayD<f32>> {
            if parts.len() == 1 {
                return Ok(standard(&parts[0]));
            }
            let owned: Vec<ArrayD<f32>> = parts.iter().map(standard).collect();
            let views: Vec<_> = owned.iter().map(|part| part.view()).collect();
            // ndarray::concatenate does not produce standard-layout output
            // (verified empirically even for trivial inputs), so rebuild the
            // result contiguous or onnxruntime rejects the tensor.
            Ok(standard_layout(&ndarray::concatenate(
                ndarray::Axis(axis),
                &views,
            )?))
        };
        let enroll_n = concatenate(&enroll_n_parts, 1)?;
        let k = concatenate(&k_parts, 3)?;
        let v = concatenate(&v_parts, 2)?;
        let state_len: usize = state_shape.iter().product();
        let state = vec![0.0f32; state_len];
        let h = ArrayD::from_shape_vec(state_shape.clone(), state.clone())?;
        let c = ArrayD::from_shape_vec(state_shape, state)?;
        Ok(Self {
            enroll_n,
            k,
            v,
            h,
            c,
            head: Vec::new(),
            buf: None,
            ola: vec![0.0; FFT_SIZE],
            env: vec![0.0; FFT_SIZE],
            window: squared_hann_window(),
            dropped: 0,
            n_in: 0,
            n_out: 0,
            stats: InferenceStats::default(),
        })
    }

    pub fn stats(&self) -> &InferenceStats {
        &self.stats
    }

    fn run_frames(&mut self, model: &mut VoxLock, frames_per_run: usize) -> Result<Vec<f32>> {
        let hop = model.hop;
        let mut out = Vec::new();
        while let Some(buffer) = &self.buf {
            let buf_len = buffer.len();
            if buf_len < FFT_SIZE {
                break;
            }
            let frame_count = frames_per_run.min(1 + (buf_len - FFT_SIZE) / hop);
            let segment_len = (frame_count - 1) * hop + FFT_SIZE;
            let segment = self.buf.as_ref().unwrap()[..segment_len].to_vec();
            let wav = Array2::from_shape_vec((1, segment_len), segment)?;
            let wav_input = TensorRef::from_array_view(&wav)?;
            let enroll_input = TensorRef::from_array_view(&self.enroll_n)?;
            let k_input = TensorRef::from_array_view(&self.k)?;
            let v_input = TensorRef::from_array_view(&self.v)?;
            let h_input = TensorRef::from_array_view(&self.h)?;
            let c_input = TensorRef::from_array_view(&self.c)?;
            let started = Instant::now();
            let outputs = model.chunk.run(ort::inputs![
                "wav" => wav_input,
                "enroll_n" => enroll_input,
                "k" => k_input,
                "v" => v_input,
                "h" => h_input,
                "c" => c_input,
            ])?;
            self.stats
                .run_times_ms
                .push(started.elapsed().as_secs_f32() * 1000.0);
            self.stats.run_frames.push(frame_count);
            let frames: ArrayViewD<'_, f32> = outputs["frames"].try_extract_array()?;
            let h_out: ArrayViewD<'_, f32> = outputs["h_out"].try_extract_array()?;
            let c_out: ArrayViewD<'_, f32> = outputs["c_out"].try_extract_array()?;

            self.ola.resize(self.ola.len() + frame_count * hop, 0.0);
            self.env.resize(self.env.len() + frame_count * hop, 0.0);
            for frame_index in 0..frame_count {
                let offset = frame_index * hop;
                for index in 0..FFT_SIZE {
                    self.ola[offset + index] += frames[[0, frame_index, index]];
                    self.env[offset + index] += self.window[index];
                }
            }
            let completed = frame_count * hop;
            let mut rendered = vec![0.0f32; completed];
            for index in 0..completed {
                rendered[index] = self.ola[index]
                    / if self.env[index] > 1e-11 {
                        self.env[index]
                    } else {
                        1.0
                    };
            }
            self.ola.drain(..completed);
            self.env.drain(..completed);
            self.buf.as_mut().unwrap().drain(..completed);

            self.h = standard_layout(&h_out.to_owned());
            self.c = standard_layout(&c_out.to_owned());

            let cut = self.dropped.min(rendered.len());
            self.dropped -= cut;
            out.extend(
                rendered[cut..]
                    .iter()
                    .map(|sample| sample * MODEL_OUTPUT_SCALE),
            );
        }
        Ok(out)
    }

    pub fn push(
        &mut self,
        model: &mut VoxLock,
        chunk: &[f32],
        frames_per_run: usize,
    ) -> Result<Vec<f32>> {
        self.n_in += chunk.len();
        if let Some(buf) = self.buf.as_mut() {
            buf.extend_from_slice(chunk);
        } else {
            self.head.extend_from_slice(chunk);
            if self.head.len() <= STARTUP_PADDING {
                return Ok(Vec::new());
            }
            let mut padded = Vec::with_capacity(STARTUP_PADDING + self.head.len());
            for index in (1..=STARTUP_PADDING).rev() {
                padded.push(self.head[index]);
            }
            padded.extend_from_slice(&self.head);
            self.buf = Some(padded);
            self.dropped = STARTUP_PADDING;
        }
        let rendered = self.run_frames(model, frames_per_run)?;
        self.n_out += rendered.len();
        Ok(rendered)
    }

    pub fn flush(&mut self, model: &mut VoxLock) -> Result<Vec<f32>> {
        if self.buf.is_none() {
            if self.head.is_empty() {
                return Ok(Vec::new());
            }
            let first = self.head[0];
            let mut padded = vec![first; STARTUP_PADDING];
            padded.extend_from_slice(&self.head);
            self.buf = Some(padded);
            self.dropped = STARTUP_PADDING;
        }
        let hop = model.hop;
        let mut padded = self.buf.as_ref().unwrap().clone();
        let original_len = padded.len();
        if original_len > STARTUP_PADDING + 1 {
            for index in (original_len - STARTUP_PADDING - 1..original_len - 1).rev() {
                padded.push(padded[index]);
            }
        } else {
            padded.resize(original_len + STARTUP_PADDING, 0.0);
        }
        let padded_len = padded.len() as i64;
        let frame_count = if hop == 128 {
            1 + ((padded_len - FFT_SIZE as i64) / hop as i64)
        } else {
            1 + ceil_div_i64(padded_len - FFT_SIZE as i64, hop as i64)
        };
        let wanted = ((frame_count - 1) * hop as i64 + FFT_SIZE as i64).max(0) as usize;
        if padded.len() < wanted {
            padded.resize(wanted, 0.0);
        }
        self.buf = Some(padded);
        let mut rendered = self.run_frames(model, 100)?;
        for index in 0..self.ola.len() {
            let sample = self.ola[index]
                / if self.env[index] > 1e-11 {
                    self.env[index]
                } else {
                    1.0
                }
                * MODEL_OUTPUT_SCALE;
            rendered.push(sample);
        }
        let remaining = self.n_in.saturating_sub(self.n_out);
        rendered.truncate(remaining);
        self.head.clear();
        self.buf = None;
        self.ola = vec![0.0; FFT_SIZE];
        self.env = vec![0.0; FFT_SIZE];
        self.dropped = 0;
        self.n_in = 0;
        self.n_out = 0;
        Ok(rendered)
    }
}
