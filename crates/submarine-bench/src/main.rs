use anyhow::{Result, anyhow};
use std::path::{Path, PathBuf};
use std::time::Instant;
use submarine_core::{
    IsolationStream, OutputGain, PerformanceProfile, SAMPLE_RATE, VoxLock, detect_hardware,
    fit_enrollment_phrases, read_wav, resolve_available_chunk_file, resolve_profile_plan,
    write_wav_rate,
};

fn normalized_path(path: &Path) -> PathBuf {
    if let Ok(canonical) = path.canonicalize() {
        return canonical;
    }
    if let (Some(parent), Some(file_name)) = (path.parent(), path.file_name())
        && let Ok(canonical_parent) = parent.canonicalize()
    {
        return canonical_parent.join(file_name);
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

fn output_checksum(samples: &[f32]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for sample in samples {
        for byte in sample.to_bits().to_le_bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    hash
}

#[cfg(target_os = "linux")]
fn peak_rss_kib() -> Option<u64> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|line| {
            line.strip_prefix("VmHWM:")?
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        })
}

#[cfg(target_os = "macos")]
fn peak_rss_kib() -> Option<u64> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    let result = unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) };
    if result != 0 {
        return None;
    }
    let usage = unsafe { usage.assume_init() };
    Some((usage.ru_maxrss as u64) / 1024)
}

