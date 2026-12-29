# Hardware acceleration strategy

Submarine should be CPU-first, not CPU-only. The correct product behavior is automatic use of whatever local hardware is beneficial, with safe fallback.

## What public Krisp evidence suggests

Verified public facts from Krisp documentation and posts:

- Krisp SDKs are CPU-based and ship as small native C/C++ libraries across desktop, server, mobile, and WASM/browser targets.
- Krisp uses different models for different budgets rather than one universal model.
- Public model files are only a few MB to roughly 15 MB, much smaller than large general-purpose AI models.
- Krisp supports multiple frame sizes and sample rates, then resamples around the model operating rate.
- Krisp added SIMD in its browser/WASM SDK.
- Krisp later exposed `enableLowPrecisionExecution` for FP16 execution. Krisp reports roughly 38–50% lower CPU execution time on supporting AVX-512 and ARMv8-A hardware, and about 2× server call capacity in one Graviton3 measurement.
- Krisp's Background Voice Cancellation does not require user voice enrollment; it uses a proprietary primary-speaker/background-voice model. That differs from Submarine's currently validated enrollment-based approach.
- Krisp uses device allow/block lists because some Bluetooth or narrowband devices do not provide enough audio bandwidth for reliable background-voice cancellation.

Inferences, not verified implementation facts:

- Krisp very likely uses highly optimized integer/FP16 matrix kernels, graph-level operator fusion, small quantized or low-precision networks, architecture-specific binaries/dispatch, and careful memory reuse.
- Krisp probably avoids GPU/NPU for ordinary desktop inference because a small real-time audio model can be CPU-efficient and because accelerator setup/copy overhead can exceed the benefit.
- Their low memory footprint likely comes from small models plus streaming state reuse, not one magic compression trick.

These inferences should guide design, but must not be represented as known Krisp internals.

## Submarine hardware tiers

| Tier | Target examples | Strategy |
| --- | --- | --- |
| Legacy x86-64 | Athlon II, older Intel/AMD, no AVX | SSE2-compatible CPU baseline, q8/x7 first, 40 ms frame, one thread |
| Modern x86-64 | AVX2 Intel/AMD | optimized quantized CPU kernels, 20 ms or 40 ms adaptive |
| High-end x86-64 | AVX-512 FP16, Sapphire Rapids+ | evaluate FP16/AVX-512 paths; use only if quality/latency improve |
| ARM64 baseline | Raspberry Pi, older ARM laptops | NEON CPU baseline, quantized kernels |
| Modern ARM64 | Apple Silicon, Snapdragon/Graviton | NEON/FP16 or platform accelerator if it wins measured latency/power |
| GPU | NVIDIA/AMD/Intel discrete or integrated | optional backend, only where model/latency/power benefit is real |
| NPU | Intel AI PC, Qualcomm X Elite, Apple Neural Engine | optional power-saving backend, carefully tested for operator compatibility |

32-bit x86 should not be a launch target. “Legacy x86” in this project means 64-bit x86-64 CPUs with old SIMD baselines, not 32-bit Windows/Linux.

## Backend candidates

| Platform | CPU baseline | SIMD / low precision | GPU/NPU candidates |
| --- | --- | --- | --- |
| Windows x64 | ONNX Runtime CPU / custom kernels | AVX2, AVX-512, FP16 where available | DirectML, OpenVINO, CUDA/TensorRT, Qualcomm QNN on ARM64 Windows |
| Windows ARM64 | NEON-capable ARM64 CPU path | NEON FP16/dot-product where supported | Qualcomm QNN |
| macOS Intel | x86-64 CPU | AVX2 where present | CoreML only if worthwhile |
| macOS Apple Silicon | ARM64 NEON CPU | NEON/FP16 | CoreML / Apple Neural Engine |
| Linux x64 | SSE2 baseline plus AVX dispatch | AVX2/AVX-512/FP16 dispatch | OpenVINO, CUDA/TensorRT where practical |
| Linux ARM64 | NEON CPU | NEON FP16/dot-product | vendor-specific only later |
| Browser/WASM | portable WASM | WASM SIMD | WebGPU/WebNN later |
| Android future | NEON CPU / XNNPACK | FP16/dot-product | NNAPI or vendor delegates |
| iOS future | NEON CPU / XNNPACK | FP16 | CoreML |

## Why NPU/GPU are not automatic wins

The current candidate model is small and streaming. Accelerator offload can lose because of:

- session/model compilation time,
- memory copies between CPU and accelerator,
- unsupported operators splitting the graph,
- batch size effectively being one,
- strict 20–40 ms deadlines,
- driver/runtime installation complexity,
- power and thermal behavior differing from benchmark throughput.

Therefore acceleration must be judged by measured end-to-end latency, RTF, dropouts, power, and quality—not by whether an NPU exists.

## Automatic selection algorithm

