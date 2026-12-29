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

fn squared_hann_window() -> Vec<f32> {
    (0..FFT_SIZE)
        .map(|index| {
            let window =
                0.5 - 0.5 * (2.0 * std::f32::consts::PI * index as f32 / FFT_SIZE as f32).cos();
            window * window
        })
        .collect()
}

pub struct VoxLock {
    enroll: Session,
    chunk: Session,
    hop: usize,
    state_shape: Vec<usize>,
}

/// LSTM state tensor dimensions vary across the published architectures:
/// the distilled students use [4, 32, 128] while the teacher uses [6, 32,
/// 256]. Read the shape the loaded chunk model actually declares for its `h`
/// input instead of hardcoding one architecture; fall back to the student
/// shape only when the metadata is dynamic.
fn read_state_shape(session: &Session, tensor_name: &str) -> Vec<usize> {
    for input in session.inputs() {
        if input.name() == tensor_name {
            if let ort::value::ValueType::Tensor { shape, .. } = input.dtype() {
                let dims: Vec<usize> = shape
                    .iter()
                    .map(|dim| if *dim > 0 { *dim as usize } else { 0 })
                    .collect();
                if !dims.is_empty() && dims.iter().all(|dim| *dim > 0) {
                    return dims;
                }
            }
        }
    }
    vec![4, 32, 128]
}

impl VoxLock {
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
        let enroll =
            ort_error(enroll_builder.commit_from_file(model_dir.join("enroll_fp16.onnx")))?;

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
        })
    }

    pub fn hop(&self) -> usize {
        self.hop
    }

    pub fn state_shape(&self) -> &[usize] {
        &self.state_shape
    }
}

#[derive(Clone, Debug, Default)]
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
        if enrollment.len() != ENROLLMENT_SAMPLES {
            return Err(anyhow!(
                "enrollment must be exactly {} samples after preparation",
                ENROLLMENT_SAMPLES
            ));
        }
        let state_shape: Vec<usize> = model.state_shape().to_vec();
        let sample = Array2::from_shape_vec((1, ENROLLMENT_SAMPLES), enrollment.to_vec())?;
        let sample_input = TensorRef::from_array_view(&sample)?;
        let outputs = model.enroll.run(ort::inputs![sample_input])?;
        let enroll_n: ArrayViewD<'_, f32> = outputs["enroll_n"].try_extract_array()?;
        let k: ArrayViewD<'_, f32> = outputs["k"].try_extract_array()?;
        let v: ArrayViewD<'_, f32> = outputs["v"].try_extract_array()?;
        let state_len: usize = state_shape.iter().product();
        let state = vec![0.0f32; state_len];
        let h = ArrayD::from_shape_vec(state_shape.clone(), state.clone())?;
        let c = ArrayD::from_shape_vec(state_shape, state)?;
        Ok(Self {
            enroll_n: enroll_n.to_owned(),
            k: k.to_owned(),
            v: v.to_owned(),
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
        loop {
            let buf_len = match &self.buf {
                Some(buffer) => buffer.len(),
                None => break,
            };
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

            self.h = h_out.to_owned();
            self.c = c_out.to_owned();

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
        if self.buf.is_none() {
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
        } else {
            self.buf.as_mut().unwrap().extend_from_slice(chunk);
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
