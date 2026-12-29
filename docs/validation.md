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

The first independent `submarine-live` implementation now demonstrates the same path without copying Hush AI's resampler or drift-controller implementation. A five minute virtual-device run on the development VM used the automatically selected balanced plan (`chunk_int8.ort`, 20 ms frames, one inference thread):

- Input format: 16 kHz mono through PulseAudio.
- Output format: 48 kHz mono through the virtual microphone path.
- Runtime: 304 seconds requested; 302.18 seconds processed.
- Input drops: 0.
- Output queue drops: 0.
- Output callback underruns: 3,198 samples, about 66.6 ms total over five minutes.
- Inference time: p50 3.16 ms, p95 8.80 ms, max 50.45 ms per 20 ms frame.

A shorter run with fixed 20 ms device buffers reported an output queue level of 15.9 ms minimum, 35.6 ms average, and 53.2 ms maximum, with 978 underrun samples (about 20 ms) over the roughly 10 seconds of processed input. Its envelope-onset estimate was 80 ms end-to-end through the virtual-device harness. That estimate includes device buffering and model startup behavior; it is a repeatable harness metric, not a precise cross-correlation measurement.

Very small requested buffers are not assumed to be valid: a rejected 5 ms input buffer is probed before startup and falls back to the backend default rather than failing the microphone stream. Buffer duration is calculated from the negotiated device rate, not merely the preferred rate.

This is not proof of production-ready platform behavior. Zoom/Teams desktop clients, real microphones, higher-quality resampling, precise latency measurement, and robust clock drift still need validation. The long-run counter evidence is promising, but waveform alignment/drift was not measured in that run.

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
