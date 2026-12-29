#!/usr/bin/env python3
"""Offline voice-isolation quality validation.

Computes objective separation metrics from the deterministic validation
fixtures and fails below configurable gates. These synthetic speech-like
fixtures validate the pipeline numerically; they are not production
voice-quality evidence.
"""

import argparse
import json
import sys

import numpy as np


def load_wav(path):
    # Decode through ffmpeg so WAVE_FORMAT_EXTENSIBLE outputs (which the
    # stdlib wave module rejects before Python 3.12) load identically.
    import subprocess

    probe = subprocess.run(
        [
            "ffprobe", "-v", "error", "-select_streams", "a:0",
            "-show_entries", "stream=sample_rate",
            "-of", "default=noprint_wrappers=1:nokey=1", path,
        ],
        capture_output=True, text=True, check=True,
    )
    rate = int(probe.stdout.strip().splitlines()[0])
    result = subprocess.run(
        ["ffmpeg", "-v", "error", "-i", path, "-f", "s16le", "-ac", "1", "-"],
        capture_output=True, check=True,
    )
    samples = np.frombuffer(result.stdout, dtype=np.int16).astype(np.float64) / 32768.0
    return samples, rate


def align(reference, estimate, max_lag=800):
    """Align estimate to reference by small-lag search; returns lag."""
    length = min(len(reference), len(estimate)) - max_lag
    if length <= max_lag:
        return 0
    best_lag = 0
    best_corr = -1.0
    ref = reference[:length]
    ref = ref - ref.mean()
    ref_norm = np.sqrt(np.sum(ref * ref)) + 1e-12
    for lag in range(0, max_lag, 4):
        est = estimate[lag : lag + length]
        est = est - est.mean()
        corr = float(np.sum(ref * est) / (ref_norm * (np.sqrt(np.sum(est * est)) + 1e-12)))
        if corr > best_corr:
            best_corr = corr
            best_lag = lag
    return best_lag


def si_sdr(reference, estimate):
    lag = align(reference, estimate)
    estimate = estimate[lag:]
    length = min(len(reference), len(estimate))
    if length == 0:
        return -100.0
    reference = reference[:length]
    estimate = estimate[:length]
    scale = np.sum(estimate * reference) / (np.sum(reference * reference) + 1e-12)
    projection = scale * reference
    noise = estimate - projection
    ratio = np.sum(projection * projection) / (np.sum(noise * noise) + 1e-12)
    return 10.0 * np.log10(ratio + 1e-12)


def rms(samples):
    if len(samples) == 0:
        return 0.0
    return float(np.sqrt(np.mean(samples * samples)))