1. Detect OS, architecture, CPU features, memory, power source, and available runtimes.
2. Select candidate model variant based on memory/CPU class.
3. Select candidate backend list.
4. Initialize with a short hidden micro-benchmark using representative audio.
5. Reject any backend with high startup cost, unstable latency, incorrect output, or excessive memory.
6. Continue monitoring overruns during real calls.
7. Drop to a cheaper model/backend if sustained RTF or p95 latency crosses threshold.
8. Never require the user to understand execution providers.

## Current implementation state

`submarine-core::recommend_runtime_plan` now implements the first CPU-first tier selection:

- x86 machines without AVX2, with no more than two cores, or with under 6 GB RAM use `chunk_q8_mlp.ort`, 40 ms frames, and one inference thread.
- AVX2 x86 machines currently default to `chunk_int8.ort`, 20 ms frames, and one inference thread because int8 measured faster on the development VM.
- ARM64 currently uses the smaller q8mlp model until NEON/FP16 measurements exist on-device.
- AVX-512 FP16, ARM FP16, GPU, and NPU are marked as probe candidates only; they are not used without micro-benchmarking, output validation, and fallback.

The benchmark and Linux live prototype both use this plan unless explicit environment overrides are supplied. This is the first adaptive layer, not yet the full execution-provider abstraction.

## Memory strategy

- Use one streaming model instance per microphone stream.
- Reuse feature/input/output buffers.
- Avoid per-frame allocations.
- Keep the model file small and memory-map or load once.
- Avoid loading multiple quality models simultaneously.
- Do not run transcription, translation, or other AI features on legacy mode.

The measured benchmark prototype uses about 89 MB RSS, mostly runtime/model infrastructure. A production target should be lower, but the first requirement is predictable memory rather than a vanity minimum.

## Initial model ladder

Public VoxLock-distill measurements on Apple M4 Pro provide a useful starting point, but must be revalidated on target hardware:

| Candidate | Approx. size | Published quality signal | Intended role |
| --- | ---: | --- | --- |
| x7-longcall q8mlp | about 19.7 MB chunk+enroll | WER 5.03%, leak 0.98/min | quality/legacy-balanced first candidate |
| x7-longcall int8 | about 24.5 MB chunk+enroll | WER 4.94%, leak 0.98/min | compare where int8 kernels are faster |
| x11 q8mlp | about 14.9 MB chunk+enroll | WER 6.48%, leak 6.85/min | possible cheaper fallback |
| x17 q8mlp | about 11.9 MB chunk+enroll | WER 8.95%, leak 15.07/min | emergency fallback only unless real-world quality is acceptable |

Do not choose the fallback only from file size or FLOPs. The correct output is a measured quality-versus-RTF frontier.

## Runtime performance profiles

`SUBMARINE_PROFILE` (auto, low, balanced, strong) selects the user-facing
performance mode in both `submarine-live` and `submarine-bench`; explicit
`CHUNK_FILE`/`FRAME_MS`/`VOXLOCK_THREADS` overrides still win for testing.

- `low`: smallest quantized model, 40 ms frames, one thread on any machine —
  the mode for legacy dual-core/4 GB hardware and battery saving.
- `balanced` (default): the hardware recommendation unchanged.
- `strong`: quality/latency first — int8 model, 20 ms frames, two inference
  threads when at least four cores are available.

Measured on the development VM (10 s synthetic mixture): low RTF 0.116,
balanced RTF 0.126, strong RTF 0.133. The benchmark matrix
(`scripts/benchmark-matrix.sh`) runs all three profiles so every platform
records its own evidence. The tray UI should expose exactly these three modes
and never expose execution-provider details to users.

## Student variant comparison (measured 2026-12-29)

The published model family trades speed against extraction quality. Measured
on the loud-office fixtures with identical single-phrase enrollment,
int8 quantization, 1 thread, 40 ms packets:

| variant | inference p50 | same-pitch interferer | low-pitch interferer | target retention |
|---|---|---|---|---|
| x7-longcall | ~4.3–5 ms | −6.5 dB (the wall) | +21.2 dB | +6.6 dB |
| x11-fd48x3-h256 | ~2.9–3.7 ms | −6.5 dB (same wall) | +12.8 dB | +6.5 dB |

x11 is the fastest published student that stays close on upstream WER, but
"close" is word error rate — on extraction selectivity it gives up 8.4 dB of
cross-pitch suppression against x7-longcall. Same-pitch extraction is
identically bounded in both (the wall is architectural). Retention unchanged.

Profile guidance: x7-longcall remains the right default at every profile on
hardware that sustains it — the quality cost of x11 is real and the speed
benefit only matters where x7 cannot keep up. If measurements on genuinely
weak hardware (the 2012-class dual-core target) show x7-longcall missing the
frame budget at the Low profile, x11 is the measured fallback: roughly 30%
faster inference for 8.4 dB less cross-pitch suppression. Do not make that
swap speculatively — the decision needs measurements on the actual hardware.
