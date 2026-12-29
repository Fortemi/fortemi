"""Offline assurance package, reconciliation and disclosure regression tests."""

import contextlib
import hashlib
import io
import json
from pathlib import Path
import tempfile
import unittest

import evidence


class AssuranceTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.package = Path(directory.name) / "package"

    def test_repeatable_and_write_once(self):
        evidence.Draft202012Validator.check_schema(evidence.SCHEMA)
        digest = evidence.generate(self.package, "intact")
        data = (self.package / "manifest.json").read_bytes()
        self.assertEqual(hashlib.sha256(data).hexdigest(), digest)
        self.assertEqual(evidence.generate(self.package.with_name("second"), "intact"), digest)
        self.assertEqual(evidence.verify(self.package, digest), json.loads(data))
        with self.assertRaises(FileExistsError):
            evidence.generate(self.package, "altered")
        self.assertEqual(evidence.verify(self.package, digest), json.loads(data))

    def test_pinned_integrity(self):
        digest = evidence.generate(self.package, "intact")
        with self.assertRaises(ValueError):
            evidence.verify(self.package, "0" * 64)
        for name in ("manifest.sha256", "manifest.json"):
            path = self.package / name
            original = path.read_bytes()
            path.chmod(0o600)
            path.write_bytes(original + b" ")
            with self.assertRaises(ValueError):
                evidence.verify(self.package, digest)
            path.write_bytes(original)

    def test_reconciliation(self):
        issues = set("1314 1139 1141 1099 1353 1348 1350 1378 1355 1357 1358 1359".split())
        self.assertEqual(evidence.REQUIRED, issues | {"deployment-readback", "fixture-integrity"})
        manifest = evidence.build_manifest("intact")
        controls = manifest["controls"]
        self.assertEqual(controls["physical-media"]["status"], "NOT APPLICABLE")
        for key in issues | {"deployment-readback"}:
            self.assertEqual(controls[key]["status"], "NOT RUN")
            self.assertTrue(controls[key]["owner"])
            cell = controls.pop(key)
            self.assertFalse(evidence.VALIDATOR.is_valid(manifest))
            controls[key] = cell
            owner = cell.pop("owner")
            self.assertFalse(evidence.VALIDATOR.is_valid(manifest))
            cell["owner"] = owner

    def test_each_required_cell_blocks_independently(self):
        for key in evidence.REQUIRED:
            controls = {k: {"status": "PASSED"} for k in evidence.REQUIRED if k != key}
            self.assertEqual(evidence.blockers(controls), [key])
            for status in ("FAILED", "NOT RUN", "NOT APPLICABLE"):
                controls[key] = {"status": status}
                self.assertEqual(evidence.blockers(controls), [key])

    def test_gate_always_blocks_synthetic_packages(self):
        for fixture, status in (("intact", "PASSED"), ("altered", "FAILED"), ("skip", "NOT RUN")):
            path = self.package.with_name(fixture)
            digest = evidence.generate(path, fixture)
            controls = evidence.verify(path, digest)["controls"]
            self.assertEqual(controls["fixture-integrity"]["status"], status)
            self.assertTrue(controls["fixture-integrity"]["owner"])
            with contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(evidence.main(["verify", str(path), digest]), 0)
                self.assertEqual(evidence.main(["gate", str(path), digest]), 1)
            self.assertIn("deployment-readback", output.getvalue())
            self.assertNotIn("PASS", output.getvalue())

    def test_reject_sensitive_inputs_without_echo(self):
        for value in ("password=example", "Bearer example", "-----BEGIN PRIVATE KEY-----",
                      "prompt: example", "tenant note", "user@example.invalid", "--token=example"):
            with contextlib.redirect_stderr(io.StringIO()) as output:
                try:
                    result = evidence.main(["generate", str(self.package), value])
                except SystemExit as exc:
                    result = exc.code
            self.assertEqual(result, 2)
            self.assertNotIn(value, output.getvalue())
            self.assertFalse(self.package.exists())

    def test_rehashed_invalid_packages(self):
        for change in ("missing", "extra", "forged", "duplicate"):
            manifest = evidence.build_manifest("intact")
            if change == "missing":
                del manifest["controls"]["deployment-readback"]
            elif change == "extra":
                manifest["inputs"]["prompt"] = "raw tenant text"
            elif change == "forged":
                manifest["fixture_image_sha256"] = "0" * 64
            data = evidence.serialize(manifest)
            if change == "duplicate":
                data = b'{"version":"hidden token",' + data[1:]
            digest = hashlib.sha256(data).hexdigest()
            path = self.package.with_name(change)
            path.mkdir()
            (path / "manifest.json").write_bytes(data)
            (path / "manifest.sha256").write_text(digest + "  manifest.json\n")
            with contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(evidence.main(["gate", str(path), digest]), 2)


if __name__ == "__main__":
    unittest.main()
