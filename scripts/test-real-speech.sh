#!/usr/bin/env bash
# Real-speech validation: downloads public-domain speech clips (Open Speech
# Repository), builds an equal-level competing-speaker mixture, and runs the
# offline quality gates. Complements the synthetic fixtures with real recorded
# voices, where SI-SDR improvement is perceptually meaningful.
set -euo pipefail

work="${1:-validation-real-speech}"
mkdir -p "$work"

female_url="https://www.voiptroubleshooter.com/open_speech/american/OSR_us_000_0010_8k.wav"
male_url="https://www.voiptroubleshooter.com/open_speech/american/OSR_us_000_0030_8k.wav"

[ -f "$work/female8k.wav" ] || curl -sL --max-time 60 -o "$work/female8k.wav" "$female_url"
[ -f "$work/male8k.wav" ] || curl -sL --max-time 60 -o "$work/male8k.wav" "$male_url"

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

female = load_16k(f"{work}/female8k.wav")
male = load_16k(f"{work}/male8k.wav")

enroll = female[: 8 * 16000]
target = female[8 * 16000 :]
n = min(len(target), len(male))
target, interferer = target[:n], male[:n]

def scale_rms(x, rms):
    current = np.sqrt(np.mean(x * x)) + 1e-9
    return x * (rms / current)

# RMS-matched so neither talker is favored: equal-level competition.
# 0.06 keeps speech peaks (~4-5x RMS) and their sum well below full scale,
# so neither the reference tracks nor the mixture clip.
target_s = scale_rms(target, 0.06)
inter_s = scale_rms(interferer, 0.06)
rng = np.random.default_rng(7)
noise = rng.normal(0, 0.02, n).astype(np.float32)
mixture = np.clip(target_s + inter_s + noise, -1, 1)

def save(path, x):
    pcm = (np.clip(x, -1, 1) * 32767).astype(np.int16).tobytes()
    subprocess.run(
        ["ffmpeg", "-y", "-v", "error", "-f", "s16le", "-ar", "16000", "-ac", "1",
         "-i", "-", "-c:a", "pcm_s16le", path],
        input=pcm, check=True,
    )

save(f"{work}/target_enroll.wav", enroll)
save(f"{work}/target_only.wav", target_s)
save(f"{work}/interferer_only.wav", inter_s)
save(f"{work}/noise_only.wav", noise)
save(f"{work}/input_mixture.wav", mixture)
print(f"fixtures ready: {n / 16000:.1f}s mixture")
PY

cargo build --release -q -p submarine-bench

for f in input_mixture target_only interferer_only noise_only; do
  ./target/release/submarine-bench "$work/$f.wav" "$work/target_enroll.wav" "$work/enh_$f.wav" 40 >/dev/null
done

python3 scripts/check-offline-quality.py \
  --mixture "$work/input_mixture.wav" \
  --target "$work/target_only.wav" \
  --interferer "$work/interferer_only.wav" \
  --noise "$work/noise_only.wav" \
  --enhanced-mixture "$work/enh_input_mixture.wav" \
  --enhanced-target "$work/enh_target_only.wav" \
  --enhanced-interferer "$work/enh_interferer_only.wav" \
  --enhanced-noise "$work/enh_noise_only.wav" \
  --json-out "$work/report.json"
cat "$work/report.json"
