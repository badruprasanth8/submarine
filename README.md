<p align="center">
  <img src="assets/brand/submarine-tile.svg" alt="Submarine logo" width="180">
</p>

<h1 align="center">Submarine</h1>

<p align="center">
  <strong>Silence the office, keep your voice.</strong><br>
  Open-source real-time voice isolation for Windows, macOS, and Linux.
</p>

**Your colleagues are not noise.** Noise cancellers — Krisp, NVIDIA Broadcast, the ones built into Zoom and Teams — treat every voice as speech worth keeping: yours comes through, but so does the colleague behind you, because architecturally they cannot tell voices apart. Submarine learns **your** voice and removes everyone else's. Open source, on-device, no account, zero setup.

Validated on Krisp's own published benchmark — 265 real office/call-center recordings, scored with the published method against Krisp's paid flagship ([full report](docs/validation-report.md)):

| scenario | raw audio | Krisp VI 2.5 | Submarine v0.7 (free, zero-setup) |
|---|---|---|---|
| call center — corpus WER | 29.8% | 11.2% | **11.1%** |
| work — corpus WER | 31.0% | 7.4% | **10.5%** |
| call center — leaked background words/min | 68.7 | 2.9 | **2.2** |
| recordings leaking zero background words | 36% | 86% | **84%** |

Submarine is an open-source, local-first, real-time voice isolation microphone for loud shared workspaces.

The goal is not ordinary noise suppression. The target product keeps the enrolled user's voice while reducing keyboard noise, room noise, reverberation, and nearby human speech, then exposes the cleaned audio as a normal virtual microphone for Zoom, Teams, browsers, and recording apps.

## Status

