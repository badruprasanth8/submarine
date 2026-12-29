use anyhow::{Context, Result, anyhow};
use ndarray::{Array2, ArrayD, ArrayViewD};
use ort::session::{Session, builder::GraphOptimizationLevel};
use ort::value::TensorRef;
use std::path::{Path, PathBuf};
use std::time::Instant;

const SR: usize = 16_000;
const NFFT: usize = 512;
const PAD: usize = 256;
const SAMPLE: usize = 3 * SR;
const GAIN: f32 = -0.5;

fn oe<T, E: std::fmt::Debug>(r: std::result::Result<T, E>) -> Result<T> {
    r.map_err(|e| anyhow!("{e:?}"))
}

fn ceil_div_i64(a: i64, b: i64) -> i64 {
    let q = a / b;
    let r = a % b;
    if r != 0 && ((r > 0) == (b > 0)) {
        q + 1
    } else {
        q
    }
}

fn win2() -> Vec<f32> {
    (0..NFFT)
        .map(|i| {
            let w = 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / NFFT as f32).cos();
            w * w
        })
        .collect()
}

fn read_wav(path: &Path) -> Result<Vec<f32>> {
    let mut reader =
        hound::WavReader::open(path).with_context(|| format!("open {}", path.display()))?;
    let spec = reader.spec();
    if spec.sample_rate != SR as u32 || spec.channels != 1 {
        return Err(anyhow!(
            "{} must be 16 kHz mono, got {:?} ch/Hz",
            path.display(),
            (spec.channels, spec.sample_rate)
        ));
    }
    let mut out = Vec::new();
    match spec.sample_format {
        hound::SampleFormat::Int => {
            if spec.bits_per_sample == 0 || spec.bits_per_sample > 32 {
                return Err(anyhow!(
                    "{} has unsupported integer bit depth {}",
                    path.display(),
                    spec.bits_per_sample
                ));
            }
            let scale = (1i64 << (spec.bits_per_sample - 1)) as f32;
            for s in reader.samples::<i32>() {
                out.push((s? as f32) / scale);
            }
        }
        hound::SampleFormat::Float => {
            for s in reader.samples::<f32>() {
                out.push(s?);
            }
        }
    }
    Ok(out)
}

fn write_wav(path: &Path, x: &[f32]) -> Result<()> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: SR as u32,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut writer = hound::WavWriter::create(path, spec)?;
    for &v in x {
        writer.write_sample(v)?;
    }
    writer.finalize()?;
    Ok(())
}

fn loud_sample(mix: &[f32], sec: f32, within: f32) -> Vec<f32> {
    let seg = &mix[..mix.len().min((within * SR as f32) as usize)];
    let frame = 160usize;
    let n = seg.len() / frame;
    let w = (sec * SR as f32) as usize / frame;
    if n <= w {
        return seg.to_vec();
    }
    let mut best_i = 0usize;
    let mut best_e = f32::NEG_INFINITY;
    for start in 0..=(n - w) {
        let mut e = 0.0f32;
        for f in 0..w {
            let b = (start + f) * frame;
            let e2 = seg[b..b + frame].iter().map(|v| v * v).sum::<f32>() / frame as f32;
            e += e2;
        }
        if e > best_e {
            best_e = e;
            best_i = start;
        }
    }
    let st = best_i * frame;
    seg[st..st + (sec * SR as f32) as usize].to_vec()
}

fn fit_sample(sample: &[f32]) -> Result<Vec<f32>> {
    if sample.len() < SAMPLE {
        return Err(anyhow!("voice sample must be at least 3 seconds"));
    }
    if sample.len() == SAMPLE {
        Ok(sample.to_vec())
    } else {
        Ok(loud_sample(sample, 3.0, 30.0)[..SAMPLE].to_vec())
    }
}

struct VoxLock {
    enroll: Session,
    chunk: Session,
    hop: usize,
}

struct Stream {
    enroll_n: ArrayD<f32>,
    k: ArrayD<f32>,
    v: ArrayD<f32>,
    h: ArrayD<f32>,
    c: ArrayD<f32>,
    head: Vec<f32>,
    buf: Option<Vec<f32>>,
    ola: Vec<f32>,
    env: Vec<f32>,
    dropped: usize,
    n_in: usize,
    n_out: usize,
    run_times_ms: Vec<f32>,
    run_frames: Vec<usize>,
}

