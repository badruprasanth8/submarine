# Submarine backlog

Canonical tracking lives in [GitHub issues](https://github.com/badruprasanth8/submarine/issues). This file is a milestone-oriented summary.

## Milestone 0 — validation and project foundation

- [#1 Build independent Rust streaming voice-isolation core](https://github.com/badruprasanth8/submarine/issues/1)
- [#2 Build portable CPU benchmark harness](https://github.com/badruprasanth8/submarine/issues/2)
- [#4 Validate office voice-isolation quality and call latency](https://github.com/badruprasanth8/submarine/issues/4)
- [#5 Design adaptive CPU/GPU/NPU acceleration layer](https://github.com/badruprasanth8/submarine/issues/5)
- [#12 Audit licenses and independent IP boundaries](https://github.com/badruprasanth8/submarine/issues/12)

Exit criteria:

- Exact or close-proxy legacy benchmark confirms feasibility.
- Office voice quality is clearly better than lightweight denoising.
- Independent implementation boundaries are documented.
- Hardware backend plan is testable rather than aspirational.

## Milestone 1 — Linux real-time prototype

- [#3 Implement Linux microphone-to-virtual-microphone prototype](https://github.com/badruprasanth8/submarine/issues/3)
- [#4 Validate office voice-isolation quality and call latency](https://github.com/badruprasanth8/submarine/issues/4)
- [#6 Implement local voice enrollment and privacy controls](https://github.com/badruprasanth8/submarine/issues/6)
- [#13 Research model compression and smaller legacy fallback](https://github.com/badruprasanth8/submarine/issues/13)

Exit criteria:

- Browser/WebRTC and at least one real meeting client can use the virtual mic.
- Five-minute run without accumulating underruns or unbounded latency.
- A/B recordings show clear improvement with documented artifacts.
- Local enrollment/deletion flow works.

## Milestone 2 — lightweight usable product

- [#7 Build lightweight tray-first user interface](https://github.com/badruprasanth8/submarine/issues/7)
- [#10 Implement voice enrichment chain after isolation](https://github.com/badruprasanth8/submarine/issues/10)
- [#11 Create release matrix for x86-64, ARM64 and legacy CPUs](https://github.com/badruprasanth8/submarine/issues/11)

Exit criteria:

- Tray-first UI works without heavy memory use.
- User can enroll, select input, bypass, and monitor health.
- Latency/CPU/dropout indicators are visible.
- Linux build is reproducible.

## Milestone 3 — desktop platform expansion

- [#8 Prototype Windows virtual microphone path](https://github.com/badruprasanth8/submarine/issues/8)
- [#9 Prototype macOS virtual microphone path](https://github.com/badruprasanth8/submarine/issues/9)
- [#11 Create release matrix for x86-64, ARM64 and legacy CPUs](https://github.com/badruprasanth8/submarine/issues/11)

Exit criteria:

- Virtual microphone appears as a normal input device.
- Zoom, Teams, browsers, and recording apps can consume it.
- Signing/notarization/distribution path is documented.
- Windows/macOS performance is measured on representative hardware.

## Milestone 4 — optimization and broader hardware

- [#5 Design adaptive CPU/GPU/NPU acceleration layer](https://github.com/badruprasanth8/submarine/issues/5)
- [#11 Create release matrix for x86-64, ARM64 and legacy CPUs](https://github.com/badruprasanth8/submarine/issues/11)
- [#13 Research model compression and smaller legacy fallback](https://github.com/badruprasanth8/submarine/issues/13)

Exit criteria:

- Runtime hardware detection and backend fallback work automatically.
- SIMD/FP16 acceleration is enabled only when measured faster and correct.
- GPU/NPU support is included only where it improves end-to-end call metrics.
- x86-64 and ARM64 release tiers are documented and tested.

## Milestone 5 — Krisp-tier validation (in progress, v0.7.0 shipped)

- [x] Speaker-verification presence gating — target-absent interferer speech
  silenced to digital zero (#221, validated end-to-end)
- [x] Enrollment-time gate calibration — per-device thresholds (#222/#223)
- [x] Verification inference off the audio thread (#224/#230)
- [x] Verified benchmark parity: call-center WER 11.1% vs Krisp flagship
  11.2%, leak 2.2 vs 2.9 words/min (#226-#231, docs/validation-report.md)
- [#225 adaptive bypass](https://github.com/badruprasanth8/submarine/issues/225) —
  skip extraction when no competing speech (closes phone-scenario cost)
- Work-scenario residual: embedding overlap — interferers whose voice scores
  target-like (15.6% of interferer windows). Model-quality research item.

Exit criteria:

- Ahead of Krisp VI 2.5 on every benchmark scenario.
- Naturalness parity confirmed by listener testing, not only DNSMOS.
