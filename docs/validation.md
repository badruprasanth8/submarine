# Validation evidence and gates

> **Current canonical evidence: [validation-report.md](validation-report.md)** —
> verified v0.7.0 results on Krisp's published 265-file benchmark
> (call-center WER 11.1% vs flagship 11.2%, leak 2.2 vs 2.9 words/min,
> speaker-verification gating validated end-to-end). This file is the
> milestone-gate history; the report is the living numbers.

Submarine proceeds only when each gate has measurable evidence. Polished UI and platform expansion should not outrun the audio proof.

## Evidence already established in the research spike

### Personalized target selection

The first lightweight candidate, `open-voicefilter-lite`, was rejected because changing the enrollment produced almost identical output. That proved it was not meaningfully using the target voice enrollment.

The VoxLock candidate passed an inversion test:

- Target enrollment extracted the target speaker.
- Female/interferer enrollment extracted the interfering speaker from the same mixture.
- Noise-only input produced much lower residual output.

This supports true target-speaker selection rather than ordinary denoising.

### Office mixture quality

A controlled office mixture included target speech, interfering speech, and keyboard/office noise.

| Variant | SI-SDR vs target | Inactive/background attenuation |
| --- | ---: | ---: |
| Raw mixture | 5.02 dB | 0 dB reference |
| RNNoise baseline | 2.80 dB | about -2.62 dB |
| x7 int8/q8mlp candidate | about 11.0 dB | about -14.5 to -14.8 dB |

The candidate clearly outperformed the lightweight baseline in this test, but the output still has compressed/hollow speech, hiss, and occasional musical artifacts.

### Rust/Python parity

After correcting PCM16 WAV scaling, the Rust streaming prototype matched the Python implementation almost exactly. This establishes that the model can be driven from Rust rather than requiring Python in production.

### Real-time Linux path

The validation spike demonstrated Rust streaming inference, Linux virtual microphone capture, and browser/WebRTC consumption of the virtual microphone.

The independent `submarine-live` implementation demonstrates the same path without copying Hush AI's resampler or drift-controller implementation. The current harness uses native 48 kHz mono input into Submarine's resampler and 48 kHz mono output through the virtual microphone path.

Three 10 second PI-controlled runs on the development VM were healthy:

- Input/output/stale queue drops: 0 in all three runs.
- Output callback underruns: 0 in all three runs.
- Envelope cross-correlation latency: 100–120 ms; envelope score 0.864–0.869.
- Output queue level: 50.6–53.8 ms average.
- Final drift correction: -27.9, 59.9, and 252.5 ppm.
- Inference time in the best current five minute run: p50 3.30 ms, p95 10.71 ms, max 36.07 ms per 20 ms frame.

A five minute native-rate run with the widened PI range still failed the long-duration gate: 302.34 seconds processed, 0 input drops, 22 output underruns, 5,858 output drops, and 181,062 stale-output drops (about 3.8 seconds of audio). The output queue repeatedly reached the 2 second ring capacity and final correction was 3,486 ppm. The output device itself requested only about 298.5 seconds of audio during the 304 second wall-clock run, while input processing remained close to realtime. This indicates a virtual-device clock mismatch on the order of one percent or more, far beyond normal hardware clock drift and outside the intended correction envelope.

This failure is important evidence, not something to hide. PulseAudio null sinks in this VM are therefore not a valid long-duration clock reference. Short runs prove the audio path, but Gate 3 cannot pass until the same test is run against real hardware or a PipeWire/ALSA loopback device with a realistic clock. The production design should continue to bound correction and drop/reset on extreme mismatch rather than hiding clock failure by allowing unbounded pitch/time distortion.

A PipeWire-native virtual source topology was also validated as a proof of path creation: `clearvoice_feed` is a PipeWire null sink and `clearvoice_microphone` is an `Audio/Source/Virtual` adapter node explicitly linked from the sink monitor. The browser/application-visible source exists, and the engine telemetry during a short run showed zero drops/underruns, about 120–140 ms measured latency, and inference p50 3.16 ms. However, the VM still has no real hardware clock driver; the PipeWire virtual graph processed only about 4.4 seconds in a 10 second wall-clock run and the input playback did not finish within its wall-clock bound. Therefore this validates PipeWire device creation and connectivity, not a passing end-to-end validation run or long-duration clock correctness. The harness now supports `LINUX_AUDIO_BACKEND=pulse` or `pipewire`; `pulse` remains the default for compatibility, and truncated input playback is treated as a harness failure rather than a pass.

The telemetry now distinguishes output callback frames from actually consumed frames so future runs can separate buffering silence from real device consumption. Very small requested buffers are not assumed to be valid: a rejected 5 ms input buffer is probed before startup and falls back to the backend default rather than failing the microphone stream. Buffer duration is calculated from the negotiated device rate, not merely the preferred rate.

The `Audio validation` GitHub Actions workflow automates the short Linux smoke path on every pull request. It generates deterministic speech-like fixtures, starts an isolated PulseAudio daemon, runs the virtual-microphone harness, enforces zero drops/underruns plus latency/envelope/inference budgets, runs the model benchmark matrix, and uploads captures/logs/metrics as artifacts. These fixtures are pipeline-validation signals, not production voice-quality evidence. The workflow still runs on virtual null-sink clocks, so hardware-gated long-duration drift validation remains separate.

This is not proof of production-ready platform behavior. Zoom/Teams desktop clients, real microphones, PipeWire behavior, precise latency measurement, and robust long-run clock recovery still need validation.

### Legacy CPU proxy

Microsoft ONNX Runtime uses CPU dispatch. A diagnostic copy was forced away from AVX exposure to approximate an SSE2-only fallback. On a 2.4 GHz Skylake VM core:

