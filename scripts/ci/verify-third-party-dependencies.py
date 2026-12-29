#!/usr/bin/env python3
"""Verify reviewed third-party container and package-feed inputs."""

from __future__ import annotations

import argparse
import datetime as dt
import json
import re
import sys
from pathlib import Path
from typing import Any

# Support both direct execution and loading this script by path in tests.
sys.path.insert(0, str(Path(__file__).resolve().parent))
from builder_packages import LOCK, verify_builder_packages


MANIFEST = Path("docker/third-party-dependencies.json")
DIGEST = re.compile(r"^sha256:[0-9a-f]{64}$")
# A leading --platform flag (cross-compiling builder stages) is not the image.
FROM = re.compile(r"^\s*FROM\s+(?:--platform=\S+\s+)?([^\s]+)", re.IGNORECASE | re.MULTILINE)
COMPOSE_IMAGE = re.compile(r"^\s*image:\s*(\S.*?)\s*$", re.MULTILINE)
DEFAULT_VALUE = re.compile(r"\$\{[^{}]*:-([^{}]*)\}")
URL = re.compile(r"https://[A-Za-z0-9._~:/?#\[\]@!$&'()*+,;=%-]+")
REQUIRED_IMAGE_FIELDS = {
    "id",
    "tag",
    "digest",
    "immutable_reference",
    "role",
    "privilege_boundary",
    "source_class",
    "upstream",
    "surfaces",
    "reviewed_at",
    "update_cadence_days",
    "rollback",
    "mirror_policy",
}
REQUIRED_FEED_FIELDS = {
    "id",
    "url",
    "role",
    "surface",
    "verification",
    "key_fingerprint",
    "version_policy",
    "sbom_evidence",
    "reviewed_at",
    "update_cadence_days",
    "rollback",
    "exception_owner",
    "exception_expires",
}
EXCLUDED_SCAN_PARTS = {".git", "node_modules", "target"}


def is_scannable(path: Path) -> bool:
    return not EXCLUDED_SCAN_PARTS.intersection(path.parts)


def parse_date(value: Any, label: str, errors: list[str]) -> dt.date | None:
    try:
        return dt.date.fromisoformat(str(value))
    except ValueError:
        errors.append(f"{label} must be an ISO date")
        return None


def resolve_defaults(value: str) -> str:
    previous = ""
    while previous != value:
        previous = value
        value = DEFAULT_VALUE.sub(lambda match: match.group(1), value)
    return value


def normalize_reference(reference: str) -> str:
    if reference.startswith("docker.io/library/"):
        return reference.removeprefix("docker.io/library/")
    if reference.startswith("docker.io/"):
        return reference.removeprefix("docker.io/")
    return reference


def dockerfiles(root: Path) -> list[Path]:
    return sorted(
        {
            path
            for pattern in ("Dockerfile*", "**/Dockerfile*")
            for path in root.glob(pattern)
            if path.is_file() and is_scannable(path.relative_to(root))
        }
    )


def compose_files(root: Path) -> list[Path]:
    return sorted(
        {
            path
            for pattern in ("*compose*.yml", "*compose*.yaml", "**/*compose*.yml", "**/*compose*.yaml")
            for path in root.glob(pattern)
            if path.is_file() and is_scannable(path.relative_to(root))
        }
    )


def load_manifest(root: Path, errors: list[str]) -> dict[str, Any] | None:
    path = root / MANIFEST
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as error:
        errors.append(f"{MANIFEST}: cannot read structured manifest: {error}")
        return None
    if not isinstance(data, dict):
        errors.append(f"{MANIFEST}: root must be an object")
        return None
    return data


def validate_review(
    item: dict[str, Any],
    label: str,
    today: dt.date,
    errors: list[str],
) -> None:
    reviewed = parse_date(item.get("reviewed_at"), f"{label}.reviewed_at", errors)
    if reviewed is not None and reviewed > today:
        errors.append(f"{label}.reviewed_at is in the future relative to {today}")
    cadence = item.get("update_cadence_days")
    if not isinstance(cadence, int) or cadence <= 0:
        errors.append(f"{label}.update_cadence_days must be a positive integer")
    elif reviewed is not None and (today - reviewed).days > cadence:
        errors.append(f"{label} review is stale")


