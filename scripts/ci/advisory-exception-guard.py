#!/usr/bin/env python3
"""Reject expired, untracked or lockfile-drifted Cargo suppressions before scanning."""

import argparse
from datetime import date, datetime, timezone
from pathlib import Path
import re
import sys
import tomllib

CONFIGS = {
    "audit": (".cargo/audit.toml", ("workspace", "auth")),
    "deny": ("deny.toml", ("workspace",)),
    "auth-deny": ("tests/fortemi-auth-consumer/deny.toml", ("auth",)),
}
LOCKFILES = {
    "workspace": "Cargo.lock",
    "auth": "tests/fortemi-auth-consumer/Cargo.lock",
}
FIELDS = {
    "id", "package", "versions", "configs", "owner", "issue", "expires",
    "reason", "scope", "approval",
}
RUSTSEC = re.compile(r"RUSTSEC-[0-9]{4}-[0-9]{4,}")
PACKAGE = re.compile(r"[A-Za-z0-9_-]+")
VERSION = re.compile(r"[0-9]+\.[0-9]+\.[0-9]+(?:[-+][A-Za-z0-9.+-]+)?")


def read_toml(path):
    with path.open("rb") as stream:
        return tomllib.load(stream)


def unique_strings(value, label, *, required=False):
    if not isinstance(value, list) or not all(isinstance(item, str) for item in value):
        raise ValueError(f"{label}: expected an array of strings")
    result = set(value)
    if len(result) != len(value) or (required and not result):
        raise ValueError(f"{label}: duplicate or missing values")
    return result


def inventory(root):
    """Map each configured ignore to the scanner config(s) that carry it."""
    configured = {}
    for name, (filename, _) in CONFIGS.items():
        ignores = read_toml(root / filename)["advisories"].get("ignore", [])
        for entry in unique_strings(ignores, filename):
            configured.setdefault(entry, set()).add(name)
    return configured


def check_exception(entry, configured, locks, today):
    if not isinstance(entry, dict) or entry.keys() != FIELDS:
        raise ValueError("invalid exception fields")
    key = entry["id"]
    package = entry["package"]
    if not isinstance(key, str) or not isinstance(package, str) or not PACKAGE.fullmatch(package):
        raise ValueError("invalid exception identity")
    for field in ("owner", "reason", "scope", "approval"):
        if not isinstance(entry[field], str) or not entry[field].strip():
            raise ValueError(f"{key}: missing {field}")
    if type(entry["issue"]) is not int or entry["issue"] < 1:
        raise ValueError(f"{key}: expected a positive tracker issue number")
    expires = entry["expires"]
    if type(expires) is not date:
        raise ValueError(f"{key}: expected a TOML date for expires")

    config_scope = unique_strings(entry["configs"], f"{key} configs", required=True)
    if not config_scope <= CONFIGS.keys() or config_scope != configured.get(key):
        raise ValueError(f"{key}: scanner configs do not match inventory (untracked or stale)")
    # A shared cargo-audit ignore also covers future additions to the auth lock.
    lock_scope = {lock for name in config_scope for lock in CONFIGS[name][1]}
    versions = entry["versions"]
    if not isinstance(versions, dict) or not versions or not versions.keys() <= lock_scope:
        raise ValueError(f"{key}: invalid lockfile scope")
    for name, values in versions.items():
        exact = unique_strings(values, f"{key} {name} versions", required=True)
        if not all(VERSION.fullmatch(value) for value in exact):
            raise ValueError(f"{key}: requires exact package versions")

    if RUSTSEC.fullmatch(key):
        for config in sorted(config_scope):
            if versions.keys().isdisjoint(CONFIGS[config][1]):
                raise ValueError(f"{key}: stale {config} ignore outside lockfile scope")
        for name in sorted(lock_scope):
            resolved = {p["version"] for p in locks[name] if p["name"] == package}
            if set(versions.get(name, ())) != resolved:
                raise ValueError(
                    f"{key}: {name} lockfile versions drifted for {package}, "
                    f"expected {versions.get(name, [])}, found {sorted(resolved)}"
                )
    else:
        # cargo-deny can exempt one exact yanked version without exempting any
        # other versions of the same package in the graph.
        if "audit" in config_scope or any(len(values) != 1 for values in versions.values()):
            raise ValueError(f"{key}: invalid yanked-package scope")
        for name in sorted(lock_scope):
            if name not in versions:
                raise ValueError(f"{key}: missing exact yanked package version in {name}")
            version = versions[name][0]
            if key != f"{package}@{version}" or not any(
                p["name"] == package and p["version"] == version for p in locks[name]
            ):
                raise ValueError(f"{key}: exact yanked package does not match {name} lockfile")

    remaining = (expires - today).days
    if remaining <= 0:
        raise ValueError(f"{key}: expired {expires} UTC; review Fortemi #{entry['issue']}")
    if remaining <= 14:
        return f"{key}: expires in {remaining} day(s), {expires} UTC (Fortemi #{entry['issue']})"
    return None


def check(root, today):
    configured = inventory(root)
    locks = {name: read_toml(root / path)["package"] for name, path in LOCKFILES.items()}
    policy = read_toml(root / ".cargo/advisory-exceptions.toml")
    if policy.keys() != {"exception"} or not isinstance(policy["exception"], list):
        raise ValueError("expected one exception array")
    seen, warnings, errors = set(), [], []
    for entry in policy["exception"]:
        try:
            warning = check_exception(entry, configured, locks, today)
        except ValueError as error:
            errors.append(str(error))
        else:
            if warning:
                warnings.append(warning)
        key = entry.get("id") if isinstance(entry, dict) else None
        if isinstance(key, str):
            if key in seen:
                errors.append(f"{key}: duplicate policy entry")
            seen.add(key)
    errors.extend(f"{key}: ignore missing from inventory" for key in sorted(configured.keys() - seen))
    return warnings, errors


def parse_day(value):
    if not re.fullmatch(r"[0-9]{4}-[0-9]{2}-[0-9]{2}", value):
        raise argparse.ArgumentTypeError("expected YYYY-MM-DD")
    return date.fromisoformat(value)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--today", type=parse_day, metavar="YYYY-MM-DD",
        help="Replay a UTC calendar date locally. CI uses the current UTC date.",
    )
    args = parser.parse_args(argv)
    root = Path(__file__).resolve().parents[2]
    today = args.today or datetime.now(timezone.utc).date()
    try:
        warnings, errors = check(root, today)
    except (OSError, KeyError, TypeError, ValueError, AttributeError) as error:
        warnings, errors = [], [f"invalid policy input: {error}"]
    for warning in warnings:
        print(f"Advisory exception guard: WARNING: {warning}", file=sys.stderr)
    for error in errors:
        print(f"Advisory exception guard: FAIL: {error}", file=sys.stderr)
    if errors:
        return 1
    print("Advisory exception guard: PASS (inventory, lock scope and expiry)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
