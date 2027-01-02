# Launch copy drafts (2027-01-01)

Pre-drafted per the playbook research: freeze 48h before submission, factual
only, no roadmap promises, honest caveats included. Benchmark numbers are
the verified v0.7.0 results from docs/validation-report.md (speaker-verification
gating, enrollment-time calibration — all shipped).

## Show HN (Tuesday-Thursday morning, US time)

Title: Show HN: Submarine – open-source voice isolation that removes other people, not just noise

Body draft:

> I work in a loud office. Every noise-cancelling tool — Krisp, NVIDIA
> Broadcast, the ones built into Zoom/Teams — treats my colleague's voice
> three feet away as speech worth keeping, because architecturally they
> can't tell voices apart. They denoise; they don't isolate.
>
> Submarine is different: it learns your voice and removes everyone else's.
> It's open source (Apache-2.0), cross-platform (Windows/macOS/Linux), runs
> entirely on-device with no account and no telemetry, and needs zero setup:
> no enrollment wizard — you start talking and isolation engages within
> seconds, then keeps improving as it learns.
>
> Validation, because audio claims are cheap: we run the full chain against
> Krisp's own published Voice Isolation Benchmark (265 real office/call-center
> recordings). On their hardest scenario — real call centers — we score
> 11.1% corpus WER against 11.2% for Krisp's paid flagship, while leaking
> fewer background words per minute (2.2 vs 2.9). Across all scenarios 84%
> of recordings leak zero background words at all (their 86%; unprocessed
> audio leaks in 64% more). Scored with the published method (corpus WER,
> jiwer, Parakeet TDT). DNSMOS P.835 perceptual scores and reproducible
> scripts are in the repo.
>
> Honest caveats: overlapping speech separation is physically hard — at
> extreme noise voice naturalness degrades (we publish the tradeoff, both
> sides); the Windows build needs a one-click admin driver install for the
> virtual microphone; Bluetooth mics compress audio before we ever see it.
> CPU baseline is a first-class constraint: it runs on old dual-cores.
>
> Architecture: Rust, cpal audio, ONNX Runtime, a noise-fine-tuned speaker
> extraction model (VoxLock family, Apache-2.0), continual on-device voiceprint
> learning, speaker-verification presence gating, virtual microphone via VB-CABLE(Win)/PipeWire(Linux)/BlackHole-esque(macOS).
> Happy to answer anything about the continual-learning or the measurement
> methodology — both are documented in docs/.

## Product Hunt (8-14 days after HN, 12:01am PT)

Tagline: Removes your colleagues' voices from calls — open source, free, on-device

First comment draft:

> Hi PH — maker here. Submarine exists because I work in a loud office and
> every noise canceller passed my coworkers' voices straight through.
> Noise suppression treats all speech as keepable; Submarine learns *your*
> voice and removes everyone else's — the colleague on the phone behind you,
> the meeting happening at the next desk.
>
> What it is: a free, open-source app for Windows/macOS/Linux. No account,
> no cloud, no telemetry — audio never leaves your machine. No setup either:
> start talking and it isolates within seconds.
>
> What I want feedback on: the before/after demo in the gallery is the real
> thing — same loud-office recording with Submarine off and on. Does it pass
> your ear test? And if you try it in a real call, Settings → Copy
> diagnostics gives you a one-click report we can actually act on.
>
> Validated on Krisp's published benchmark: 11.1% call-center WER vs their
> paid flagship's 11.2%, fewer leaked background words (2.2 vs 2.9/min), and
> voice quality statistically identical to theirs by DNSMOS. Repo linked —
> issues and PRs very welcome.

## README hero (refresh)

First screen should be: one-line claim, the A/B audio player, the benchmark
table, install. Proposed lead:

> **Your colleagues are not noise.** Noise cancellers can't tell voices
> apart — yours comes through, but so does everyone else's. Submarine learns
> your voice and removes the other people in the room. Open source,
> on-device, zero setup. Validated on Krisp's own benchmark — call-center
> parity with their paid flagship (11.1% vs 11.2% WER) while free and open.

## Communities wave (after HN/PH, one per day, tailored)

- r/linux: leads with NoiseTorch being dead — "the maintained successor that
  also removes voices, works on PipeWire"
- r/remotework + r/sysadmin: loud-office/call-center pain, zero-setup angle
- r/selfhosted + privacy communities: no-account/no-telemetry/local-first
- voice-AI builders (Pipecat/LiveKit discord/forums): engine embeddability,
  benchmark numbers — secondary wave

## Distribution channels (launch-readiness gate items)

Research summary (MS Learn, Flathub docs, distribution guides):

- **Windows: winget** — manifest PR to microsoft/winget-pkgs, automated
  validation + install test. `winget install submarine` is the install
  experience Windows users expect in 2027. Requirement: stable release
  binaries on GitHub releases (already true). Effort: one manifest PR.
- **macOS: homebrew-cask** — cask token + OSI license + signed binaries
  preferred (unsigned requires caveat docs). `brew install --cask submarine`.
- **Linux: Flathub** — strictest: full source build, no network during build,
  desktop integration requirements. Higher effort; alternative quick win is
  the existing single-binary + a distro-agnostic installer script.
  NoiseTorch's orphaned audience mostly runs PipeWire — document that path.
- Direct downloads remain the fallback on all three — already live.

Gate decision: winget + homebrew before Show HN (small effort, big trust
signal); Flathub after launch wave.

## README hero refresh (assemble after benchmark numbers land)

Insert above the current intro — one hook line, the demo video, the benchmark
table:

> ## Your colleagues are not noise.
>
> Noise cancellers — Krisp, NVIDIA Broadcast, the ones built into Zoom and
> Teams — treat every voice as speech worth keeping. Yours comes through,
> but so does the colleague behind you, because architecturally they cannot
> tell voices apart. Submarine learns **your** voice and removes everyone
> else's. Open source, on-device, no account, zero setup.
>
> [demo video: 24s loud-office A/B]
>
> Validated on Krisp's own published benchmark — 265 real office/call-center
> recordings, scored with the published method, against Krisp's own
> processed audio:

> | scenario | raw audio | Krisp VI 2.5 (paid) | Submarine v0.7 (free) |
> |---|---|---|---|
> | call center — corpus WER | 29.8% | 11.2% | **11.1%** |
> | work — corpus WER | 31.0% | 7.4% | **10.5%** |
> | call center — leaked words/min | 68.7 | 2.9 | **2.2** |
> | recordings leaking zero background words | 36% | 86% | **84%** |
