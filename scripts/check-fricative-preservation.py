#!/usr/bin/env python3
"""Fricative-preservation measurement: does the isolation chain keep the
3-7.5 kHz consonant band proportional to the voice band?

Rationale: 's'/'sh' clipping is the most complained-about quality failure
of aggressive suppression (docs/market-analysis.md). The synthetic
fixtures are blind to it — zero energy above 3 kHz — so this measures
with real LibriSpeech speech (CC BY 4.0, see reference/ATTRIBUTION.md).

Usage: check-fricative-preservation.py <input.wav> <isolated.wav>
Prints the relative preservation ratio; exits 1 below the gate.
The gate is 0.85: the chain measured 0.94 with the postfilter engaged
(2026-12-30), so a regression that starts eating consonants fails.
"""
import subprocess
import sys

import numpy as np

GATE = 0.85


def read_audio(path, tag):
    tmp = f"/tmp/_fric_{tag}.raw"
    subprocess.run(
        [
            "ffmpeg", "-y", "-loglevel", "error", "-i", path,
            "-acodec", "pcm_s16le", "-ac", "1", "-ar", "16000",
            "-f", "s16le", tmp,
        ],
        check=True,
    )
    return np.fromfile(tmp, dtype=np.int16).astype(np.float32) / 32768.0


def main():
    inp = read_audio(sys.argv[1], "in")
    out = read_audio(sys.argv[2], "out")
    n = min(len(inp), len(out))
    inp, out = inp[:n], out[:n]
    fl, hop = 512, 256
    freqs = np.fft.rfftfreq(fl, 1 / 16000)
    band = (freqs >= 3000) & (freqs <= 7500)
    voice = (freqs >= 300) & (freqs < 3000)
    hi_in = hi_out = lo_in = lo_out = 0.0
    for i in range(0, n - fl, hop):
        ei = np.abs(np.fft.rfft(inp[i : i + fl] * np.hanning(fl))) ** 2
        eo = np.abs(np.fft.rfft(out[i : i + fl] * np.hanning(fl))) ** 2
        hi_in += ei[band].sum()
        hi_out += eo[band].sum()
        lo_in += ei[voice].sum()
        lo_out += eo[voice].sum()
    if hi_in == 0 or lo_in == 0:
        print("input has no measurable band energy — is this real speech?")
        return 1
    hi_preservation = hi_out / hi_in
    lo_preservation = lo_out / lo_in
    relative = hi_preservation / lo_preservation
    print(f"fricative band preservation {100*hi_preservation:.1f}%")
    print(f"voice band preservation {100*lo_preservation:.1f}%")
    print(f"relative fricative preservation {relative:.3f} (gate {GATE})")
    if relative < GATE:
        print("FAIL: consonants are being eaten — 's'/'sh' will clip")
        return 1
    print("PASS")
    return 0


if __name__ == "__main__":
    sys.exit(main())
