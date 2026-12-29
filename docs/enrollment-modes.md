# Enrollment modes: individual and group isolation

Submarine isolates voices by enrollment: a short recording of a speaker is
reduced by the enrollment model to a speaker embedding, and the streaming
extraction model keeps sounds matching that embedding while suppressing
everything else.

## Individual mode

One enrollment file, one isolation stream. Validated on real recorded speech
(female target, equal-level male competing talker):

| Measurement | Result |
|---|---:|
| Enrolled voice retention | +0.6 dB |
| Non-enrolled competing voice | −26.5 dB |
| SI-SDR improvement on mixture | +11.8 dB |

Enrollment inversion test: enrolling the *other* speaker inverts the behavior
(male enrollment: male passes at +0.7 dB, female suppressed −24.7 dB), proving
the pipeline selects by voice identity rather than by loudness or noise shape.

## Group mode: what we measured

Goal: several enrolled speakers should all pass while everyone else is
suppressed.

### Rejected design: averaging enrollment tensors

The first implementation averaged the enrollment tensors (`enroll_n/k/v`)
element-wise across members and ran a single stream. Measured on real speech
with a two-member group (female + male):

| Input | Individual mode (female) | Averaged embedding |
|---|---:|---:|
| Female target | +0.6 dB (retained) | **−20.1 dB (suppressed!)** |
| Male interferer | −26.5 dB | +0.6 dB (passed) |

The averaged embedding is not the union of the two speakers: it behaves like a
phantom voice closer to one member, suppressing the other enrolled member
almost as strongly as an unenrolled voice. The enrollment tensors are
nonlinear model state, not speaker-independent features, so arithmetic on them
has no speaker-union meaning. Averaging raw enrollment *audio* is even worse
(the mixture is noise to the enrollment model).

### Shipped design: parallel streams

Group mode runs one isolation stream per enrolled member over the same input
and sums the outputs:

```
input frame ─┬─ stream(member A) ─ out_A ─┐
             ├─ stream(member B) ─ out_B ─┼─ sum ── output
             └─ stream(member C) ─ out_C ─┘
```

Each member's voice passes through their own stream at full retention and is
suppressed ~25 dB in the other members' streams, so the sum is dominated by
the union of enrolled voices. Measured with the same two-member group:

| Input | Parallel-stream group |
|---|---:|
| Female target | +0.6 dB (retained) |
| Male "interferer" (enrolled) | +0.7 dB (retained) |

### Cost

CPU usage scales linearly with member count: each stream is a full inference
pipeline. Two members ≈ 2× inference cost. This is the price of correct union
semantics; group mode is therefore a quality/flexibility feature, not the
default for constrained hardware. A model-level multi-enrollment mechanism
(per-frame best-match over embeddings inside a single inference pass) is the
promising optimization and is tracked as research in issue #6.

## Group mode with no filtering

"Group, no filter" is a pass-through mode: the virtual microphone carries the
raw microphone signal with only the output gain staging applied. It exists so
users can compare and fall back without changing meeting-app settings.

## Cost of parallel streams (measured)

Group mode runs one isolation stream per enrolled member and inference cost
scales linearly: measured on the reference VM at the Low profile (int8,
40 ms frames, 1 thread), single-stream inference costs ~7.5 ms per frame
while two members cost ~14 ms — double, as expected. Consequence for weak
hardware: a machine 3-5x slower than the reference (the 2012-class dual-core
target) would sit at 60-90% of the frame budget with a single stream and
cannot sustain group mode at all. Group mode should be presented as a
capability that requires hardware headroom; the UI already surfaces overload
warnings and the automatic stepdown, but there is no model cheap enough today
to run multi-member isolation on the oldest target hardware.