| Configuration | RTF | Median inference |
| --- | ---: | ---: |
| q8mlp x7, 40 ms frame, one thread | 0.23 | 10.1 ms per 40 ms frame |
| q8mlp x7, 20 ms frame, one thread | 0.30 | about 5.5 ms per 20 ms frame |
| q8mlp x7, two threads, 20 ms | 0.63 | worse due to synchronization overhead |
| int8 x7, 40 ms frame, one thread | 0.276 | 11.4 ms per 40 ms frame |

PassMark-based scaling for common Athlon II X2 processors suggests estimated q8mlp RTF roughly 0.23–0.39, with an added conservative workload-mismatch penalty. This is a proxy, not exact hardware proof.

## Gate 1: exact hardware feasibility

Required evidence:

- Exact CPU model and instruction flags.
- Benchmark result on the actual machine or a close physical proxy.
- q8mlp x7 RTF below 0.5 preferred; below 0.8 may be workable with careful isolation.
- RSS small enough to coexist with the user's meeting workload.

Gate result: **not complete**. Current proxy is promising.

## Gate 2: office voice quality

Required evidence:

- Real microphone recordings in the target office environment.
- Wired and wireless headset comparisons.
- Nearby speech suppression measurements.
- Target speech naturalness/artifact evaluation.
- Enrollment failure cases documented.

Gate result: **not complete**. Synthetic/office-file evidence is promising but insufficient.

## Gate 3: real-time call path

Required evidence:

- At least 5 minutes without accumulating drift or underruns.
- Browser/WebRTC and at least one real meeting client.
- End-to-end latency measured, including virtual device buffering.
- Bypass comparison available during testing.

Gate result: **partially demonstrated on Linux**, not production-validated.

## Gate 4: independent product implementation

Required evidence:

- No copied substantial Hush AI code.
- License inventory.
- Independent implementation of queues, drift handling, virtual device glue, and UI.

Gate result: **in progress by design**, not yet auditable because the production implementation does not exist.

## Acceptance principle

A feature is not “done” because it runs once. It is done when quality, latency, resource use, and failure behavior are measured and documented.

## Browser WebRTC end-to-end validation

`scripts/test-webrtc-live.sh` validates the same capture path browser-based
Zoom and Teams use: it plays the input mixture through the live pipeline while
a headless Chrome page records the `clearvoice_microphone` virtual source with
`getUserMedia` + `MediaRecorder` (browser processing constraints disabled).
`scripts/check-webrtc-capture.py` then requires sufficient capture duration,
non-silent audio, and envelope correlation with the input mixture, so the run
fails if the browser captured silence or the wrong device. This proves WebRTC
consumers can use the virtual microphone; it does not yet validate the actual
Zoom/Teams desktop clients.

## Offline quality validation

`scripts/test-offline-quality.sh` runs the enhancer offline over the
deterministic fixtures and `scripts/check-offline-quality.py` gates objective
metrics: interferer attenuation, noise attenuation, and enrolled-target
retention. SI-SDR is reported informationally only: the synthetic sources are
perfectly periodic, so lossy neural reconstruction is penalized far beyond
perceptual relevance. Reference measurements on the current fixtures:
interferer attenuation about -42 dB, noise attenuation about -27 dB, target
retention about +0.5 dB.

## Input quality warnings and device state

`submarine-live` analyzes input frames in the worker thread (never in the
real-time callback) and reports machine-parseable audio-chain health:

- `input_clipped_ratio`, `input_peak_dbfs`, `input_rms_dbfs`,
  `noise_floor_dbfs` — clipping, level, and noise-floor measurements.
- `input_warnings` — `clipping` when more than 0.1% of samples clip,
  `low_input_level` below -45 dBFS RMS, `high_noise_floor` above -35 dBFS.
- `input_stream_errors`/`output_stream_errors` and `device_state`
  (`active`/`degraded`) — stream callback errors, e.g. device loss mid-run.
  Honest state reporting is the first step of #28; automatic reconnection is
  tracked there separately.

Verified locally: clean mixture produces `input_warnings=none`; a 3x-amplified
clipped mixture produces `input_warnings=clipping`. These measurements feed
the tray UI's headset guidance in #26. Bluetooth/narrowband codec detection
requires OS-level device information and is tracked in that issue.
## Real-speech validation

`scripts/test-real-speech.sh` downloads public-domain speech clips from the
Open Speech Repository, builds an RMS-equalized competing-speaker mixture (the
hardest realistic case for a loud office), and runs the same offline quality
gates as the synthetic fixtures. Reference measurement on this VM:

| Metric | Real-speech result |
|---|---|
| SI-SDR improvement | +11.8 dB |
| Interferer attenuation | -26.5 dB |
| Noise attenuation | -26.6 dB |
| Target retention | +0.6 dB |

Unlike the perfectly periodic synthetic fixtures, SI-SDR here is meaningful:
+10 dB of improvement on real recorded speech with a same-level competing
talker is strong evidence the enrollment actually selects the user's voice.


### Bluetooth input detection

The engine prints `input_device_name` and `input_bluetooth_detected` at
startup and adds `bluetooth_bandwidth_risk` to `input_warnings` when the input
device is a Bluetooth headset. Rationale: HFP/HSP links carry microphone audio
in narrowband (8 kHz) or wideband (16 kHz) speech codecs, destroying the
bandwidth target-speaker isolation depends on. Detection is best-effort:
exact device names (`bluez`/`bluetooth`/`airpods`/`headset` heuristics) or the
PulseAudio `device.bus = bluetooth` property when capturing through the
`pulse` wrapper device. A wired or USB microphone is strongly recommended.