def verify_postgis(root: Path, lock: Any, errors: list[str]) -> None:
    """Check both self-contained installs against the signed-index artifact pins."""
    version = lock.get("version") if isinstance(lock, dict) else None
    hashes = lock.get("sha256") if isinstance(lock, dict) else None
    if not isinstance(version, str) or not re.fullmatch(r"[0-9][0-9a-zA-Z.+~-]*", version):
        errors.append("postgis_artifacts.version must be an exact package version")
        return
    if (not isinstance(hashes, dict) or set(hashes) != {"amd64", "arm64", "scripts"}
            or not all(isinstance(h, str) and re.fullmatch("[0-9a-f]{64}", h) for h in hashes.values())):
        errors.append("postgis_artifacts.sha256 requires amd64, arm64 and scripts hashes")
        return

    required = [
        "RUN rm /etc/apt/sources.list.d/pgdg.list \\",
        '&& echo \'Acquire::Retries "0";\' > /etc/apt/apt.conf.d/99fortemi-no-retries \\',
        "RUN <<'POSTGIS'",
        "set -eu",
        f"version={version}",
        "pool=https://apt-archive.postgresql.org/pub/repos/apt/pool/main/p/postgis",
        "arch=$(dpkg --print-architecture)",
        f"amd64) digest={hashes['amd64']} ;;",
        f"arm64) digest={hashes['arm64']} ;;",
        '*) echo "Unsupported PostGIS architecture: $arch" >&2; exit 1 ;;',
        f"scripts_digest={hashes['scripts']}",
        "binary=postgresql-18-postgis-3_${version}_${arch}.deb",
        "scripts=postgresql-18-postgis-3-scripts_${version}_all.deb",
        '/usr/lib/apt/apt-helper download-file "$pool/$binary" "$binary" "SHA256:$digest"',
        '/usr/lib/apt/apt-helper download-file "$pool/$scripts" "$scripts" "SHA256:$scripts_digest"',
        'apt-get install -y --no-install-recommends "./$binary" "./$scripts"',
        "POSTGIS",
    ]
    for surface in ("Dockerfile.bundle", "build/Dockerfile.testdb"):
        path = root / surface
        if not path.is_file():
            errors.append(f"{surface}: missing PostGIS install surface")
            continue
        text = path.read_text(encoding="utf-8")
        lines = iter(line.strip() for line in text.splitlines())
        if not all(step in lines for step in required):
            errors.append(f"{surface}: reviewed PostGIS artifact pins or install steps drifted")
        if "pgdg-archive" in text or "postgresql-18-postgis-3=" in text:
            errors.append(f"{surface}: mutable PostGIS feed installation is forbidden")


