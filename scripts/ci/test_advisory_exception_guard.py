"""Regression tests for the Cargo advisory exception gate."""

import argparse
from contextlib import redirect_stderr, redirect_stdout
from datetime import date, datetime, timedelta, timezone
import importlib.util
import io
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location(
    "advisory_guard", Path(__file__).with_name("advisory-exception-guard.py")
)
guard = importlib.util.module_from_spec(spec)
spec.loader.exec_module(guard)


class AdvisoryGuardTests(unittest.TestCase):
    def setUp(self):
        self.expiry = date(2026, 12, 15)
        self.entry = {
            "id": "RUSTSEC-2026-0001",
            "package": "some-dependency",
            "versions": {"workspace": ["1.0.0"], "auth": ["1.0.1"]},
            "configs": ["audit", "deny", "auth-deny"],
            "owner": "maintainers",
            "issue": 1357,
            "expires": self.expiry,
            "scope": "Synthetic workspace and auth builds",
            "approval": "test reference",
            "reason": "Synthetic reviewed test policy.",
        }
        self.configured = {self.entry["id"]: set(self.entry["configs"])}
        self.locks = {
            "workspace": [{"name": "some-dependency", "version": "1.0.0"}],
            "auth": [{"name": "some-dependency", "version": "1.0.1"}],
        }

    def verify(self, days=15):
        return guard.check_exception(
            self.entry, self.configured, self.locks, self.expiry - timedelta(days=days)
        )

    def test_exclusive_expiry_and_warning_boundaries(self):
        self.assertIsNone(self.verify(15))
        self.assertIn("14 day(s)", self.verify(14))
        self.assertIn("1 day(s)", self.verify(1))
        for days in (0, -1):
            with self.subTest(days=days), self.assertRaisesRegex(ValueError, "expired"):
                self.verify(days)

    def test_default_clock_uses_utc_midnight(self):
        midnight = datetime(2026, 12, 15, tzinfo=timezone.utc)
        for instant, expected in (
            (midnight - timedelta(microseconds=1), self.expiry - timedelta(days=1)),
            (midnight, self.expiry),
        ):
            with self.subTest(instant=instant), patch.object(guard, "datetime") as clock:
                clock.now.return_value = instant
                with patch.object(guard, "check", return_value=([], [])) as check:
                    with redirect_stdout(io.StringIO()):
                        self.assertEqual(guard.main([]), 0)
                    clock.now.assert_called_once_with(timezone.utc)
                    self.assertEqual(check.call_args.args[1], expected)

    def test_replay_accepts_only_calendar_dates(self):
        self.assertEqual(guard.parse_day("2026-12-15"), self.expiry)
        for value in ("20261215", "2026-W51-2", "2026-02-29", "2026-12-15T00:00Z"):
            with self.subTest(value=value), self.assertRaises((argparse.ArgumentTypeError, ValueError)):
                guard.parse_day(value)

    def test_missing_inputs_fail_closed(self):
        with patch.object(guard, "check", side_effect=FileNotFoundError("missing lock")):
            with redirect_stderr(io.StringIO()) as errors:
                self.assertEqual(guard.main(["--today", "2026-12-14"]), 1)
            self.assertIn("missing lock", errors.getvalue())

    def test_workspace_and_auth_versions_cannot_drift(self):
        self.locks["auth"].append({"name": "some-dependency", "version": "1.0.2"})
        with self.assertRaisesRegex(ValueError, "auth lockfile versions drifted"):
            self.verify()

    def test_stale_exception_is_rejected(self):
        self.locks["workspace"].clear()
        with self.assertRaisesRegex(ValueError, "workspace lockfile versions drifted"):
            self.verify()

    def test_scanner_must_cover_a_lock_containing_the_package(self):
        self.locks["auth"].clear()
        del self.entry["versions"]["auth"]
        with self.assertRaisesRegex(ValueError, "stale auth-deny"):
            self.verify()

    def test_exact_nonempty_package_versions_only(self):
        for versions in ([], ["*"], ["^1.0"], ["1.0.0", "1.0.0"], ["1.0.1"]):
            with self.subTest(versions=versions), self.assertRaises(ValueError):
                self.entry["versions"]["workspace"] = versions
                self.verify()

    def test_unrecognized_config_or_lock_fails(self):
        self.entry["versions"]["other"] = ["1.0.0"]
        with self.assertRaisesRegex(ValueError, "invalid lockfile scope"):
            self.verify()
        del self.entry["versions"]["other"]
        self.entry["configs"].append("other")
        self.configured[self.entry["id"]].add("other")
        with self.assertRaisesRegex(ValueError, "scanner configs"):
            self.verify()

    def test_cargo_audit_scope_includes_auth_lock_even_without_auth_deny(self):
        self.entry["configs"] = ["audit"]
        self.configured[self.entry["id"]] = {"audit"}
        del self.entry["versions"]["auth"]
        with self.assertRaisesRegex(ValueError, "auth lockfile versions drifted"):
            self.verify()

    def test_scope_cannot_change_unilaterally(self):
        self.entry["configs"].remove("deny")
        with self.assertRaisesRegex(ValueError, "scanner configs do not match"):
            self.verify()

    def test_reason_owner_and_real_date_are_mandatory(self):
        for key, value, message in (
            ("owner", " ", "missing owner"),
            ("reason", "", "missing reason"),
            ("approval", "", "missing approval"),
            ("scope", "", "missing scope"),
            ("issue", True, "positive tracker issue"),
            ("expires", "2026-12-15", "expected a TOML date"),
            ("expires", datetime(2026, 12, 15), "expected a TOML date"),
        ):
            with self.subTest(field=key):
                previous, self.entry[key] = self.entry[key], value
                with self.assertRaisesRegex(ValueError, message):
                    self.verify()
                self.entry[key] = previous

    def test_yank_is_specific_to_exact_version(self):
        self.entry.update(
            id="some-dependency@1.0.0", configs=["deny"], versions={"workspace": ["1.0.0"]}
        )
        self.configured = {self.entry["id"]: {"deny"}}
        self.locks["workspace"].append({"name": "some-dependency", "version": "1.0.3"})
        self.assertIsNone(self.verify())
        self.locks["workspace"].pop(0)
        with self.assertRaisesRegex(ValueError, "does not match workspace lockfile"):
            self.verify()

    def test_inventory_and_scanner_parity(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            for name, (path, _) in guard.CONFIGS.items():
                filename = root / path
                filename.parent.mkdir(parents=True, exist_ok=True)
                ignores = '["RUSTSEC-2026-0001"]' if name == "audit" else "[]"
                filename.write_text(f"[advisories]\nignore = {ignores}\n", encoding="utf-8")
            for path in guard.LOCKFILES.values():
                (root / path).write_text("package = []\n", encoding="utf-8")
            (root / ".cargo/advisory-exceptions.toml").write_text("exception = []\n", encoding="utf-8")
            _, errors = guard.check(root, self.expiry)
            self.assertEqual(errors, ["RUSTSEC-2026-0001: ignore missing from inventory"])

            policy = root / ".cargo/advisory-exceptions.toml"
            entry = """[[exception]]
id = "RUSTSEC-2026-0001"
package = "some-dependency"
versions = { workspace = ["1.0.0"] }
configs = ["audit"]
owner = "maintainers"
issue = 1357
scope = "workspace"
approval = "test reference"
expires = 2026-12-16
reason = "test"
"""
            (root / "Cargo.lock").write_text(
                '[[package]]\nname = "some-dependency"\nversion = "1.0.0"\n', encoding="utf-8"
            )
            policy.write_text(entry, encoding="utf-8")
            warnings, errors = guard.check(root, self.expiry)
            self.assertEqual(errors, [])
            self.assertEqual(len(warnings), 1)

            policy.write_text(entry * 2, encoding="utf-8")
            _, errors = guard.check(root, self.expiry)
            self.assertEqual(errors, ["RUSTSEC-2026-0001: duplicate policy entry"])

            policy.write_text(entry, encoding="utf-8")
            audit = root / ".cargo/audit.toml"
            audit.write_text('[advisories]\nignore = []\n', encoding="utf-8")
            _, errors = guard.check(root, self.expiry)
            self.assertIn("scanner configs do not match", errors[0])

            audit.write_text(
                '[advisories]\nignore = ["RUSTSEC-2026-0001", "RUSTSEC-2026-0001"]\n',
                encoding="utf-8",
            )
            with self.assertRaisesRegex(ValueError, "duplicate"):
                guard.check(root, self.expiry)


if __name__ == "__main__":
    unittest.main()
