#!/usr/bin/env bash
set -euo pipefail

enrollment="${1:-target_enroll.wav}"
input_wav="${2:-test_5s.wav}"
seconds="${3:-12}"

if [[ -z "${ORT_DYLIB_PATH:-}" ]]; then
  echo "Set ORT_DYLIB_PATH to the ONNX Runtime shared library first" >&2
  exit 2
fi

cargo build --release -q -p submarine-live
./scripts/setup-linux-virtual-mic.sh >/dev/null
rm -f live_test.log live_capture.raw live_capture.wav

MODEL_DIR="${MODEL_DIR:-models/x7-longcall}" \
CHUNK_FILE="${CHUNK_FILE:-chunk_q8_mlp.ort}" \
VOXLOCK_THREADS="${VOXLOCK_THREADS:-1}" \
FRAME_MS="${FRAME_MS:-20}" \
PREFILL_MS="${PREFILL_MS:-40}" \
./target/release/submarine-live "$enrollment" "$seconds" fake_mic_feed.monitor clearvoice_feed \
  >live_test.log 2>&1 &
live_pid=$!

sleep 2
process_running() {
  local pid="$1"
  local state
  state="$(ps -o stat= -p "$pid" 2>/dev/null || true)"
  [[ -n "$state" && "$state" != Z* ]]
}
if ! process_running "$live_pid"; then
  live_status=0
  wait "$live_pid" || live_status=$?
  cat live_test.log >&2
  echo "submarine-live exited before capture started (status $live_status)" >&2
  exit 1
fi

record_seconds=$((seconds > 2 ? seconds - 2 : seconds))
timeout "${record_seconds}s" parec --raw --format=s16le --rate=48000 --channels=1 \
  -d clearvoice_microphone >live_capture.raw 2>/dev/null &
record_pid=$!

sleep 1
PULSE_SINK=fake_mic_feed paplay "$input_wav" >/dev/null 2>&1 || true
wait "$record_pid" || true
live_status=0
wait "$live_pid" || live_status=$?
if ((live_status != 0)); then
  cat live_test.log >&2
  echo "submarine-live failed with status $live_status" >&2
  exit "$live_status"
fi
if [[ ! -s live_capture.raw ]]; then
  echo "smoke test produced no captured audio" >&2
  exit 1
fi

if command -v ffmpeg >/dev/null 2>&1; then
  ffmpeg -hide_banner -loglevel error -f s16le -ar 48000 -ac 1 -i live_capture.raw \
    -ar 16000 -ac 1 -c:a pcm_f32le live_capture.wav -y
fi

tail -n 8 live_test.log
echo "Wrote live_capture.raw and, when ffmpeg is available, live_capture.wav"
