# On-device enrollment adaptation — measured verdict

Proposed in docs/training-data.md as the privacy-preserving alternative to
data collection: while the user speaks and the pipeline is confident the
audio is theirs, fold that speech into the enrollment on-device so the
voice model personalizes over weeks. Measured December 2026 before
implementation, per the validation-first rule.

## Measurement design

Prototype against the production model (VoxLock int8) with structured
fixtures — target speech in 2s-on/1s-off alternation over a continuous
same-pitch interferer, so interferer suppression is measurable in the
target-off gaps:

| enrollment | same-pitch suppression | target retention |
|---|---|---|
| clean 3s reference | +0.2 dB | +2.1 dB |
| noisy (10 dB SNR — a quick office enrollment) | +0.3 dB | +1.5 dB |
| **adapted** (re-enrolled on 3s of high-confidence in-call speech) | +0.4 dB | +1.8 dB |
| adapted under adversarial babble (drift check) | +0.1 dB | +2.1 dB |

## Verdict: no measurable benefit — do not build the pipeline

The adaptation mechanism works as designed — high-confidence segments are
collected (9.6s in a 16s call at moderate noise), the re-enrolled
conditioning is technically valid, and — critically — **no drift toward
the interferer occurs** even when adaptation runs in adversarial babble
(+0.1 dB suppression, unchanged). The safety question the design worried
about is settled: drift does not happen.

But there is nothing to gain: weak noisy enrollment costs only ~0.6 dB of
target retention against clean enrollment, and same-pitch suppression is
indistinguishable across every condition because **the architectural
same-pitch wall dominates all error in realistic conditions**. Enrollment
quality is not the bottleneck — the model's ability to separate same-pitch
voices is. This is the sixth measured confirmation that conditioning-side
improvements cannot break the wall (the five others in
docs/office-babble.md).

The validation-first rule exists for exactly this: one afternoon of
measurement prevented a multi-week implementation of a pipeline that
would have shipped complexity, circular self-conditioning risk, and zero
user benefit.

## What IS worth building for enrollment robustness

Per-device enrollment slots (shipped in the same change series): unlike
adaptation, microphone identity is a *channel* mismatch the wall does not
dominate — Bluetooth narrowband versus wired full-band speech genuinely
differ, and matching the enrollment's channel to the capture device's is
independent of pitch. Users switching microphones get the enrollment that
matches each mic automatically.

## If the wall breaks in the future

Should a future model architecture separate same-pitch voices, adaptation
becomes worth revisiting: the gating design validated here (output/input
energy ratio above 0.35 in speech-active frames, loudest-window selection)
is documented as safe against drift, and the measurement harness in this
document's experiment script is the regression test to rerun first.
