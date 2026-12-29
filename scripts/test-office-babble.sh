#!/usr/bin/env bash
# Office-babble validation: the realistic loud-office scenario. Multi-talker
# babble at controlled SNR against the enrolled target, same-pitch and
# low-pitch interferers measured separately — because extraction performance
# is pitch-distance dependent (docs/office-babble.md). This is a measurement
# harness: it reports the capability frontier and gates against regression
# below the currently measured floor, not against the product aspiration.
set -euo pipefail

work="${1:-validation-office-babble}"
mkdir -p "$work"

base_url="https://www.voiptroubleshooter.com/open_speech/american"
# 0010: enrolled target (female pitch, ~210 Hz). 0011: same-pitch interferer.
# 0030: low-pitch interferer. 0012/0015/0040: additional babble talkers.
for id in 0010 0011 0012 0015 0030 0040; do
  [ -f "$work/spk$id.wav" ] || curl -sL --max-time 60 -o "$work/spk$id.wav" "$base_url/OSR_us_000_${id}_8k.wav"
done

python3 - "$work" <<'PY'
import subprocess, sys
import numpy as np

work = sys.argv[1]

def load_16k(path):
    out = subprocess.run(
        ["ffmpeg", "-v", "error", "-i", path, "-f", "s16le", "-ac", "1", "-ar", "16000", "-"],
        capture_output=True, check=True,
    )
    return np.frombuffer(out.stdout, dtype=np.int16).astype(np.float32) / 32768.0

target_full = load_16k(f"{work}/spk0010.wav")
interferers = [load_16k(f"{work}/spk{i}.wav") for i in ["0011", "0012", "0015", "0040"]]
enroll = target_full[: 8 * 16000]
target = target_full[8 * 16000 :]
n = min(len(target), min(len(x) for x in interferers), 25 * 16000)
target = target[:n]

def scale_rms(x, rms):
    return x * (rms / (np.sqrt(np.mean(x * x)) + 1e-9))

target_s = scale_rms(target, 0.06)
rng = np.random.default_rng(11)

def make_babble(count):
    babble = np.zeros(n, dtype=np.float32)
    for idx in range(count):
        shift = int(rng.integers(0, 16000))
        piece = np.roll(interferers[idx][:n], shift)
        babble += scale_rms(piece, 1.0)
    return babble

# Babble at 0 dB SNR — surrounding conversation as loud as your own voice,
# the loud-office worst case the product is aimed at.
babble = scale_rms(make_babble(4), 0.06)
mixture = np.clip(target_s + babble, -1, 1)

# Interferer-alone probes: same-pitch (0011) and low-pitch (0030) at fixed
# level. Attenuation of each through the pipeline measures the extraction
# boundary independent of mixture complexity.
for probe, spk in [("interferer_same_pitch", "0011"), ("interferer_low_pitch", "0030")]:
    x = load_16k(f"{work}/spk{spk}.wav")[:n]
    scaled = scale_rms(x, 0.06)
    pcm = (np.clip(scaled, -1, 1) * 32767).astype(np.int16).tobytes()
    subprocess.run(
        ["ffmpeg", "-y", "-v", "error", "-f", "s16le", "-ar", "16000", "-ac", "1",
         "-i", "-", "-c:a", "pcm_s16le", f"{work}/{probe}.wav"],
        input=pcm, check=True,
    )

def save(path, x):
    pcm = (np.clip(x, -1, 1) * 32767).astype(np.int16).tobytes()
    subprocess.run(
        ["ffmpeg", "-y", "-v", "error", "-f", "s16le", "-ar", "16000", "-ac", "1",
         "-i", "-", "-c:a", "pcm_s16le", path],
        input=pcm, check=True,
    )

save(f"{work}/target_enroll.wav", enroll)
save(f"{work}/target_only.wav", target_s)
save(f"{work}/interferer_only.wav", babble)
save(f"{work}/input_mixture.wav", mixture)
print(f"office-babble fixtures ready: {n / 16000:.1f}s")
PY

cargo build --release -q -p submarine-bench

for f in input_mixture target_only interferer_only interferer_same_pitch interferer_low_pitch; do
  ./target/release/submarine-bench "$work/$f.wav" "$work/target_enroll.wav" "$work/enh_$f.wav" 40 >/dev/null
done

python3 scripts/check-office-babble.py \
  --work "$work" \
  --json-out "$work/report.json"
cat "$work/report.json"