**Public preview** — grab the [latest release](https://github.com/badruprasanth8/submarine/releases/latest). Linux works end-to-end today; Windows works end-to-end with the one-click virtual-cable driver install (one-time admin); macOS ships the engine and UI but its virtual-microphone backend is still unbuilt — on macOS the browser extension is the meeting path today.

Feature surface beyond the live microphone:

- **Studio mode** — drop any recording (wav/mp3/m4a/flac/ogg) in the app, get a cleaned WAV back. Same neural chain, fully on-device, no upload, no limits. What Adobe Podcast Enhance charges a subscription and a cloud upload for.
- **Isolation-strength dial (30–100%)** — full voiceprint isolation at 100, or blend in natural room tone lower down so your voice never sounds over-processed. The control NVIDIA users mass-downgraded to keep and Adobe paywalls; nobody else free and open-source has it.
- **Hear yourself (headphones)** — live monitor of exactly what the meeting hears, not a recording. The fastest way to trust what the isolation does.
- **Speaker-side cleanup** — the other half of Krisp: strips the *remote party's* background noise from what you hear. Meeting audio routes through Submarine automatically (virtual speaker becomes the system default while enabled), noise is suppressed at full 48 kHz bandwidth, clean audio forwards to your headphones. Linux today; Windows needs a second virtual cable pair (issue #244).
- **Speaker-verification presence gating** — a small speaker-embedding model continuously verifies the output voice is yours; when you stop talking and the room takes over, output closes to silence within ~2 seconds and reopens when you speak again. Thresholds calibrate themselves from your enrollment on your microphone — no configuration.
- **Continual on-device voice learning** — the voiceprint refines itself as you use the app and persists per-device across restarts: your Bluetooth headset, wired mic, and laptop mic each keep their own profile.
- **Trust surface** — `docs/trust.md`: measured memory footprint (~105 MB), complete network-behavior audit, honest uninstall semantics, and the anti-roadmap (no accounts, no telemetry, no feature-creep).

![Submarine main window — the grey bar is the loud office pouring in, the green bar is what the meeting gets](docs/assets/ui-main.png)

What it measurably does today — established by listening to the actual output audio on native fullband speech, not metrics alone (method, raw data, and the corrective history in `docs/office-babble.md`):

| scenario | measured result |
|---|---|
| colleagues talking while **you are silent** | **digital silence** — the speaker-verification gate recognizes the voice is not yours and closes; validated across the 265-file benchmark (leak 19.4 → 4.3 words/min in work scenarios, 2.2 in call centers — fewer than Krisp's paid flagship) |
| nearby talker, your voice clearly louder at the mic (any headset used properly) | **8–9/10 listening usability** — interferer faint or inaudible, voice natural |
| mixed office babble, several talkers | **8–9/10** — clean isolation, quiet between words |
| stationary noise — HVAC, fans, traffic | −20 to −27 dB, plus the spectral postfilter on the residual |
| your enrolled voice | fully retained — voice quality statistically identical to Krisp's flagship by DNSMOS perceptual scoring |
| **voices as loud as you are, overlapping your speech, especially at a similar pitch** | **still hard** — simultaneous same-level overlap is the physical limit of every voice-isolation system; the gate cannot help because you are both speaking |

The single dominant variable is **how much louder your voice is than the room at the microphone** — measured: the same same-gender interferer goes from unusable (2/10) at equal level to clean (9/10) at −10 dB, exactly the margin a close headset mic gives you. Microphone proximity is the whole game, and the app measures the ratio live: during enrollment *and* mid-call it tells you when the room is competing with your voice and that the mic needs to be closer.

When overlap does hit the wall, the isolation-strength dial is the measured mitigation — half strength trades isolation for naturalness instead of artifacts. The wall itself is model-level; the documented attack is spatial (beamforming research in `docs/beamforming.md`), and five negative improvement results are in `docs/office-babble.md`. Be skeptical of any tool claiming otherwise — but also note the wall condition is rare for a properly worn headset: it requires colleagues as loud as your own voice at your mic, *while you are speaking*.

Measured in the validation spike:

- Office mixture SI-SDR improved from **5.02 dB raw** to about **11.0 dB** with the x7 distilled VoxLock candidate.
- Target-absent background speech is now gated to **digital silence** by speaker verification (v0.7 — measured −200 dB in silent regions on benchmark files).
- Rust streaming output matched the Python reference almost exactly after WAV input fixes.
- Linux browser/WebRTC capture through a virtual microphone was demonstrated in the prototype.
- Forced SSE2 legacy-mode inference with the q8mlp x7 model used about **23% of one modern 2.4 GHz core at 40 ms frames** and about **89 MB RSS**.

The flagship verification: on Krisp's own published benchmark the shipped v0.7 chain scores call-center corpus WER **11.1% against their paid flagship's 11.2%** while leaking fewer background words — see the table at the top and `docs/validation-report.md` for the full method, all reproducible. Honest remainder: overlapping same-level speech is physically hard.

## Install (no admin required)

Download for your platform from the [latest release](https://github.com/badruprasanth8/submarine/releases/latest) — no admin/root rights required on any platform:

| Platform | Recommended download | What you get |
|---|---|---|
| Windows x64 | **`submarine-windows-x64-setup.exe`** | per-user installer — Start-menu entry, uninstaller in Windows Settings, zero elevation. (The plain `.zip` is still there if you prefer no installer.) |
| macOS arm64 | **`submarine-macos-arm64.dmg`** | drag Submarine.app to Applications. Unsigned for now: first launch needs right-click → Open. |
| Linux x64 | **`submarine-linux-x64.AppImage`** | one file — `chmod +x`, run. Uses your user-session PulseAudio/PipeWire virtual microphone. (`.tar.gz` also available.) |
| Linux arm64 | `submarine-linux-arm64.tar.gz` | extract anywhere |
| Windows arm64 | — | currently unbuildable: upstream tract-linalg cannot link on Windows/aarch64 (see release.yml note); use the browser extension on these machines |

The model weights are bundled inside every download — installation is the whole setup. Platform minimums: Windows 10+, macOS 14+, glibc ≥ 2.35 Linux. Windows reaches meetings through the one-click VB-CABLE driver install inside the app (one-time admin prompt); macOS virtual-microphone is still unbuilt (issue #9) — there the extension below is how you get into meetings today.

## Browser extension (no admin, ever — including locked-down Windows)

For browser-based meetings (Zoom/Teams/Meet in Chrome or Edge) there is a
second delivery path that needs **no admin rights on any platform, not even
once**: the browser extension — download **`submarine-extension.zip`** from the release, extract, then in Chrome/Edge open `chrome://extensions`, enable Developer mode, and "Load unpacked" the folder. It intercepts the meeting
page's microphone capture and runs the exact same isolation model in WASM —
all processing on-device. Validated end-to-end in a real two-party Jitsi
meeting: the remote listener hears the loud-office bed at ~1/9th of its real
level. This is the answer for corporate machines where installing anything
is impossible. Status: prototype — see `docs/extension-prototype.md` for the
measured numbers, the browser-internals evidence, and the honest gap list.

Platform minimums: Windows 10+, macOS 14+ (the bundled ONNX
Runtime 1.32 is built for the macOS 14 SDK), or 64-bit Linux with
glibc 2.35+. Run `submarine-ui` (or `submarine-ui.exe`). The app sits in the system tray, creates a virtual microphone meeting apps can select, and needs no administrator rights at any point: autostart uses per-user freedesktop entries / registry Run keys, and the audio devices are user-session virtual devices.

## Hardware: the cheapest upgrade is mic distance

Submarine's isolation improves sharply when your voice dominates the input, and the single biggest lever is physics, not price: **a microphone 3-5 cm from your mouth captures your voice roughly 20 dB above the office noise** before any processing runs. That is why the call-center scenario (all boom headsets) is the benchmark's best-case. Any cheap headset or clip mic near your mouth beats a premium laptop mic at half a meter.

What works well, in rough order of value:

| Setup | Cost | Notes |
|---|---|---|
| Budget wired headset with boom (Zebronics, Frontech, Logitech H111) | ₹400-900 / $5-12 | best value — the mic sits at your mouth; software does the rest |
| USB headset with boom (Logitech H390 class) | ₹2,000-2,500 / $25-30 | better mic element, built-in basic noise reduction |
| Cheap lavalier/lapel mic clipped to your collar | ₹300-700 / $5-10 | close enough to help; watch clothing rustle |
| Bluetooth earbuds/headset | already owned | works — but Bluetooth mics drop to narrowband 8-16 kHz quality, so your voice loses some richness; enroll on the device you actually use |
| Laptop built-in mic | free | worst case — farthest from your mouth, closest to the keyboard |

Two setup tips whatever you use:

1. **Re-enroll on each device.** Voiceprints are per-device — the verification gate calibrates to that mic's acoustics. Switching mics without re-enrolling is the most common cause of the gate misjudging your voice.
2. **Position beats price.** A ₹500 boom at your mouth outperforms a ₹15,000 microphone on the desk. Get the mic close first, spend money second.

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
