"""Validate the Docker builder's Bookworm package lock and its use at build time."""

from __future__ import annotations

import hashlib
import json
import re
from pathlib import Path

LOCK = Path("docker/builder-packages.json")
BUILDER = Path("build/Dockerfile.builder")
POOL = "https://download.docker.com/linux/debian/dists/bookworm/pool/stable"
VERSION_ARGS = {
    "docker-ce-cli": "DOCKER_CLI_VERSION",
    "docker-buildx-plugin": "DOCKER_BUILDX_VERSION",
}
TARGETS = {(arch, pkg) for arch in ("amd64", "arm64") for pkg in VERSION_ARGS}


def check_artifacts(artifacts: object, dockerfile: str, errors: list[str]) -> None:
    if not isinstance(artifacts, list):
        errors.append(f"{LOCK}: artifacts must be an array")
        return

    remaining = TARGETS.copy()
    checksums: set[str] = set()
    for index, item in enumerate(artifacts):
        label = f"{LOCK}: artifacts[{index}]"
        if not isinstance(item, dict):
            errors.append(f"{label} must be an object")
            continue
        arch, pkg = item.get("architecture"), item.get("package")
        if not isinstance(arch, str) or not isinstance(pkg, str) or (arch, pkg) not in remaining:
            errors.append(f"{label} unsupported or duplicate architecture/package")
            continue
        remaining.remove((arch, pkg))
        checksum = item.get("sha256")
        if not isinstance(checksum, str) or not re.fullmatch(r"[0-9a-f]{64}", checksum):
            errors.append(f"{label}.sha256 must be a lowercase SHA-256 digest")
        elif checksum in checksums:
            errors.append(f"{label}.sha256 duplicates another package")
        else:
            checksums.add(checksum)
        version = item.get("version")
        epoch = "5:" if pkg == "docker-ce-cli" else ""
        if not isinstance(version, str) or not re.fullmatch(
            epoch + r"[0-9]+\.[0-9]+\.[0-9]+-1~debian\.12~bookworm", version
        ):
            errors.append(f"{label}.version must be an exact Bookworm package version")
            continue
        arg = VERSION_ARGS[pkg]
        if re.findall(rf"(?m)^ARG {arg}=(.*)$", dockerfile) != [version]:
            errors.append(f"{label}.version does not match {BUILDER} {arg}")
        filename = f"{pkg}_{version.removeprefix(epoch)}_{arch}.deb"
        if item.get("url") != f"{POOL}/{arch}/{filename}":
            errors.append(f"{label}.url does not match the Bookworm package and architecture")
    for arch, pkg in sorted(remaining):
        errors.append(f"{LOCK}: missing {arch} {pkg}")


def check_install(dockerfile: str, digest: str, errors: list[str]) -> None:
    # The Dockerfile consumes the lock directly. Its digest binds every URL and
    # package checksum, including those for the architecture CI isn't building.
    instructions = [
        "ARG TARGETARCH",
        f"RUN --mount=type=bind,source={LOCK},target=/builder-packages.json",
        "set -eu;",
        f'echo "{digest}  /builder-packages.json" | sha256sum -c -;',
        'case "$TARGETARCH" in amd64|arm64)',
        'for package in docker-ce-cli docker-buildx-plugin; do',
        '--arg arch "$TARGETARCH" --arg pkg "$package"',
        '.architecture == $arch and .package == $pkg',
        'jq -er .url',
        'jq -er .sha256',
        'jq -er .version',
        'docker-ce-cli) test "$version" = "$DOCKER_CLI_VERSION"',
        'docker-buildx-plugin) test "$version" = "$DOCKER_BUILDX_VERSION"',
        '"$url" -o "$package.deb"',
        'echo "$sha256  $package.deb" | sha256sum -c -;',
        'test "$(dpkg-deb -f "$package.deb" Package)" = "$package"',
        'test "$(dpkg-deb -f "$package.deb" Version)" = "$version"',
        'test "$(dpkg-deb -f "$package.deb" Architecture)" = "$TARGETARCH"',
        'dpkg -i docker-ce-cli.deb docker-buildx-plugin.deb',
        '> /usr/share/fortemi/builder-third-party-packages.tsv',
    ]
    active = "\n".join(line for line in dockerfile.splitlines() if not line.lstrip().startswith("#"))
    offset = 0
    for instruction in instructions:
        start = active.find(instruction, offset)
        if start == -1:
            errors.append(f"{BUILDER}: lock or installation drift, expected {instruction}")
            break
        offset = start + len(instruction)
    if "download.docker.com" in active or "docker.list" in active:
        errors.append(f"{BUILDER}: use only the locked Docker package URLs")


def verify_builder_packages(root: Path, errors: list[str]) -> dict | None:
    try:
        raw = (root / LOCK).read_bytes()
        lock = json.loads(raw)
        dockerfile = (root / BUILDER).read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as error:
        errors.append(f"{LOCK}: cannot read builder package inputs: {error}")
        return None
    if not isinstance(lock, dict):
        errors.append(f"{LOCK}: root must be an object")
        return None
    for field in ("owner", "rollback", "review_evidence"):
        if not isinstance(lock.get(field), str) or not lock[field].strip():
            errors.append(f"{LOCK}: {field} must be a non-empty string")
    if lock.get("update_cadence_days") != 90:
        errors.append(f"{LOCK}: expected a 90-day review cadence")
        return None
    check_artifacts(lock.get("artifacts"), dockerfile, errors)
    check_install(dockerfile, hashlib.sha256(raw).hexdigest(), errors)
    return lock
