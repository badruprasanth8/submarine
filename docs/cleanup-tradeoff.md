# Neural cleanup tradeoff — measured verdict with the SVD chain

Measured January 2027 on the office-babble fixtures, target-present
conditions (the real-world case), SVD-7.49M extraction chain.

## The measurement that decides it

Leak during target pauses — the windows where only colleague speech and
office noise exist in the input while the user is mid-conversation.
91 qualifying 50 ms windows in the realistic loud-office fixture:

| chain | mean leak | p90 leak (the audible moments) |
|---|---|---|
| input mix | -31.7 dBFS | -26.3 |
| extraction+postfilter | -53.0 | **-34.8** |
| + neural cleanup | -63.8 | -36.9 |
| DeepFilterNet alone | -57.9 | -35.8 |

Cleanup improves the *mean* by ~11 dB but the **p90 — the loud leak moments
users actually notice — by only ~2 dB**. What cleanup removes is mostly the
low-level artifact mush; the loud leak moments are overlapping-speech
residue that no denoiser can remove.

## The cost side

Aligned projection fidelity of the target voice (higher = more natural):

| input | extraction+postfilter | + cleanup | DeepFilterNet alone |
|---|---|---|---|
| clean voice | **28.7 dB** | 2.0 dB | 31.1 dB |
| voice in realistic mix | **7.8 dB** | 2.2 dB | 11.2 dB |

Cleanup costs 26.7 dB of naturalness on clean voice — because the user's
voice after extraction is already clean, and cleanup re-processes it as if
it were noisy, eating the presence band. Buying ~2 dB of audible leak
improvement with 26.7 dB of voice naturalness is a bad trade for most
users.

## Decision

Cleanup default-off with the SVD chain (the Settings toggle remains for
the brutal-office crowd, where leak matters more than polish).

## Why not adaptive engagement

An interferer-presence detector was prototyped (AEC double-talk analog:
engage cleanup only when competing speech is present). Two structural
problems killed it in validation: gain staging makes absolute energy
ratios meaningless (requiring self-calibrating baselines that never
stabilized), and speech pauses collapse the pass ratio even during
target-alone speech. The measurement above then showed the prize was
small even if detection were perfect — ~2 dB of p90 leak — so the
complexity was not worth carrying.

## The remaining naturalness gap

Extraction+postfilter in-mix fidelity is 7.8 dB vs 28.7 dB on clean input:
the presence of overlapping interferers degrades extraction quality
itself. That is the model-level frontier — an extraction-architecture
problem, not a post-processing one.

## Postfilter aggressiveness sweep (same methodology)

The spectral postfilter's alpha-6 over-subtraction default was costing
clean-voice naturalness for leak benefits that never materialize at any
setting:

| alpha/floor | clean fidelity | in-mix fidelity | leak mean | leak p90 |
|---|---|---|---|---|
| raw, no postfilter | 28.7 dB | 7.8 dB | -53.0 | -34.8 |
| 6.0/0.1 (old default) | 21.9 | 7.9 | -56.1 | -35.0 |
| 4.0/0.2 | 23.7 | 7.9 | -55.2 | -34.9 |
| 2.0/0.3 **(new default)** | **26.1** | 7.9 | -54.3 | -34.9 |
| 1.0/0.5 | 27.6 | 7.9 | -53.7 | -34.8 |

The audible leak moments (p90) move at most 0.2 dB across the ENTIRE sweep
— the postfilter never touched them. Its real job is the stationary noise
bed. Shipped: 2.0/0.3, recovering +4.2 dB of voice naturalness for ~1.8 dB
of bed level. The passthrough-mode suppressor keeps aggressive defaults
because noise removal is its entire job there.

Also measured and ruled out: fp16 vs int8 extraction weights — +0.5 dB
clean, nothing in-mix. Quantization is not the lever.

## The remaining frontier (literature scan, Jan 2027)

In-mix fidelity (7.8-7.9 dB vs 28.7 clean) degrades inside the extraction
model itself under overlapping speech — no post-processing measured here
touches it. The literature agrees on why and what fixes it:

- Mask-based (discriminative) extraction inherently over/under-suppresses,
  producing the artifacts (arXiv 2505.19314 SoloSpeech, IEEE 11015756)
- The field's answer is a generative refinement/correction post-stage
  trained on extraction artifacts specifically — SpeechRefiner
  (arXiv 2506.13709) is exactly a post-processor for front-end algorithm
  distortions; SoloSpeech's corrector reduces front-end artifacts
- Our neural cleanup was the cheap approximation of this idea but failed
  because DeepFilterNet is trained on noise, not on extraction artifacts —
  it treats residual voice character as noise and eats it

Roadmap implication: a small generative refinement model trained or
fine-tuned on extraction artifact pairs would be the naturalness fix at
the model level. Feasibility constraint: must run real-time on weak CPU —
diffusion correctors in the literature are far too heavy; a light
seed for future work.
