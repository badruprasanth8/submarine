# Voice data collection for training — research conclusion

Question from the product owner: can we anonymize user voice recordings
and collect them to train a better isolation model? Researched December
2026. Short answer: **no for centralized collection, yes for on-device
learning** — and the distinction matters enough to shape the roadmap.

## Why voice cannot be meaningfully anonymized

A voiceprint is biometric data in the strongest sense: the voice *is*
the identifier. Unlike a photo you can crop or a log you can scrub,
voice audio that is good enough to train a separation model is good
enough to recognize the speaker — that is literally what makes it
useful for training. Research on speaker anonymization (e.g. the
VoicePrivacy challenge series) shows anonymization transforms degrade
exactly the signal properties a separation model needs to learn.

Legal exposure compounds this: voiceprints are explicitly biometric
under GDPR Art. 9 (special category, consent must be explicit), Illinois
BIPA (private right of action, statutory damages per scan), and India's
DPDP Act 2023. An open-source project collecting voice data
centrally would need consent infrastructure, retention policies, and
deletion machinery that the project does not have and does not want.

## What does work

### 1. On-device enrollment improvement (recommended)

The model's weak point — same-pitch overlapping voices — is a
*conditioning* problem as much as a model-capacity problem. The highest
value per unit of privacy risk is improving what happens entirely on
the user's machine:

- **Enrollment quality feedback** (already shipped in PR #70: silence,
  clipping, dead-air rejection) — extend with noise-floor estimation so
  users re-record before a noisy enrollment degrades months of calls.
- **Continuous enrollment adaptation**: while the user speaks and the
  pipeline is confident the audio is them (high isolation confidence),
  fold that audio into the enrollment embedding on-device. No audio
  ever leaves the machine; the voice model personalizes over weeks.
  This is the federated-learning idea but trivially decentralized —
  there is nothing to federate because nothing is shared.

### 2. Public corpora for offline model research

For training or fine-tuning experiments, the established speech corpora
are licensed for research and sufficient: LibriSpeech/LibriMix (CC-BY,
the standard mixture benchmark), VoxCeleb (speaker verification),
DNS Challenge data (Microsoft's noise-suppression corpus). If a future
model improvement happens, it starts here — not from user data.

### 3. Opt-in synthetic augmentation

Noise recordings (HVAC, traffic, crowd babble) are *not* biometric —
nobody is identified by their air conditioner. An opt-in "contribute
noise" program could legally collect noise-only captures. Value is
modest because public noise corpora already exist, but crowd babble
from real offices in many languages is genuinely scarce. If pursued:
explicit opt-in UI, noise-only validation gate on-device (reject any
capture containing detectable speech), no accounts, no identifiers.

## Decision

Do not build centralized voice collection. The roadmap for better
isolation is: on-device enrollment adaptation first, public-corpus
model research second, noise-only opt-in collection a distant third.
This is also the only posture consistent with the project's core
promise — voice never leaves the machine — which is a feature users
can verify in the source, not a policy they must trust.
