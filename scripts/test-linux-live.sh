#!/usr/bin/env bash
set -euo pipefail

enrollment="${1:-target_enroll.wav}"
input_wav="${2:-test_5s.wav}"
seconds="${3:-12}"

timing="$(python3 - "$input_wav" <<'PY'
import math
import subprocess
import sys
import wave

path = sys.argv[1]
duration = 0.0
try:
    output = subprocess.check_output(
        [
            "ffprobe",
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
            path,
        ],
        text=True,
    ).strip()
    duration = float(output)
except Exception:
    try:
        with wave.open(path, "rb") as wav:
            duration = wav.getnframes() / wav.getframerate()
    except Exception:
        duration = 0.0

if duration > 0:
    input_seconds = math.ceil(duration)
    print(input_seconds, input_seconds + 3, input_seconds + 4)
else:
    print(0, 0, 0)
PY
)"
read -r input_seconds measured_record_seconds minimum_run_seconds <<<"$timing"
if ((input_seconds > 0)); then
  if ((seconds < minimum_run_seconds)); then
    seconds="$minimum_run_seconds"
  fi
  record_seconds="$measured_record_seconds"
else
  record_seconds="$seconds"
fi

if [[ -z "${ORT_DYLIB_PATH:-}" ]]; then
  echo "Set ORT_DYLIB_PATH to the ONNX Runtime shared library first" >&2
  exit 2
fi

cargo build --release -q -p submarine-live
./scripts/setup-linux-virtual-mic.sh >/dev/null
rm -f live_test.log live_capture.raw live_capture.wav
silence_wav="$(mktemp --suffix=.wav)"
trap 'rm -f "$silence_wav"' EXIT
python3 - "$seconds" "$silence_wav" <<'PY'
import sys
import wave

seconds = int(sys.argv[1]) + 2
with wave.open(sys.argv[2], "wb") as wav:
    wav.setnchannels(1)
    wav.setsampwidth(2)
    wav.setframerate(16_000)
    wav.writeframes(b"\0\0" * 16_000 * seconds)
PY

env_args=()
for variable in MODEL_DIR CHUNK_FILE VOXLOCK_THREADS FRAME_MS PREFILL_MS INPUT_BUFFER_MS OUTPUT_BUFFER_MS; do
  if [[ -n "${!variable:-}" ]]; then
    env_args+=("$variable=${!variable}")
  fi
done
env "${env_args[@]}" ./target/release/submarine-live "$enrollment" "$seconds" \
  fake_mic_feed.monitor clearvoice_feed >live_test.log 2>&1 &
live_pid=$!
PULSE_SINK=fake_mic_feed paplay "$silence_wav" >/dev/null 2>&1 &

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
