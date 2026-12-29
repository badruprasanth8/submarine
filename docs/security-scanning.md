# Security scanning policy

Submarine treats supply-chain scanning as release evidence, not as a one-time manual check. The `Security scanning` workflow runs on pull requests, pushes to `main`, manual dispatch, and a weekly schedule so newly published advisories are caught even when the code does not change.

## Scans

- **Trivy filesystem scan** scans repository dependency lockfiles for library vulnerabilities. It produces both SARIF for GitHub code scanning and JSON for machine-readable artifacts.
- **RustSec/cargo audit** scans `Cargo.lock` against the RustSec advisory database and produces a JSON report.

## Enforcement policy

The workflow fails when either condition is true:

1. Trivy reports a fixable `HIGH` or `CRITICAL` library vulnerability. “Fixable” means Trivy reports a `FixedVersion`; unfixed upstream vulnerabilities are visible in reports but do not automatically block every pull request.
2. `cargo audit` exits nonzero after producing a valid JSON report, which means a vulnerable crate version was found in `Cargo.lock`.

The Trivy enforcement logic is in `scripts/check-trivy-results.py` so the policy is explicit and testable rather than hidden in action defaults.

## Artifacts and review flow

Every run uploads `security-scan-reports` containing:

- `trivy-results.sarif` — also uploaded to GitHub code scanning when permissions allow.
- `trivy-results.json` — complete high/critical Trivy input used for enforcement.
- `trivy-policy-summary.json` — compact pass/fail policy result.
- `cargo-audit.json` and `cargo-audit.stderr` — RustSec advisory evidence.
- `cargo-audit-status.txt` — cargo audit exit status.

When a scan fails, first update the vulnerable dependency and regenerate `Cargo.lock`. Do not suppress an advisory merely because it is inconvenient.

## False positives and temporary exceptions

If a finding is genuinely not exploitable in Submarine, document the reasoning in the pull request before adding any exception. Trivy exceptions should use a reviewed `.trivyignore` entry with an expiration date and a link to the upstream advisory or issue. RustSec exceptions should be narrow, documented, and revisited when a fixed dependency version exists.

Scanner noise should be reduced by narrowing scanned paths or vulnerability types, not by disabling security scanning wholesale.
