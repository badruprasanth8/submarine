#!/usr/bin/env python3
"""Parse and enforce machine-readable Linux live-validation metrics."""

import argparse
import json
import re
import sys
from pathlib import Path

KEY_VALUE = re.compile(r"([a-zA-Z][a-zA-Z0-9_]*)=(-?[0-9]+(?:\.[0-9]+)?)")


def parse_metrics(path: Path) -> dict[str, float]:
    metrics: dict[str, float] = {}
    if not path.exists():
        return metrics
    for match in KEY_VALUE.finditer(path.read_text(errors="replace")):
        metrics[match.group(1)] = float(match.group(2))
    return metrics


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--stdout", required=True)
    parser.add_argument("--engine-log", required=True)
    parser.add_argument("--json-out", required=True)
    parser.add_argument("--capture-raw")
    parser.add_argument("--capture-rate", type=int, default=48_000)
    parser.add_argument("--min-capture-s", type=float, default=0.0)
    parser.add_argument("--min-processed-s", type=float, default=5.0)
    parser.add_argument("--max-latency-ms", type=float, default=250.0)
    parser.add_argument("--min-envelope-score", type=float, default=0.5)
    parser.add_argument("--max-inference-p95-ms", type=float, default=20.0)
    args = parser.parse_args()

    metrics = parse_metrics(Path(args.stdout))
    metrics.update(parse_metrics(Path(args.engine_log)))

    required = [
        "latency_xcorr_ms",
        "envelope_score",
        "processed_s",
        "input_dropped",
        "output_dropped",
        "stale_output_dropped",
        "output_underruns",
        "inference_runs",
        "p95_ms",
    ]
    failures = [f"missing metric {name}" for name in required if name not in metrics]

    if args.min_capture_s > 0:
        if not args.capture_raw:
            failures.append("capture duration enforcement requires --capture-raw")
        else:
            capture_path = Path(args.capture_raw)
            if not capture_path.exists():
                failures.append("capture raw file is missing")
            else:
                capture_seconds = capture_path.stat().st_size / (2.0 * args.capture_rate)
                metrics["capture_seconds"] = capture_seconds
                if capture_seconds < args.min_capture_s:
                    failures.append(
                        f"capture_seconds={capture_seconds:g} below {args.min_capture_s:g}"
                    )

    if not failures:
        if metrics["input_dropped"] != 0:
            failures.append(f"input_dropped={metrics['input_dropped']:g}")
        if metrics["output_dropped"] != 0:
            failures.append(f"output_dropped={metrics['output_dropped']:g}")
        if metrics["stale_output_dropped"] != 0:
            failures.append(f"stale_output_dropped={metrics['stale_output_dropped']:g}")
        if metrics["output_underruns"] != 0:
            failures.append(f"output_underruns={metrics['output_underruns']:g}")
        if metrics["processed_s"] < args.min_processed_s:
            failures.append(
                f"processed_s={metrics['processed_s']:g} below {args.min_processed_s:g}"
            )
        if metrics["latency_xcorr_ms"] > args.max_latency_ms:
            failures.append(
                f"latency_xcorr_ms={metrics['latency_xcorr_ms']:g} above {args.max_latency_ms:g}"
            )
        if metrics["envelope_score"] < args.min_envelope_score:
            failures.append(
                f"envelope_score={metrics['envelope_score']:g} below {args.min_envelope_score:g}"
            )
        if metrics["inference_runs"] <= 0:
            failures.append("no neural inference runs recorded")
        if metrics["p95_ms"] > args.max_inference_p95_ms:
            failures.append(
                f"inference p95_ms={metrics['p95_ms']:g} above {args.max_inference_p95_ms:g}"
            )

    report = {"metrics": metrics, "failures": failures, "passed": not failures}
    json_path = Path(args.json_out)
    json_path.parent.mkdir(parents=True, exist_ok=True)
    json_path.write_text(json.dumps(report, indent=2, sort_keys=True) + "\n")

    if failures:
        for failure in failures:
            print(f"validation failure: {failure}", file=sys.stderr)
        return 1
    print("live validation metrics passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
