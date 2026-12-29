#!/usr/bin/env python3
"""Check release evidence links offline without claiming that a test ran."""

import argparse
import ast
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DOCS = ROOT / "docs/traceability"
# Pin the reviewed external job records and index observations as one receipt.
RECEIPT_SHA256 = "d13025e72f7fad1ae30d97271f911fbdf2b45d5b9e06d2d65467a9cc5fb930e0"

# Minimum profiles, job links and open findings reviewed for this release.
DOMAINS = {
    "chat-discovery-destination": ({"community", "hosted"}, {"build"}, {"#1350"}),
    "hosted-authorization-rls": ({"hosted"}, {"build"}, {"#1136", "#1137"}),
    "fts-admission-fallback": ({"community", "hosted", "external-oidc"}, {"build"}, {"#1348"}),
    "embedding-import-recovery": ({"external-embedding"}, {"build"}, {"#1314"}),
    "shard-profiles": ({"core-v1", "record-v1", "full-v1"}, {"knowledge-shard-matrix"}, {"#1355"}),
    "dependency-policy": ({"container", "rust-workspace"}, {"lint", "audit", "deny"},
                          {"#1357", "#1364", "#1365"}),
    "audit-failure": ({"community", "hosted"}, {"build"}, {"#711"}),
}
LINKS = ("sources", "implementation", "tests", "negative_tests")
GAPS = {"missing", "unsupported", "unverified"}
EXCLUSIONS = {"excluded", "untracked", "unlinked", "misclassified", "retired"}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, f"duplicate JSON key: {key}")
        result[key] = value
    return result


def fields(obj, keys, label):
    require(isinstance(obj, dict) and obj.keys() == set(keys), f"{label}: expected fields {sorted(keys)}")


def nonempty(value, label):
    require(isinstance(value, str) and value.strip(), f"{label}: expected nonblank string")


def items(values, label):
    require(isinstance(values, list) and values, f"{label}: expected nonempty list")
    for value in values:
        nonempty(value, label)
    require(len(set(values)) == len(values), f"{label}: duplicate link")
    return set(values)


def findings(values, label, owners, excluded=False):
    require(isinstance(values, list) and values, f"{label}: missing findings")
    seen = set()
    for row in values:
        keys = {"owner", "status", "reason"}
        fields(row, keys | {"path"} if excluded else keys, label)
        nonempty(row["reason"], f"{label} reason")
        nonempty(row["status"], label)
        nonempty(row["owner"], label)
        require(row["status"] in (EXCLUSIONS if excluded else GAPS), f"{label}: invalid status")
        require(row["owner"] in owners, f"{label}: expected open issue owner in {sorted(owners)}")
        seen.add(row["owner"])
    require(seen == owners, f"{label}: missing open issues {sorted(owners - seen)}")


def git(root, *args):
    return subprocess.check_output(["git", *args], cwd=root, text=True).strip()


def check_path(path):
    nonempty(path, "path")
    require(re.fullmatch(r"[A-Za-z0-9._/-]+", path) and
            not {"", ".", ".."}.intersection(path.split("/")), f"unsafe path: {path}")


def source(root, tracked, path):
    check_path(path)
    file = root / path
    require(path in tracked and file.is_file() and file.resolve() == file,
            f"missing, untracked or indirect file: {path}")
    return file.read_bytes()


def python_symbol(data, name, test):
    nodes = ast.parse(data).body
    if test:
        cls, _, name = name.partition(".")
        if not name.startswith("test_"):
            return False
        nodes = [method for node in nodes if isinstance(node, ast.ClassDef)
                 and node.name == cls for method in node.body]
    return any(isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))
               and node.name == name for node in nodes)


def rust_symbol(data, name, test):
    # Restrict references to declarations and directly attributed test functions.
    if not re.fullmatch(r"[A-Za-z_]\w*", name):
        return False
    attribute = r"#\[(?:(?:tokio|sqlx)::)?test(?:\([^]\n]*\))?\]\s+" if test else ""
    declaration = r"(?:pub(?:\(\w+\))?\s+)?(?:async\s+)?fn\s+" + name + r"\s*[<(]"
    if not test:
        declaration = rf"(?:{declaration}|pub\s+struct\s+{name}\b)"
    return bool(re.search(r"(?m)^[ \t]*" + attribute + declaration, data.decode()))


def check_link(root, tracked, files, ref, kind):
    path, _, name = ref.partition("#")
    if path not in files:
        files[path] = source(root, tracked, path)
    if kind == "sources":
        require(path == ref, f"expected a document path: {ref}")
        return
    test = kind != "implementation"
    checker = {".py": python_symbol, ".rs": rust_symbol}.get(Path(path).suffix)
    require(checker and checker(files[path], name, test), f"broken {kind} declaration: {ref}")


