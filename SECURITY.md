# Security Policy

## Reporting

Please report vulnerabilities privately via GitHub's "Report a vulnerability" feature on the Security tab, not in public issues.

## Scope notes

- Voice enrollment and call audio are designed to stay on the local machine; any bug leaking audio or enrollment data off-device is a critical security issue.
- Release archives bundle third-party model weights and ONNX Runtime; dependency vulnerabilities are tracked by the automated Trivy and RustSec scans in CI.
- This is pre-1.0 software: expect sharp edges, but security reports are always treated seriously.
