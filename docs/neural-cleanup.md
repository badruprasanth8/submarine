# Neural cleanup stage — measurements

The optional DeepFilterNet second stage chained after voiceprint extraction.

## Voice-fidelity repair (the decisive measurement)

Brutal loud-office fixture, voice-frame fidelity of the output against the
clean target reference (SI-SDR-style per-frame projection, higher = more
natural voice):

| chain | median fidelity | p10 |
|---|---|---|
| extraction alone | 6.5 dB | -2.7 dB |
| extraction + neural cleanup (atten 30) | **10.2 dB** | +1.5 dB |
| extraction + neural cleanup (atten 45) | 10.2 dB | +1.7 dB |

**Neural cleanup is not merely leak removal — it repairs voice naturalness
by +3.7 dB.** Attenuation limit 30 dB is the sweet spot; 45 dB adds nothing
(hence the compiled-in default of 30).

Combine with the leak measurements (docs/traffic-validation.md — zero
interferer leak with cleanup on vs continuous leak without) and the stage
wins on both axes, which is why it ships default-on. The cost: inference
CPU roughly doubles (~17% -> ~35% of one core on the validation machine)
and latency grows ~10 ms. Weak-hardware escape: Settings toggle off; the
overload warning names it.

## Platform constraint

Cleanup runs at 48 kHz only — the model's native rate. When the output
device runs at another rate the engine logs and skips it. The virtual
cable runs at 48 kHz on all three platforms, so the meeting path always
qualifies.
