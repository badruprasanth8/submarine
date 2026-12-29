#!/usr/bin/env python3
"""Validates a browser WebRTC capture against the input mixture.

The browser recording is lossy (Opus) and includes pipeline startup silence,
so this checks duration, non-silence, and envelope correlation with the input
rather than sample-accurate equality. It proves a real WebRTC consumer heard
the processed virtual-microphone audio.
"""

import argparse
import json
import subprocess
import sys
import tempfile

import numpy as np


def load_wav(path):
    import wave

    with wave.open(path, "rb") as wav:
        rate = wav.getframerate()
        frames = wav.readframes(wav.getnframes())
    samples = np.frombuffer(frames, dtype=np.int16).astype(np.float32) / 32768.0
    return samples, rate


def envelope(samples, rate):
    width = max(1, rate // 100)
    count = len(samples) // width
    if count == 0:
        return np.array([])
    blocks = samples[: count * width].reshape(count, width)
    return np.sqrt(np.mean(blocks * blocks, axis=1))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--webm", required=True)
    parser.add_argument("--input-wav", required=True)
    parser.add_argument("--json-out", required=True)
    parser.add_argument("--min-capture-s", type=float, default=5.0)
    parser.add_argument("--min-envelope-score", type=float, default=0.4)
    args = parser.parse_args()

    failures = []
    metrics = {}

    with tempfile.NamedTemporaryFile(suffix=".wav", delete=False) as decoded:
        decoded_path = decoded.name
    result = subprocess.run(
        [
            "ffmpeg", "-hide_banner", "-loglevel", "error", "-y",
            "-i", args.webm, "-ar", "16000", "-ac", "1", decoded_path,
        ],
        capture_output=True,
        text=True,
    )
    if result.returncode != 0:
        print(f"ffmpeg failed to decode browser capture: {result.stderr}", file=sys.stderr)
        sys.exit(1)

    capture, rate = load_wav(decoded_path)
    duration = len(capture) / rate
    metrics["capture_seconds"] = duration
    if duration < args.min_capture_s:
        failures.append(f"capture_seconds={duration:g} below {args.min_capture_s:g}")

    rms = float(np.sqrt(np.mean(capture * capture))) if len(capture) else 0.0
    metrics["capture_rms"] = rms
    if rms < 1e-4:
        failures.append(f"capture_rms={rms:g} is effectively silent")

    source, source_rate = load_wav(args.input_wav)
    source_env = envelope(source, source_rate)
    capture_env = envelope(capture, rate)
    best_score = 0.0
    best_lag_ms = None
    if len(source_env) > 20 and len(capture_env) > len(source_env):
        source_env = (source_env - source_env.mean()) / (source_env.std() + 1e-9)
        for lag in range(0, len(capture_env) - len(source_env)):
            window = capture_env[lag : lag + len(source_env)]
            if window.std() < 1e-9:
                continue
            window = (window - window.mean()) / (window.std() + 1e-9)
            score = float(np.mean(source_env * window))
            if score > best_score:
                best_score = score
                best_lag_ms = lag * 10
    metrics["envelope_score"] = best_score
    metrics["envelope_lag_ms"] = best_lag_ms
    if best_score < args.min_envelope_score:
        failures.append(
            f"envelope_score={best_score:g} below {args.min_envelope_score:g}: "
            "browser capture does not follow the input mixture"
        )

    metrics["failures"] = failures
    with open(args.json_out, "w") as handle:
        json.dump(metrics, handle, indent=2)
    print(json.dumps(metrics, indent=2))
    if failures:
        sys.exit(1)


if __name__ == "__main__":
    main()
