#!/usr/bin/env bash
# Validates that passthrough (group-no-filter) mode actually suppresses
# stationary noise: feeds noise-only audio through the live virtual microphone
# and compares output level before the spectral suppressor has converged
# against output after convergence. The comparison is output-vs-output inside
# one run, so it is independent of input scaling, gain staging, and capture
# volume.
set -euo pipefail

seconds="${1:-16}"

cargo build --release -q -p submarine-live
./scripts/setup-linux-virtual-mic.sh >/dev/null
rm -f denoise_test.log denoise_capture.raw denoise_noise.wav

python3 - <<'PY'
import math
import random
import struct
import wave

random.seed(42)
rate = 16_000
seconds = 12
rms_target = 0.05
frames = bytearray()
for _ in range(rate * seconds):
    value = random.uniform(-1.0, 1.0) * rms_target * math.sqrt(3.0)
    frames += struct.pack("<h", int(max(-1.0, min(1.0, value)) * 32767))
with wave.open("denoise_noise.wav", "wb") as wav:
    wav.setnchannels(1)
    wav.setsampwidth(2)
    wav.setframerate(rate)
    wav.writeframes(bytes(frames))
PY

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

timeout "$((seconds + 2))s" parec --raw --format=s16le --rate=48000 --channels=1 \
  -d clearvoice_microphone >/dev/null 2>/dev/null &
clock_consumer_pid=$!

./target/release/submarine-live passthrough "$seconds" \
  fake_mic_feed.monitor clearvoice_feed >denoise_test.log 2>&1 &
live_pid=$!
PULSE_SINK=fake_mic_feed paplay "$silence_wav" >/dev/null 2>&1 &
silence_pid=$!

sleep 2
if ! ps -o stat= -p "$live_pid" >/dev/null 2>&1; then
  cat denoise_test.log >&2
  echo "submarine-live exited before capture started" >&2
  exit 1
fi

record_seconds=$((seconds - 2))
timeout "${record_seconds}s" parec --raw --format=s16le --rate=48000 --channels=1 \
  -d clearvoice_microphone >denoise_capture.raw 2>/dev/null &
record_pid=$!

sleep 1
playback_status=0
PULSE_SINK=fake_mic_feed timeout 15s paplay denoise_noise.wav >/dev/null 2>&1 || playback_status=$?
wait "$record_pid" || true
live_status=0
wait "$live_pid" || live_status=$?
kill "$clock_consumer_pid" "$silence_pid" 2>/dev/null || true
wait "$clock_consumer_pid" 2>/dev/null || true
wait "$silence_pid" 2>/dev/null || true
if ((live_status != 0)); then
  cat denoise_test.log >&2
  echo "submarine-live failed with status $live_status" >&2
  exit "$live_status"
fi
if ((playback_status != 0)); then
  echo "noise playback failed or was truncated (status $playback_status); a partial feed would let silence fake suppression depth" >&2
  exit 1
fi
if [[ ! -s denoise_capture.raw ]]; then
  echo "denoise validation produced no captured audio" >&2
  exit 1
fi

python3 - denoise_capture.raw <<'PY'
import sys

import numpy as np

samples = np.fromfile(sys.argv[1], dtype=np.int16).astype(np.float32) / 32768.0
rate = 48_000
width = rate // 100  # 10 ms blocks
count = len(samples) // width
if count < 100:
    print("capture too short for denoise validation")
    raise SystemExit(1)
blocks = samples[: count * width].reshape(count, width)
envelope = np.sqrt(np.mean(blocks * blocks, axis=1))

peak = float(envelope.max())
threshold = max(0.0005, peak * 0.2)
active = (envelope > threshold).astype(np.int32)
sustained = np.convolve(active, np.ones(5, dtype=np.int32), mode="valid")
starts = np.flatnonzero(sustained >= 5)
if len(starts) == 0:
    print("no noise onset found in capture — the virtual microphone heard nothing")
    raise SystemExit(1)
onset_block = int(starts[0])

def window_db(start_block, length_blocks):
    end = start_block + length_blocks
    if end > len(envelope):
        return None
    segment = envelope[start_block:end]
    rms = float(np.sqrt(np.mean(segment * segment)))
    if rms <= 0:
        return None
    return 20.0 * np.log10(rms)

# Early window: right after onset, before the minima statistics converge.
# Late window: the final seconds of the noise feed itself, when suppression
# is adapted — anchored to the known noise length, not the capture end, so
# post-noise silence cannot fake suppression depth.
noise_seconds = 12
noise_end = onset_block + noise_seconds * 100
early = window_db(onset_block + 30, 100)
late = window_db(noise_end - 160, 140)
if early is None or late is None:
    print("capture windows do not cover the noise playback")
    raise SystemExit(1)
reduction = early - late
print(
    "denoise_early_dbfs={:.1f} denoise_late_dbfs={:.1f} converged_noise_reduction_db={:.1f}".format(
        early, late, reduction
    )
)
if reduction < 4.0:
    print(
        "FAIL: converged noise reduction {:.1f} dB is below the 4 dB gate — "
        "passthrough is not suppressing stationary noise".format(reduction)
    )
    raise SystemExit(1)
print("denoise validation passed")
PY
