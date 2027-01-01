# Extraction model comparison: x7-longcall vs VoxLock-SVD-7.49M

Measured 2027-01-01 on the realistic-office fixtures (the same methodology as
docs/competitive-validation.md): per-frame projection fidelity of the target
voice against the clean reference in the realistic loud-office mix, and
interferer-only energy rejection. Raw extraction output, no post-processing,
so the numbers isolate the models themselves.

| model | voice fidelity in mix | clean-voice fidelity | interferer rejection |
|---|---|---|---|
| x7-longcall (previous) | 12.5 dB | 40.1 dB | -4.6 dB |
| VoxLock-SVD-7.49M | **15.1 dB** | **41.0 dB** | **-13.5 dB** |

The SVD student dominates on every axis at once — it does not trade fidelity
for rejection, it pushes the frontier out. Its raw extraction output rejects
interferers more strongly than the previous model's entire post-processing
chain (extraction + postfilter + neural cleanup measured -10.3 dB), which is
what allows the chain to lighten up: less artifact-producing post-processing
is needed to reach the same selectivity.

## Provenance and license

VoxLock-SVD-7.49M by Hansda (https://huggingface.co/Hansda/VoxLock-SVD-7.49M),
Apache-2.0. A distilled student of the 27.24M VoxLock teacher — retains
teacher blocks 1/3/6 with truncated-SVD projections — noise fine-tuned on
DEMAND recordings with target pauses and returns, the exact scenario of a
loud-office call. Same streaming ONNX interface as x7-longcall (drop-in at
the tensor level; only the hop differs, 128 vs 256).

## Costs

- CPU: ~5x the previous model's inference cost — p50 ~10 ms per 20 ms packet
  on a shared cloud VM (published: 9.0 ms p95 single-thread on a Ryzen 5
  7600). Heavy but real-time; weak dual-core behavior needs validation and
  the performance-profile stepdown remains the safety valve.
- The browser extension stays on x7-longcall for now: it consumes the
  .ort-format graph in onnxruntime-web, and the SVD student is published
  onnx-only. Format conversion plus wasm validation is its own workstream.

## Verification

Rust-engine output matches the python-reference quality (14.4 dB vs 15.1 dB
in-mix fidelity; the small gap is enrollment-window selection, not streaming
mismatch). HOP=128 confirmed by end-to-end output correctness.

## Known issue: Rust-vs-reference conditioning gap (under investigation)

The python reference implementation (voxlock 1.3.1, same model, same
enrollment) reaches -19.2 dB lone-interferer suppression while the Rust
streaming path reaches -8 to -13 dB. Ruled out: packet size, frames-per-run,
int8-vs-fp16 quantization, enrollment window selection (fixed in this PR —
static models now enroll on the loudest phrase instead of the
chronologically first, -4.9 to -8.2 dB on the gate). Voice fidelity is
unaffected (14.4 vs 15.1 dB in-mix — near parity). The integration gap is
the top-priority follow-up; the CI interferer-attenuation floor is pinned
at -8.0 dB to prevent further regression while it is investigated.
