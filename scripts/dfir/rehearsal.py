"""Acquire and independently replay the fixed synthetic #1358 package offline."""

import argparse
import hashlib
import json
import os
import stat
import subprocess
import sys
import tempfile
from datetime import datetime, timezone
from pathlib import Path
from uuid import UUID, uuid4

from .fixture import DEPLOYMENT, MIGRATION_SHA256, TENANT, collect, expected, require

MANIFEST = "manifest.json"
BOUNDARY = {
    "synthetic_only": True,
    "storage": "append-only application storage; inserts remain possible",
    "worm": False,
    "tamper_evident": False,
    "authenticity_proven": False,
    "independent_custody": False,
    "unverified_external_controls": [
        "immutable_storage", "retention", "legal_hold", "export_authorization",
        "replication", "backups", "encryption", "key_custody",
    ],
}


def utc():
    return datetime.now(timezone.utc).isoformat(timespec="microseconds").replace("+00:00", "Z")


def encode(value):
    return (json.dumps(value, sort_keys=True, separators=(",", ":")) + "\n").encode()


def digest(data):
    return hashlib.sha256(data).hexdigest()


def write_new(path, data):
    with os.fdopen(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o400), "wb") as dest:
        dest.write(data)


def read_copy(path):
    info = path.lstat()
    require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and info.st_size < 65536,
            "expected one bounded regular file")
    require(stat.S_IMODE(info.st_mode) == 0o400, "expected a private read-only file")
    return path.read_bytes()


def manifest(case, times, files):
    return {
        "case_id": case,
        "method": "fortemi-synthetic-dfir-v1",
        "deployment": DEPLOYMENT,
        "audit_migration_sha256": MIGRATION_SHA256,
        "tenant_id": TENANT,
        "boundary": BOUNDARY,
        "database_checks": {
            "audit_rows_unchanged": True,
            "reader_denied_before_and_after_grant": True,
            "foreign_rows_visible_to_reader": 0,
            "duplicate_suppressed": True,
            "denied_writes": 2,
            "recovery_write": True,
        },
        "sources": files,
        "custody": [
            {"utc": times[0], "actor": "fixture-collector", "action": "start acquisition"},
            {"utc": times[1], "actor": "fixture-collector", "action": "seal originals"},
            {"utc": times[2], "actor": "fixture-collector", "action": "transfer copies"},
            {"utc": times[3], "actor": "fixture-receiver", "action": "verify copies"},
        ],
    }


def describe(data):
    return {"bytes": len(data), "sha256": digest(data)}


def verify(bundle, pin):
    """Check an out-of-band manifest digest before trusting any package metadata."""
    require(stat.S_ISDIR(bundle.lstat().st_mode) and stat.S_IMODE(bundle.stat().st_mode) == 0o700,
            "expected a private package directory")
    scenario = expected()
    require({p.name for p in bundle.iterdir()} == {*scenario, MANIFEST}, "wrong inventory")
    raw = read_copy(bundle / MANIFEST)
    require(digest(raw) == pin, "manifest digest mismatch")
    receipt = json.loads(raw)
    case = receipt["case_id"]
    require(str(UUID(case)) == case, "invalid case")
    times = [entry["utc"] for entry in receipt["custody"]]
    require(len(times) == 4 and times == sorted(times), "custody order")
    for timestamp in times:
        datetime.strptime(timestamp, "%Y-%m-%dT%H:%M:%S.%fZ")

    # Never use an untrusted filename as a path. Analyze only verified copies.
    copies = {name: read_copy(bundle / name) for name in scenario}
    files = {name: describe(data) for name, data in copies.items()}
    require(raw == encode(manifest(case, times, files)), "custody, scope or source mismatch")
    timeline = []
    for name, rows in scenario.items():
        require(copies[name] == encode(rows), "unexpected or reordered records")
        timeline.extend(json.loads(copies[name]))
    return sorted(timeline, key=lambda row: row["utc"])


def acquire(bundle):
    # Exclusive creation also refuses a symlink or any previous case.
    bundle.mkdir(mode=0o700)
    case = str(uuid4())
    times = [utc()]
    with tempfile.TemporaryDirectory(prefix="dfir-originals-", dir="/tmp") as tmp:
        originals = Path(tmp)
        files = {}
        with collect() as sources:
            for name, rows in sources.items():
                data = encode(rows)
                files[name] = describe(data)
                write_new(originals / name, data)
                require(describe(read_copy(originals / name)) == files[name], "seal mismatch")
            times.append(utc())
        for name, record in files.items():
            copy = read_copy(originals / name)
            require(describe(copy) == record, "acquisition mismatch")
            write_new(bundle / name, copy)
        times.append(utc())
        for name, record in files.items():
            require(describe(read_copy(bundle / name)) == record, "receipt mismatch")
        times.append(utc())
        raw = encode(manifest(case, times, files))
        write_new(bundle / MANIFEST, raw)
        pin = digest(raw)
        verify(bundle, pin)
    return pin


class SafeParser(argparse.ArgumentParser):
    def error(self, message):
        # Unsupported arguments may themselves contain sensitive values.
        self.exit(2, "FAIL invalid arguments | use --help for the synthetic-only interface\n")


def main():
    parser = SafeParser(description=__doc__, allow_abbrev=False)
    commands = parser.add_subparsers(dest="command", required=True)
    for command in ("run", "verify"):
        sub = commands.add_parser(command, allow_abbrev=False)
        sub.add_argument("bundle", type=Path)
        if command == "verify":
            sub.add_argument("--sha256", required=True)
    args = parser.parse_args()
    try:
        if args.command == "run":
            pin = acquire(args.bundle)
            print(f"PASS synthetic only | manifest SHA-256 {pin}")
            print("Reader grant revoked, audit unchanged, private cluster and staging removed.")
        else:
            timeline = verify(args.bundle, args.sha256)
            for row in timeline:
                print(row["utc"], row["request_id"], row["action"],
                      row.get("result") or row.get("outcome") or row.get("job_id", ""))
            print(f"PASS synthetic only | {len(timeline)} verified events")
        print("No WORM, tamper evidence, independent custody or retention assurance.")
        return 0
    except (OSError, ValueError, TypeError, KeyError, AttributeError, RecursionError,
            subprocess.SubprocessError):
        # Never forward raw database errors, paths or untrusted package fields.
        print("FAIL synthetic rehearsal | check prerequisites, destination and fixity", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
