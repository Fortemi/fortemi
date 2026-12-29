"""Local-only custody controls and an actual disposable PostgreSQL run for #1358."""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from contextlib import nullcontext
from pathlib import Path
from unittest.mock import patch

from scripts.dfir import fixture, rehearsal

ROOT = Path(__file__).resolve().parents[1]
COMMAND = [sys.executable, "-B", "-m", "scripts.dfir.rehearsal"]


def cli(*args):
    return subprocess.run(
        [*COMMAND, *args], cwd=ROOT, capture_output=True, text=True, timeout=90,
        env={**os.environ, "PGSERVICE": "invalid-fixture-service", "PGHOST": "/no/socket",
             "DATABASE_URL": "invalid-fixture-url", "PGOPTIONS": "--invalid-option"},
    )


class CustodyTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.bundle = Path(tmp.name) / "case"
        with patch.object(rehearsal, "collect", return_value=nullcontext(fixture.expected())):
            self.pin = rehearsal.acquire(self.bundle)
        self.manifest = self.bundle / rehearsal.MANIFEST
        self.audit = self.bundle / "audit.json"
        self.receipt = json.loads(self.manifest.read_bytes())

    def rewrite(self, path, data):
        path.chmod(0o600)
        path.write_bytes(data)
        path.chmod(0o400)

    def replace_manifest(self):
        data = rehearsal.encode(self.receipt)
        self.rewrite(self.manifest, data)
        return rehearsal.digest(data)

    def test_wrong_external_digest(self):
        with self.assertRaisesRegex(ValueError, "manifest digest"):
            rehearsal.verify(self.bundle, "0" * 64)

    def test_missing_and_additional_sources(self):
        extra = self.bundle / "extra"
        extra.touch()
        with self.assertRaisesRegex(ValueError, "inventory"):
            rehearsal.verify(self.bundle, self.pin)
        extra.unlink()
        self.audit.unlink()
        with self.assertRaisesRegex(ValueError, "inventory"):
            rehearsal.verify(self.bundle, self.pin)

    def test_changed_source_fails_fixity(self):
        self.rewrite(self.audit, self.audit.read_bytes() + b" ")
        with self.assertRaisesRegex(ValueError, "source mismatch"):
            rehearsal.verify(self.bundle, self.pin)

    def test_rehashed_foreign_reordered_missing_or_sensitive_rows_fail(self):
        a, b = json.loads(self.audit.read_bytes())
        for rows in ([b, a], [a], [a, a], [a, {**b, "tenant_id": fixture.OTHER}],
                     [a, {**b, "body": "synthetic canary"}]):
            with self.subTest(rows=rows):
                data = rehearsal.encode(rows)
                self.rewrite(self.audit, data)
                self.receipt["sources"]["audit.json"] = rehearsal.describe(data)
                with self.assertRaisesRegex(ValueError, "unexpected or reordered"):
                    rehearsal.verify(self.bundle, self.replace_manifest())

    def test_custody_order_checked_even_with_new_pin(self):
        self.receipt["custody"][0]["utc"] = "2099-12-31T23:59:59.000000Z"
        with self.assertRaisesRegex(ValueError, "custody order"):
            rehearsal.verify(self.bundle, self.replace_manifest())

    def test_rehashed_boundary_claims_rejected(self):
        for key in ("worm", "tamper_evident", "authenticity_proven", "independent_custody"):
            with self.subTest(key=key):
                self.receipt["boundary"][key] = True
                with self.assertRaises(ValueError):
                    rehearsal.verify(self.bundle, self.replace_manifest())
                self.receipt["boundary"][key] = False
        self.receipt["boundary"]["unverified_external_controls"] = []
        with self.assertRaises(ValueError):
            rehearsal.verify(self.bundle, self.replace_manifest())

    def test_writable_and_linked_sources_rejected(self):
        self.audit.chmod(0o600)
        with self.assertRaises(ValueError):
            rehearsal.verify(self.bundle, self.pin)
        self.audit.chmod(0o400)
        original = self.audit.rename(self.bundle.parent / "original")
        self.audit.symlink_to(original)
        with self.assertRaises(ValueError):
            rehearsal.verify(self.bundle, self.pin)

    def test_existing_destination_preserved(self):
        before = self.manifest.read_bytes()
        with self.assertRaises(FileExistsError):
            rehearsal.acquire(self.bundle)
        self.assertEqual(self.manifest.read_bytes(), before)
        rehearsal.verify(self.bundle, self.pin)

    def test_diagnostics_do_not_echo_untrusted_fields(self):
        self.receipt["actor"] = (
            "Bearer CANARY password SQL ERROR /tmp/foo https://a.invalid mail@example.invalid prompt"
        )
        result = cli("verify", self.bundle, "--sha256", self.replace_manifest())
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout, "")
        self.assertEqual(result.stderr, "FAIL synthetic rehearsal | check prerequisites, destination and fixity\n")

    def test_no_external_source_or_database_override(self):
        result = cli("run", self.bundle, "--database-url", "CANARY")
        self.assertEqual(result.returncode, 2)
        self.assertNotIn("CANARY", result.stderr)

    def test_replay_needs_no_database(self):
        with patch.object(subprocess, "run", side_effect=AssertionError("external process")):
            rows = rehearsal.verify(self.bundle, self.pin)
        self.assertEqual([row["utc"][-3:-1] for row in rows], [f"{i:02}" for i in range(1, 9)])
        self.assertTrue(all(row["tenant_id"] == fixture.TENANT for row in rows))
        self.assertTrue(all(row["deployment"] == fixture.DEPLOYMENT for row in rows))


