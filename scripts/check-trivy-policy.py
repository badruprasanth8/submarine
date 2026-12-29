#!/usr/bin/env python3
"""Fail only on high/critical Trivy vulnerabilities with a published fix."""
import json
import sys
from pathlib import Path


SEVERITIES = {"HIGH", "CRITICAL"}


def actionable(report):
    results = report.get("Results")
    if not isinstance(results, list):
        raise ValueError("Trivy report is missing Results")
    blocked = []
    for result in results:
        if not isinstance(result, dict):
            raise ValueError("Trivy report contains an invalid result")
        vulnerabilities = result.get("Vulnerabilities") or []
        if not isinstance(vulnerabilities, list):
            raise ValueError("Trivy report contains an invalid Vulnerabilities list")
        for item in vulnerabilities:
            if not isinstance(item, dict):
                raise ValueError("Trivy report contains an invalid vulnerability")
            severity = item.get("Severity")
            fixed = item.get("FixedVersion")
            if severity in SEVERITIES and isinstance(fixed, str) and fixed.strip():
                blocked.append((item.get("VulnerabilityID", "unknown advisory"), item.get("PkgName", "unknown package"), severity, fixed))
    return blocked


def main():
    if len(sys.argv) != 2:
        print("usage: check-trivy-policy.py REPORT.json", file=sys.stderr)
        return 2
    try:
        report = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
        blocked = actionable(report)
    except (OSError, UnicodeError, json.JSONDecodeError, ValueError) as error:
        print(f"Trivy report could not be evaluated: {error}", file=sys.stderr)
        return 2
    if blocked:
        print("High/critical Trivy vulnerabilities with available fixes:")
        for advisory, package, severity, fixed in blocked:
            print(f"- {advisory} ({package}, {severity}); fixed in {fixed}")
        return 1
    print("Trivy policy passed: no high/critical vulnerabilities with an available fix")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
