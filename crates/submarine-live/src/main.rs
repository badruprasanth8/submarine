//! Submarine live engine: real-time voice isolation as a virtual microphone.
//!
//! Pipeline: capture mic -> resample to 16 kHz -> neural isolation (or
//! spectral suppression in no-filter mode) -> enrichment -> resample back
//! -> write into the virtual microphone feed that meeting apps open.
//!
//! Threading rules (AGENTS.md): audio callbacks only copy into bounded
//! queues — all inference, resampling, and enrichment happens in the worker
//! thread; overload drops are explicit and counted, never silent.
//! Device loss is detected by callback silence and recovered by restart;
//! the virtual microphone survives engine restarts so meeting capture
//! does not drop mid-call.

use anyhow::{Result, anyhow};
use cpal::SampleFormat;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use submarine_core::{
    FixedOutputSincResampler, IsolationStream, OutputGain, PerformanceProfile, SAMPLE_RATE,
    VoxLock, detect_hardware, fit_enrollment_phrases, read_wav, resolve_available_chunk_file,
    resolve_profile_plan,
};

mod devices;
mod drift;
mod quality;
mod stream_io;
mod virtualmic;

use devices::{
    bluetooth_name_hint, choose_config, pactl_default_source_name, pactl_first_real_source,
    pactl_source_exists, pactl_source_is_bluetooth,
};
use drift::QueueDrift;
use quality::{InputCallbackStats, InputQuality, OutputStats};
use stream_io::{build_input, build_output, push_output};
use virtualmic::VirtualMic;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let enrollment_path = args
        .get(1)
        .map(String::as_str)
        .unwrap_or("target_enroll.wav");
    let seconds: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(20);
    let input_source = args
        .get(3)
        .map(String::as_str)
        .unwrap_or("fake_mic_feed.monitor");
    let output_sink = args.get(4).map(String::as_str).unwrap_or("clearvoice_feed");

    // Input route validation and the PULSE_SOURCE override happen before any
    // cpal/PulseAudio threads exist: mutating the process environment while
    // audio threads are live is undefined behavior because C libraries call
    // getenv without synchronization. A saved route that no longer exists —
    // the unplugged-headset restart path — must not brick capture: PulseAudio
    // would either fail the stream or silently capture nothing while the
    // watchdog sees healthy callbacks. Validate against the server's actual
    // source list and fall back to the default the way the cpal-name path
    // already does.
    let input_source = if input_source != "default" && !pactl_source_exists(input_source) {
        eprintln!(
            "warning: input route '{input_source}' not found, falling back to system default"
        );
        "default"
    } else {
        input_source
    };
    if input_source != "default" {
        unsafe { std::env::set_var("PULSE_SOURCE", input_source) };
    }

    // Feedback-loop guard, evaluated here for the same thread-safety reason:
    // after a supervised restart the server default source can be
    // Submarine's own virtual microphone (newest source wins on several
    // servers), and capturing it loops processed output back as input while
    // the watchdog sees healthy callbacks. A PULSE_SOURCE already present in
    // the environment is an explicit capture route chosen outside Submarine;
    // the guard must not override it. The guard keys on the default-device
    // path only — an explicit SUBMARINE_INPUT_DEVICE means the user picked a
    // device and gets exactly that.
    let external_route = std::env::var("PULSE_SOURCE")
        .ok()
        .is_some_and(|value| !value.is_empty() && value != "@DEFAULT_SOURCE@");
    let explicit_device = std::env::var("SUBMARINE_INPUT_DEVICE")
        .ok()
        .is_some_and(|value| !value.is_empty());
    if input_source == "default" && !external_route && !explicit_device {
        let default_name = pactl_default_source_name().unwrap_or_default();
        if default_name.contains("clearvoice") {
            match pactl_first_real_source() {
                Some(real) => {
                    eprintln!(
                        "warning: default source '{default_name}' is Submarine's own output, capturing '{real}' instead"
                    );
                    unsafe { std::env::set_var("PULSE_SOURCE", &real) };
                }
                None => {
                    eprintln!(
                        "warning: no non-Submarine capture source available; input may be silent"
                    );
                }
            }
        }
    }
    let hardware = detect_hardware();
    let profile = std::env::var("SUBMARINE_PROFILE")
        .ok()
        .and_then(|value| PerformanceProfile::parse(&value))
        .unwrap_or(PerformanceProfile::Auto);
    let plan = resolve_profile_plan(&hardware, profile);
    println!("performance_profile={}", profile.as_str());
    let frame_ms: usize = std::env::var("FRAME_MS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(plan.frame_ms);
    let prefill_ms: usize = std::env::var("PREFILL_MS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(frame_ms * 2);

    let host = cpal::default_host();
    let requested_input = std::env::var("SUBMARINE_INPUT_DEVICE")
        .ok()
        .filter(|name| !name.is_empty());
    let named_input = match &requested_input {
        Some(name) => {
            let found = host
                .input_devices()?
                .find(|device| device.name().is_ok_and(|n| n == *name));
            match found {
                Some(device) => Some(device),
                None => {
                    // A saved device that no longer exists — typically
                    // unplugged, which is exactly the restart-after-device-
                    // loss path — must not brick capture. Fall through to the
                    // default selection so the supervised restart lands on a
                    // working microphone.
                    eprintln!(
                        "warning: saved input device '{name}' not found, falling back to system default"
                    );
                    None
                }
            }
        }
        None => None,
    };
    let input_device = if let Some(device) = named_input {
        device
    } else {
        let pulse_input = host
            .input_devices()?
            .find(|device| device.name().is_ok_and(|name| name == "pulse"));
        match (pulse_input, input_source) {
            (Some(device), _) => device,
            (None, "default") => host
                .default_input_device()
                .ok_or_else(|| anyhow!("no input device"))?,
            (None, name) => {
                return Err(anyhow!(
                    "named input route '{name}' requires the PulseAudio/PipeWire 'pulse' input device"
                ));
            }
        }
    };

    let input_device_name = input_device.name().unwrap_or_default();
    // For pulse capture the checked source is the explicit route when one is
    // given, otherwise the server default.
    let pulse_source = if input_device_name == "pulse" {
        if input_source == "default" {
            None
        } else {
            Some(input_source)
        }
    } else {
        None
    };
    let bluetooth_detected = bluetooth_name_hint(&input_device_name)
        || (input_device_name == "pulse" && pactl_source_is_bluetooth(pulse_source));
    println!(
        "input_device_name={} input_bluetooth_detected={}",
        input_device_name,
        if bluetooth_detected { "yes" } else { "no" }
    );
    if bluetooth_detected {
        eprintln!(
            "warning: bluetooth input detected — HFP/HSP codecs narrow the microphone \
             bandwidth and badly degrade voice isolation; a wired or USB mic is strongly \
             recommended"
        );
    }

    let mut virtual_mic = None;
    let output_sink = if output_sink == "virtual" && cfg!(not(target_os = "linux")) {
        // The user-session virtual microphone is implemented with
        // PulseAudio/PipeWire module-*/pw-cli objects, which exist only on
        // Linux. Elsewhere fall back to the default output with a clear
        // warning — the user should pick their virtual cable's playback
        // device explicitly instead.
        eprintln!(
            "warning: 'virtual' output requires Linux; using the default output device — select your virtual cable device explicitly"
        );
        "default"
    } else if output_sink == "virtual" {
        virtual_mic = Some(VirtualMic::create()?);
        // Give the audio server a moment to publish the new devices.
        thread::sleep(Duration::from_millis(300));
        "clearvoice_feed"
    } else {
        output_sink
    };
    if output_sink != "default" {
        unsafe { std::env::set_var("PULSE_SINK", output_sink) };
    }
    let output_host = cpal::default_host();
    let pulse_output = output_host
        .output_devices()?
        .find(|device| device.name().is_ok_and(|name| name == "pulse"));
    let output_device = match (pulse_output, output_sink) {
        (Some(device), _) => device,
        (None, "default") => output_host
            .default_output_device()
            .ok_or_else(|| anyhow!("no output device"))?,
        (None, name) => {
            // Non-Linux platforms have no 'pulse' device: resolve named
            // outputs directly so a virtual cable's playback side (e.g.
            // 'CABLE Input' on Windows) can be selected. This is the
            // user-mode half of the Windows/macOS virtual-mic design in
            // docs/virtual-devices.md.
            output_host
                .output_devices()?
                .find(|device| device.name().is_ok_and(|n| n == name))
                .ok_or_else(|| anyhow!("no output device named '{name}'"))?
        }
    };

    let input_buffer_ms: usize = std::env::var("INPUT_BUFFER_MS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(frame_ms);
    let output_buffer_ms: usize = std::env::var("OUTPUT_BUFFER_MS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(frame_ms);
    let input_device_rate: u32 = std::env::var("INPUT_DEVICE_RATE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(48_000);
    let (input_config, input_format) =
        choose_config(&input_device, true, input_device_rate, input_buffer_ms)?;
    let (output_config, output_format) =
        choose_config(&output_device, false, 48_000, output_buffer_ms)?;
    println!(
        "input={} {:?} format={:?}",
        input_device.name().unwrap_or_default(),
        input_config,
        input_format
    );
    println!(
        "output={} {:?} format={:?}",
        output_device.name().unwrap_or_default(),
        output_config,
        output_format
    );

    let dylib = submarine_core::runtime::resolve_ort_dylib();
    let model_dir = submarine_core::runtime::resolve_model_dir();
    let chunk_file = std::env::var("CHUNK_FILE")
        .unwrap_or_else(|_| resolve_available_chunk_file(Path::new(&model_dir), plan.chunk_file));
    let inference_threads: usize = std::env::var("VOXLOCK_THREADS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(plan.inference_threads);
    println!(
        "runtime_plan={} chunk_file={} frame_ms={} threads={} reason={}",
        plan.tier.as_str(),
        chunk_file,
        frame_ms,
        inference_threads,
        plan.reason
    );
    // Group mode: comma-separated enrollment files run one isolation stream
    // per member; outputs are summed. See docs/enrollment-modes.md for why
    // enrollment-tensor averaging is not viable.
    // "passthrough" is the group-no-filter mode: spectral noise suppression, no voice filtering.
    let passthrough = enrollment_path == "passthrough";
    let enrollment_paths: Vec<&str> = if passthrough {
        Vec::new()
    } else {
        enrollment_path.split(',').collect()
    };
    // Passthrough needs no neural model: the raw-microphone fallback must
    // still start when model files or the ONNX Runtime library are missing.
    let mut model = if passthrough {
        None
    } else {
        Some(VoxLock::load(
            Path::new(&dylib),
            Path::new(&model_dir),
            &chunk_file,
            inference_threads,
        )?)
    };
    let mut streams = Vec::new();
    for path in &enrollment_paths {
        let audio = read_wav(Path::new(path.trim()))?;
        let sample = fit_enrollment_phrases(&audio)?;
        let model_ref = model
            .as_mut()
            .ok_or_else(|| anyhow!("model required for enrollment"))?;
        streams.push(IsolationStream::new(model_ref, &sample)?);
    }
    if streams.len() > 1 {
        println!("group_enrollment members={}", streams.len());
    }

    let input_rate = input_config.sample_rate.0;
    let output_rate = output_config.sample_rate.0;
    let (input_tx, mut input_rx) = rtrb::RingBuffer::<f32>::new((input_rate * 2) as usize);
    let output_capacity = (output_rate * 2) as usize;
    let (mut output_tx, output_rx) = rtrb::RingBuffer::<f32>::new(output_capacity);
    let prefill = output_rate as usize * prefill_ms / 1000;

    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = stop.clone();
        let _ = signal_hook::flag::register(signal_hook::consts::SIGTERM, stop.clone());
        let _ = signal_hook::flag::register(signal_hook::consts::SIGINT, stop);
    }
    let output_started = Arc::new(AtomicBool::new(false));
    let input_dropped = Arc::new(AtomicU64::new(0));
    let input_callback_stats = InputCallbackStats::new();
    let worker_stop = stop.clone();
    let worker_input_dropped = input_dropped.clone();
    let worker_callback_stats = input_callback_stats.clone();
    let mut gain = OutputGain::new();
    let mut enrich = submarine_core::enrich::EnrichmentChain::from_environment();
    // No-filter mode still owes noise removal: the x7 model cannot run
    // without enrollment, so passthrough audio goes through classical
    // spectral suppression at the microphone's native rate instead of the
    // raw feed the mode shipped with.
    let mut denoise = if passthrough {
        Some(submarine_core::denoise::SpectralNoiseSuppressor::new(
            input_rate,
        ))
    } else {
        None
    };
    // Isolation mode gets the same suppressor as a post-filter on the model
    // output. Measured on the 4-talker 0 dB babble frontier: the residual
    // babble floor in speech pauses drops ~19 dB (-32.7 -> -51.4 dBFS) with
    // no speech-fidelity cost (SI-SDR +0.4 dB) — the constant "office soup"
    // between words is the dominant perceptual noise in crowded rooms, and
    // the extractor cannot remove it because it leaks through as nonstationary
    // low-level babble rather than a separable voice. Runs at the model's
    // native 16 kHz before the output resample. The suppressor is streaming
    // and adds one window of latency (~20 ms), documented in office-babble.
    let mut isolation_postfilter = if !passthrough {
        Some(submarine_core::denoise::SpectralNoiseSuppressor::new(16000))
    } else {
        None
    };
    // At the lightest profile the overload advice cannot be "switch lighter"
    // — there is nowhere to go — so the message must say what actually helps.
    let already_lightest = matches!(profile, PerformanceProfile::Low);
    let worker = thread::spawn(move || -> Result<_> {
        let mut model = model;
        let mut streams = streams;
        // Passthrough keeps the microphone's native rate end to end so the
        // no-filter mode does not lose frequencies above 8 kHz.
        let processing_rate = if streams.is_empty() {
            input_rate
        } else {
            SAMPLE_RATE as u32
        };
        let frame = processing_rate as usize * frame_ms / 1000;
        let mut input_resampler =
            FixedOutputSincResampler::new(input_rate, processing_rate, frame)?;
        let output_resample_ms: usize = std::env::var("OUTPUT_RESAMPLE_MS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(5);
        let output_frame = (output_rate as usize * output_resample_ms / 1000).max(4);
        let mut output_resampler =
            FixedOutputSincResampler::new(processing_rate, output_rate, output_frame)?;
        let mut drift = QueueDrift::new(
            prefill + output_rate as usize * frame_ms / 2000,
            output_rate,
        );
        let mut input_scratch = Vec::with_capacity(4096);
        let mut converted = Vec::with_capacity(4096);
        let mut frame_input = Vec::with_capacity(frame * 4);
        let mut rendered_output = Vec::with_capacity(frame * 8);
        let mut processed_samples = 0u64;
        let mut output_dropped = 0u64;
        let mut saw_rendered_output = false;
        let mut queue_observations = 0u64;
        let mut queue_sum = 0u64;
        let mut queue_min = usize::MAX;
        let mut queue_max = 0usize;
        let mut input_quality = InputQuality::new();
        let mut stats_last = Instant::now();
        let mut stats_samples = 0u64;
        let mut stats_sumsq = 0.0f64;
        let mut stats_callbacks = 0u64;
        let mut stats_clipped = 0u64;
        let mut output_sumsq = 0.0f64;
        let mut output_samples = 0u64;
        let mut stats_out_samples = 0u64;
        let mut stats_out_sumsq = 0.0f64;
        let input_read_chunk = (input_rate as usize * frame_ms / 1000).max(1);
        let max_input_backlog = input_rate as usize
            * std::env::var("INPUT_BACKLOG_MS")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(120usize)
            / 1000;

        let mut load_ema = -1.0f64;
        let mut stage_input_resample = std::time::Duration::ZERO;
        let mut stage_inference = std::time::Duration::ZERO;
        let mut stage_output_resample = std::time::Duration::ZERO;
        let mut stage_frames: u64 = 0;
        let mut load_windows = 0u64;
        let mut load_warned = false;
        while !worker_stop.load(Ordering::Acquire) {
            let available = input_rx.slots();
            if available == 0 {
                thread::park_timeout(Duration::from_millis(1));
                continue;
            }
            let mut stale = available.saturating_sub(max_input_backlog);
            while stale > 0 {
                let count = stale.min(4096);
                let Ok(chunk) = input_rx.read_chunk(count) else {
                    break;
                };
                let (first, second) = chunk.as_slices();
                let dropped = first.len() + second.len();
                chunk.commit_all();
                worker_input_dropped.fetch_add(dropped as u64, Ordering::Relaxed);
                stale = stale.saturating_sub(dropped);
            }
            let count = input_rx.slots().min(input_read_chunk);
            let Ok(chunk) = input_rx.read_chunk(count) else {
                thread::park_timeout(Duration::from_millis(1));
                continue;
            };
            input_scratch.clear();
            {
                let (first, second) = chunk.as_slices();
                input_scratch.extend_from_slice(first);
                input_scratch.extend_from_slice(second);
            }
            chunk.commit_all();

            converted.clear();
            let input_resample_started = Instant::now();
            input_resampler.process(&input_scratch, &mut converted)?;
            stage_input_resample += input_resample_started.elapsed();
            frame_input.extend_from_slice(&converted);

            while frame_input.len() >= frame {
                let frame_started = Instant::now();
                let input_frame: Vec<f32> = frame_input.drain(..frame).collect();
                input_quality.observe(&input_frame);
                let mut rendered: Option<Vec<f32>> = if streams.is_empty() {
                    let suppressor = denoise
                        .as_mut()
                        .ok_or_else(|| anyhow!("denoise missing for passthrough"))?;
                    let mut suppressed = Vec::new();
                    suppressor.process(&input_frame, &mut suppressed);
                    Some(suppressed)
                } else {
                    None
                };
                let inference_started = Instant::now();
                for stream in &mut streams {
                    let model_ref = model
                        .as_mut()
                        .ok_or_else(|| anyhow!("model missing for isolation stream"))?;
                    let member = stream.push(model_ref, &input_frame, 100)?;
                    match &mut rendered {
                        None => rendered = Some(member),
                        Some(acc) => {
                            for (a, b) in acc.iter_mut().zip(member.iter()) {
                                *a += b;
                            }
                        }
                    }
                }
                let mut rendered = rendered.unwrap_or_default();
                processed_samples += frame as u64;
                // Enrichment runs at the model's native 16 kHz before the
                // output resample because the chain coefficients assume that
                // rate. Passthrough runs at the microphone's native rate, so
                // its 16 kHz-tuned coefficients cannot apply there.
                if !streams.is_empty() {
                    enrich.process(&mut rendered);
                    if let Some(postfilter) = isolation_postfilter.as_mut() {
                        let mut filtered = Vec::new();
                        postfilter.process(&rendered, &mut filtered);
                        // The suppressor's output lags its input by one
                        // window; over a continuous stream the lengths
                        // converge. Keep the unfiltered tail implicit by
                        // only swapping when the filter actually emitted.
                        if !filtered.is_empty() {
                            rendered = filtered;
                        }
                    }
                }
                rendered_output.clear();
                stage_inference += inference_started.elapsed();
                let output_resample_started = Instant::now();
                output_resampler.process(&rendered, &mut rendered_output)?;
                stage_output_resample += output_resample_started.elapsed();
                gain.apply(&mut rendered_output);
                for &sample in &rendered_output {
                    output_sumsq += (sample as f64) * (sample as f64);
                    output_samples += 1;
                }
                output_dropped += push_output(&mut output_tx, &rendered_output) as u64;
                saw_rendered_output |= !rendered_output.is_empty();
                let queued = output_capacity.saturating_sub(output_tx.slots());
                if saw_rendered_output {
                    queue_observations += 1;
                    queue_sum += queued as u64;
                    queue_min = queue_min.min(queued);
                    queue_max = queue_max.max(queued);
                }
                let ppm = drift.update(
                    queued,
                    output_rate,
                    rendered.len() as f64 / processing_rate as f64,
                );
                output_resampler.set_correction_ppm(ppm);

                // Adaptive-load telemetry: whole-iteration cost versus the
                // frame budget, EMA-smoothed. Sustained RTF above 0.7 means
                // this machine cannot sustain the current profile — warn once
                // so the user (or the UI surfacing device_state) can drop to
                // a lighter profile instead of discovering choppy audio.
                let frame_budget = Duration::from_secs_f64(frame as f64 / processing_rate as f64);
                let cost = frame_started.elapsed().as_secs_f64() / frame_budget.as_secs_f64();
                load_ema = if load_ema < 0.0 {
                    cost
                } else {
                    0.95 * load_ema + 0.05 * cost
                };
                load_windows += 1;
                stage_frames += 1;
                if load_windows >= 250 && load_ema > 0.7 && !load_warned {
                    load_warned = true;
                    if already_lightest {
                        eprintln!(
                            "warning: processing load is at {:.0}% of the frame budget; audio will glitch — already at the lightest profile; closing other applications may help",
                            load_ema * 100.0
                        );
                    } else {
                        eprintln!(
                            "warning: processing load is at {:.0}% of the frame budget; audio will glitch — switch to a lighter performance profile",
                            load_ema * 100.0
                        );
                    }
                }
            }
            // Live windowed stats every ~2 s: the exit-time report is
            // cumulative and invisible until shutdown, so without this the
            // supervising UI can never show the input level or warnings
            // while they are actually happening.
            if stats_last.elapsed() >= Duration::from_secs(2) {
                let delta_samples = input_quality.samples - stats_samples;
                let delta_sumsq = input_quality.sumsq - stats_sumsq;
                stats_samples = input_quality.samples;
                stats_sumsq = input_quality.sumsq;
                stats_last = Instant::now();
                let windowed_rms = if delta_samples > 0 {
                    (delta_sumsq / delta_samples as f64).sqrt()
                } else {
                    0.0
                };
                let rms_dbfs = 20.0 * windowed_rms.max(1e-9).log10();
                println!("input_rms_dbfs={rms_dbfs:.1}");
                // The load number the UI surfaces as a live indicator —
                // visible performance honesty in the style users know from
                // competing products, and the same signal the automatic
                // stepdown logic already acts on.
                if load_ema >= 0.0 {
                    println!("load_pct={:.0}", load_ema * 100.0);
                }
                if stage_frames > 0 {
                    let frames_f = stage_frames as f64;
                    println!(
                        "stage_ms input_resample={:.2} inference={:.2} output_resample={:.2}",
                        stage_input_resample.as_secs_f64() * 1000.0 / frames_f,
                        stage_inference.as_secs_f64() * 1000.0 / frames_f,
                        stage_output_resample.as_secs_f64() * 1000.0 / frames_f,
                    );
                    stage_input_resample = std::time::Duration::ZERO;
                    stage_inference = std::time::Duration::ZERO;
                    stage_output_resample = std::time::Duration::ZERO;
                    stage_frames = 0;
                }
                let delta_out_samples = output_samples - stats_out_samples;
                let delta_out_sumsq = output_sumsq - stats_out_sumsq;
                stats_out_samples = output_samples;
                stats_out_sumsq = output_sumsq;
                let out_rms = if delta_out_samples > 0 {
                    (delta_out_sumsq / delta_out_samples as f64).sqrt()
                } else {
                    0.0
                };
                println!("output_rms_dbfs={:.1}", 20.0 * out_rms.max(1e-9).log10());
                let callback_total = worker_callback_stats.total.load(Ordering::Relaxed);
                let callback_clipped = worker_callback_stats.clipped.load(Ordering::Relaxed);
                let delta_callbacks = callback_total - stats_callbacks;
                let delta_clipped = callback_clipped - stats_clipped;
                stats_callbacks = callback_total;
                stats_clipped = callback_clipped;
                let clip_ratio = if delta_callbacks > 0 {
                    delta_clipped as f64 / delta_callbacks as f64
                } else {
                    0.0
                };
                let mut warnings = Vec::new();
                if bluetooth_detected {
                    warnings.push("bluetooth_bandwidth_risk");
                }
                if clip_ratio > 0.001 {
                    warnings.push("clipping");
                }
                if delta_samples > 0 && rms_dbfs < -45.0 {
                    warnings.push("low_input_level");
                }
                println!(
                    "input_warnings={}",
                    if warnings.is_empty() {
                        "none".to_string()
                    } else {
                        warnings.join(",")
                    }
                );
            }
        }
        Ok((
            streams.into_iter().next(),
            processed_samples,
            output_dropped,
            queue_observations,
            queue_sum,
            queue_min,
            queue_max,
            drift.correction(),
            input_quality,
        ))
    });

    let output_stats = OutputStats::new();
    let input_stream_errors = Arc::new(AtomicU64::new(0));
    let output_stream_errors = Arc::new(AtomicU64::new(0));
    let input_stream = match input_format {
        SampleFormat::F32 => build_input::<f32>(
            &input_device,
            &input_config,
            input_tx,
            input_dropped.clone(),
            input_stream_errors.clone(),
            input_callback_stats.clone(),
        )?,
        SampleFormat::I16 => build_input::<i16>(
            &input_device,
            &input_config,
            input_tx,
            input_dropped.clone(),
            input_stream_errors.clone(),
            input_callback_stats.clone(),
        )?,
        SampleFormat::U16 => build_input::<u16>(
            &input_device,
            &input_config,
            input_tx,
            input_dropped.clone(),
            input_stream_errors.clone(),
            input_callback_stats.clone(),
        )?,
        format => return Err(anyhow!("unsupported input format {format:?}")),
    };
    let output_stream = match output_format {
        SampleFormat::F32 => build_output::<f32>(
            &output_device,
            &output_config,
            output_rx,
            output_stats.clone(),
            output_started.clone(),
            prefill,
            output_stream_errors.clone(),
        )?,
        SampleFormat::I16 => build_output::<i16>(
            &output_device,
            &output_config,
            output_rx,
            output_stats.clone(),
            output_started.clone(),
            prefill,
            output_stream_errors.clone(),
        )?,
        SampleFormat::U16 => build_output::<u16>(
            &output_device,
            &output_config,
            output_rx,
            output_stats.clone(),
            output_started.clone(),
            prefill,
            output_stream_errors.clone(),
        )?,
        format => return Err(anyhow!("unsupported output format {format:?}")),
    };

    input_stream.play()?;
    output_stream.play()?;
    println!("live_running seconds={seconds} frame_ms={frame_ms} prefill_ms={prefill_ms}");
    // Both streams are playing: tell the supervising UI the engine is
    // healthy. The final statistics line also contains device_state=active,
    // but embedded mid-line at shutdown — the UI parses whole-line prefixes,
    // so without this line the state never becomes active while running.
    println!("device_state=active");
    let mut device_lost = false;
    if seconds == 0 {
        // Continuous production mode: run until SIGTERM/SIGINT sets the stop
        // flag, and propagate worker failure instead of emitting silence.
        // Device-loss watchdog: an unplugged microphone stops delivering
        // input callbacks without any error on several audio servers, so the
        // engine would emit silence forever. Five seconds without a single
        // input callback means the capture route is dead; exit non-zero so
        // the supervising app can restart onto whatever device is now the
        // default rather than leaving the call silent.
        let mut last_callback_total = 0u64;
        let mut callbacks_seen = false;
        let mut silent_ticks = 0u32;
        let mut last_output_total = 0u64;
        let mut output_seen = false;
        let mut output_silent_ticks = 0u32;
        while !stop.load(Ordering::Acquire) {
            thread::sleep(Duration::from_millis(500));
            if worker.is_finished() {
                // Fall through to the normal join below, which propagates the
                // worker's error instead of emitting silence forever.
                eprintln!("worker exited unexpectedly in continuous mode");
                break;
            }
            let total = input_callback_stats.total.load(Ordering::Relaxed);
            if total > 0 {
                callbacks_seen = true;
            }
            if callbacks_seen {
                if total == last_callback_total {
                    silent_ticks += 1;
                } else {
                    silent_ticks = 0;
                    last_callback_total = total;
                }
                if silent_ticks >= 10 {
                    eprintln!(
                        "input device lost: no capture callbacks for five seconds, exiting for supervised restart"
                    );
                    device_lost = true;
                    break;
                }
            }
            // Same watchdog on the playback side: an unplugged USB output or
            // a vanished virtual-cable endpoint stops output callbacks just
            // as silently as capture stops on the input side, and the engine
            // would otherwise run healthy-looking while nothing audible or
            // routable comes out.
            let output_total = output_stats.callback_frames.load(Ordering::Relaxed);
            if output_total > 0 {
                output_seen = true;
            }
            if output_seen {
                if output_total == last_output_total {
                    output_silent_ticks += 1;
                } else {
                    output_silent_ticks = 0;
                    last_output_total = output_total;
                }
                if output_silent_ticks >= 10 {
                    eprintln!(
                        "output device lost: no playback callbacks for five seconds, exiting for supervised restart"
                    );
                    device_lost = true;
                    break;
                }
            }
        }
    } else {
        // Interruptible timed sleep: SIGTERM should end the run promptly even
        // in validation mode rather than waiting out the full deadline.
        let deadline = std::time::Instant::now() + Duration::from_secs(seconds);
        while std::time::Instant::now() < deadline && !stop.load(Ordering::Acquire) {
            thread::sleep(Duration::from_millis(100));
        }
    }
    stop.store(true, Ordering::Release);
    drop(input_stream);
    drop(output_stream);
    if let Some(mic) = &mut virtual_mic {
        if device_lost {
            // A restart is coming: keep the virtual microphone loaded so the
            // meeting app's capture stream survives the gap, and let the next
            // engine instance adopt it instead of recreating it.
            eprintln!("keeping virtual microphone loaded for supervised restart");
        } else {
            mic.unload();
        }
    }
    let (
        stream,
        processed_samples,
        output_dropped,
        queue_observations,
        queue_sum,
        queue_min,
        queue_max,
        final_correction_ppm,
        input_quality,
    ) = worker.join().map_err(|_| anyhow!("worker panicked"))??;
    let summary = stream
        .as_ref()
        .map(|s| s.stats().summary())
        .unwrap_or_default();
    println!(
        "processed_s={:.3}",
        processed_samples as f32 / SAMPLE_RATE as f32
    );
    println!(
        "input_dropped={} output_dropped={} stale_output_dropped={} output_underruns={} output_callbacks={} output_consumed={}",
        input_dropped.load(Ordering::Relaxed),
        output_dropped,
        output_stats.stale_drops.load(Ordering::Relaxed),
        output_stats.underruns.load(Ordering::Relaxed),
        output_stats.callback_frames.load(Ordering::Relaxed),
        output_stats.consumed_frames.load(Ordering::Relaxed)
    );
    let first_underrun = output_stats.first_underrun_frame.load(Ordering::Relaxed);
    if first_underrun != u64::MAX {
        println!(
            "output_underrun_window_s first={:.3} last={:.3}",
            first_underrun as f64 / output_rate as f64,
            output_stats.last_underrun_frame.load(Ordering::Relaxed) as f64 / output_rate as f64
        );
    }
    if queue_observations > 0 {
        let average = queue_sum as f64 / queue_observations as f64;
        println!(
            "output_queue_ms min={:.1} avg={:.1} max={:.1}",
            queue_min as f64 * 1000.0 / output_rate as f64,
            average * 1000.0 / output_rate as f64,
            queue_max as f64 * 1000.0 / output_rate as f64
        );
        println!("drift_correction_ppm={final_correction_ppm:.1}");
    }
    let input_errors = input_stream_errors.load(Ordering::Relaxed);
    let output_errors = output_stream_errors.load(Ordering::Relaxed);
    println!(
        "input_stream_errors={} output_stream_errors={} device_state={}",
        input_errors,
        output_errors,
        if input_errors + output_errors > 0 {
            "degraded"
        } else {
            "active"
        }
    );
    let (input_rms_dbfs, input_peak_dbfs, clipped_ratio, noise_floor_dbfs, warnings) =
        input_quality.report(
            input_callback_stats.total.load(Ordering::Relaxed),
            input_callback_stats.clipped.load(Ordering::Relaxed),
            bluetooth_detected,
        );
    println!(
        "input_rms_dbfs={input_rms_dbfs:.1} input_peak_dbfs={input_peak_dbfs:.1} input_clipped_ratio={clipped_ratio:.5} noise_floor_dbfs={noise_floor_dbfs:.1}"
    );
    println!(
        "input_warnings={}",
        if warnings.is_empty() {
            "none".to_string()
        } else {
            warnings.join(",")
        }
    );
    println!(
        "inference_runs={} frames_processed={} p50_ms={:.2} p95_ms={:.2} max_ms={:.2}",
        summary.inference_runs,
        summary.frames_processed,
        summary.p50_ms,
        summary.p95_ms,
        summary.max_ms
    );
    if device_lost {
        // Stats print first so the supervisor log records the final state,
        // then a non-zero exit tells it this was a device failure worth
        // restarting from rather than a clean shutdown.
        return Err(anyhow!("input device lost during capture"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::QueueDrift;

    #[test]
    fn drift_controller_tracks_realistic_clock_skew() {
        let rate = 48_000u32;
        let target_samples = 2_400usize;
        for skew_ppm in [-1_200.0, -400.0, 400.0, 1_200.0] {
            let mut controller = QueueDrift::new(target_samples, rate);
            let mut queued_seconds = target_samples as f64 / rate as f64;
            for _ in 0..15_000 {
                let observed = (queued_seconds * rate as f64).round() as usize;
                let correction = controller.update(observed, rate, 0.020);
                queued_seconds +=
                    0.020 * ((1.0 + skew_ppm * 1e-6) / (1.0 + correction * 1e-6) - 1.0);
            }
            let target_seconds = target_samples as f64 / rate as f64;
            assert!(
                (queued_seconds - target_seconds).abs() < 0.001,
                "skew={skew_ppm} queued={queued_seconds}"
            );
            assert!(
                (controller.correction() - skew_ppm).abs() < 50.0,
                "skew={skew_ppm} correction={}",
                controller.correction()
            );
        }
    }
}
