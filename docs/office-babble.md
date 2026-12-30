# Loud-office reality: babble and same-pitch interferers

The scenario the product exists for is a loud office: multiple simultaneous
conversations around you, at roughly the level of your own voice. This
document records what the pipeline actually does there, measured, not
aspirational — and what the measurements imply.

## Fullband listening pass (2026-12-31) — the measurements below this section are fixture-limited

Everything under "Measurements" was measured on OpenSpeechRecording fixtures:
**8 kHz telephone-bandwidth speech upsampled to 16 kHz**, with zero energy
above 4 kHz — exactly where the extraction model gets much of its speaker
discrimination. The fullband listening pass (LibriSpeech dev-clean speakers,
native fullband speech, mixtures audited by transcription-quality listening
rather than metrics alone) revises the picture substantially in both
directions:

**The product is far better than the bandlimited measurements suggested, at
realistic operating levels.** Target male (pitch ~121 Hz) against a single
male interferer (143 Hz) — the hard same-gender case — at the levels a
headset actually produces:

| scenario (fullband, single male interferer) | listening verdict |
|---|---|
| interferer 10 dB below voice (typical close-talk office) | 9/10 — voice clear and natural, interferer faint, no artifacts |
| interferer 6 dB below voice (loud nearby talker) | 8/10 — minor artifacts only |
| interferer at equal level (worst case) | 2/10 — both voices pass, separation fails |
| 4–5 male talkers all at equal level | 1/10 — severe robotic artifacts, worse than passthrough |
| mixed-gender 4-talker babble at equal level | 8–9/10 — clean isolation |

**Voice level relative to the room is the dominant variable** — the exact
opposite of what the bandlimited SNR experiment (below) concluded. The
earlier "SNR scaling does not help" result is a fixture artifact: on
bandlimited speech the model is equally broken at every level because its
discriminating cues are missing entirely; on fullband speech, level decides
almost everything. The product guidance that follows: **microphone proximity
is the whole game.** A cheap headset mic near the mouth is not a compromise
— it is the correct operating point, and a laptop mic across the desk is the
failure mode.

**When extraction does fail, it fails worse than doing nothing.** At equal
levels with same-pitch dense babble the output is the input mixture plus
severe robotic/metallic artifacts — strictly worse than passthrough. The
strength dial is the working mitigation: 50% blend lifts the worst case
from 1/10 to 4/10 listening usability by restoring naturalness at the cost
of isolation.

**Numeric confirmation, fullband mixed-gender 4-talker babble:** extraction
SI-SDR improvement +6.95 dB (vs +2.6 dB on the bandlimited fixture); the
postfilter cascade is SI-SDR-neutral (6.88 dB) while removing audible
residual babble. The enrichment chain intentionally deviates from the
reference (EQ + compression reshape the voice), so SI-SDR cannot gate it —
it rated *higher* in listening (9/10 vs 8/10) while measuring −0.25 dB.
Fidelity metrics measure fidelity, not quality; enrichment is a deliberate
departure from fidelity.

**Noisy enrollment destroys interferer rejection — while sounding fine.**
Measured on fullband speech with a male-speech-babble bed mixed into the
enrollment recording (the loud-office enrollment condition). Interferer-alone
probe suppression through extraction:

| enrollment | interferer suppression |
|---|---|
| clean | −17.3 dB |
| babble bed 10 dB below the voice | −6.1 dB — **11 dB of isolation lost** |
| babble bed 3 dB below the voice | +6.5 dB — isolation effectively gone |

The insidious part: target-voice SI-SDR is *unchanged* by noisy enrollment
(15.5 vs 15.4 dB) — your own voice still comes through clearly, so the
damage is invisible in the test panel. What dies is the rejection of
*other* voices: the embedding learned the babble as part of you. This is
the measured justification for the enrollment noise warnings and the
voice-to-room proximity guidance being prominent rather than advisory —
and note the −10 dB-bed recording already sits at the edge of the 15 dB
red-warning threshold, so the guidance fires before the catastrophic zone.

**The same-pitch wall is real but narrower than documented.** It is not
"male voices in general" — extraction handled a single same-gender
interferer well at realistic levels. The wall is: competing voices at
levels comparable to your own voice, especially several at once. That is a
rare condition for a close-miked headset user and the normal condition for
a laptop-mic user — which is why the voice-to-room guidance shipped in the
UI measures exactly this ratio and pushes proximity when the room competes.

## Why the original validation flattered the product

