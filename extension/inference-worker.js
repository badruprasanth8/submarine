// Submarine inference worker: owns the ONNX Runtime WASM sessions and the
// streaming isolation state, off both the audio thread and the page's main
// thread. Receives input quanta over a dedicated MessageChannel port, runs
// the exact pipeline of crates/submarine-core/src/voxlock.rs (validated in
// Node at 0.9999 correlation with the Rust output), and posts back
// processed audio.
//
// Model files ship inside the extension: chunk_int8.onnx + enroll.onnx are
// the same VoxLock-SVD-7.49M artifacts the desktop release bundles, so
// behavior is identical across the two surfaces — and ~15 MB smaller than
// the previous x7-longcall generation.

// SUBMARINE_BASE is prepended by the page hook when it rebuilds this
// script as a blob worker (page contexts cannot construct workers from
// chrome-extension URLs directly — verified empirically in Chrome 156).
try {
  importScripts(SUBMARINE_BASE + 'ort.min.js');
} catch (error) {
  self.postMessage({ error: 'ort load failed: ' + error.message });
  throw error;
}

const FFT_SIZE = 512;
const PAD = 256;
const HOP = 128; // SVD architecture streams at hop 128 (voxlock 1.3.x), not the 256 of the earlier x7-longcall export

function squaredHann() {
  const w = new Float32Array(FFT_SIZE);
  for (let i = 0; i < FFT_SIZE; i++) {
    const x = 0.5 - 0.5 * Math.cos((2 * Math.PI * i) / FFT_SIZE);
    w[i] = x * x;
  }
  return w;
}
const WIN2 = squaredHann();
const SCALE = -0.5;

function concat(a, b) {
  const out = new Float32Array(a.length + b.length);
  out.set(a, 0);
  out.set(b, a.length);
  return out;
}

class IsolationStream {
  constructor(conditioning, stateShape) {
    this.enrollN = conditioning.enrollN;
    this.k = conditioning.k;
    this.v = conditioning.v;
    const len = stateShape.reduce((a, b) => a * b, 1);
    this.h = new Float32Array(len);
    this.c = new Float32Array(len);
    this.stateShape = stateShape;
    this.head = new Float32Array(0);
    this.buf = null;
    this.ola = new Float32Array(FFT_SIZE);
    this.env = new Float32Array(FFT_SIZE);
    this.dropped = 0;
    this.inferenceMs = [];
  }

  async push(chunkData, session, framesPerRun) {
    if (this.buf === null) {
      this.head = concat(this.head, chunkData);
      if (this.head.length <= PAD) return new Float32Array(0);
      const reflected = new Float32Array(PAD + this.head.length);
      for (let i = 0; i < PAD; i++) reflected[i] = this.head[PAD - i];
      reflected.set(this.head, PAD);
      this.buf = reflected;
      this.dropped = PAD;
    } else {
      this.buf = concat(this.buf, chunkData);
    }
    return this.runFrames(session, framesPerRun);
  }

  async runFrames(session, framesPerRun) {
    const pieces = [];
    let total = 0;
    while (this.buf !== null && this.buf.length >= FFT_SIZE) {
      const k = Math.min(framesPerRun, 1 + Math.floor((this.buf.length - FFT_SIZE) / HOP));
      const segLen = (k - 1) * HOP + FFT_SIZE;
      const segment = this.buf.subarray(0, segLen);
      const feeds = {
        wav: new ort.Tensor('float32', segment.slice(), [1, segLen]),
        enroll_n: this.enrollN,
        k: this.k,
        v: this.v,
        h: new ort.Tensor('float32', this.h, this.stateShape),
        c: new ort.Tensor('float32', this.c, this.stateShape),
      };
      const t0 = performance.now();
      const out = await session.run(feeds);
      this.inferenceMs.push(performance.now() - t0);
      if (this.inferenceMs.length > 250) this.inferenceMs.shift();
      this.h = new Float32Array(out.h_out.data);
      this.c = new Float32Array(out.c_out.data);
      const frames = out.frames.data;
      const ola = new Float32Array(this.ola.length + k * HOP);
      ola.set(this.ola, 0);
      const env = new Float32Array(this.env.length + k * HOP);
      env.set(this.env, 0);
      for (let j = 0; j < k; j++) {
        const base = j * HOP;
        const fr = frames.subarray(j * FFT_SIZE, (j + 1) * FFT_SIZE);
        for (let n = 0; n < FFT_SIZE; n++) {
          ola[base + n] += fr[n];
          env[base + n] += WIN2[n];
        }
      }
      const done = k * HOP;
      const y = new Float32Array(done);
      for (let n = 0; n < done; n++) {
        y[n] = ola[n] / (env[n] > 1e-11 ? env[n] : 1.0);
      }
      this.ola = ola.subarray(done).slice();
      this.env = env.subarray(done).slice();
      this.buf = this.buf.subarray(done).slice();
      const cut = Math.min(this.dropped, y.length);
      this.dropped -= cut;
      pieces.push(y.subarray(cut));
      total += y.length - cut;
    }
    const result = new Float32Array(total);
    let off = 0;
    for (const p of pieces) {
      for (let i = 0; i < p.length; i++) result[off + i] = p[i] * SCALE;
      off += p.length;
    }
    return result;
  }
}

