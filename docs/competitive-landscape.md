# Competitive landscape: the noise-cancellation topic survey

Compiled 2027-01-02 by surveying the 30 highest-starred public repositories under
GitHub's `noise-cancellation` topic (256 total). Purpose: know exactly what exists,
what each project teaches us, and where Submarine stands. Supplements
`market-analysis.md` (user reviews of commercial incumbents) with the
open-source engineering reality.

## 1. Classification of the field

The topic's projects fall into six buckets:

| bucket | examples | what they actually do |
|---|---|---|
| suppression plugins | werman/noise-suppression-for-voice (7.1k★), web-noise-suppressor (101★) | RNNoise/Speex/GTCRN noise suppression as audio plugins or Web Audio nodes |
| end-user desktop apps | getsu (38★, Windows), NoNoise-Mac (56★, macOS), MeowMic (90★, Windows) | real products: tray app + virtual cable + denoise model |
| voice SDKs | **alkove (128★)**, Picovoice koala (94★) | embeddable engines for developers, not end-user products |
| phone-as-mic | owlmic (87★) | Android phone becomes PC mic/webcam over USB/WiFi |
| headphone/earbud control | QuickBuds (334★), HeyBuds, budsy, bosectl… | reverse-engineered ANC toggles for consumer earbuds — unrelated tech |
| academic/hardware ANC | RpiANC, MATLAB projects | active noise control with loudspeakers — unrelated |

**The single most important observation: every project except Alkove and
Submarine does noise *suppression* — none of them can tell your voice apart
from a colleague's voice.** This is now benchmark-proven, not just asserted
(see §3).

## 2. Alkove — the closest technical neighbor

