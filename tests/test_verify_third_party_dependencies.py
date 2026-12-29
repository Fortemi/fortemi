from __future__ import annotations

import datetime as dt
import hashlib
import importlib.util
import json
import shutil
import tempfile
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts" / "ci" / "verify-third-party-dependencies.py"
SPEC = importlib.util.spec_from_file_location(
    "verify_third_party_dependencies",
    SCRIPT,
)
assert SPEC is not None and SPEC.loader is not None
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)
# Historical inventory as of the November 28 review. These tests check
# validity on that date only. Run the verifier CLI without a clock override
# for live readiness (including expiry and review cadence).
FIXTURE_DATE = dt.date(2026, 11, 28)


class ThirdPartyDependencyTests(unittest.TestCase):
    def test_repository_passes_as_of_fixture_date(self) -> None:
        self.assertEqual(MODULE.verify(ROOT, today=FIXTURE_DATE), [])

    def test_review_date_boundary(self) -> None:
        with self.fixture_root() as root:
            path = root / MODULE.MANIFEST
            manifest = json.loads(path.read_text(encoding="utf-8"))
            entries = [manifest, manifest["images"][0], manifest["package_feeds"][0]]
            for offset in (0, 1):
                with self.subTest(days_after_evaluation=offset):
                    for entry in entries:
                        entry["reviewed_at"] = (FIXTURE_DATE + dt.timedelta(days=offset)).isoformat()
                    path.write_text(json.dumps(manifest), encoding="utf-8")
                    errors = MODULE.verify(root, today=FIXTURE_DATE)
                    self.assertEqual(len(errors), offset * len(entries), errors)
                    for error in errors:
                        self.assertIn("reviewed_at is in the future", error)

    def test_november_receipt_matches_retained_pinned_manifests(self) -> None:
        directory = ROOT / "docs/evidence/container-dependency-review-20261128"
        receipt = json.loads((directory / "receipt.json").read_text(encoding="utf-8"))
        self.assertEqual(len(receipt["results"]), 11)
        for result in receipt["results"]:
            with self.subTest(image=result["id"]):
                raw = (directory / f"{result['id']}.manifest.json").read_bytes()
                digest = "sha256:" + hashlib.sha256(raw).hexdigest()
                self.assertEqual(digest, result["manifestSha256"])
                self.assertEqual(digest, result["reference"].split("@")[-1])

    def test_disabled_autoheal_is_absent_from_inventory_and_compose(self) -> None:
        manifest = json.loads((ROOT / MODULE.MANIFEST).read_text(encoding="utf-8"))
        self.assertFalse(any("autoheal" in image["tag"] for image in manifest["images"]))
        compose = (ROOT / "docker-compose.bundle.yml").read_text(encoding="utf-8")
        self.assertNotRegex(compose, r"(?m)^  autoheal:")
        self.assertNotIn("FORTEMI_AUTOHEAL_IMAGE", compose)
        self.assertNotIn("/var/run/docker.sock", compose)

    def test_disabled_autoheal_digest_cannot_be_reintroduced_unreviewed(self) -> None:
        with self.fixture_root() as root:
            compose = root / "docker-compose.bundle.yml"
            compose.write_text(
                compose.read_text(encoding="utf-8")
                + "\n  autoheal:\n    image: willfarrell/autoheal:1.2.0"
                + "@sha256:31f580ef0279eaced5b38d631b08c474d70d8403c1c2fdd6ddcf2e879d5f3f7c\n",
                encoding="utf-8",
            )

            errors = MODULE.verify(root, today=FIXTURE_DATE)

            self.assertIn("digest is absent", "\n".join(errors))
            self.assertIn("willfarrell/autoheal:1.2.0", "\n".join(errors))

    def test_unreviewed_mutable_compose_image_is_rejected(self) -> None:
        with self.fixture_root() as root:
            compose = root / "docker-compose.bundle.yml"
            compose.write_text(
                compose.read_text(encoding="utf-8")
                + "\n  injected:\n    image: attacker/example:latest\n",
                encoding="utf-8",
            )

            errors = MODULE.verify(root, today=FIXTURE_DATE)

            self.assertIn("mutable or unreviewed", "\n".join(errors))
            self.assertIn("attacker/example:latest", "\n".join(errors))

    def test_generated_dependency_trees_are_ignored(self) -> None:
        with self.fixture_root() as root:
            for directory in ("target/build/dependency", "node_modules/dependency"):
                dockerfile = root / directory / "Dockerfile"
                dockerfile.parent.mkdir(parents=True, exist_ok=True)
                dockerfile.write_text("FROM attacker/example:latest\n", encoding="utf-8")

            self.assertEqual(MODULE.verify(root, today=FIXTURE_DATE), [])

    def test_platform_flag_does_not_hide_the_base_image(self) -> None:
        with self.fixture_root() as root:
            dockerfile = root / "Dockerfile.cross"
            dockerfile.write_text(
                "FROM --platform=$BUILDPLATFORM attacker/example:latest AS builder\n",
                encoding="utf-8",
            )

            errors = "\n".join(MODULE.verify(root, today=FIXTURE_DATE))

            self.assertIn("attacker/example:latest", errors)
            self.assertNotIn("--platform", errors)

    def test_unknown_digest_is_rejected(self) -> None:
        with self.fixture_root() as root:
            compose = root / "docker-compose.bundle.yml"
            compose.write_text(
                compose.read_text(encoding="utf-8")
                + "\n  injected:\n    image: example.invalid/image:1"
                + "@sha256:" + "a" * 64 + "\n",
                encoding="utf-8",
            )

            errors = MODULE.verify(root, today=FIXTURE_DATE)

            self.assertIn("digest is absent", "\n".join(errors))

    def test_fortemi_namespace_lookalike_is_rejected(self) -> None:
        with self.fixture_root() as root:
            compose = root / "docker-compose.bundle.yml"
            compose.write_text(
                compose.read_text(encoding="utf-8")
                + "\n  injected:\n"
                + "    image: registry.invalid/fortemi/fortemi:latest\n",
                encoding="utf-8",
            )

            errors = MODULE.verify(root, today=FIXTURE_DATE)

            self.assertIn("mutable or unreviewed", "\n".join(errors))
            self.assertIn("registry.invalid", "\n".join(errors))

    def test_manifest_digest_drift_is_rejected(self) -> None:
        with self.fixture_root() as root:
            manifest_path = root / MODULE.MANIFEST
            manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
            manifest["images"][0]["digest"] = "sha256:" + "b" * 64
            manifest_path.write_text(json.dumps(manifest), encoding="utf-8")

            errors = MODULE.verify(root, today=FIXTURE_DATE)

            self.assertIn("must end with its digest", "\n".join(errors))

    def test_malformed_manifest_values_fail_with_diagnostics(self) -> None:
        with self.fixture_root() as root:
            manifest_path = root / MODULE.MANIFEST
            manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
            manifest["images"][0]["id"] = []
            manifest["images"][0]["immutable_reference"] = []
            manifest_path.write_text(json.dumps(manifest), encoding="utf-8")

            errors = MODULE.verify(root, today=FIXTURE_DATE)
            output = "\n".join(errors)

            self.assertIn(".id must be a non-empty string", output)
            self.assertIn(".immutable_reference must end with its digest", output)

    def test_unreviewed_external_package_feed_is_rejected(self) -> None:
        with self.fixture_root() as root:
            dockerfile = root / "build" / "Dockerfile.builder"
            dockerfile.write_text(
                dockerfile.read_text(encoding="utf-8")
                + '\nRUN echo "deb https://packages.example.invalid stable main"\n',
                encoding="utf-8",
            )

            errors = MODULE.verify(root, today=FIXTURE_DATE)

            self.assertIn("external package feed is unreviewed", "\n".join(errors))

    def test_stale_review_and_expired_exception_are_rejected(self) -> None:
        with self.fixture_root() as root:
            manifest_path = root / MODULE.MANIFEST
            manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
            manifest["images"][0]["reviewed_at"] = "2025-01-01"
            manifest["package_feeds"][0]["exception_expires"] = (FIXTURE_DATE - dt.timedelta(days=1)).isoformat()
            manifest_path.write_text(json.dumps(manifest), encoding="utf-8")

            errors = MODULE.verify(root, today=FIXTURE_DATE)
            output = "\n".join(errors)

            self.assertIn("review is stale", output)
            self.assertIn("exception is expired", output)

    def test_retired_llamacpp_namespace_is_rejected(self) -> None:
        with self.fixture_root() as root:
            compose = root / "docker-compose.llamacpp.yml"
            compose.write_text(
                compose.read_text(encoding="utf-8").replace(
                    "ghcr.io/ggml-org/llama.cpp:server@",
                    "ghcr.io/ggerganov/llama.cpp:server@",
                ),
                encoding="utf-8",
            )

            errors = MODULE.verify(root, today=FIXTURE_DATE)

            self.assertIn("digest is absent", "\n".join(errors))
            self.assertIn("ggerganov", "\n".join(errors))

    def test_shell_harness_digest_drift_is_rejected(self) -> None:
        with self.fixture_root() as root:
            script = root / "scripts/test-keycloak-reference-realm.sh"
            script.write_text(script.read_text().replace(
                "sha256:ff4257d0d64efbe99ed1ddfaf07765cc3c36dc7518bf8324d41961327f441c54",
                "sha256:" + "a" * 64,
            ))
            errors = MODULE.verify(root, today=FIXTURE_DATE)
            self.assertIn("digest is absent", "\n".join(errors))
            self.assertIn("surfaces mismatch", "\n".join(errors))

    def fixture_root(self):
        temporary = tempfile.TemporaryDirectory()
        root = Path(temporary.name)
        manifest = json.loads((ROOT / MODULE.MANIFEST).read_text(encoding="utf-8"))
        surfaces = {
            surface
            for image in manifest["images"]
            for surface in image["surfaces"]
        }
        surfaces.update(feed["surface"] for feed in manifest["package_feeds"])
        for surface in surfaces:
            source = ROOT / surface
            target = root / surface
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(source, target)
        manifest_target = root / MODULE.MANIFEST
        manifest_target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(ROOT / MODULE.MANIFEST, manifest_target)
        return FixtureDirectory(temporary, root)


class FixtureDirectory:
    def __init__(self, temporary: tempfile.TemporaryDirectory, root: Path):
        self.temporary = temporary
        self.root = root

    def __enter__(self) -> Path:
        return self.root

    def __exit__(self, *args) -> None:
        self.temporary.cleanup()


if __name__ == "__main__":
    unittest.main()