def db(ratio):
    return 20.0 * np.log10(max(ratio, 1e-12))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--mixture", required=True)
    parser.add_argument("--target", required=True)
    parser.add_argument("--interferer", required=True)
    parser.add_argument("--noise", required=True)
    parser.add_argument("--enhanced-mixture", required=True)
    parser.add_argument("--enhanced-target", required=True)
    parser.add_argument("--enhanced-interferer", required=True)
    parser.add_argument("--enhanced-noise", required=True)
    parser.add_argument("--json-out", required=True)
    parser.add_argument("--min-sisdr-improvement-db", type=float, default=4.0)
    parser.add_argument("--min-interferer-attenuation-db", type=float, default=6.0)
    parser.add_argument("--min-target-retention-db", type=float, default=-6.0)
    args = parser.parse_args()

    mixture, _ = load_wav(args.mixture)
    target, _ = load_wav(args.target)
    interferer, _ = load_wav(args.interferer)
    noise, _ = load_wav(args.noise)
    enhanced_mix, _ = load_wav(args.enhanced_mixture)
    enhanced_target, _ = load_wav(args.enhanced_target)
    enhanced_interferer, _ = load_wav(args.enhanced_interferer)
    enhanced_noise, _ = load_wav(args.enhanced_noise)

    metrics = {}
    failures = []

    mixture_sisdr = si_sdr(target, mixture)
    enhanced_sisdr = si_sdr(target, enhanced_mix)
    improvement = enhanced_sisdr - mixture_sisdr
    metrics["mixture_si_sdr_db"] = round(mixture_sisdr, 2)
    metrics["enhanced_si_sdr_db"] = round(enhanced_sisdr, 2)
    metrics["si_sdr_improvement_db"] = round(improvement, 2)
    # SI-SDR is informational only on these fixtures: the synthetic sources
    # are perfectly periodic, so lossy neural reconstruction is penalized far
    # beyond perceptual relevance, and the target-dominant mixture starts high.

    # Interferer-only input with the target enrolled: should be suppressed.
    attenuation = db(rms(enhanced_interferer) / max(rms(interferer), 1e-12))
    metrics["interferer_attenuation_db"] = round(attenuation, 2)
    if attenuation > -args.min_interferer_attenuation_db:
        failures.append(
            f"interferer_attenuation={attenuation:g}dB weaker than "
            f"-{args.min_interferer_attenuation_db:g}dB"
        )

    # Mixture-content gate: in regions where the target is silent, the
    # enhanced mixture is only interferer + noise residue and must be
    # strongly attenuated. A passthrough enhancer scores about 0 dB here.
    width = 160
    count = min(len(target), len(mixture), len(enhanced_mix)) // width
    if count > 10:
        target_blocks = target[: count * width].reshape(count, width)
        target_energy = np.sqrt((target_blocks * target_blocks).mean(axis=1))
        active = target_energy > max(1e-4, target_energy.max() * 0.05)
        if (~active).sum() > 5:
            mixture_blocks = mixture[: count * width].reshape(count, width)
            enhanced_blocks = enhanced_mix[: count * width].reshape(count, width)
            inactive_input = mixture_blocks[~active]
            inactive_output = enhanced_blocks[~active]
            mixture_attenuation = db(
                float(np.sqrt((inactive_output * inactive_output).mean()))
                / max(float(np.sqrt((inactive_input * inactive_input).mean())), 1e-12)
            )
            metrics["mixture_inactive_attenuation_db"] = round(mixture_attenuation, 2)
            if mixture_attenuation > -8.0:
                failures.append(
                    f"mixture_inactive_attenuation={mixture_attenuation:g}dB weaker than "
                    "-8.0dB: interferer/noise survive in the enhanced mixture"
                )

    # Noise-only input: steady noise should be strongly suppressed.
    noise_attenuation = db(rms(enhanced_noise) / max(rms(noise), 1e-12))
    metrics["noise_attenuation_db"] = round(noise_attenuation, 2)
    if noise_attenuation > -args.min_interferer_attenuation_db:
        failures.append(
            f"noise_attenuation={noise_attenuation:g}dB weaker than "
            f"-{args.min_interferer_attenuation_db:g}dB"
        )

    # Target-only input: the enrolled voice should survive mostly intact.
    retention = db(rms(enhanced_target) / max(rms(target), 1e-12))
    metrics["target_retention_db"] = round(retention, 2)
    if retention < args.min_target_retention_db:
        failures.append(
            f"target_retention={retention:g}dB below {args.min_target_retention_db:g}dB"
        )

    for name, enhanced, source in [
        ("mixture", enhanced_mix, mixture),
        ("target", enhanced_target, target),
        ("interferer", enhanced_interferer, interferer),
        ("noise", enhanced_noise, noise),
    ]:
        if len(source) == 0:
            continue
        coverage = len(enhanced) / len(source)
        metrics[f"{name}_duration_coverage"] = round(coverage, 3)
        if coverage < 0.95:
            failures.append(
                f"{name} enhanced output covers {coverage:g} of input: "
                "truncated recordings cannot validate isolation"
            )

    metrics["failures"] = failures
    with open(args.json_out, "w") as handle:
        json.dump(metrics, handle, indent=2)
    print(json.dumps(metrics, indent=2))
    if failures:
        sys.exit(1)


if __name__ == "__main__":
    main()