[alkove-ai/alkove](https://github.com/alkove-ai/alkove) — Apache-2.0 code **and weights**,
Rust engine, first released late 2026, preview 0.x. On-device voice models for
voice-agent developers (LiveKit/Pipecat/Home Assistant integrations), shipped as
npm/PyPI/Android/iOS SDKs. No end-user desktop app, no virtual microphone.

Their model suite (5 models in 6.8 MB total):

| model | what it does | size |
|---|---|---|
| Focus | voiceprint-conditioned extraction: keeps the user's voice, removes noise/music/other voices | 2.3 MB |
| Cue | VAD + turn-end detection | 1.3 MB |
| Spot | typed (not trained) wake words, 11 languages | ~0.9 MB |
| Lex | grapheme-to-phoneme | 0.4–1.5 MB/lang |
| Timbre | voiceprint embeddings | 0.97 MB |

**Their published benchmark** (`bench/results/focus.json`, Common Voice 7 languages +
DEMAND noise, 10s scenes, target+interferer at equal levels):

| system | SI-SDR (voice) | other-voice rejection | SI-SDR (voice+noise) | rejection |
|---|---|---|---|---|
| alkove Focus (print given) | 10.7 dB | **−33.8 dB** | 9.1 dB | **−31.2 dB** |
| **VoxLock** (the model family we build on) | **11.7 dB** | −28.6 dB | **8.9 dB** | −24.8 dB |
| Hush | 2.3 dB | −11.4 dB | 2.0 dB | −13.0 dB |
| DeepFilterNet 3 | 2.6 dB | −1.0 dB | 2.7 dB | −2.4 dB |
| GTCRN | 3.5 dB | −0.6 dB | 3.0 dB | −1.4 dB |

Reading:

- **DeepFilterNet/GTCRN confirm the suppression wall**: −1 to −2 dB of other-voice
  rejection means the colleague passes through at full volume. Voiceprint
  conditioning is the only thing that works — exactly our architecture bet.
- Focus and VoxLock are in the same quality class on their harness: VoxLock slightly
  better fidelity (SI-SDR), Focus slightly better interferer rejection. Focus is
  **22× smaller** (2.3 MB vs 50.6 MB) but outputs 16 kHz/8 kHz-bandwidth audio only —
  HD voice, not full band. We ship full-band.
- Their protocol differs from ours (Common Voice scenes, not the Krisp benchmark),
  so numbers are not directly comparable to ours. **Because their weights are
  Apache-2.0, we can run Focus on our own harness for an apples-to-apples comparison** —
  filed as a backlog item.
- Notable design idea worth adopting as inspiration: their `near` mode rejects far
  voices by loudness relation *without a voiceprint* — a fallback for the
  enrollment-less case, adjacent to our GroupNoFilter mode.

Where they are ahead: mobile SDKs (Android/iOS), model size, extra models
(wake words, turn-end). Where Submarine is ahead: full-band output, an actual
end-user desktop product with virtual devices, speaker-side cleanup, the
verification gate, benchmark-validated parity with Krisp on their own benchmark.

## 3. The end-user apps — direct product competitors

### getsu (Windows, MIT, active — v1.4.2 2026-12)
The closest *product* analog on Windows: free/offline tray app, VB-CABLE virtual
device, ~2% CPU, 110 ms end-to-end latency measured, 29 MB installer. Uses classical
denoising (RNNoise-class; no voiceprint extraction — "voices in the next room" claim
is a loudness/distance heuristic, off by default because it misfires).

**Features worth adopting (filed in backlog):**
- **Echo cancellation when output plays through speakers** — real AEC reference
  subtraction, auto-disabled with headphones. We do not do this yet.
- Hides the VB-CABLE device from Windows device lists while the app is closed —
  eliminates the "why is there a dead CABLE device" confusion.
- Auto-switch to USB/wired headset on plug-in.
- VirusTotal scan report linked from the README — cheap trust signal for a
  Windows installer.
- Ships the newest signed VB-CABLE driver pack in the installer.

### NoNoise-Mac (macOS, MIT, active)
DeepFilterNet3 compiled to CoreML on the Apple Neural Engine; menu-bar app.
Suppression-only (no voice isolation) but **two platform mechanisms we need:**

- **Clean-incoming implemented via the native macOS process tap API — no loopback
  device or driver required** (macOS 14.4+). Directly solves the receive path in
  our macOS epic #9 without a virtual device.
- Virtual mic output routing on macOS (investigate implementation details when the
  macOS machine is available).

UX features worth noting: strength slider per mode (the NVIDIA lesson — users demand
strength control), de-plosive/de-click mouth-noise stages, broadcast-voice
clarity lift, voice profiles.

### MeowMic (Windows, GPL-3.0, Rust)
RNNoise + DeepFilterNet3 via FFI, VB-CABLE based, gaming/livestream positioning
(RNNoise at <1% CPU). Confirms the Rust+FFI+VB-CABLE architecture is the convergent
design on Windows — same as ours. GPL means read-only inspiration.

### nvidia-broadcast-linux (Python, 255★)
DeepFilterNet3 mic denoise + virtual mic/camera on PipeWire; the interesting half is
video (background segmentation). Confirms PipeWire virtual-device patterns on Linux.

## 4. Smaller learnings

- **web-noise-suppressor** ships RNNoise/Speex/**GTCRN** as WASM AudioWorklet nodes.
  GTCRN at 258 KB is the smallest credible modern denoiser — candidate fallback for
  size-constrained surfaces (browser extension) where the extraction model is too big.
- **owlmic** (MIT, Rust, active) validates issue #242 end-to-end: Android phone as PC
  mic over USB/WiFi, <4 MB desktop client, and it *only* moves audio — no cleaning.
  A Submarine companion app would be owlmic-with-extraction, or simpler: owlmic
  compatibility as an input source. Reference architecture for #242.
- **koala** (Picovoice) is proprietary despite the Apache-licensed demo wrapper —
  AccessKey required. Not competition for open-source users, irrelevant to adopt.
- Earbud-control apps (hundreds of stars combined) are evidence of how much users
  care about noise control in general — marketing resonance, not technology.

## 4b. Late additions: Muted and Kelvin

Surfaced after the first survey pass (user-sourced, both pushed the same week):

### Muted ([yyyutakaaa/Muted](https://github.com/yyyutakaaa/Muted), Windows, MIT, active)
**The closest product-concept competitor that exists.** Free Windows tray app:
voiceprint enrollment ("Tune to my voice" stores a 512-dim embedding in
`%LOCALAPPDATA%`), a Meeting mode that "takes out one other person in the room",
speaker-side cleanup, echo cancellation, RNNoise/DPDFNet for the lighter modes,
self-updating installer. VB-CABLE-based like everyone. 12 stars — brand new.
Notably honest positioning table (admits unsigned installer, cable requirement).
UX worth studying: animated two-circle voice visual, per-setting hover
explanations, guided tour, Scoop distribution. Where Submarine is ahead:
verification gate (drift resistance), full-band output, Linux support, benchmark
validation against Krisp. Where they are ahead: echo cancellation ships, UX polish,
Windows-native single focus. Watch this project.

### Kelvin ([ilyabazhenov/kelvin](https://github.com/ilyabazhenov/kelvin), macOS, closed source)
macOS 14+ Apple Silicon mic app — DPDFNet suppression, no extraction. The repo is
marketing-only (site + releases; source closed). Two things worth taking:
"Kelvin Mic" appears as a **regular system microphone** on macOS — proof the
virtual-mic integration on modern macOS is solved in the wild (mechanism unknown,
closed) — and the marketing itself: the "Sound 2700K" warmth metaphor, voice tone
presets (As is / Clearer / Warmer / Broadcast), and a 6-second before/after
self-test. Copy and UX inspiration for our own voice-enrichment surface.

## 4c. Measured: alkove Focus on our harness (2027-01-02)

Focus was run through `scripts/check-offline-quality.py` on our standard fixtures
(full detail in [#258](https://github.com/badruprasanth8/submarine/issues/258)):

| metric | Submarine | Focus |
|---|---|---|
| interferer rejection, target absent | **−45.9 dB** | −2.0 dB |
| noise attenuation | −24.1 dB | **−72.0 dB** |
| target retention | **+6.0 dB** | −0.6 dB |
| output bandwidth | full-band | 8 kHz |

The headline: **Focus drifts toward the interferer when the enrolled user is
absent** — exactly the failure mode our verification gate prevents. The gate
architecture is a validated product moat, not just an implementation detail.
Focus's stationary-noise suppression is far stronger than ours; a lightweight
post-extraction spectral stage is the candidate improvement from this finding.

## 5. Positioning update

The 2026-12 thesis in `marketing-positioning.md` survives this survey with one
amendment:

- Amended 2027-01-02: **Muted now exists** — an MIT Windows app with voiceprint
  enrollment that removes one other voice. The "empty niche" is ours alone only on
  Linux/macOS and on the verification/full-band axis; expect the Windows niche to
  be contested within months. getsu/NoNoise/MeowMic remain suppression-only.
- Amendment: **Alkove now exists** — open weights, voiceprint extraction that
  benchmarks in our class, Rust, but SDK-only, 16 kHz-only, and aimed at voice-agent
  developers rather than end-user meetings. They are one desktop-app shell away from
  our niche. Watch them; benchmark their Focus on our harness; our moat is the
  product (virtual devices, verification gate, full-band, speaker side, platform
  coverage), not the model alone.

## 6. Actions filed from this survey

1. Benchmark alkove Focus (Apache-2.0 weights) on the Submarine/Krisp-style harness —
   apples-to-apples extraction comparison.
2. Echo cancellation for speaker playback (getsu-style reference subtraction) —
   backlog item, matters for laptop-speaker users.
3. Hide-the-cable-while-closed trick on Windows — reduces device-list confusion.
4. macOS process-tap receive path in #9 — validated by NoNoise-Mac, no driver needed.
5. owlmic architecture referenced in #242 for the phone-as-mic companion.
6. VirusTotal/badge trust signals on the README for the Windows installer.
