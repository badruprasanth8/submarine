//! The processing worker: owns the pull-resample-infer-enrich-push loop
//! that turns raw microphone input into isolated output on its own thread.
//! Extracted from main.rs as part of the file-size decomposition — the
//! destructure at the top of `run_worker` deliberately uses the original
//! variable names so the loop body moved character-for-character.

use crate::drift::QueueDrift;
use crate::quality::{InputCallbackStats, InputQuality};
use crate::stream_io::push_output;
use anyhow::{Result, anyhow};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use submarine_core::{FixedOutputSincResampler, IsolationStream, OutputGain, SAMPLE_RATE, VoxLock};

/// Everything the worker needs from the device-resolution prelude —
/// moved, never shared, so the loop never contends with the outside.
/// Confidence-weighted window selection for enrollment refinement: score
/// 3-second windows of the extraction output by energy (windows where the
/// current voiceprint found strong target voice), then pull those windows
/// from the ORIGINAL mixture — extraction output itself recycles artifacts,
/// the mixture carries the true voice spectrum. Returns the built stream
/// and the sample it enrolled from, best-windows-first.
pub(crate) fn confidence_reenroll(
    model: &mut submarine_core::voxlock::VoxLock,
    input_snap: &[f32],
    out_snap: &[f32],
) -> Option<(submarine_core::voxlock::IsolationStream, Vec<f32>)> {
    use submarine_core::SAMPLE_RATE;
    let phrase = 3 * SAMPLE_RATE;
    let shared = input_snap.len().min(out_snap.len());
    let phrases_avail = (shared / phrase).min(5);
    if phrases_avail == 0 {
        return None;
    }
    let input_tail = &input_snap[input_snap.len() - phrases_avail * phrase..];
    let out_tail = &out_snap[out_snap.len() - phrases_avail * phrase..];
    let mut scored: Vec<(usize, f32)> = (0..phrases_avail)
        .map(|idx| {
            let begin = idx * phrase;
            let energy = out_tail[begin..begin + phrase]
                .iter()
                .map(|x| x * x)
                .sum::<f32>();
            (idx, energy)
        })
        .collect();
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let mut picked: Vec<usize> = scored.iter().map(|(idx, _)| *idx).collect();
    picked.sort_unstable();
    let mut sample = Vec::with_capacity(phrases_avail * phrase);
    for idx in picked {
        let begin = idx * phrase;
        sample.extend_from_slice(&input_tail[begin..begin + phrase]);
    }
    IsolationStream::new(model, &sample)
        .ok()
        .map(|stream| (stream, sample))
}

pub(crate) struct WorkerInput {
    pub(crate) model: Option<VoxLock>,
    pub(crate) streams: Vec<IsolationStream>,
    pub(crate) input_rate: u32,
    pub(crate) output_rate: u32,
    pub(crate) frame_ms: usize,
    pub(crate) prefill: usize,
    pub(crate) worker_stop: Arc<AtomicBool>,
    pub(crate) worker_input_dropped: Arc<AtomicU64>,
    pub(crate) worker_callback_stats: InputCallbackStats,
    pub(crate) gain: OutputGain,
    pub(crate) enrich: submarine_core::enrich::EnrichmentChain,
    pub(crate) denoise: Option<submarine_core::denoise::SpectralNoiseSuppressor>,
    pub(crate) isolation_postfilter: Option<submarine_core::denoise::SpectralNoiseSuppressor>,
    /// Voice-isolation strength 0.0..=1.0: the dial the whole niche
    /// converged on (docs/market-analysis.md). Blends the isolated signal
    /// with the spectrally denoised input — the endpoints are exactly the
    /// product's two existing modes, denoise-only and full isolation.
    pub(crate) strength: f32,
    /// Neural cleanup second stage (DeepFilterNet). Only wired when the
    /// output runs at 48 kHz; otherwise the worker logs and skips it.
    pub(crate) neural_cleanup: bool,
    pub(crate) already_lightest: bool,
    pub(crate) output_capacity: usize,
    pub(crate) bluetooth_detected: bool,
    /// Enrollment-free operation: start in denoise-only mode, learn the
    /// user's voiceprint silently from voice-dominant live speech (the
    /// industry dominant-speaker hypothesis — the user's voice is always
    /// the loudest at their own microphone), then hot-install the
    /// isolation stream mid-run. See docs/auto-enrollment.md.
    pub(crate) auto_enroll: bool,
    /// Where the continually refined auto-learned voiceprint persists
    /// (empty = no persistence). The file doubles as the next launch's
    /// starting voiceprint, so learning compounds across sessions.
    pub(crate) auto_persist_path: String,
    pub(crate) input_rx: rtrb::Consumer<f32>,
    pub(crate) output_tx: rtrb::Producer<f32>,
    /// Listen-to-yourself monitor: a second output tap into the user's
    /// headphones carrying exactly what the meeting receives. Independent
    /// ring and rate — the monitor device has its own clock.
    pub(crate) monitor: Option<(rtrb::Producer<f32>, u32)>,
}

