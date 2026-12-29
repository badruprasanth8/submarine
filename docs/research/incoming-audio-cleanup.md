# Incoming-audio cleanup research (issue #30)

## Problem

Cleaning the *other* side's audio for the local listener (removing their
background noise before it reaches the user's ears) — the Krisp "both sides"
feature.

## Platform mechanisms

| Platform | Capture mechanism | Injection mechanism | Admin needed |
|---|---|---|---|
| Linux | PipeWire/PulseAudio virtual sink set as default output; meeting apps play into it | Process then forward to the real output device | No |
| Windows | WASAPI loopback capture of the output device, or virtual audio cable as default device | Forward processed audio to the real device | Virtual cable driver needs admin; loopback capture does not |
| macOS | Virtual audio device (BlackHole-style) or aggregate device | Forward to real device | Driver install needs admin |

## Architecture implication

```text
meeting app output → virtual output device → isolation/denoise engine
    → real speakers/headset
```

This is a mirror image of the microphone path and roughly doubles DSP load.
Latency matters less here (one-way listening), but lip-sync drift versus video
must stay below ~100 ms or calls feel wrong.

## Key constraints

1. **No enrollment possible**: the far-end speaker is unknown, so only general
   speech enhancement (DeepFilterNet/RNNoise class) applies, not target-speaker
   extraction. Quality ceiling is lower than the outgoing path.
2. **Music/content passthrough**: users share videos/music in meetings; a
   speech-only enhancer destroys them. Needs a content detector or manual toggle.
3. **Doubles memory/CPU** on legacy hardware — likely conflicts with the
   2012-Athlon target unless the lighter RNNoise-class model is used.

## Recommendation

- P2 priority: keep in backlog, do not build before the outgoing path is
  shipping-quality.
- Linux-first when done: PipeWire makes this straightforward without drivers.
- Use a general denoiser (not the personalized model) with a manual
  "clean incoming audio" toggle defaulting to off.
