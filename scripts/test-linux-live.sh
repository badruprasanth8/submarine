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
backend="${LINUX_AUDIO_BACKEND:-pulse}"
case "$backend" in
  pulse) ./scripts/setup-linux-virtual-mic.sh >/dev/null ;;
  pipewire) ./scripts/setup-pipewire-virtual-mic.sh >/dev/null ;;
  *)
    echo "LINUX_AUDIO_BACKEND must be pulse or pipewire, not '$backend'" >&2
    exit 2
    ;;
esac
rm -f live_test.log live_capture.raw live_capture.wav
silence_wav="$(mktemp --suffix=.wav)"
input_raw="$(mktemp)"
trap 'rm -f "$silence_wav" "$input_raw"' EXIT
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

if command -v ffmpeg >/dev/null 2>&1; then
  ffmpeg -hide_banner -loglevel error -i "$input_wav" -f s16le -ar 16000 -ac 1 "$input_raw" -y || true
fi

env_args=()
for variable in MODEL_DIR CHUNK_FILE VOXLOCK_THREADS FRAME_MS PREFILL_MS INPUT_BUFFER_MS OUTPUT_BUFFER_MS SUBMARINE_PROFILE; do
  if [[ -n "${!variable:-}" ]]; then
    env_args+=("$variable=${!variable}")
  fi
done
timeout "$((seconds + 2))s" parec --raw --format=s16le --rate=48000 --channels=1 \
  -d clearvoice_microphone >/dev/null 2>/dev/null &
clock_consumer_pid=$!

env "${env_args[@]}" ./target/release/submarine-live "$enrollment" "$seconds" \
  fake_mic_feed.monitor clearvoice_feed >live_test.log 2>&1 &
live_pid=$!
PULSE_SINK=fake_mic_feed paplay "$silence_wav" >/dev/null 2>&1 &
silence_pid=$!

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
input_play_timeout=$((input_seconds + 3))
if ((input_play_timeout < 5)); then
  input_play_timeout=5
fi
playback_status=0
PULSE_SINK=fake_mic_feed timeout "${input_play_timeout}s" paplay "$input_wav" >/dev/null 2>&1 || playback_status=$?
wait "$record_pid" || true
live_status=0
wait "$live_pid" || live_status=$?
kill "$clock_consumer_pid" "$silence_pid" 2>/dev/null || true
wait "$clock_consumer_pid" 2>/dev/null || true
wait "$silence_pid" 2>/dev/null || true
if ((live_status != 0)); then
  cat live_test.log >&2
  echo "submarine-live failed with status $live_status" >&2
  exit "$live_status"
fi
if ((playback_status != 0)); then
  echo "input playback failed or was truncated before completion (status $playback_status); refusing to pass a partial-input validation run" >&2
  exit 1
fi
if [[ ! -s live_capture.raw ]]; then
  echo "smoke test produced no captured audio" >&2
  exit 1
fi

python3 - "$input_raw" live_capture.raw <<'PY' || true
import os
import sys

try:
    import numpy as np
except Exception:
    print("latency estimate skipped: numpy is not available")
    raise SystemExit

def envelope(path, rate):
    if os.path.getsize(path) == 0:
        return None
    samples = np.fromfile(path, dtype=np.int16)
    width = max(1, rate // 100)
    count = len(samples) // width
    if count == 0:
        return None
    blocks = samples[: count * width].reshape(count, width).astype(np.float32) / 32768.0
    return np.sqrt(np.mean(blocks * blocks, axis=1))

def envelope_onset(path, rate):
    energy = envelope(path, rate)
    if energy is None:
        return None
    peak = float(energy.max())
    if peak <= 0:
        return None
    threshold = max(0.0005, peak * 0.2)
    active = (energy > threshold).astype(np.int32)
    sustained = np.convolve(active, np.ones(5, dtype=np.int32), mode="valid")
    starts = np.flatnonzero(sustained >= 5)
    if len(starts) == 0:
        return None
    return float(starts[0] / 100)

def envelope_latency(input_path, capture_path):
    source = envelope(input_path, 16_000)
    capture = envelope(capture_path, 48_000)
    if source is None or capture is None or len(source) < 20:
        return None
    playback_start = 100
    best = None
    for lag in range(101):
        start = playback_start + lag
        count = min(len(source), len(capture) - start)
        if count < 20:
            continue
        first = source[:count]
        second = capture[start : start + count]
        first = first - first.mean()
        second = second - second.mean()
        scale = first.std() * second.std()
        if scale <= 0:
            continue
        score = float(np.dot(first, second) / (count * scale))
        if best is None or score > best[1]:
            best = (lag, score)
    if best is None:
        return None
    return best[0] * 10, best[1]

input_onset = envelope_onset(sys.argv[1], 16_000)
capture_onset = envelope_onset(sys.argv[2], 48_000)
if input_onset is not None and capture_onset is not None:
    latency_ms = (capture_onset - 1.0 - input_onset) * 1000.0
    print(
        "latency_estimate_ms={:.0f} input_onset_s={:.3f} capture_onset_s={:.3f}".format(
            latency_ms, input_onset, capture_onset
        )
    )
else:
    print("latency estimate unavailable: no clear input or output onset")
correlation = envelope_latency(sys.argv[1], sys.argv[2])
if correlation is not None:
    print("latency_xcorr_ms={:.0f} envelope_score={:.3f}".format(*correlation))
PY

if command -v ffmpeg >/dev/null 2>&1; then
  ffmpeg -hide_banner -loglevel error -f s16le -ar 48000 -ac 1 -i live_capture.raw \
    -ar 16000 -ac 1 -c:a pcm_f32le live_capture.wav -y
fi

tail -n 8 live_test.log
echo "Wrote live_capture.raw and, when ffmpeg is available, live_capture.wav"
