//! Speaker-side cleanup pipeline (issue #170, docs/speaker-cleanup-design.md):
//! capture the virtual render sink's monitor — what meeting apps play —
//! suppress noise at the native rate, and forward cleaned audio to the
//! physical output device. No voiceprint isolation, no gate, no enrollment:
//! the remote party is the voice the user wants to hear.
//!
//! Threading rules match the mic path (AGENTS.md): callbacks only copy into
//! bounded rings; suppression and resampling run in the worker thread.

use crate::devices::choose_config;
use crate::drift::QueueDrift;
use crate::quality::{InputCallbackStats, OutputStats};
use crate::stream_io::{build_input, build_output, push_output};
use anyhow::{Result, anyhow};
use cpal::SampleFormat;
use cpal::traits::{HostTrait, StreamTrait};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use submarine_core::StreamingLinearResampler;
use submarine_core::denoise::SpectralNoiseSuppressor;

/// Creates the `clearvoice_render` null sink meeting apps output into, when
/// it does not already exist. Same lifecycle rules as the virtual microphone:
/// user-session pactl, orphaned modules vanish with the audio server.
pub(crate) fn ensure_render_sink() -> Result<()> {
    let exists = std::process::Command::new("pactl")
        .args(["list", "short", "sinks"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("clearvoice_render"))
        .unwrap_or(false);
    if exists {
        return Ok(());
    }
    let status = std::process::Command::new("pactl")
        .args([
            "load-module",
            "module-null-sink",
            "sink_name=clearvoice_render",
            "sink_properties=device.description=Submarine_Speaker",
        ])
        .status()?;
    if !status.success() {
        return Err(anyhow!(
            "pactl null-sink creation failed for clearvoice_render"
        ));
    }
    println!("speaker_sink=clearvoice_render created=true");
    Ok(())
}

fn pactl_default_sink() -> Option<String> {
    let output = std::process::Command::new("pactl")
        .args(["get-default-sink"])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let name = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if name.is_empty() { None } else { Some(name) }
}

fn pactl_set_default_sink(name: &str) {
    let _ = std::process::Command::new("pactl")
        .args(["set-default-sink", name])
        .status();
}

pub(crate) fn run_speaker_cleanup(
    seconds: u64,
    input_source: &str,
    output_sink: &str,
    worker_stop: Arc<AtomicBool>,
) -> Result<()> {
    // Krisp-parity routing: when cleaning speaker output, meeting apps must
    // actually PLAY into clearvoice_render. Promote it to the server default
    // sink so apps following the system default route there with zero manual
    // selection — exactly what the mic path does on Windows. The physical
    // output the cleaned audio forwards to is the default sink captured
    // BEFORE the switch; forwarding to the new default would loop the
    // pipeline output back into its own capture. The original default is
    // restored on exit, including the error paths that return early after
    // this point.
    let mut restore_sink: Option<String> = None;
    let output_sink = if input_source == "clearvoice_render.monitor" && output_sink == "default" {
        match pactl_default_sink() {
            Some(previous) if previous != "clearvoice_render" => {
                pactl_set_default_sink("clearvoice_render");
                println!("speaker_cleanup=default-sink-promoted previous:{previous}");
                restore_sink = Some(previous.clone());
                // Move already-playing streams onto the render sink so a
                // meeting in progress is cleaned without reconnecting.
                if let Ok(listing) = std::process::Command::new("pactl")
                    .args(["list", "short", "sink-inputs"])
                    .output()
                {
                    for line in String::from_utf8_lossy(&listing.stdout).lines() {
                        if let Some(id) = line.split_whitespace().next() {
                            let _ = std::process::Command::new("pactl")
                                .args(["move-sink-input", id, "clearvoice_render"])
                                .status();
                        }
                    }
                };
                previous
            }
            _ => output_sink.to_string(),
        }
    } else {
        output_sink.to_string()
    };
    let output_sink = output_sink.as_str();

    // Device routing through the PulseAudio environment must happen before
    // cpal spawns backend threads — same constraint as the mic path.
    if input_source != "default" {
        unsafe { std::env::set_var("PULSE_SOURCE", input_source) };
    }
    if output_sink != "default" {
        unsafe { std::env::set_var("PULSE_SINK", output_sink) };
    }

    let host = cpal::default_host();
    let input_device = host
        .default_input_device()
        .ok_or_else(|| anyhow!("no input device for render monitor capture"))?;
    let output_device = host
        .default_output_device()
        .ok_or_else(|| anyhow!("no output device for speaker playback"))?;

    // 48 kHz desired on both sides matching the mic path; choose_config
    // falls back to the device default when unsupported, so the actual
    // rates are read back from the negotiated configs below.
    let (input_config, input_format) = choose_config(&input_device, true, 48_000, 10)?;
    let (output_config, output_format) = choose_config(&output_device, false, 48_000, 40)?;
    let input_rate = input_config.sample_rate.0;
    let output_rate = output_config.sample_rate.0;
    println!(
        "speaker_cleanup=input_rate:{input_rate} output_rate:{output_rate} duration:{seconds}s"
    );

    // Bounded rings: two seconds each — never unbounded, drops counted.
    let (input_producer, mut input_consumer) =
        rtrb::RingBuffer::<f32>::new(input_rate as usize * 2);
    let (mut output_producer, output_consumer) =
        rtrb::RingBuffer::<f32>::new(output_rate as usize * 2);

    let input_dropped = Arc::new(AtomicU64::new(0));
    let stream_errors = Arc::new(AtomicU64::new(0));
    let callback_stats = InputCallbackStats::new();
    let output_stats = OutputStats::new();
    let output_started = Arc::new(AtomicBool::new(false));
    let prefill = (output_rate as usize) / 10; // 100 ms jitter buffer

    let input_stream = match input_format {
        SampleFormat::F32 => build_input::<f32>(
            &input_device,
            &input_config,
            input_producer,
            input_dropped.clone(),
            stream_errors.clone(),
            callback_stats.clone(),
        )?,
        SampleFormat::I16 => build_input::<i16>(
            &input_device,
            &input_config,
            input_producer,
            input_dropped.clone(),
            stream_errors.clone(),
            callback_stats.clone(),
        )?,
        format => return Err(anyhow!("unsupported input sample format {format}")),
    };
    let output_stream = match output_format {
        SampleFormat::F32 => build_output::<f32>(
            &output_device,
            &output_config,
            output_consumer,
            output_stats.clone(),
            output_started.clone(),
            prefill,
            stream_errors.clone(),
        )?,
        SampleFormat::I16 => build_output::<i16>(
            &output_device,
            &output_config,
            output_consumer,
            output_stats.clone(),
            output_started.clone(),
            prefill,
            stream_errors.clone(),
        )?,
        format => return Err(anyhow!("unsupported output sample format {format}")),
    };
    input_stream.play()?;
    output_stream.play()?;

    let worker = std::thread::spawn(move || {
        let mut suppressor = SpectralNoiseSuppressor::new(input_rate);
        let mut resampler = StreamingLinearResampler::new(input_rate, output_rate);
        let mut drift = QueueDrift::new(prefill, output_rate);
        let started = Instant::now();
        let mut last_drift = Instant::now();
        let chunk = (input_rate as usize) / 100; // 10 ms
        let mut input_buf = vec![0.0f32; chunk];
        let mut suppressed = Vec::new();
        let mut resampled = Vec::new();
        loop {
            if worker_stop.load(Ordering::Relaxed) {
                break;
            }
            if seconds > 0 && started.elapsed().as_secs() >= seconds {
                break;
            }
            // Pop up to one 10 ms chunk; sleep briefly when the render sink
            // is idle instead of spinning.
            let mut filled = 0usize;
            while filled < chunk {
                match input_consumer.pop() {
                    Ok(sample) => {
                        input_buf[filled] = sample;
                        filled += 1;
                    }
                    Err(_) => break,
                }
            }
            if filled == 0 {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            }
            suppressor.process(&input_buf[..filled], &mut suppressed);
            if suppressed.is_empty() {
                continue;
            }
            resampler.process(&suppressed, &mut resampled);
            suppressed.clear();
            push_output(&mut output_producer, &resampled);
            resampled.clear();
            let elapsed = last_drift.elapsed().as_secs_f64();
            if elapsed >= 0.5 {
                let correction = drift.update(output_producer.slots(), output_rate, elapsed);
                resampler.set_correction_ppm(correction);
                last_drift = Instant::now();
            }
        }
    });

    let result = worker.join();
    drop(input_stream);
    drop(output_stream);
    if let Some(previous) = restore_sink {
        // Only undo our own promotion. If the user picked a different
        // output device while cleanup was active, the default is no longer
        // the render sink — their newer choice wins over what was saved
        // at startup.
        if pactl_default_sink().as_deref() == Some("clearvoice_render") {
            pactl_set_default_sink(&previous);
            println!("speaker_cleanup=default-sink-restored");
        } else {
            println!("speaker_cleanup=default-sink-restore-skipped user-changed-device");
        }
    }
    println!(
        "speaker_cleanup=stopped input_dropped:{} underruns:{} stream_errors:{}",
        input_dropped.load(Ordering::Relaxed),
        output_stats.underruns.load(Ordering::Relaxed),
        stream_errors.load(Ordering::Relaxed),
    );
    result.map_err(|_| anyhow!("speaker cleanup worker panicked"))
}
