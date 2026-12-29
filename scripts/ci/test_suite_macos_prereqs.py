"""Exercise macOS preflight without a Mac, Homebrew or network access."""

import os
from pathlib import Path
import subprocess
import tempfile
import textwrap
import unittest


CI = Path(__file__).resolve().parent
WORKFLOW = CI.parents[1] / ".gitea/workflows/suite-platform-contract.yml"
CHECK = CI / "check-suite-macos-prereqs.sh"


class MacOSPrerequisites(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(dir=CI)
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.bin = self.root / "bin"
        self.bin.mkdir()
        self.build = self.root / "checkout"
        self.build.mkdir()
        self.archive = self.root / "output.tar.gz"
        self.archive.write_text("previous output")
        self.env = dict(
            os.environ,
            PATH=f"{self.bin}:/usr/bin:/bin",
            SUITE_PLATFORM_WORK_ROOT=str(self.root / "work"),
            TEST_ROOT=str(self.root),
            MISSING="postgis",
        )
        self.stub("uname", 'if [[ $1 == -s ]]; then echo Darwin; else echo arm64; fi')
        self.stub("git", 'echo "$@" >> "$TEST_ROOT/git.log"; exit 99')
        self.stub("brew", """
            case "$*" in
              "list --versions "*) [[ $3 != "$MISSING" ]] ;;
              "--prefix postgresql@18") echo "$TEST_ROOT" ;;
              *) exit 99 ;;
            esac
        """)
        for name in ("node", "npm", "npx", "jq", "curl", "cargo", "python3", "initdb", "pg_ctl",
                     "pg_isready", "createdb", "dropdb", "psql", "postgres"):
            self.stub(name, "exit 0")

    def stub(self, name, body):
        path = self.bin / name
        path.write_text("#!/bin/bash\n" + body + "\n")
        path.chmod(0o755)

    def run_remote(self):
        job = WORKFLOW.read_text().split("  macos-arm64:", 1)[1]
        remote_path = '"mutsu-suite:${lock_helper}.prereqs"'
        self.assertIn(f'scp -F "$SUITE_SSH/config" scripts/ci/{CHECK.name} {remote_path}', job)
        header, body = job.split("<<'REMOTE_SCRIPT'", 1)
        self.assertTrue(header.rstrip().endswith('"${lock_helper}.prereqs"'))
        script = body.split("\n", 1)[1].split("\n          REMOTE_SCRIPT", 1)[0]
        script = textwrap.dedent(script)
        # Keep the fake tools first and all temporary files inside this fixture.
        script = script.replace(
            "/Volumes/build/bt6/cargo/bin:/opt/homebrew/bin:/opt/homebrew/sbin:", ""
        )
        script = script.replace("/Volumes/build/tmp", str(self.root))
        return subprocess.run(
            ["bash", "-s", "--", self.build, self.archive, "unused", "rev", "1", CHECK],
            input=script, env=self.env, capture_output=True, text=True,
        )

    def assert_untouched(self, result, missing):
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn(missing, result.stderr)
        self.assertTrue(self.build.is_dir())
        self.assertEqual(self.archive.read_text(), "previous output")
        self.assertFalse((self.root / "git.log").exists())

    def test_old_node_fails_before_cleanup_or_checkout(self):
        self.stub("node", "exit 1")
        self.assert_untouched(self.run_remote(), "Node.js 24+ required")

    def test_missing_formula_fails_before_cleanup_or_checkout(self):
        self.assert_untouched(self.run_remote(), "Homebrew formula: postgis")

    def test_missing_executable_fails_before_cleanup_or_checkout(self):
        self.env["MISSING"] = ""
        (self.bin / "initdb").unlink()
        self.assert_untouched(self.run_remote(), "/bin/initdb")

    def test_ready_host_rejects_existing_build_directory(self):
        self.env["MISSING"] = ""
        result = self.run_remote()
        self.assertNotEqual(result.returncode, 0)
        self.assertTrue(self.build.is_dir())
        self.assertFalse((self.root / "git.log").exists())

    def test_ready_host_reaches_git_init(self):
        self.build.rmdir()
        self.env["MISSING"] = ""
        result = self.run_remote()
        self.assertEqual(result.returncode, 99, result.stderr)
        self.assertFalse(self.build.exists())
        self.assertIn("init -q", (self.root / "git.log").read_text())

    def test_direct_runner_checks_before_creating_work_root(self):
        result = subprocess.run(
            ["bash", CI / "run-suite-platform-contract.sh", self.build],
            env=self.env, capture_output=True, text=True,
        )
        self.assert_untouched(result, "Homebrew formula: postgis")
        self.assertFalse((self.root / "work").exists())
