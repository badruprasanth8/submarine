import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FIXTURES = ROOT / "tests" / "fixtures" / "security"


class ScanPolicyTests(unittest.TestCase):
    def run_policy(self, script, fixture):
        return subprocess.run(
            [sys.executable, str(ROOT / "scripts" / script), str(FIXTURES / fixture)],
            capture_output=True,
            text=True,
            check=False,
        )

    def test_cargo_audit_requires_a_fetched_advisory_database(self):
        result = self.run_policy("check-cargo-audit.py", "trivy-noisy.json")
        self.assertEqual(result.returncode, 2)
        self.assertIn("advisory database revision", result.stderr)

    def test_cargo_audit_fails_on_high_fixable_advisory(self):
        result = self.run_policy("check-cargo-audit.py", "cargo-audit-high-fixed.json")
        self.assertEqual(result.returncode, 1)
        self.assertIn("RUSTSEC-2099-0001", result.stdout)

    def test_cargo_audit_does_not_fail_on_unfixed_advisory(self):
        result = self.run_policy("check-cargo-audit.py", "cargo-audit-high-unfixed.json")
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_trivy_fails_on_critical_fixable_vulnerability(self):
        result = self.run_policy("check-trivy-policy.py", "trivy-high-fixed.json")
        self.assertEqual(result.returncode, 1)
        self.assertIn("RUSTSEC-2099-0001", result.stdout)

    def test_trivy_keeps_low_unfixed_and_non_vulnerability_findings_report_only(self):
        result = self.run_policy("check-trivy-policy.py", "trivy-noisy.json")
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_malformed_reports_fail_closed(self):
        for script in ("check-cargo-audit.py", "check-trivy-policy.py"):
            with self.subTest(script=script):
                result = subprocess.run(
                    [sys.executable, str(ROOT / "scripts" / script), str(FIXTURES / "missing.json")],
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertEqual(result.returncode, 2)


if __name__ == "__main__":
    unittest.main()