impl Stream {
    fn new(vl: &mut VoxLock, sample: &[f32]) -> Result<Self> {
        let sample_arr = Array2::from_shape_vec((1, SAMPLE), sample.to_vec())?;
        let sample_in = TensorRef::from_array_view(&sample_arr)?;
        let outputs = vl.enroll.run(ort::inputs![sample_in])?;
        let enroll_n: ArrayViewD<'_, f32> = outputs["enroll_n"].try_extract_array()?;
        let k: ArrayViewD<'_, f32> = outputs["k"].try_extract_array()?;
        let v: ArrayViewD<'_, f32> = outputs["v"].try_extract_array()?;
        let state = vec![0.0f32; 4 * 32 * 128];
        let state_shape = vec![4usize, 32, 128];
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
            ola: vec![0.0; NFFT],
            env: vec![0.0; NFFT],
            dropped: 0,
            n_in: 0,
            n_out: 0,
            run_times_ms: Vec::new(),
            run_frames: Vec::new(),
        })
    }

    fn run_frames(&mut self, vl: &mut VoxLock, frames_per_run: usize) -> Result<Vec<f32>> {
        let hop = vl.hop;
        let w2 = win2();
        let mut out = Vec::new();
        loop {
            let buf_len = match &self.buf {
                Some(b) => b.len(),
                None => break,
            };
            if buf_len < NFFT {
                break;
            }
            let kframes = frames_per_run.min(1 + (buf_len - NFFT) / hop);
            let seg_len = (kframes - 1) * hop + NFFT;
            let seg = self.buf.as_ref().unwrap()[..seg_len].to_vec();
            let wav = Array2::from_shape_vec((1, seg_len), seg)?;
            let wav_in = TensorRef::from_array_view(&wav)?;
            let enroll_in = TensorRef::from_array_view(&self.enroll_n)?;
            let k_in = TensorRef::from_array_view(&self.k)?;
            let v_in = TensorRef::from_array_view(&self.v)?;
            let h_in = TensorRef::from_array_view(&self.h)?;
            let c_in = TensorRef::from_array_view(&self.c)?;
            let started = Instant::now();
            let outputs = vl.chunk.run(ort::inputs![
                "wav" => wav_in,
                "enroll_n" => enroll_in,
                "k" => k_in,
                "v" => v_in,
                "h" => h_in,
                "c" => c_in,
            ])?;
            self.run_times_ms
                .push(started.elapsed().as_secs_f32() * 1000.0);
            self.run_frames.push(kframes);
            let frames: ArrayViewD<'_, f32> = outputs["frames"].try_extract_array()?;
            let h_out: ArrayViewD<'_, f32> = outputs["h_out"].try_extract_array()?;
            let c_out: ArrayViewD<'_, f32> = outputs["c_out"].try_extract_array()?;

            self.ola.resize(self.ola.len() + kframes * hop, 0.0);
            self.env.resize(self.env.len() + kframes * hop, 0.0);
            for j in 0..kframes {
                let off = j * hop;
                for n in 0..NFFT {
                    self.ola[off + n] += frames[[0, j, n]];
                    self.env[off + n] += w2[n];
                }
            }
            let done = kframes * hop;
            let mut y = vec![0.0f32; done];
            for i in 0..done {
                y[i] = self.ola[i]
                    / if self.env[i] > 1e-11 {
                        self.env[i]
                    } else {
                        1.0
                    };
            }
            self.ola.drain(..done);
            self.env.drain(..done);
            self.buf.as_mut().unwrap().drain(..done);

            self.h = h_out.to_owned();
            self.c = c_out.to_owned();

            let cut = self.dropped.min(y.len());
            self.dropped -= cut;
            out.extend(y[cut..].iter().map(|v| v * GAIN));
        }
        Ok(out)
    }

    fn push(&mut self, vl: &mut VoxLock, chunk: &[f32], frames_per_run: usize) -> Result<Vec<f32>> {
        self.n_in += chunk.len();
        if self.buf.is_none() {
            self.head.extend_from_slice(chunk);
            if self.head.len() <= PAD {
                return Ok(Vec::new());
            }
            let mut padded = Vec::with_capacity(PAD + self.head.len());
            for i in (1..=PAD).rev() {
                padded.push(self.head[i]);
            }
            padded.extend_from_slice(&self.head);
            self.buf = Some(padded);
            self.dropped = PAD;
        } else {
            self.buf.as_mut().unwrap().extend_from_slice(chunk);
        }
        let y = self.run_frames(vl, frames_per_run)?;
        self.n_out += y.len();
        Ok(y)
    }

    fn flush(&mut self, vl: &mut VoxLock) -> Result<Vec<f32>> {
        if self.buf.is_none() {
            if self.head.is_empty() {
                return Ok(Vec::new());
            }
            let first = self.head[0];
            let mut padded = vec![first; PAD];
            padded.extend_from_slice(&self.head);
            self.buf = Some(padded);
            self.dropped = PAD;
        }
        let hop = vl.hop;
        let mut x = self.buf.as_ref().unwrap().clone();
        let l = x.len();
        if l > PAD + 1 {
            for i in (l - PAD - 1..l - 1).rev() {
                x.push(x[i]);
            }
        } else {
            x.resize(l + PAD, 0.0);
        }
        let len_x = x.len() as i64;
        let nfr = if hop == 128 {
            1 + ((len_x - NFFT as i64) / hop as i64)
        } else {
            1 + ceil_div_i64(len_x - NFFT as i64, hop as i64)
        };
        let wanted = ((nfr - 1) * hop as i64 + NFFT as i64).max(0) as usize;
        if x.len() < wanted {
            x.resize(wanted, 0.0);
        }
        self.buf = Some(x);
        let mut y = self.run_frames(vl, 100)?;
        for i in 0..self.ola.len() {
            let v = self.ola[i]
                / if self.env[i] > 1e-11 {
                    self.env[i]
                } else {
                    1.0
                }
                * GAIN;
            y.push(v);
        }
        let remaining = self.n_in.saturating_sub(self.n_out);
        y.truncate(remaining);
        self.head.clear();
        self.buf = None;
        self.ola = vec![0.0; NFFT];
        self.env = vec![0.0; NFFT];
        self.dropped = 0;
        self.n_in = 0;
        self.n_out = 0;
        Ok(y)
    }
}

