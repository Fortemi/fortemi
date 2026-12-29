"""Exercise runner preflight and remote teardown with local fake tools."""

import os
from pathlib import Path
import subprocess
import tempfile
import textwrap
import unittest

CI = Path(__file__).resolve().parent
WORKFLOW = (CI.parents[1] / ".gitea/workflows/suite-platform-contract.yml").read_text()


class Isolation(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.env = dict(os.environ, PATH=f"{self.root}:/usr/bin:/bin",
                        TEST_ROOT=str(self.root),
                        SUITE_PLATFORM_WORK_ROOT=str(self.root / "work"))
        self.env.pop("SUITE_PLATFORM_MANAGED_DATABASE_URL", None)

    def stub(self, name, script):
        tool = self.root / name
        tool.write_text("#!/bin/bash\n" + script + "\n")
        tool.chmod(0o755)

    def test_linux_fails_before_scratch_or_host_install(self):
        self.stub("uname", 'if [[ $1 == -s ]]; then echo Linux; else echo x86_64; fi')
        self.stub("pkg-config", "exit 1")
        self.stub("ldconfig", "exit 1")
        self.stub("git", 'touch "$TEST_ROOT/git-called"')
        result = subprocess.run(
            ["bash", CI / "run-suite-platform-contract.sh", self.root / "output"],
            env=self.env, capture_output=True, text=True, timeout=10,
        )
        self.assertEqual(result.returncode, 2, result.stderr)
        for message in ("webkit2gtk-4.1", "openssl", "libnss3", "Pre-provision"):
            self.assertIn(message, result.stderr)
        for name in ("work", "output", "git-called"):
            self.assertFalse((self.root / name).exists())

    def test_no_host_package_install(self):
        for source in [WORKFLOW, *(p.read_text() for p in CI.glob("*suite*.sh"))]:
            self.assertNotRegex(source, r"\bapt(-get)?\s|brew\s+(install|upgrade|update)|--with-deps")

    def test_arm_failure_only_deletes_its_private_vm(self):
        remote = WORKFLOW.split("<<'REMOTE_SCRIPT'", 1)[1].split("\n", 1)[1]
        remote = textwrap.dedent(remote.split("\n          REMOTE_SCRIPT", 1)[0])
        remote = remote.replace("/opt/homebrew/bin:/opt/homebrew/sbin:", "")
        self.assertNotIn("legacy_colima", remote)
        self.assertNotIn("fortemi-suite-linux-arm64", remote)
        self.stub("docker", "exit 98")
        self.stub("shasum", "exit 98")
        self.stub("colima", """
            echo "$1 $2 $COLIMA_HOME $DOCKER_HOST" >> "$TEST_ROOT/events"
            if [[ $1 == start ]]; then
              mkdir "$COLIMA_HOME/$2"
              exit 42
            fi
            [[ $1 == delete ]]
        """)
        shared = self.root / "shared"
        shared.mkdir()
        self.env.update(COLIMA_HOME=str(shared), DOCKER_CONTEXT="shared")
        for suffix in ("aaaaaaaaaaaa", "bbbbbbbbbbbb"):
            root = self.root / f"s.{suffix}"
            root.mkdir()
            result = subprocess.run(
                ["bash", "-s", "--", root / "build", root / "sources", root / "out",
                 root / "archive", "unused", "rev", "7"],
                input=remote, env=self.env, capture_output=True, text=True, timeout=10,
            )
            self.assertEqual(result.returncode, 42, result.stderr)
            self.assertEqual(list(root.iterdir()), [])
            self.assertTrue(shared.is_dir())
            profile = f"suite-{suffix}"
            target = f"{profile} {root}/c unix://{root}/c/{profile}/docker.sock"
            self.assertEqual((self.root / "events").read_text().splitlines()[-2:],
                             [f"start {target}", f"delete {target}"])
