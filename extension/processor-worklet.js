// AudioWorklet: the realtime endpoint of the pipeline inside the audio
// graph. Input quanta (128 samples = one 8 ms hop at 16 kHz) are forwarded
// to the inference worker; processed audio returns over the same port and
// drains through a small FIFO that absorbs inference jitter. The FIFO is
// pre-filled before the first output so inference latency never underruns
// the render quantum; the price is a fixed added delay reported upward.
class SubmarineProcessor extends AudioWorkletProcessor {
  constructor() {
    super();
    this.inputPending = [];
    this.outputQueue = new Float32Array(0);
    // 128 ms of cushion. Measured in the real-meeting validation: inference
    // p95 spikes to 68 ms under browser load — above the 64 ms batch window
    // — so the original one-batch prefill (64 ms) underruns exactly when the
    // machine is busiest. Two batches absorb a full stalled run at the price
    // of added call latency, which meeting applications already dwarf.
    this.prefill = 2048;
    this.started = false;
    // Sustained-overload stepdown: an occasional underrun is jitter and the
    // splice covers it, but when the machine genuinely cannot keep up the
    // spliced output glitches constantly — worse than clean passthrough.
    // The underrun ratio over a sliding window of quanta decides; past the
    // threshold the processor switches to full passthrough and stops feeding
    // the inference worker entirely (which also frees the CPU that was being
    // wasted on audio nobody hears). Same adaptive-degradation philosophy as
    // the desktop app's profile stepdown, one level deep.
    this.passthrough = false;
    this.quanta = 0;
    this.underrunQuanta = 0;
    this.underruns = 0;
    this.stepdownAnnounced = false;
    this.port.onmessage = (event) => {
      if (event.data.output) {
        const merged = new Float32Array(this.outputQueue.length + event.data.output.length);
        merged.set(this.outputQueue, 0);
        merged.set(event.data.output, this.outputQueue.length);
        this.outputQueue = merged;
      }
    };
  }

  // Shared windowed-ratio accounting for both the prefill-stall and the
  // steady-state underrun paths — a stalled prefill IS an underrun, because
  // under total overload (inference never returns) the queue never fills and
  // without counting there the stepdown is unreachable in exactly the case
  // it exists for.
  accountUnderrun(isUnderrun) {
    this.quanta++;
    if (isUnderrun) this.underrunQuanta++;
    if (this.quanta >= 1000) {
      const ratio = this.underrunQuanta / this.quanta;
      if (!this.passthrough && ratio > 0.3) {
        this.passthrough = true;
        if (!this.stepdownAnnounced) {
          this.stepdownAnnounced = true;
          this.port.postMessage({ passthrough: true, ratio });
        }
      }
      this.quanta = 0;
      this.underrunQuanta = 0;
    }
  }

  process(inputs, outputs) {
    const input = inputs[0] && inputs[0][0];
    const output = outputs[0] && outputs[0][0];
    if (!output) return true;
    if (this.passthrough) {
      if (input && input.length) output.set(input.subarray(0, output.length));
      else output.fill(0);
      return true;
    }
    if (input && input.length) {
      const copy = new Float32Array(input);
      this.port.postMessage({ input: copy }, [copy.buffer]);
    }
    if (!this.started) {
      if (this.outputQueue.length < this.prefill) {
        output.fill(0);
        this.underruns++;
        this.accountUnderrun(true);
        return true;
      }
      this.started = true;
    }
    if (this.outputQueue.length >= output.length) {
      output.set(this.outputQueue.subarray(0, output.length));
      this.outputQueue = this.outputQueue.subarray(output.length).slice();
      this.accountUnderrun(false);
    } else {
      // Underrun: inference fell behind realtime. Silence here means the
      // user's voice drops out of the meeting — the worst possible failure
      // on exactly the weak hardware that can least afford it. Fail open
      // instead: splice the raw input for the missing tail. The splice is
      // time-discontinuous against the delayed isolated audio (a glitch,
      // not a gap) but the caller stays audible, and the next quantum
      // resynchronizes. Counted and reported upward so sustained underrun —
      // the machine genuinely cannot keep up — is visible rather than silent.
      const available = Math.min(output.length, this.outputQueue.length);
      output.fill(0);
      output.set(this.outputQueue.subarray(0, available));
      if (input && input.length) {
        const missing = output.length - available;
        const room = Math.min(missing, input.length);
        for (let i = 0; i < room; i++) output[available + i] = input[i];
      }
      this.outputQueue = new Float32Array(0);
      this.underruns++;
      if (this.underruns % 25 === 1) {
        this.port.postMessage({ underruns: this.underruns });
      }
      this.accountUnderrun(true);
    }
    return true;
  }
}
registerProcessor('submarine-processor', SubmarineProcessor);