def check_jobs(workflow, jobs):
    for key, job in jobs.items():
        block = re.search(rf"(?ms)^  {re.escape(key)}:\n(.*?)(?=^  \S|\Z)", workflow)
        require(block and f"    name: {job['name']}" in block[1].splitlines() and
                job["command"] in {line.strip() for line in block[1].splitlines()},
                f"missing CI job or command: {key}")


def check_controls(matrix, root, tracked):
    controls = matrix["controls"]
    fields(controls, DOMAINS, "control domains")
    files = {}
    for domain, (profiles, jobs, owners) in DOMAINS.items():
        row = controls[domain]
        fields(row, (*LINKS, "profiles", "jobs", "gaps", "requirement"), domain)
        nonempty(row["requirement"], domain)
        require(items(row["profiles"], domain) == profiles, f"{domain}: wrong profile coverage")
        require(items(row["jobs"], domain) == jobs, f"{domain}: wrong CI receipt links")
        findings(row["gaps"], domain, owners)
        for kind in LINKS:
            for ref in sorted(items(row[kind], f"{domain} {kind}")):
                check_link(root, tracked, files, ref, kind)
        require(set(row["tests"]).isdisjoint(row["negative_tests"]), f"{domain}: repeated negative test")
    return files


def exclusion_report(rows, tracked):
    findings(rows, "unlinked", {"#1359"}, excluded=True)
    report = []
    for row in rows:
        path = row["path"]
        nonempty(path, "unlinked path")
        check_path(path.removesuffix("/"))
        exists = any(p.startswith(path) for p in tracked) if path.endswith("/") else path in tracked
        require(exists == (row["status"] != "untracked"), f"incorrect tracking state: {path}")
        report.append(f"{row['status']} {path} ({row['owner']}) {row['reason']}")
    return report


def verify(root, matrix, receipt, revision="HEAD", release=False):
    fields(matrix, ("schema", "release", "revision", "source_sha256", "controls", "unlinked"), "matrix")
    require(type(matrix["schema"]) is int and matrix["schema"] == 1, "unsupported schema")
    require(matrix["release"] == receipt["release"] and matrix["revision"] == receipt["revision"],
            "release or revision does not match the pinned receipt")
    root = root.resolve()
    head = git(root, "rev-parse", "HEAD")
    require(revision in ("HEAD", head), f"revision mismatch: requested {revision}, HEAD is {head}")
    if release:
        require(head == receipt["revision"] and git(root, "rev-parse", "HEAD^{tree}") == receipt["tree"],
                f"checkout is not {receipt['release']} at {receipt['revision']}")
    tracked = set(git(root, "ls-tree", "-r", "--name-only", "HEAD").splitlines())
    workflow = receipt["workflow"]
    check_jobs(source(root, tracked, workflow).decode(), receipt["jobs"])
    files = check_controls(matrix, root, tracked)
    report = exclusion_report(matrix["unlinked"], tracked)
    # The release tree is immutable. For ongoing CI pin the reviewed subset,
    # allowing unrelated commits and depth-one checkouts without a self-hash.
    digest = hashlib.sha256()
    for path, data in sorted(files.items()):
        digest.update(path.encode() + b"\0" + hashlib.sha256(data).digest())
    require(not git(root, "diff", "--name-only", "HEAD", "--", *files, workflow),
            "linked files differ from HEAD")
    nonempty(matrix["source_sha256"], "source_sha256")
    require(re.fullmatch("[0-9a-f]{64}", matrix["source_sha256"]), "invalid source_sha256")
    if not release:
        require(digest.hexdigest() == matrix["source_sha256"],
                f"stale source_sha256: reviewed links now hash to {digest.hexdigest()}")
    mode = receipt["release"] if release else "current"
    report.append(f"OK {mode} {head}: {len(DOMAINS)} controls, {len(files)} linked files, "
                  f"{len(receipt['jobs'])} historical CI jobs, "
                  f"{sum(len(c['gaps']) for c in matrix['controls'].values())} open findings")
    return report


def load_receipt():
    data = (DOCS / "v2026.11.3.json").read_bytes()
    require(hashlib.sha256(data).hexdigest() == RECEIPT_SHA256, "release receipt digest mismatch")
    return json.loads(data, object_pairs_hook=unique_object)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--revision", default="HEAD", help="expected full checkout commit SHA or HEAD")
    parser.add_argument("--root", type=Path, default=ROOT, help="source checkout to inspect")
    parser.add_argument("--release", action="store_true", help="require the exact audited release checkout")
    args = parser.parse_args()
    try:
        filename = "matrix-v2026.11.3.json" if args.release else "matrix.json"
        matrix = json.loads((DOCS / filename).read_bytes(), object_pairs_hook=unique_object)
        for line in verify(args.root, matrix, load_receipt(), args.revision, args.release):
            print(line)
    except (ValueError, SyntaxError, OSError, subprocess.CalledProcessError) as exc:
        print(f"traceability: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
