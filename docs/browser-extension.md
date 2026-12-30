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

## Competitive intelligence: Krisp already walked this path — and turned back

Researching how Krisp works on Windows (December 2026) surfaced the most
important evidence for this decision: Krisp's desktop app is exactly the
driver model described above — signed audio driver installed with admin,
virtual Krisp Microphone/Speaker devices. No user-mode magic exists;
Krisp users either install with admin themselves or enterprise IT pushes
the MSI. Krisp does not solve the no-admin problem at all.

**Krisp also built exactly the browser extension proposed here** — KrispX,
launched 2020 using Chrome's audio filter mechanism after Discord's CTO
hinted it existed — **and discontinued it in November 2020.** Their stated
reasons: squeezing the DNN 30x to fit Chrome hurt quality, the extension
covers only web apps while the desktop driver covers everything, users
were confused about which to use, and Chrome's performance/compatibility
ceiling sat below their bar.

Why their calculus does not transfer to Submarine:

- Krisp's users *can* install drivers — their market is enterprise where
  IT deploys software. Our constraint is the opposite: target users
  cannot get admin ever, so the desktop path is not a competitor to the
  extension — it is simply unavailable. The extension competes with
  nothing, not with a driver.
- Our model is already small: 7.49M int8, built for CPU from the start.
  Krisp had to shrink theirs 30x and lose quality; ours starts inside
  the budget. The WASM feasibility measurement below puts inference at
  roughly half of one modern core — tight but viable.
- 2026 browsers are not 2020 browsers: WASM SIMD is universal, the Web
  Audio API is stable, and AudioWorklet is the standard audio path.
- The lesson Krisp teaches that DOES transfer: user confusion about
  which product to use where. The extension must present as one product
  with one behavior — "Submarine works in your browser meetings" — not
  as a separate thing with separate enrollment and settings. Shared
  enrollment files (the extension reads the same enrollment the desktop
  app writes, where both exist) is a design requirement, not a nicety.

## WASM feasibility — measured

Benchmarked the production int8 chunk model through onnxruntime-web
(Node WASM backend, same engine browsers use) on a shared-cloud vCPU:
p50 35ms per inference run covering ~69ms of audio — a cost ratio of
about 0.5x realtime, versus 0.19x native. Interpretation: viable on any
modern office machine (half of one core), infeasible on 2012-class
hardware — which rarely runs browser meetings anyway. Rerun on reference
hardware before committing to the extension as the Windows v1.

## Installation strategy: driver when possible, extension when not — user-approved

Decision (product owner, December 2026): the Windows installer detects
privileges and picks the best available mechanism rather than forcing one:

1. **Admin available** → install the signed virtual-audio driver once.
   Full coverage: every meeting app, desktop or browser, sees the virtual
   microphone. Daily use needs no admin afterwards.
2. **No admin** → offer the browser extension. Covers browser meetings
   (Meet, Teams web, Zoom web — the majority of corporate usage) with
   zero admin and zero driver. Honest about the gap: native desktop
   meeting clients cannot be covered.
3. **Neither possible** (no admin AND native-app-only user) → say so
   plainly at install time. Never fail silently or pretend to work.
4. **Admin arrives later** → offer the upgrade transparently: the
   extension keeps working meanwhile; installing the driver extends
   coverage without re-enrollment (shared enrollment files — the
   KrispX user-confusion lesson).

Linux and macOS need none of this ladder: Linux virtual devices are
user-session objects today, and the macOS HAL plugin probably installs
per-user. The ladder is Windows-specific because only Windows withholds
a user-mode audio device API.

## Validation requirements before building

- WASM inference cost measurement: the int8 model through
  onnxruntime-web on reference hardware, p50/p95 per 40ms frame
- End-to-end latency through the AudioWorklet graph against the
  150-250ms conversational budget
- getUserMedia interception compatibility matrix across Meet/Teams-web/
  Zoom-web (each has quirks in how they acquire and constrain devices)
