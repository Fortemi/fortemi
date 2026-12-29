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
# Historical inventory as of the December 29 review. These tests check
# validity on that date only. Run the verifier CLI without a clock override
# for live readiness (including expiry and review cadence).
FIXTURE_DATE = dt.date(2026, 12, 29)


def package_feed() -> dict:
    """Exercise exception policy independently of the retired production feeds."""
    return {
        "id": "example", "url": "https://packages.example.invalid",
        "surface": "Dockerfile.bundle", "role": "test",
        "verification": "signed index", "key_fingerprint": "A" * 40,
        "version_policy": "exact", "sbom_evidence": "package list",
        "reviewed_at": FIXTURE_DATE.isoformat(), "update_cadence_days": 30,
        "rollback": "restore image", "exception_owner": "test",
        "exception_expires": FIXTURE_DATE.isoformat(),
    }


def add_package_feed(root: Path, manifest: dict) -> dict:
    feed = package_feed()
    manifest["package_feeds"].append(feed)
    with (root / feed["surface"]).open("a", encoding="utf-8") as surface:
        surface.write(f"\n# {feed['url']} {feed['key_fingerprint']}\n")
    return feed


class ThirdPartyDependencyTests(unittest.TestCase):
    # Keep the declaration shared with the historical release traceability map.
    def test_current_repository_passes(self) -> None:
        """Check the current inventory against its fixed review date."""
        self.assertEqual(MODULE.verify(ROOT, today=FIXTURE_DATE), [])

    def test_shipped_node_runtime_matches_digest_manifest(self) -> None:
        tag = "node:24-bookworm-slim"
        rows = (ROOT / "ci/digests.txt").read_text(encoding="utf-8").splitlines()
        pins = [row.split()[2] for row in rows if row.split()[:2] == ["container", tag]]
        self.assertEqual(len(pins), 1)
        for filename in ("Dockerfile.bundle", "Dockerfile.mcp"):
            with self.subTest(filename=filename):
                sources = MODULE.FROM.findall((ROOT / filename).read_text(encoding="utf-8"))
                self.assertEqual([ref for ref in sources if ref.startswith("node:")], [f"{tag}@{pins[0]}"])

    def test_node_ci_pins_match_review_and_local_version(self) -> None:
        images = json.loads((ROOT / MODULE.MANIFEST).read_text())["images"]
        reviewed = {image["immutable_reference"]: image for image in images}
        version = (ROOT / ".nvmrc").read_text().strip()
        self.assertRegex(version, r"^24\.\d+\.\d+$")
        rows = [line.split() for line in (ROOT / "ci/digests.txt").read_text().splitlines()]
        for suffix in ("", "-bookworm-slim"):
            tag = f"node:24{suffix}"
            [pin] = [row for row in rows if row[:2] == ["container", tag]]
            self.assertEqual(pin[3], version + suffix)
            image = reviewed[f"{tag}@{pin[2]}"]
            if suffix:
                self.assertEqual(image["role"], "runtime-and-ci-builder")
                self.assertCountEqual(image["surfaces"], ["Dockerfile.bundle", "Dockerfile.mcp", "build/Dockerfile.builder"])
            else:
                self.assertEqual(image["role"], "ci-only")

    def test_unreviewed_node_workflow_is_rejected(self) -> None:
        with self.fixture_root() as root:
            workflow = root / ".gitea/workflows/unreviewed.yml"
            workflow.write_text("container: node:24\n")
            errors = MODULE.verify(root, today=FIXTURE_DATE)
            self.assertIn("unreviewed.yml: third-party image is mutable", "\n".join(errors))

    def test_review_date_boundary(self) -> None:
        with self.fixture_root() as root:
            path = root / MODULE.MANIFEST
            manifest = json.loads(path.read_text(encoding="utf-8"))
            feed = add_package_feed(root, manifest)
            entries = [manifest, manifest["images"][0], feed]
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
            self.assertEqual(manifest["package_feeds"], [])
            feed = add_package_feed(root, manifest)
            feed["exception_expires"] = (FIXTURE_DATE - dt.timedelta(days=1)).isoformat()
            manifest_path.write_text(json.dumps(manifest), encoding="utf-8")

            errors = MODULE.verify(root, today=FIXTURE_DATE)
            output = "\n".join(errors)

            self.assertIn("review is stale", output)
            self.assertIn("exception is expired", output)

    def test_retired_docker_feed_is_rejected(self) -> None:
        with self.fixture_root() as root:
            path = root / MODULE.MANIFEST
            manifest = json.loads(path.read_text())
            manifest["package_feeds"].append({"id": "docker-debian-ci"})
            path.write_text(json.dumps(manifest))
            errors = MODULE.verify(root, today=FIXTURE_DATE)
            self.assertIn("docker-debian-ci is retired", "\n".join(errors))

    def test_builder_lock_checksum_drift_is_rejected(self) -> None:
        with self.fixture_root() as root:
            path = root / MODULE.LOCK
            lock = json.loads(path.read_text())
            artifact = next(a for a in lock["artifacts"] if a["architecture"] == "arm64")
            artifact["sha256"] = "a" * 64
            path.write_text(json.dumps(lock, indent=2) + "\n")

            errors = MODULE.verify(root, today=FIXTURE_DATE)
            self.assertIn("lock or installation drift", "\n".join(errors))

    def test_builder_dockerfile_version_and_checksum_checks_are_required(self) -> None:
        with self.fixture_root() as root:
            path = root / "build/Dockerfile.builder"
            original = path.read_text()
            for old, new, error in (
                ("ARG DOCKER_CLI_VERSION=", "ARG DOCKER_CLI_VERSION=6:", "DOCKER_CLI_VERSION"),
                ("ARG DOCKER_BUILDX_VERSION=", "ARG DOCKER_BUILDX_VERSION=1:", "DOCKER_BUILDX_VERSION"),
                ('echo "$sha256  $package.deb" | sha256sum -c -', "true", "installation drift"),
            ):
                with self.subTest(old=old):
                    path.write_text(original.replace(old, new))
                    self.assertIn(error, "\n".join(MODULE.verify(root, today=FIXTURE_DATE)))

    def test_builder_lock_requires_exact_bookworm_artifacts(self) -> None:
        with self.fixture_root() as root:
            path = root / MODULE.LOCK
            original = path.read_text()
            for field, value, expected in (
                ("sha256", "bad", ".sha256 must be"),
                ("url", "https://example.invalid/a.deb", ".url does not match"),
                ("version", "9.9.9-1~debian.12~bookworm", ".version does not match"),
                ("architecture", "ppc64le", "unsupported or duplicate"),
                ("package", None, "unsupported or duplicate"),
            ):
                with self.subTest(field=field):
                    lock = json.loads(original)
                    artifact = next(a for a in lock["artifacts"] if a["package"] == "docker-buildx-plugin")
                    artifact[field] = value
                    path.write_text(json.dumps(lock))
                    self.assertIn(expected, "\n".join(MODULE.verify(root, today=FIXTURE_DATE)))

    def test_builder_lock_missing_duplicate_and_stale_are_rejected(self) -> None:
        with self.fixture_root() as root:
            path = root / MODULE.LOCK
            lock = json.loads(path.read_text())
            lock["artifacts"][-1] = lock["artifacts"][0]
            lock["reviewed_at"] = "2025-01-01"
            path.write_text(json.dumps(lock))
            errors = "\n".join(MODULE.verify(root, today=FIXTURE_DATE))
            self.assertIn("unsupported or duplicate", errors)
            self.assertIn(f"{MODULE.LOCK}: missing", errors)
            self.assertIn(f"{MODULE.LOCK} review is stale", errors)
            path.unlink()
            self.assertIn("cannot read builder package inputs", "\n".join(MODULE.verify(root, today=FIXTURE_DATE)))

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
                "sha256:8671e6d0c04be1cbad611282a4f01180c548af08a2b028686b00245e90c24406",
                "sha256:" + "a" * 64,
            ))
            errors = MODULE.verify(root, today=FIXTURE_DATE)
            self.assertIn("digest is absent", "\n".join(errors))
            self.assertIn("surfaces mismatch", "\n".join(errors))

    def test_postgis_hashes_are_required_on_both_surfaces(self) -> None:
        for surface in ("Dockerfile.bundle", "build/Dockerfile.testdb"):
            with self.subTest(surface=surface), self.fixture_root() as root:
                lock = json.loads((root / MODULE.MANIFEST).read_text())["postgis_artifacts"]
                path = root / surface
                original = path.read_text()
                for value in [lock["version"], *lock["sha256"].values()]:
                    with self.subTest(pin=value):
                        path.write_text(original.replace(value, "0" * len(value)))
                        errors = MODULE.verify(root, today=FIXTURE_DATE)
                        self.assertIn(f"{surface}: reviewed PostGIS", "\n".join(errors))

    def test_postgis_unverified_or_mutable_install_is_rejected(self) -> None:
        for before, after in (
            ('"SHA256:$digest"', ""),
            ('"SHA256:$scripts_digest"', ""),
            ("apt-helper download-file", "apt-helper download-file --allow-unauthenticated"),
            ('"./$binary"', 'postgresql-18-postgis-3'),
            ("pgdg.list", "other.list"),
            ('Acquire::Retries "0"', 'Acquire::Retries "3"'),
            ("exit 1 ;;", "exit 0 ;;"),
            ("POSTGIS\n\n#", "POSTGIS\nRUN echo bookworm-pgdg-archive\n\n#"),
        ):
            with self.subTest(before=before), self.fixture_root() as root:
                path = root / "build/Dockerfile.testdb"
                path.write_text(path.read_text().replace(before, after))
                self.assertIn("PostGIS", "\n".join(MODULE.verify(root, today=FIXTURE_DATE)))

    def test_postgis_manifest_requires_a_complete_artifact_set(self) -> None:
        with self.fixture_root() as root:
            path = root / MODULE.MANIFEST
            manifest = json.loads(path.read_text())
            lock = manifest["postgis_artifacts"]
            for invalid in (None, {"version": "*"}, {**lock, "sha256": {}},
                            {**lock, "sha256": {**lock["sha256"], "arm64": "bad"}}):
                with self.subTest(lock=invalid):
                    path.write_text(json.dumps({**manifest, "postgis_artifacts": invalid}))
                    self.assertIn("postgis_artifacts", "\n".join(MODULE.verify(root, today=FIXTURE_DATE)))

    def test_pgdg_archive_exception_cannot_be_restored(self) -> None:
        with self.fixture_root() as root:
            path = root / MODULE.MANIFEST
            manifest = json.loads(path.read_text())
            feed = {**package_feed(), "id": "pgdg-archive-postgis",
                    "url": "https://apt-archive.postgresql.org/pub/repos/apt"}
            manifest["package_feeds"].append(feed)
            path.write_text(json.dumps(manifest))
            self.assertIn("retired PGDG archive", "\n".join(MODULE.verify(root, today=FIXTURE_DATE)))

    def fixture_root(self):
        temporary = tempfile.TemporaryDirectory()
        root = Path(temporary.name)
        manifest = json.loads((ROOT / MODULE.MANIFEST).read_text(encoding="utf-8"))
        surfaces = {
            surface
            for image in manifest["images"]
            for surface in image["surfaces"]
        }
        surfaces.add(str(MODULE.LOCK))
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