let stream = null;
let session = null;
let port = null;
// frames per inference run: measured in Node at fpr=4 costing p50 12.8 ms
// per 64 ms of audio — the batching sweet spot. Lower values run the model
// more often than necessary; higher values add latency.
const FRAMES_PER_RUN = 4;
// input accumulates until a run covers this much audio, so the model runs
// in efficient batches rather than per 8 ms quantum
const BATCH_SAMPLES = HOP * FRAMES_PER_RUN;
let pending = new Float32Array(0);
let running = false;

async function init(data) {
  try {
    ort.env.wasm.wasmPaths = SUBMARINE_BASE;
    const [enrollSession, chunkSession] = await Promise.all([
      ort.InferenceSession.create(SUBMARINE_BASE + 'enroll.onnx', { executionProviders: ['wasm'] }),
      ort.InferenceSession.create(SUBMARINE_BASE + 'chunk_int8.onnx', { executionProviders: ['wasm'] }),
    ]);
    session = chunkSession;
    // enrollment: exactly 3 s at 16 kHz — the SVD enroll model takes a
    // fixed [1, 48000] input. Truncate longer, zero-pad shorter (the popup
    // records 5 s, so padding is the rare path).
    let enrollInput;
    if (data.enrollment.length >= 48000) {
      enrollInput = data.enrollment.subarray(0, 48000).slice();
    } else {
      enrollInput = new Float32Array(48000);
      enrollInput.set(data.enrollment);
    }
    const eout = await enrollSession.run({
      enroll: new ort.Tensor('float32', enrollInput, [1, enrollInput.length]),
    });
    const conditioning = { enrollN: eout.enroll_n, k: eout.k, v: eout.v };
    // VoxLock-SVD-7.49M production architecture (h/c state [3, 32, 256]);
    // same layout the Rust engine reads dynamically from the model
    stream = new IsolationStream(conditioning, [3, 32, 256]);
    port = data.port;
    port.onmessage = (event) => {
      if (event.data.input) onInput(event.data.input);
    };
    port.start();
    port.postMessage({ ready: true });
  } catch (error) {
    (port || self).postMessage({ error: 'worker init failed: ' + error.message });
  }
}

async function onInput(input) {
  if (!stream || !session) return;
  pending = concat(pending, input);
  if (pending.length < BATCH_SAMPLES || running) return;
  running = true;
  try {
    while (pending.length >= BATCH_SAMPLES) {
      const chunkIn = pending.subarray(0, BATCH_SAMPLES).slice();
      pending = pending.subarray(BATCH_SAMPLES).slice();
      const output = await stream.push(chunkIn, session, FRAMES_PER_RUN);
      if (output.length) port.postMessage({ output }, [output.buffer]);
    }
    if (stream.inferenceMs.length >= 50 && stream.inferenceMs.length % 50 === 0) {
      const sorted = [...stream.inferenceMs].sort((a, b) => a - b);
      port.postMessage({
        stats: {
          p50: sorted[Math.floor(sorted.length / 2)],
          p95: sorted[Math.floor(sorted.length * 0.95)],
          runs: sorted.length,
        },
      });
    }
  } catch (error) {
    port.postMessage({ error: 'inference failed: ' + error.message });
  } finally {
    running = false;
  }
}

self.onmessage = (event) => {
  if (event.data.init) init(event.data).catch((error) => {
    self.postMessage({ error: 'init: ' + error.message });
  });
};
self.onerror = (event) => {
  try { self.postMessage({ error: 'worker uncaught: ' + (event.message || event) }); } catch (e) {}
};
