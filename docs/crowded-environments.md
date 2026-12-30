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
