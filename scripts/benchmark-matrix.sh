#!/usr/bin/env bash
set -euo pipefail

mix="${1:-test_5s.wav}"
enrollment="${2:-target_enroll.wav}"
output_dir="${3:-benchmark-matrix}"

if [[ -z "${ORT_DYLIB_PATH:-}" ]]; then
  echo "Set ORT_DYLIB_PATH to the ONNX Runtime shared library first" >&2
  exit 2
fi

cargo build --release -q -p submarine-bench
target_dir="${CARGO_TARGET_DIR:-target}"
bench_bin="$target_dir/release/submarine-bench"
if [[ ! -x "$bench_bin" ]]; then
  echo "benchmark binary not found at $bench_bin" >&2
  exit 1
fi
mkdir -p "$output_dir"
model_dir="${MODEL_DIR:-models/x7-longcall}"
cases=0

for chunk_file in chunk_q8_mlp.ort chunk_int8.ort; do
  if [[ ! -f "$model_dir/$chunk_file" ]]; then
    continue
  fi
  for frame_ms in 20 40; do
    for threads in 1 2; do
      name="${chunk_file%.ort}_${frame_ms}ms_${threads}t"
      output="$output_dir/$name.wav"
      log="$output_dir/$name.log"
      echo "running $name"
      CHUNK_FILE="$chunk_file" VOXLOCK_THREADS="$threads" \
        "$bench_bin" "$mix" "$enrollment" "$output" "$frame_ms" \
        >"$log" 2>&1
      grep -E '^(rtf|output_fnv1a64|peak_rss_mib|inference_runs)=' "$log" || true
      cases=$((cases + 1))
    done
  done
done


for profile in low balanced strong; do
  name="profile_${profile}"
  output="$output_dir/$name.wav"
  log="$output_dir/$name.log"
  echo "running $name"
  SUBMARINE_PROFILE="$profile"     "$bench_bin" "$mix" "$enrollment" "$output"     >"$log" 2>&1
  grep -E '^(performance_profile|rtf|output_fnv1a64|peak_rss_mib|inference_runs)=' "$log" || true
  cases=$((cases + 1))
done

if ((cases == 0)); then
  echo "no benchmark cases ran; model files are missing from $model_dir" >&2
  exit 1
fi

echo "wrote $cases benchmark logs and outputs to $output_dir"
