#!/usr/bin/env bash
set -euo pipefail

model_dir="${1:-models/svd-7.49m}"
# Pinned to an exact revision: a mutable main-branch download would let
# upstream changes silently alter what tagged releases ship.
# VoxLock-SVD-7.49M (Apache-2.0): distilled noise-fine-tuned student of the
# 27.24M VoxLock teacher — measured +2.6 dB voice fidelity and +8.9 dB
# interferer rejection over the previous x7-longcall student on the
# realistic-office fixtures (docs/model-comparison.md).
base="https://huggingface.co/Hansda/VoxLock-SVD-7.49M/resolve/040b0072f336cbfec20795ed09e3a31bc3fdc6a1/onnx/int8"
repo_base="https://huggingface.co/Hansda/VoxLock-SVD-7.49M/resolve/040b0072f336cbfec20795ed09e3a31bc3fdc6a1"
mkdir -p "$model_dir"

for file in enroll.onnx chunk_int8.onnx; do
  curl -fL --retry 3 -o "$model_dir/$file" "$base/$file"
done
# The SVD architecture streams at hop 128 (voxlock 1.3.x runtime constant),
# not the 256 of the earlier x7-longcall export.
printf 128 > "$model_dir/HOP"

# Apache-2.0 attribution must travel with the redistributed weights.
for file in LICENSE; do
  curl -fL --retry 3 -o "$model_dir/$file.voxlock-svd" "$repo_base/$file" || true
done

echo "Downloaded VoxLock-SVD-7.49M model files to $model_dir"

# Speaker-verification model for target-presence gating: 3D-Speaker CAM++
# (voxceleb, Apache-2.0 via the sherpa-onnx model zoo). Benchmark evidence
# (docs/validation-report.md): energy gating provably cannot detect target
# absence because extraction passes interferers at full volume — the gate
# must compare speaker identity, and this model separates the enrolled
# voice from interferer pass-through with a wide cosine margin.
sv_dir="$(dirname "$model_dir")/speaker-verification"
mkdir -p "$sv_dir"
sv_base="https://huggingface.co/csukuangfj/speaker-embedding-models/resolve/7829dca2f727a909e19d85983779c16db91a8f98"
curl -fL --retry 3 -o "$sv_dir/campplus.onnx" "$sv_base/3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx"
echo "Downloaded CAM++ speaker-verification model to $sv_dir"
