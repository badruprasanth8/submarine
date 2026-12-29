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

The independent `submarine-live` implementation demonstrates the same path without copying Hush AI's resampler or drift-controller implementation. The current harness uses native 48 kHz mono input into Submarine's resampler and 48 kHz mono output through the virtual microphone path.

Three 10 second PI-controlled runs on the development VM were healthy:

- Input/output/stale queue drops: 0 in all three runs.
- Output callback underruns: 0 in all three runs.
- Envelope cross-correlation latency: 100–120 ms; envelope score 0.864–0.869.
- Output queue level: 50.6–53.8 ms average.
- Final drift correction: -27.9, 59.9, and 252.5 ppm.
- Inference time in the best current five minute run: p50 3.30 ms, p95 10.71 ms, max 36.07 ms per 20 ms frame.

A five minute native-rate run still failed the long-duration gate: 302.32 seconds processed, 0 input drops, 5 output underruns, 8,700 output drops, and 364,773 stale-output drops (about 7.6 seconds of audio). The output queue repeatedly reached the 2 second ring capacity and the PI correction saturated at 1,000 ppm. This failure is important evidence, not something to hide. The PulseAudio null-sink harness can have unstable virtual clock behavior that is not representative of real microphones or PipeWire, but the implementation still must prove bounded recovery before Gate 3 can pass.

The telemetry now distinguishes output callback frames from actually consumed frames so future runs can separate buffering silence from real device consumption. Very small requested buffers are not assumed to be valid: a rejected 5 ms input buffer is probed before startup and falls back to the backend default rather than failing the microphone stream. Buffer duration is calculated from the negotiated device rate, not merely the preferred rate.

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
