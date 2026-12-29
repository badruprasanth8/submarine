#!/usr/bin/env bash
# Offline quality validation: runs the enhancer over the deterministic
# fixtures and gates objective isolation metrics (target retention,
# interferer and noise attenuation). SI-SDR is reported informationally.
set -euo pipefail

audio_dir="${1:-validation-audio}"
out_dir="${2:-validation-artifacts/offline-quality}"

if [[ -z "${ORT_DYLIB_PATH:-}" ]]; then
  echo "Set ORT_DYLIB_PATH to the ONNX Runtime shared library first" >&2
  exit 2
fi

mkdir -p "$out_dir"
cargo build --release -q -p submarine-bench

for fixture in input_mixture target_only interferer_only noise_only; do
  ./target/release/submarine-bench \
    "$audio_dir/$fixture.wav" \
    "$audio_dir/target_enroll.wav" \
    "$out_dir/enhanced_$fixture.wav" \
    40 >"$out_dir/bench_$fixture.log" 2>&1
done

python3 scripts/check-offline-quality.py \
  --mixture "$audio_dir/input_mixture.wav" \
  --target "$audio_dir/target_only.wav" \
  --interferer "$audio_dir/interferer_only.wav" \
  --noise "$audio_dir/noise_only.wav" \
  --enhanced-mixture "$out_dir/enhanced_input_mixture.wav" \
  --enhanced-target "$out_dir/enhanced_target_only.wav" \
  --enhanced-interferer "$out_dir/enhanced_interferer_only.wav" \
  --enhanced-noise "$out_dir/enhanced_noise_only.wav" \
  --json-out "$out_dir/offline-quality-metrics.json"
