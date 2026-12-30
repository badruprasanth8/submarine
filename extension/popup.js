// Popup logic: enable toggle, enrollment file loading (16 kHz mono wav,
// the exact format the desktop app records), status display.
const enabledBox = document.getElementById('enabled');
const pickButton = document.getElementById('pick');
const fileInput = document.getElementById('file');
const enrollInfo = document.getElementById('enrollInfo');
const statusBox = document.getElementById('status');

chrome.storage.local.get(['submarineEnabled', 'submarineEnrollmentInfo'], (data) => {
  enabledBox.checked = data.submarineEnabled !== false;
  if (data.submarineEnrollmentInfo) {
    enrollInfo.textContent = data.submarineEnrollmentInfo;
    enrollInfo.className = 'ok';
  }
});

enabledBox.addEventListener('change', () => {
  chrome.storage.local.set({ submarineEnabled: enabledBox.checked });
});

// Per-site toggle: meetings-only users should not pay the inference cost on
// every page that ever asks for a microphone (voice recorders, audio tests,
// anything). chrome-extension:// and chrome:// pages have no meaningful host
// — the toggle disables itself there.
const siteBox = document.getElementById('siteEnabled');
const hostLabel = document.getElementById('host');
let currentHost = null;
(async () => {
  try {
    const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
    if (!tab || !tab.url) throw new Error('no active tab');
    currentHost = new URL(tab.url).hostname;
    if (!currentHost) throw new Error('no host');
    hostLabel.textContent = currentHost;
    const data = await chrome.storage.local.get(['submarineDisabledHosts']);
    const disabled = data.submarineDisabledHosts || [];
    siteBox.checked = !disabled.includes(currentHost);
  } catch (error) {
    siteBox.disabled = true;
    hostLabel.textContent = 'this site';
  }
})();

siteBox.addEventListener('change', async () => {
  if (!currentHost) return;
  const data = await chrome.storage.local.get(['submarineDisabledHosts']);
  const disabled = new Set(data.submarineDisabledHosts || []);
  if (siteBox.checked) disabled.delete(currentHost);
  else disabled.add(currentHost);
  await chrome.storage.local.set({ submarineDisabledHosts: Array.from(disabled) });
});

pickButton.addEventListener('click', () => fileInput.click());

fileInput.addEventListener('change', async () => {
  const file = fileInput.files[0];
  if (!file) return;
  try {
    const samples = await decodeWav(await file.arrayBuffer());
    if (samples.length < 48000) {
      enrollInfo.textContent = 'too short — need at least 3 seconds of your voice';
      enrollInfo.className = 'warn';
      return;
    }
    // store as a plain array — structured clone into chrome.storage does
    // not preserve typed arrays across all browsers
    await chrome.storage.local.set({
      submarineEnrollment: Array.from(samples.subarray(0, 48000 * 5)),
      submarineEnrollmentInfo: `${file.name} — ${(samples.length / 16000).toFixed(1)} s loaded`,
    });
    enrollInfo.textContent = `${file.name} — ${(samples.length / 16000).toFixed(1)} s loaded`;
    enrollInfo.className = 'ok';
    // nudge every tab to pick up the new enrollment
    const tabs = await chrome.tabs.query({});
    for (const tab of tabs) {
      chrome.tabs.sendMessage(tab.id, { submarineControl: 'refresh' }).catch(() => {});
    }
  } catch (error) {
    enrollInfo.textContent = 'could not read that file: ' + error.message;
    enrollInfo.className = 'warn';
  }
});


// In-popup enrollment recording: the file-picker flow forced users to
// produce a 16 kHz wav by hand — the single worst UX gap in the prototype.
// MediaRecorder captures webm/opus at the mic's native rate; decodeAudioData
// decodes it and the same linear resampler as the file path converts to the
// model's 16 kHz mono.
const recordButton = document.getElementById('record');
let activeRecorder = null;

