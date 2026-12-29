#!/usr/bin/env python3
"""Office-babble measurement gates.

The loud-office reality check: multi-talker babble and — critically —
same-pitch interferers. Extraction quality is pitch-distance dependent
(docs/office-babble.md), so the single male/female validation fixture is the
easy case. These gates are regression floors at the currently measured
capability frontier, not product aspirations: they fail when performance
degrades below what the pipeline demonstrably achieves today, so improvement
work has a measurement backbone and regressions cannot hide.
"""

import argparse
import json
import subprocess
import sys

import numpy as np


def load_wav(path):
    probe = subprocess.run(
        ["ffprobe", "-v", "error", "-select_streams", "a:0",
         "-show_entries", "stream=sample_rate",
         "-of", "default=noprint_wrappers=1:nokey=1", path],
        capture_output=True, text=True, check=True,
    )
    rate = int(probe.stdout.strip().splitlines()[0])
    result = subprocess.run(
        ["ffmpeg", "-v", "error", "-i", path, "-f", "s16le", "-ac", "1", "-"],
        capture_output=True, check=True,
    )
    samples = np.frombuffer(result.stdout, dtype=np.int16).astype(np.float64) / 32768.0
    return samples, rate


def rms(samples):
    return float(np.sqrt(np.mean(samples * samples))) if len(samples) else 0.0


def db(ratio):
    return 20.0 * np.log10(max(ratio, 1e-12))


def align(reference, estimate, max_lag=800):
    length = min(len(reference), len(estimate)) - max_lag
    if length <= max_lag:
        return 0
    best_lag, best_corr = 0, -1.0
    ref = reference[:length] - reference[:length].mean()
    ref_norm = np.sqrt(np.sum(ref * ref)) + 1e-12
    for lag in range(0, max_lag, 4):
        est = estimate[lag : lag + length]
        est = est - est.mean()
        corr = float(np.sum(ref * est) / (ref_norm * (np.sqrt(np.sum(est * est)) + 1e-12)))
        if corr > best_corr:
            best_corr, best_lag = corr, lag
    return best_lag


def si_sdr(reference, estimate):
    lag = align(reference, estimate)
    estimate = estimate[lag:]
    length = min(len(reference), len(estimate))
    if length == 0:
        return -100.0
    reference, estimate = reference[:length], estimate[:length]
    scale = np.sum(estimate * reference) / (np.sum(reference * reference) + 1e-12)
    projection = scale * reference
    noise = estimate - projection
    ratio = np.sum(projection * projection) / (np.sum(noise * noise) + 1e-12)
    return 10.0 * np.log10(ratio + 1e-12)


def attenuation_db(enhanced, reference):
    # Negative is suppression, matching check-offline-quality semantics: the
    # ratio includes the output gain stage, so an unsuppressed input reads
    # positive by the gain amount rather than zero.
    return db(rms(enhanced) / max(rms(reference), 1e-12))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--work", required=True)
    parser.add_argument("--json-out", required=True)
    # Regression floors at the measured frontier (docs/office-babble.md).
    parser.add_argument("--max-same-pitch-attenuation-db", type=float, default=8.0)
    parser.add_argument("--max-low-pitch-attenuation-db", type=float, default=-15.0)
    parser.add_argument("--max-babble-attenuation-db", type=float, default=5.0)
    parser.add_argument("--min-target-retention-db", type=float, default=-10.0)
    args = parser.parse_args()

    work = args.work

    def load(name):
        samples, _ = load_wav(f"{work}/{name}.wav")
        return samples

    same = attenuation_db(load("enh_interferer_same_pitch"), load("interferer_same_pitch"))
    low = attenuation_db(load("enh_interferer_low_pitch"), load("interferer_low_pitch"))
    babble = attenuation_db(load("enh_interferer_only"), load("interferer_only"))
    retention = attenuation_db(load("enh_target_only"), load("target_only"))
    mixture_sisdr = si_sdr(load("target_only"), load("input_mixture"))
    enhanced_sisdr = si_sdr(load("target_only"), load("enh_input_mixture"))

    metrics = {
        "same_pitch_interferer_attenuation_db": round(same, 2),
        "low_pitch_interferer_attenuation_db": round(low, 2),
        "babble_attenuation_db": round(babble, 2),
        "target_retention_db": round(retention, 2),
        "mixture_si_sdr_db": round(mixture_sisdr, 2),
        "enhanced_si_sdr_db": round(enhanced_sisdr, 2),
        "si_sdr_improvement_db": round(enhanced_sisdr - mixture_sisdr, 2),
    }
    failures = []
    if same > args.max_same_pitch_attenuation_db:
        failures.append(
            f"same_pitch_attenuation={same:g}dB louder than floor {args.max_same_pitch_attenuation_db:g}dB"
        )
    if low > args.max_low_pitch_attenuation_db:
        failures.append(
            f"low_pitch_attenuation={low:g}dB weaker than floor {args.max_low_pitch_attenuation_db:g}dB"
        )
    if babble > args.max_babble_attenuation_db:
        failures.append(
            f"babble_attenuation={babble:g}dB louder than floor {args.max_babble_attenuation_db:g}dB"
        )
    if retention < args.min_target_retention_db:
        failures.append(
            f"target_retention={retention:g}dB below floor {args.min_target_retention_db:g}dB"
        )
    metrics["failures"] = failures
    with open(args.json_out, "w") as handle:
        json.dump(metrics, handle, indent=2)
    for failure in failures:
        print(f"office-babble regression: {failure}")
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
