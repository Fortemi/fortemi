# Synthetic incident evidence and custody rehearsal

[Gitea #1358](https://git.integrolabs.net/Fortemi/fortemi/issues/1358) covers
preventive readiness. This procedure authorizes only generated data in a
disposable local environment. It asserts no incident. Never point it at a
service, existing database, production log, identity provider or evidence store.
There is no external source option. Do not collect host state, memory, disks,
credentials, raw requests, prompts, tenant content or other customer data.
Static AIWG indexes, Knowledge Shards and live persistence are separate evidence
planes. None supplies this timeline.

## Scope and authority

The exercise profile is `synthetic-hosted-1358`, tenant
`00001358-0000-4000-8000-000000000001`. A second synthetic tenant ending
in 2 exists solely as a negative control. The case covers eight events on
2026-12-01 from 00:00:01 through 00:00:08 UTC. The clock is scripted to one
second. Actual custody times use the local UTC clock, with unknown offset and
no independent time attestation. Do not infer service latency or clock sync.

The scripted actors are `fixture-collector` and `fixture-receiver`, both under
the same local account. For a supervised handoff, record the named incident
commander, deployment owner, evidence custodian, independent reviewer, privacy
or legal approver and alternates in the case register **before collection**.
Record authorization, scope, destinations, expiry and stop conditions. No
production collection or external transfer is approved by this run.

| Source | Clock and lifetime | Exercise access, integrity and export |
|---|---|---|
| API and edge request IDs | Fixture UTC, in memory until export | Collector, fixed UUIDs and event allowlist in `requests.json`. No edge logs. |
| Application audit | Producer UTC, temporary cluster | Scoped reader, forced RLS and read-only projection in `audit.json`. |
| Database roles and failures | Fixture UTC for failure events, local UTC for custody, cluster lifetime | Owner sets temporary grants. Reader denials, table fingerprint comparison and recovery recorded in `manifest.json` and `outage.json`. |
| Jobs and imports | Fixture UTC, in memory until export | Collector, request and job IDs in `requests.json`. No import checkpoints. |
| CI and release identity | Acquisition UTC, package lifetime | Collector, pinned migration SHA-256 and synthetic deployment in manifest. No build attestation. |
| OIDC, PAT and admin events | Unknown | Identity owner, no access or export. |
| Provider destination decisions | Unknown | Provider owner, no access or export. |
| KMS and secret use | Unknown | Key custodian, no access or export. |
| Host and container logs | Unknown | Platform owner, no access or export. |

Unknown sources have no verified clock, retention or integrity control here.
Their owners must document those properties and obtain separate authority for
any future collection.

## Run and hand off

Use a non-root Linux account, Python 3.10 or newer and a local PostgreSQL
installation with `pg_config` on the system path and matching `initdb`,
`pg_ctl` and `psql`. Run from the repository root. Use a trusted local parent
directory. The destination must be new.

```sh
python3 -B -m unittest discover -s tests -p test_dfir_rehearsal.py -v
work=$(mktemp -d /tmp/fortemi-case.XXXXXXXX)
python3 -B -m scripts.dfir.rehearsal run "$work/case"
```

1. Capture the printed manifest SHA-256 in a separately controlled case
   register with case ID, UTC, operator and method version. A new run has a
   fresh case ID and custody times. Its three source hashes should repeat.
2. Keep the initial package read-only. The harness writes private files (0400)
   in a 0700 directory, checks each transfer against the acquisition hash,
   then removes temporary staging. Give the reviewer a **copy** preserving
   modes and the trusted digest through a separate channel. Do not derive the
   expected digest from the copy being checked.
3. The reviewer can replay offline with the same code and Python alone.
   Set `copy` to the copied case directory and `pin` to the registered digest.

   ```sh
   python3 -B -m scripts.dfir.rehearsal verify "$copy" --sha256 "$pin"
   ```

4. Compare all eight lines to the record below. Log case ID, source names,
   SHA-256 values, sender, recipient, UTC transfer and verification times,
   approved location, result and differences. Missing, altered, reordered,
   extra or unverifiable items mean **FAIL**. Stop, preserve the originals
   and failed copy separately, and notify the custodian. Never repair or
   re-hash a failed case into a pass. A failed run may leave a partial output.
5. Record cleanup and reader revocation. Only the generated cluster and
   staging are automatically removed. For retained copies record storage
   encryption, key custodian, access list, retention deadline, hold review
   and deletion authorization. Delete only specifically approved exercise
   copies after hold clearance. Never rotate logs or secrets, purge caches,
   replay imports, restart a service or rewrite the audit table for this drill.

## What the checks establish

The fixture starts its own PostgreSQL instance on a private Unix socket with
TCP disabled and no inherited connection settings. It applies the pinned
[audit migration](../../migrations/20260824010300_tenant_audit_events.sql)
against a minimal tenant registry. A non-owner writer sees two rows under
tenant A and one under B despite a same-key retry in A. The reader is denied
before grant and after revocation. During the grant, an exercise-only
restrictive policy also pins the reader to A even when the tenant setting is
changed to B. The export uses a read-only transaction. A SHA-256 comparison
covers **all** audit rows before and after retrieval.

The fixture models API and worker behavior using UUID request IDs and a local
worker thread. It projects the audit correlation ID to the request ID.
Revoking INSERT induces two real PostgreSQL write denials. Their operation
results model the hosted Ready [policy catalog](../../crates/matric-api/src/audit_policy.rs).
Restoring INSERT permits the final denial audit. The Rust API, sink health
transitions, alert delivery and real job transport are outside this run.
CE defaults to `TracingSink`. See [#974](https://git.integrolabs.net/Fortemi/fortemi/issues/974)
and [telemetry classification](../architecture/hosted-telemetry-classification.md).
The tests check this harness's diagnostics and package allowlist only.

The [PostgreSQL audit sink](postgresql-audit-sink.md) sanitizes events and
rejects updates and deletes. Inserts remain possible. **It is append-only
application storage, not WORM or tamper-evident storage.** Commit, WAL,
replication and backup configuration determine durability. The sink supplies
no retention policy, legal hold, export authorization, replication, backups or
external immutable storage. Read-only modes and SHA-256 establish local
copy checks only. They cannot establish authenticity or independent custody.
No encryption, key custody or compliance assurance is claimed.

## Recorded exercise on 2026-12-29

Case `ba82c9b5-6f2b-48db-b0b5-de20c7b9dbdb` used
`fortemi-synthetic-dfir-v1` with PostgreSQL 18 and Python 3.14.
Acquisition began at 06:55:21.368305 UTC. The collector sealed the snapshots
at 06:55:22.433042 and transferred copies at 06:55:22.557875. The scripted
receiver verified them at 06:55:22.557935. Manifest SHA-256 was
`c1f6aa9b60188f00fe3e7020d219e1f60124f8a22f3e852fecbf992e17a862da`.

| UTC second | Request suffix | Verified sequence |
|---|---|---|
| 01–04 | 3 | API accepted, authorization succeeded, job ending in 5 enqueued and completed |
| 05–06 | 4 | Authorization rejected on failed write, dependency degraded with alert disposition |
| 07–08 | 4 | Audit write recovered with Denied outcome, API denied |

**Runtime** — 14 tests passed. The reader saw zero foreign rows, lost its
grant, and the table fingerprint matched. The disposable cluster and staging
were removed. No permanent credentials were issued.

**Retained locally** — The three projections and manifest were archived
outside Git. A fresh extraction reproduced all eight events. Temporary storage
has no guaranteed lifetime. The manifest binds byte counts and SHA-256 for
each file. It records the simulated transfers.

**Unavailable** — Independent human receipt, protected storage and digest
registration, live authorization, end-to-end Rust policy behavior, and
stdout/file/OTLP/SIEM redaction and retention evidence remain open. The
custodian owns independent receipt and preservation, the deployment owner
owns runtime checks, and privacy/legal owns retention and hold review.
Require evidence or a named, expiring acceptance before closing #1358.
No gap acceptance or production readiness decision was made.
