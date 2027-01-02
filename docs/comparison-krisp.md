# Submarine vs Krisp — the honest comparison (2027-01-01)

Draft for the website comparison page. Every claim sourced or measured;
numbers from docs/validation-report.md. SEO target: "krisp alternative",
"krisp free alternative", "open source noise cancellation".

## The one-sentence version

Krisp is a noise canceller with a meeting-notes business attached;
Submarine is voice isolation — it removes the other *people* in the room,
which no denoiser can do — free, open-source, and on-device.

## Feature truth table

| | Submarine | Krisp |
|---|---|---|
| removes noise (fans, traffic, keyboard) | yes | yes |
| **removes other people's voices** | **yes — core design** | denoiser no; Voice Isolation is a separate SDK-tier product |
| price | free forever | 7-day trial, then $8–16/user/month |
| free tier | everything | none permanent |
| account required | never | yes |
| telemetry/cloud audio | none — audio never leaves the machine | cloud features tied to account |
| open source | Apache-2.0, full source | closed |
| platforms | Windows/macOS/Linux | Windows/macOS/mobile |
| setup | zero — learns your voice automatically in the first seconds | zero |
| works with any meeting app | yes — virtual microphone | yes — virtual microphone |
| CPU/memory footprint | ~105 MB engine, runs on old dual-cores | ~1.4 GB standby reported by users |
| billing practices | nothing to bill | non-refundable yearly billing — top review complaint |

## Where Krisp is genuinely ahead — be honest

- **Maturity**: years of hardware edge cases, both mobile platforms,
  enterprise admin controls, support contracts
- **Work-scenario leak suppression**: on the benchmark's work scenario
  their WER is 7.4% vs our 10.5% — the residual is embedding overlap,
  a model-quality research item tracked in the open
- **Speaker-side cleanup** (noise from the other end of the call) — open
  issue on our side
- **Their benchmark says their WER improvement is real** — we reproduce it:
  their processed audio genuinely crushes leak (0.55 words/min vs 57 raw).
  So does ours — measured head-to-head below.

## Measured head-to-head on their own benchmark

Same 265 recordings, same ASR, same published scoring method, against
Krisp's own processed audio (verified v0.7.0, full detail in
docs/validation-report.md):

| scenario | raw audio | Krisp VI 2.5 (paid) | Submarine v0.7 (free) |
|---|---|---|---|
| call center — corpus WER | 29.8% | 11.2% | **11.1%** |
| work — corpus WER | 31.0% | 7.4% | **10.5%** |
| call center — leaked words/min | 68.7 | 2.9 | **2.2** |
| recordings leaking zero background words | 36% | 86% | **84%** |

Voice quality of the target speaker (DNSMOS P.835, Microsoft perceptual
metric): statistically identical to Krisp's flagship in every
competing-speech scenario (3.30 vs 3.33, 3.44 vs 3.46 — perceptibility
threshold 0.2).

Honest remainder: phone calls without competing speech cost us 2 WER points
today (extraction processes even when there is nothing to remove — the
adaptive-bypass fix is filed as issue #225), and the work-scenario leak
residual is embedding overlap, a model-research item.

## The structural difference

Noise suppression is a speech-vs-noise classifier. Speech is speech — your
colleague's voice is exactly the class of signal these systems are built to
preserve. No tuning fixes that; it is the architecture. Voice isolation
models the *speaker*, not the sound. That is why the products feel similar
in a quiet room and completely different in a loud office.
