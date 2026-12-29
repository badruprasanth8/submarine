#!/usr/bin/env bash
# Validates a packaged release archive the way a user experiences it:
# extract, run the bundled engine with the bundled runtime and models —
# no ORT_DYLIB_PATH, no MODEL_DIR, no repo checkout involved. This is the
# regression net for the class of bug where the archive built fine but the
# bundled runtime could not load the model (invisible until someone
# actually ran the artifact).
#
# Usage: ./scripts/test-release-archive.sh <archive.tar.gz>
set -euo pipefail

archive="${1:?usage: test-release-archive.sh <archive.tar.gz>}"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
tar xzf "$archive" -C "$work"

# The environment must look like a user's machine: no developer overrides.
unset ORT_DYLIB_PATH MODEL_DIR CHUNK_FILE || true

./scripts/setup-linux-virtual-mic.sh >/dev/null

# Synthetic enrollment tone: 4 s of voiced-like signal, enough for the
# engine's 3 s minimum.
python3 - "$work/enroll.wav" <<'PY'
import math
import struct
import sys
import wave

rate = 16_000
frames = bytearray()
for index in range(rate * 4):
    t = index / rate
    value = 0.25 * math.sin(2 * math.pi * 140 * t) + 0.1 * math.sin(2 * math.pi * 280 * t)
    frames += struct.pack("<h", int(value * 32767))
with wave.open(sys.argv[1], "wb") as wav:
    wav.setnchannels(1)
    wav.setsampwidth(2)
    wav.setframerate(rate)
    wav.writeframes(bytes(frames))
PY

# Run from inside the extraction directory: the engine's last-resort model
# path is the relative "models/x7-longcall", so running from a developer
# checkout would silently use the checkout's models and mask an archive
# that is missing its bundled weights.
set +e
(
  cd "$work"
  timeout 15s ./submarine-live enroll.wav 8 \
    fake_mic_feed.monitor clearvoice_feed >engine.log 2>&1
)
status=$?
set -e
# timeout(1) returns 124 when it has to kill a still-running engine — the
# engine finishing its 8 s run and exiting normally returns 0. Anything
# else (missing library, model load failure, panic) surfaces here.
if ((status != 0 && status != 124)); then
  cat "$work/engine.log" >&2
  echo "packaged engine failed with status $status" >&2
  exit 1
fi
grep -vE 'ALSA|Jack|jack|Cannot connect' "$work/engine.log" | tail -12 || true

inference_runs="$(grep -oP 'inference_runs=\K[0-9]+' "$work/engine.log" | tail -1 || echo 0)"
if [[ -z "$inference_runs" || "$inference_runs" -lt 10 ]]; then
  echo "FAIL: packaged engine completed fewer than 10 inference runs — the bundled runtime is not loading the model" >&2
  exit 1
fi
if ! grep -q 'device_state=active' "$work/engine.log"; then
  echo "FAIL: packaged engine never reached device_state=active" >&2
  exit 1
fi
echo "release archive validation passed (inference_runs=$inference_runs)"
