#!/bin/bash
# Fetch the model and WASM runtime artifacts the extension bundles.
# These are the same files the desktop release ships (x7-longcall chunk,
# fp16 enroll) plus onnxruntime-web's WASM runtime. Kept out of git for
# size; run this once after cloning before loading the extension.
set -e
cd "$(dirname "$0")"

MODEL_SRC="${MODEL_DIR:-}"
if [ -n "$MODEL_SRC" ] && [ -f "$MODEL_SRC/chunk_int8.ort" ]; then
  cp "$MODEL_SRC/chunk_int8.ort" "$MODEL_SRC/enroll_fp16.onnx" .
  echo "copied models from $MODEL_SRC"
elif [ ! -f chunk_int8.ort ]; then
  echo "model files not present and MODEL_DIR not set." >&2
  echo "copy chunk_int8.ort + enroll_fp16.onnx from a desktop release archive, or set MODEL_DIR." >&2
  exit 1
fi

ORTW_VERSION="1.31.1"
if [ ! -f ort.min.js ]; then
  echo "fetching onnxruntime-web dist files (npm $ORTW_VERSION)"
  TMP=$(mktemp -d)
  (cd "$TMP" && npm pack "onnxruntime-web@$ORTW_VERSION" --silent 2>/dev/null && tar xzf onnxruntime-web-*.tgz)
  cp "$TMP/package/dist/ort.wasm.min.js" ort.min.js
  cp "$TMP/package/dist/ort-wasm-simd-threaded.wasm" .
  cp "$TMP/package/dist/ort-wasm-simd-threaded.mjs" .
  rm -rf "$TMP"
fi
echo "extension artifacts ready"