#[cfg(target_os = "windows")]
fn peak_rss_kib() -> Option<u64> {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..unsafe { std::mem::zeroed() }
    };
    let result = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
    (result != 0).then_some((counters.PeakWorkingSetSize / 1024) as u64)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn peak_rss_kib() -> Option<u64> {
    None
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
    let hardware = detect_hardware();
    let profile = std::env::var("SUBMARINE_PROFILE")
        .ok()
        .and_then(|value| PerformanceProfile::parse(&value))
        .unwrap_or(PerformanceProfile::Auto);
    let plan = resolve_profile_plan(&hardware, profile);
    println!("performance_profile={}", profile.as_str());
    // Precedence matches submarine-live: explicit argument, then the FRAME_MS
    // environment override, then the profile/hardware plan.
    let packet_ms: usize = args
        .get(4)
        .and_then(|s| s.parse().ok())
        .or_else(|| std::env::var("FRAME_MS").ok().and_then(|s| s.parse().ok()))
        .unwrap_or(plan.frame_ms);

    let mut input_paths = vec![mix_path];
    input_paths.extend(enroll_path.split(',').map(str::trim));
    for input_path in input_paths {
        if same_file_path(Path::new(input_path), Path::new(out_path)) {
            return Err(anyhow!(
                "output path {} would overwrite input {}; choose a separate output file",
                out_path,
                input_path
            ));
        }
    }

    let dylib = submarine_core::runtime::resolve_ort_dylib();
    let model_dir = std::env::var("MODEL_DIR").unwrap_or_else(|_| "models/svd-7.49m".to_string());
    let chunk_file = std::env::var("CHUNK_FILE")
        .unwrap_or_else(|_| resolve_available_chunk_file(Path::new(&model_dir), plan.chunk_file));
    let inference_threads: usize = std::env::var("VOXLOCK_THREADS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(plan.inference_threads);
    let mut model = VoxLock::load(
        Path::new(&dylib),
        Path::new(&model_dir),
        &chunk_file,
        inference_threads,
    )?;

    println!("cpu={}", hardware.cpu_label);
    println!("logical_cores={}", hardware.logical_cores);
    if let Some(memory_kib) = hardware.total_memory_kib {
        println!("memory_total_mib={}", memory_kib / 1024);
    }
    println!("cpu_features={}", hardware.feature_csv());
    println!(
        "runtime_plan={} reason={} accelerator_candidates={}",
        plan.tier.as_str(),
        plan.reason,
        if plan.accelerator_candidates.is_empty() {
            "none".to_string()
        } else {
            plan.accelerator_candidates.join(",")
        }
    );
    println!(
        "target={} {} model_dir={} chunk_file={} packet_ms={} threads={} hop={}",
        hardware.os,
        hardware.arch,
        model_dir,
        chunk_file,
        packet_ms,
        inference_threads,
        model.hop()
    );

    let mix = read_wav(Path::new(mix_path))?;
    // Group mode (comma-separated enrollment files) runs one isolation
    // stream per member and sums outputs. Measured in docs/enrollment-modes.md:
    // averaging enrollment tensors creates a phantom voice, so parallel
    // streams are the correct union semantic — at multiplied CPU cost.
    // AUTO:<seconds> enrollment: learn the voiceprint from the first
    // seconds of the input mixture itself — exactly what the product's
    // zero-setup auto-enrollment does in production. Used by the Krisp
    // Voice Isolation benchmark harness so results measure the shipped
    // default experience rather than an idealized explicit enrollment.
    let auto_seconds: Option<f32> = enroll_path
        .strip_prefix("AUTO:")
        .and_then(|v| v.parse().ok());
    let enrollment_paths: Vec<&str> = enroll_path.split(',').collect();
    let mut streams = Vec::new();
    if let Some(seconds) = auto_seconds {
        let take = (seconds * SAMPLE_RATE as f32) as usize;
        let audio: Vec<f32> = mix.iter().take(take).copied().collect();
        let sample = fit_enrollment_phrases(&audio)?;
        streams.push(IsolationStream::new(&mut model, &sample)?);
        println!("auto_enrollment seconds={seconds}");
    } else {
        for path in &enrollment_paths {
            let audio = read_wav(Path::new(path.trim()))?;
            let sample = fit_enrollment_phrases(&audio)?;
            streams.push(IsolationStream::new(&mut model, &sample)?);
        }
    }
    if streams.len() > 1 {
        println!("group_enrollment members={}", streams.len());
    }
    let packet = SAMPLE_RATE * packet_ms / 1000;
    let started = Instant::now();
    let mut out: Vec<f32> = Vec::with_capacity(mix.len());
    for chunk in mix.chunks(packet) {
        let mut mixed_output: Option<Vec<f32>> = None;
        for stream in &mut streams {
            let member = stream.push(&mut model, chunk, 100)?;
            match &mut mixed_output {
                None => mixed_output = Some(member),
                Some(acc) => {
                    for (a, b) in acc.iter_mut().zip(member.iter()) {
                        *a += b;
                    }
                }
            }
        }
        out.extend(mixed_output.unwrap_or_default());
    }
    let mut flush_out: Option<Vec<f32>> = None;
    for stream in &mut streams {
        let member = stream.flush(&mut model)?;
        match &mut flush_out {
            None => flush_out = Some(member),
            Some(acc) => {
                for (a, b) in acc.iter_mut().zip(member.iter()) {
                    *a += b;
                }
            }
        }
    }
    if let Some(tail) = flush_out {
        out.extend(tail);
    }
    out.truncate(mix.len());
    // Optional cascade experiment: spectral suppression of the residual the
    // model leaves behind. Babble validation (docs/office-babble.md) shows
    // the extractor alone collapses to a few dB of interferer reduction when
    // several voices compete; the classical suppressor treats the sustained
    // babble bed as noise. Opt-in until measured end to end.
    if std::env::var("SUBMARINE_POST_DENOISE")
        .map(|value| matches!(value.as_str(), "1" | "on"))
        .unwrap_or(false)
    {
        let alpha: f32 = std::env::var("SUBMARINE_POST_ALPHA")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(6.0);
        let floor: f32 = std::env::var("SUBMARINE_POST_FLOOR")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.1);
        let mut suppressor = submarine_core::denoise::SpectralNoiseSuppressor::tuned(
            SAMPLE_RATE as u32,
            alpha,
            floor,
        );
        let mut denoised = Vec::with_capacity(out.len());
        suppressor.process(&out, &mut denoised);
        // Streaming latency means the tail is still inside the suppressor;
        // pad so metric alignment sees the same length. The lost fraction of
        // a second is negligible over multi-second fixtures.
        denoised.resize(out.len(), 0.0);
        out = denoised;
        println!("post_denoise=on");
    }
    // Speaker-verification presence gate (SUBMARINE_VERIFY_GATE=1): embed
    // sliding output windows with the CAM++ speaker-verification model and
    // compare against the enrollment voiceprint by cosine similarity. This
    // is the mechanism the benchmark decomposition proved necessary: energy
    // gating cannot detect target absence because extraction passes
    // interferers at full volume, but the embedded content is the wrong
    // voice (docs/validation-report.md — primary cosine ~0.8 vs interferer
    // pass-through ~0.35, clean separation even on catastrophic files).
    if std::env::var("SUBMARINE_VERIFY_GATE")
        .map(|v| matches!(v.as_str(), "1" | "on"))
        .unwrap_or(false)
    {
        let model_path = std::env::var("SUBMARINE_SV_MODEL")
            .unwrap_or_else(|_| "models/speaker-verification/campplus.onnx".to_string());
        match submarine_core::speaker_verify::SpeakerVerifier::load(
            model.environment(),
            std::path::Path::new(&model_path),
        ) {
            Ok(mut verifier) => {
                use submarine_core::speaker_verify::{PresenceGate, cosine};
                // Reference voiceprint: the enrollment window — for AUTO mode
                // the first 15s of input is exactly what enrollment consumed.
                let enroll_secs: f32 = enroll_path
                    .strip_prefix("AUTO:")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(15.0);
                let take = (enroll_secs * SAMPLE_RATE as f32) as usize;
                let reference = verifier.embedding(&mix[..take.min(mix.len())]);
                match reference {
                    Ok(reference) => {
                        let win = 2 * SAMPLE_RATE;
                        let hop = SAMPLE_RATE / 2;
                        let mut gate = PresenceGate::new();
                        // scores stamped at window-start sample index
                        let mut stamps: Vec<(usize, bool)> = Vec::new();
                        let mut st = 0usize;
                        while st + win <= out.len() {
                            if let Ok(e) = verifier.embedding(&out[st..st + win]) {
                                let c = cosine(&e, &reference);
                                let open = gate.update(c, 500);
                                if std::env::var("SUBMARINE_VERIFY_DEBUG").is_ok() {
                                    eprintln!(
                                        "verifycos t={:.1} c={c:.3} open={open}",
                                        st as f32 / SAMPLE_RATE as f32
                                    );
                                }
                                stamps.push((st, open));
                            }
                            st += hop;
                        }
                        // Envelope: gate state at each sample from the latest
                        // window covering it; 100ms raised-cosine ramps at
                        // transitions.
                        let ramp = SAMPLE_RATE / 10;
                        let mut env = vec![1.0f32; out.len()];
                        for (i, e) in env.iter_mut().enumerate() {
                            let mut covered = true;
                            for &(s0, open) in stamps.iter().rev() {
                                if s0 <= i {
                                    covered = open;
                                    break;
                                }
                            }
                            if i >= win {
                                *e = if covered { 1.0 } else { 0.0 };
                            }
                        }
                        // Smooth transitions
                        let mut smoothed = env.clone();
                        for i in 0..env.len() {
                            if i == 0 || env[i] == env[i - 1] {
                                continue;
                            }
                            let start = i.saturating_sub(ramp / 2);
                            let end = (i + ramp / 2).min(env.len());
                            let target = env[i];
                            let from = 1.0 - target;
                            for (k, item) in smoothed.iter_mut().enumerate().take(end).skip(start) {
                                let frac = (k - start) as f32 / (end - start).max(1) as f32;
                                *item = from + (target - from) * frac;
                            }
                        }
                        let open_frac = smoothed.iter().filter(|&&x| x > 0.5).count() as f32
                            / smoothed.len() as f32;
                        for (x, g) in out.iter_mut().zip(smoothed.iter()) {
                            *x *= *g;
                        }
                        println!(
                            "verify_gate=on open_frac={open_frac:.2} windows={}",
                            stamps.len()
                        );
                    }
                    Err(err) => eprintln!("verify gate reference embedding failed: {err}"),
                }
            }
            Err(err) => eprintln!("verify gate model load failed: {err}"),
        }
    }
    let mut gain = OutputGain::new();
    for frame in out.chunks_mut(1024) {
        gain.apply(frame);
    }
    // Offline full-chain mode (SUBMARINE_FULL_CHAIN=1): replicate the live
    // engine's exact post-extraction pipeline — enrichment, spectral
    // postfilter, resample to 48 kHz, neural cleanup — so audio-quality
    // comparisons can run without the real-time constraint. Live-rig
    // recordings on weak/shared VMs suffer overload dropouts that make the
    // product sound broken (input_dropped/underruns in the fixture logs);
    // offline processing isolates the chain's true sonic character.
    if std::env::var("SUBMARINE_FULL_CHAIN")
        .map(|value| matches!(value.as_str(), "1" | "on"))
        .unwrap_or(false)
    {
        let mut enrich = submarine_core::enrich::EnrichmentChain::from_environment();
        enrich.process(&mut out);
        let mut suppressor =
            submarine_core::denoise::SpectralNoiseSuppressor::new(SAMPLE_RATE as u32);
        let mut filtered = Vec::with_capacity(out.len());
        suppressor.process(&out, &mut filtered);
        filtered.resize(out.len(), 0.0);
        out = filtered;
        // Neural cleanup runs at 48 kHz — resample the 16 kHz chain output.
        let target_rate = submarine_core::neural_cleanup::NEURAL_CLEANUP_RATE as usize;
        let mut resampler = submarine_core::resample::FixedOutputSincResampler::new(
            SAMPLE_RATE as u32,
            target_rate as u32,
            target_rate / 100,
        )?;
        let mut upsampled = Vec::new();
        resampler.process(&out, &mut upsampled)?;
        let atten: f32 = std::env::var("SUBMARINE_CLEANUP_ATTEN")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(30.0);
        let mut cleanup = submarine_core::neural_cleanup::NeuralCleanup::new(atten)?;
        let mut cleaned = Vec::with_capacity(upsampled.len());
        cleanup.process(&upsampled, &mut cleaned)?;
        out = cleaned;
        println!("full_chain=on output_rate=48000");
    }
    let elapsed = started.elapsed().as_secs_f32();
    let write_rate = if std::env::var("SUBMARINE_FULL_CHAIN")
        .map(|value| matches!(value.as_str(), "1" | "on"))
        .unwrap_or(false)
    {
        48000
    } else {
        SAMPLE_RATE as u32
    };
    write_wav_rate(Path::new(out_path), &out, write_rate)?;

    let summary = streams[0].stats().summary();
    println!("duration_s={:.3}", mix.len() as f32 / SAMPLE_RATE as f32);
    println!("elapsed_s={:.3}", elapsed);
    println!(
        "rtf={:.4}",
        elapsed / (mix.len() as f32 / SAMPLE_RATE as f32)
    );
    println!("output_samples={} input_samples={}", out.len(), mix.len());
    println!("output_fnv1a64={:016x}", output_checksum(&out));
    match peak_rss_kib() {
        Some(kib) => println!("peak_rss_mib={}", kib / 1024),
        None => println!("peak_rss_mib=unsupported"),
    }
    println!(
        "inference_runs={} frames_processed={} p50_ms={:.2} p95_ms={:.2} max_ms={:.2}",
        summary.inference_runs,
        summary.frames_processed,
        summary.p50_ms,
        summary.p95_ms,
        summary.max_ms
    );
    Ok(())
}
