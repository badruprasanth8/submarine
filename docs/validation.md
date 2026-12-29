# Validation evidence and gates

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

The first independent `submarine-live` implementation now demonstrates the same path without copying Hush AI's resampler or drift-controller implementation. In a 20 second virtual-device smoke test on the development VM:

- Input format: 16 kHz mono through PulseAudio.
- Output format: 48 kHz mono through the virtual microphone path.
- Processed audio: 18.02 seconds (the test input itself did not occupy the full run).
- Input drops: 0.
- Output queue drops: 0.
- Output callback underruns: 3,150 samples, about 66 ms total over the 20 second run.
- Inference time: p50 4.88 ms, p95 14.76 ms, max 36.65 ms per 20 ms frame.
- Measured live onset was about 180 ms after playback began; the enhanced offline output itself starts about 140 ms after input onset, so queue/device buffering contributed roughly 40 ms in this harness.
- Fixed-alignment waveform correlation against the offline Rust output was high during the early speech portion (about 0.9–0.99 for the first several 0.5 second segments), then degraded as underrun gaps and clock drift accumulated.

This is not proof of production-ready platform behavior. Zoom/Teams desktop clients, long calls, real microphones, higher-quality resampling, and robust clock drift still need validation.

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
