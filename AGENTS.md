# Agent guidance for Submarine

## Product constraints

- Do not fork Hush AI or copy substantial Hush AI implementation into this repository.
- Hush AI may be read as a technical reference, but Submarine must be an independent product, not a wrapper around Hush.
- Keep all voice enrollment and call audio local by default.
- Optimize for low CPU and low memory as first-class requirements, including older dual-core machines.
- Prefer small focused PRs and measured evidence over broad rewrites.

## Validation requirements

Any claim about voice quality or real-time feasibility should include at least one of:

- SI-SDR or another objective metric.
- Inactive/interference attenuation.
- p50/p95/max inference latency and RTF.
- Queue drops/underruns and end-to-end latency.
- A/B audio artifacts.

Do not claim “100% clarity.” Nearby overlapping speech is a hard separation problem and cheap/Bluetooth microphones impose physical limits.

## Real-time audio rules

- Never allocate, lock, or run neural inference inside an OS audio callback.
- Use bounded queues and explicit overrun/underrun behavior.
- Keep inference in a worker thread.
- Measure clock drift rather than assuming input/output devices share a clock.

## Hardware rules

- CPU must remain the baseline.
- Runtime detection and graceful fallback are required.
- SIMD/FP16/GPU/NPU acceleration must be optional and benchmarked, not assumed faster.
- Legacy x86-64 and ARM64 support are design inputs, not afterthoughts.