pub(crate) type WorkerOutput = (
    Option<IsolationStream>,
    u64,
    u64,
    u64,
    u64,
    usize,
    usize,
    f64,
    InputQuality,
);

/// Speaker-verification presence gate state (docs/validation-report.md):
/// the extraction model can pass an interfering voice at full volume when
/// the enrolled speaker is absent, so energy cannot detect target absence
/// — but the embedded speaker identity can. The gate embeds sliding output
/// windows with CAM++, compares against the enrollment voiceprint by cosine
/// similarity, and silences output while the target is absent. Runs on the
/// worker thread OUTSIDE any audio callback; cadence is one inference per
/// hop of accumulated output (~80 ms per 2 s window on a modern core).
/// Worker-side handle to the verification thread. The CAM++ embedding
/// inference (~120ms per 3s window) runs OFF the audio worker thread — the
/// burst would otherwise block packet processing for several packet cadences
/// once a second and starve the bounded queues on weak hardware (issue #224,
/// AGENTS.md real-time rules). Windows go in through a bounded channel
/// (drop-when-full: a skipped hop is harmless at 1s cadence), gate decisions
/// come back through another; the worker applies only the latest level.
pub(crate) struct VerifyHandle {
    tx: std::sync::mpsc::SyncSender<Vec<f32>>,
    rx: std::sync::mpsc::Receiver<bool>,
    ring: std::collections::VecDeque<f32>,
    since_score: usize,
    level: f32,
}

// 3s windows: measured sharper target/interferer cosine separation than 2s
// (primary-confidence gap widens 0.48→0.56 on hard benchmark files) because
// speaker embeddings stabilize with context. 1s hop keeps per-core cost
// identical to the old 2s/0.5s pairing — inference work scales with window
// length divided by hop.
const VERIFY_WIN: usize = 3 * SAMPLE_RATE;
const VERIFY_HOP: usize = SAMPLE_RATE;

