"""Create and replay strictly offline Fortemi assurance packages."""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tomllib

from jsonschema import Draft202012Validator

ROOT = Path(__file__).resolve().parents[2]
SCHEMA = json.loads((ROOT / "contracts/assurance/1.0.0/manifest.schema.json").read_bytes())
VALIDATOR = Draft202012Validator(SCHEMA)
FIELDS = SCHEMA["properties"]
MATRIX = FIELDS["controls"]["properties"]
REQUIRED = set(FIELDS["controls"]["required"]) - {"physical-media"}
REFERENCE = "ede15f684b0303530f28587281b30e6ee45643784de73ae19aa6397f5ce534d9"
FIXTURES = {
    "intact": b"fortemi-synthetic-image-v1\n",
    "altered": b"fortemi-synthetic-image-v1!\n",
    "skip": b"fortemi-synthetic-image-v1\n",
}


def git_output(*args):
    return subprocess.check_output(
        ["git", "--no-lazy-fetch", *args], cwd=ROOT, stderr=subprocess.DEVNULL, timeout=5
    ).decode().strip()


def build_manifest(fixture):
    if fixture not in FIXTURES:
        raise ValueError
    source = git_output("rev-parse", "--verify", "HEAD")
    cargo = tomllib.loads(git_output("show", f"{source}:Cargo.toml"))
    digest = hashlib.sha256(FIXTURES[fixture]).hexdigest()
    actual = "skipped" if fixture == "skip" else ("match" if digest == REFERENCE else "mismatch")
    controls = {key: cell["const"].copy() for key, cell in MATRIX.items() if "const" in cell}
    controls["fixture-integrity"] = next(
        case["const"].copy() for case in MATRIX["fixture-integrity"]["oneOf"]
        if case["const"]["actual"] == actual
    )
    manifest = {
        **{key: field["const"] for key, field in FIELDS.items() if "const" in field},
        "source_commit": source,
        "workspace_release": cargo["workspace"]["package"]["version"],
        "fixture_image_sha256": digest,
        "command": f"python3 scripts/assurance/evidence.py generate PACKAGE {fixture}",
        "inputs": {"fixture": fixture},
        "controls": controls,
    }
    if not VALIDATOR.is_valid(manifest):
        raise ValueError
    return manifest


def blockers(controls):
    return sorted(key for key in REQUIRED if controls.get(key, {}).get("status") != "PASSED")


def serialize(manifest):
    return (json.dumps(manifest, indent=2, sort_keys=True) + "\n").encode()


def write_once(path, data):
    with path.open("xb") as stream:
        stream.write(data)
    path.chmod(0o444)


def generate(package, fixture):
    data = serialize(build_manifest(fixture))
    digest = hashlib.sha256(data).hexdigest()
    package.mkdir(mode=0o700)
    write_once(package / "manifest.json", data)
    write_once(package / "manifest.sha256", (digest + "  manifest.json\n").encode())
    return digest


def verify(package, pinned):
    # Pin outside the package. A replaceable checksum alone cannot prove custody.
    if package.is_symlink() or {p.name for p in package.iterdir()} != {"manifest.json", "manifest.sha256"}:
        raise ValueError
    for path in package.iterdir():
        if path.is_symlink() or not path.is_file() or path.stat().st_size > 32768:
            raise ValueError
    data = (package / "manifest.json").read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    if pinned != digest or (package / "manifest.sha256").read_bytes() != (digest + "  manifest.json\n").encode():
        raise ValueError
    manifest = json.loads(data)
    if not VALIDATOR.is_valid(manifest):
        raise ValueError
    # Byte equality also rejects duplicate keys, hidden text and inconsistent results.
    if data != serialize(build_manifest(manifest["inputs"]["fixture"])):
        raise ValueError
    return manifest


class RedactedParser(argparse.ArgumentParser):
    def error(self, message):
        super().error("invalid assurance arguments")


def main(argv):
    parser = RedactedParser(description=__doc__)
    parser.add_argument("action", choices=["generate", "verify", "gate"])
    parser.add_argument("package", type=Path)
    parser.add_argument("fixture_or_digest")
    args = parser.parse_args(argv)
    try:
        if args.action == "generate":
            print(generate(args.package, args.fixture_or_digest))
            return 0
        manifest = verify(args.package, args.fixture_or_digest)
        blocked = blockers(manifest["controls"])
        print("Synthetic package verified. Blocked controls:", ", ".join(blocked))
        if args.action == "gate":
            # This profile has no authority to certify a deployment, even after policy drift.
            print("BLOCKED: synthetic evidence only")
            return 1
        return 0
    except (ValueError, OSError, subprocess.SubprocessError, RecursionError):
        print("Rejected assurance input or package", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
