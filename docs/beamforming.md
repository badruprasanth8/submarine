# Dual-microphone beamforming: feasibility research

The question: can a second cheap microphone break the same-pitch wall?
The neural extractor passes same-pitch overlapping talkers because they are
spectrally indistinguishable from the enrolled voice. Spatial information
is pitch-independent — an interferer physically *over there* is separable
no matter how similar their voice sounds. This document measures what the
physics actually offers for the hardware our users really have: cheap wired
headsets, earbud inline mics, laptop built-ins, and Bluetooth headsets.

All numbers below are from the simulation in `scripts/beamforming_sim.py`
(free-field spherical propagation, speech-band 300-3400 Hz averages) unless
a literature source is named.

## What fixed beamforming buys (measured in simulation)

Two-mic delay-and-sum steered at the mouth, interferer suppression in dB:

| geometry | interferer position | suppression |
|---|---|---|
| boom headset + laptop mic (30 cm apart) | colleague side/front/behind, 0.7-1.5 m | **-3.0 to -3.4 dB** |
| earbud inline mic pair (4 cm spacing) | colleague 1 m | -0.3 dB |
| laptop built-in pair (7 cm spacing) | colleague 1 m | 0.0 to -3.6 dB |

Fixed delay-and-sum is nearly worthless — a few dB at best, nothing at
earbud spacing. This matches array theory: two microphones have one spatial
degree of freedom, and a fixed beamformer spends it badly for point-source
near-field geometries. **The naive version of this idea is dead; do not
build it.**

## What adaptive beamforming could buy (literature)

Adaptive null-steering (MVDR / GSC / blocking-matrix designs) continuously
estimates the interferer's direction and places a null there — that is
where the real numbers live:

- anechoic, well-separated interferer: 15-20 dB nulls are routine
- **real office reverb (the case that matters): 5-10 dB is realistic**
  (reverb smears directional cues; every surface reflection is another
  interferer from another direction)
- performance collapses when interferer and target are close to the same
  direction as seen from the array — with a 30 cm baseline, two people
  sitting next to each other across a desk are often within a few degrees

5-10 dB sounds modest next to the extractor's 20-40 dB cross-pitch numbers,
but it attacks exactly the failure mode the extractor cannot touch:
**same-pitch overlapping talkers get 5-10 dB quieter regardless of their
voice.** It also raises input SNR for the extractor, which measuredly
improves extraction quality on everything else. The two stages compose
multiplicatively in dB — genuinely complementary.

## The hardware reality per device class

| device | usable for beamforming? | why |
|---|---|---|
| wired boom headset + laptop built-in mic | **yes — the realistic pair** | both present simultaneously, physical separation 20-40 cm, boom proximity already gives +6-12 dB SNR before processing |
| two cheap USB mics | yes, best controlled case | same bus, similar clocks — the right prototype rig |
| earbud inline mic + laptop mic | marginal | separation exists but the inline mic is often mid-chest — poor geometry, clothing noise |
| Bluetooth headset mic | **no — rejected** | HFP uplink is narrowband (8/16 kHz mSBC), 100-200 ms latency with jitter, and the clock relationship is inside the bluetooth stack where we cannot correct it. Aligning it to another mic is a losing game |
| laptop built-in array capsules | mostly no | Windows hides array channels behind the audio processing object in most drivers; Linux sometimes exposes them. Cannot be a product dependency |

## The engineering crux: clock synchronization

Two capture devices are two independent crystals. Submarine's own pipeline
measures ~800 ppm drift on typical consumer pairs — the alignment between
the two streams slips **subsample-per-millisecond**. Beamforming needs
subsample-accurate alignment held continuously: misalignment of even one
sample at 16 kHz reshuffles the phase relationships the null depends on.

The solution is continuous cross-correlation tracking with fractional-delay
resampling — well-understood DSP, feasible at 16 kHz within our CPU budget,
but it is real engineering: the tracker must be robust to silence, reverb,
and the interferer itself dominating the correlation. This is the part of
the project most likely to consume the time budget, and it should be
prototyped and measured before anything else is built.

## Recommended path (small, measured steps)

1. **Prototype rig first**: two cheap USB mics on one machine — same bus
   minimizes the clock problem and isolates the acoustics question. Measure
   adaptive-null suppression in a real room with reverb, not simulation.
   Budget: the price of two usb mics; no product code.
2. If reverb-room suppression measures above ~5 dB, build the drift-tracking
   alignment stage and measure it as a front-end feeding the existing
   extractor on the babble harness — same-pitch attenuation is the metric
   that decides everything.
3. Only then wire the wired-headset + laptop-mic production path.

Reject criteria up front: below 5 dB in reverb, or alignment tracking that
costs more CPU than the inference itself — either one kills the project.

## What this does not fix

- single-microphone capture stays exactly as capable as today — beamforming
  is additive hardware, never a requirement
- Bluetooth-only users get nothing from this (see table) — their path
  remains the neural extractor alone
- nothing here removes reverb; nulling suppresses the direct path best
