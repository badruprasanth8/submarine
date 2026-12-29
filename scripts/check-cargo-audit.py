#!/usr/bin/env python3
"""Fail only on high/critical Rust advisories that have a patched release."""
import json
import sys
from pathlib import Path


def actionable(report):
    database = report.get("database")
    if not isinstance(database, dict) or not isinstance(database.get("last-commit"), str) or not database["last-commit"]:
        raise ValueError("cargo-audit report does not identify a fetched advisory database revision")

    vulnerabilities = report.get("vulnerabilities")
    if not isinstance(vulnerabilities, dict) or not isinstance(vulnerabilities.get("list"), list):
        raise ValueError("cargo-audit report is missing vulnerabilities.list")

    blocked = []
    for item in vulnerabilities["list"]:
        if not isinstance(item, dict):
            raise ValueError("cargo-audit report contains an invalid vulnerability")
        advisory = item.get("advisory")
        versions = item.get("versions")
        if not isinstance(advisory, dict) or not isinstance(versions, dict):
            raise ValueError("cargo-audit report contains incomplete advisory data")
        patched = versions.get("patched")
        if not isinstance(patched, list):
            raise ValueError("cargo-audit report has invalid patched-version data")
        # .cargo/audit.toml filters the report to CVSS HIGH and CRITICAL.
        if patched:
            blocked.append((advisory.get("id", "unknown advisory"), advisory.get("package", "unknown crate"), patched))
    return blocked


def main():
    if len(sys.argv) != 2:
        print("usage: check-cargo-audit.py REPORT.json", file=sys.stderr)
        return 2
    try:
        report = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
        blocked = actionable(report)
    except (OSError, UnicodeError, json.JSONDecodeError, ValueError) as error:
        print(f"cargo-audit report could not be evaluated: {error}", file=sys.stderr)
        return 2
    if blocked:
        print("High/critical Rust advisories with available fixes:")
        for advisory, package, patched in blocked:
            print(f"- {advisory} ({package}); patched versions: {', '.join(patched)}")
        return 1
    print("cargo-audit policy passed: no high/critical advisories with an available fix")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
