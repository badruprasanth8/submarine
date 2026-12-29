# Latency budget: measured evidence

End-to-end latency of the live path (microphone → isolation → virtual
microphone capture) was measured with the envelope-onset and
cross-correlation estimators in `scripts/test-linux-live.sh` across a
matrix of buffering configurations. The question being answered: can we
meaningfully beat the default ~110 ms by tightening buffers?

## Measurements (10 s runs, real-speech fixture, balanced profile)

| Config | prefill | input/output buffer | xcorr latency | output drops | verdict |
|---|---|---|---|---|---|
| baseline | 40 ms | 20 ms | **110 ms** | **0** | clean |
| tight | 20 ms | 10 ms | 90 ms | 8814 (+469k stale) | broken audio |
| loose | 80 ms | 40 ms | 160 ms | 0 | clean but worse |

Envelope-onset estimates (50/100 ms for baseline/loose) measure first
audible output; the cross-correlation figure is the more honest
sustained-latency number because it tracks the whole utterance.

## Conclusions

1. **The defaults already sit at the knee.** Halving every buffer bought
   only ~20 ms while destroying the output queue — 8814 dropped frames in
   10 seconds means audible constant glitching. The pipeline cannot
   sustain sub-20 ms buffering against a 20 ms processing frame plus
   inference variance (p95 ~4-7 ms on this machine, worse on legacy CPUs).
2. **Prefill is not the dominant cost.** Going from 40 ms prefill to
   20 ms barely moved total latency, which means the majority of the
   ~110 ms lives in the PulseAudio/PipeWire buffering chain and the cpal
   callback sizing, not in our queue geometry.
3. **Per-profile latency differentiation is not worth it.** A "Strong =
   low latency" tier would buy little; the costs are structural.

## Where real latency wins would come from

- PipeWire-native graph routing instead of the PulseAudio compatibility
  layer: the null-sink + remap-source chain adds buffering at each hop.
  The PipeWire validation harness already exists; making the production
  engine PipeWire-aware is the meaningful latency project.
- Frame size 10 ms: halves the algorithmic floor but doubles inference
  rate — only viable on modern CPUs, and inference cost per second does
  not scale down linearly (measurements in
  `docs/compression-fallback.md`), so this trades directly against legacy
  support.

## Note on measurement environment

These numbers were measured against PulseAudio null sinks whose clocks
drift at percent scale (see `docs/validation.md`), so absolute values
carry uncertainty; the *relative* comparison across configurations is
the robust result. Real-hardware measurement belongs to the hardware
validation backlog item.