pub(crate) fn spawn_verify(model: &VoxLock, sample: &[f32]) -> Option<VerifyHandle> {
    let model_path = std::env::var("SUBMARINE_SV_MODEL")
        .unwrap_or_else(|_| "models/speaker-verification/campplus.onnx".to_string());
    if !std::path::Path::new(&model_path).exists() {
        eprintln!("verify_gate=off reason=model-missing path={model_path}");
        return None;
    }
    let environment = model.environment().clone();
    let sample = sample.to_vec();
    let (tx, rx_win) = std::sync::mpsc::sync_channel::<Vec<f32>>(2);
    let (tx_gate, rx) = std::sync::mpsc::sync_channel::<bool>(4);
    std::thread::spawn(move || {
        let verifier = submarine_core::speaker_verify::SpeakerVerifier::load(
            &environment,
            std::path::Path::new(&model_path),
        );
        let mut verifier = match verifier {
            Ok(v) => v,
            Err(err) => {
                eprintln!("verify_gate=off reason=load-failed {err}");
                return;
            }
        };
        // Multi-reference voiceprint (issue #238): a single embedding averaged
        // over the whole enrollment blurs phonetic clusters, so genuine target
        // windows score lower than they should. Measured on benchmark
        // embeddings: max-cosine over per-chunk references nearly doubles the
        // target cosine p10 floor (cc 0.143 -> 0.243, work 0.116 -> 0.196),
        // which directly reduces false closures on the target voice. Slide
        // 3 s windows at 1 s hop over the enrollment sample; cap the reference
        // count since the per-window cost is one extra dot product each.
        let mut references = Vec::new();
        let chunk = 3 * 16000;
        let hop = 16000;
        if sample.len() >= chunk + hop {
            let mut start = 0;
            while start + chunk <= sample.len() && references.len() < 12 {
                if let Ok(r) = verifier.embedding(&sample[start..start + chunk]) {
                    references.push(r);
                }
                start += hop;
            }
        }
        if references.is_empty() {
            match verifier.embedding(&sample) {
                Ok(r) => references.push(r),
                Err(err) => {
                    eprintln!("verify_gate=off reason=reference-failed {err}");
                    return;
                }
            }
        }
        println!("verify_gate=armed refs={}", references.len());
        let mut gate = submarine_core::speaker_verify::PresenceGate::new();
        let mut cal_samples: Vec<f32> = Vec::new();
        let mut cal_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(10));
        while let Ok(window) = rx_win.recv() {
            let emb = match verifier.embedding(&window) {
                Ok(e) => e,
                Err(_) => continue,
            };
            let c = references
                .iter()
                .map(|r| submarine_core::speaker_verify::cosine(&emb, r))
                .fold(f32::NEG_INFINITY, f32::max);
            let open = gate.update(c, 1000);
            if std::env::var("SUBMARINE_VERIFY_DEBUG").is_ok() {
                println!("verify_dbg cosine={c:.3} open={open}");
            }
            if let Some(deadline) = cal_until {
                if std::time::Instant::now() < deadline {
                    // Only open-gate samples reflect real target speech; a
                    // closed gate means silence or interferer, neither of
                    // which calibrates.
                    if open {
                        cal_samples.push(c);
                    }
                } else {
                    gate.calibrate(&cal_samples);
                    println!("verify_calibrated samples={}", cal_samples.len());
                    cal_until = None;
                }
            }
            // Full channel means the worker is somehow ahead — the newest
            // decision is the only one that matters, never block on it.
            let _ = tx_gate.try_send(open);
        }
    });
    Some(VerifyHandle {
        tx,
        rx,
        ring: std::collections::VecDeque::with_capacity(VERIFY_WIN + VERIFY_HOP),
        since_score: 0,
        level: 1.0,
    })
}

