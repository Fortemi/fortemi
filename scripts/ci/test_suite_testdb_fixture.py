"""Prove the Linux test DB build context without launching Docker."""

from hashlib import sha256
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest

STAGE = Path(__file__).resolve().with_name("stage-suite-testdb-fixture.sh")
DOCKERFILE = "build/Dockerfile.testdb"
INIT_SCRIPT = "build/init-extensions.sh"


class TestSuiteTestdbFixture(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.repo = self.root / "orchestrator"
        self.repo.mkdir()
        self.context = self.root / "context"
        self.git("init", "--quiet")
        (self.repo / "build").mkdir()

    def git(self, *args):
        return subprocess.check_output(
            ["git", "-C", str(self.repo), "-c", "commit.gpgsign=false", *args], text=True
        ).strip()

    def commit(self, files):
        for path, content in files.items():
            (self.repo / path).write_bytes(content)
        self.git("add", "--", *files)
        revision = self.git(
            "-c", "user.name=Test Fixture", "-c", "user.email=fixture@example.invalid",
            "commit-tree", self.git("write-tree"), "-m", "Synthetic orchestrator fixture",
        )
        self.git("update-ref", "HEAD", revision)
        return revision

    def stage(self):
        return subprocess.run(
            ["bash", str(STAGE), str(self.repo), str(self.context)],
            capture_output=True, text=True, check=False, timeout=10,
        )

    def test_only_committed_inputs_are_staged_and_hashed(self):
        committed = {DOCKERFILE: b"# testdb recipe\n", INIT_SCRIPT: b"# extension setup\n"}
        revision = self.commit({**committed, "build/unrelated": b"not a fixture input"})
        (self.repo / DOCKERFILE).write_bytes(b"# uncommitted recipe\n")
        (self.repo / "build/untracked").touch()
        staged = self.stage()
        self.assertEqual(staged.returncode, 0, staged.stderr)
        self.assertEqual(
            {str(p.relative_to(self.context)) for p in self.context.rglob("*") if p.is_file()},
            committed.keys(),
        )
        for path, content in committed.items():
            self.assertEqual((self.context / path).read_bytes(), content)
        self.assertEqual(
            staged.stdout.splitlines(),
            [f"orchestrator_commit={revision}"]
            + [f"{sha256(content).hexdigest()}  {path}" for path, content in committed.items()],
        )

    def test_missing_committed_init_script_is_not_taken_from_worktree(self):
        self.commit({DOCKERFILE: b"# recipe\n"})
        (self.repo / INIT_SCRIPT).write_bytes(b"# untracked extension setup\n")
        staged = self.stage()
        self.assertNotEqual(staged.returncode, 0)
        self.assertEqual(staged.stdout, "")

    def test_existing_context_is_not_overwritten(self):
        self.commit({DOCKERFILE: b"# recipe\n", INIT_SCRIPT: b"# extension setup\n"})
        self.context.mkdir()
        marker = self.context / "owned-by-other-run"
        marker.write_bytes(b"existing")
        staged = self.stage()
        self.assertNotEqual(staged.returncode, 0)
        self.assertEqual(staged.stdout, "")
        self.assertEqual(list(self.context.iterdir()), [marker])
        self.assertEqual(marker.read_bytes(), b"existing")


if __name__ == "__main__":
    unittest.main()
