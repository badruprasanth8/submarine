# Speaker-side cleanup design (issue #170)

The other half of what Krisp does: not just cleaning what others hear, but
cleaning what *you* hear. When a remote colleague calls from a loud
environment, their mic noise arrives in your headphones. Speaker-side
cleanup intercepts the meeting app's output, suppresses noise, and forwards
cleaned audio to the physical output device.

## Signal path (Linux v1)

```
meeting app output → clearvoice_render (null sink)
                   → clearvoice_render.monitor (capture)
                   → spectral noise suppression at native rate
                   → drift-corrected resample
                   → physical output device (headphones/speakers)
```

Key differences from the mic path:

- **No voiceprint isolation.** The remote party is the voice you want —
  there is nothing to isolate against. The processing is noise suppression
  only (SpectralNoiseSuppressor at the native rate, preserving full
  bandwidth — important for music and shared-screen audio).
- **No verification gate, no bypass logic, no enrollment.** The chain is
  stateless per-chunk apart from the noise estimator.
- **Symmetric device-risk profile.** The physical output device can
  disappear (headphones unplugged) — the same device-loss recovery the mic
  path already implements applies here.

## Platform coverage

- **Linux**: null sink creation is user-session pactl, same as the virtual
  microphone — no admin, ships first.
- **Windows**: requires a SECOND virtual cable pair (VB-CABLE A+B setup
  supports multiple cables) — the first pair carries the microphone path.
  Installer flow needs to install/enable the second cable; follow-up work.
- **macOS**: blocked on the same virtual-device problem as the mic path
  (issue #9).

## Measured expectations

The spectral suppressor's noise reduction is already CI-gated
(scripts/test-linux-live.sh metrics). What this feature adds is routing,
not a new DSP chain — validation therefore measures end-to-end noise
reduction of a noisy remote-party recording through the virtual render
sink, plus speech intacts.
