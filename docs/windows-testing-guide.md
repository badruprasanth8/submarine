# Windows testing guide

## What to download
`submarine-windows-x64-setup.exe` from the latest release — install it (no admin needed).

## The 10-minute test

**0. The one thing that decides everything: mic distance**

Measured fact that drives the whole product: isolation quality depends on how much louder your voice is than the room *at the microphone*. A cheap headset mic 3 cm from your mouth gives the pipeline an easy job; a laptop mic across the desk gives it an impossible one. **Use any wired/wireless headset and keep the boom near your mouth — this matters more than everything else combined.** The app measures this ratio live and will tell you ("the room is competing with your voice") if the mic is too far — during enrollment and mid-call both.

**1. First launch — the wizard**
- Should open automatically, centered on screen
- Choose your microphone from the dropdown (your real mic should appear by name — if only "system default" shows, tell me)
- Record enrollment: speak naturally for 15 seconds — read anything aloud
  - in a loud room: hold the mic close to your mouth
  - if you see a warning about noise in the recording, that's the new feature working — try a quieter moment or closer mic
  - a RED warning about the room being nearly as loud as you means the mic is definitely too far — re-record closer rather than saving

**2. The main panel**
- Four card sections. Watch for: your profile, isolation mode (keep it on "Individual (only my voice)")
- Click **Start engine** — status dot should go green "active" within a few seconds

**3. The meeting path (needs admin once)**
- Click **Install virtual microphone** when offered — approve the Windows admin prompt, click Install in the driver window
- Back in Submarine: Refresh devices
- In Zoom/Teams audio settings: choose **CABLE Output** as your microphone

**4. New in v0.4.0 — three things worth trying**
- **Strength dial** — in the setup card. At 100% you get full voiceprint isolation; drag lower and more natural room tone blends in. Try 100 vs 50 while listening to yourself.
- **Hear yourself (headphones)** — checkbox near the bottom. Plug in headphones, toggle on, speak: you hear exactly what the meeting hears, live. This is the fastest trust-build.
- **Studio mode** — bottom card. Pick any noisy recording you have (a voice memo, a meeting recording — mp3/m4a/wav all work) and it cleans it fully on-device. Then use the two play buttons to hear original vs cleaned side by side.

**5. The proof — test your isolation panel**
- Needs the virtual microphone installed (step 3) — it records what actually reaches meeting apps
- Click record, speak for a few seconds with normal noise around you
- Play back "what others hear" vs the original — you should clearly hear the difference

## What closing does
Closing the window now minimizes it (the engine keeps running). To quit fully: stop the engine first, then close.

## If anything is wrong
Click **Copy diagnostics** (bottom of the main panel) and paste the text to me — it has everything needed to diagnose remotely. Also useful: which step number you were on, and roughly what you saw.

## Known honest limits in this build
- No system tray yet on Windows — the minimize-on-close above is the interim answer
- Loud overlapping voices near you are reduced, not erased — physics of same-pitch speech
- Bluetooth headsets work but with narrowband mic quality — a ceiling no software can lift

## macOS notes (if you test there too)

- Use `submarine-macos-arm64.dmg`; first launch needs right-click → Open
- Enrollment, the test-your-isolation panel, and everything except meeting routing works
- **Meeting apps cannot use it yet on macOS** — the virtual microphone doesn't exist there (issue #9). Test the isolation quality, not the meeting path
