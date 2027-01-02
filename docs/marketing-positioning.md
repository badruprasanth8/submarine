# Marketing positioning — research synthesis (2027-01-01)

Research loop: competitor messaging, launch playbooks, market gaps, validation
science. Sources linked inline. This document is the single reference for how
Submarine presents itself publicly.

## The market gap

**Noise suppression is a solved, commoditized problem — except for other
people's voices.** Every competitor in the category is speaker-agnostic
denoising: they cannot tell your voice from your colleague's, so nearby
talkers pass through. Voice isolation (telling speakers apart) exists only in:

- Krisp Voice Isolation — paid SDK/product, closed source, no permanent free
  plan (7-day trial only as of late 2026), $8-16/user/month, non-refundable
  billing complaints dominate reviews (Trustpilot 2.9)
- ai-coustics Voice Focus, Sanas — enterprise SDK pricing, closed
- Open models (VoxLock, Nearfield) — benchmark-winning but developer-only:
  no end-user application at all

**The open-source end-user niche is empty and starved.** NoiseTorch — the
previous answer — has been unmaintained since June 2022, is Linux-only, and
still holds 10.3k GitHub stars of pent-up demand. It only does stationary
noise, never voices.

Submarine is the only product that is all of: open source, an end-user
desktop app (not an SDK), cross-platform, and able to remove other people's
voices — the actual pain in loud offices.

## Enemy positioning (what we position against, honestly)

| axis | Krisp | NVIDIA Broadcast | built-in (Zoom/Teams/Meet) | NoiseTorch/oss plugins |
|---|---|---|---|---|
| other voices | passes through (denoiser) — VI addon is SDK-tier | passes through | passes through | passes through |
| price | no free plan, $8-16/mo, refund complaints | free but needs RTX GPU | included | free |
| platform | win/mac(+mobile) | windows+RTX only | per-app only | linux mostly, dead since 2022 |
| openness | closed, account required, telemetry | closed | closed | open |
| trust | billing-abuse theme, 2.9 Trustpilot | GPU lock-in | — | abandoned |

Careful honesty: NVIDIA Broadcast is free with an RTX card and good at noise;
macOS Voice Isolation is built-in and free. We do not beat free built-ins on
noise — we beat everything on *voices*, and we are the only cross-platform
open answer.

## Messaging pillars

1. **"Your colleagues are not noise."** Noise cancellers treat every voice as
   speech worth keeping. Submarine learns *your* voice and removes everyone
   else's — the loud office, the call-center floor, the shared coworking space.
2. **Zero setup.** No enrollment wizard: start talking, isolation engages
   within seconds and keeps improving. (Measured on Krisp's own benchmark —
   see validation.)
3. **Open and local.** No account, no cloud, no telemetry, audio never leaves
   the machine. Auditable Rust. Apache-2.0.
4. **Free means free.** Not a trial, not 60 minutes/day, not non-refundable
   yearly billing. Free forever, every platform.
5. **Benchmarked in public.** Numbers on Krisp's own published benchmark,
   reproducible scripts in-repo. (This is the credibility engine — nobody
   else in open source publishes methodology-grade validation.)

## Audience sequencing

1. **Loud-office professionals** — the primary persona (the product exists
   because of one). Open-plan offices, call centers, coworking.
2. **Privacy-first / open-source users** — Linux especially: NoiseTorch's
   orphaned audience is actively looking. 10k stars of proven demand.
3. **Voice-AI builders** — Pipecat/LiveKit voice agents need exactly this
   (proven by VoxLock/Nearfield traction); Submarine's engine is a reference
   integration they can embed. Secondary, but they star and contribute.

## Launch sequencing (from playbook research)

1. Readiness gate: clean-install walkthrough on all three platforms, demo
   media showing the A/B office scene, benchmark table published. Nothing
   schedules until the gate closes.
2. Show HN — Tue/Wed/Thu morning US time. HN wants architecture and honest
   caveats (lead with the enrollment-free design, the benchmark numbers, and
   what we don't do). Krisp's own 2018 HN launch hit 393 points — the
   audience exists and the problem is universally understood.
3. Product Hunt 8-14 days later, 12:01am PT — wants outcome and screenshots:
   the before/after audio demo as the first gallery frame.
4. Community wave after HN: r/linux, r/selfhosted, r/remotework,
   r/sysadmin (call-center angle), HN-informed blog post with the benchmark
   methodology.
5. Never: incentivized voting, roadmap promises in launch copy, unmeasured
   quality claims (repo policy).

## Validation assets (the credibility engine)

- **Krisp Voice Isolation Benchmark** — 265 real recordings, public,
  cc-by-nc. Industry-standard WER + background-words-leaked scoring.
  Verified v0.7.0 as shipped, zero-setup: call-center WER 11.1% vs their
  paid flagship's 11.2%, leak 2.2 vs 2.9 words/min, 84% of recordings
  zero-leak (their 86%). Full tables in docs/validation-report.md.
- **DNSMOS / DNSMOS P.835** — Microsoft's non-intrusive perceptual metric,
  correlates with human ratings (PCC 0.94-0.98). Personalized mode penalizes
  interfering speakers — literally designed for our category.
- Methodology honesty per Krisp's own tradeoff framing: NC aggressiveness vs
  voice naturalness is a real tradeoff; publish both sides of it.
