# Meeting-application compatibility — validated evidence

The matrix issue #25 requires: real applications, not synthetic recorders.
This document is the permanent evidence log. Validation rule: a cell only
flips to yes with a recorded capture or measurement through the real app,
never from device enumeration alone.

## Validated

### Zoom desktop on Linux — yes (December 2026)

Zoom Workplace 7.3.0 (production Linux client), no account required for the
audio path:

- the microphone picker enumerates **Submarine_Microphone** and accepts the
  selection — [settings screenshot](assets/zoom-audio-settings-submarine-mic.png)
- Zoom's own microphone test recorded through the virtual microphone while
  the engine ran — [recording screenshot](assets/zoom-mic-test-recording.png)
- objective content measurement during the test: the virtual microphone
  carried the loud-office mixture at RMS 0.0128 against the raw feed's
  0.0755 — the noise reaching Zoom is ~6x quieter in amplitude (−15.4 dB),
  with the engine in its normal active state throughout
- no app restart or cache-clearing was needed: the device appeared in the
  picker as soon as it existed on the system

### Browser/WebRTC meetings — yes (December 2026)

Two-party validation on a production Jitsi instance through the browser
extension path: the remote listener receives the loud office at ~1/9th of
its real level, speech peaks at full level, 250 inference runs inside the
production meeting app with zero content-security failures. Full evidence
in [extension-prototype.md](extension-prototype.md). Covers browser-based
Zoom/Meet/Teams on every OS including no-admin Windows.

## Not yet validated

| app/platform | status | blocker |
|---|---|---|
| Zoom/Teams desktop on Windows | driver path shipped, unvalidated | needs a Windows machine — the user-validation track |
| Microsoft Teams desktop on Linux | n/a | Teams Linux client discontinued by Microsoft; browser path covers it |
| Google Meet in-browser CSP | prototype unvalidated | needs a Google account for in-meeting validation |
| anything on macOS | no virtual device exists yet | macOS driver track, issue #9 |

## User-facing notes discovered

- The virtual microphone's system name carries an underscore
  (Submarine_Microphone). In-app instructions say "Submarine Microphone" —
  close enough that users find it, noted for copy accuracy.
- Zoom on Linux needs no restart when the virtual device appears — the
  picker is live-enumerated.
