# GPU/NPU execution providers: the decision

Question inherited from the product brief: Krisp takes advantage of
whatever silicon the machine has — CPU SIMD, GPU, NPU. Should Submarine?
Researched against what ONNX Runtime actually ships and what our model
actually costs.

## The blocking fact: official ONNX Runtime builds are CPU-only

`load-dynamic` links whatever shared library it is given, but the EPs
are compiled *into* that library. Microsoft's official release assets —
the exact ones our release pipeline downloads — contain only the CPU
execution provider:

| EP | Platform | Separate build required |
|---|---|---|
| DirectML | Windows GPU (any vendor) | yes — not in `onnxruntime-win-x64` |
| CUDA | Linux/Windows NVIDIA | yes — plus cuDNN dependency chain |
| QNN | Snapdragon NPU | yes — plus Qualcomm SDK licensing |
| CoreML | macOS ANE/GPU | build-dependent — verify per asset before relying on it |
| OpenVINO | Intel CPU/GPU/NPU | yes — separate distribution |

Each enabled EP is another release matrix leg, another set of runtime
DLLs users must have, another support surface — multiplied across five
archives we already ship.

## The economic fact: our model is too small to profit

Measured numbers from `docs/compression-fallback.md`: x7 inference costs
2-10 ms per 20 ms frame on CPU — 10-35% of *one core*. GPU offload of a
model this size pays fixed costs that do not scale down:

- host↔device buffer copies every 20 ms frame,
- session/graph partitioning warmup at startup (seconds, sometimes),
- driver power-state transitions that hurt exactly the laptops we care
  about.

For tiny streaming models the offload overhead routinely exceeds the
compute saved — this is why Krisp's own design is CPU-first with FP16
fallbacks on capable CPUs, per `docs/research/krisp-hardware.md`.

## The quantization conflict

Our fastest variants are int8/q8 quantized — optimized for CPU integer
kernels (MLAS). GPU execution providers run fp32/fp16 math; quantized
graphs either fall back to CPU for the quantized operators (partitioning
the graph into copy-bound fragments) or dequantize, losing exactly the
speedup the quantization bought.

## Decision

**CPU-first is the correct architecture for v1, permanently for the
current model family.** The adaptive ladder (Strong → Balanced → Low →
documented passthrough) already handles weak machines; SIMD/F16 CPU
kernels handle strong ones.

Revisit only if all three become true:

1. a future model is large enough that CPU inference exceeds ~50% of a
   core on mainstream hardware,
2. measurements show end-to-end offload latency *lower* than CPU for
   that model (not just higher throughput),
3. the packaging cost of EP-specific runtime builds is justified by a
   user population that actually has the hardware.

The integration hook, if that day comes: `ort` supports EP registration
at session-build time behind cargo features; `VoxlockEngine::new` is the
single construction site, so the change is additive and small.
