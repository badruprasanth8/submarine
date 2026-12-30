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
  else if (s.stats) statusBox.textContent = `inference p50 ${s.stats.p50.toFixed(1)} ms — ${s.stats.runs} runs`;
  else if (s.workerReady) statusBox.textContent = 'isolation active in this tab';
});
