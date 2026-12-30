# Browser extension prototype — measured end-to-end

Status: working prototype, validated in Chrome 156 on Linux. The pipeline
delivers neurally isolated audio to a web page consuming getUserMedia,
with all inference on-device in WASM. See docs/browser-extension.md for
why this path exists (the no-admin Windows constraint).

## Architecture as built

```
meeting page → getUserMedia (wrapped by page-hook.js)
  → raw mic stream
  → AudioContext @16kHz (worklet quantum = one model hop)
  → processor-worklet.js: forwards quanta, drains output FIFO (64ms prefill)
  → MessageChannel → inference-worker.js (blob worker in page context)
      → onnxruntime-web WASM, x7-longcall chunk_int8.ort + enroll_fp16.onnx
      — the exact model artifacts the desktop release bundles
  → isolated frames back to the worklet FIFO
  → MediaStreamDestination → the page's "microphone"
```

Hard-won browser facts, each verified empirically in Chrome 156:

- **Page contexts cannot construct workers from chrome-extension URLs** —
  blocked as cross-origin. The worker script is fetched (web-accessible
  resources carry CORS headers) and rebuilt as a blob worker with the
  extension base URL injected for its own resource loads.
- Worklet module loading cross-origin DOES work with
  web_accessible_resources.
- onnxruntime-web dynamically imports `ort-wasm-simd-threaded.mjs` at
  runtime — every runtime-fetched file must be listed in
  web_accessible_resources or the fetch fails opaquely.
- document_start injection races: documentElement does not exist yet on
  some navigations; injection must retry or the wrapper silently never
  installs.
- Browser startup restores tabs before extensions register — the very
  first page load of a session may miss the content script entirely.
  Real usage (opening a meeting after the browser is up) is unaffected.
- Worker errors do not surface anywhere by default — wire worker.onerror
  and an error-reporting message channel or debugging is blind.

## Measurements (Chrome 156, VM, fake-device capture)

End-to-end test harness: a page that enrolls, calls getUserMedia, records
8 s of what a meeting application would receive. Fake mic fed the standard
validation mixture (target voice + same-pitch interferer + office noise).

- WASM inference inside the browser worker: **p50 ~20 ms, p95 ~39 ms per
  inference run covering 64 ms of audio** (frames_per_run=4 batching) —
  0.3x realtime on this VM, consistent with the Node measurement
- worker init (model load + enrollment): a few seconds once per stream
- recording frame RMS p10: **0.0012 vs 0.0400 in the raw mixture** —
  30x quieter floors; only active suppression creates digital silence
  from a continuous input
- recording vs native-engine isolated reference: correlation magnitude
  0.71-0.78 through an opus encode+resample chain, consistently stronger
  than against the raw mixture (0.61-0.70) — the output is the isolated
  target, not the input
- JS streaming port validated separately in Node at 0.9999 correlation
  with the Rust pipeline output on the same fixture

## Validation status

- validated end-to-end in a real two-party Jitsi meeting: the remote
  listener hears the loud-office bed at ~1/9th of its real level (median
  frame RMS 0.0088 vs 0.0758), speech peaks at full level, 250 inference
  runs inside the production meeting app with zero CSP/cross-origin
  failures — see the PR #115 measurement tables
- Google Meet landing-page probe: hook installs, resources fetch, blob
  workers construct. In-meeting CSP still untested (needs an account)
- weak-machine overload validated by clamping all of Chrome into a cgroup
  at 30% of one core (CDP CPU throttling does NOT reach worker threads —
  a dead end worth remembering): inference degraded 16 ms -> 192 ms p50
  per 64 ms batch (3-4.5x over budget), underruns spliced raw audio so the
  caller stayed audible throughout, and the sustained-overload stepdown
  fired for real — clean passthrough after ~30 s of continuous starvation.
  Tuning note: the flip is slower than the theoretical ~16 s because the
  sliding-window ratio hovers near threshold once batches partially arrive;
  acceptable for a prototype since the splice covers the gap meanwhile.

## Known prototype gaps (honest list, current)

- no flush path: the last ~16 ms of a segment is never emitted (live
  streaming never flushes, so this only matters for clipped endings)
- no per-site enablement controls; the wrapper is on for every page
- the extension is ~55 MB unpacked (model + wasm runtime dominate);
  the .crx zip compresses to substantially less but this needs a diet
  before store distribution (q8_mlp chunk is 11 MB vs 15.8, wasm binary
  can shrink with SIMD-only build)
- inference timing on actual 2012-class hardware still unknown — the
  cgroup-clamp validation proves the degradation chain engages (splice,
  then clean passthrough) but real-hardware timing remains an open
  measurement
- enrollment is per-browser, not yet shared with the desktop app's
  enrollment files automatically (the file picker accepts the desktop
  enrollment.wav as a manual bridge)

## Fixed since the first prototype

- underrun behavior was silence — the caller's voice dropped out exactly
  on weak hardware. Now splices raw mic for the missing tail (fail-open),
  and sustained overload steps down to clean passthrough entirely
- enrollment was a manually picked wav file; the popup now records 5 s
  of voice directly in the browser with a near-silence quality gate
- blob-worker CSP, cross-origin resource loads, document_start injection
  races, worklet module loading — all fixed and validated; see git history
  for the browser-internals evidence

## Real-meeting validation (December 2026, meet.ffmuc.net — production Jitsi)

Two-party end-to-end test: the extension browser joined a real Jitsi room
with the validation mixture as its microphone (fake-device capture); a
second clean browser joined the same room and recorded the remote audio
element — exactly what a human participant would hear.

- the hook installs and the pipeline runs inside the production meeting
  app: 250 inference runs during the session, stats flowing, no CSP or
  cross-origin failures (this instance carries only frame-ancestors CSP;
  stricter sites remain untested)
- remote capture frame-RMS: **median 0.0088 vs 0.0758 in the mixture —
  the listener hears the loud office at roughly one ninth of its real
  level; floors 80x quieter** (0.0005 vs 0.0400)
- speech peaks pass at full level (max 0.2645 vs 0.1697 mixture)
- the capture correlates more strongly with the native isolated reference
  than with the raw mixture in every measured window — the improvement
  direction survives the full path: opus encode → WebRTC transport →
  remote decode
- inference cost under full meeting load: p50 28 ms, though p95 68 ms —
  above the 64 ms batch window on this heavily contended VM (24 browser
  processes during the test); prefill tuning or a lighter profile may be
  needed on weak hardware

Caveats honestly noted: correlation magnitudes (0.2-0.4) are weaker than
the local harness (0.7) because WebRTC adds lossy low-bitrate opus, clock
drift, and the meeting app's own audio processing; part of the floor
quietness may be browser/meeting noise suppression rather than ours. The
controlled harness measurement remains the authoritative quality proof;
this test proves the audio that pipeline produces genuinely reaches the
remote participant in a real meeting.

## web_accessible_resources matches must be origin patterns

`<all_urls>` in web_accessible_resources matches is unreliable in current
Chrome — resources failed to load cross-origin until the pattern became
`*://*/*`. Cost a debugging cycle; documented so it only costs once.

## Google Meet compatibility probe (December 2026)

Probed meet.google.com (redirects to workspace.google.com landing — a full
meeting needs a signed-in account, untested): the hook installs
(`hooked: true`), extension resources fetch cross-origin (200), and blob
workers construct. All three mechanisms the pipeline depends on pass on
Google's properties. CSP inside an active Google Meet session may be
stricter than the landing page; validate with a real account before
claiming support.