recordButton.addEventListener('click', async () => {
  if (activeRecorder) {
    activeRecorder.stop();
    return;
  }
  let stream;
  try {
    stream = await navigator.mediaDevices.getUserMedia({ audio: true });
  } catch (error) {
    enrollInfo.textContent = 'microphone blocked — allow mic access for the extension';
    enrollInfo.className = 'warn';
    return;
  }
  const recorder = new MediaRecorder(stream);
  activeRecorder = recorder;
  const chunks = [];
  recorder.ondataavailable = (e) => chunks.push(e.data);
  recorder.onstop = async () => {
    activeRecorder = null;
    recordButton.textContent = 'Record';
    stream.getTracks().forEach((t) => t.stop());
    try {
      const blob = new Blob(chunks, { type: recorder.mimeType });
      const ctx = new OfflineAudioContext(1, 1, 16000);
      const decoded = await ctx.decodeAudioData(await blob.arrayBuffer());
      const mono = decoded.getChannelData(0);
      const samples = resampleTo16k(mono, decoded.sampleRate);
      const usable = samples.subarray(0, 48000 * 5);
      // quality gate lite: reject near-silent takes — noise-only enrollment
      // teaches the model the room instead of the voice (docs/office-babble)
      let sumsq = 0;
      for (let i = 0; i < usable.length; i++) sumsq += usable[i] * usable[i];
      const rms = Math.sqrt(sumsq / Math.max(1, usable.length));
      if (usable.length < 48000 || rms < 0.005) {
        enrollInfo.textContent = 'too quiet or too short — speak naturally for the full 5 seconds';
        enrollInfo.className = 'warn';
        return;
      }
      await chrome.storage.local.set({
        submarineEnrollment: Array.from(usable),
        submarineEnrollmentInfo: `recorded in browser — ${(usable.length / 16000).toFixed(1)} s`,
      });
      enrollInfo.textContent = `recorded in browser — ${(usable.length / 16000).toFixed(1)} s enrolled`;
      enrollInfo.className = 'ok';
      const tabs = await chrome.tabs.query({});
      for (const tab of tabs) {
        chrome.tabs.sendMessage(tab.id, { submarineControl: 'refresh' }).catch(() => {});
      }
    } catch (error) {
      enrollInfo.textContent = 'recording failed: ' + error.message;
      enrollInfo.className = 'warn';
    }
  };
  recorder.start();
  recordButton.textContent = 'Stop (5s)';
  enrollInfo.textContent = 'recording… speak naturally, keep this popup open';
  enrollInfo.className = '';
  setTimeout(() => { if (activeRecorder === recorder) recorder.stop(); }, 5200);
});

function resampleTo16k(mono, rate) {
  if (rate === 16000) return mono instanceof Float32Array ? mono : new Float32Array(mono);
  const ratio = 16000 / rate;
  const out = new Float32Array(Math.floor(mono.length * ratio));
  for (let i = 0; i < out.length; i++) {
    const pos = i / ratio;
    const idx = Math.floor(pos);
    const frac = pos - idx;
    out[i] = idx + 1 < mono.length ? mono[idx] * (1 - frac) + mono[idx + 1] * frac : mono[idx];
  }
  return out;
}

// Minimal PCM wav decoder — enough for the desktop app's enrollment files
// (16-bit mono 16 kHz) and most exported wavs. Multi-channel is mixed down;
// non-16 kHz files are linearly resampled (prototype-grade, documented).
function decodeWav(buffer) {
  const view = new DataView(buffer);
  if (view.getUint32(0, false) !== 0x52494646) throw new Error('not a wav file');
  let offset = 12;
  let fmt = null;
  let data = null;
  while (offset + 8 <= buffer.byteLength) {
    const id = view.getUint32(offset, false);
    const size = view.getUint32(offset + 4, true);
    if (id === 0x666d7420) fmt = { channels: view.getUint16(offset + 10, true), rate: view.getUint32(offset + 12, true), bits: view.getUint16(offset + 22, true) };
    if (id === 0x64617461) data = { start: offset + 8, size };
    offset += 8 + size + (size % 2);
  }
  if (!fmt || !data) throw new Error('incomplete wav file');
  if (fmt.bits !== 16) throw new Error('only 16-bit wav supported for now');
  const count = Math.floor(data.size / 2 / fmt.channels);
  const mono = new Float32Array(count);
  for (let i = 0; i < count; i++) {
    let acc = 0;
    for (let ch = 0; ch < fmt.channels; ch++) acc += view.getInt16(data.start + (i * fmt.channels + ch) * 2, true);
    mono[i] = acc / fmt.channels / 32768;
  }
  if (fmt.rate === 16000) return mono;
  const ratio = 16000 / fmt.rate;
  const out = new Float32Array(Math.floor(mono.length * ratio));
  for (let i = 0; i < out.length; i++) {
    const pos = i / ratio;
    const idx = Math.floor(pos);
    const frac = pos - idx;
    out[i] = idx + 1 < mono.length ? mono[idx] * (1 - frac) + mono[idx + 1] * frac : mono[idx];
  }
  return out;
}

chrome.runtime.onMessage.addListener((msg) => {
  if (!msg || !msg.submarineStatus) return;
  const s = msg.submarineStatus;
  if (s.error) statusBox.textContent = s.error;
  else if (s.passthrough) statusBox.textContent = 'this machine cannot sustain real-time isolation — audio passes through unprocessed. Closing other applications may help; reload the page to retry';
  else if (s.underruns) statusBox.textContent = `machine falling behind realtime (${s.underruns} underruns) — audio passes through unprocessed for the gaps; closing other tabs may help`;
  else if (s.stats) statusBox.textContent = `inference p50 ${s.stats.p50.toFixed(1)} ms — ${s.stats.runs} runs`;
  else if (s.workerReady) statusBox.textContent = 'isolation active in this tab';
});