class DatabaseTests(unittest.TestCase):
    def test_migration_drift_stops_before_sql(self):
        with patch.object(fixture, "MIGRATION_SHA256", "0" * 64):
            with self.assertRaisesRegex(ValueError, "migration changed"):
                fixture.prepare(lambda sql: self.fail("SQL ran"))

    def test_export_rejects_changed_table(self):
        fingerprints = iter(["a" * 64, "b" * 64])
        counts = iter(["1", "2", "0"])

        def query(sql, role=None, denied=False):
            if sql == fixture.FINGERPRINT:
                return next(fingerprints)
            if fixture.COUNT in sql:
                return next(counts)
            return ""

        with self.assertRaisesRegex(ValueError, "audit source changed"):
            fixture.retrieve(query)

    def test_real_rls_acquisition_and_offline_replay(self):
        with tempfile.TemporaryDirectory() as tmp:
            bundle = Path(tmp) / "case"
            run = cli("run", bundle)
            self.assertEqual(run.returncode, 0, run.stderr)
            self.assertEqual(run.stderr, "")
            pin = run.stdout.splitlines()[0].split()[-1]
            before = {p.name: p.read_bytes() for p in bundle.iterdir()}
            self.assertEqual(pin, rehearsal.digest(before["manifest.json"]))
            self.assertNotIn(fixture.OTHER.encode(), b"".join(before.values()))
            self.assertEqual(len(json.loads(before["audit.json"])), 2)
            replay = cli("verify", bundle, "--sha256", pin)
            self.assertEqual(replay.returncode, 0, replay.stderr)
            self.assertEqual(replay.stderr, "")
            self.assertIn("8 verified events", replay.stdout)
            self.assertIn("auth.decision RejectOperation", replay.stdout)
            self.assertIn("system.dependency DegradeWithAlert", replay.stdout)
            self.assertIn("auth.decision Denied", replay.stdout)
            self.assertEqual(replay.stdout.count(fixture.JOB), 2)
            self.assertEqual(before, {p.name: p.read_bytes() for p in bundle.iterdir()})


if __name__ == "__main__":
    unittest.main()
