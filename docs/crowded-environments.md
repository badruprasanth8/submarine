# Crowded environments — measured verdict

Question: does Submarine work in a genuinely crowded place — a loud
Indian office floor, a marketplace, an outing? Measured December 2026
with 8-talker dense crowd mixtures at 0/+6/+12 dB SNR against the
enrolled voice, plus the existing 4-talker office babble harness.

## The measured picture

| scenario | result | verdict |
|---|---|---|
| street/market noise (traffic, fans, machinery — non-speech) | −20 to −27 dB suppression | works well |
| 1 distinct talker, different pitch from you | −20 to −40 dB | works well |
| 1 distinct talker, same pitch as you | passes through | architectural limit |
| 4-talker office babble at 0 dB SNR | −3.4 dB absolute, modest net | partial |
| **8-talker dense crowd at 0 dB SNR** | **net SNR improvement +4.3 dB** | **partial — audible improvement, not silence** |
| dense crowd at +6/+12 dB (headset close-talk) | +3.5/+3.3 dB net | similar |

Method note: the output target is amplified by the enrichment chain, so
absolute levels mislead; the meaningful number is selectivity — how much
the target-vs-crowd ratio improves — which is immune to global gain.
At 0 dB input SNR in dense crowd, the output ratio improves by 4.3 dB:
the crowd is still audible, but clearly further away.

## What this means honestly

**In a crowded outing you will hear the difference, not silence.** The
dense-crowd case is dominated by the same-pitch wall: of 8 random
talkers, the ones near your pitch survive while the rest are strongly
suppressed — the residual crowd energy is the same-pitch subset plus
processing artifacts. No configuration of this model family breaks that
wall (five measured attempts in docs/office-babble.md).

**The biggest real-world lever is microphone distance, not software.**
A headset boom mic 3 cm from your mouth gives +6 to +12 dB SNR over the
room before any processing — at +12 dB input SNR, even +3.3 dB of net
improvement stacks onto an already-intelligible signal. Cheap wired
headsets with a boom outperform expensive wireless earbuds for exactly
this reason; the physics favor proximity.

**For the loud-office use case the product was built for** — your voice
into a headset, colleagues talking around you — the strongest wins are:
stationary noise (fans, traffic, HVAC) essentially gone, cross-pitch
colleagues strongly suppressed, and dense crowd noise reduced to a
queter backdrop. The case that remains hard is one or two colleagues at
your pitch talking near your desk at your volume.

## Roadmap implications

1. On-device enrollment adaptation (docs/training-data.md) — better
   conditioning is the cheapest improvement vector.
2. A model trained for general speaker extraction with modern
   architectures (the current model is intentionally small for CPU) —
   the compression-frontier doc covers the cost trade-offs.
3. Multi-microphone beamforming where hardware allows — spatial
   information is independent of pitch and breaks the same-pitch wall
   physically rather than spectrally. Most laptops have dual-mic arrays;
   this is the most promising untapped lever.

## Enrollment in noise — measured cost and the close-talk answer

The loud-office user often has no quiet moment to enroll in. Measured
December 2026 on the bench harness with the validation fixtures: enrollment
recordings mixed with the office bed (noise −10 dB, babble −12 dB under the
speech), then isolation quality compared across enrollment conditions.

| enrollment | interferer suppression | target retention |
|---|---|---|
| clean | −35.7 dB | +6.5 dB |
| noisy | −27.1 dB | +6.6 dB |
| noisy, pre-cleaned by the spectral suppressor | −29.2 dB | +6.6 dB |

Findings:

1. **Noise in enrollment costs a measured 8.6 dB of interferer
   suppression** — the voiceprint learns noise as part of the voice. The
   app now warns at save time when the recording has no quiet moment
   anywhere in it (noise-floor detection, −40 dBFS tenth-percentile
   threshold validated against this exact fixture at −36.7 dB).
2. **Denoise-first enrollment recovers only 2 of the 8.6 dB** — suppressor
   artifacts still color the embedding. Measured and rejected as a product
   feature: marginal benefit, real complexity.
3. **The physically real answer is close-talk enrollment**: voice a few
   centimeters from the microphone is far louder than room noise meters
   away regardless of how loud the room is — inverse-square distance is
   the one gain no office can defeat. The wizard and enrollment panel now
   guide loud-room users to hold the mic close while recording.

Reproduction: `crates/submarine-bench/examples/denoise_wav.rs` builds the
spectral-cleaning tool; the mixture construction and measurement methodology
are in the issue thread (#92).
