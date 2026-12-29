# Dependency and repository security scanning

The `Security scanning` workflow runs on pull requests, pushes to `main`, a weekly schedule, and manual dispatch. It produces two downloadable reports:

- `cargo-audit.json` checks the locked Rust dependency graph against the RustSec advisory database.
- `trivy-results.json` scans the repository for dependency vulnerabilities, misconfigurations, and secrets.

## Failure policy

The gate is deliberately narrow so informational noise does not stop routine work:

- RustSec uses the `high` CVSS threshold. A HIGH or CRITICAL advisory fails the job only when RustSec lists a patched version.
- Trivy 0.77.0 reports all severities and all enabled scanner types. Only HIGH or CRITICAL vulnerabilities with a non-empty `FixedVersion` fail the job.
- Low and medium vulnerabilities, high/critical vulnerabilities without a published fix, misconfigurations, and secret findings remain visible in the report but do not fail this initial gate. They still require maintainer triage; the policy is not a declaration that those findings are harmless.
- A missing, malformed, or unusable scanner report fails closed. Scanner/network failures must not look like a clean scan.

The policy scripts have synthetic vulnerable-report fixtures in `tests/fixtures/security`. Those fixtures verify that a high/critical finding with an available fix blocks CI without adding a vulnerable dependency to the production lockfile.

The workflow pins third-party GitHub Actions to full commit SHAs. Reports are retained as workflow artifacts for 14 days.

## Triage and false-positive exceptions

1. Open an issue for each finding and record the scanner, advisory/rule ID, affected package or file, severity, and why it is or is not reachable in this project.
2. Prefer upgrading or changing the affected dependency/configuration over suppressing the finding.
3. For a reviewed RustSec false positive or accepted risk, add only the exact advisory ID to the `ignore` list in `.cargo/audit.toml`. Put the reason, tracking issue, and removal condition in a TOML comment next to the entry. Never add wildcard ignores.
4. For a reviewed Trivy finding, add the exact ID to `.trivyignore` with a short reason and an expiry, for example `CVE-2099-0001 exp:2099-06-30`. Keep the related issue link in a comment above the entry. Remove the exception when the finding is fixed or the expiry is reached.
5. Every suppression change requires maintainer review. A suppression is a documented risk acceptance, not a fix.
