# Release traceability

[The matrix](matrix.json) is Fortemi's maintained map for
[issue #1359](https://git.integrolabs.net/Fortemi/fortemi/issues/1359).
It lives in versioned documentation because it joins existing release notes,
ADRs, tests and job records across several contracts. Each contract retains
its own authority. Workspace discovery and the repository's generated
`.aiwg/.index/` cache have separate scopes and lifetimes. Neither is an
input to the gate.

## Follow a control

Start with `controls` and read the requirement, source paths and profiles.
Look up each `path#declaration` in the implementation, tests and negative
tests. Resolve each job key in [the release receipt](v2026.11.3.json) for
the workflow command, observed job result and Gitea link. The receipt
records push run 121127 at the exact commit tagged `v2026.11.3`. A job
success says nothing about whether a particular test was skipped or which
production deployment exercised it. The third-party inventory unit test
uses a fixed date. Current reviews require a fresh policy check.

Read each gap alongside those results. Owners are open
[Fortemi issues](https://git.integrolabs.net/Fortemi/fortemi/issues)
checked on 2026-12-29. For example, the shard matrix job succeeded while
[the separate suite job failed](https://git.integrolabs.net/Fortemi/fortemi/actions/runs/121661/jobs/261800).
Only the registered profile claims in ADR-102 apply. The qualification
boundary follows [#1136](https://git.integrolabs.net/Fortemi/fortemi/issues/1136).
The decision-to-control mapping follows the pattern of
[#615](https://git.integrolabs.net/Fortemi/fortemi/issues/615).

## Run the offline gate

From the repository root with Python 3.9+ and Git, run

```sh
python3 -B scripts/ci/verify-release-traceability.py
python3 -B -m unittest discover -s tests -p test_verify_release_traceability.py -v
```

CI supplies `--revision "$CHAIN_SOURCE_SHA"` to compare the independently
selected full commit ID with HEAD. Local checks default to HEAD. The gate
requires clean tracked links, checks job names and commands in their own
workflow blocks and matches the reviewed set of source and test bytes.
It works in a depth-one checkout. Historical receipts never transfer to
current HEAD. The script checks declarations, not Rust compilation, test
execution, remote availability or live tracker state.

To check the historical links, run the current script against a separate
checkout with the tag available locally. Use a fresh destination.

```sh
audit=$(mktemp -d)
git clone --local --no-checkout . "$audit/release"
git -C "$audit/release" checkout --detach v2026.11.3
git -C "$audit/release" status --porcelain
python3 -B scripts/ci/verify-release-traceability.py --release --root "$audit/release"
```

Release mode requires the pinned commit and tree instead of the rolling
file digest. It checks the
[frozen declaration links](matrix-v2026.11.3.json) for that tree. Update
only `matrix.json` when declarations change on the development branch.

## Refresh and review

- For a changed link, inspect the declaration and its negative case. Commit
  source changes locally before checking the clean tree. The stale digest
  diagnostic prints the candidate `source_sha256`. Review the diff before
  recording it. The digest covers sorted unique paths in `sources`,
  `implementation`, `tests` and `negative_tests`. For each path append its
  UTF-8 bytes, a NUL byte and the raw SHA-256 of the file to a SHA-256 stream.
  This excludes the matrix itself and unrelated commits.
- For a release refresh, resolve the tag independently, repeat the clean
  audit below and read the commit status API and issue comments. Review job
  URLs, commands, profile scopes and all open owners. Update the receipt,
  its filename and SHA-256 pin in the verifier, the matrix revision and the
  required domain checks together. Pinning the reviewed receipt detects
  offline edits. It does not authenticate remote results.
- Retain missing, unsupported and unverified findings until their owners
  supply evidence. Update the verifier's owner sets with reviewed tracker
  changes. List exclusions with a reason and owner under `unlinked`.
  Avoid assigning requirements to unrelated documents to change graph counts.

## Reproduce the project index audit

In the detached release clone above, record the clean status and HEAD
before running the following commands. The CLI appends to the clone's
activity log. Preserve the original checkout and keep generated files out
of Git.

```sh
cd "$audit/release"
aiwg version
aiwg index build --graph project --force --json
aiwg index stats --graph project --json
aiwg index query "traceability" --graph project --json
python3 - <<'PY'
import hashlib, json, pathlib, subprocess
tracked = set(subprocess.check_output(["git", "ls-files", ".aiwg"], text=True).splitlines())
entries = json.loads(pathlib.Path(".aiwg/.index/project/metadata.json").read_bytes())["entries"]
outside = tracked - entries.keys()
print(len(tracked), len(entries), len(outside), sum(p.startswith(".aiwg/working/") for p in outside))
assert entries.keys() <= tracked
for path, entry in entries.items():
    assert hashlib.sha256(pathlib.Path(path).read_bytes()).hexdigest()[:16] == entry["checksum"], path
PY
```

The fresh release graph reproduced 754 indexed artifacts, one requirements
artifact, six edges and 744 orphans. All 754 entries matched tracked paths
and checksum prefixes. Of 812 tracked `.aiwg` files, 51 working files and
seven other files fell outside the graph. The latter were two configuration
files, two templates, a sync marker, a log and an HTML report. The CLI's
100% coverage used 754 eligible files as its denominator. The project graph
also excludes 527 Rust files under `crates/`. A metadata query for
`traceability` returned zero matches. These counts describe extraction
scope and cannot measure control coverage.
