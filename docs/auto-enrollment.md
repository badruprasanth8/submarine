# Enrollment-free operation (auto mode)

Submarine can run with **no enrollment step**: start the engine and talk
normally. Noise suppression applies from the first frame, the voiceprint is
learned silently from your own speech, and full voice isolation hot-installs
mid-call without a restart.

## How it works

1. **The dominant-speaker hypothesis** — the industry's enrollment-free
   answer (US20220084509A1 describes the same mechanism; the TSE literature
   calls it speaker-embedding self-enrollment, e.g. NS-Extractor/SESE,
   arXiv:2306.16241). Your voice is always the loudest voice at your own
   microphone — the same physics the whole product depends on — so the
   dominant voice in the first seconds of use is you.
2. The worker keeps a rolling 30 s buffer of the 16 kHz input. Every second
   it measures voice activity above the noise floor; once 3+ voice-seconds
   accumulate, the loudest 3 s phrases are enrolled exactly like an explicit
   enrollment and the isolation stream is installed live.
3. **Upgrades**: as more speech accumulates the voiceprint rebuilds with
   more phrases (up to 5), silently raising isolation quality.
4. **The freeze** — learning stops 45 s after first activation. Without
   this, whoever speaks loudly near the mic later gets re-learned as the
   target voice (measured: interferer-only playback drove leak-test output
   to speech level once upgrades had re-enrolled the interferers).
5. **Bootstrap refinement** — ~20 s after activation, the voiceprint is
   re-enrolled once using extraction-confidence window selection over the
   original audio.
6. Before enrollment completes, output is the spectrally denoised input —
   the user gets noise removal from second zero.

## Measured reality (brutal continuous-babble test, voice +8 dB)

Three-phase live test: realistic loud-office mix → interferers-only →
target-voice-only. Output RMS per phase, lower = better rejection:

| phase | explicit enrollment | auto-learned |
|---|---|---|
| loud-office mix | -35.1 dBFS | -21.7 dBFS |
| interferers only | **-42.0 dBFS** (rejected) | -23.4 dBFS (leaks) |
| target voice only | -27.4 dBFS | -24.4 dBFS |

**The honest gap**: in continuous loud babble where interferer speech
overlaps every target syllable, no target-only windows exist to learn from,
and the learned voiceprint is contaminated. Refinement iterations
(bootstrap, confidence-selected re-enrollment) did not close the gap in
this worst case — consistent with the literature treating noisy-enrollment
TSE as an open problem (e.g. mixture-to-set embeddings, arXiv:2604.03219).

**Why real usage is better than this test**: the test is the wall case —
uninterrupted multi-talker babble at only 8 dB below the voice. Real calls
have speech pauses, and a close headset mic gives +10-15 dB dominance, so
target-dominant learning windows do exist. The freeze plus first-seconds
dominance protect the common case.

## Product posture

- Auto mode is the fallback when no enrollment file exists — strictly
  better than the previous hard block.
- **Explicit enrollment remains the quality path** and the UI says so:
  measured interferer rejection is ~19 dB stronger. Auto mode is the
  zero-friction default; enrollment is the 15-second upgrade.
- Recovery if the wrong voice was learned: re-enroll explicitly in the
  Voice tab — the file overrides auto mode on the next engine start.

## Research frontier tracked here

- Mixture-to-set speaker embeddings (enrollment-free TSE, 2026)
- NS-Extractor / SESE distance-cued self-enrollment
- Voiceprint-consistency-gated continuous refinement (compare candidate
  speech against the established voiceprint before refining — the correct
  long-term replacement for the time-based freeze)

## Continual learning and persistence (v0.6.x)

Auto mode no longer resets every launch. The refined voiceprint is written
to a per-device slot (`enrollment_auto_dev_<hash>.wav`, next to explicit
enrollments) at bootstrap and at every refinement. On the next engine start
the persisted voiceprint loads as the starting conditioning — full isolation
from the first frame, no re-learning — and refinement continues on top of it.
Learning therefore compounds across sessions instead of restarting.

Refinement is continual: after bootstrap the worker keeps a rolling 60 s
window of input plus extraction output, and every 90 s re-enrolls from the
best-confidence windows. More accumulated speech means better odds of
windows where the target voice is free of overlapping interferers — and
enrollment-window cleanliness, not length, is the measured lever (longer
enrollments measured neutral-to-worse: 3 s -13.3 dB vs 6/9/15 s -5/-8/-8 dB
interferer suppression on the office-babble gate fixture).

Per-device keying matches explicit enrollment: what the Bluetooth mic
teaches never overwrites what the wired mic taught.

### Why this is not the rejected adaptation pipeline

docs/enrollment-adaptation.md measured continual adaptation of an
*already-good explicit enrollment* and found nothing to gain — enrollment
quality was not the bottleneck there. Auto mode inverted the premise: the
initial voiceprint is learned from noisy first-use speech, measurably far
below explicit quality (-23.4 dB vs -42.0 dB interferer rejection in the
brutal test). Refinement targets exactly that gap — the case the adaptation
verdict did not cover. Safety properties carry over: refinement selects
windows by extraction confidence but enrolls from the *original mixture*,
so extraction artifacts never recycle into the voiceprint, and the freeze
still prevents interferer re-learning during the cold start.

### Known cost

Re-enrollment runs one enroll pass on the audio worker thread every 90 s —
the same stall the bootstrap already performs once. If underrun logging
shows glitches correlated with `autoenroll_state=refined`, the refinement
interval is the first knob to raise.
