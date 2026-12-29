#!/usr/bin/env bash
# End-to-end browser validation: plays the input mixture through the test
# pipeline (fake_mic_feed -> submarine-live -> clearvoice_microphone) while a
# headless Chrome page captures the virtual microphone with getUserMedia, the
# same capture path browser-based Zoom/Teams use.
set -euo pipefail

enrollment="${1:-target_enroll.wav}"
input_wav="${2:-input_mixture.wav}"
seconds="${3:-12}"
output_webm="${4:-webrtc_capture.webm}"

if [[ -z "${ORT_DYLIB_PATH:-}" ]]; then
  echo "Set ORT_DYLIB_PATH to the ONNX Runtime shared library first" >&2
  exit 2
fi

input_seconds="$(ffprobe -v error -show_entries format=duration \
  -of default=noprint_wrappers=1:nokey=1 "$input_wav" | cut -d. -f1)"
record_ms=$(( (input_seconds + 3) * 1000 ))

cargo build --release -q -p submarine-live
./scripts/setup-linux-virtual-mic.sh >/dev/null
previous_default_source="$(pactl get-default-source 2>/dev/null || true)"
pactl set-default-source clearvoice_microphone

silence_wav="$(mktemp --suffix=.wav)"
restore_default_source() {
  rm -f "$silence_wav"
  if [[ -n "$previous_default_source" ]] && \
     pactl list short sources 2>/dev/null | grep -q "$previous_default_source"; then
    pactl set-default-source "$previous_default_source" 2>/dev/null || true
  fi
}
trap restore_default_source EXIT
python3 - "$seconds" "$silence_wav" <<'PY'
import sys
import wave

seconds = int(sys.argv[1]) + 34
with wave.open(sys.argv[2], "wb") as wav:
    wav.setnchannels(1)
    wav.setsampwidth(2)
    wav.setframerate(16_000)
    wav.writeframes(b"\0\0" * 16_000 * seconds)
PY

env_args=()
for variable in MODEL_DIR CHUNK_FILE VOXLOCK_THREADS FRAME_MS PREFILL_MS INPUT_BUFFER_MS OUTPUT_BUFFER_MS SUBMARINE_PROFILE; do
  if [[ -n "${!variable:-}" ]]; then
    env_args+=("$variable=${!variable}")
  fi
done

timeout "$((seconds + 34))s" parec --raw --format=s16le --rate=48000 --channels=1 \
  -d clearvoice_microphone >/dev/null 2>/dev/null &
clock_consumer_pid=$!

env "${env_args[@]}" ./target/release/submarine-live "$enrollment" "$((seconds + 30))" \
  fake_mic_feed.monitor clearvoice_feed >webrtc_live_test.log 2>&1 &
live_pid=$!
PULSE_SINK=fake_mic_feed paplay "$silence_wav" >/dev/null 2>&1 &
silence_pid=$!

sleep 2
ready_file="$(mktemp)"
node scripts/webrtc-test/test-webrtc-capture.mjs "$record_ms" "$output_webm" "$ready_file" &
browser_pid=$!

# Browser startup latency varies widely (about 2 s locally, 12+ s in CI), so
# playback must wait until the browser stream is actually open instead of
# running on a fixed schedule.
ready=0
for _ in $(seq 1 80); do
  if grep -q ready "$ready_file" 2>/dev/null; then
    ready=1
    break
  fi
  sleep 0.5
done
rm -f "$ready_file"
if ((ready == 0)); then
  echo "browser capture never became ready" >&2
  kill "$browser_pid" 2>/dev/null || true
  exit 1
fi

playback_status=0
PULSE_SINK=fake_mic_feed timeout "$((input_seconds + 3))s" paplay "$input_wav" >/dev/null 2>&1 || playback_status=$?

browser_status=0
wait "$browser_pid" || browser_status=$?
if kill -0 "$live_pid" 2>/dev/null; then
  kill "$live_pid" 2>/dev/null || true
fi
live_status=0
wait "$live_pid" || live_status=$?
if ((live_status == 143 || live_status == 130)); then
  live_status=0
fi
kill "$clock_consumer_pid" "$silence_pid" 2>/dev/null || true
wait "$clock_consumer_pid" 2>/dev/null || true
wait "$silence_pid" 2>/dev/null || true

if ((live_status != 0)); then
  cat webrtc_live_test.log >&2
  echo "submarine-live failed with status $live_status" >&2
  exit "$live_status"
fi
if ((playback_status != 0)); then
  echo "input playback failed or was truncated (status $playback_status)" >&2
  exit 1
fi
if ((browser_status != 0)); then
  echo "browser WebRTC capture failed (status $browser_status)" >&2
  exit 1
fi
if [[ ! -s "$output_webm" ]]; then
  echo "browser produced no recording" >&2
  exit 1
fi

echo "WebRTC end-to-end capture completed"
