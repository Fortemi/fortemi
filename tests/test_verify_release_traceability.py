"""Offline regression tests for the release matrix and its source binding."""

import copy
import importlib.util
import json
from pathlib import Path
import subprocess
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts/ci/verify-release-traceability.py"
SPEC = importlib.util.spec_from_file_location("traceability", SCRIPT)
trace = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(trace)


class ReleaseTraceabilityTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.original = json.loads((trace.DOCS / "matrix.json").read_bytes())
        cls.receipt = trace.load_receipt()
        cls.head = trace.git(ROOT, "rev-parse", "HEAD")

    def setUp(self):
        self.matrix = copy.deepcopy(self.original)
        self.control = self.matrix["controls"]["chat-discovery-destination"]

    def verify(self, **kwargs):
        return trace.verify(ROOT, self.matrix, self.receipt, **kwargs)

    def test_real_checkout_and_deliberate_exclusions(self):
        report = self.verify(revision=self.head)
        self.assertIn(self.head, report[-1])
        self.assertIn("7 controls", report[-1])
        self.assertTrue(any(line.startswith("untracked .aiwg/.index/") for line in report))
        self.assertTrue(any(line.startswith("misclassified ") for line in report))
        self.assertTrue(any(line.startswith("unlinked ") for line in report))

    def test_cli_default_head(self):
        result = subprocess.run(["python3", "-B", SCRIPT], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(self.head, result.stdout)

    def test_release_cli_uses_frozen_links(self):
        frozen = json.loads((trace.DOCS / "matrix-v2026.11.3.json").read_bytes())
        with patch("sys.argv", [str(SCRIPT), "--release"]), \
                patch.object(trace, "verify", return_value=[]) as verify:
            self.assertEqual(trace.main(), 0)
        verify.assert_called_once_with(ROOT, frozen, self.receipt, "HEAD", True)

    def test_wrong_target_commit(self):
        for revision in ("0" * 40, self.head[:8], ""):
            with self.subTest(revision=revision), self.assertRaisesRegex(ValueError, "revision mismatch"):
                self.verify(revision=revision)

    def test_wrong_release_checkout(self):
        with self.assertRaisesRegex(ValueError, "checkout is not"):
            self.verify(release=True)

    def test_stale_audit_revision_or_tag(self):
        for key, value in (("revision", self.head), ("release", "v2026.11.2")):
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, "pinned receipt"):
                self.matrix = dict(self.original, **{key: value})
                self.verify()

    def test_tampered_receipt(self):
        with patch.object(Path, "read_bytes", return_value=b"{}"):
            with self.assertRaisesRegex(ValueError, "receipt digest mismatch"):
                trace.load_receipt()

    def test_stale_reviewed_file_digest(self):
        self.matrix["source_sha256"] = "0" * 64
        with self.assertRaisesRegex(ValueError, "stale source_sha256"):
            self.verify()

    def test_dirty_source_is_rejected(self):
        real_git = trace.git

        def dirty(root, command, *args):
            if command == "diff":
                return "crates/matric-inference/src/chat_context.rs"
            return real_git(root, command, *args)

        with patch.object(trace, "git", dirty), self.assertRaisesRegex(ValueError, "differ from HEAD"):
            self.verify()

    def test_unknown_schema_or_field(self):
        for change in ({"schema": True}, {"schema": 2}, {"verified": True}):
            with self.subTest(change=change), self.assertRaises(ValueError):
                self.matrix = dict(self.original, **change)
                self.verify()

    def test_duplicate_json_key(self):
        with self.assertRaisesRegex(ValueError, "duplicate JSON key"):
            json.loads('{"owner":"#1314","owner":"#1359"}', object_pairs_hook=trace.unique_object)

    def test_missing_domain(self):
        del self.matrix["controls"]["audit-failure"]
        with self.assertRaisesRegex(ValueError, "control domains"):
            self.verify()

    def test_empty_or_malformed_links(self):
        for key in (*trace.LINKS, "profiles", "jobs", "gaps"):
            for value in (None, [], [""]):
                with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                    self.control[key] = value
                    self.verify()
                self.setUp()

    def test_broken_file_links(self):
        for key in trace.LINKS:
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, "missing, untracked"):
                self.control[key][0] = "crates/missing.rs#foo"
                self.verify()
            self.setUp()

    def test_unsafe_paths(self):
        for path in ("/outside", "../escape", "docs/../Cargo.toml", "a//b", "./local", "a\\b"):
            with self.subTest(path=path), self.assertRaisesRegex(ValueError, "unsafe path"):
                trace.check_path(path)

    def test_broken_symbol_and_test_names(self):
        for key in ("implementation", "tests", "negative_tests"):
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, f"broken {key} declaration"):
                self.control[key][0] += "_typo"
                self.verify()
            self.setUp()

    def test_rust_helper_or_comment_is_not_a_test(self):
        for data in (b"fn wrong() {}", b"// #[test]\nfn wrong() {}", b"#[test]\nfn wrong_suffix() {}"):
            self.assertFalse(trace.rust_symbol(data, "wrong", test=True))
        self.assertTrue(trace.rust_symbol(b"#[sqlx::test(migrations = false)]\nasync fn ok() {}", "ok", True))

    def test_python_test_requires_matching_class_and_method(self):
        src = b"class Real:\n    def test_case(self): pass\n    def helper(self): pass"
        for name in ("Wrong.test_case", "Real.test", "Real.helper", "test_case"):
            self.assertFalse(trace.python_symbol(src, name, True))
        self.assertTrue(trace.python_symbol(src, "Real.test_case", True))

    def test_repeated_negative_test(self):
        self.control["negative_tests"] = self.control["tests"]
        with self.assertRaisesRegex(ValueError, "repeated negative"):
            self.verify()

    def test_removed_gap_or_false_verification(self):
        for domain in trace.DOMAINS:
            with self.subTest(domain=domain), self.assertRaisesRegex(ValueError, "invalid status"):
                self.matrix["controls"][domain]["gaps"][0]["status"] = "verified"
                self.verify()
            self.setUp()
        self.matrix["controls"]["hosted-authorization-rls"]["gaps"].pop(0)
        with self.assertRaisesRegex(ValueError, "missing open issues"):
            self.verify()

    def test_missing_owner_wrong_issue_and_blank_reason(self):
        for row in (self.control["gaps"][0], self.matrix["unlinked"][0]):
            for key, value in (("owner", None), ("owner", "#615"), ("owner", "TBD"), ("reason", "  ")):
                with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                    with patch.dict(row, {key: value}):
                        self.verify()
            with patch.dict(row), self.assertRaisesRegex(ValueError, "owner"):
                del row["owner"]
                self.verify()

    def test_incorrect_untracked_claim(self):
        self.matrix["unlinked"][0]["status"] = "untracked"
        with self.assertRaisesRegex(ValueError, "tracking state"):
            self.verify()

    def test_wrong_job_or_profile(self):
        for key, value in (("jobs", ["lint"]), ("profiles", ["community"])):
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, "wrong"):
                with patch.dict(self.control, {key: value}):
                    self.verify()

    def test_job_command_must_belong_to_that_job(self):
        workflow = "  build:\n    name: Build\n  lint:\n    name: Lint\n    run: |\n      cargo test\n"
        with self.assertRaisesRegex(ValueError, "missing CI job or command"):
            trace.check_jobs(workflow, {"build": {"name": "Build", "command": "cargo test"}})


if __name__ == "__main__":
    unittest.main()
