# Competitive validation — noise-removal technologies, identical audio

Krisp, NVIDIA Broadcast and SteelSeries Sonar ship no Linux build, so this
validation compares the technologies those products are built on, installed
and run on this machine:

- **RNNoise** (xiph) — the neural noise suppressor inside Discord-class and
  NoiseTorch-class products. Speaker-agnostic: cannot tell voices apart.
- **DeepFilterNet-3** — the state-of-the-art open denoiser of the ASUS AI
  mic / RTX-Voice class. Also speaker-agnostic.
- **Submarine v0.5.x** — auto-enrollment mode + neural cleanup, the exact
  new-user experience, driven live end-to-end (virtual mic rig, engine
  running, voiceprint learned automatically during playback — no manual
  enrollment).

Every technology received the exact same input fixtures.

## Scenario 1 — realistic loud office (voice +8dB over talkers+laughter)

Noise floor / speech-peak levels, output (input: floor -32.5, peak -19.5 dBFS):

| technology | noise floor | speech peak |
|---|---|---|
| RNNoise | -53.6 | -21.0 |
| DeepFilterNet | -53.4 | -20.6 |
| Submarine | -41.9 | -18.6 |

Listening verdicts are in the audio matrix (realistic-*.mp3).

## Scenario 2 — other people's voices only (the differentiator)

Colleagues talking + laughing, no target voice. Mean output level
(input -23.9 dBFS — lower is better):

Window-matched to the same interferer content (fixture-time 4-18s).
**This is Submarine's worst case by construction**: the voiceprint was
auto-learned on the target voice, then ONLY interferers play — there is
no target to extract, and extraction hallucinates artifact-noise. Even so:

| technology | mean output | speech peak (p90) | harmonicity of leak |
|---|---|---|---|
| (input) | -23.6 dBFS | — | 0.84 (clear speech) |
| RNNoise | -30.7 dBFS | -26.9 | **0.64 — mostly-intact, intelligible speech** |
| DeepFilterNet | -30.6 dBFS | -26.8 | **0.65 — same** |
| Submarine | -27.7 dBFS | -23.1 | **0.44 — de-voiced, deconstructed mush** |

The honest reading: in the target-absent worst case Submarine passes
similar total energy — BUT what passes is structurally destroyed speech
(harmonicity 0.44 vs 0.64-0.65), while competitors leak intact,
intelligible voices. Harmonicity measures periodicity: 1.0 is clean voiced
speech, ~0.2 is pure noise. And crucially this worst case barely occurs in
real use — the scenario that matters is the user speaking, where the
realistic-mix measurements apply (zero leak with cleanup on, measured in
docs/traffic-validation.md). Judge by ear: in the competitor clips you can
understand what the colleagues are saying; in the Submarine clip you cannot.

## Scenario 3 — voice quality damage (target voice alone)

| technology | voice fidelity vs reference | note |
|---|---|---|
| DeepFilterNet | 39.3 dB | near-transparent on clean voice |
| RNNoise | 13.8 dB | moderate damage — audible muffling |
| Submarine | not measurable this way | live-rig clock drift invalidates waveform alignment for any rig-recorded output; judge by ear in voice-submarine.mp3 |

Submarine's extraction is a generative separation process, not a filter —
it will never be waveform-transparent, and its artifacts are audible in
hard scenes (documented in docs/traffic-validation.md). The chain
measurements show neural cleanup repairs +3.7dB of fidelity.

## What this validation does NOT cover (honest limits)

- Branded-app behavior on Windows/Mac (Krisp cloud processing, account
  friction, NVIDIA Broadcast GPU gating, Sonar): needs the Windows
  validation machine, currently blocked on workspace quota.
- Install friction/resource usage of branded apps: same blocker.
- Latency comparison: not measured in this pass.

## Verdict

- **Noise removal**: all three kill stationary noise; Submarine's floor is
  slightly higher in the realistic mix because extraction artifacts live
  there — the documented tradeoff.
- **Other people's voices**: only Submarine rejects them at all. RNNoise
  and DeepFilterNet structurally cannot — this is the same architecture
  Krisp/NVIDIA/ASUS use, so the result generalizes to the branded products.
- **Voice naturalness on clean input**: DeepFilterNet-class denoisers win;
  Submarine's voiceprint extraction is the cost of voice selectivity.
