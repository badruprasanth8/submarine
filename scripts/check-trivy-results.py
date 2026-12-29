#!/usr/bin/env python3
"""Enforce Submarine's Trivy vulnerability policy and write a compact summary."""

import argparse
import json
import sys
from pathlib import Path

ENFORCED_SEVERITIES = {"HIGH", "CRITICAL"}


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("results_json")
    parser.add_argument("summary_json")
    args = parser.parse_args()

    results_path = Path(args.results_json)
    if not results_path.exists():
        print("Trivy JSON report is missing", file=sys.stderr)
        return 2

    try:
        report = json.loads(results_path.read_text())
    except json.JSONDecodeError as error:
        print(f"Trivy JSON report is invalid: {error}", file=sys.stderr)
        return 2

    findings = []
    for result in report.get("Results") or []:
        target = result.get("Target", "")
        for vulnerability in result.get("Vulnerabilities") or []:
            severity = str(vulnerability.get("Severity", "")).upper()
            fixed_version = vulnerability.get("FixedVersion") or ""
            if severity in ENFORCED_SEVERITIES and fixed_version:
                findings.append(
                    {
                        "target": target,
                        "package": vulnerability.get("PkgName", ""),
                        "installed": vulnerability.get("InstalledVersion", ""),
                        "fixed": fixed_version,
                        "severity": severity,
                        "id": vulnerability.get("VulnerabilityID", ""),
                    }
                )

    summary = {
        "policy": "fail on fixable HIGH or CRITICAL vulnerabilities reported by Trivy",
        "fixable_high_critical_count": len(findings),
        "findings": findings,
    }
    summary_path = Path(args.summary_json)
    summary_path.parent.mkdir(parents=True, exist_ok=True)
    summary_path.write_text(json.dumps(summary, indent=2, sort_keys=True) + "\n")

    if findings:
        for finding in findings:
            print(
                "fixable {severity} vulnerability {id}: {package} {installed} -> {fixed} ({target})".format(
                    **finding
                ),
                file=sys.stderr,
            )
        return 1

    print("Trivy policy passed: no fixable HIGH or CRITICAL vulnerabilities")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