pub(crate) fn run_worker(input: WorkerInput) -> Result<WorkerOutput> {
    let WorkerInput {
        mut model,
        mut streams,
        input_rate,
        output_rate,
        frame_ms,
        prefill,
        worker_stop,
        worker_input_dropped,
        worker_callback_stats,
        mut gain,
        mut enrich,
        mut denoise,
        mut isolation_postfilter,
        strength,
        neural_cleanup,
        already_lightest,
        output_capacity,
        bluetooth_detected,
        auto_enroll,
        auto_persist_path,
        mut input_rx,
        mut output_tx,
        mut monitor,
    } = input;
    // Speaker-verification presence gate: default on for voice isolation,
    // disabled explicitly. The reference voiceprint is (re)built whenever
    // enrollment completes — auto-enrollment bootstrap and refinement both
    // feed it. Explicit file enrollment carries no audio into the worker
    // today, so the gate arms at the first bootstrap/refine event.
    let verify_enabled = !matches!(
        std::env::var("SUBMARINE_VERIFY_GATE").ok().as_deref(),
        Some("0") | Some("off")
    );
    let mut verify: Option<VerifyHandle> = None;
    let mut verify_smoothed: f32 = 1.0;
    // Passthrough keeps the microphone's native rate end to end so the
    // no-filter mode does not lose frequencies above 8 kHz. Auto-enroll
    // is the exception: it starts with no streams but must run at the
    // model's native 16 kHz from the first frame so the isolation stream
    // can be hot-installed mid-run without rebuilding the resamplers.
    let processing_rate = if streams.is_empty() && !auto_enroll {
        input_rate
    } else {
        SAMPLE_RATE as u32
    };
    let frame = processing_rate as usize * frame_ms / 1000;
    let mut input_resampler = FixedOutputSincResampler::new(input_rate, processing_rate, frame)?;
    let output_resample_ms: usize = std::env::var("OUTPUT_RESAMPLE_MS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(5);
    let output_frame = (output_rate as usize * output_resample_ms / 1000).max(4);
    let mut output_resampler =
        FixedOutputSincResampler::new(processing_rate, output_rate, output_frame)?;
    let mut neural_cleanup = if neural_cleanup {
        if output_rate == submarine_core::neural_cleanup::NEURAL_CLEANUP_RATE {
            match submarine_core::neural_cleanup::NeuralCleanup::new(30.0) {
                Ok(cleanup) => {
                    eprintln!(
                        "neural_cleanup=on delay_ms={}",
                        cleanup.delay_samples() * 1000 / output_rate as usize
                    );
                    Some(cleanup)
                }
                Err(err) => {
                    eprintln!("warning: neural cleanup unavailable, continuing without: {err}");
                    None
                }
            }
        } else {
            eprintln!(
                "warning: neural cleanup needs a 48 kHz output, got {output_rate} Hz — disabled"
            );
            None
        }
    } else {
        None
    };
    // With cleanup active the monitor taps the cleaned 48 kHz output —
    // the monitor promise is hearing exactly what the meeting hears.
    let monitor_input_rate = if neural_cleanup.is_some() {
        output_rate
    } else {
        processing_rate
    };
    let mut monitor_resampler = match &monitor {
        Some((_, monitor_rate)) => {
            let monitor_frame = (*monitor_rate as usize * output_resample_ms / 1000).max(4);
            Some(FixedOutputSincResampler::new(
                monitor_input_rate,
                *monitor_rate,
                monitor_frame,
            )?)
        }
        None => None,
    };
    let mut monitor_scratch = Vec::with_capacity(4096);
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
    // Blend state for the strength dial: both sides run through
    // SpectralNoiseSuppressor instances with identical windows, so the
    // streams carry the same reconstruction lag and stay mutually aligned;
    // the FIFOs absorb per-frame emission jitter and drain pairwise, so
    // the blend never depends on how either side chunks.
    let mut dry_denoise = if strength < 0.999 {
        Some(submarine_core::denoise::SpectralNoiseSuppressor::new(
            SAMPLE_RATE as u32,
        ))
    } else {
        None
    };
    let mut wet_fifo: std::collections::VecDeque<f32> = std::collections::VecDeque::new();
    let mut dry_fifo: std::collections::VecDeque<f32> = std::collections::VecDeque::new();
    let mut stats_last = Instant::now();
    let mut stats_samples = 0u64;
    let mut stats_sumsq = 0.0f64;
    let mut stats_callbacks = 0u64;
    let mut stats_clipped = 0u64;
    let mut output_sumsq = 0.0f64;
    let mut output_samples = 0u64;
    let mut stats_out_samples = 0u64;
    let mut stats_out_sumsq = 0.0f64;
    // Adaptive bypass (#225): interference evidence accumulator. The input
    // VAD watches the raw native-rate capture; when the verification gate is
    // closed (target absent) yet the input carries sustained speech, someone
    // else is talking — engagement holds for BYPASS_HOLD_MS afterwards.
    // Outside engagement the extraction output is replaced by the raw input:
    // measured in transcript space on the benchmark, phone-scenario quality
    // returns to raw-audio level while competing-speech scenarios are
    // unaffected because interference there is constant and engagement never
    // lapses. Startup begins engaged: leaking voices for the first seconds
    // of a call is worse than the extraction quality cost in a quiet room.
    let bypass_enabled = std::env::var("SUBMARINE_BYPASS")
        .map(|v| v != "0")
        .unwrap_or(true);
    let mut vad = if bypass_enabled {
        Some(submarine_core::InputVad::new(input_rate))
    } else {
        None
    };
    const BYPASS_HOLD: Duration = Duration::from_secs(15);
    const BYPASS_WARMUP: Duration = Duration::from_secs(20);
    let worker_started = Instant::now();
    let mut engaged_until: Option<Instant> = None;
    let mut bypass_gain = 0.0f32;
    let mut bypass_logged = false;
    let input_read_chunk = (input_rate as usize * frame_ms / 1000).max(1);
    let max_input_backlog = input_rate as usize
        * std::env::var("INPUT_BACKLOG_MS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(120usize)
        / 1000;

    // Auto-enrollment state: a rolling 15 s buffer of the 16 kHz input.
    // Every second the buffer is scanned for voice-dominant speech
    // (windows well above the noise floor — the dominant-speaker
    // hypothesis); once enough voice has accumulated, the loudest 3 s
    // phrases are enrolled exactly like an explicit enrollment and the
    // isolation stream is installed live. Upgrades rebuild with more
    // phrases as speech continues, silently raising isolation quality.
    let mut learn_buf: Vec<f32> = Vec::new();
    let learn_cap = SAMPLE_RATE * 30;
    // A resumed voiceprint (persisted auto-learning from a previous
    // session) starts with learning closed — the mixture-listening phase
    // is for the cold start only — while confidence refinement keeps
    // improving it. first_activation starts at worker start so refinement
    // collection begins immediately rather than after a fresh install.
    let resumed = auto_enroll && !streams.is_empty();
    let mut phrases_installed = if resumed { 5 } else { 0 };
    let mut learn_eval_samples = 0usize;
    let mut first_activation: Option<Instant> = if resumed { Some(Instant::now()) } else { None };
    // Bootstrap refinement: the first voiceprint is learned from the raw
    // mixture, so interferer speech and noise are baked into it (measured
    // live: interferer rejection -25 dBFS vs -42 dBFS for a clean explicit
    // enrollment). Once extraction runs, its OUTPUT is the target voice
    // with interferers already removed — re-enrolling from it yields a
    // much cleaner voiceprint (the self-conditioning loop the enrollment-
    // free TSE literature calls SESE). One refinement round, ~15 s of
    // extracted voice, applied ~20 s after activation.
    let mut boot_buf: Vec<f32> = Vec::new();
    let mut boot_input: Vec<f32> = Vec::new();
    let boot_cap = SAMPLE_RATE * 60;
    let boot_first = SAMPLE_RATE * 15;
    let mut last_refine = Instant::now();
    // Resumed voiceprints count as already bootstrapped: the first
    // re-enrollment is a refinement, not a cold-start bootstrap.
    let mut bootstrapped = resumed;
    // 30 s window: measured on continuous-speech mixes, ungated voice
    // density plateaus near 40%, so 15 s never reached the 5-phrase
    // enrollment quality ceiling; 30 s yields 4-5 phrases in practice.
    // Learning FREEZES 45 s after the first activation: without a freeze,
    // whoever speaks loudly near the mic later — a colleague, the meeting
    // itself — gets re-learned as the target voice (measured live: leak
    // test output rose to speech level during interferer-only playback
    // once upgrades had re-enrolled the interferers). The initial window
    // is protected by the dominant-speaker hypothesis: the user is the
    // one talking when they start using the app.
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

        if let Some(vad) = vad.as_mut() {
            vad.feed(&input_scratch);
        }

        converted.clear();
        let input_resample_started = Instant::now();
        input_resampler.process(&input_scratch, &mut converted)?;
        stage_input_resample += input_resample_started.elapsed();
        frame_input.extend_from_slice(&converted);

        while frame_input.len() >= frame {
            let frame_started = Instant::now();
            let input_frame: Vec<f32> = frame_input.drain(..frame).collect();
            input_quality.observe(&input_frame);
            let learning_open = auto_enroll
                && phrases_installed < 5
                && first_activation.is_none_or(|t| t.elapsed() < Duration::from_secs(45));
            if learning_open {
                learn_buf.extend_from_slice(&input_frame);
                if learn_buf.len() > learn_cap {
                    let excess = learn_buf.len() - learn_cap;
                    learn_buf.drain(..excess);
                }
                learn_eval_samples += input_frame.len();
                // Evaluate once per second of input rather than per frame.
                if learn_eval_samples >= SAMPLE_RATE && learn_buf.len() >= 3 * SAMPLE_RATE {
                    learn_eval_samples = 0;
                    // Voice-activity gate over 50 ms windows: voice must sit
                    // well above the noise floor, or the "voiceprint" would
                    // be learned from noise or far-end room sound.
                    let window = SAMPLE_RATE / 20;
                    let rms_series: Vec<f32> = learn_buf
                        .chunks(window)
                        .map(|chunk| {
                            (chunk.iter().map(|x| x * x).sum::<f32>() / chunk.len() as f32).sqrt()
                        })
                        .collect();
                    let mut sorted = rms_series.clone();
                    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                    let floor = sorted[sorted.len() / 5].max(1e-6);
                    let voice_windows = rms_series
                        .iter()
                        .filter(|&&rms| rms > floor * 2.0 && rms > 0.005)
                        .count();
                    let voice_secs = voice_windows as f32 * 0.05;
                    let target_phrases = (voice_secs as usize / 3).min(5);
                    if target_phrases > phrases_installed {
                        // Clean the learning buffer before enrollment:
                        // the voice-dominant frame selection in
                        // fit_enrollment_phrases cannot remove noise that
                        // overlaps the speech itself, and noisy enrollment
                        // measurably destroys interferer rejection (docs/
                        // noisy-enrollment.md: -11 dB at +10 dB SNR). The
                        // suppressor is streaming with a one-window lag —
                        // acceptable for a one-shot conditioning pass.
                        let mut suppressor =
                            submarine_core::denoise::SpectralNoiseSuppressor::new(16000);
                        let mut cleaned = Vec::with_capacity(learn_buf.len());
                        suppressor.process(&learn_buf, &mut cleaned);
                        let learn_source = if cleaned.len() >= 3 * SAMPLE_RATE {
                            &cleaned
                        } else {
                            &learn_buf
                        };
                        let enrolled_sample =
                            submarine_core::fit_enrollment_phrases(learn_source).ok();
                        if verify_enabled
                            && verify.is_none()
                            && let (Some(sample), Some(model_ref)) =
                                (enrolled_sample.as_ref(), model.as_ref())
                        {
                            verify = spawn_verify(model_ref, sample);
                        }
                        let enrolled = enrolled_sample.and_then(|sample| {
                            let model_ref = model.as_mut()?;
                            IsolationStream::new(model_ref, &sample).ok()
                        });
                        if let Some(stream) = enrolled {
                            streams.clear();
                            streams.push(stream);
                            if first_activation.is_none() {
                                first_activation = Some(Instant::now());
                            }
                            phrases_installed = target_phrases;
                            println!(
                                "autoenroll_state=active phrases={} voice_secs={:.1}",
                                phrases_installed, voice_secs
                            );
                        }
                    } else {
                        println!(
                            "autoenroll_state={} voice_secs={voice_secs:.1} target={target_phrases}",
                            if phrases_installed == 0 {
                                "learning"
                            } else {
                                "active"
                            }
                        );
                    }
                }
            }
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
            if auto_enroll
                && phrases_installed > 0
                && first_activation.is_some_and(|t| t.elapsed() > Duration::from_secs(4))
            {
                boot_buf.extend_from_slice(&rendered);
                boot_input.extend_from_slice(&input_frame);
                if boot_buf.len() > boot_cap {
                    let excess = boot_buf.len() - boot_cap;
                    boot_buf.drain(..excess);
                    boot_input.drain(..excess);
                }
                // Bootstrap at 15s of material; then continually refine
                // every 90s as more speech accumulates — more material
                // means a better chance of windows where the target voice
                // is clean of overlapping interferers, and enrollment
                // window cleanliness is the measured lever (docs/
                // model-comparison.md). Selection is confidence-weighted
                // from the original mixture, which does not recycle
                // extraction artifacts.
                let due_refine = bootstrapped
                    && boot_buf.len() >= SAMPLE_RATE * 30
                    && last_refine.elapsed() > Duration::from_secs(90);
                let due_bootstrap = !bootstrapped && boot_buf.len() >= boot_first;
                if due_bootstrap || due_refine {
                    let input_snap = boot_input.clone();
                    let out_snap = boot_buf.clone();
                    let mut refined_sample: Option<Vec<f32>> = None;
                    if let Some(model_ref) = model.as_mut()
                        && let Some((stream, sample)) =
                            confidence_reenroll(model_ref, &input_snap, &out_snap)
                    {
                        refined_sample = Some(sample.clone());
                        streams.clear();
                        streams.push(stream);
                        if !bootstrapped {
                            bootstrapped = true;
                            println!("autoenroll_state=bootstrapped");
                        } else {
                            println!("autoenroll_state=refined");
                        }
                        if verify_enabled
                            && let Some(sample) = refined_sample.take()
                            && let Some(m) = model.as_ref()
                        {
                            // The refined voiceprint replaces the reference — a
                            // stale reference would gate the very voice the
                            // refinement learned.
                            verify = spawn_verify(m, &sample);
                        }
                        last_refine = Instant::now();
                        if !auto_persist_path.is_empty() {
                            let path = std::path::Path::new(&auto_persist_path);
                            if let Some(parent) = path.parent() {
                                let _ = std::fs::create_dir_all(parent);
                            }
                            match submarine_core::write_wav_rate(path, &sample, SAMPLE_RATE as u32)
                            {
                                Ok(()) => println!("autoenroll_state=persisted"),
                                Err(err) => println!("autoenroll_persist_error={err}"),
                            }
                        }
                    }
                }
            }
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
                if let Some(dry) = dry_denoise.as_mut() {
                    // Strength dial: blend the isolated signal with the
                    // spectrally denoised input. Both sides passed through
                    // same-window suppressors, and the model's streaming
                    // contract keeps output positions equal to input
                    // positions, so the FIFO pairing is sample-aligned;
                    // during prefill the wet side simply emits nothing yet
                    // and the dry side waits in its queue.
                    let mut dry_out = Vec::new();
                    dry.process(&input_frame, &mut dry_out);
                    dry_fifo.extend(dry_out);
                    wet_fifo.extend(rendered.iter().copied());
                    let n = wet_fifo.len().min(dry_fifo.len());
                    let mut blended = Vec::with_capacity(n);
                    for _ in 0..n {
                        let w = wet_fifo.pop_front().unwrap_or(0.0);
                        let d = dry_fifo.pop_front().unwrap_or(0.0);
                        blended.push(strength * w + (1.0 - strength) * d);
                    }
                    rendered = blended;
                }
            }
            // Adaptive bypass: substitute the raw input for the extraction
            // output when no interference has been detected recently. The
            // extraction chain keeps running regardless — its streaming
            // state must stay warm for the moment engagement flips back.
            // Gate-closed regions are unaffected: the verify multiplication
            // below silences whatever is in `rendered`, passthrough or not.
            if let Some(vad) = vad.as_ref() {
                let now = Instant::now();
                let gate_closed = verify
                    .as_ref()
                    .map(|state| state.level == 0.0)
                    .unwrap_or(false);
                if gate_closed && vad.speech_probability(500) > 0.5 {
                    engaged_until = Some(now + BYPASS_HOLD);
                }
                if std::env::var("SUBMARINE_BYPASS_DEBUG").is_ok() {
                    println!(
                        "bypass_dbg gate_closed={} vad={:.2} engaged_until={} gain={:.2}",
                        gate_closed,
                        vad.speech_probability(500),
                        engaged_until.is_some_and(|u| now < u),
                        bypass_gain
                    );
                }
                let warming_up = now.duration_since(worker_started) < BYPASS_WARMUP;
                let engaged = warming_up
                    || engaged_until.is_some_and(|until| now < until)
                    || verify.is_none();
                // 30ms crossfade toward the target state — hard switches
                // click audibly, same lesson as the verify gate.
                let target = if engaged { 0.0 } else { 1.0 };
                // Transition diagnostics land in the engine log — the
                // diagnostics bundle then shows whether bypass was active
                // when a user reports a quality problem.
                let now_bypassed = target == 1.0;
                if now_bypassed != bypass_logged {
                    bypass_logged = now_bypassed;
                    println!(
                        "bypass={} vad_speech={:.2}",
                        if now_bypassed { "active" } else { "engaged" },
                        vad.speech_probability(500)
                    );
                }
                if rendered.len() == input_frame.len() {
                    let step = 1.0 / (SAMPLE_RATE as f32 * 0.030);
                    for (x, raw) in rendered.iter_mut().zip(input_frame.iter()) {
                        if bypass_gain < target {
                            bypass_gain = (bypass_gain + step).min(target);
                        } else if bypass_gain > target {
                            bypass_gain = (bypass_gain - step).max(target);
                        }
                        if bypass_gain > 0.001 {
                            *x = bypass_gain * raw + (1.0 - bypass_gain) * *x;
                        }
                    }
                }
            }
            // Target-presence gating on the 16 kHz isolation output, before
            // the output resample and BEFORE OutputGain normalization — the
            // gain makeup erases the level evidence downstream (measured,
            // docs/validation-report.md). Identity is unaffected by gain,
            // but the gate must still precede it so silenced regions stay
            // silent instead of being re-amplified.
            if !streams.is_empty()
                && let Some(state) = verify.as_mut()
            {
                for &x in rendered.iter() {
                    state.ring.push_back(x);
                }
                while state.ring.len() > VERIFY_WIN {
                    state.ring.pop_front();
                }
                state.since_score += rendered.len();
                if state.since_score >= VERIFY_HOP && state.ring.len() >= VERIFY_WIN {
                    state.since_score = 0;
                    let window: Vec<f32> = state.ring.iter().copied().collect();
                    // Drop-when-full: a skipped scoring hop is harmless at 1s
                    // cadence; blocking the packet loop is not.
                    let _ = state.tx.try_send(window);
                }
                // Apply only the newest gate decision.
                while let Ok(open) = state.rx.try_recv() {
                    state.level = if open { 1.0 } else { 0.0 };
                }
                // Smooth 10ms per-sample ramp toward the gate level — hard
                // discontinuities click audibly.
                let step = 1.0 / (SAMPLE_RATE as f32 * 0.010);
                // current smoothed gain travels in a running scalar
                // stored in the gate state level field semantics: level is
                // the TARGET; the smoothed value lives locally.
                // Use the ring-independent smoothing state on the worker.
                for x in rendered.iter_mut() {
                    if verify_smoothed < state.level {
                        verify_smoothed = (verify_smoothed + step).min(state.level);
                    } else if verify_smoothed > state.level {
                        verify_smoothed = (verify_smoothed - step).max(state.level);
                    }
                    *x *= verify_smoothed;
                }
            }
            rendered_output.clear();
            stage_inference += inference_started.elapsed();
            let output_resample_started = Instant::now();
            output_resampler.process(&rendered, &mut rendered_output)?;
            stage_output_resample += output_resample_started.elapsed();
            if let Some(cleanup) = neural_cleanup.as_mut() {
                let mut cleaned = Vec::with_capacity(rendered_output.len());
                cleanup.process(&rendered_output, &mut cleaned)?;
                rendered_output = cleaned;
            }
            gain.apply(&mut rendered_output);
            for &sample in &rendered_output {
                output_sumsq += (sample as f64) * (sample as f64);
                output_samples += 1;
            }
            output_dropped += push_output(&mut output_tx, &rendered_output) as u64;
            if let (Some((monitor_tx, _)), Some(monitor_resampler)) =
                (monitor.as_mut(), monitor_resampler.as_mut())
            {
                monitor_scratch.clear();
                if neural_cleanup.is_some() {
                    monitor_resampler.process(&rendered_output, &mut monitor_scratch)?;
                } else {
                    monitor_resampler.process(&rendered, &mut monitor_scratch)?;
                }
                gain.apply(&mut monitor_scratch);
                push_output(monitor_tx, &monitor_scratch);
            }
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
                        "warning: processing load is at {:.0}% of the frame budget; audio will glitch — switch to a lighter performance profile or turn off Extra voice cleanup in Settings",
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
            if let Some(ratio) = input_quality.voice_to_room_db() {
                println!("input_voice_to_room_db={ratio:.1}");
            }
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
}