The first quality gates (PR #32) used a male target against a female
interferer. With pitches ~100 Hz apart, target-speaker extraction has a
strong pitch cue and performs well: −41.8 dB interferer attenuation. In a
real office, some surrounding talkers have pitches near yours — and pitch
proximity turns out to dominate extraction quality.

## Measurements

Fixtures: OpenSpeechRecording US English speakers, target spk0010
(median pitch ~211 Hz). Interferer-alone probes at fixed 0.06 RMS through
the full pipeline; attenuation is output/input RMS ratio including the gain
stage (negative = suppression).

| interferer | median pitch | attenuation |
|---|---|---|
| spk0040 | 140 Hz | −20.4 dB |
| spk0030 | 128 Hz | −21.7 dB |
| spk0011 | 208 Hz | +6.5 dB (net zero — only the gain) |
| spk0012 | 208 Hz | +6.5 dB |
| spk0015 | 230 Hz | +5.9 dB |

Interferers ~70–80 Hz below the target are suppressed ~20 dB. Interferers
within ~20 Hz of the target pass essentially unattenuated. The mechanism is
not level, not SNR, not masking — it is pitch distance.

Multi-talker babble: 4 simultaneous talkers mixed at 0 dB SNR (as loud as
the target voice) plus HVAC hum and keyboard clicks:

| scenario | interferer attenuation | SI-SDR improvement |
|---|---|---|
| single cross-pitch interferer (original validation) | −41.8 dB | +10.2 dB |
| 4-talker babble at 0 dB SNR | +3.8 dB (unsuppressed) | +2.6 dB |
| babble at +6 dB SNR (target louder) | partially suppressed | +6-8 dB |

Babble collapses isolation for the same reason: at any moment, some babble
talker is spectrally near the target, and the model's confusion is
multiplicative across talkers.

## Negative result: spectral post-suppression cascade

Hypothesis: the spectral noise suppressor (used in group-no-filter mode)
cascaded after extraction could remove residual interferer energy. Measured
with `SUBMARINE_POST_DENOISE=1` in the bench harness:

| probe | extraction only | extraction + spectral cascade |
|---|---|---|
| same-pitch interferer | +6.5 dB | +6.4 dB |
| low-pitch interferer | −20.4 dB | −21.1 dB |
| 4-talker babble | +3.8 dB | +3.1 dB |

Essentially no improvement. The reason is structural: a loud coherent
interferer voice *is speech* — spectrally stationary speech energy in speech
bands. The suppressor's noise-floor estimator correctly refuses to treat it
as noise. Spectral subtraction cannot separate competing voices; that is
exactly what the neural extractor is for.

**Refined verdict (later measurement): the cascade does not remove competing
*speech*, but it does remove the residual noise *floor* — a different
quantity the original experiment never measured.** On the extractor's output
in the hardest validated scenario (4-talker babble, 0 dB SNR), the floor in
speech pauses drops from −32.7 to −51.4 dBFS (~19 dB) with SI-SDR slightly
improved (+0.43 dB, i.e. no harm to target speech). The loud-office bed leaks
through the extractor as low-level nonstationary noise — audible as constant
"soup" between words — and in the output domain that residual behaves like
ordinary noise, which is exactly what spectral subtraction handles. The
cascade is therefore shipped in the engine as a post-filter on the isolation
output (same settings as the passthrough suppressor); what remains true is
that it cannot and does not attenuate the interfering *voices* themselves.

## Implications

1. Product claims must be pitch-aware. "Removes background voices" is true
   for cross-pitch talkers and false for same-pitch talkers today. Marketing
   the −41.8 dB figure alone would be dishonest.
2. Validation methodology: every extraction-quality change is now measured
   against both a cross-pitch and a same-pitch interferer
   (`scripts/test-office-babble.sh`), gated at the measured frontier floors
   so regressions cannot hide.
3. The improvement path is model-level: better embedding conditioning,
   pitch-robust training data, or a stronger extraction model. This is a
   research item — the current model (x7-longcall, chosen for its 2-5% CPU
   footprint on a dual-core Athlon) is a deliberate size/quality tradeoff.
4. A real-office beta metric worth collecting: user-perceived suppression in
   actual offices, because even the 4-talker fixture is synthetic idealized
   babble (no room reverb, no directional cues).

## Regression floors (CI)

Measured frontier values with margin, in `scripts/check-office-babble.py`:

- same-pitch interferer attenuation must stay below +8 dB
- low-pitch interferer attenuation must stay stronger than −15 dB
- 4-talker babble attenuation must stay below +5 dB
- target retention must stay above −10 dB

These floors will be tightened as the model improves; a PR that improves the
frontier should tighten the floor in the same PR.
## Follow-up experiments (same night, all negative or marginal)

With the harness in place, four candidate improvements were measured. None
rescue same-pitch extraction:

**1. SNR scaling does not help.** Proximity is the one real-world cue in the
product's favor — the headset wearer is typically louder than surrounding
talkers. Measured single same-pitch interferer at 0 / +6 / +12 dB SNR:
interferer attenuation is constant (unsuppressed) at every SNR and mixture
SI-SDR improvement only reaches +2.5 dB even at +12 dB. The failure is not
level-dependent; the model cannot tell the voices apart at any ratio.

**Correction (2026-12-31 fullband pass): this result is a fixture artifact.**
It was measured on 8 kHz-bandlimited speech, where the model's cues are
absent at every level. On fullband speech the opposite holds: level is the
dominant variable (see the listening table at the top of this document —
the same single male interferer goes from 2/10 at equal level to 9/10 at
−10 dB). Proximity guidance rests on the fullband result, not this one.

**2. The full-capacity teacher does not help.** teacher-q8 (128x6, ~6x the
student's compute, leak/min 0.15 vs 0.98 on the published call-center bench)
was integrated experimentally — which required reading LSTM state shapes
from model metadata rather than hardcoding the student architecture — and
measured on the same probes: same-pitch interferer identical to the student,
low-pitch +0.8 dB, babble +0.3 dB. Model capacity is not the bottleneck.
The teacher is not shipped; the state-shape generality fix landed because
any future model variant now loads without code changes.

**3. Enrollment phrase averaging does not help.** x7-longcall was fine-tuned
for multi-phrase voice samples, but the published ONNX/ORT graphs freeze the
conditioning input at exactly one 3-second phrase. Averaging the enroll
outputs of two independent phrases of the same speaker (legal within the
fixed graph) improves suppression by only ~+0.5 dB. The embedding is already
self-consistent; its discriminative capacity for same-pitch voices is the
limit.

**4. True multi-phrase concatenation remains untested** — the one lever with
published evidence behind it (x7-longcall long-call test: 5-phrase vs
1-phrase voice samples improved median background suppression 32.3 to 37.6
dB and dropped phrases 7 to 1). It requires re-exporting the chunk graph
with a dynamic conditioning time dimension from the published torch
checkpoint, then re-quantizing. That is a research project with a real
toolchain cost, tracked as a backlog item; note the published +5 dB was
measured on general background speech, not same-pitch interference, so the
payoff for the hardest case is uncertain even there.

## Where this leaves the product

Honest capability summary as of this measurement round:

- Cross-pitch interferers (roughly 50+ Hz pitch distance): strong
  suppression, 20-40 dB. Much of a real office's noise is here.
- Same-pitch interferers (within ~20 Hz): pass through essentially
  unattenuated regardless of SNR, model size, or enrollment conditioning.
- Stationary non-speech noise: 9-27 dB suppression depending on mode.
- Net effect in a real loud office: substantial noise reduction, not
  silence. Nearby same-pitch talkers remain audible.

The pitch-distance dependency suggests the model family's extraction is
dominated by pitch cueing. Improving same-pitch separation likely requires
timbre-discriminative training or spatial cues (a second microphone), both
out of scope for the current model weights.


## Multi-phrase enrollment (measured)

Upstream's long-call mechanism: each enrollment phrase runs through the enroll
graph on its own and the outputs concatenate along their time axes
(enroll_n axis 1, k axis 3, v axis 2). The published chunk graphs freeze the
conditioning shapes statically, but re-exporting the metadata with dynamic
axes is enough — the patched graph loads, accepts concatenated conditioning,
and produces finite correct output with no other surgery. submarine-core
detects dynamic conditioning dims and enrolls up to five 3-second phrases when
the model allows it, falling back to single-phrase behavior on the published
static graphs.

Measured here on the loud-office fixtures (x7-longcall, int8, dynamic-patched):

| probe | 1 phrase | 5 phrases |
|---|---|---|
| same-pitch interferer attenuation | −6.5 dB | −6.5 dB |
| low-pitch interferer attenuation | +21.2 dB | +21.6 dB |
| target retention | +6.6 dB | +6.6 dB |

Outputs differ sample-by-sample (max diff 0.021), so the concatenated
conditioning is genuinely active — but it does not move the extraction
boundary. The upstream +5.3 dB figure (32.3 to 37.6 dB) is median background
suppression across long-call streams, which mostly measures cross-pitch
babble and dropout robustness, not pitch-proximity selectivity; their dropped
caller phrases count (7 to 1 of 199) is the real user-facing benefit. The
same-pitch wall is architectural and enrollment-side improvements do not
move it. Inference cost of 5-phrase conditioning measured p50 5.96 ms /
p95 7.92 ms per 40 ms packet against ~4.3/5.1 ms single-phrase — affordable
on desktop, material on the weakest hardware target.
