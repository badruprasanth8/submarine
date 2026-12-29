# Submarine architecture

## Goal architecture

```text
physical microphone
  -> capture/resampling
  -> bounded input queue
  -> streaming target-speaker isolation worker
  -> voice enrichment chain
  -> bounded output queue
  -> virtual microphone device
  -> Zoom / Teams / browser / recorder
```

The audio callback must only move pre-existing samples. Inference, allocation-heavy work, logging, and device control belong outside the callback.

## Current implementation state

- `submarine-core` owns reusable streaming model state, enrollment execution, WAV IO, hardware detection, and the initial streaming resampler.
- `submarine-bench` is a thin offline benchmark over `submarine-core`.
- `submarine-live` uses `cpal` input/output callbacks plus bounded `rtrb` queues; inference runs only on the worker thread.
- The first resampler is a small streaming linear interpolator. It is adequate for smoke-testing the pipeline but must be replaced or validated against a higher-quality polyphase implementation before release.
- Linux test plumbing currently uses PulseAudio/PipeWire compatibility commands. Production PipeWire integration remains future work.

## Major components

### Capture layer

Responsibilities:

- Enumerate input devices.
- Capture mono or downmix to mono.
- Resample to the model operating rate.
- Use fixed-size frames, initially 20 ms or 40 ms.
- Detect device disconnects and clock drift.

Rust candidate libraries include `cpal` for capture and platform-specific virtual-device glue. Final selection should be benchmarked.

### Isolation engine

Responsibilities:

- Store enrolled target-speaker state locally.
- Convert input audio into model features.
- Run streaming target-speaker extraction.
- Maintain recurrent/model state across frames.
- Return exactly timed output samples.

Current validation candidate: `x7-longcall-fd64x4-h256` from the public VoxLock distilled variants. This is a candidate, not a permanent dependency decision.

### Voice enrichment

A small, bypassable chain after isolation:

```text
high-pass -> presence EQ -> compressor -> automatic gain control -> limiter
```

Every block must be independently testable. This chain should improve intelligibility without making artifacts worse.

### Virtual microphone

| Platform | Candidate implementation |
| --- | --- |
| Linux | PipeWire/PulseAudio virtual source |
| macOS | CoreAudio HAL AudioServerPlugIn |
| Windows | SysVAD/WaveRT virtual audio driver; signed virtual-cable fallback if necessary |

Windows driver signing and macOS notarization are product workstreams, not implementation details.

### Hardware acceleration layer

The application should expose a small internal inference abstraction:

```text
Model runtime request
  -> probe hardware and backend availability
  -> micro-benchmark candidate backend if ambiguous
  -> select backend
  -> verify output sanity and latency
  -> fall back safely on failure
```

Users should see simple modes such as `Battery`, `Balanced`, and `Best quality`, not backend implementation details.

## Processing modes

### Legacy mode

Intended for older dual-core machines:

- x7 q8mlp candidate first.
- One inference thread.
- 40 ms frames.
- No speaker-side cleanup.
- No transcription, translation, recording, or extra AI services.
- Lightweight tray UI.
- Cheaper fallback model only if x7 cannot sustain real-time.

### Balanced mode

Intended for ordinary modern laptops:

- x7 or better target-isolation model.
- 20 ms frames.
- Voice enrichment enabled.
- CPU SIMD/FP16 enabled automatically when beneficial.

### Best-quality mode

Intended for machines with sufficient CPU/GPU/NPU headroom:

- Larger or higher-quality isolation model.
- Lower latency where sustainable.
- Optional speaker-side cleanup.

## Latency budget

A practical conversational target should be below roughly 100–150 ms end to end, though lower is better. The budget must include:

- Input buffering.
- Model algorithmic latency.
- Inference time.
- Resampling.
- Virtual device buffering.
- OS and meeting-app buffering.

The prototype showed that model inference alone is only a small part of total end-to-end latency.

## Reliability rules

- Never glitch indefinitely when input/output clocks drift.
- Prefer bounded, audible-but-recoverable artifacts over unbounded latency growth.
- Count and expose input drops, output drops, underruns, and inference overruns.
- Fail closed to bypass rather than silently producing no microphone.
