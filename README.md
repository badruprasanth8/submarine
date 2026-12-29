# Submarine

Submarine is an open-source, local-first, real-time voice isolation microphone for loud shared workspaces.

The goal is not ordinary noise suppression. The target product keeps the enrolled user's voice while reducing keyboard noise, room noise, reverberation, and nearby human speech, then exposes the cleaned audio as a normal virtual microphone for Zoom, Teams, browsers, and recording apps.

## Status

Early validation / prototype stage. The first validated direction is a streaming target-speaker isolation model, not a finished product.

Measured in the validation spike:

- Office mixture SI-SDR improved from **5.02 dB raw** to about **11.0 dB** with the x7 distilled VoxLock candidate.
- Background leakage while the target speaker was silent was attenuated by about **14.5 dB**.
- Rust streaming output matched the Python reference almost exactly after WAV input fixes.
- Linux browser/WebRTC capture through a virtual microphone was demonstrated in the prototype.
- Forced SSE2 legacy-mode inference with the q8mlp x7 model used about **23% of one modern 2.4 GHz core at 40 ms frames** and about **89 MB RSS**.

These results are promising, not final product quality. Speech can still sound compressed/hollow and occasional artifacts remain.

## Install (no admin required)

Download the archive for your platform from a release (or CI artifact) and extract it anywhere you like — there is no installer, no driver, and no admin/root requirement on any platform:

| Platform | Archive | Notes |
|---|---|---|
| Linux x64 | `submarine-linux-x64.tar.gz` | uses your user-session PulseAudio/PipeWire virtual microphone; built on the oldest LTS runner for glibc ≥ 2.35 compatibility |
| Linux arm64 | `submarine-linux-arm64.tar.gz` | same as x64, for ARM machines |
| Windows x64 | `submarine-windows-x64.zip` | virtual-mic backend still in validation — see issue #8 |
| Windows arm64 | `submarine-windows-arm64.zip` | same as x64, for ARM machines |
| macOS arm64 | `submarine-macos-arm64.tar.gz` | virtual-mic backend still in validation — see issue #9 |

The model weights are bundled inside the archive — extraction is the whole install.

Platform minimums: Windows 10+, macOS 14+ (the bundled ONNX
Runtime 1.32 is built for the macOS 14 SDK), or 64-bit Linux with
glibc 2.35+. Run `submarine-ui` (or `submarine-ui.exe`). The app sits in the system tray, creates a virtual microphone meeting apps can select, and needs no administrator rights at any point: autostart uses per-user freedesktop entries / registry Run keys, and the audio devices are user-session virtual devices.

## Product principles

1. **Independent implementation.** Hush AI is useful as a technical reference, but Submarine must not be a Hush fork, wrapper, or mostly Hush-derived product.
2. **Local-first privacy.** Enrollment and call audio stay on the user's machine.
3. **CPU-first adaptive inference.** Use SIMD, FP16, GPU, or NPU acceleration automatically when available, but never require them.
4. **Legacy hardware matters.** The design must include a practical low-resource mode for older dual-core machines and 4 GB RAM.
5. **Validation before UI.** Quality, latency, dropout, and benchmark evidence come before polished interface work.

## Repository layout

- `crates/submarine-core` — reusable streaming target-voice isolation, WAV IO, hardware detection, and prototype resampling.
- `crates/submarine-bench` — portable streaming inference benchmark.
- `crates/submarine-live` — Linux microphone-to-virtual-microphone real-time prototype.
- `docs/architecture.md` — target architecture.
- `docs/hardware-acceleration.md` — hardware/backend strategy.
- `docs/validation.md` — validation evidence and gates.
- `docs/backlog.md` — tracked milestone backlog.
- `docs/research/krisp-hardware.md` — public evidence about Krisp-style optimization.
- `scripts/download-models.sh` — downloads the current evaluation model files.
- `scripts/setup-linux-virtual-mic.sh` — creates PulseAudio/PipeWire test devices.
- `scripts/test-linux-live.sh` — records an end-to-end virtual microphone smoke test.

## Benchmark quickstart (Linux x86-64)

```bash
cargo build --release -p submarine-bench
./scripts/download-models.sh
```

Install or otherwise provide ONNX Runtime, then point the benchmark at its shared library:

```bash
python3 -m venv .venv
.venv/bin/pip install onnxruntime
export ORT_DYLIB_PATH="$PWD/.venv/lib/python3.12/site-packages/onnxruntime/capi/libonnxruntime.so"
```

The exact Python versioned path may differ; find it with:

```bash
find .venv -name 'libonnxruntime.so*'
```

Run with two 16 kHz mono WAV files: a mixed input and a target-speaker enrollment sample.

```bash
MODEL_DIR=models/x7-longcall \
CHUNK_FILE=chunk_q8_mlp.ort \
VOXLOCK_THREADS=1 \
./target/release/submarine-bench mixed.wav enrollment.wav output.wav 40
```

Important output fields:

- `rtf`: processing time divided by audio duration. Below 1 means it can theoretically keep up.
- `p50_ms`, `p95_ms`, `max_ms`: per-inference latency.
- `cpu`, `logical_cores`, `memory_total_mib`, `cpu_features`: machine capability context.
- `runtime_plan`: automatic CPU tier/model/frame selection.
- `target`, `chunk_file`, `packet_ms`: benchmark configuration.

## Linux live smoke test

Create test devices and run the end-to-end path after setting `ORT_DYLIB_PATH`:

```bash
./scripts/test-linux-live.sh enrollment.wav mixed.wav 12
```

This plays `mixed.wav` into a test input, processes it through `submarine-live`, records `clearvoice_microphone`, writes `live_capture.wav`, and prints queue/inference statistics. It is a prototype harness, not yet the production device installer.

## Current backlog

The tracked backlog is in [GitHub issues](https://github.com/badruprasanth8/submarine/issues) and summarized in `docs/backlog.md`.

## License

Proposed license: Apache-2.0. Third-party models, datasets, and libraries retain their own licenses and must be audited before release; see `THIRD_PARTY_NOTICES.md`.
