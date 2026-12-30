# Virtual microphone mechanisms per platform

How Submarine can expose processed audio as a microphone to Zoom/Teams/browsers
on each platform, what each mechanism costs, and the honest admin-rights
picture. Researched 2026-12; sources linked inline.

## Linux — solved, no admin

PulseAudio/PipeWire virtual devices are user-session objects. No admin, no
driver, no install — this is the shipped, CI-validated path
(`docs/validation.md`). PipeWire is the modern default; PulseAudio compatibility
covers older distributions.

## Windows — one-time driver install is unavoidable

**There is no user-mode virtual microphone on Windows.** Capture endpoints are
fed by hardware or kernel drivers; Microsoft documents no user-space
microphone-injection API (the Media Foundation virtual camera API explicitly
does not cover audio — see the
[Stack Overflow summary](https://stackoverflow.com/questions/72604504/media-foundation-virtual-microfone)
and linked docs). Every working design in the ecosystem does the same thing:

1. a signed virtual-audio-cable **driver** installed once (requires admin,
   once), then
2. a user-mode app that writes processed audio into the cable's playback side —
   no admin, no injection, no hooks. See how plainly
   [SoundRelay documents this](https://github.com/Nitro70/SoundRelay) and how
   [MicDeck](https://github.com/Schallophy/micdeck) implements the user-mode
   half.

Krisp itself ships a signed driver — the same tradeoff. Our options:

| Option | Admin? | Cost/risk |
|---|---|---|
| Depend on user-installed VB-CABLE | once, at driver install | zero dev cost; dependency on third-party donationware, not open source |
| Fork/build an open virtual-cable driver | once | driver signing requires an EV certificate (~$200-500/yr) — real money and process |
| No virtual mic on Windows | — | Windows support degrades to per-app integration only |

**Recommendation**: document VB-CABLE as the Windows prerequisite for v1,
exactly as MicDeck does, and design the engine to write to any render endpoint
so the driver choice stays open. Revisit a bundled signed driver only if the
project gains traction. Windows 11's process loopback
(`AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK`, build 20348+) is user-mode but
is a *capture* mechanism — useful for incoming-audio cleanup, not for
microphone injection.

## macOS — user-space driver, probably per-user installable

Virtual devices are **AudioServerPlugIn** bundles — user-space code, no kernel
extension ([Apple's sample](https://developer.apple.com/documentation/coreaudio/creating-an-audio-server-driver-plug-in),
[CamMicLink MIT example](https://github.com/oscarzhoud/cammiclink-microphone-driver)).
The open question is the install location:

- `/Library/Audio/Plug-Ins/HAL` — system-wide, documented, **requires admin once**
  ([theevilbit analysis](https://theevilbit.github.io/beyond/beyond_0013/)).
- `~/Library/Audio/Plug-Ins/HAL` — per-user, **no admin**; used in practice by
  [SotF](https://sotf.spinorama.org/guides/macos-daemon/) on macOS 13+. Their
  guide still restarts coreaudiod with sudo, but a logout/login or reboot
  picks the plugin up without it.

**Recommendation**: build the AudioServerPlugIn (it is a small C/Objective-C
bundle publishing an input device plus a hidden writer device — CamMicLink is
MIT-licensed reference code, compatible with our IP requirements) and install
per-user first, falling back to the system path with a clear one-time prompt.
Must be verified on real macOS hardware — the per-user path has conflicting
evidence. This is issue #9's first milestone.

Bonus finding: macOS 14.2+ **process taps** capture per-app output audio in
user space with no plugin at all ([TONO's writeup](https://tonoaudio.app/how-it-works/))
— directly relevant to incoming-audio cleanup (#30) when we get there.

## Summary matrix

| Platform | Virtual mic mechanism | Admin needed | Status |
|---|---|---|---|
| Linux | PulseAudio/PipeWire user-session nodes | never | shipped, CI-validated |
| Windows | virtual cable driver + user-mode writer | once, at driver install | in-app one-click driver install + engine route shipped; end-to-end meeting validation pending real hardware (#8, #130) |
| macOS | AudioServerPlugIn (user-space) | once, or never if per-user path confirmed | designed, not built (#9) |

The no-admin-anywhere promise therefore holds fully only on Linux. On Windows
and macOS the honest promise is: **no admin for daily use** — at most a
one-time driver/plugin install, exactly like Krisp.
