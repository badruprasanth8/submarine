//! Test-your-isolation capture/playback plumbing.

use crate::capture::Capture;
use crate::enrollment::resample_linear;
use cpal::traits::StreamTrait;
use std::sync::Arc;
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TestPhase {
    Idle,
    /// Engine was auto-started for the test; recording begins when it
    /// reports active, or fails back to idle after a timeout.
    WaitingEngine(std::time::Instant),
    Recording,
    Ready,
    PlayingOriginal,
    PlayingIsolated,
}

/// A/B test capture: the raw microphone and the virtual microphone
/// recording the same moment, so the contrast is the pipeline itself —
/// not two different performances.
pub(crate) struct TestCapture {
    pub(crate) raw: Capture,
    pub(crate) isolated: Capture,
    pub(crate) started: std::time::Instant,
}

/// Fire-and-forget playback of a mono buffer through the default output
/// device. `done` flips when the buffer end is reached so the UI can
/// return to the ready state without polling stream internals.
pub(crate) struct Playback {
    pub(crate) _stream: cpal::Stream,
    pub(crate) done: Arc<std::sync::atomic::AtomicBool>,
}

pub(crate) fn start_playback(samples: &[f32], source_rate: usize) -> anyhow::Result<Playback> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| anyhow::anyhow!("no default output device"))?;
    let supported = device.default_output_config()?;
    let out_rate = supported.sample_rate().0 as usize;
    let channels = supported.channels() as usize;
    let config: cpal::StreamConfig = supported.into();
    let audio = Arc::new(resample_linear(samples, source_rate, out_rate));
    let total = audio.len();
    let position = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let audio_cb = audio.clone();
    let position_cb = position.clone();
    let done_cb = done.clone();
    let stream = device.build_output_stream(
        &config,
        move |data: &mut [f32], _| {
            let mut pos = position_cb.load(std::sync::atomic::Ordering::Relaxed);
            for frame in data.chunks_mut(channels) {
                let sample = audio_cb.get(pos).copied().unwrap_or(0.0);
                for channel in frame.iter_mut() {
                    *channel = sample;
                }
                pos += 1;
            }
            position_cb.store(pos, std::sync::atomic::Ordering::Relaxed);
            if pos >= total {
                done_cb.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        },
        move |error| eprintln!("playback stream error: {error}"),
        None,
    )?;
    stream.play()?;
    Ok(Playback {
        _stream: stream,
        done,
    })
}
