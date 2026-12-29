#!/usr/bin/env python3
"""Generate deterministic synthetic fixtures for end-to-end pipeline validation.

These fixtures are intentionally speech-like rather than natural speech. They are
suitable for validating device routing, streaming inference, latency, drops, and
artifact generation in CI, but not for judging production voice quality.
"""

import argparse
import wave
from pathlib import Path

import numpy as np

SAMPLE_RATE = 16_000


def synthetic_voice(duration: float, pitch: float, formant_shift: float, seed: int) -> np.ndarray:
    rng = np.random.default_rng(seed)
    t = np.arange(int(SAMPLE_RATE * duration)) / SAMPLE_RATE
    output = np.zeros_like(t)

    for start in np.arange(0.1, duration - 0.35, 0.55):
        length = 0.28 + 0.12 * rng.random()
        active = (t >= start) & (t < start + length)
        tt = t[active] - start
        local_pitch = pitch * (1.0 + 0.04 * np.sin(2.0 * np.pi * 3.0 * tt) + 0.03 * rng.standard_normal())
        phase = 2.0 * np.pi * np.cumsum(local_pitch) / SAMPLE_RATE
        signal = np.zeros_like(tt)
        for harmonic in range(1, 18):
            frequency = harmonic * pitch
            formants = (
                np.exp(-0.5 * ((frequency - 700.0 * formant_shift) / 250.0) ** 2)
                + 0.7 * np.exp(-0.5 * ((frequency - 1200.0 * formant_shift) / 350.0) ** 2)
                + 0.45 * np.exp(-0.5 * ((frequency - 2500.0 * formant_shift) / 500.0) ** 2)
            )
            signal += (formants / harmonic) * np.sin(harmonic * phase + 0.2 * rng.random())
        envelope = np.sin(np.pi * tt / length) ** 1.5
        output[active] += signal * envelope

    return output / (np.max(np.abs(output)) + 1e-9) * 0.5


def write_wav(path: Path, samples: np.ndarray) -> None:
    pcm = (np.clip(samples, -1.0, 1.0) * 32767.0).astype("<i2")
    with wave.open(str(path), "wb") as wav:
        wav.setnchannels(1)
        wav.setsampwidth(2)
        wav.setframerate(SAMPLE_RATE)
        wav.writeframes(pcm.tobytes())


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("output_dir", nargs="?", default="validation-audio")
    args = parser.parse_args()
    output_dir = Path(args.output_dir)
    output_dir.mkdir(parents=True, exist_ok=True)

    enrollment = synthetic_voice(10.0, 125.0, 1.0, 1)
    target = synthetic_voice(5.0, 125.0, 1.0, 2)
    interferer = synthetic_voice(5.0, 210.0, 1.35, 3) * 0.35
    rng = np.random.default_rng(4)
    noise = rng.standard_normal(len(target)) * 0.015
    mixture = target + interferer + noise

    fixtures = {
        "target_enroll.wav": enrollment,
        "target_only.wav": target,
        "interferer_only.wav": interferer,
        "noise_only.wav": noise,
        "silence.wav": np.zeros_like(target),
        "input_mixture.wav": mixture,
    }
    for name, samples in fixtures.items():
        write_wav(output_dir / name, samples)

    print(f"wrote {len(fixtures)} deterministic validation fixtures to {output_dir}")


if __name__ == "__main__":
    main()
