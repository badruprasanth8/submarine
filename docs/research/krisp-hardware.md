# Public research notes: Krisp hardware optimization

This file separates public evidence from inference. It is not a copy of Krisp design and must not be treated as access to proprietary implementation details.

## Verified public evidence

### CPU-first deployment

Krisp says its SDKs run on CPU and are implemented as native C/C++ libraries across server, desktop, mobile, browser/WASM, WebRTC, and Electron integrations.

Sources:

- [Krisp RTC SDK platforms](https://developers-docs.krisp.ai/docs/supported-platforms)
- [Krisp VIVA SDK platforms](https://developers-docs.krisp.ai/docs/supported-platforms-server)
- [Krisp developer SDK overview](https://krisp.ai/developers/)

### Small model ladder

Krisp documents multiple models selected by quality and CPU budget:

- Outbound NC pro: 5.8 MB.
- Outbound NC medium: 5.7 MB.
- Outbound NC lite: 2.8 MB.
- Outbound BVC pro: 14.7 MB.
- Outbound BVC lite: 8.6 MB.

Krisp says the small NC model is about 7× faster than the big model. It also warns that architecture matters as much as file size: two models can be similar size but consume different CPU.

Source: [Krisp model selection guide](https://developers-docs.krisp.ai/docs/rtc-model-guide-bvc-nc)

### Frame-based streaming and operating sample rates

The SDK supports frame durations including 10, 15, 20, 30, and 32 ms and sample rates from 8 kHz to 96 kHz. Audio is resampled into the model operating rate and back. Krisp documents about 25 ms algorithmic latency for 10 ms frames at 16 kHz in one NC example.

Sources:

- [Krisp Device SDK](https://developers-docs.krisp.ai/docs/desktop-sdk-bvc)
- [Krisp BVC/NC overview](https://developers-docs.krisp.ai/docs/krisp-rtc-bvc-nc)

### FP16 execution

Krisp's public CPU optimization post reports:

- FP16 execution reduced a 20 ms Voice Isolation frame from about 3.00 ms p95 to 1.48 ms on one 16-vCPU Graviton3 test.
- Maximum concurrent streams on that machine rose from 76 to 137.
- FP16 helped CPUs with native FP16 hardware, including Graviton3 and Sapphire Rapids, but not Ice Lake.
- SDK changelog reports 38–50% lower execution time for Voice Isolation models on AVX-512 and ARMv8-A hardware when low precision is enabled.

Sources:

- [Krisp FP16 CPU optimization post](https://krisp.ai/blog/voice-isolation-cpu-optimization/)
- [VIVA C/C++ SDK v9.21.0 changelog](https://developers-docs.krisp.ai/changelog/viva-cc-sdk-v9210)

### SIMD and WASM

Krisp's browser/WASM work used XNNPACK and later added SIMD support. Their 2020 browser post says a model about 10× smaller than the main model made browser processing feasible under strict Chrome audio deadlines.

Sources:

- [How Krisp shrunk a DNN to run inside Chrome](https://krisp.ai/blog/how-we-shrunk-dnn-to-run-inside-chrome/)
- [JS SDK v1.2.0 SIMD changelog](https://developers-docs.krisp.ai/changelog/js-sdk-v120-simd-support)

### Device compatibility matters

Krisp's BVC model works at 32 kHz and requires audio bandwidth above narrowband 8 kHz. Krisp recommends wired USB boom headsets, says Bluetooth can work but is less reliable, and uses device allow/block lists because some devices report wideband capture while actually providing narrowband-quality audio.

Sources:

- [Krisp BVC/NC overview](https://developers-docs.krisp.ai/docs/krisp-rtc-bvc-nc)
- [Krisp headset recommendations](https://help.krisp.ai/hc/en-us/articles/27985368822556-Headset-and-audio-recommendations-for-Krisp)

### Voice isolation approach

Krisp says BVC removes background voices without user enrollment. This is different from the currently validated Submarine prototype, which uses explicit target-speaker enrollment. Krisp's exact method is proprietary.

A granted Krisp patent describes DFT/STFT features, neural-network ratio masks, and noise-model approximation for general speech enhancement. A patent does not prove current production implementation details.

Source: [US11100941B2](https://patents.google.com/patent/US11100941B2/en)

## Inference for Submarine design

These are design lessons, not verified Krisp internals:

1. **Small specialized models beat giant general models** for this workload.
2. **Memory bandwidth matters** almost as much as arithmetic because streaming models repeatedly move weights and activations.
3. **Quantization/FP16/SIMD are essential** but only when the CPU supports them natively.
4. **Architecture-specific runtime dispatch** is better than shipping one lowest-common-denominator binary or forcing users to choose.
5. **CPU may beat GPU/NPU** for a tiny low-batch real-time model, because accelerator transfer and scheduling overhead can dominate.
6. **A model ladder is required** because one model cannot optimally serve both modern NPUs and a 2012 dual-core Athlon.
7. **Device quality classification is part of the product** because narrowband Bluetooth input can destroy the information needed for voice separation.
8. **Measure total call performance**, not just neural-network throughput: startup time, memory copies, buffering, clock drift, underruns, and power all matter.

## Open questions for Submarine

- Can x7 q8mlp run below RTF 0.5 on the user's exact Athlon machine?
- Does x11 provide acceptable quality as a fallback, or is its speech leakage too high?
- Can ONNX Runtime execution providers usefully accelerate this exact streaming model, or do unsupported operators split the graph?
- Is FP16 useful on Apple Silicon and modern ARM while preserving output quality?
- Is DirectML/QNN/CoreML worth the startup latency and complexity for a small streaming model?
- Can memory usage be reduced below the prototype's roughly 89 MB RSS without hurting stability?
