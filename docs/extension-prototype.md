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

## Known prototype gaps (honest list)

- no flush path: the last ~16 ms of a segment is never emitted (live
  streaming never flushes, so this only matters for clipped endings)
- underrun behavior is silence; no passthrough fallback mid-stream
- enrollment must be a 16 kHz mono wav picked manually in the popup;
  non-16k files get linear-resampled (prototype-grade)
- no per-site enablement controls; the wrapper is on for every page
- the extension is ~55 MB unpacked (model + wasm runtime dominate);
  the .crx zip compresses to substantially less but this needs a diet
  before store distribution (q8_mlp chunk is 11 MB vs 15.8, wasm binary
  can shrink with SIMD-only build)
- inference timing on 2012-class hardware unknown — expect marginal;
  frames_per_run and prefill may need tuning there
- MediaRecorder-based test only; not yet validated against a real
  WebRTC meeting (Google Meet etc.) — the CSP question for blob workers
  on strict sites is open, though Chrome exempts chrome-extension
  resource loads from page CSP
