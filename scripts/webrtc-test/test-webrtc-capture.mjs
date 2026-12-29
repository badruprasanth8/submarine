// Records audio from the browser's default microphone through getUserMedia
// and MediaRecorder, then uploads the WebM blob back to this script's HTTP
// server. Used to validate that real WebRTC consumers (the same capture path
// Zoom/Teams browsers use) can consume the Submarine virtual microphone.
import http from "node:http";
import fs from "node:fs";
import { launch } from "puppeteer-core";

const durationMs = Number(process.argv[2] || 8000);
const outputPath = process.argv[3] || "webrtc_capture.webm";
const readyFile = process.argv[4] || null;
const port = 18743;

import { randomBytes } from "node:crypto";
const uploadToken = randomBytes(16).toString("hex");

const page = `<!doctype html>
<html><body><script>
(async () => {
  const constraints = {
    audio: { echoCancellation: false, noiseSuppression: false, autoGainControl: false },
  };
  let stream = await navigator.mediaDevices.getUserMedia(constraints);
  const devices = await navigator.mediaDevices.enumerateDevices();
  const inputs = devices.filter((device) => device.kind === "audioinput")
    .map((device) => ({ label: device.label, deviceId: device.deviceId }));
  const preferred = devices.find((device) =>
    device.kind === "audioinput" && /submarine|clearvoice/i.test(device.label));
  if (preferred) {
    stream.getTracks().forEach((track) => track.stop());
    stream = await navigator.mediaDevices.getUserMedia({
      audio: { ...constraints.audio, deviceId: { exact: preferred.deviceId } },
    });
  }
  const track = stream.getAudioTracks()[0];
  await fetch("/diag", {
    method: "POST",
    body: JSON.stringify({
      inputs,
      selected: track.label,
      settings: track.getSettings(),
      preferred: preferred ? preferred.label : null,
    }),
  });
  const recorder = new MediaRecorder(stream);
  const chunks = [];
  recorder.ondataavailable = (event) => chunks.push(event.data);
  recorder.onstop = async () => {
    const blob = new Blob(chunks, { type: recorder.mimeType });
    await fetch("/upload?token=${uploadToken}", { method: "POST", body: blob });
    document.title = "done";
  };
  recorder.start();
  setTimeout(() => recorder.stop(), ${durationMs});
})().catch((error) => {
  fetch("/error?message=" + encodeURIComponent(String(error)));
  document.title = "error";
});
</script></body></html>`;

let resolveUpload;
const uploaded = new Promise((resolve) => {
  resolveUpload = resolve;
});

const server = http.createServer((request, response) => {
  if (request.url === "/") {
    response.writeHead(200, { "content-type": "text/html" });
    response.end(page);
    return;
  }
  if (request.url === `/upload?token=${uploadToken}`) {
    const chunks = [];
    request.on("data", (chunk) => chunks.push(chunk));
    request.on("end", () => {
      fs.writeFileSync(outputPath, Buffer.concat(chunks));
      response.end("ok");
      resolveUpload(true);
    });
    return;
  }
  if (request.url === "/diag") {
    const chunks = [];
    request.on("data", (chunk) => chunks.push(chunk));
    request.on("end", () => {
      console.log("browser device diagnostics:", Buffer.concat(chunks).toString());
      if (readyFile) fs.writeFileSync(readyFile, "ready");
      response.end("ok");
    });
    return;
  }
  if (request.url?.startsWith("/error")) {
    console.error("browser capture error:", request.url);
    response.end("error");
    resolveUpload(false);
    return;
  }
  response.writeHead(404);
  response.end();
});

await new Promise((resolve) => server.listen(port, "127.0.0.1", resolve));

import { execSync } from "node:child_process";

function findChrome() {
  if (process.env.CHROME_PATH) return process.env.CHROME_PATH;
  for (const name of ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser"]) {
    try {
      const found = execSync(`command -v ${name}`, { encoding: "utf8" }).trim();
      if (found) return found;
    } catch {}
  }
  return "/usr/bin/google-chrome";
}
const executablePath = findChrome();
const browser = await launch({
  executablePath,
  headless: "new",
  dumpio: process.env.WEBRTC_DEBUG === "1",
  args: [
    "--no-sandbox",
    "--use-fake-ui-for-media-stream",
    "--autoplay-policy=no-user-gesture-required",
    "--enable-logging=stderr",
  ],
});

const timeout = setTimeout(() => {
  console.error("timed out waiting for browser upload");
  process.exit(1);
}, durationMs + 30000);

try {
  const tab = await browser.newPage();
  await tab.goto(`http://localhost:${port}/`);
  const ok = await uploaded;
  if (!ok) process.exit(1);
} finally {
  clearTimeout(timeout);
  await browser.close();
  server.close();
}

const size = fs.statSync(outputPath).size;
console.log(`webrtc capture saved: ${outputPath} (${size} bytes)`);
if (size < 1000) {
  console.error("capture is suspiciously small");
  process.exit(1);
}
