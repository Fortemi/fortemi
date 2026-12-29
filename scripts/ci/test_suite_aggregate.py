"""Run the aggregate against synthetic bundles without starting any consumers."""

import importlib.util
import json
import subprocess
import sys
from pathlib import Path
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location(
    "matrix_fixtures", ROOT / "tests/test_verify_suite_platform_matrix.py"
)
fixtures = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(fixtures)
matrix = fixtures.MODULE


class SuiteAggregate(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.output = self.root / "aggregate.json"
        self.paths = {
            cell: fixtures.write_platform_bundle(self.root, cell, f"suite-platform-{cell}")
            for cell in ("linux-x86_64", "linux-arm64", "macos-arm64")
        }

    def check(self, passed=False, **options):
        def verify():
            matrix.aggregate_receipts([], fixtures.manifest(), self.output,
                                      artifact_root=self.root, **options)
        if passed:
            verify()
        else:
            with self.assertRaisesRegex(matrix.VerificationError, "NO-GO"):
                verify()
        result = json.loads(self.output.read_text())
        self.assertEqual(result["status"], "passed" if passed else "failed")
        self.assertEqual(result["profile"], "2.0.0/full-v1")
        if not passed:
            self.assertEqual(result["claims"], {})
        return result["cells"]

    def test_exact_source_and_job_outcomes(self):
        self.assertEqual(self.check(passed=True), dict.fromkeys(self.paths, "PASS"))
        self.assertEqual(self.check(job_results={"linux-arm64": "failure",
                                                 "macos-arm64": "skipped"}),
                         {"linux-x86_64": "PASS", "linux-arm64": "FAIL",
                          "macos-arm64": "MISSING"})
        self.check(hotm_result="failure")

    def test_missing_core_only_and_unsupported(self):
        self.paths["linux-arm64"].unlink()
        self.paths["macos-arm64"].with_name("hotm-receipt.json").unlink()
        extra = self.root / "suite-platform-windows"
        extra.mkdir()
        (extra / "platform-receipt.json").write_text('{"platform":{"id":"windows"}}')
        self.assertEqual(self.check(), {"linux-x86_64": "PASS", "linux-arm64": "MISSING",
                                        "macos-arm64": "FAIL", "windows": "UNSUPPORTED"})

    def test_stale_source_and_rehashed_invalid_consumer(self):
        path = self.paths["linux-arm64"]
        receipt = json.loads(path.read_text())
        receipt["source_sha"] = "0" * 40
        path.write_text(json.dumps(receipt))
        self.assertEqual(self.check()["linux-arm64"], "FAIL")
        receipt["source_sha"] = matrix.git_value(ROOT, "rev-parse", "HEAD")
        child = path.with_name("react-receipt.json")
        child.write_text('{"status":"passed"}')
        receipt["child_receipts"]["fortemi_react"] = matrix.sha256_file(child)
        path.write_text(json.dumps(receipt))
        self.assertEqual(self.check()["linux-arm64"], "FAIL")

    def test_cli_reports_skipped_dependents_without_artifacts(self):
        result = subprocess.run(
            [sys.executable, "-B", fixtures.MODULE_PATH, "aggregate",
             "--artifact-root", self.root / "empty", "--linux-x86_64", "failure",
             "--linux-arm64", "skipped", "--macos-arm64", "skipped",
             "--hotm-result", "skipped", "--output", self.output],
            capture_output=True, text=True, timeout=10,
        )
        self.assertEqual(result.returncode, 1)
        self.assertIn("NO-GO", result.stderr)
        summary = json.loads(self.output.read_text())
        self.assertEqual(summary["cells"], {"linux-x86_64": "FAIL",
                                            "linux-arm64": "MISSING",
                                            "macos-arm64": "MISSING"})
        self.assertEqual(summary["deferred"], {"windows": "UNSUPPORTED"})
