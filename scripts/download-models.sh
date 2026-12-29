#!/usr/bin/env bash
set -euo pipefail

model_dir="${1:-models/x7-longcall}"
base="https://huggingface.co/YamiSukkehirho/voxlock-distill/resolve/main/x7-longcall-fd64x4-h256/final"
mkdir -p "$model_dir"

for file in enroll_fp16.onnx chunk_q8_mlp.ort chunk_int8.ort HOP; do
  curl -fL --retry 3 -o "$model_dir/$file" "$base/$file"
done

echo "Downloaded x7-longcall model files to $model_dir"
