//! The run phase: continuous production supervision and timed validation
//! waits. Extracted from main.rs in the file-size decomposition — the
//! device-loss watchdogs here are the engine's only defense against
//! silent device disappearance, so they move verbatim.

use crate::quality::{InputCallbackStats, OutputStats};
use crate::worker::WorkerOutput;
use anyhow::Result;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

/// Runs until the stop flag, a worker death, or a device-loss watchdog
/// trip — whichever comes first. Returns true when a device was lost,
/// which tells the shutdown path to keep the virtual microphone loaded
/// for the supervised restart.
pub(crate) fn run_until_stop(
    seconds: u64,
    worker: &thread::JoinHandle<Result<WorkerOutput>>,
    input_callback_stats: &InputCallbackStats,
    output_stats: &OutputStats,
    stop: &Arc<AtomicBool>,
) -> bool {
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

    device_lost
}
