// Submarine page hook: wraps navigator.mediaDevices.getUserMedia in the
// page's own context. When isolation is enabled, the microphone stream the
// page receives is actually the output of a Web Audio graph running the
// neural isolation pipeline. The meeting application cannot tell the
// difference: it asked for a microphone and received one.
(function () {
  if (window.__submarineHookInstalled) return;
  window.__submarineHookInstalled = true;

  const base = (document.currentScript && document.currentScript.dataset.submarineBase)
    || (window.__submarineExtBase || '');
  const state = {
    enabled: true,
    enrollment: null,   // Float32Array of 16 kHz mono samples, set by the popup
    workerReady: false,
  };

  function postStatus(status) {
    window.postMessage({ submarineStatus: status }, '*');
  }

  window.addEventListener('message', (event) => {
    if (event.source !== window || !event.data || !event.data.submarineControl) return;
    const detail = event.data.detail || {};
    switch (event.data.submarineControl) {
      case 'enable': state.enabled = true; postStatus({ enabled: true }); break;
      case 'disable': state.enabled = false; postStatus({ enabled: false }); break;
      case 'enrollment':
        state.enrollment = detail.samples ? new Float32Array(detail.samples) : null;
        postStatus({ enrollmentLoaded: !!state.enrollment, samples: detail.samples ? detail.samples.length : 0 });
        break;
      case 'query':
        postStatus({ enabled: state.enabled, enrollmentLoaded: !!state.enrollment, workerReady: state.workerReady });
        break;
    }
  });

  const original = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);

  async function isolatedStream(constraints) {
    const raw = await original(constraints);
    if (!state.enabled || !state.enrollment) return raw;
    try {
      // 16 kHz context: the model is 16 kHz end to end, and the worklet
      // quantum (128 samples) then equals exactly one model hop (8 ms),
      // which keeps the buffering arithmetic trivial.
      console.log('[submarine] creating 16kHz audio context');
      const context = new AudioContext({ sampleRate: 16000 });
      const source = context.createMediaStreamSource(raw);
      console.log('[submarine] loading worklet module');
      await context.audioWorklet.addModule(base + 'processor-worklet.js');
      console.log('[submarine] worklet module loaded');
      const node = new AudioWorkletNode(context, 'submarine-processor', {
        outputChannelCount: [1],
      });
      const destination = context.createMediaStreamDestination();

      // inference worker: owns the ONNX sessions and the streaming state.
      // Page contexts cannot construct workers from chrome-extension URLs
      // (Chrome blocks them as cross-origin), so the script text is fetched
      // — web-accessible resources carry CORS headers — and rebuilt as a
      // blob worker with the extension base URL injected for its own
      // resource loads.
      console.log('[submarine] fetching worker script');
      const workerSource = await (await fetch(base + 'inference-worker.js')).text();
      const blob = new Blob(['var SUBMARINE_BASE = ' + JSON.stringify(base) + ';\n' + workerSource], { type: 'application/javascript' });
      const worker = new Worker(URL.createObjectURL(blob));
      console.log('[submarine] worker constructed');
      worker.onerror = (event) => {
        console.log('[submarine] worker error', event.message, event.filename, event.lineno);
        postStatus({ error: 'worker: ' + event.message });
      };
      worker.onmessage = (event) => {
        if (event.data && event.data.error) {
          console.log('[submarine] worker init error', event.data.error);
          postStatus({ error: event.data.error });
        }
      };
      const channel = new MessageChannel();
      // clone the enrollment: the buffer must survive for future streams
      const enrollmentCopy = new Float32Array(state.enrollment);
      worker.postMessage({
        init: true,
        base,
        enrollment: enrollmentCopy,
        port: channel.port2,
      }, [channel.port2, enrollmentCopy.buffer]);

      node.port.onmessage = (event) => {
        if (event.data.input) channel.port1.postMessage({ input: event.data.input }, [event.data.input.buffer]);
        // Underruns mean the machine is falling behind realtime; surface the
        // count so the degradation is visible rather than silent. The worklet
        // already fails open to raw mic for the missing tail, so the caller
        // stays audible — this is about the user knowing why quality dropped.
        if (event.data.underruns) {
          console.log('[submarine] output underruns:', event.data.underruns);
          postStatus({ underruns: event.data.underruns });
        }
        if (event.data.passthrough) {
          console.log('[submarine] sustained overload — stepped down to passthrough');
          postStatus({ passthrough: true });
        }
      };
      channel.port1.onmessage = (event) => {
        if (event.data.output) node.port.postMessage({ output: event.data.output }, [event.data.output.buffer]);
        if (event.data.ready) { state.workerReady = true; postStatus({ workerReady: true }); }
        if (event.data.stats) postStatus({ stats: event.data.stats });
        if (event.data.error) postStatus({ error: event.data.error });
      };
      channel.port1.start();

      source.connect(node);
      node.connect(destination);
      // The raw mic track keeps the hardware open; the processed track is
      // what the page consumes. Tie lifetimes: when the page stops the
      // processed track, tear the whole graph down.
      const processed = destination.stream;
      const rawTrack = raw.getAudioTracks()[0];
      for (const track of processed.getAudioTracks()) {
        const stop = track.stop.bind(track);
        track.stop = () => {
          stop();
          try { source.disconnect(); node.disconnect(); worker.terminate(); } catch (e) { /* already down */ }
          context.close().catch(() => {});
          if (rawTrack) rawTrack.stop();
        };
      }
      return processed;
    } catch (error) {
      console.log('[submarine] setup failed', error.message);
      postStatus({ error: 'isolation setup failed: ' + error.message });
      return raw;   // fail open: a raw mic beats no mic
    }
  }

  navigator.mediaDevices.getUserMedia = function (constraints) {
    if (constraints && constraints.audio) return isolatedStream(constraints);
    return original(constraints);
  };
  console.log('[submarine] hook installed');
  postStatus({ installed: true });
})();
