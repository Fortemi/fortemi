# Supported-Platform Suite Conformance

This directory is the Fortemi-owned execution contract for the bounded
authority-to-consumer platform claim in ADR-104.

`platform-matrix.json` pins the separate Knowledge Shard and server
compatibility authority revisions, consumer revisions,
`@fortemi/core` source, version, profile, published Linux `.tgz` digest, and
cross-platform tar payload digest, per-platform immutable sidecar digests, the
exact Linux x86_64, Linux arm64, and macOS arm64 cells, required gates, the
deferred Windows operating system, and prohibited claims.
`platform-matrix.schema.json` defines its machine-readable shape.

The raw npm `.tgz` is retained as Linux release evidence. Cross-platform
package parity is bound to the SHA-256 of its decompressed tar bytes because
gzip streams can differ across platform zlib implementations even when every
tar header and file byte is identical. All three required cells must match the
tar payload digest; both Linux cells must additionally match the published
`.tgz`.

The matrix does not redefine Knowledge Shard profiles, OpenAPI, AsyncAPI,
authentication, or compatibility discovery. It composes their existing
authority-owned receipts into a platform-qualified release gate.
Fortemi remains the schema, API, compatibility, and runtime authority.
`@fortemi/core` is a reusable conformance consumer, and HotM is an application
consumer; neither consumer publishes independent server policy.

Each platform run owns its database lifecycle. Both Linux cells build the
pinned test database recipe from the exact workflow orchestrator revision, not
from the historical application runtime checkout. Linux x86_64 includes
`testdb-fixture.txt` in its uploaded output: source and input hashes before the
build, image ID after the build, and PostgreSQL and PostGIS package versions after
database readiness. This is fixture evidence, not a platform pass. The macOS
cell uses native Homebrew PostgreSQL 18. All three recreate the database,
including the required extension baseline, between authority tests, React/core,
and HotM. No participant inherits another participant's test data or background
workers.

Run:

```bash
python3 scripts/ci/verify-suite-platform-matrix.py manifest
python3 scripts/ci/verify-suite-platform-matrix.py aggregate \
  --platform-receipt <linux-x86_64-receipt.json> \
  --platform-receipt <linux-arm64-receipt.json> \
  --platform-receipt <macos-receipt.json> \
  --output <aggregate-receipt.json>
```

Linux x86_64, Linux arm64 on native Colima virtualization on `mutsu`, and
macOS arm64 on `mutsu` are required. Windows is the only deferred operating
system and is tracked separately by
[Fortemi #1096](https://git.integrolabs.net/Fortemi/fortemi/issues/1096).
Architectures outside the exact matrix are not separately claimed.

## Branch validation and release handoff

An exact-source branch dispatch of `suite-platform-contract.yml` can collect
platform and aggregate receipts but cannot hand off to documentation deployment.
That handoff requires a successful version-tag dispatch. A branch result applies
to the tested orchestrator and pinned participants, not a published tag.

## Runner prerequisites and fixture ownership (#1355)

Provision shared hosts before dispatch. The preflight scripts list missing
dependencies and exit 2 before the runner creates its scratch directory.
Use a fresh output path. The runner refuses to replace existing output.

- **Linux x86_64** needs a working Docker daemon, Git, Rust/Cargo, Node/npm/npx,
  Python 3.11+ with jsonschema, curl, jq, build-essential, pkg-config, patchelf,
  OpenSSL, WebKitGTK 4.1, GTK 3, Soup 3, JavaScriptCoreGTK 4.1, librsvg and
  Ayatana AppIndicator development files. Provision Chromium runtime libraries
  and fonts. Run `bash scripts/ci/check-suite-linux-prereqs.sh` for the executable,
  pkg-config and dynamic library checks.
- **Linux arm64** needs native Mutsu virtualization, Colima, Docker CLI, Git,
  Python 3, curl and shasum. Only the disposable VM builds the suite image
  from the builder and `build/Dockerfile.suite`. The same Linux checks run
  inside that image with PostgreSQL clients in place of a host Docker socket.
- **macOS arm64** needs Git, Rust/Cargo, Node/npm/npx, curl, jq, Python 3.11+
  with venv and Homebrew with postgresql@18, postgis and pgvector.
  `bash scripts/ci/check-suite-macos-prereqs.sh` checks the installation
  before checkout. The job uses a private venv and PostgreSQL data directory.

Neither host installs system packages during a run. Playwright downloads
Chromium into private scratch. Mutsu jobs retain the heavyweight build lock.
Each attempt allocates a fresh directory under `/Volumes/build/tmp` with
`mktemp`, even on retries. The Linux VM profile, Docker configuration,
socket, network, images and containers belong to that attempt. Exit and
signal traps delete only the private VM and work files. The coordinator
removes its SSH files, lock helper and receipt archive after transfer.
If VM deletion fails, inspect the reported private Colima home before
retrying. Never delete a shared profile to recover a suite run.

## Current qualification boundary

**v2026.11.3 remains NO-GO.** In [run 121661](https://git.integrolabs.net/Fortemi/fortemi/actions/runs/121661)
Linux x86_64 failed during database startup. Both arm64 cells and the
aggregate were skipped and remain MISSING. Core publication alone supplies
no consumer evidence. [#1355](https://git.integrolabs.net/Fortemi/fortemi/issues/1355)
remains open for post-merge exact-source validation and independent audit.

Run the aggregate from the exact orchestrator checkout. Version 2 platform
receipts bind its HEAD and the pinned participant identities. The verifier
rechecks all three child digests and contracts. PASS requires complete valid
evidence. Failed jobs, duplicate receipts and invalid bundles are FAIL.
Absent platform receipts and skipped jobs are MISSING. Windows is deferred
as UNSUPPORTED. Extra unsupported receipts fail the aggregate. The workflow
also requires the pinned HotM matrix verifier to succeed. Only three PASS
cells for `2.0.0/full-v1` can qualify the tested source. Earlier releases,
other profiles and the separate AIWG index and live persistence claims
retain their existing boundaries.

## Historical delivered evidence

[Gitea run 6393](https://git.integrolabs.net/Fortemi/fortemi/actions/runs/6393)
at orchestrator commit `5bfecfe8d55caced3652a225a60f5217b4c192e8`
passed the Linux x86_64, Linux arm64, and macOS arm64 jobs and the required
aggregate. The aggregate binds exact `2.0.0/full-v1`, the participant
revisions and package/sidecar digests in that run's manifest, identical
required gates, and the prohibited broad claims.

That result authorizes only the platform-qualified statement in ADR-104. It
does not cover Windows, launched GUI/native dialogs, architectures outside the
matrix, universal portability, complete backup, or one schema across the AIWG
static index, Knowledge Shard transfer, and live persistence planes. Fortemi
#1081 remains `NO-GO` pending independent audit.

## Current delivered evidence

[Gitea run 6543](https://git.integrolabs.net/Fortemi/fortemi/actions/runs/6543)
at orchestrator commit `f0b819a665ce2783cf415deec3f0bf2046f27fba`
passed Linux x86_64, Mutsu Linux arm64, native Mutsu macOS arm64, and the
required aggregate. Its manifest binds Fortemi `v2026.7.19`, React/core
`v2026.7.15`, HotM `2026.7.1`, and immutable sidecar
`sidecar-5ea08229c9f1` at their exact commits and digests.
