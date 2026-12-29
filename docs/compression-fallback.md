# Compression and fallback frontier

How the two VoxLock chunk variants trade compute for quality, measured on the
development VM (AVX2 Xeon, 2.4 GHz fixed), plus the legacy-CPU evidence from
the feasibility spike. This is the data behind the runtime profile ladder
(`docs/performance-profiles.md`).

## Measured frontier

Same input (real-speech competing-talker mixture), same enrollment, release
build:

| Configuration | RTF (lower = cheaper) | Inference p50 |
|---|---:|---:|
| chunk_int8, 40 ms frames, 2 threads | 0.095 | — |
| chunk_q8_mlp, 40 ms frames, 1 thread | 0.104 | — |
| chunk_int8, 40 ms frames, 1 thread | 0.124 | — |
| chunk_int8, 20 ms frames, 1 thread | 0.129 | — |
| chunk_q8_mlp, 20 ms frames, 1 thread | 0.149 | 2.69 ms |
| chunk_q8_mlp, 20 ms frames, 2 threads | 0.168 | — |
| chunk_int8, 20 ms frames, 2 threads | 0.245 | — |

Output quality: the int8 and q8_mlp outputs correlate at **0.9998** (lag 0) on
the real-speech mixture — the variants are perceptually equivalent, so RTF is
the only axis that matters when picking between them. Peak RSS is ~89–91 MiB
for both.

Observations:

- **More threads usually hurt.** At 20 ms frames the per-frame work is too
  small to amortize ONNX thread-pool synchronization; 2-thread int8 nearly
  doubles cost. This is why every runtime profile uses one inference thread.
- **40 ms frames are the cheap end of the frontier** (up to 26% less CPU than
  20 ms) at the cost of +20 ms latency. Low profile uses them; Balanced and
  Strong use 20 ms for responsiveness.
- **Which variant is faster depends on the CPU, not the model.** On this AVX2
  machine int8 wins slightly; on legacy SSE2-only hardware the spike measured
  the reverse (below).

## Legacy (SSE2-only) measurements — Athlon II proxy

From the feasibility spike, ONNX Runtime forced onto its SSE2 fallback path
(Phenom-class feature set, no SSE4/AVX), Skylake Xeon 2.4 GHz:

| Configuration | RTF | Notes |
|---|---:|---|
| q8_mlp, 40 ms, 1 thread | 0.23 | best legacy variant |
| q8_mlp, 20 ms, 1 thread | 0.30 | |
| int8 variants | slower | int8 kernels rely on AVX2/VNNI fast paths |

Scaling by PassMark single-thread scores (conservative, +30% inference-vs-
benchmark penalty): an Athlon II X2 250 lands around RTF 0.27–0.35 with
q8_mlp/40 ms/1t — real-time with headroom on one core. This is why the Low
profile is the recommended default for pre-AVX2 machines and why the runtime
picks q8_mlp when AVX2 is absent (`SUBMARINE_FORCE_SSE2` testing path in the
spike).

## Fallback ladder

If the primary extraction cannot sustain real time on a machine, the fallbacks
in order of preference:

1. **Drop to 40 ms frames** — free ~25% CPU, costs 20 ms latency.
2. **q8_mlp instead of int8 on legacy CPUs** — the SSE2-friendly kernels.
3. **Passthrough (group no-filter) mode** — zero model cost, full bandwidth;
   isolation is lost but calls keep working. Already user-selectable.
4. RNNoise-class lightweight denoiser — not implemented; quality is strictly
   worse (no competing-voice rejection, measured −2.6 dB interferer leakage vs
   −14.6 dB in the spike) so this is a last resort, not a roadmap item.

GPU/NPU offload is deliberately absent from the ladder: for a 20 ms single-
stream workload the copy/setup overhead exceeds the compute saved on every
consumer device class we measured or researched (see
`docs/hardware-acceleration.md`).

## Reproducing

```
export ORT_DYLIB_PATH=/path/to/libonnxruntime.so
bash scripts/benchmark-matrix.sh input_mixture.wav target_enroll.wav out/
```

Each `out/*.log` carries RTF, inference percentiles, peak RSS, and an output
checksum so quality regressions are diffable across machines.
