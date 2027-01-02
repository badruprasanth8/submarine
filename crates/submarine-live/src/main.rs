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
use std::time::Duration;
use submarine_core::{
    IsolationStream, OutputGain, PerformanceProfile, SAMPLE_RATE, VoxLock, detect_hardware,
    fit_enrollment_phrases, read_wav, resolve_available_chunk_file, resolve_profile_plan,
};

mod devices;
mod drift;
mod quality;
mod runloop;
mod speaker;
mod stream_io;
mod virtualmic;
mod worker;

use devices::{
    bluetooth_name_hint, choose_config, pactl_default_source_name, pactl_first_real_source,
    pactl_source_exists, pactl_source_is_bluetooth,
};
use quality::{InputCallbackStats, OutputStats};
use stream_io::{build_input, build_output};
use virtualmic::VirtualMic;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();

    // Speaker-side cleanup mode (issue #170): `submarine-live speaker
    // DURATION render_monitor_source physical_output_sink`. Independent of
    // the microphone pipeline — no enrollment, no voiceprint, noise
    // suppression only. The UI supervises it as a second process when the
    // user enables speaker cleanup.
    if args.get(1).map(String::as_str) == Some("speaker") {
        let seconds: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
        let input_source = args
            .get(3)
            .map(String::as_str)
            .unwrap_or("clearvoice_render.monitor")
            .to_string();
        let output_sink = args
            .get(4)
            .map(String::as_str)
            .unwrap_or("default")
            .to_string();
        if input_source == "clearvoice_render.monitor" {
            speaker::ensure_render_sink()?;
        }
        let stop = Arc::new(AtomicBool::new(false));
        // Without these handlers SIGTERM kills the process outright, which
        // skips the default-sink restore below and leaves the system audio
        // routed through the render sink forever (found in v0.7.5 QA).
        let _ = signal_hook::flag::register(signal_hook::consts::SIGTERM, stop.clone());
        let _ = signal_hook::flag::register(signal_hook::consts::SIGINT, stop.clone());
        // Parent-death signal: the UI's graceful stop path only runs when
        // the UI itself exits cleanly — a crash or SIGKILL skips every
        // destructor, so nobody is left to stop us and the system audio
        // stays routed through the render sink (found in v0.7.5 QA round
        // two). The kernel delivers us SIGTERM when the parent dies for
        // any reason, and the handlers above make that a clean shutdown.
        #[cfg(target_os = "linux")]
        unsafe {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            // If the parent already died before we registered, we have
            // been reparented and nobody will ever signal us again. The
            // UI passes its own pid so the check is exact — comparing
            // against 1 alone misses reparenting to a living subreaper
            // (systemd --user, container init).
            let parent_alive = match std::env::var("SUBMARINE_PARENT_PID")
                .ok()
                .and_then(|pid| pid.parse::<i32>().ok())
            {
                Some(expected) => libc::getppid() == expected,
                None => libc::getppid() != 1,
            };
            if !parent_alive {
                return Err(anyhow!(
                    "speaker cleanup aborted: parent died before startup"
                ));
            }
        }
        return speaker::run_speaker_cleanup(seconds, &input_source, &output_sink, stop);
    }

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
    // Voice-isolation strength as a fraction; the UI slider is 30..=100
    // percent. Values outside the range clamp rather than fail — a
    // hand-set environment variable is a power-user path.
    let strength: f32 = std::env::var("SUBMARINE_STRENGTH")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1.0f32)
        .clamp(0.0f32, 1.0f32);
    let neural_cleanup = std::env::var("SUBMARINE_NEURAL_CLEANUP")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("on"))
        .unwrap_or(false);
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
    // "auto" is enrollment-free operation: no voiceprint file needed — the
    // worker learns the dominant voice live and hot-installs isolation.
    let auto_enroll = enrollment_path == "auto";
    let enrollment_paths: Vec<&str> = if passthrough || auto_enroll {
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
    // Continual-learning continuity: in auto mode, a previously persisted
    // auto-learned voiceprint (SUBMARINE_AUTO_ENROLL path) initializes the
    // stream — full isolation from the first frame instead of re-learning
    // every launch — while the worker keeps refining and rewriting it.
    let auto_persist_path = std::env::var("SUBMARINE_AUTO_ENROLL").unwrap_or_default();
    let mut streams = Vec::new();
    if auto_enroll && !auto_persist_path.is_empty() {
        let persisted = Path::new(&auto_persist_path);
        if persisted.exists() {
            match read_wav(persisted).and_then(|audio| fit_enrollment_phrases(&audio)) {
                Ok(sample) => {
                    if let Some(model_ref) = model.as_mut() {
                        match IsolationStream::new(model_ref, &sample) {
                            Ok(stream) => {
                                streams.push(stream);
                                println!("autoenroll_state=resumed");
                            }
                            Err(err) => println!("autoenroll_resume_error={err}"),
                        }
                    }
                }
                Err(err) => println!("autoenroll_resume_error={err}"),
            }
        }
    }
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
    let (input_tx, input_rx) = rtrb::RingBuffer::<f32>::new((input_rate * 2) as usize);
    let output_capacity = (output_rate * 2) as usize;
    let (output_tx, output_rx) = rtrb::RingBuffer::<f32>::new(output_capacity);

    let prefill = output_rate as usize * prefill_ms / 1000;

    // Listen-to-yourself monitor (SUBMARINE_MONITOR=1): tee the isolated
    // output into the default output device so the user hears exactly what
    // the meeting hears — the trust loop competitors train their users
    // with. Guarded against monitoring into the virtual cable itself.
    let (monitor_stream, monitor_tx) = match std::env::var("SUBMARINE_MONITOR").ok().as_deref() {
        Some("1") => stream_io::build_monitor(&output_device, prefill),
        _ => (None, None),
    };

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
    // The boost exists to compensate isolation's level loss, so it scales
    // with the strength dial: unity at the denoise-only end, the full 2x
    // at full isolation.
    let gain = OutputGain::with_gain(1.0 + strength);
    let enrich = submarine_core::enrich::EnrichmentChain::from_environment();
    // No-filter mode still owes noise removal: the x7 model cannot run
    // without enrollment, so passthrough audio goes through classical
    // spectral suppression at the microphone's native rate instead of the
    // raw feed the mode shipped with.
    // Auto-enroll runs the worker at the model's 16 kHz rate even before
    // the voiceprint exists, so its pre-enrollment denoise path is tuned
    // for that rate, unlike passthrough's native-rate chain.
    let denoise = if passthrough {
        Some(submarine_core::denoise::SpectralNoiseSuppressor::new(
            input_rate,
        ))
    } else if auto_enroll {
        Some(submarine_core::denoise::SpectralNoiseSuppressor::new(16000))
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
    // Tuned aggressiveness, measured sweep in docs/cleanup-tradeoff.md:
    // the alpha-6 default cost 4-7 dB of clean-voice naturalness for
    // ~0.2 dB of audible leak benefit. 2.0/0.3 keeps most of the bed-noise
    // benefit at a third of the naturalness cost. The passthrough-mode
    // suppressor keeps the aggressive defaults — noise removal is its
    // entire job there.
    let isolation_postfilter = if !passthrough {
        Some(submarine_core::denoise::SpectralNoiseSuppressor::tuned(
            16000, 2.0, 0.3,
        ))
    } else {
        None
    };
    // At the lightest profile the overload advice cannot be "switch lighter"
    // — there is nowhere to go — so the message must say what actually helps.
    let already_lightest = matches!(profile, PerformanceProfile::Low);
    let worker_input = worker::WorkerInput {
        model,
        streams,
        input_rate,
        output_rate,
        frame_ms,
        prefill,
        worker_stop,
        worker_input_dropped,
        worker_callback_stats,
        gain,
        enrich,
        denoise,
        isolation_postfilter,
        strength,
        neural_cleanup,
        already_lightest,
        output_capacity,
        bluetooth_detected,
        auto_enroll,
        auto_persist_path: auto_persist_path.clone(),
        input_rx,
        output_tx,
        monitor: monitor_tx,
    };
    let worker = thread::spawn(move || worker::run_worker(worker_input));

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
    if let Some(stream) = &monitor_stream {
        stream.play()?;
    }
    println!("live_running seconds={seconds} frame_ms={frame_ms} prefill_ms={prefill_ms}");
    // Both streams are playing: tell the supervising UI the engine is
    // healthy. The final statistics line also contains device_state=active,
    // but embedded mid-line at shutdown — the UI parses whole-line prefixes,
    // so without this line the state never becomes active while running.
    println!("device_state=active");
    let device_lost = runloop::run_until_stop(
        seconds,
        &worker,
        &input_callback_stats,
        &output_stats,
        &stop,
    );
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
    use crate::drift::QueueDrift;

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
