# Browser extension — the no-admin Windows answer

Constraint registered December 2026: target users lack admin rights on
most devices. This document researches what that constraint means per
platform and concludes that a browser extension is the only credible
Windows path for most corporate users.

## The admin reality matrix

| platform | native virtual mic | admin needed? |
|---|---|---|
| Linux | PulseAudio/PipeWire virtual devices (shipped) | **no** — fully user-session |
| macOS | HAL plugin in `~/Library/Audio/Plug-Ins/HAL` | probably **no** (per-user plugin dir) |
| Windows | driver-signed virtual cable (VB-CABLE etc.) | **yes, once** — violates the constraint |

Windows simply has no user-mode virtual microphone API — every native
solution (Krisp included) installs a driver with admin once. For users
who can never get admin — locked-down corporate laptops, the exact
machines this product targets — the native Windows path is dead unless
IT pre-installs the cable.

## The browser extension path

Most corporate meetings happen in browser tabs (Zoom web client, Teams
web, Google Meet, Webex). A browser extension can process microphone
audio for any WebRTC call with zero admin and zero driver:

**Mechanism — getUserMedia interception.** A content script injects a
page-context script that wraps `navigator.mediaDevices.getUserMedia`.
The page asks for the raw microphone; the wrapper builds a Web Audio
graph — mic source → AudioWorkletNode running the isolation DSP →
MediaStreamDestination — and hands the page the *processed* stream.
The meeting application is none the wiser: it asked for a microphone
and received one. This is the architecture established noise-cancellation
extensions use, and it needs no special permissions beyond content-script
access to meeting domains.

**Where the DSP runs — two options:**

1. **WASM inside the browser.** Compile the existing ONNX model with
   onnxruntime-web (WASM+SIMD). The model is 7.49M int8 — small by
   browser standards. Expected cost roughly 2x native CPU; the native
   pipeline uses ~7.5ms inference per 40ms frame, so WASM plausibly
   lands at 15-25ms — feasible on modern machines, marginal on 2012-class
   hardware (which, honestly, is rarely the machine running a browser
   meeting). Zero additional install: the extension is self-contained.
   Must be measured before promising.

2. **Native messaging to the local engine.** Chrome native messaging
   hosts register per-user (HKCU on Windows, no admin) — the extension
   streams audio to the existing Rust engine process and reads back the
   isolated audio. Keeps native-speed inference and one codebase, but
   adds a per-user install step (the host manifest) and a streaming
   protocol over stdio that must not break the latency budget
   (docs/latency-budget.md: total budget is tight already).

## What the extension cannot cover

Native meeting applications — the Zoom/Teams desktop clients — do not
use the browser's audio stack, so no extension can touch their audio.
For those users on no-admin Windows, the honest answer remains: install
nothing, use the browser client instead. Enterprise IT departments that
can pre-install a virtual cable get the native path back — the driver
dependency documented in docs/virtual-devices.md remains the fallback.

## Platform coverage consequence

- Linux: fully solved natively today, extension unnecessary
- macOS: native plugin likely no-admin, extension unnecessary
- Windows browser meetings: extension covers the majority case
- Windows native-app meetings on locked-down machines: unserved —
  honest gap, documented rather than papered over

## Validation requirements before building

- WASM inference cost measurement: the int8 model through
  onnxruntime-web on reference hardware, p50/p95 per 40ms frame
- End-to-end latency through the AudioWorklet graph against the
  150-250ms conversational budget
- getUserMedia interception compatibility matrix across Meet/Teams-web/
  Zoom-web (each has quirks in how they acquire and constrain devices)
