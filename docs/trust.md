# Trust surface — measured, not claimed

Krisp trained this niche's users to distrust exactly the claims every
noise tool makes (docs/market-analysis.md section 1). So these are
measurements and audits you can reproduce, not adjectives.

## Footprint

Measured 2026-12-30 on the validation rig (Linux, x7-longcall profile,
release binary from the v0.3.6 archive, engine actively isolating):

| number | value | compare |
| --- | --- | --- |
| engine resident memory | ~105 MB | Krisp users report ~1.4 GB standby on macOS |
| engine CPU while isolating | 20–40% of one core on a shared cloud VM | NVIDIA Broadcast: 25–30% of an RTX 4080's GPU |
| inference time | 3.7–4.1 ms per frame | frames are tens of ms — large headroom |
| installer size (Windows) | ~83 MB (v0.4.9 zip; the neural-cleanup model is embedded in the engine binary) | Krisp users report multi-hundred-MB installs |

Memory is dominated by the onnxruntime library and the model weights
themselves; it does not grow over time (the pipeline allocates no memory
in steady state — bounded queues, fixed-size frame buffers).

## Network audit

What the application ever connects to, exhaustive:

1. **Nothing, in normal operation.** No telemetry, no analytics, no
   update checks, no accounts, no license beacons. You can firewall it
   completely and lose nothing.
2. Loopback TCP port 48271 — single-instance guard and window raising.
   Loopback only; no traffic leaves the machine.
3. The Windows driver install button downloads the VB-CABLE installer
   from the vendor (download.vb-audio.com) — only when you click it,
   documented in docs/virtual-devices.md.
4. Hyperlinks in the UI open in your browser when you click them.

Audio never leaves the machine. Enrollment recordings never leave the
machine. There is no server side of this product at all.

Verify it yourself: `strace`, `lsof -i`, or any firewall — the only
sockets are the audio server connection and the loopback guard.

## Uninstall

- Windows: Settings → Apps → Submarine → Uninstall. Removes the program
  and Start-menu entry. Your enrollment recordings in `%APPDATA%` are
  deliberately kept so reinstalling doesn't make you re-enroll — delete
  the folder if you want them gone too. The VB-CABLE driver uninstalls
  separately from its own entry (it is the vendor's driver, not ours).
- macOS: delete Submarine.app.
- Linux: delete the AppImage file. There is nothing else.

No background services, no startup tasks survive uninstall, no kernel
drivers of ours exist at all.

## Honest limitations

- Nearby overlapping voices are reduced, not erased. Same-pitch speech
  is the hardest problem in voice separation; nobody solves it, and the
  measured frontier is documented in docs/crowded-environments.md.
- Enrolling your voice in a noisy room measurably weakens isolation
  (8.6 dB in our measurement). The app warns you; the physically real
  fix is holding the mic close during enrollment.
- Bluetooth microphones impose narrowband quality and latency jitter no
  software can remove (docs/beamforming-research.md).
- macOS cannot route into meetings yet (no virtual microphone — issue #9).
- The browser extension path covers browser meetings only.

## Anti-roadmap

Things this product will never do, because they are why users leave the
incumbent: accounts, subscriptions, minute limits, cloud audio upload,
meeting transcription, AI companion features, screen recording
permissions, upsell modals, opt-out dark patterns. Every feature that
touches audio runs on your CPU.
