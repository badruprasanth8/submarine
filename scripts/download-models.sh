#!/usr/bin/env bash
set -euo pipefail

model_dir="${1:-models/x7-longcall}"
# Pinned to an exact revision: a mutable main-branch download would let
# upstream changes silently alter what tagged releases ship.
base="https://huggingface.co/YamiSukkehirho/voxlock-distill/resolve/5fe7d0f22e05d0dea42c1283dcecd426d847d497/x7-longcall-fd64x4-h256/final"
repo_base="https://huggingface.co/YamiSukkehirho/voxlock-distill/resolve/5fe7d0f22e05d0dea42c1283dcecd426d847d497"
mkdir -p "$model_dir"

for file in enroll_fp16.onnx chunk_q8_mlp.ort chunk_int8.ort HOP; do
  curl -fL --retry 3 -o "$model_dir/$file" "$base/$file"
done

# Apache-2.0 attribution must travel with the redistributed weights.
for file in LICENSE NOTICE; do
  curl -fL --retry 3 -o "$model_dir/$file.voxlock" "$repo_base/$file" || true
done

echo "Downloaded x7-longcall model files to $model_dir"
