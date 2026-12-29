# Echo cancellation research (issue #29)

## Problem

If meeting audio plays through loudspeakers, the microphone re-captures the
far-end voices. Speaker-isolation alone cannot fix this: the echo *is* the
far-end speaker's voice, and it arrives correlated with what is playing out.
Only acoustic echo cancellation (AEC), which uses the outgoing speaker signal
as a reference, can remove it.

## What exists

| Option | License | Notes |
|---|---|---|
| WebRTC AEC3 / AECM (`webrtc-audio-processing`) | BSD-3 | Battle-tested; used by PulseAudio/PipeWire and browsers. Rust crate bindings exist (`webrtc-audio-processing`). |
| SpeexDSP echo canceller | BSD | Older, lower quality than AEC3. |
| OS-provided AEC | platform | Windows Voice Clarity/Teams and macOS Voice Isolation apply their own; browsers apply WebRTC AEC when `echoCancellation: true`. |

## Key constraints

1. **Reference signal access**: AEC needs the exact samples sent to the speakers,
   time-aligned with the microphone. In Submarine's mic-only pipeline we never
   see the far-end signal, so AEC is impossible unless we also sit in the
   playback path (see incoming-audio-cleanup.md).
2. **Clock drift**: mic and speaker run on different clocks on real hardware;
   AEC3 handles drift internally but needs a consistent duplex stream.
3. **CPU cost**: AEC3 adds roughly RNNoise-scale load per stream; on the legacy
   Athlon target this competes directly with the isolation inference budget.
4. **Headset users do not need it**: with any headset/headphones there is
   minimal acoustic coupling; browser/Teams echo cancellation already handles
   the residual. AEC matters for speakerphone users only.

## Recommendation

- Do not implement AEC in the core engine for v1.
- Document that headset use is the intended path; browsers already enable
  WebRTC echo cancellation by default on their capture.
- Revisit as an optional speakerphone mode only if the playback-path work
  (incoming-audio cleanup) lands, because that is what provides the reference
  signal. Track as a sub-item of issue #30 rather than standalone work.
