//! cpal input/output stream construction and output queue handling.

use crate::quality::{ClippingDetector, InputCallbackStats, OutputStats};
use anyhow::Result;
use cpal::traits::DeviceTrait;
use cpal::{FromSample, Sample, SampleFormat, SizedSample};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) fn build_input<T: SizedSample>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mut producer: rtrb::Producer<f32>,
    dropped: Arc<AtomicU64>,
    stream_errors: Arc<AtomicU64>,
    callback_stats: InputCallbackStats,
) -> Result<cpal::Stream>
where
    f32: FromSample<T>,
{
    let channels = config.channels as usize;
    let mut mono = [0.0f32; 2048];
    let mut detector = ClippingDetector::new(channels);
    Ok(device.build_input_stream(
        config,
        move |data: &[T], _| {
            let clipped_local = detector.observe(data, channels);
            callback_stats
                .total
                .fetch_add(data.len() as u64, Ordering::Relaxed);
            callback_stats
                .clipped
                .fetch_add(clipped_local, Ordering::Relaxed);
            for block in data.chunks(channels * mono.len()) {
                let mut count = 0usize;
                for frame in block.chunks_exact(channels) {
                    mono[count] = frame
                        .iter()
                        .map(|sample| f32::from_sample(*sample))
                        .sum::<f32>()
                        / channels as f32;
                    count += 1;
                }
                for &sample in &mono[..count] {
                    if producer.push(sample).is_err() {
                        dropped.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        },
        move |error| {
            stream_errors.fetch_add(1, Ordering::Relaxed);
            eprintln!("input stream error: {error}");
        },
        None,
    )?)
}

pub(crate) fn build_output<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mut consumer: rtrb::Consumer<f32>,
    stats: OutputStats,
    output_started: Arc<AtomicBool>,
    prefill: usize,
    stream_errors: Arc<AtomicU64>,
) -> Result<cpal::Stream> {
    let channels = config.channels as usize;
    Ok(device.build_output_stream(
        config,
        move |data: &mut [T], _| {
            if !output_started.load(Ordering::Acquire) {
                let queued = consumer.slots();
                if queued >= prefill {
                    output_started.store(true, Ordering::Release);
                } else {
                    stats
                        .callback_frames
                        .fetch_add((data.len() / channels) as u64, Ordering::Relaxed);
                    for sample in data.iter_mut() {
                        *sample = T::from_sample(0.0f32);
                    }
                    return;
                }
            }
            let callback_frames_len = data.len() / channels;
            let max_queued = prefill
                .saturating_mul(3)
                .max(prefill.saturating_add(callback_frames_len));
            let mut stale = consumer.slots().saturating_sub(max_queued);
            while stale > 0 {
                let count = stale.min(4096);
                let Ok(chunk) = consumer.read_chunk(count) else {
                    break;
                };
                let (first, second) = chunk.as_slices();
                let dropped = first.len() + second.len();
                chunk.commit_all();
                stats
                    .stale_drops
                    .fetch_add(dropped as u64, Ordering::Relaxed);
                stale = stale.saturating_sub(dropped);
            }
            for frame in data.chunks_mut(channels) {
                let frame_number = stats.callback_frames.fetch_add(1, Ordering::Relaxed) + 1;
                let sample = match consumer.pop() {
                    Ok(sample) => {
                        stats.consumed_frames.fetch_add(1, Ordering::Relaxed);
                        sample
                    }
                    Err(_) => {
                        if output_started.load(Ordering::Acquire) {
                            stats.underruns.fetch_add(1, Ordering::Relaxed);
                            stats
                                .first_underrun_frame
                                .fetch_min(frame_number, Ordering::Relaxed);
                            stats
                                .last_underrun_frame
                                .fetch_max(frame_number, Ordering::Relaxed);
                        }
                        output_started.store(false, Ordering::Release);
                        0.0
                    }
                };
                for output in frame {
                    *output = T::from_sample(sample.clamp(-1.0, 1.0));
                }
            }
        },
        move |error| {
            stream_errors.fetch_add(1, Ordering::Relaxed);
            eprintln!("output stream error: {error}");
        },
        None,
    )?)
}

pub(crate) fn push_output(producer: &mut rtrb::Producer<f32>, samples: &[f32]) -> usize {
    let mut offset = 0usize;
    let mut dropped = 0usize;
    while offset < samples.len() {
        let available = producer.slots();
        if available == 0 {
            dropped += samples.len() - offset;
            break;
        }
        let count = available.min(samples.len() - offset);
        match producer.write_chunk(count) {
            Ok(mut chunk) => {
                let (first, second) = chunk.as_mut_slices();
                first.copy_from_slice(&samples[offset..offset + first.len()]);
                second.copy_from_slice(
                    &samples[offset + first.len()..offset + first.len() + second.len()],
                );
                chunk.commit_all();
                offset += count;
            }
            Err(_) => {
                dropped += samples.len() - offset;
                break;
            }
        }
    }
    dropped
}
/// Builds the headphone-monitor tap: opens the default output device and
/// returns its stream plus the producer/rate the worker tees into. Returns
/// (None, None) — with a plain-logged reason — when monitoring is
/// impossible, because a missing monitor must never kill the engine.
pub(crate) fn build_monitor(
    meeting_device: &cpal::Device,
    prefill: usize,
) -> (Option<cpal::Stream>, Option<(rtrb::Producer<f32>, u32)>) {
    use cpal::traits::{DeviceTrait, HostTrait};
    // The engine pins PULSE_SINK process-wide to route the meeting output
    // into the virtual microphone — which would drag the monitor there too,
    // feeding the meeting a copy of itself. The pulse plugin reads the
    // variable at stream creation, so swap it to the server's real default
    // sink just for the monitor's construction. cpal opens no other streams
    // concurrently here, and the mutation is restored immediately after.
    let mut restore_sink: Option<String> = None;
    if cfg!(target_os = "linux") {
        if let Ok(output) = std::process::Command::new("pactl")
            .arg("get-default-sink")
            .output()
        {
            if output.status.success() {
                let sink = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if !sink.is_empty() {
                    unsafe {
                        restore_sink = std::env::var("PULSE_SINK").ok();
                        std::env::set_var("PULSE_SINK", &sink);
                    }
                }
            }
        }
    }
    let device = cpal::default_host().default_output_device();
    let Some(device) = device else {
        eprintln!("monitor disabled: no default output device");
        return (None, None);
    };
    let same_as_meeting = device
        .name()
        .ok()
        .zip(meeting_device.name().ok())
        .map(|(a, b)| a == b)
        .unwrap_or(false);
    if same_as_meeting {
        eprintln!("monitor disabled: default output is the virtual microphone itself");
        return (None, None);
    }
    let Ok(supported) = device.default_output_config() else {
        eprintln!("monitor disabled: could not read output device config");
        return (None, None);
    };
    let rate = supported.sample_rate().0;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let (tx, rx) = rtrb::RingBuffer::<f32>::new((rate * 2) as usize);
    let stats = OutputStats::new();
    let started = Arc::new(AtomicBool::new(false));
    let errors = Arc::new(AtomicU64::new(0));
    let stream = match format {
        SampleFormat::F32 => {
            build_output::<f32>(&device, &config, rx, stats, started, prefill, errors)
        }
        SampleFormat::I16 => {
            build_output::<i16>(&device, &config, rx, stats, started, prefill, errors)
        }
        SampleFormat::U16 => {
            build_output::<u16>(&device, &config, rx, stats, started, prefill, errors)
        }
        other => {
            eprintln!("monitor disabled: unsupported output format {other:?}");
            return (None, None);
        }
    };
    if cfg!(target_os = "linux") {
        unsafe {
            match restore_sink {
                Some(previous) => std::env::set_var("PULSE_SINK", previous),
                None => std::env::remove_var("PULSE_SINK"),
            }
        }
    }
    match stream {
        Ok(stream) => (Some(stream), Some((tx, rate))),
        Err(error) => {
            eprintln!("monitor disabled: could not open output stream: {error}");
            (None, None)
        }
    }
}
