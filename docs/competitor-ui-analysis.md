# Competitor UI/UX analysis — Krisp, NVIDIA Broadcast, Hush AI

Pixel-level analysis of the three products Submarine users will compare us
against, from their published UI evidence (in-app screenshots, reviews with
hands-on workspace captures, marketing imagery). Compiled 2026-12-30.
Purpose: concrete, prioritized gaps for issue #93 — not a feature-copy list.

## The competitors in one line each

| Product | Positioning signal | Design philosophy |
|---|---|---|
| Krisp | "Voice that just works" — pivoted to Voice-AI-company (notes/transcription marketing now leads; noise cancellation commoditized) | dark dashboard, professional, calendar-centric |
| NVIDIA Broadcast | streamer/creator tool bundled with RTX GPUs | dark engineering console, dense, utilitarian |
| Hush AI (open source) | "Silence the noise. Keep your voice." — direct Krisp alternative, closest to our exact market | warm, friendly, emoji-like mascot, consumer polish |

## Krisp — what the market leader actually does

In-app facts (from hands-on reviews with workspace screenshots):

- **Dark dashboard**: upcoming meetings pulled from calendar in the center,
  saved notes below, Voice AI panel on the right
- Voice AI panel = the control surface users actually touch: **"Cancel my
  noise" and "Cancel others' noise" as SEPARATE toggles**, accent conversion
  pair below, note-taker mode selector
- **Devices section shows which physical mic/speaker the virtual device
  wraps** — the user never has to understand routing; they see
  "Krisp Microphone ← AirPods" as a plain statement
- Strategic signal: noise cancellation alone no longer carries their
  marketing — it is table stakes. Transcription/notes/accent are the upsell.
  For Submarine this is irrelevant for v1 but explains user expectations
  shaped by Krisp: the control surface must look effortless.

## NVIDIA Broadcast — the engineering-console extreme

- Three tabs: Microphone / Speakers / Camera — complete separation of input
  vs output processing, mirroring Krisp's two-direction split
- Each tab: left control column (source dropdown, effect dropdown + enable
  toggle, **strength slider**), right **live preview pane**
- The killer UX element: **user-adjustable noise-removal strength with
  immediate audible/visual feedback**, plus **built-in test recording**
  ("record audio here to test the noise removal directly") and built-in
  sample sounds (rain, typing, chips crunching) for testing speaker cleanup
- Zero emotional design. It works because the preview loop closes in seconds.

## Hush AI — the open-source competitor closest to us (Apache-2.0, Rust+Tauri)

This is the most important analysis because it is our exact niche: free,
on-device, open source, no account. Their UX is the bar users will measure
us against. Pixel observations from their published app screens:

**Welcome screen (guided setup start):**
- cute blob mascot, huge benefit headline with gradient text, exactly three
  trust cards (Private by design / Works in every app / Free and open
  source) each ONE line of plain speak
- single "Get started →" button, progress dots — a wizard, not a settings page

**Home screen:**
- giant animated mascot circle as the emotional centerpiece; state pill "On"
- headline is the benefit ("Your voice, without the noise"), not the feature
- **dual live meters side by side: "Your microphone" (grey waveform bars)
  vs "Hush AI Microphone" (green bars fading into dots)** — you SEE the
  cleaning happening in real time. The single most convincing UX element
  in the category: visible proof of value
- "Hush AI Microphone — Ready" card: plain instruction ("Choose it as the
  microphone in your apps") plus **per-app chips (Zoom, Meet, Teams,
  Discord, Slack, OBS) that explain where to select it inside each app**
- Quality as segmented control (Light / Balanced / Studio) with plain-
  language consequence line ("16 kHz voice band. Lowest delay and CPU.
  Best for calls.") and a **live CPU load indicator (Load 38%)** — the
  performance cost is visible and honest
- "Listen to yourself" monitor toggle — hear your own processed voice
- tray widget keeps the same dual meters + quality control: the daily
  touchpoint is the mini-UI, not the main window
- guided setup does model download with SHA-256 verification, microphone
  check, virtual-mic setup per system, before/after test recording;
  signed automatic updates

## The gap matrix — Submarine vs the bar

| UX element | Krisp | Broadcast | Hush AI | Submarine today |
|---|---|---|---|---|
| live proof the cleaning works | partial | test recording | **dual in/out meters** | input meter only; test panel exists but is a separate manual step |
| per-app setup instructions | docs | — | **in-app chips per meeting app** | none — user must know to pick CABLE Output in Zoom themselves |
| quality control in user language | n/a | strength slider | Light/Balanced/Studio + consequence line + live CPU | x11/x7 profile names — meaningless to non-developers |
| onboarding wizard | yes | — | guided first-run with mic check + before/after test | wizard exists but utilitarian |
| emotional/visual identity | neutral-pro | none | mascot + gradient + soft pastel | plain egui default look |
| tray-first daily control | yes | background | full mini-UI in tray widget | minimal tray menu |
| virtual mic setup guidance | automatic | automatic | per-system guided setup | one-click driver button (v0.3.1) but no "what next" guidance after install |
| incoming-audio cleanup (speaker side) | yes | yes | yes (Hush AI Speaker) | not built |
| live CPU/performance honesty | — | — | load % visible | nothing visible in UI (data exists in engine stats) |

## What we should steal, in priority order

1. **Dual input/output live meters** — the proof-of-value loop. We already
   have both dBFS values in the engine stats channel (engine_input_dbfs /
   engine_output_dbfs are wired); this is a rendering change, not a data
   change. Highest value-to-cost in the list.
2. **Rename profiles to user language** — Light/Balanced/Studio or
   Battery/Balanced/Best, with a one-line consequence each. x11/x7 are
   internal model names leaking into the UI.
3. **Per-app instruction chips** — static content, huge reduction in
   "I installed it, now what?" Especially critical because our driver flow
   ends exactly at that question.
4. **Live CPU/load indicator** — the engine already measures per-stage
   timing; surfacing it builds the same trust Hush's Load % does, and it
   directly serves our weak-hardware story.
5. **"Listen to yourself" monitor toggle** — playback of processed audio
   is technically the test-panel output path already; making it a toggle
   instead of a multi-step panel.
6. Post-driver-install guidance: after Refresh devices detects the cable,
   the UI should say exactly what to do in Zoom/Teams next.
7. Tray widget upgrade — daily control surface: meters + enable toggle +
   profile switch. Currently a menu.
8. Visual identity pass — even without a mascot: consistent accent color,
   status pills, card-based sections instead of separator lines. egui can
   do all of this cheaply.

## What we should NOT copy

- Calendar integration, transcription, meeting notes, accent conversion,
  translation — feature creep outside the isolation mission. Krisp's pivot
  is a monetization move, not a noise-cancellation improvement.
- NVIDIA's dense console look — wrong emotional register for a consumer
  voice product.
- Hush AI's codebase is Apache-2.0 — read for reference, but per AGENTS.md
  Submarine stays independent implementation.
