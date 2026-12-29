"""Report every suite cell, including skipped jobs and rejected evidence."""

import json
from pathlib import Path


def classify(paths, expected, verify, job_results, artifact_root=None):
    cells = dict.fromkeys(sorted(expected), "MISSING")
    errors = []
    digests = {}
    seen = set()
    candidates = [(None, path) for path in paths]
    if artifact_root is not None:
        for path in artifact_root.rglob("platform-receipt.json"):
            folder = path.relative_to(artifact_root).parts[0]
            if not folder.startswith("suite-platform-"):
                errors.append(f"unexpected artifact directory: {folder}")
                continue
            candidates.append((folder.removeprefix("suite-platform-"), path))

    for slot, path in candidates:
        cell = slot
        try:
            if not path.is_file():
                errors.append(f"missing platform receipt: {path}")
                continue
            receipt = json.loads(path.read_text(encoding="utf-8"))
            name = receipt["platform"]["id"]
            if not isinstance(name, str) or not name:
                raise ValueError("invalid platform id")
            if name not in expected:
                cells[name] = "UNSUPPORTED"
                raise ValueError(f"unsupported platform receipt: {name}")
            if slot is not None and slot != name:
                raise ValueError("artifact platform mismatch")
            cell = name
            if cell in seen:
                raise ValueError(f"duplicate platform receipt: {cell}")
            seen.add(cell)
            digests[cell] = verify(path, receipt)
            cells[cell] = "PASS"
        except (ValueError, OSError, TypeError, KeyError, AttributeError, IndexError) as error:
            errors.append(f"{path}: {error}")
            if cell in expected:
                cells[cell] = "FAIL"
                seen.add(cell)

    for cell, result in job_results.items():
        if result == "skipped":
            cells[cell] = "MISSING"
        elif result != "success":
            cells[cell] = "FAIL"
    return cells, {k: v for k, v in digests.items() if cells[k] == "PASS"}, errors


def write_summary(output, manifest, source, identity, cells, receipts, passed):
    aggregate = {
        "schema_version": 2,
        "source_sha": source,
        "profile": manifest["authority"]["profile"],
        "cells": dict(sorted(cells.items())),
        "deferred": dict.fromkeys(manifest["deferred_platforms"], "UNSUPPORTED"),
        "matrix_id": manifest["matrix_id"],
        "issue": manifest["issue"],
        "status": "passed" if passed else "failed",
        "identity": identity,
        "platform_receipts": dict(sorted(receipts.items())),
        "claims": manifest["claim_boundary"] if passed else {},
    }
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(json.dumps(aggregate, indent=2) + "\n", encoding="utf-8")


def add_aggregate_parser(subparsers):
    aggregate = subparsers.add_parser("aggregate")
    aggregate.add_argument(
        "--platform-receipt", type=Path, action="append", default=[]
    )
    aggregate.add_argument("--artifact-root", type=Path)
    aggregate.add_argument("--hotm-result", default="success")
    for cell in ("linux-x86_64", "linux-arm64", "macos-arm64"):
        aggregate.add_argument(f"--{cell}", dest=cell)
    aggregate.add_argument("--output", type=Path, required=True)
