# Recover an interrupted embedding import

Applies to external profile imports through
`POST /api/v1/embedding-sets/{slug}/runs` with migration
`20261229013140`. Keep the original manifest and data until the run settles.
Use direct PostgreSQL connections or session pooling. Transaction pooling
cannot preserve the session lock. Drain older import writers before enabling
this version. They do not participate in the lock protocol.

## After a timeout, disconnect or restart

1. Look up the original run with `GET /api/v1/embedding-sets/{slug}/runs/{run_id}`
   using the same tenant and archive. A disconnect can leave a worker running.
   An absent row may still be awaiting admission.
2. For an unfinished run, repeat the complete POST with the original caller,
   scopes, set, run ID, predecessor, manifest and data. Reauthenticate normally.
   The spool is private to the process and disappears on shutdown. Recovery
   requires resubmission. There is no background scan or age-based takeover.
3. A live session holding the set lock returns a 409 in-progress response.
   Wait for the owner to finish or for PostgreSQL to confirm session loss.
   After lock acquisition the service checks the sealed identity, caller,
   contract, predecessor and durable cursor. It claims a new attempt and skips
   every committed page. If all pages committed, it retries settlement alone.
   An applied replay returns `already_applied` and the original report.
4. A 503 can indicate exhausted capacity or a lost commit acknowledgement.
   Recheck the journal before replay. Each page commits note changes, source
   receipts, vectors, rejections, counters and cursor together. The database
   decides which side of the commit survived. Settlement and any maintenance
   queue entry also commit together.
5. Stop on conflicting identity, an invalid checkpoint, terminal failure,
   or legacy rows without verified identity. Preserve the original input
   and journal. Reconcile source namespace and external ID in
   `source_identity` with the note, `source_import_batch` receipts and the
   set's `embedding` rows by note ID and profile hash. Check expected vector
   values and deletions separately. Obtain an approved repair plan if these
   differ or the input is missing. Never clear a run, fork past unknown effects
   or infer zero effects from a legacy empty report. Failed runs retain
   confirmed progress. A partially failed run blocks successors.

## Limits and validation

Four process-wide slots cover upload and application. There is no unbounded
queue. Each job has 30 minutes to stage and one hour to apply. A worker
deadline releases its database connection and leaves any unsettled run for
verified replay. Budget private temporary storage on the service host.

The HTTP upload ceiling is the smaller of `MATRIC_MAX_UPLOAD_SIZE_BYTES`
and 2 GiB. The decoded spool may use up to twice that ceiling, capped at
2 GiB per slot. Imports accept at most 2 million rows and 1,024 declared
files. NDJSON lines default to 1 MiB and honor
`FORTEMI_VECTOR_IMPORT_MAX_LINE_BYTES` up to 4 MiB. The JSON path descriptor is limited to 64 KiB and 30 seconds. Folder manifests and
lines are limited to 1 MiB. Folder access requires admin scope and a
configured `FORTEMI_VECTOR_IMPORT_ROOT`. Use a trusted read-only directory.

The service checks all counts, digests, framing and row syntax before admission.
The NDJSON digest uses nonblank data lines with normalized LF endings.
Per-row contract rejections retain their existing report semantics. Input
identity binds the exact manifest and ordered prepared pages. Rebuilding a
manifest with a different timestamp conflicts even with the same profiles.
Pages close at 1,000 rows or after crossing 4 MiB. Reports sample up to
100 rejections. A missing profile vector on an existing note counts as
unchanged when processing a deletion.

This procedure covers the native embedding journal. It does not qualify
Knowledge Shard backup or recovery of pre-migration effects.
