# Market analysis: what makes a remarkable free, open-source, seamless voice tool

Compiled 2026-12-30/31 from user reviews (Trustpilot, G2, Reddit, Hacker News,
NVIDIA forums) of Krisp, NVIDIA Broadcast, Hush AI, Adobe Podcast Enhance and
the open-source Linux noise-suppression stack. This document drives backlog
priority: every claim below is sourced from real user behavior, not guesses.

## 1. Why users abandon the incumbents

### Krisp — trust violations, not quality
- Billing dark patterns: charged for never-used plans, refunds refused
  (Trustpilot 2.9/5, 15% one-star).
- "Impossible to remove from computer… like a virus" — uninstall friction is a
  top complaint.
- Feature-creep betrayal: HN users who loved the original tool now hate the
  AI-companion pivot with "constant modals tricking you into enabling" screen
  and audio recording permissions. Quote with 100+ upvote context: *"Does
  anyone know an alternative that achieves similar level of background noise
  cancelling?"* — active, unmet demand for exactly what we build.
- Resource weight: ~1.4 GB RAM standby on macOS reported repeatedly.
- Quality failures that matter: voice sounding robotic/muffled, 's'/'sh'
  consonants clipped, voice cutting out entirely when suppression is
  over-aggressive, failure in genuinely loud environments.

### NVIDIA Broadcast — control removal + resource cost
- The v2.0 update **removed the strength slider** — the single loudest user
  revolt in this niche. Users mass-downgrade to v1.4 specifically for the
  slider: *"I could set it at 60-70% and it would remove all the noise while
  my voice remained loud and clear."*
- 25–30% GPU utilization on an RTX 4080; gamers measure 90→50 FPS losses.
- "Studio voice" strips bass from bassy voices — voice-enrichment tuning is
  one-size-fits-all and misfits real voices.
- Hardware gate: RTX-only. Everyone else is unserved.

### The recording-cleanup market (Adobe Podcast Enhance, Shhh, Auphonic…)
- Huge adjacent demand: people want to clean recordings they already have,
  not just live calls. Every serious player is cloud-upload + paywall.
- Adobe's #1 complaint again: over-processed "too good" synthetic sound —
  and strength control is Premium-only. Shhh built their entire positioning
  on a free strength slider.
- Nothing in this segment runs locally and free.

### The open-source Linux stack — stable, but noise-only
- EasyEffects/RNNoise, NoiseTorch(dormant), noise-suppression-for-voice:
  all stationary-noise suppressors. None isolate a target voice from other
  voices. Submarine's voiceprint extraction is genuinely differentiated —
  no other open-source tool does it.

### Hush AI — the direct competitor's feature surface
- Studio mode: drop a file, get a clean WAV — we can build this on our
  existing offline pipeline.
- Hush AI Speaker: cleans the *other side's* noisy audio before you hear it.
- Google Calendar integration: auto-enables before meetings with a Join button.
- Live translate (external API, out of scope for us).
- Engine note: their RE-USE weights are NVIDIA *noncommercial*-licensed;
  DeepFilterNet 3 is MIT/Apache. Our independence posture is sound.

## 2. What "remarkable, free, open-source, seamless" means in measurable terms

Derived product principles:

1. **User-control over automation.** The strength slider is the niche's
   loudest lesson: users accept imperfect suppression they control over
   perfect-seeming suppression they can't tune. Every aggressive processing
   decision needs a user-visible dial with a sane default.
2. **Trust is the product.** No account, no telemetry, no servers, clean
   uninstall, small footprint — these must be *measurably true* and stated
   with numbers, because Krisp trained users to distrust exactly these claims.
3. **Voice quality first, suppression second.** Robotic/clipped voices are
   the quality failure users actually notice. Never eat the speaker's voice:
   when uncertain, pass voice through.
4. **Loud environments are the real test.** "Works in moderate noise" is
   table stakes everyone claims. The office-with-voices scenario is the
   differentiator and must stay the validation centerpiece.
5. **One install, every app, zero configuration.** Virtual mic + per-app
   pickup instructions; the extension covers no-admin machines.
6. **The tool is worth twice as much if it cleans recordings too.** The
   offline pipeline already exists; exposing it doubles product value.

## 3. Backlog derived from this analysis

Implementable now, in priority order:

1. **Studio mode** — drop/record audio in the app, save a cleaned WAV using
   the in-process offline pipeline. Doubles product surface with existing
   technology. (Also delivers the driverless test-panel machinery as a
   byproduct — same compute path.)
2. **Isolation-strength control** — user-facing blend dial. Free strength
   control is the empty niche position: incumbents either removed it
   (NVIDIA) or paywalled it (Adobe).
3. **Trust surface** — measured RAM/CPU footprint published, no-telemetry
   audit statement, clean-uninstall verification docs, honest limitation
   page. Cheap, high positioning value.
4. **Consonant-preservation check** — 's'/'sh' clipping is the known failure
   mode of aggressive masking; add a validation fixture measuring fricative
   band energy preservation through the pipeline.

Bigger, tracked for later:

5. Speaker-side cleanup (hear others cleaner) — engine architecture change.
6. Calendar auto-enable — polish, after core quality.
7. DeepFilterNet-3 comparative evaluation for the no-filter mode.

Explicit non-goals (anti-Krisp): no accounts, no cloud features, no AI
companion, no meeting transcription, no upsell modals, ever.