fn normalized_path(path: &Path) -> PathBuf {
    if let Ok(canonical) = path.canonicalize() {
        return canonical;
    }
    if let (Some(parent), Some(file_name)) = (path.parent(), path.file_name()) {
        if let Ok(canonical_parent) = parent.canonicalize() {
            return canonical_parent.join(file_name);
        }
    }
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    }
}

fn same_file_path(a: &Path, b: &Path) -> bool {
    normalized_path(a) == normalized_path(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_wavs_use_pcm_bit_depth_scaling() {
        for (bits, raw, expected) in [(8u16, 64i32, 0.5f32), (24, 4_194_304, 0.5)] {
            let path = std::env::temp_dir().join(format!("submarine-{bits}-bit-test.wav"));
            {
                let spec = hound::WavSpec {
                    channels: 1,
                    sample_rate: SR as u32,
                    bits_per_sample: bits,
                    sample_format: hound::SampleFormat::Int,
                };
                let mut writer = hound::WavWriter::create(&path, spec).unwrap();
                writer.write_sample(raw).unwrap();
                writer.finalize().unwrap();
            }
            let samples = read_wav(&path).unwrap();
            assert!((samples[0] - expected).abs() < 1e-6);
            let _ = std::fs::remove_file(path);
        }
    }
}

fn cpu_label() -> String {
    #[cfg(target_os = "linux")]
    if let Ok(cpuinfo) = std::fs::read_to_string("/proc/cpuinfo") {
        for line in cpuinfo.lines() {
            if let Some((key, value)) = line.split_once(':') {
                if key.trim() == "model name" {
                    return value.trim().to_string();
                }
            }
        }
    }
    format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let mix_path = args.get(1).map(String::as_str).unwrap_or("test_5s.wav");
    let enroll_path = args
        .get(2)
        .map(String::as_str)
        .unwrap_or("target_enroll.wav");
    let out_path = args
        .get(3)
        .map(String::as_str)
        .unwrap_or("benchmark_output.wav");
    let packet_ms: usize = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(20);

    for input_path in [mix_path, enroll_path] {
        if same_file_path(Path::new(input_path), Path::new(out_path)) {
            return Err(anyhow!(
                "output path {} would overwrite input {}; choose a separate output file",
                out_path,
                input_path
            ));
        }
    }

    let dylib = std::env::var("ORT_DYLIB_PATH").unwrap_or_else(|_| "libonnxruntime.so".to_string());
    let env = oe(ort::init_from(dylib))?
        .build()
        .map_err(|e| anyhow!("{e:?}"))?;
    let model_dir = std::env::var("MODEL_DIR").unwrap_or_else(|_| "models/x7-longcall".to_string());
    let model_dir = Path::new(&model_dir);
    let mut enroll_builder = Session::builder(&env)?;
    enroll_builder = oe(enroll_builder.with_optimization_level(GraphOptimizationLevel::Level3))?;
    enroll_builder = oe(enroll_builder.with_intra_threads(1))?;
    let enroll = oe(enroll_builder.commit_from_file(model_dir.join("enroll_fp16.onnx")))?;
    let mut chunk_builder = Session::builder(&env)?;
    chunk_builder = oe(chunk_builder.with_optimization_level(GraphOptimizationLevel::Level3))?;
    let inference_threads: usize = std::env::var("VOXLOCK_THREADS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    chunk_builder = oe(chunk_builder.with_intra_threads(inference_threads))?;
    chunk_builder = oe(chunk_builder.with_intra_op_spinning(false))?;
    chunk_builder = oe(chunk_builder.with_inter_op_spinning(false))?;
    let chunk_file = std::env::var("CHUNK_FILE").unwrap_or_else(|_| "chunk_q8_mlp.ort".to_string());
    let chunk = oe(chunk_builder.commit_from_file(model_dir.join(&chunk_file)))?;
    let hop = std::fs::read_to_string(model_dir.join("HOP"))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(256usize);
    let mut vl = VoxLock { enroll, chunk, hop };
    println!("cpu={}", cpu_label());
    println!(
        "target={} {} model_dir={} chunk_file={} packet_ms={} threads={} hop={}",
        std::env::consts::OS,
        std::env::consts::ARCH,
        model_dir.display(),
        chunk_file,
        packet_ms,
        inference_threads,
        hop
    );

    let mix = read_wav(Path::new(mix_path))?;
    let enroll_audio = read_wav(Path::new(enroll_path))?;
    let sample = fit_sample(&enroll_audio)?;
    let mut stream = Stream::new(&mut vl, &sample)?;
    let packet = SR * packet_ms / 1000;
    let started = Instant::now();
    let mut out = Vec::with_capacity(mix.len());
    for chunk in mix.chunks(packet) {
        out.extend(stream.push(&mut vl, chunk, 100)?);
    }
    out.extend(stream.flush(&mut vl)?);
    out.truncate(mix.len());
    let elapsed = started.elapsed().as_secs_f32();
    write_wav(Path::new(out_path), &out)?;
    let mut times = stream.run_times_ms.clone();
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p50 = times.get(times.len() / 2).copied().unwrap_or(0.0);
    let p95 = times
        .get((times.len() as f32 * 0.95) as usize)
        .copied()
        .unwrap_or(0.0);
    let max = times.last().copied().unwrap_or(0.0);
    let total_frames: usize = stream.run_frames.iter().sum();
    println!("duration_s={:.3}", mix.len() as f32 / SR as f32);
    println!("elapsed_s={:.3}", elapsed);
    println!("rtf={:.4}", elapsed / (mix.len() as f32 / SR as f32));
    println!("output_samples={} input_samples={}", out.len(), mix.len());
    println!(
        "inference_runs={} frames_processed={} p50_ms={:.2} p95_ms={:.2} max_ms={:.2}",
        times.len(),
        total_frames,
        p50,
        p95,
        max
    );
    Ok(())
}