def verify(root: Path, *, today: dt.date | None = None) -> list[str]:
    root = root.resolve()
    today = today or dt.date.today()
    errors: list[str] = []
    manifest = load_manifest(root, errors)
    if manifest is None:
        return errors

    if manifest.get("schema_version") != 1:
        errors.append(f"{MANIFEST}: schema_version must be 1")
    reviewed = parse_date(manifest.get("reviewed_at"), "manifest.reviewed_at", errors)
    if reviewed is not None and reviewed > today:
        errors.append(f"manifest.reviewed_at is in the future relative to {today}")
    images = manifest.get("images")
    feeds = manifest.get("package_feeds")
    internal_patterns = manifest.get("internal_image_patterns")
    if not isinstance(images, list) or not images:
        errors.append(f"{MANIFEST}: images must be a non-empty array")
        return errors
    if not isinstance(feeds, list):
        errors.append(f"{MANIFEST}: package_feeds must be an array")
        return errors
    if not isinstance(internal_patterns, list):
        errors.append(f"{MANIFEST}: internal_image_patterns must be an array")
        return errors

    verify_postgis(root, manifest.get("postgis_artifacts"), errors)

    immutable_to_item: dict[str, dict[str, Any]] = {}
    declared_surfaces: dict[str, set[str]] = {}
    ids: set[str] = set()
    for index, item in enumerate(images):
        label = f"images[{index}]"
        if not isinstance(item, dict):
            errors.append(f"{label} must be an object")
            continue
        missing = sorted(REQUIRED_IMAGE_FIELDS - item.keys())
        if missing:
            errors.append(f"{label} missing fields: {', '.join(missing)}")
            continue
        identifier = item["id"]
        if not isinstance(identifier, str) or not identifier:
            errors.append(f"{label}.id must be a non-empty string")
        elif identifier in ids:
            errors.append(f"{label}.id is duplicated: {identifier}")
        else:
            ids.add(identifier)
        digest = item["digest"]
        immutable = item["immutable_reference"]
        if not isinstance(digest, str) or not DIGEST.fullmatch(digest):
            errors.append(f"{label}.digest must be a sha256 digest")
        if (
            not isinstance(immutable, str)
            or "@sha256:" not in immutable
            or not immutable.endswith(f"@{digest}")
        ):
            errors.append(f"{label}.immutable_reference must end with its digest")
        elif normalize_reference(str(item["tag"])) != immutable.rsplit("@", 1)[0]:
            errors.append(f"{label}.tag does not match immutable_reference")
        if isinstance(immutable, str):
            if immutable in immutable_to_item:
                errors.append(f"{label}.immutable_reference is duplicated")
            immutable_to_item[immutable] = item
        surfaces = item["surfaces"]
        if not isinstance(surfaces, list) or not surfaces:
            errors.append(f"{label}.surfaces must be a non-empty array")
            surfaces = []
        if isinstance(immutable, str):
            declared_surfaces[immutable] = set(map(str, surfaces))
        if not isinstance(item["privilege_boundary"], list) or not item["privilege_boundary"]:
            errors.append(f"{label}.privilege_boundary must be a non-empty array")
        for field in ("role", "source_class", "upstream", "rollback", "mirror_policy"):
            if not isinstance(item[field], str) or not item[field].strip():
                errors.append(f"{label}.{field} must be a non-empty string")
        validate_review(item, label, today, errors)

    internal_references = [
        item.get("contains")
        for item in internal_patterns
        if isinstance(item, dict) and isinstance(item.get("contains"), str)
    ]
    if len(internal_references) != len(internal_patterns):
        errors.append("internal_image_patterns entries require a string contains field")

    found_surfaces: dict[str, set[str]] = {
        immutable: set() for immutable in immutable_to_item
    }

    def classify(reference: str, surface: str) -> None:
        normalized = normalize_reference(reference)
        if any(
            normalized == internal or normalized.startswith(f"{internal}:")
            for internal in internal_references
        ):
            return
        item = immutable_to_item.get(normalized)
        if item is None:
            if "@sha256:" not in normalized:
                errors.append(
                    f"{surface}: third-party image is mutable or unreviewed: {normalized}"
                )
            else:
                errors.append(
                    f"{surface}: third-party image digest is absent from {MANIFEST}: "
                    f"{normalized}"
                )
            return
        found_surfaces[normalized].add(surface)

    for path in dockerfiles(root):
        relative = str(path.relative_to(root))
        text = path.read_text(encoding="utf-8")
        for reference in FROM.findall(text):
            classify(reference, relative)

    for path in compose_files(root):
        relative = str(path.relative_to(root))
        text = path.read_text(encoding="utf-8")
        for raw in COMPOSE_IMAGE.findall(text):
            classify(resolve_defaults(raw), relative)

    # Workflow images normally live in ci/digests.txt. Node also supplies
    # the test toolchain, so check its CI pins against the reviewed inventory.
    for pattern in (".gitea/workflows/*.y*ml", "scripts/ci/*.py", "scripts/ci/*.sh"):
        for path in root.glob(pattern):
            for reference in re.findall(
                r"(?<![\w/-])node:[0-9][\w.-]*(?:@sha256:[0-9a-f]+)?",
                path.read_text(encoding="utf-8"),
            ):
                classify(reference, str(path.relative_to(root)))

    # CI-only images can be pinned in shell harnesses rather than Dockerfiles.
    # Verify every explicitly declared shell surface against the same manifest.
    shell_surfaces = {surface for surfaces in declared_surfaces.values()
                      for surface in surfaces if surface.endswith(".sh")}
    for surface in sorted(shell_surfaces):
        path = root / surface
        if not path.is_file():
            errors.append(f"declared shell surface does not exist: {surface}")
            continue
        for reference in re.findall(r"[A-Za-z0-9._:/-]+@sha256:[0-9a-f]{64}",
                                    path.read_text(encoding="utf-8")):
            classify(reference, surface)

    for immutable, expected in declared_surfaces.items():
        found = found_surfaces.get(immutable, set())
        if found != expected:
            errors.append(
                f"{MANIFEST}: {immutable} surfaces mismatch; "
                f"expected={sorted(expected)} found={sorted(found)}"
            )

    locks = manifest.get("related_package_lock_manifests")
    if not isinstance(locks, list) or not any(
        isinstance(item, dict) and item.get("path") == str(LOCK) for item in locks
    ):
        errors.append(f"{MANIFEST}: missing builder lock reference {LOCK}")
    lock = verify_builder_packages(root, errors)
    if lock is not None:
        validate_review(lock, str(LOCK), today, errors)

    feed_urls: dict[str, dict[str, Any]] = {}
    for index, item in enumerate(feeds):
        label = f"package_feeds[{index}]"
        if not isinstance(item, dict):
            errors.append(f"{label} must be an object")
            continue
        if item.get("id") == "docker-debian-ci":
            errors.append(f"{label}: docker-debian-ci is retired")
        missing = sorted(REQUIRED_FEED_FIELDS - item.keys())
        if missing:
            errors.append(f"{label} missing fields: {', '.join(missing)}")
            continue
        url = item["url"]
        if not isinstance(url, str) or not url.startswith("https://"):
            errors.append(f"{label}.url must be an HTTPS URL")
            continue
        if item["id"] == "pgdg-archive-postgis" or url.startswith("https://apt-archive.postgresql.org/"):
            errors.append(f"{label}: retired PGDG archive feed is forbidden")
        if url in feed_urls:
            errors.append(f"{label}.url is duplicated")
        feed_urls[url] = item
        surface = root / str(item["surface"])
        surface_text = ""
        if not surface.is_file():
            errors.append(f"{label}.surface does not exist: {item['surface']}")
        else:
            surface_text = surface.read_text(encoding="utf-8")
            if url not in surface_text:
                errors.append(
                    f"{label}.surface does not contain the reviewed feed URL"
                )
        fingerprint = str(item["key_fingerprint"])
        if not re.fullmatch(r"[0-9A-F]{40,64}", fingerprint):
            errors.append(f"{label}.key_fingerprint must be uppercase hex")
        for field in (
            "role",
            "verification",
            "version_policy",
            "sbom_evidence",
            "rollback",
            "exception_owner",
        ):
            if not isinstance(item[field], str) or not item[field].strip():
                errors.append(f"{label}.{field} must be a non-empty string")
        if surface_text and fingerprint not in surface_text:
            errors.append(f"{label}.surface does not verify the reviewed fingerprint")
        validate_review(item, label, today, errors)
        expires = parse_date(
            item["exception_expires"],
            f"{label}.exception_expires",
            errors,
        )
        if expires is not None and expires < today:
            errors.append(f"{label} exception is expired")

    for path in dockerfiles(root):
        relative = str(path.relative_to(root))
        for line_number, line in enumerate(
            path.read_text(encoding="utf-8").splitlines(),
            start=1,
        ):
            if "deb " not in line and "nodesource.com" not in line:
                continue
            for url in URL.findall(line):
                if not any(url.startswith(reviewed) for reviewed in feed_urls):
                    errors.append(
                        f"{relative}:{line_number}: external package feed is "
                        f"unreviewed: {url}"
                    )

    return errors


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("root", nargs="?", default=".")
    args = parser.parse_args()

    errors = verify(Path(args.root))
    if errors:
        print("Third-party dependency verification failed:", file=sys.stderr)
        for error in errors:
            print(f"- {error}", file=sys.stderr)
        return 1

    print("Third-party dependency verification passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
