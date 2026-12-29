# Changelog

All notable changes to Fortémi are documented here.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project uses [CalVer](https://calver.org/) versioning: `YYYY.M.PATCH`.

## [Unreleased]

### Security

- Upgraded `matric-crypto` to `x25519-dalek` 3.0.0 and `curve25519-dalek`
  5.1.1 and removed the RUSTSEC-2026-0620 exception (#1352). Existing
  private keys, public keys, addresses and encrypted files need no migration.

## [2026.11.3] - 2026-11-29

### Highlights

| What Changed | Why You Care |
|--------------|--------------|
| Chat model list never reports `context_window: 0` (#1347) | HotM and other clients no longer drop OpenAI-compatible and llama.cpp models, so the model picker is no longer empty |
| New `kind` and `context_window_source` fields on chat model entries | Clients can tell chat from embedding models and see whether a window is confirmed or estimated |
| Optional `MATRIC_CHAT_CONTEXT_WINDOWS` and `MATRIC_CHAT_DEFAULT_CONTEXT_WINDOW` | Set exact per-model windows when the heuristic default is wrong; no action is needed otherwise |
| PostGIS 3.6.4 resolved from the PGDG archive with an exact apt pin (#1345, #1344) | Bundle and test database images build again after apt.postgresql.org dropped 3.6.4; PostGIS stays on 3.6.4 because 3.7.0 does not load on the pinned pgvector base |
| Container input and Python sidecar lock reviews renewed | Trust inventory reviews are current to 2026-11-28; no pins changed |

### Fixed

- `GET /api/v1/chat/models` no longer reports `context_window: 0` for a configured
  chat model that is absent from the static profile registry (#1347). HotM drops
  every model with `context_window <= 0`, so an OpenAI-compatible or llama.cpp
  deployment (for example a Codex proxy model) produced an empty picker. The
  window now resolves from explicit config (`MATRIC_CHAT_CONTEXT_WINDOWS`), the
  provider's `/models` runtime context, the registry, a capped estimate from a
  provider-reported training maximum, then an 8192-token heuristic default
  (`MATRIC_CHAT_DEFAULT_CONTEXT_WINDOW`). The endpoint now also lists the
  configured generation model of each non-Ollama provider, and no longer returns
  503 when Ollama is unreachable but another provider is configured; the list is a
  configuration/catalog view, not a health signal.
- Provider model metadata is fetched through the outbound inference destination
  policy (DNS pinned, no redirects or proxies, denied address classes), is bounded
  (4 MiB, 4096 entries, 512-byte ids), and is served from a shared TTL cache with
  single-flight refresh and stale-while-error. Ollama discovery for the list has an
  explicit deadline and cannot hold back other providers' entries.
- `POST /api/v1/chat` and `/chat/stream` accept the provider-qualified slugs the
  list advertises (`ollama:qwen3:8b` previously returned 400 when another provider
  was the default); the sync response `model_info` now carries the same identity and
  resolved metadata as the list entry.
- Model `kind` uses the configured generation role or a known capability before a
  case-insensitive name heuristic, and embedding-only models are excluded for every
  provider.
- Resolve the pinned PostGIS 3.6.4 (`3.6.4+dfsg-2.pgdg12+1`) in `Dockerfile.bundle` and `build/Dockerfile.testdb` from the PGDG archive (`https://apt-archive.postgresql.org`, suite `bookworm-pgdg-archive`), because the active `bookworm-pgdg` feed removed that revision and the bundle build failed (#1345). The archive reuses the base image's `signed-by` PGDG keyring (fingerprint `B97B0AFCAA1A47F044F244A07FCC7D46ACCC4CF8`); apt preferences give only `postgresql-18-postgis-3` and `postgresql-18-postgis-3-scripts` at the exact version priority 990 and every other archive candidate priority -1. The archive source and preferences are removed in the same layer. The test database image also installs `ca-certificates` first, since the archive is HTTPS-only. PostGIS stays on 3.6.4 because 3.7.0 fails to load on the digest-pinned PostgreSQL 18.4/pgvector base (#1345); the coordinated base and PostGIS update is tracked in #1344. The feed exception expires 2026-12-28 (`docs/content/container-dependency-trust.md`).

### Added

- `kind` (`chat` or `embedding`) and `context_window_source` (`config`, `provider`,
  `registry`, `provider_training_estimate`, `default`, `unknown`) on chat model entries, so clients no longer infer
  embedding models from `context_window == 0`. `context_window` is unchanged. The
  OpenAPI contract now publishes the `ListChatModelsResponse` and `ChatModelInfo`
  schemas.

### Changed

- Chat model slugs from `GET /api/v1/chat/models` are bare for the default provider
  and provider-qualified (`ollama:name`, `llamacpp:name`) otherwise, so a listed
  slug always routes to the provider that reported it. Previously Ollama slugs were
  always bare, which misrouted when another provider was the default.
- Renew the retained container input reviews (eleven image entries last reviewed 2026-10-28) against their recorded origins, with registry manifests fetched read-only by digest and tag and a value-free receipt in `docs/evidence/container-dependency-review-20261128/`. Every pin still matches its immutable digest; seven mutable tags now resolve to newer upstream builds, and moving any pin is separate work. Renew the retained Python sidecar lock reviews (`docs/evidence/python-sidecar-review-20261128/`); requirements and lock hashes are unchanged. Neither review is a vulnerability scan or runtime qualification.

### Security

- Add a documented 30-day ignore for RUSTSEC-2026-0620 (`curve25519-dalek` 4.1.3, a scalar multiplication bug in the AVX-512 backend) to `deny.toml` and `.cargo/audit.toml` (the auth-consumer lockfile does not contain the crate). Fortemi is not affected: `matric-crypto` uses the crate only through `x25519-dalek`, whose x-only multiplication the advisory lists as unaffected, and on 4.1.3 the AVX-512 backend is selected only by nightly builds, while every Fortemi build uses stable rustc 1.92. The upgrade to `x25519-dalek` 3 and `curve25519-dalek` 5.1 is tracked in Fortemi/fortemi#1352; the ignore expires 2026-12-29.

### Upgrade notes

- No new migrations. `git diff --stat v2026.11.2..HEAD -- migrations` is empty.
- Chat model list: `GET /api/v1/chat/models` now returns `kind` and `context_window_source` per entry, lists each non-Ollama provider's configured generation model, and no longer returns 503 when Ollama is unreachable but another provider is configured. Slugs are bare for the default provider and provider-qualified otherwise; clients should use the listed slug as is.
- Two optional environment variables, both unset by default: `MATRIC_CHAT_CONTEXT_WINDOWS` (comma-separated `model=tokens` overrides) and `MATRIC_CHAT_DEFAULT_CONTEXT_WINDOW` (default `8192`). Existing deployments need no change.
- Images built from this release fetch the two PostGIS packages from the PGDG archive during the build; builds need HTTPS access to `apt-archive.postgresql.org`.

## [2026.11.2] - 2026-11-24

### Highlights

| What Changed | Why You Care |
|--------------|--------------|
| Full-text search stays index-backed under forced row-level security (#1348) | Hosted and external-OIDC runtime roles no longer scan and re-parse the whole memory on every lexical search |
| RLS-safe `fts_admit_note_ids` admission function, enabled only in single-tenant deployments by default | Community and external-OIDC deployments get the fast path; hosted multi-tenant keeps the direct RLS statements unless an operator accepts the timing channel |
| New migration `20261120010000_fts_admission_function.sql` | Verify the function's ownership and grant after deploy; run `ANALYZE attachment` (see upgrade notes) |
| Security dependency fixes | url RUSTSEC-2026-0592, cookie RUSTSEC-2026-0594, builder buildx CVE-2026-121541 |

### Fixed

- Full-text search under forced row-level security (#1348). Hosted and
  external-OIDC runtime roles are subject to FORCE ROW LEVEL SECURITY, and
  PostgreSQL only pushes a user qual below an RLS policy when it is LEAKPROOF;
  `@@` and `to_tsvector` are not, so the 2026.11.1 GIN indexes were unusable for
  that role and every lexical search scanned and re-parsed the whole memory
  (about 2.7 s regardless of term on a large corpus). Candidate admission now
  runs through `public.fts_admit_note_ids`, a `SECURITY DEFINER` function that
  serves the title, stored-`tsv` and attachment arms from their GIN indexes. The
  outer statement keeps RLS on and filters `n.id = ANY(...)`, so RLS remains a
  second check. The function path is activated only for deployments that are
  single-tenant for lexical search: community mode and external-OIDC (its fixed
  single-tenant pool). Hosted multi-tenant deployments keep the direct RLS
  statements by default (see Security). Federated search uses the same function
  (title and content arms only, unchanged results). Trigram and bigram strategies keep the direct
  statements (their operators are not leakproof either, and they remain
  RLS-filtered scans).
- Skip the adaptive OR rerun when the exact hits already fill the requested page
  (the rerun only appends partial matches ordered after every exact hit, so the
  page is unchanged); it still runs when MMR diversity is active.
- Classification and the evidence "current" unit reuse the stored `tsv` instead
  of re-parsing note content, and the attachment rank parses each attachment's
  text once per row instead of twice.
- Hybrid search logs one info-level line of per-stage timings and counts
  (analysis, exact, OR rerun, classification, fusion, admission path); it never
  contains query text.
- Pin `poppler-utils` in the test database image and release bundle image, completing exact version pins for all explicitly installed apt packages in the test database image (#1345).
- Bump `url` to 2.5.9 (with `form_urlencoded` 1.2.3) for RUSTSEC-2026-0592, a stack overflow in `Url::origin()` on nested `blob:` URLs, in the workspace lockfile and `tests/fortemi-auth-consumer/Cargo.lock`.
- Bump `cookie` to 0.18.3 for RUSTSEC-2026-0594, where private cookie nonces can repeat in processes that fork, in the workspace lockfile and `tests/fortemi-auth-consumer/Cargo.lock`.
- Move the builder image apt pins to `docker-ce-cli` 5:29.9.3 and `docker-buildx-plugin` 0.38.1, which fixes CVE-2026-121541 (Bake filesystem entitlement bypass in buildx 0.38.0), and renew the reviewed feed exception to 2026-12-22 (`docs/content/container-dependency-trust.md`). The published builder image is rebuilt by the release tag.
- Add a documented 30-day ignore for RUSTSEC-2026-0543 (chrono 0.4.44, informational: unmaintained, no vulnerability and no patched release) to `deny.toml`, the auth-consumer `deny.toml` and `.cargo/audit.toml`. The replacement is tracked in Fortemi/fortemi#1349.

### Security

- `public.fts_admit_note_ids` bypasses row-level security (`SECURITY DEFINER`,
  `row_security = off`, owned by the migrator, `search_path = pg_catalog`), so it
  enforces tenant isolation itself: every arm filters
  `tenant_id = current_setting('app.current_tenant')::uuid` and an unset, empty or
  malformed tenant raises; the schema argument must be `public` or registered to
  that tenant in `archive_registry` (used only through `format('%I')`); the
  analyzer and arm list are allowlists; the query is a bound `tsquery`; the
  admitted ids are capped without truncation (see upgrade notes). EXECUTE is revoked from PUBLIC and granted at startup only
  to the verified runtime role. Tests run as a NOSUPERUSER NOBYPASSRLS role,
  including a NOSUPERUSER BYPASSRLS function owner (the hosted shape).
- Residual timing/existence channel and activation policy: in a multi-tenant
  shared `public` schema the GIN postings span every tenant, so a search's latency
  can scale with a term's frequency across tenants (the previous path was not
  term-dependent in the same way), and one tenant's common-term searches do work
  over other tenants' rows. No id, row, count or content of another tenant is
  returned, but the channel is real. Therefore the function path is only
  activated for community mode and external-OIDC (single-tenant pool); hosted
  multi-tenant uses the direct RLS statements by default. An operator may accept
  the channel explicitly with `FTS_ADMISSION_SHARED_TENANT=accept`; startup then
  logs a loud `ACCEPTED RISK` warning. Startup always logs which path is active and
  why. Function-path statements are bounded by a 10 s `statement_timeout` applied
  on the request's savepoint (a function-local `SET statement_timeout` does not
  interrupt the statements a function runs, so it is not used); a timeout is an
  inconclusive error and that request is served on the direct path.
  The tenant filter stays outside the planner fence because placing it inside
  lets the planner choose the tenant btree over the GIN index (rejected by the
  plan test). Rate limiting reduces sampling but does not remove the channel.
- The startup/confirmation/recovery probe is data-independent (an unsatisfiable
  query) and runs under a 2 s caller-side `statement_timeout` that never loosens a
  stricter ambient one and is rolled back with the probe; recovery is single-flight
  and a recovery that started before a newer downgrade cannot overwrite it. The 10 s
  bound and retry apply only to statements that can call the function (lexical
  English/Simple admission, or a vector search with a lexical constraint), never to
  semantic-only or trigram/bigram statements. The
  request-time fallback classifies errors: only a missing function signature or a
  permission error for `fts_admit_note_ids` is definitive, and even then the
  process-wide switch flips only after a re-probe on the request's own connection
  fails; cancellation, deadlock, resource, cap-overflow and connection errors are
  inconclusive (that request uses the direct path, global state is kept). A
  downgraded process re-probes at most every 5 minutes and returns to the function
  path when the probe passes (never for an ineligible deployment). An
  `insufficient_privilege` error that is not the function's own refusal (for
  example the owner lost BYPASSRLS) fails closed and logs an operator warning
  naming the function. A recorded migration whose function was later dropped no
  longer aborts startup: the GRANT failure is warned and the direct path is used.
- The OR-rerun skip applies only to lexical-only searches; fused semantic lists
  and MMR always run it.

### Upgrade notes

- Migration `20261120010000_fts_admission_function.sql` creates the function.
  After deploy verify its ownership and grant: the owner must be the migrator
  with BYPASSRLS (`SELECT proowner::regrole, prosecdef FROM pg_proc WHERE
  proname = 'fts_admit_note_ids'`) and the runtime role must hold EXECUTE
  (`SELECT has_function_privilege('<runtime role>',
  'public.fts_admit_note_ids(tsquery,text,text,text[],integer)', 'EXECUTE')`);
  no other role should.
- Startup probes the function as the runtime role (including that it fails closed
  without a tenant) and logs `lexical candidate admission path selected` with
  `path=security_definer_function` or `path=direct_statements`. Community bundles
  whose owner cannot bypass RLS, a missing function or a missing grant fall back
  to the direct statements automatically (a warning gives the reason).
- The function raises if a call would admit more than 1,000,000 ids (a
  runaway-memory guard); it never truncates. The caller then retries that request
  on the direct statements, so results are identical either way. A definitive
  runtime `permission denied for function`/`undefined function` failure, confirmed
  by a re-probe, switches the process to the direct statements with a warning and
  is retried periodically (see Security).
- After upgrading, run `ANALYZE attachment` so the planner has current statistics for the
  attachment arm of the index-backed search.

## [2026.11.1] - 2026-11-16

### Highlights

| What Changed | Why You Care |
|--------------|--------------|
| Full-text search is served from its GIN indexes | A production search that took 42 s now returns in milliseconds |
| Federated search uses the same index-backed statement | Cross-memory search no longer scans every note |
| Four new index migrations | Three build `CONCURRENTLY`; archive schemas use plain builds (see upgrade notes) |

### Fixed

- Full-text search candidate selection is index-backed. The lexical candidate
  predicates re-parsed every note's title, content and attachment text at query
  time with a cross-table `OR`, which no index can serve, so each search fell
  back to sequential scans (a 211k-note memory took 9-18 s per `mode=fts`
  request). Each arm now uses an expression that exactly matches a GIN index:
  the stored `note_revised_current.tsv` (or `idx_note_revised_tsv_simple`) for
  content, a title expression index, and an attachment-text expression index.
  The arms are combined as a union of `(tenant_id, note_id)` keys and only that
  candidate set is joined and ranked; explicit `AND`/`OR`/`NOT`/phrase queries
  compile to set algebra over the same leaf sets. Results, tenant isolation,
  archive scoping, tag filters and ordering are unchanged. Affects
  `search_candidates.rs` (unified, hybrid and explicit-operator search) and the
  `search`, `search_with_strict_filter`, `search_filtered`, `search_tx` and
  `search_simple` paths in `search.rs`.
- Add GIN indexes for the new arms: `idx_note_title_tsv_english` (note title,
  `public.matric_english`), `idx_attachment_extracted_fts_english` and
  `idx_attachment_extracted_fts_simple` (attachment text). The existing
  `idx_attachment_extracted_fts` uses the built-in `english` configuration,
  which tokenizes differently from `public.matric_english`, so it cannot serve
  the search predicates without changing results. Migrations
  `20261115010000`-`20261115030000` build the public-schema indexes
  `CONCURRENTLY` (one statement each); `20261115040000` adds them to existing
  archive schemas, and new archives receive them with schema-qualified
  configuration names.
- Cross-memory federated search (`POST /api/v1/search/federated`) used the same
  cross-table `OR` per memory and now uses the same index-backed union of the
  stored `tsv` and title expression, keyed by `(tenant_id, note_id)`.

### Upgrade notes

- The three public-schema index migrations build `CONCURRENTLY`. A failed
  concurrent build can leave an invalid index that `IF NOT EXISTS` will not
  repair: after deploy, check `SELECT indexrelid::regclass, indisvalid FROM
  pg_index WHERE indexrelid::regclass::text IN
  ('idx_note_title_tsv_english','idx_attachment_extracted_fts_english',
  'idx_attachment_extracted_fts_simple')` and `DROP INDEX` and re-run any that
  are invalid.
- `20261115040000` builds the same indexes in existing archive schemas with
  plain `CREATE INDEX`, which blocks writes to those archive tables while it
  runs. It is a one-time startup cost; schedule the upgrade accordingly.

### Known limitations

- A plain multi-word query is unit-local: every word must match inside one
  unit (title, current content or one attachment). Explicit `AND` matches
  across units.
- Trigram and bigram strategies have no index on attachment text, so that arm
  still scans attachments.
- The bigram strategy falls back to trigram when `pg_bigm` is not installed;
  the bigram path itself is not exercised by the test fixture.

## [2026.10.14] - 2026-11-13

Version 2026.10.13 was prepared but never tagged or published. Its changes
(#1330 and #1325, listed under 2026.10.13 below) ship in 2026.10.14 together
with the fixes listed here. The last published release remains v2026.10.12.

### Fixed

- Authorize `GET`/`HEAD /api/v1/notes/{id}/concepts` and
  `/api/v1/notes/{id}/provenance` in hosted mode by mapping both routes to the
  note backing-resource normalizer, so they authorize like
  `/api/v1/notes/{id}` instead of returning 403 to every principal. Both
  handlers run on the request's tenant-scoped connection. `POST` concepts and
  memory-provenance remain closed (#1340).
- Add hosted role-based normalizers for routes that were marked for
  backing-resource normalization but denied every caller: archive job control
  (`/jobs/{pause,resume}/{archive}`), note move (`/notes/{id}/move`, which now
  also refuses a target collection outside the same archive), and admin routes
  for user enable/disable, backup files (strict, traversal-safe names inside
  `BACKUP_DEST`), per-archive backup, embedding configs, and event and ingest
  tokens, all failing closed (#1342, #1280).
- Carry the request's archive schema in the purge job payload so purging a note
  outside the public archive works (#1342).
- Accept numeric `k` for external-entity similarity requests, including the
  `k=10` parse case (#1325, #1340).
- Document the `delete_attachment` 200 JSON response in the OpenAPI contract
  (#1342).
- Pin PostGIS to `3.6.4+dfsg-2.pgdg12+1` in the bundle and test database
  images. The unpinned install had begun resolving a PostGIS 3.7 build for a
  later PostgreSQL 18 minor, which fails to load on the bundled PostgreSQL 18.4
  (`undefined symbol: heap_datum_check`) (#1344).
- Copy the test database init script with an explicit readable mode, so a
  group-restricted checkout no longer leaves it unreadable to `postgres`
  (#1344).

### Security

- Upgrade `calamine` to 0.38 for RUSTSEC-2026-0436, with a malformed-CFB
  regression test.
- Upgrade `quinn-udp` to 0.5.16 for RUSTSEC-2026-0538 (receive-loop spin after
  a truncated datagram), and `rustix` to 1.1.6 for RUSTSEC-2026-0486.
- Record two reviewed advisory exceptions, both expiring: RUSTSEC-2026-0459
  (`libsqlite3-sys`, which is in the lockfile but never compiled or linked)
  until 2026-12-01, and RUSTSEC-2026-0441 (`pin-utils` unmaintained, via the
  AWS SDK) until 2026-12-15 (#1343).

### Changed

- Advance workspace, MCP, Helm and AsyncAPI release metadata to 2026.10.14
  after 2026.10.13 was consumed without publication and v2026.10.12 failed its
  immutable publication.

## [2026.10.13] - 2026-11-02

### Fixed

- Reject partial knowledge-shard imports with unavailable destination-note
  references as HTTP 400 before graph writes, preserving tenant boundaries and
  atomic retained state (#1330).
- Accept numeric `k` in external-entity similarity requests, retaining the
  note-based route's defaults, limits, filters and validation (#1325).

### Changed

- Advance workspace, MCP, Helm and AsyncAPI release metadata for the forward
  patch after the failed immutable v2026.10.12 publication.

## [2026.10.12] - 2026-10-31

### Fixed

- Regenerate the AsyncAPI event fixture manifest and producer receipt after
  release version changes, preserving all 48 event payload fixtures (#1317).
- Require committed corpus freshness in core tests and cover metadata-only
  version changes, stale-corpus rejection and native regeneration.
- Stage the complete generated event corpus during release preparation.

This patch retains the graph-read, import-report and quota corrections from
2026.10.11. Durable interrupted-import recovery remains open in #1314.

## [2026.10.11] - 2026-10-31

### Fixed

- Refill the global rate limiter at the configured requests per period while
  preserving burst capacity (600/60 now refills one request every 100ms). Round
  fractional nanoseconds up and reject unrepresentable quotas. If the old-binary
  workaround sets `RATE_LIMIT_PERIOD_SECS=1`, restore `60` atomically with rollout
  of the corrected binary; leaving `1` would allow 600 requests/second.
- Keep note profile-similarity roots and candidates within the selected tenant
  archive, excluding hidden/deleted notes and ineligible embedding sets. Preserve
  imported profile vectors without requiring auxiliary set memberships (#1280,
  #1292).
- Qualify `GET /api/v1/graph/{id}` with verified tenant/archive lookups and
  traversal, excluding hidden and deleted roots and nodes. Missing or foreign
  roots return 404 after authorization; denied roles retain 403 (#1280, graph GET
  only). Other closed routes retain their existing admission rules.
- Keep active embedding-import status readable with complete typed reports and
  a narrow fallback for legacy unfinished rows. Refuse duplicate active run IDs
  with 409 and preserve applied replay (#1313). Durable interruption recovery
  remains tracked separately in #1314.
- Scope fortemi-login sessions by complete issuer URL and client ID, refuse
  mismatched legacy sessions, and preserve explicit opt-in for plaintext fallback
  storage (#1303, #1304, #1305).

### Build

- Reuse compatible trusted Cargo targets with source admission, fresh-output
  checks, ownership-safe cleanup and bounded retention. Stabilize CI cache
  identity and admit only owned disposable PostgreSQL fixtures.
- Keep Docker-only jobs out of host Cargo target retention and scope coverage
  instrumentation to the coverage job. Admit strict live PostgreSQL tests in
  both main and comprehensive validation after owned fixture setup.
- Separate Docker compiler mounts by image family and architecture, including
  the main hosted build. Compatible state can be reused while builder storage
  survives; removing an ephemeral builder leaves subsequent compilation cold.
  Release builds retain their existing no-cache and publication checks.
- Refresh retained container-input review receipts and OpenAPI documentation for
  the merged note-similarity behavior; no dependency upgrade is included.

## [2026.10.10] - 2026-10-23

### Fixed

- Resolve the outer embedding-set slug or UUID against the verified tenant and
  selected archive before hosted authorization, unblocking valid loader requests
  while retaining non-enumerating missing-resource responses (#1278).
- Preserve the request-bound tenant connection for embedding-set reads, member
  deletion, and vector-run lookup/list operations, avoiding schema-only RLS errors.
- Keep seven unsupported route templates explicitly closed with inventory
  regressions and follow-ups #1279 and #1280. Add required hosted PostgreSQL
  authorization checks to both CI paths.

## [2026.10.9] - 2026-10-21

### Fixed

- Preserve strict-mode Docker network creation on Mutsu's Bash 3.2 when the
  optional CI ownership scope is unset or empty. The network argument array
  always includes its required driver, while populated scopes retain their
  ownership label. Subnet verification, bounded retries and cleanup remain
  unchanged (#1273).

## [2026.10.8] - 2026-10-21

### Fixed

- Discover all unit and integration test targets from the pinned suite authority
  revision instead of requesting a newer archive-isolation target that does not
  exist in the historical runtime. Current authorities retain archive-isolation
  coverage; participant pins and release acceptance gates remain unchanged (#1271).

## [2026.10.7] - 2026-10-19

### Added

- Add adaptive keyword retrieval for plain-language searches: strict lexical
  matching expands to bounded OR retrieval only when results are scarce or the
  query is long. Explicit Boolean syntax remains strict, with deterministic
  relevance baselines and CI gates (#1209, #1210, #1223, #1224).

### Changed

- Move archive ingestion to `zip` 9 with narrowly scoped, enforced dependency
  exceptions. Update the builder to patched Docker CLI/Buildx versions and
  disable the Docker-socket-bearing `ops-autoheal` profile pending a reviewed
  replacement (#1221, #1233, #1237, #1240, #1241).
- Make CI resources and concurrency run-scoped, add change-scoped PR testing,
  and require post-merge main validation plus exact-source release validation
  before tag creation (#1234, #1246, #1248, #1249, #1250, #1252).

### Fixed

- Persist the verified OIDC authorized-party claim in authorization decision
  audits and preserve the minting client attribution for delegated event tokens
  (#1206, #1225, #1253).

## [2026.10.6] - 2026-10-16

External-OIDC single-tenant deployments now treat the configured tenant as the
owner of all content, with an automatic offline ownership upgrade, a restricted
runtime database role and admin-only archive management. Readers get
read-scoped, archive-filtered events and a reader archive picker. Consumes
fortemi-auth 2026.10.3.

### Security

- Update rustls to 0.23.46 for RUSTSEC-2026-0346 to RUSTSEC-2026-0349
  (lockfile only, including the fortemi-auth consumer smoke crate).
- Allow the yanked `zip` 2.4.2 and 3.0.0 in cargo-deny, for review by
  2026-10-31, so policy checks pass again. Upstream yanked every release before
  9.0.3 after publishing extraction advisories, with more to follow. Fortemi
  reads archive entries only in memory, and no calamine or utoipa-swagger-ui
  release builds on `zip` 9 yet. Swagger UI is now built from the
  checksum-pinned vendored archive instead of a download from GitHub, because
  its build script applies the archive's file modes. cargo-audit still fails on
  vulnerability advisories against these versions (#1221).

### Fixed

- Start the all-in-one bundle in external-OIDC and hosted mode again: when no
  database URL is configured, the entrypoint grants the owner BYPASSRLS and
  migrates with it, then
  creates and grants the restricted `fortemi_runtime` login once and runs the
  API as it. Every start rotates its password (sent to PostgreSQL only as a SCRAM
  verifier), keeps `tenant_registry` read-only and `audit_event` append-only for
  it, and refuses a runtime login that can reach a privileged role or that the
  bundle did not create. `matric-api admin oauth-client register` binds the
  configured tenant in external-OIDC mode, so the bundle's MCP client stays
  valid across restarts; hosted mode skips that client. Community mode and
  explicit URLs are unchanged (#1220).
- Keep the MMR diversity order when chain deduplication is enabled (the
  default): hybrid search no longer re-sorts reranked results by score, so
  `diversity` now changes result order. Score-sorted deduplication breaks ties
  by first appearance instead of hash order (#1219).
- Separate optional provider raw dimensions from capped embedding storage/index dimensions and preserve external ownership in candidate shards. Keep body chunks searchable for every set; search profile rows only for external sets (#1217).

- Apply embedding-set `query_template` instructions on every query provider path,
  include them in stored contract fingerprints without changing template-less
  fingerprints, and L2-normalize MRL vectors after truncation. Reject invalid
  templates and explicitly degrade search to FTS when query preparation fails (#1217).
  Contextual revision uses the same query preparation and preserves Phase 1 with
  an explicit skip reason when preparation fails.
  Stored vectors written before this change are not rewritten; L2 rescaling is
  ranking-neutral under cosine search. Truncated sets use their effective dimension
  for storage, external imports, search, and index selection. Preserve query
  templates in full-v1 shards with the optional schema 2.2.0 field; reject older
  export targets that would discard a template.
- Sort the `x-fortemi-attachments` extension's keys in the attachments-disabled
  OpenAPI spec, so it no longer differs between builds with and without
  serde_json's `preserve_order` feature (#1216).
- Require `admin` for archive updates, deletion, cloning, default changes and
  `/memories/overview` in external-OIDC mode, including memory aliases (#1201).
  Add the read-scoped `/memories/available` picker and a startup policy-selection
  hook with verified application-user and archive context. Apply archive
  visibility to routing, payload-selected REST/MCP jobs, job lists/details,
  stored ingest-token identities, inventories and live/replayed SSE. Authenticate
  SSE query tokens before archive resolution. Resolved denied/missing archive
  targets and hidden/missing job IDs share 404; complete-catalog admission can
  return 403 before header/default resolution. Denied ingest archives behave as invalid tokens.
  Record archive-isolation classes and supported methods in the route inventory;
  compare registrations and probe the production router in tests. Bind runtime
  admission to the exact Axum MatchedPath template and method. Unknown templates,
  unlisted methods and missing MatchedPath default to complete-catalog admission.
  Apply route-classification admission before archive routing, cache updates or
  schema synchronization: require complete-catalog access for shared/global or
  unverified routes, including archive-create POSTs on both aliases. Resolve named
  memory SQL backup targets read-only and require the same early admission for
  public or shared-table schemas. Check job-detail visibility early too, including
  complete-catalog authority for unscoped jobs. Retain handler checks for defence
  in depth and catalog checks that filter results or event delivery.
  Gate call transcripts, shared receiver/connector/document-type operations,
  default routing changes, embedding-set binding and all shard import modes.
  Keep restricted `/health` coarse and gate detailed diagnostics.
  Require complete-catalog access for global queue/system data, database backups
  and all SQL dump restores (including named restores), named SQL exports of
  public or other schemas containing shared control tables, memory storage info,
  shared backup namespaces, archive creation/cloning, outgoing webhook management,
  shared embedding configs, global inference config mutation and its audit history.
  Recheck legacy WebSocket access before each event and webhook creator access
  before dispatch. Preserve legacy ingest tokens' stored schema/rate under default
  catalog policy; reject identity-less tokens under restrictive policy. Reject
  caller-supplied internal job controls. Scope worker attachment, linked-note,
  similarity and concept reads, wiki/relation writes, purge statistics and index
  row counts through the job's schema context. Run archive input regressions
  wherever worker integration tests run, including coverage and ci-builder. Export
  only archive-declared/referenced embedding configs and retain creation-descending
  inventory order. Scope job deduplication by canonical effective schema and
  database tenant for REST, note PATCH and worker follow-ups, including note-less
  jobs. Restore federated `all` search's public-first order and `memories_searched`.
  Fix overview's double-counted registered public notes, storage and breakdown.
  Default archive policies continue to allow the full catalog. Grant storage and policy remain
  enterprise work (`Fortemi-Enterprise/rbac#2`).

- Return the verified `tenant_id` from `/api/v1/me` using the same admitted
  identity as SSE event attribution, including live delivery and replay. Cover
  community, hosted, external-OIDC, PAT and enabled legacy credentials; keep
  unauthenticated requests at 401 even with anonymous local access (#1207).
  Resolve hosted PAT ownership with a minimal protected lookup before scoped
  validation, fixing valid PATs returning 503 under the restricted runtime role.
  Verify tenant parity and cross-tenant isolation for live and replayed SSE.

- Return verified external OIDC `azp`, optional `email`, and `email_verified`
  from `/api/v1/me`, persist token attribution for application users, and report
  authorized-party presence in decision audits (#1206). Email remains attribution
  only. PATs omit stored OIDC attribution from `/me` and decision audits.
  Consume signed `fortemi-auth` v2026.10.3 and report its claim contract 4.0.0.

- Report external OIDC resource-server authentication as `external_oidc` in
  system compatibility discovery, with the trusted issuer, accepted resources,
  pinned verifier claim contract, and effective local OAuth disablement (#1203).
  Preserve the hosted auth tuple and compatibility revision `2026-07-06` in
  all four modes; publish a typed OpenAPI response and exact auth fixtures.
  This additive, revision-compatible extension keeps consumers that do not
  support `external_oidc` failing closed for that mode.
- Admit human `read` credentials to archive-filtered SSE streams while retaining
  `mcp` admission for service credentials. Preserve the verified tenant in
  single-tenant external-OIDC authorization audits and keep audit failures
  fail-closed with 503 (#1204).
- Apply the same archive selection and tenant isolation to live SSE and bounded
  replay. Add `archive_name` and `archive_schema` attribution while preserving
  the legacy `memory` field and multi-tenant envelope compatibility (#1204).
- End SSE delivery at every credential's validated expiry, retain verified
  tenant/principal metadata in query tokens for durable authorization auditing,
  and describe bearer/query authentication in OpenAPI. Attribute worker job,
  progress, index and note events to their execution archive; filter by canonical
  schema while preserving hosted `memory` compatibility (#1204).
- Revalidate query stream users, parent credentials and current scopes on
  connect, reconnect and delivery; preserve archive names in single-tenant
  webhook envelopes. Provision disposable Redis for CI token tests and clean
  up tenant bootstrap embedding fixtures shared with shard tests (#1204).

- External-OIDC single-tenant deployments now use the configured tenant as canonical
  content, identity, memory and job owner. Startup performs an atomic, idempotent
  local-to-configured ownership upgrade; stop all old writers and follow
  `docs/content/external-oidc-upgrade.md`. Legacy archive author guards and baselines
  are repaired before serving. Separate migration credentials and a non-bypass,
  non-owner runtime role are required. Baseline comparisons resolve referenced
  configurations while preserving derived index state. Bulk note authors/tags/jobs
  and source-upsert authors/receipts commit atomically (#1205).
  Retire v2026.10.5 archive identity clones transactionally after preserving
  identities and redirecting references. Authorized external-OIDC archive
  provisioning/sync and external-OIDC/hosted vector-index maintenance now use
  a narrow administrative executor while runtime DML stays restricted. Release
  authorization lookup locks before archive synchronization, then revalidate
  handler access. Hosted reads perform no administrative maintenance. Community
  clones exclude promoted shared tables while preserving legacy identity data.

- Preserve schema-key precedence when archive pause/resume aliases collide, without
  changing a second archive. Enabled, authenticated external-OIDC legacy credentials
  bind to the configured owner for archive administration under their scope ceiling (#1205).
- Resolve archive pause/resume names and legacy schema keys to the owning archive's
  canonical worker key. Deliver community queue summaries to named memories and
  count only supported, ready jobs as pending in scoped queue events (#1205).
- Attach verified request or persisted job ownership to all event publishers,
  and publish scoped mutations after commit. External-OIDC live streams and
  replay now deliver note status, content, tag and worker updates across public
  and named memories while excluding foreign tenants (#1205).
- Release preliminary tenant connections before external-OIDC authorization,
  auditing and archive synchronization, then revalidate on the handler connection.
  Release scoped inference and event-stream transactions before SSE delivery;
  qualify concurrent archive reads and large exports with a one-connection pool (#1205).
- Seed document types during hosted provisioning and adopt the existing local
  registry into the configured external-OIDC owner at startup, retaining UUIDs.
  Scope detection and note/attachment assignments to the owning tenant so
  default-archive note creation succeeds after upgrades. Bind
  external-OIDC single-tenant writes to the configured tenant, create notes and
  attribute authors atomically, and use tenant-owned catalog, job and attachment
  configurations across default and named archives. Keep archive authors linked
  to shared application users and preserve existing archive discovery and
  selection under RLS (#1205).

## [2026.10.5] - 2026-10-12

Makes the shipped Keycloak reference realm and claim policy work as shipped,
qualified end to end against Keycloak 26.7.3. Consumes fortemi-auth 2026.10.2.

### Fixed

- Remove the unsupported `$schema` field from the shipped claim-policy example
  and reject unknown policy fields in reference-realm verification (#1200).
- Accept advertised `read`, `write`, `admin`, and `mcp` scope names in the
  reference Keycloak realm as optional no-op scopes on interactive clients;
  authority still comes only from client roles and claim-policy ceilings.
- Serve public path-form protected-resource metadata for configured external
  OIDC audiences with exact raw path matching (including percent-encoded paths),
  and valid OpenAPI path templates. Audiences are matched as stored:
  `FORTEMI_AUTH_AUDIENCES` entries lose trailing slashes when loaded, and an
  audience with a query string, or one that shares its path with another
  audience, has no path-form metadata document (404).
- Update `quinn-proto` to 0.11.19 for RUSTSEC-2026-0338 through
  RUSTSEC-2026-0342 (transitive through `reqwest`; lockfiles only).

### Added

- Add optional `MCP_HOST` to select the HTTP bind address; the default remains
  all interfaces. The Keycloak test harness binds MCP to loopback.
- Add a digest-pinned Keycloak reference-realm end-to-end test in CI covering
  PKCE, client credentials, audiences, scope ceilings, MCP, JWKS and metadata,
  using the shipped realm and claim policy with ephemeral credentials.

## [2026.10.4] - 2026-10-10

Publishes native binaries for the 2026.10.2 server line. The 2026.10.3 tag's
comprehensive test run failed on the MCP external-issuer end-to-end check
below, which again blocked native asset publication. Its images and release
entries are valid and signed. Per the release policy the correction ships as a
new patch version.

### Fixed

- The MCP `insufficient_scope` challenge names only `scope="mcp"` again. #1193
  had widened it to `"mcp admin"`, which RFC 6750 clients read as requiring both
  scopes. The `mcp` scope alone admits an MCP session.

## [2026.10.3] - 2026-10-10

Publishes the native binaries for the 2026.10.2 server. The 2026.10.2 tag's
comprehensive test run failed on a test fixture, which blocked native asset
publication; its images and release entries are valid. Per the release policy
the correction ships as a new patch version. Server behavior is unchanged from
2026.10.2.

### Added

- AWS KMS workload-identity qualification for Fortemi-Enterprise/kms#4:
  `crates/matric-crypto/tests/aws_kms_workload_identity.rs` runs in-cluster
  with only the pod's web-identity credentials, and
  `build/Dockerfile.kms-qualification` packages it as a non-root Job image.

### Fixed

- Seed the principal's `app_user` in the hosted bootstrap-request test. The
  #1191 note-to-user foreign key made it fail, and only the release suite sets
  the variable that enables it.

## [2026.10.2] - 2026-10-09

Signed correction of 2026.10.1 plus the R1 embeddings release and the ADR-110
identity work. 2026.10.1 published images and release assets, but image signing
failed, so its release was not finalized; per the release policy the correction
ships as a new patch version.

### Security

- Add single-tenant `FORTEMI_AUTH_MODE=external-oidc`: external IdP JWTs can now
  protect the full API surface outside hosted multi-tenancy, with required
  claim-policy mapping, exact resource audiences, default-tenant bootstrap,
  scope-enforcing authorization, `key_source_unavailable` as 503, and legacy
  `mm_at_`/`mm_key_` tokens disabled unless explicitly capped (#1190).
- Make OAuth discovery truthful for external IdP deployments: API and MCP
  protected-resource metadata now advertise the external issuer, Fortemi hides
  its own authorization-server metadata in that mode, 401 challenges point to
  RFC 9728 metadata, and scope denials return RFC 6750
  `insufficient_scope` challenges (#1194).
- Harden Fortemi's local OAuth authorization server: redirect URI matching now
  parses URLs before applying the RFC 8252 loopback port exception, dynamic
  client registration rejects unsafe redirect metadata, and deployments with an
  external IdP configured fail closed unless `FORTEMI_OAUTH_ALLOW_LOCAL_AS=true`
  is paired with authenticated owner consent (#1189, #1195).

### Added

- Add OIDC-backed application users (#1191): Fortemi now JIT-provisions
  tenant-scoped `app_user` principals from exact `(iss, sub)`, exposes `/me`,
  admin user enable/disable endpoints, MCP `whoami`, note/job attribution, and
  durable user-lifecycle audit records.
- Add user-bound personal access tokens (#1192): OIDC-authenticated users can
  mint expiring `mm_pat_` tokens for REST and MCP clients that cannot complete
  OAuth, with one-time token display, per-use user-status checks, scope
  intersection, OIDC revalidation suspension, admin revocation, and HMAC storage
  under an HKDF-derived deployment pepper. PATs are enabled by
  `FORTEMI_PAT_PEPPER` (Helm `personalAccessTokens.pepper.existingSecret`, or
  the optional `fortemi-pat-pepper` Secret in the hosted profiles). Without it
  the API starts normally and PATs stay disabled.
- Bearer front door for external OIDC deployments (#1197): the Helm chart and
  Kustomize base route `/api/*`, `/mcp` and
  `/.well-known/oauth-protected-resource*` straight to the API and MCP
  services with no cookie gate, with an optional Istio
  `RequestAuthentication`/`AuthorizationPolicy` pair, ingress-nginx and Istio
  identity-header stripping examples, and ingress-pod-only
  `FORTEMI_TRUSTED_PROXY_CIDRS` guidance (`docs/deployment/front-door.md`).
  The API budgets authentication failures per client IP before verification
  (`FORTEMI_AUTH_FAILURE_RATE_LIMIT`, default 20/min, then 429 with
  `Retry-After`) and caps the `Authorization` header at 8 KiB (431).
- Client onboarding for external OIDC (#1196): a reference Keycloak 26.7
  realm (`deploy/identity/keycloak/realm-example.json`, linted in CI) with a
  bearer-only `fortemi` resource client, `fortemi-api`/`fortemi-mcp` audience
  scopes, `/fortemi-users` and `/fortemi-admins` groups, a public
  `fortemi-cli` client (loopback PKCE plus device grant), pre-registered
  Claude Code, Claude Desktop, Cursor and VS Code clients, locked-down
  anonymous client registration, refresh rotation without default
  `offline_access`, and a `fortemi-service-example` confidential client; a
  matching claim policy (`deploy/identity/claim-policy.example.json`,
  `scope_source=mapping`, `fortemi-cli` ceiling without `admin`); a
  `fortemi-login` sign-in helper (`tools/fortemi-login/`, OS keychain
  storage); and a [connection guide](#/getting-started-connect)
  (`docs/content/connect.md`).
- Harden MCP HTTP auth so sessions are bound to the verified principal,
  `/messages` and Streamable HTTP requests use the current request bearer, user
  requests never fall back to `FORTEMI_API_KEY`, session ids are logged only as
  truncated hashes, `MCP_RESOURCE_URI` must match an accepted audience, and
  separate-resource deployments can opt into RFC 8693 token exchange (#1193).

### Changed

- Add the R1 embedding space contract surface: configs can store a canonical
  `space_contract` JSON value with computed `space_id`, sets expose the
  inherited values and can be listed by `space_id`, and Knowledge Shard 2.1.0
  preserves and validates the hash (#1174).
- Add Knowledge Shard `2.1.0/full-v1` for configurable embedding storage:
  exported embedding configs declare `dimension` and `vector_type`, importer
  preflight rejects vector/dimension/type mismatches, import preserves non-768
  and `halfvec` vectors, and exports keep using the existing contract unless a
  non-768 or `halfvec` set requires the new one (#1175).
- Replace per-config/set-list HNSW indexes with stable `(dimension, vector_type)`
  shape indexes built by asynchronous `build_set_index` jobs. Set/config
  creation and shard import now enqueue concurrent builds instead of rebuilding
  inline, and embedding sets gain `defer_index_build` plus
  `POST /api/v1/embedding-sets/{id}/build-index` for bulk loads (#1175/#1181).
- Scope re-embedding deletes to the target embedding set: set-scoped
  `ReEmbedAll` now queues child embedding jobs with set/schema batch context,
  default re-embedding only replaces default-set rows, external sets stay
  read-only for background jobs, and `RefreshEmbeddingSet` can optionally queue
  stale rows by contract or chunk/doc-hash mismatch while reporting child batch progress
  through the existing job status result (#1182).
- Add R1 entity profile vectors on the embedding table, idempotent profile-vector
  upsert/delete storage APIs, profile-to-profile similarity endpoints plus MCP
  `find_similar_entities`, and Knowledge Shard 2.1.0 round-trip fields for
  profile vector metadata (#1183).
- Add entity-keyed external profile embedding run imports for R1: streamed
  NDJSON uploads verify `body_sha256`, order by `previous_run_id`,
  idempotently journal in `embedding_import_run`, apply through
  source-addressed entity upsert plus profile-vector storage, and expose REST
  run reports; server-side run folders remain admin-only and confined under
  `FORTEMI_VECTOR_IMPORT_ROOT` (#1177/#1186).
- Add R1 vector index operations: per-set `ef_search` is applied to semantic,
  embedding, entity-vector, and hybrid searches; admin index health reports
  HNSW validity, table statistics, set row drift, and optional recall probes;
  large profile-vector imports schedule deduplicated `ANALYZE embedding` jobs;
  and the default database suite now guards HNSW recall for 1024-dimensional
  clustered vectors (#1181).

### Fixed

- Refresh the OpenBao token while signing release images, so a release with
  many image subjects no longer fails when the AppRole token's five-minute TTL
  expires mid-run. This is what left the 2026.10.1 images unsigned.
- Keep the MCP core tool contract at 45 tools (embedding-run and similarity
  tools stay in full mode) and declare `space_contract` as a JSON object so all
  tool schemas validate as JSON Schema draft 2020-12.

## [2026.10.1] - 2026-10-09

First published release of the 2026.10 line. It contains everything listed under
2026.10.0. The signed `v2026.10.0` tag stays as published but produced no images
or release assets: its release pipeline stopped at the documentation-shard
freshness gate. Following the release policy, the correction ships as a new
patch version instead of a re-tag.

### Fixed

- Regenerate the bundled documentation shard (`docker/seed-data/fortemi-docs.shard`)
  and its receipt for this version, so the shard-freshness release gate passes.

## [2026.10.0] - 2026-10-09

### Highlights

- Fortémi now ships signed multi-architecture API, bundle, standalone MCP, and
  hosted image variants for `linux/amd64` and `linux/arm64`.
- Kubernetes operators get the first Helm chart and Kustomize base for split
  API, worker, MCP and migration workloads on external PostgreSQL 18 and Redis.
- Hosted and MCP deployments fail closed in more places: MCP authentication is
  on by default, hosted unsafe realtime and diagnostic routes are closed, and
  hosted readiness now reflects KMS availability.
- OAuth registration, authorization and external-issuer token handling are
  stricter, with explicit `mcp` scope registration for MCP clients.
- External IdP groups and roles (for example Keycloak `/fortemi-operators`) map
  to Fortemi scopes through `FORTEMI_AUTH_CLAIM_POLICY_FILE`, with an optional
  OAuth client allowlist and service-principal classification (#1152, built on
  fortemi-auth `v2026.10.0`).
- Memory export gains a point-in-time full and incremental contract exposed over
  REST and MCP.

### Breaking changes / config semantics

- MCP no longer falls back to `https://fortemi.com`; configure
  `MATRIC_API_URL`, `FORTEMI_URL`, or `MCP_API_LAYOUT` (`bundle` or `sidecar`),
  otherwise startup fails closed (#1171).
- MCP HTTP requires authentication by default. Anonymous MCP requires
  `REQUIRE_AUTH=false` and `I_UNDERSTAND_NO_AUTH=true`, and is refused in hosted
  mode (#1171).
- OAuth clients registered with only `read` can no longer request `mcp`;
  re-register MCP clients with `mcp read write` (#943/#944).
- `FORTEMI_OAUTH_DYNAMIC_REGISTRATION` defaults to `enabled` for self-hosted and
  `disabled` for hosted; `FORTEMI_OAUTH_AUTHORIZE_OWNER_AUTH` defaults to
  `none` for self-hosted and must be `disabled` in hosted mode (#943/#944).
- Hosted mode returns `401`/`503` for `/api/v1/ws`,
  `/api/v1/ingest/stream`, and `/api/v1/health/*` knowledge diagnostics until
  those routes are tenant-transaction qualified (#1163/#1164).
- The all-in-one bundle can run non-root as uid/gid `999`; root starts remain
  supported, but root-owned credential files can force MCP client
  re-registration on first non-root start (#1173).
- Release images are multi-architecture, add `fortemi-mcp:<version>`, and add
  `fortemi:<version>-hosted` for hosted KMS-capable deployments (#623/#1172).
- Hosted `/readyz` includes cached KMS/key-provider health (#1170).
- OTLP traces and metrics are available when `OTEL_*` enables export (#1156).
- Path-bearing HTTPS issuers such as `/realms/<name>` are accepted without
  `FORTEMI_ALLOW_LOCAL_ISSUER`; local-issuer allowance no longer permits HTTP to
  public hosts (#1155).
- MCP accepts external-issuer tokens only through API token-info verification,
  requires `mcp` scope at the transport, and rejects refresh tokens (#1151).
- Point-in-time memory export is available through REST and
  `export_memory_snapshot` (#1157).
- Managed PostgreSQL deployments require PostgreSQL 18 because migrations and
  runtime SQL use native `uuidv7()` (#1161).

### Breaking Changes

- **Authorization requests may only ask for scopes the client registered (#943).**
  `/oauth/authorize` answers `invalid_scope` when a requested scope is not in the
  client's registered scope. Clients registered without `scope` get `read`, so an
  MCP client (for example Claude Code) that registered that way can no longer
  request `mcp`. Migration: re-register the client with the scopes it requests,
  for example `{"scope":"mcp read write"}` on `POST /oauth/register` or
  `matric-api admin oauth-client register --scope "mcp read write"`, then
  reconnect. With no `scope` parameter, the registered scope is requested.

### Configuration Semantics Changes

- **MCP has no hosted default API URL (#1171).** The MCP server used to send
  API calls, and bearer tokens, to `https://fortemi.com` when `FORTEMI_URL` and
  `ISSUER_URL` were unset. It now resolves `MATRIC_API_URL`, then `FORTEMI_URL`,
  then `http://127.0.0.1:${MCP_LOCAL_API_PORT:-3000}` when `MCP_API_LAYOUT` is
  `bundle` or `sidecar`. Otherwise it exits at startup with a configuration
  error. `ISSUER_URL` is no longer used as the API address; set `FORTEMI_URL`
  where only `ISSUER_URL` was set before. `MATRIC_API_URL` is now honored (it
  was documented but ignored). User-facing upload/download links use
  `ISSUER_URL`, else the API URL. The Docker bundle sets `MCP_API_LAYOUT=bundle`
  and no longer injects a `MATRIC_API_URL` default, so an operator-set
  `FORTEMI_URL` keeps working.
- **MCP HTTP transport requires authentication by default (#1171).** It follows
  the API's ADR-094 pairing: `REQUIRE_AUTH` defaults to `true`; anonymous MCP
  needs `REQUIRE_AUTH=false` plus `I_UNDERSTAND_NO_AUTH=true`; `REQUIRE_AUTH=false`
  alone, or with `FORTEMI_MULTI_TENANT=true`, stops startup. Security booleans
  accept only `true`, `false`, `1` or `0`. Before, an unset `REQUIRE_AUTH`
  admitted unauthenticated MCP requests. The Helm chart and Kustomize base now
  pass `I_UNDERSTAND_NO_AUTH` to the MCP pod.
- **Dynamic client registration policy (#944).** New
  `FORTEMI_OAUTH_DYNAMIC_REGISTRATION=enabled|admin|disabled`. Community
  deployments default to `enabled` (unchanged behavior). `FORTEMI_MULTI_TENANT=true`
  defaults to `disabled` and refuses `enabled`. `admin` requires a bearer credential
  with the `admin` scope; `disabled` returns a stable `403`. Discovery advertises
  `registration_endpoint` only in `enabled` mode.
- **Registration responses no longer return `registration_access_token` or
  `registration_client_uri` (#944).** Fortémi has no RFC 7592 management routes,
  and the URI returned 404. Registration now rejects a `token_endpoint_auth_method`
  other than `client_secret_basic` or `client_secret_post`, and a body that is not
  JSON returns `400` (the policy check runs before the body is parsed).
- **The Docker bundle provisions its MCP introspection client with the new
  `matric-api admin oauth-client register` command (#944)** instead of calling
  `POST /oauth/register`, so it works in every registration mode.
- **Optional resource-owner authentication at `/oauth/authorize` (#943).** New
  `FORTEMI_OAUTH_AUTHORIZE_OWNER_AUTH` (`none`, `api_key`, `trusted_header`,
  `api_key,trusted_header`, or `disabled`) and `FORTEMI_OAUTH_OWNER_HEADER`.
  Community deployments default to `none`, the existing approve-only behavior,
  and log a startup warning; `api_key` (a Fortémi credential holding the requested
  scopes) or `trusted_header` (a user signed in by a proxy such as oauth2-proxy,
  accepted only from `FORTEMI_TRUSTED_PROXY_CIDRS`) is recommended. Hosted mode
  accepts only `disabled` and refuses `none`. With owner authentication, codes and
  the tokens issued from them record the owner subject.
- **Authorization requests are validated before any redirect (#943).** An
  unknown client or unregistered `redirect_uri` gets a local `400` page, including
  on denial (the old POST denial redirected to any request-supplied URI). The
  client must be registered for `authorization_code`; requested scopes must be a
  subset of the client's registered scopes (see Breaking Changes); PKCE, when sent,
  must be `S256`. These protections apply in every owner-authentication mode. Consent is bound to a single-use server-side transaction with a CSRF
  token and a `SameSite=Strict` cookie, cross-site POSTs are refused, and the
  form no longer carries client, redirect, scope or PKCE fields. Pending
  transactions are held in process memory (one replica, or sticky routing).
- **Authorization responses carry `iss` (RFC 9207, #943)**, and discovery
  advertises `authorization_response_iss_parameter_supported: true`. Successful
  and error redirects use `303 See Other`. Authorization pages send
  `Content-Security-Policy: frame-ancestors 'none'`, `X-Frame-Options: DENY` and
  `Cache-Control: no-store`, and no longer contain script.

### Security

- **Hosted mode closes `/api/v1/ws` and `/api/v1/ingest/stream` (#1163).**
  Both routes skipped authentication and had no tenant binding. With
  `FORTEMI_MULTI_TENANT=true` they are no longer auth-exempt: a request without
  a valid bearer gets `401`, and a verified tenant bearer gets `503` ("has not
  completed tenant transaction migration") because neither route runs on a
  tenant transaction yet. This applies even if `REQUIRE_AUTH=false`, so the
  legacy WebSocket can no longer upgrade anonymously in hosted mode. Use
  `GET /api/v1/events` (bearer, `mcp` scope) for hosted events. Community and
  desktop behaviour is unchanged. Tenant-bound WebSocket and ingest-stream
  support remains open under #1163.
- **Hosted mode closes the `/api/v1/health/*` knowledge diagnostics (#1164).**
  `/api/v1/health/knowledge`, `orphan-tags`, `stale-notes`, `unlinked-notes`,
  `tag-cooccurrence` and `access-frequency` were public and read tenant
  knowledge with no tenant binding (the knowledge summary also reported
  deployment-wide blob counts). With `FORTEMI_MULTI_TENANT=true` they return
  `401` without a valid bearer and `503` with one. Liveness and readiness
  (`/health`, `/livez`, `/readyz`) and the aggregate `/api/v1/health/streaming`
  probe stay public and unchanged; the route qualification matrix now lists
  the streaming probe as `public_protocol`. Community and desktop behaviour is
  unchanged.

### Export

- `POST /api/v1/memory/export` (`read` scope) and the MCP tool
  `export_memory_snapshot` export the active memory from one consistent
  snapshot under the new `memory-export/1.0.0` contract (#1157). Records are
  canonical JSON lines in a fixed order. The manifest carries per-type counts,
  SHA-256 digests, the selection, the producer version and git SHA, the
  schema (migration) version, and a monotonic high-water mark.
  `mode: "incremental"` with `since` returns changed records plus delete
  tombstones. Applying it to the previous full export equals a full export at
  the new mark.
- The high-water mark comes from per-row `xid8` change stamps bounded by the
  snapshot's `xmin`. A writer that commits after the export has read cannot
  slip below the mark, so concurrent writes never tear an export or go missing
  from the next incremental. Exports run read-only: hosted requests use the
  tenant transaction, and community requests run in `REPEATABLE READ READ
  ONLY`. See ADR-109 and `contracts/memory-export/`.
- Migration `20261008000000_memory_export_change_tracking` adds
  `export_change_xid` and stamp/tombstone triggers to `note`,
  `note_original`, `note_revised_current`, `note_tag`, `link` and
  `collection`, in `public` and every archive. It also adds a tenant-scoped,
  RLS-forced `export_tombstone` table. Existing rows are stamped `0` without a
  table rewrite. After restoring a database backup, take a fresh full export.
- Migration `20261008010000_memory_export_trigger_fast_path` takes tombstone
  work off the insert path and skips unchanged-row updates. Clearing a
  tombstone on every insert roughly doubled insert cost on the exported tables
  and pushed AL-PERF01 archive import below its approved throughput floor.
  Export now ignores tombstones whose key is live again.

### Deployment

- Document managed PostgreSQL compatibility in
  `docs/deployment/managed-postgres-compatibility.md`: PostgreSQL 18 is the
  minimum because migrations use the built-in `uuidv7()`; required extensions,
  who must create them, and an RDS / Aurora / CloudNativePG / self-managed
  matrix. `pg_bigm` is optional and CJK search falls back to `pg_trgm` without
  it. CI now fails when a migration adds a `CREATE EXTENSION` that the matrix
  does not list (#1161).
- Add a Helm chart at `deploy/helm/fortemi/` that runs the API, the job worker
  and the MCP server as separate Deployments on external PostgreSQL 18 and
  Redis (#1153). The API runs with `WORKER_ENABLED=false`; the worker scales
  and autoscales on its own. Migrations run as a `pre-install,pre-upgrade` hook
  Job using the new `matric-api --migrate-only` mode, which applies migrations
  with `MIGRATION_DATABASE_URL` in hosted mode and exits. The chart reads all
  credentials from existing Secrets and includes `/livez` and `/readyz` probes,
  PodDisruptionBudgets, HPAs, a workload-identity ServiceAccount, an example
  NetworkPolicy, Ingress and Gateway API routes, and a hosted single-tenant
  values file. New `Dockerfile.mcp` builds a standalone MCP image. CI lints,
  renders and schema-validates the chart. Chart version tracks the workspace
  CalVer. See `docs/deployment/kubernetes-helm.md`.
- Add a Kustomize base at `deploy/kustomize/base/` for GitOps platforms that
  render with Kustomize and reconcile with Argo CD (#1153 follow-up). It has
  the chart's API / worker / MCP / migration split as plain manifests, sets no
  namespace and names images without versions (`fortemi/server:pinned`), so an
  overlay referenced by commit pins each image by digest in `images:`. All
  pods run as uid 1000 with a read-only root filesystem, all capabilities
  dropped, RuntimeDefault seccomp and no service account token. NetworkPolicy
  is default-deny with explicit allows. The migration Job is an Argo CD Sync
  hook (`BeforeHookCreation`, wave 1). Components cover the hosted
  single-tenant profile, the MCP OAuth client, autoscaling, disabled
  attachments (#1160), OTLP export (#1156) and running without MCP. An example
  overlay is at `deploy/kustomize/examples/single-tenant/`. New
  `scripts/ci/kustomize-helm-parity.sh` builds every kustomization,
  schema-validates it, and fails the Helm Chart Lint job if the Kustomize and
  Helm workload sets differ. Kustomize v5.8.1 is checksum-pinned. The chart's
  default `env` now sets `FORTEMI_MULTI_TENANT: "false"` explicitly. This is
  the Community Edition default the migration Job already used.
- The all-in-one bundle runs non-root (#1173). Started as the image's
  `postgres` account (uid/gid 999, `--user 999:999` or `runAsUser: 999`), the
  entrypoint runs PostgreSQL 18, the API and MCP as that user with no `chown`
  and no added capabilities; the image pre-owns every path it writes besides
  `PGDATA`, and a `PGDATA` owned by another user fails with an instruction to
  use a subdirectory of the volume. Root starts (Docker Compose default) are
  unchanged. A first non-root start on a volume from a root run registers a
  new MCP client because the old credentials file is root-owned.
- New `deploy/kustomize/examples/bundle-restricted/` runs the bundle in a
  namespace enforcing Pod Security `restricted` (runAsNonRoot, uid 999,
  RuntimeDefault seccomp, all capabilities dropped). Writable paths: the
  `fortemi-bundle-state` PVC at `/var/lib/fortemi` (`pgdata/`, `files/`,
  `backups/`), a memory `emptyDir` at `/dev/shm`, and the image-owned `/tmp`,
  `/var/run/postgresql` and `/var/log/{matric,postgresql,fortemi}`. The new
  `pod-security-restricted` CI job builds the bundle and runs
  `scripts/ci/test-pod-security-restricted.sh`: a kind 1.37 cluster (pinned
  kind, kubectl and node image), a root-pod negative control, then the bundle
  must become Ready with every process at uid 999 and an empty effective
  capability set, keep its state on the PVC as uid 999, and answer `/health`
  and `/readyz`. Because the CI host's inotify instance limit (128) crashes
  kube-proxy's config-file watcher, the test re-runs kube-proxy with the same
  settings as flags.

### Release Supply Chain

- Release CI has a new `sign-release-images` job (#1158). For every published
  API and bundle digest in the Gitea registry and GHCR, it generates an SPDX
  2.3 SBOM per platform (syft 1.52.0). It signs the digest with cosign v3.1.3,
  recursively for multi-platform indexes, attaches `spdxjson` and SLSA v1
  `slsaprovenance1` attestations, and verifies all of them against the
  committed public key before `finalize-releases` runs. Both tools are
  version- and SHA-256-pinned (`ci/digests.txt`). Subjects come from the
  release receipts, so future split images are covered automatically.
- Signing uses a non-exportable OpenBao Transit key
  (`COSIGN_KEY_REF=hashivault://fortemi-release-cosign`) through the CI
  AppRole, with no public transparency-log upload. Release tags fail until the
  operator provisions the key, the `ci/vault-ci-fortemi-cosign.hcl` grant and
  `docs/security/cosign.pub`. Other refs generate SBOMs only and log that
  signing was skipped. The SBOM, provenance and signature controls move from
  `deferred` to `pending-activation` in the release-evidence policy.
- New guide `docs/deployment/image-promotion.md` covers verification commands,
  promotion by digest into ECR or other private registries with signatures
  and attestations (`oras copy -r`), Kyverno and policy-controller admission,
  and key provisioning and rotation.
- Release images are multi-architecture (#623). `publish-release` builds the
  API image (`fortemi:<version>`, also used by the worker and migration Job),
  the new standalone MCP image (`fortemi-mcp:<version>`, referenced by the
  Helm chart and Kustomize base) and the bundle (`fortemi:bundle-<version>`)
  once each, as `linux/amd64` + `linux/arm64` indexes, and pushes them to the
  Gitea registry. `publish-github` then copies each index to GHCR by digest
  with `docker buildx imagetools create`, so both registries serve identical
  index and platform digests; the old GHCR-side arm64 bundle rebuild and its
  registry cache are gone. The release-evidence policy now expects both
  platforms for every family in both registries, and `verify-ghcr-release`
  checks both platform images' revision and version labels anonymously.
- The Rust builder stages of `Dockerfile` and `Dockerfile.bundle` run on the
  build host's platform and cross-compile with the Debian bookworm cross
  toolchain (`docker/rust-cross-build.sh`), so arm64 images never compile Rust
  under QEMU; only the arm64 runtime stages (package installs, copies) are
  emulated. A full no-cache two-platform build takes about 4 minutes for the
  API image and 6 minutes for the bundle on the release runner, against about
  70 minutes for the previous emulated arm64 bundle build. Local
  `docker build` keeps working for the host platform.
- Before anything reaches GHCR, the release job runs the arm64 API and bundle
  images under QEMU, requires `/health`, and uploads receipts with the index
  and platform digests (`container-smoke-evidence-<run-id>`). This is emulated
  arm64 evidence; there is no native arm64 runner.
- The binfmt handler and the BuildKit image used for release builds are now
  pinned by digest (`scripts/ci/setup-multiarch-buildx.sh`, `ci/digests.txt`).
- The first release that publishes `ghcr.io/fortemi/fortemi-mcp` creates a
  private GHCR package. An organization owner must make it public once; until
  then `verify-ghcr-release` fails its anonymous pull and the release is not
  finalized (`docs/deployment/image-promotion.md#public-ghcr-packages`).
- Release CI publishes a hosted image variant, `fortemi:<version>-hosted` and
  `fortemi:latest-hosted`, built from the same `Dockerfile` with
  `FORTEMI_API_FEATURES=hosted-auth,otel,kms-aws,kms-vault` (#1172). It is a
  `linux/amd64` + `linux/arm64` index in both registries, gets a release
  receipt (new `hosted` evidence family) and is signed with SBOM and
  provenance attestations like the other images. Use it for
  `FORTEMI_MULTI_TENANT=true` with `FORTEMI_KEY_PROVIDER=aws-kms` or
  `vault-transit`; the plain `<version>` image has no KMS backend and hosted
  startup refuses to run on it. Image per profile: Community Edition API,
  worker and migrations `fortemi:<version>`; hosted single-tenant
  `fortemi:<version>-hosted`; MCP `fortemi-mcp:<version>`; all-in-one bundle
  `fortemi:bundle-<version>`.
- New `scripts/ci/smoke-hosted-image.sh` starts a hosted image in hosted mode
  against a disposable OpenBao 2.3.1 Transit server (TLS from a per-run CA,
  derived non-exportable key, least-privilege runtime token), PostgreSQL with
  the two hosted roles, and Redis, and fails unless `/readyz` returns 200 with
  `key_provider` ready. A new `hosted-image-smoke` CI job runs it on every
  pull request and main build; release tags run it on the published amd64 and
  arm64 (QEMU) images before GHCR promotion. `FORTEMI_API_FEATURES` joins the
  reviewed public build arguments, and the release-evidence verifier's
  build-argument check now actually matches workflow text (its pattern
  previously required a literal backslash and never fired).

### Hosted

- Add the `FORTEMI_ATTACHMENTS_ENABLED` operator switch (default `true`, strict
  boolean) to disable attachment ingestion in any deployment mode (#1160).
  When `false`, attachment upload, download and derivative routes (tus,
  thumbnails, sprites, subtitles, range downloads) return `404` with problem
  code `attachments_disabled`; hosted startup no longer requires a malware
  scanner or attachment storage; attachment-backed jobs and shard imports with
  attachments fail closed; `/health`, `/api/v1/system/compatibility`, the
  operator OpenAPI document and the MCP attachment tools reflect the disabled
  state. Re-enabling restores the existing scanner prerequisites.
- Add `matric-api admin bootstrap`, an idempotent tenant and first-operator
  provisioning command run with `MIGRATION_DATABASE_URL` (#1159). It creates or
  updates the active `tenant_registry` row (explicit `--tenant-id`, or a stable
  UUIDv5 derived from `--slug`) and seeds the tenant's default memory baseline
  (default embedding configuration, embedding set and SKOS scheme) under the
  tenant's own scope, then prints the value to configure for
  `FORTEMI_AUTH_TENANT_CLAIM`. A repeated run reports `unchanged`; `--dry-run`
  plans in a rolled-back transaction; `--json` emits machine-readable output.
  Output never contains database URLs or credentials. See
  `docs/deployment/hosted-bootstrap.md`.
- Publish the single-tenant dedicated route qualification matrix in
  `docs/deployment/hosted-route-qualification.md` (#1154). Every registered
  operation is classified `qualified`, `gap`, `excluded` or `public` from the
  hosted tenant-transaction gate in `route_policy.rs`, and a unit test fails
  when the committed matrix drifts. `/api/v1/system/compatibility` now reports
  `deployment.hosted_profile` (`single_tenant_dedicated` and the route classes
  with qualified operations) in hosted mode; `hosted_multi_tenant_ready` stays
  `false`.
- Fix hosted collection routes (`/api/v1/collections/{id}`, its notes and
  export), which always returned `403`: authorization now resolves the
  collection on the verified tenant's transaction instead of an unscoped pool
  hidden by row security. `POST /api/v1/notes/{id}/move` leaves the hosted
  gate and returns `503`; it was always denied and does not prove note or
  target-collection visibility. Set membership with `collection_id` on note
  creation.
- CI runs the hosted search and memory-context tests (`scoped_search_tests`)
  and a new hosted collections/export test against the disposable database.

### Observability

- Export traces and metrics over OTLP/HTTP or OTLP/gRPC (#1156). The feature is
  behind the `matric-api` Cargo feature `otel`, which the published images now
  build (`FORTEMI_API_FEATURES=hosted-auth,otel`). Export stays off until the
  standard `OTEL_*` variables opt in: an `OTEL_EXPORTER_OTLP_*ENDPOINT`, or
  `OTEL_{TRACES,METRICS}_EXPORTER=otlp`. `OTEL_SDK_DISABLED=true` always wins.
- HTTP server spans are named by route template and continue inbound W3C
  `traceparent`. Jobs queued during a traced request carry the trace in the
  reserved payload key `_fortemi_traceparent`; the worker removes it before
  handlers run and parents `job.execute` on it. Ollama and OpenAI-compatible
  provider requests send `traceparent`. The MCP server forwards a validated
  inbound `traceparent` (tool-call `_meta` or HTTP header) on its API calls.
- New metrics: HTTP request duration and in-flight requests by route
  template and class, job execution duration, queue depth, oldest pending
  age, inference latency, DB pool usage, Redis quota admission decisions and
  key-provider operation outcomes. All labels come from bounded sets with no
  tenant ids, content or raw paths. See `docs/content/observability.md`.
- A redacting span processor drops sensitive attribute keys, masks
  credential-, URL- and email-shaped values, and strips span events before
  export.
- `RUST_LOG` now filters only the stdout/file log sink. Exported spans use
  `FORTEMI_OTEL_TRACES_FILTER` (default `info`). With export disabled,
  logging behaves as before.
- `scripts/test-otel-collector.sh` checks export end to end against a
  digest-pinned OpenTelemetry Collector over both protocols. CI runs it.
- Hosted `/readyz` now reflects key-provider health after startup (#1170). A
  cached signal, fed by every seal, unseal and rewrap call and a low-rate
  canary (`FORTEMI_KMS_HEALTH_CANARY_SECS`, default 60, `0` disables), reports
  throttling and provider outages as `degraded` (still ready) and a disabled,
  pending-deletion, denied or missing current key as `unavailable` (503) until
  a later call succeeds. A missing key version on unseal or rewrap of existing
  data fails only that request. Probes never call the provider. The body adds a
  `key_provider` object; existing fields are unchanged.
- Seal, unseal and rewrap are metered for every provider backend (#1170).
  `fortemi.kms.operations` gains `fortemi.kms.retryability`
  (`none`/`retryable`/`terminal`), a new `fortemi.kms.operation.duration`
  histogram records latency, and the unreleased `decrypt` operation label is
  replaced by `unseal`.

### Authentication

- Map external IdP group and role claims to Fortemi scopes with
  `FORTEMI_AUTH_CLAIM_POLICY_FILE` (#1152). Deny by default: unmatched values grant
  nothing and malformed claims are rejected with `invalid_authorization_claim`.
  Optional client allowlist (`client_not_allowed`) and service-principal
  classification for client-credentials callers (Fortemi/fortemi-auth#52).
  Authorization audit records `principal_kind` and matched rule ids in
  `scope_grants`, never raw group values. Consumes fortemi-auth `v2026.10.0`
  (contract 2.0.0).

- The MCP server accepts externally issued OIDC tokens by delegating
  verification to a new hidden `GET /api/v1/auth/token-info` route, so MCP and
  REST share one verifier contract (#1151). Verified tokens need `mcp` scope at
  the MCP transport (403 `insufficient_scope` otherwise); invalid external tokens
  are always rejected, and `FORTEMI_MULTI_TENANT=true` forces MCP authentication.
  New `MCP_RESOURCE_URI` sets the RFC 9728 resource to the API audience.
- The MCP server rejects refresh tokens presented as bearer credentials
  (`mm_rt_…` or introspection `token_type` other than `Bearer`). Previously an
  active self-issued refresh token was admitted to an MCP session.
- When the API refuses a verified external token (unknown or inactive tenant,
  or policy denial), the MCP server now answers 403 `access_denied` with a plain
  `Bearer` challenge instead of `error="insufficient_scope", scope="mcp"`, which
  told clients to re-request a scope the token already carried (#1151).
  `scripts/test-mcp-external-issuer.sh` runs the external-issuer matrix end to
  end against a disposable OIDC fixture, PostgreSQL and Redis in CI.

- Accept path-bearing HTTPS OIDC issuers such as Keycloak's
  `https://idp.example.com/realms/<name>` without `FORTEMI_ALLOW_LOCAL_ISSUER`
  (#1155). Trailing slashes are removed; the token `iss` must match the rest
  exactly. Query, fragment, userinfo, dot, empty and percent-encoded path
  segments are rejected.
- `FORTEMI_ALLOW_LOCAL_ISSUER` now governs only local and private issuer hosts
  (loopback, RFC 1918, IPv6 unique-local and link-local, single-label names,
  `.local`, `.lan`, `.internal`, `.home.arpa`). It no longer permits plain HTTP
  to a public host. Deployments that relied on that combination must move the
  issuer to HTTPS.

## [2026.9.11] - 2026-09-20

### Contracts

- Publish the validation `1.0.1` authority declaration for the independent
  `@fortemi/react` dataset execution consumer at signed implementation commit
  `6718e9f930193a12b8aed27b61ebf9c47871ac44` (#1131,
  `Fortemi/fortemi-react#412`).
- Refresh the authority manifest digest without changing wire schemas,
  canonical vectors, negative vectors, runtime behavior, or maturity.

### Verification And Boundaries

- Re-run the producer contract verifier across all 11 manifest files and the
  positive, degradation, schema, capability, resource, tamper, and producer
  receipt vectors.
- Published-package and actual live-service qualification remain consumer-owned.
  This metadata release does not promote the alpha live persistence boundary,
  does not change any Knowledge Shard profile, and does not clear suite `NO-GO`.

## [2026.9.10] - 2026-09-17

### Added

- Add the versioned lifecycle-purge authority with bounded previews, atomic
  relational erasure, resumable blob/search cleanup, content-free terminal
  receipts and restore-time re-erasure (`Fortemi/fortemi#1092`).

### Fixed

- Preserve schema-valid Knowledge Shard tag strings during validated restore
  without applying live authoring normalization or deriving inline hashtags
  (#1145). Ordinary note creation and editing retain their existing tag grammar.
- Preserve retained identities and unselected state during scoped schema-2
  `full-v1` replacement (#1147). Graph/community children, history, revisions,
  provenance, SKOS records, attachments and embedding memberships follow their
  selected owners; an existing reference alone does not grant deletion authority.
- Update retained vectors, embedding sets and SKOS coordinates in place, permitting
  selected key exchanges while rejecting collisions with independent live owners.
  Invalid remaining references reject and roll back instead of cascading away.
- Separate archive configuration declarations and explicit bootstrap custody from
  shared native records. Scoped replacement and explicit archive wipe preserve
  sibling archive state and shared configuration values.
- Suppress native authoring side effects only during validated shard restore,
  preserving declared history, timestamps and SKOS snapshots. Forward migrations
  retain ordinary native behavior and add final-state SKOS cycle, depth and
  cardinality constraints with tenant/archive writer coordination.
- Scope automatic embedding membership selection, criteria evaluation and inserts
  to the triggering note's tenant and schema. Qualified archive writes no longer
  consult public sets, and privileged test connections cannot select foreign
  tenant sets. Invoker privileges, forced RLS, composite foreign keys, tombstone
  suppression and import guards remain intact; existing rows are not backfilled.

### Testing

- Add synthetic PostgreSQL/archive conformance for exact preview outcomes,
  concurrent replay, shared blobs, duplicate cleanup, stale/expired previews,
  source journals and restore retry after a post-commit crash.
- Add producer-owned REST read and mutation fixtures for the React remote adapter
  (#1146), plus fixed cross-runtime relationship and native-restore corpora.
- Bootstrap fresh CI databases through the actual SQLx migration runner, checking
  migration checksums and repeated initialization. Refuse nonempty application
  databases instead of fabricating a migration ledger.
- Refresh the concurrent-writer test observer's activity snapshot on each poll,
  preserving real transaction barriers and final graph assertions.
- Serialize library tests that share the disposable PostgreSQL fixture and give
  hosted least-privilege role checks explicit per-test credentials.
- Run Titan GPU integration under the host lease, preserving the existing
  capacity refusal and restoring paused idle runners on every exit path.

### Compatibility And Upgrade

- Apply the 21 forward migrations after 2026.9.9 through the lifecycle-purge
  migration using the normal migration runner. Previously applied migrations
  are unchanged.
- Knowledge Shard schema/profile authorities, REST/AsyncAPI contracts and
  consumer advertisement receipts are unchanged. These runtime corrections do
  not expand `core-v1`, `full-v1` or `record-v1`.
- Local and source-CI results are not released-artifact qualification. Remaining
  authenticated/public, worker, platform and coordinated producer/consumer
  acceptance must use exact published artifacts and clean destinations. Historical
  matrix cells retain their original source, profile and platform boundaries.
- Standard public builds retain their existing feature profiles. OpenBao Transit
  remains a separately configured and qualified internal `kms-vault` build.
  Full original Lane B acceptance and the suite NO-GO remain in force.

## [2026.9.9] - 2026-09-09

Corrective release carrying the OpenBao provider and tenant-isolation fixes prepared in 2026.9.8.

### Release recovery

- Preserve the immutable v2026.9.8 tag and failed authority-gate evidence. That tag was signed with the commit key rather than the required release key; tag CI rejected it before server image, release entry or native publication. Builder prerequisites were published separately. This correction uses the canonical release signer and verifies the published release-key fingerprint before pushing.
- Correct the release runbook to use `tools/release/cut-tag.sh` and require main/comprehensive validation before publishing a stable tag.
- Standard public API images retain `hosted-auth`; OpenBao activation still requires the separately configured internal `hosted-auth,kms-vault` build and deployment qualification.

## [2026.9.8] - 2026-09-09

**Rejected before server publication:** the tag used the commit-signing key and failed the release-authority gate. Superseded by 2026.9.9; the original tag is preserved.

### Added

- Implement the opt-in `kms-vault` OpenBao Transit provider with independent custom CA trust, protected rotating token files, context-bound encryption, and same-DEK rewrap. Internal hosted builds explicitly enable `hosted-auth,kms-vault`; standard public images retain their existing feature profile (fortemi-enterprise/kms#1).

### Fixed

- Isolate hosted note creation, object authorization and Server-Sent Events by the authenticated tenant. Prevent cross-tenant access and delivery while preserving same-tenant flows (#1144).
- Correct published CA configuration links.

### Verification

- Disposable HTTPS OpenBao qualification covers both key strategies, token renewal/replacement/expiry, policy denial, context mismatch, key rotation and rewrap, TLS rejection, and outage recovery. The isolated Lane A deployment was separately qualified against its recorded exact source and internal image; this release does not qualify an arbitrary deployment or add KMS to standard public binaries.

## [2026.9.7] - 2026-09-07

### Added

- Configure additional CA trust for hosted OIDC discovery and JWKS with `FORTEMI_AUTH_CA_BUNDLE`, including read-only container mounts and explicit startup errors for invalid files (#1144).
- Include the hosted verifier in standard API/bundle builds; hosted runtime activation still requires its separate key-provider, quota and database-isolation configuration.

### Changed

- Pin the immutable fortemi-auth v2026.9.0 authority and updated release-policy receipt, retaining contract 1.1.0 and the RS256 profile.

### Verification

- Private-CA TLS tests retain hostname, expiry, HTTPS and redirect restrictions. Live issuer discovery/JWKS passed in the producer; full hosted token/tenant/realtime qualification remains with itops #662/#663.

## [2026.9.6] - 2026-09-06

### Fixed

- Keep bundle startup alive through extended migrations with configurable API readiness waiting, process liveness checks, and progress diagnostics (#1132).
- Gate MCP registration on readiness and handle unavailable or malformed responses without losing saved registration or exiting through unchecked parsing (#1132).
- Reuse only recent recovery artifacts verified against database state and migration identity; publish metadata atomically and retain older backups when replacement fails (#1133).
- Repair legacy archive tenant-qualified note keys before source-addressed migration without changing published migration SQL (#1041).

### Verification

- Expanded February-baseline upgrade and backup restore passed with 102,000 notes and recorded archive, chunk and attachment invariants.
- Added PostgreSQL migration-ledger rejection and recovery invalidation regressions. Published-bundle qualification and hypercare sign-off remain separately gated.

## [2026.9.5] - 2026-09-06

Corrective release for shared-database test isolation (#1142).

### Fixed

- Serialize shared-database integration and coverage test cases, matching the
  build lane. Hosted-role checks inspect the complete archive catalog; separate
  fixture mutexes do not isolate catalog changes made by other tests or child
  processes. Tests retain their assertions and internally concurrent requests.
- Route bulk-reprocessing fixture cleanup through the archive repository's
  transaction and advisory-lock protocol.

### Release recovery

- Preserve the immutable v2026.9.4 tag and failed coverage evidence. Its container
  images and release entries were published, but its required coverage gate
  failed and native binary publication was skipped. This patch carries the
  recovery fix; release completion still requires every configured gate and
  publication check to pass.
- Clarify that release entries and images can precede comprehensive validation
  and native assets. Their presence alone does not establish release completion.

## [2026.9.4] - 2026-09-05

Dataset validation fixes and configurable load experiment tooling.

### Highlights

| What changed | Why it matters |
|---|---|
| Strict nested dataset request and receipt validation | Unverifiable storage outcomes cannot attest success or advance checkpoints. |
| Tenant-scoped bulk reprocessing | Deleted, missing and out-of-scope notes cannot enter reprocessing jobs. |
| Configurable bounded load experiments | Operators can select profiles and override parameters without editing scripts; preflight rejects infeasible coverage and budgets. |

### Added

- Add detached dataset qualification candidate 2.0.0 with independent signing
  roles, immutable evidence checks, matrix admission and replay history (#1136).
  This is qualification tooling; operational approval and consumer receipts
  remain separate gates.
- Add configurable rehearsal/calibration/qualification profiles, deterministic
  schedules, sample and resource preflight, bounded HTTP/process/evidence
  adapters, Linux/PostgreSQL/queue collectors, exact decimal attempt budgets,
  and independent state/cleanup comparison mechanisms (#1141).
- Retain real local k6 arrival-reference evidence, including the raw endpoint
  mismatch and explicit rejection of out-of-window starts before dispatch.
  This proves only the selected admitted-arrival accounting check.

### Fixed

- Dataset execution validates nested requests and receipts before attesting
  success, binds input/output schema digests into approval and durable replay,
  and reports uncertain storage outcomes without advancing checkpoints
  (#1128–#1131).

- Bulk reprocessing filters explicit IDs against live notes in the selected
  tenant and memory before queueing; deleted, missing, and out-of-scope IDs are
  skipped uniformly. Empty eligible batches queue no jobs (#1134).

### Documentation

- Add a tested tenant-scoped, read-only psql recipe and ADR-090 upgrade guidance;
  repair operator queries and distinguish scoped reads from privileged backup
  and maintenance (#1135).

## [2026.9.3] - 2026-09-04

Corrective release for the bounded, versioned MCP dataset execution contract.

### Fixed

- Regenerate the published AsyncAPI contract, checksum, fixture manifest, and
  producer receipt from the exact release version. The `v2026.9.2` candidate
  failed the isolated-container contract gate before any release image, asset,
  or release entry was published; `v2026.9.3` replaces that failed candidate.

### Verification

- Retain the v2026.9.2 dataset-execution implementation and its bounded alpha
  `live-remote-persistence` claim. No full-suite parity, complete-backup,
  universal-portability, or Knowledge Shard profile claim is added.

## [2026.9.2] - 2026-09-04

Contract release for bounded, versioned MCP dataset execution over Fortemi's
live persistence plane.

### Added

- Add the core MCP tool `manage_dataset_execution` with versioned capability
  discovery, pure preview, fail-closed negotiation, and an explicit lifecycle:
  execute, status, checkpoint, cancel, resume/retry, detached receipt
  verification, and namespace-scoped archive (#1128–#1131).
- Publish strict dataset request and `RunReceipt` schemas, authority pins,
  canonical JSON and SHA-256 rules, positive and negative fixtures, lifecycle
  vectors, and an independent verifier under
  `contracts/dataset-execution/1.0.0`.

### Security

- Require a fresh UUID dataset namespace, exact runtime/source/mode/destination
  bindings, and an atomic source-upsert batch. Reject unsupported contracts,
  policies, schema digests, or resource envelopes before making an API call.
- Enforce limits of 500 records, 16 MiB input, 4 MiB per record, 120 seconds,
  one concurrent operation, traversal depth 8, 1,000 results, and no outbound
  network access. Execution and archive deadlines remain runtime-bound.
- Keep `RunReceipt` data redacted: source content and logical identifiers are
  omitted, while canonical digests, bounded counts, profiles, checkpoints, and
  stable reason codes remain independently verifiable.

### Verification

- CI runs 52778 and 52808 pass the MCP contract suite, full Rust build and
  database tests, coverage, slow tests, Docker image and isolated-container
  checks, GPU integration, and compose validation at commit `6ca9aa8c`.
- The isolated MCP suite includes a child-process regression proving that an
  otherwise idle runtime remains alive until `EXECUTION_TIMEOUT`, plus archive
  timeout/concurrency coverage and exact replay verification.
- This release qualifies only the alpha live-remote-persistence dataset
  profile. It does not claim full suite parity, complete backup, universal
  portability, or Knowledge Shard `core-v1`, `record-v1`, or `full-v1`
  compatibility for dataset execution.

## [2026.9.1] - 2026-09-03

Contract release for source-addressed, replay-safe external note imports.

### Added

- Add the authority-owned `source-note-upsert/1.0.0` live persistence
  contract through `POST /api/v1/notes/source-upsert` and the core MCP tool
  `upsert_external_notes`. Batches of 1–500 items commit atomically and
  support exact replay, resumable batch identity, dry-run, and explicit
  `version`, `replace`, or `conflict` changed-content policies (#1090).
- Publish matching request, response, and executable conformance fixtures.
  PostgreSQL, PGlite, and RecordStore receipts bind the producer and consumer
  implementations to the same revision; AIWG adapter adoption remains tracked
  separately in roctinam/aiwg#2194.

### Fixed

- Restrict native sidecar builds, versioned publication, and the rolling
  `sidecar-latest` refresh to release-tag workflows. Ordinary `main` commits no
  longer dispatch or publish multi-platform sidecar artifacts (#69).
- Align MCP UAT tag cases with the canonical tag-path grammar and assert that
  invalid-character failures remain generic and do not echo submitted tags or
  note content (#67).
- Exercise `manual-note-link-v1` create, exact replay, stable identity, and live
  graph visibility in the release-aligned UAT links phase (#68).

### Security

- Derive source-upsert tenant and memory scope from verified request state,
  retain forced-RLS isolation, and return an opaque external-identity hash
  instead of echoing caller keys. Validation, dry-run, conflicts, and failed
  writes leave no partial note, revision, activity, job, blob, outbox, or
  journal state.
- Keep request debug output, activity metadata, journals, and operational
  receipts free of raw external IDs and imported content.

### Verification

- Producer run 51944 and consumer runs 51949/51975 pass the shared
  `source-note-upsert/1.0.0` fixture, including fresh-destination migration,
  exact replay, divergent batch rejection, rollback, and clean-destination
  PGlite/RecordStore behavior. Authority closeout runs 51995 and 52013 are
  green at `cc53578223ecec43f1a2f42b703ced3ba9cf6a13`.
- Knowledge Shard support remains unchanged and profile-qualified. Source
  identity is a live-persistence concept outside `core-v1`, `record-v1`,
  and `full-v1`; export reports `source-identity-outside-profile` rather
  than claiming portable recovery.

## [2026.9.0] - 2026-09-01

Contract release for hosted-safe manual note links and the unified five-level
tag-path validation boundary.

### Added

- Add `POST /api/v1/notes/{id}/links` as the typed
  `manual-note-link-v1` operation. The path identifier is the source note,
  `to_note_id` is the target, and `explicit` is the only caller-writable kind.
  Optional or null score defaults to `1.0`; finite values from `0.0` through
  `1.0` are accepted. Exact retries return the authoritative persisted link
  identity and distinguish initial creation from replay.
- Publish OpenAPI contract revision `2`, version `2026.9.0`, with typed request,
  create/replay responses, RFC 9457 errors, bearer/write-scope requirements,
  target-visibility policy, tenant-transaction metadata, and the explicit
  HotM consumer disposition (#61, Fortemi/HotM#10).

### Fixed

- Enforce manual-link identity atomically in PostgreSQL with the partial unique
  key `(from_note_id, to_note_id, kind)`. Concurrent writers converge on one
  row and one ID; conflicting score or metadata returns `409`, and rollback
  leaves no partial row. Existing schemas are audited before the index is
  installed, with identifier-free duplicate refusal (#62).
- Use one canonical tag-path grammar across API, database, ingest, and
  relationship lookup while preserving the supported five-component depth and
  legacy relationship behavior (#63).

### Security

- Admit manual-link writes in hosted mode only through the transaction-scoped
  tenant boundary. Source and target visibility are evaluated in the same
  transaction to avoid an asymmetric existence oracle; archived, missing,
  cross-tenant, and unauthorized targets fail without mutation.
- Keep validation and debug output stable and non-echoing. Unsupported kinds,
  malformed identifiers, invalid scores, duplicate migration failures, and
  conflict responses do not reflect note identifiers, submitted content, or
  arbitrary metadata.

### Verification

- Generated and committed OpenAPI are byte-identical at SHA-256
  `652bcce252719e5c0ced015beae02e41380c56dccaa5dc071d369b3ac6fdd858`.
  Community and hosted HTTP tests cover create, replay, conflict, validation,
  write/read scope, archived and cross-tenant target rejection, and zero
  mutation on failure.
- PostgreSQL 18 tests cover concurrent writers, exact replay, conflicting
  attributes, rollback, tenant isolation, clean existing-data migration, and
  fail-closed duplicate fixtures. Supported-platform and live consumer claims
  remain qualified until their immutable release receipts complete.

## [2026.8.3] - 2026-08-31

Customer-verification release for the semantic-chunking panic reported in
GitHub #56 and tracked internally as #1100.

### Fixed

- Publish the CRLF/UTF-8 semantic-chunking correction from commit `b6f528cd`
  under a fresh CalVer release. `v2026.7.22` bounded failed embedding jobs but
  did not remove the underlying panic: reconstructing source offsets after
  `str::lines()` normalized CRLF could place a byte range inside a multibyte
  Unicode scalar. The corrected chunker preserves exact source byte spans and
  uses checked, UTF-8-safe slicing for LF, CRLF, lone-CR, mixed-line-ending,
  U+2028/U+2029, and non-ASCII input.
- Keep existing diagnostic redaction unchanged. Public failure output remains
  limited to non-sensitive location/class evidence rather than note content,
  extracted document text, database detail, or credentials.
- Build the bundled documentation shard from Git-tracked sources only. Local
  untracked working drafts can no longer enter a release artifact when a
  maintainer prepares a shard from a dirty worktree (#1125).

### Verification

- The focused semantic-chunking suite passes all 61 tests, including the
  reproduced CRLF plus U+2028 boundary case. Use `v2026.8.3` as the retest
  target for affected PDF-derived notes.
- Application and persistence contracts, forward migrations, and the
  profile-qualified `core-v1` Knowledge Shard application contract are
  unchanged from `v2026.8.2`.

## [2026.8.2] - 2026-08-31

Corrective publication for `2026.8.1`. The signed `v2026.8.1` tag passed its
release-authority, builder, test-database, and Knowledge Shard conformance
checks, but the application CI freshness gate found that the bundled Fortemi
documentation shard and receipt still identified the `2026.8.0` producer. The
gate stopped before application images or release assets were published.

This patch regenerates the bundled documentation shard from the exact
`2026.8.2` producer and records a receipt whose server version, image reference,
digest, and byte length match the committed artifact. Application behavior,
the `core-v1` Knowledge Shard application contract, the OpenAPI schema, and the
forward migration set are otherwise unchanged. Use `v2026.8.2` for complete
release artifacts.

## [2026.8.1] - 2026-08-30

### Added

- Publish the typed SNN retention-safety result in the canonical OpenAPI
  contract, including dry-run, safety-aborted, retention-ratio, mean-degree,
  remediation, and explicit aggressive-pruning override fields. HotM consumes
  the exact producer artifact and keeps unsafe pruning fail-closed (#1102).
- Add MCP vision coverage and expand redaction-safe UAT evidence for extraction,
  archive, backup, status-enum, and authenticated export paths.

### Fixed

- Serialize archive create, clone, sync, and drop DDL with one
  transaction-scoped PostgreSQL advisory lock. Full-workspace archive tests no
  longer race while creating or cloning schemas, and database error detail
  remains redacted (#1122).
- Validate PKE inputs before dispatch, use bundle-local administrative dumps,
  and harden pre-migration snapshot and archive recovery paths without logging
  credentials or raw database failures.
- Align the PostgreSQL attachment extraction-strategy enum with the canonical
  `archive`, `spreadsheet`, and `email` variants through forward migration
  `20260828190000` (#1101).
- Isolate CI Docker networks, propagate exact run identifiers, and resolve the
  GPU Ollama gateway consistently across hosted runners.
- Bind chained workflow checkouts to the verified source commit so release and
  provenance jobs cannot validate a moving branch (#1124).

### Changed

- Publish Fortemi, bundle, builder, and test-database container images only from
  signed CalVer release flows. Ordinary branch and main pushes run validation
  without publishing new GHCR or Gitea package versions.
- Keep sidecar and bundle release aliases stable and omit commit-derived package
  aliases from release builds.

## [2026.8.0] - 2026-08-26

Corrective publication for `2026.7.26`. The signed `v2026.7.26` tag built and
published the versioned builder and test-database images, but Gitea 1.25.4
interpreted the handoff's short `v2026.7.26` workflow-dispatch ref as a branch
name and rejected it before the application release workflow could start.

This patch passes the fully qualified immutable Git ref through every
release-critical workflow handoff and adds a fail-closed regression check for
the builder, CI, comprehensive-test, native-sidecar, supported-platform, and
documentation chain. Application behavior, six forward migrations, and the
`core-v1` Knowledge Shard application contract are otherwise unchanged. Use
`v2026.8.0` for corrected release artifacts (#1098, #1100).

## [2026.7.26] - 2026-08-26

Corrective publication for `2026.7.25`. The signed `v2026.7.25` tag passed
the application and native-platform build gates, but Gitea assigned several
release jobs concurrently to the ITOps-authoritative capacity-1 titan runner.
Jobs that could not reach `act_runner` within the assignment window failed
without logs, so the container and native release were not finalized.

This patch replaces competing automatic workflow starts with an explicit
capacity-one handoff chain: CI, comprehensive tests, native sidecars, the
supported-platform suite contract, then documentation deployment. It also serializes the three sidecar platform
builds and every Titan-backed CI job on the shared runner; the immutable
`core-v1` matrix remains independent on a general runner. Per-workflow concurrency groups remain
non-cancelling, but are not treated as cross-workflow compatibility evidence.
The 128 MiB Rust 1.92 release-build stack correction, application behavior, six
forward migrations, and `core-v1` Knowledge Shard application contract are
otherwise unchanged. Use `v2026.7.26` for corrected release artifacts
(#1098, #1100).

## [2026.7.25] - 2026-08-26

Corrective publication for `2026.7.24`. The signed `v2026.7.24` tag published
native sidecar assets, but its hosted container build exhausted the 32 MiB
rustc worker stack and did not pass the release gate. It must not be treated as
a completed release.

This patch raises the Rust 1.92 release-build worker stack to the exact 128 MiB
requirement reported by the final exact-source build. The application changes, six
forward migrations, and `core-v1` Knowledge Shard application contract remain
unchanged. Use `v2026.7.25` for the corrected container and release artifacts
(#1098, #1100).

## [2026.7.24] - 2026-08-25

Corrective publication for `2026.7.23`. The application changes, six forward
migrations, and `core-v1` Knowledge Shard contract are unchanged. The signed
`v2026.7.23` tag published native sidecar assets, but its container build did
not pass the release gate and must not be treated as a completed release.

This patch raises the Rust 1.92 release-build worker stack from 16 MiB to the
32 MiB requirement reported by the tag build and adds a fail-closed CI check
that rejects a lower API or bundle Dockerfile default. Use `v2026.7.24` for
the corrected container and release artifacts (#1098, #1100).

## [2026.7.23] - 2026-08-25

### Added

- Add the feature-gated internal hosted foundation: canonical tenant scope
  with shared-schema forced RLS, separate migration/runtime PostgreSQL roles,
  durable authorization audit, AWS KMS startup validation, Redis request
  admission, encrypted user credentials, outbound inference destination
  policy, and account-scoped inference circuit breakers. Community Edition
  remains the default public path; these routes require an internal hosted
  build and deployment-specific identity, database, Redis, KMS, scanning, and
  receipt evidence (#710, #714, #728, #729, #730, #731, #734, #920).

### Fixed

- Preserve exact UTF-8 byte spans while semantic chunking Markdown with LF,
  CRLF, lone-CR, mixed line endings, and non-ASCII content. The former CRLF
  drift into a U+2028 byte sequence no longer panics, and the embedding job now
  reaches the provider boundary with the original text (#1100, #1098).
- Return `404` for an unknown Streamable HTTP `Mcp-Session-Id` so clients can
  initialize a new session after a server restart instead of remaining stuck
  on an uninitialized transport.
- Mask auto-registered MCP client secrets in bundle boot logs and omit the
  registration response, which may contain credentials.
- Give rustc release-build worker threads a 16 MiB stack in both release
  Dockerfiles. This prevents the observed Rust 1.92 thin-LTO compiler crash
  without changing the locked dependency graph.

### Changed

- Pin release builders to Rust 1.92 and require locked release builds.
- Harden hosted CI fixtures for provisioned schemas and database-role
  concurrency, provide Redis to protected quota tests, regression-test MCP
  session expiry, and use system Git for authenticated sidecar fetches.

### Upgrade notes

- This release contains six forward migrations,
  `20260824010000` through `20260824010500`. Normal startup applies them
  automatically. Back up the database and verify the hosted role/KMS/Redis
  prerequisites before enabling the internal hosted profile.
- There are no destructive down migrations for this change set. Roll back by
  stopping writes and restoring the pre-migration snapshot to a separate
  destination before starting the prior release; do not disable RLS or grant
  `BYPASSRLS` to the runtime role in place.
- After upgrading, retry one note formerly affected by CRLF/non-ASCII
  chunking and confirm that its embedding job completes or reaches the bounded
  retry/terminal-failure behavior delivered in v2026.7.22.

## [2026.7.22] - 2026-08-22

Corrective publication for `2026.7.21`. The implementation and canonical
Knowledge Shard contract are unchanged. This release refreshes the tracked
AsyncAPI snapshot against the matching application version so isolated
container verification and the published runtime contract are coherent.

## [2026.7.21] - 2026-08-22

Corrective publication for `2026.7.20`. The bounded job execution,
redaction-safe diagnostics, and dependency security fix are unchanged. This
release refreshes the tracked documentation Knowledge Shard and its receipt
against the matching server version so the release artifact set is coherent.

## [2026.7.20] - 2026-08-22

### Fixed

- Bound every background job handler by the configured `JOB_TIMEOUT_SECS`,
  contain and redact handler panics, and recover stranded `running` jobs on a
  multi-worker-safe periodic sweep as well as at startup. Timeout, panic,
  cancellation, restart, and finalization-persistence failures now converge to
  delayed retry or terminal failure with stable attempt evidence (#1098).
- Update `h2` to 0.4.16 to resolve `RUSTSEC-2026-0258`, the low-severity
  unbounded empty-DATA-frame advisory found by the release dependency gate.

### Added

- Add `FORTEMI_DIAGNOSTIC_PROFILE=jobs` for targeted, redaction-safe JSON job
  tracing, with Docker bundle forwarding and operator capture instructions for
  Linux, macOS, and Windows Docker Desktop (#1098).

## [2026.7.19] - 2026-07-29

Corrective publication for `2026.7.18`. Knowledge Shard formats, exact
`2.0.0/full-v1` evidence, supported platform cells, and consumer revisions are
unchanged.

### Fixed

- Persist the Vault-managed mutsu CI public key in a root-owned,
  boot-available OpenSSH authorization path. Sidecar publication validates the
  pinned key fingerprint and effective sshd configuration so Linux arm64 and
  macOS arm64 jobs do not depend on an interactive console login after reboot.
- Apply the required free-space and inode guard to both `matric-builder` jobs
  in the supported-platform workflow.
- Run the Linux arm64 contract builder and its isolated PostgreSQL service on
  a private Docker network instead of mounting the mutsu Colima daemon socket
  into the contract container.

## [2026.7.18] - 2026-07-29

Corrective publication for `2026.7.17`. Knowledge Shard formats, exact
`2.0.0/full-v1` evidence, supported platform cells, and consumer revisions are
unchanged.

### Fixed

- Require noninteractive public-key authentication for both mutsu coordinator
  jobs. Password and keyboard-interactive fallback are disabled, and failed
  authentication now exits within the bounded connection timeout instead of
  holding the runner's controlling terminal.

## [2026.7.17] - 2026-07-29

Corrective publication for `2026.7.16`. Knowledge Shard formats, exact
`2.0.0/full-v1` evidence, supported platform cells, and consumer revisions are
unchanged.

### Fixed

- Give each Linux arm64 sidecar build a run-scoped Colima profile on
  `/Volumes/build` and remove the unbounded cleanup of the obsolete
  home-volume profile.
- Bound post-build Colima deletion to 60 seconds so stale VM teardown cannot
  hold the single mutsu coordinator slot indefinitely.

## [2026.7.16] - 2026-07-29

Corrective publication for `2026.7.15`. Knowledge Shard formats, exact
`2.0.0/full-v1` evidence, supported platform cells, and consumer revisions are
unchanged.

### Fixed

- Allow three bounded 15-second attempts when acquiring mutsu's pinned SSH
  host key. This preserves exact fingerprint verification while tolerating
  the measured seven-second banner delay under concurrent release load.

## [2026.7.15] - 2026-07-29

Corrective publication for `2026.7.14`. Knowledge Shard formats, exact
`2.0.0/full-v1` evidence, supported platform cells, and consumer revisions are
unchanged.

### Fixed

- Pin the Linux arm64 and macOS sidecar coordinator jobs to the `titan` host
  runner, which has the required route to mutsu, instead of allowing generic
  Ubuntu runners without mutsu reachability to claim those jobs.
- Isolate mutsu SSH keys, host records, configuration, and downloaded binaries
  under each Actions job's temporary directory so host-runner cleanup cannot
  modify shared operator SSH state.

## [2026.7.14] - 2026-07-29

Corrective publication for `2026.7.13`. Knowledge Shard formats, exact
`2.0.0/full-v1` evidence, supported platform cells, and consumer revisions are
unchanged.

### Fixed

- Relocate native Linux arm64 sidecar Colima state, cache, and temporary files
  from mutsu's constrained home volume to `/Volumes/build`, matching the
  passing supported-platform workflow and preventing release publication from
  failing while expanding the VM disk.

## [2026.7.13] - 2026-07-29

### Added

- Add exact Knowledge Shard `2.0.0` readers for the three registered profiles
  and receipt-bound opt-in export for exact `2.0.0/full-v1`, with
  authority-schema validation, durable absent/null component presence, and
  clean repeated import/re-export coverage against pinned React and AIWG
  producer artifacts. `1.2.0/core-v1` remains the default export;
  `2.0.0/core-v1` and `2.0.0/record-v1` remain unadvertised.
- Add the Fortemi-owned supported-platform aggregate, binding the same server
  authority, `@fortemi/core` consumer, and HotM application-consumer contract
  surface on Linux x86_64, Linux arm64, and macOS arm64 on `mutsu`. Gitea run
  6393 passed all three cells and the aggregate at the pinned revisions.
  Windows remains deferred under #1096.
- Add native Linux arm64 sidecar publication and checksum binding for the
  supported-platform consumer journey.

### Fixed

- Reconcile legacy Knowledge Shard guidance with the schema `1.2.0` named
  profiles and exact `2.0.0` opt-in tuples, explicitly supersede obsolete
  ADR-028/029 statements, and block stale or unqualified parity claims in the
  documentation contract scan.
- Harden attachment-sidecar crash recovery with durable journals, bounded
  staging, clean retry convergence, and receipt-backed process-abort tests.
  These runtime receipts do not establish power-loss durability, complete
  backup, GUI/native-dialog coverage, or suite-wide portability.

## [2026.7.12] - 2026-07-22

Corrective release for the `2026.7.11` publication. Knowledge Shard formats,
profiles, compatibility windows, and conformance receipts are unchanged.

### Fixed

- Rebuild the tracked documentation shard and receipt against the matching
  server release so bundle images cannot embed a stale v2026.7.10 artifact.
- Exclude generated Rust and npm dependency trees from the reviewed
  third-party surface scan, making lint results independent of runner caches.

## [2026.7.11] - 2026-07-21

Stable publication recovery for the `2026.7.10` data-portability release. The
Knowledge Shard formats, profiles, compatibility window, and conformance
receipts are unchanged.

### Fixed

- Export the resolved release version to the GHCR promotion script so the
  versioned API and multi-architecture bundle images can be published.
- Attach checksum-covered in-toto provenance to versioned native sidecars and
  mirror the complete five-asset release set from Gitea to GitHub, rejecting
  checksum, provenance-subject, or existing-asset mismatches.

## [2026.7.10] - 2026-07-21

Data-portability and contract-hardening release. The registered Knowledge Shard
topology now has immutable passing evidence for all nine required
producer/consumer cells across Fortemi, Fortemi React, PGlite, RecordStore, and
AIWG. Claims remain profile-scoped: the complete `full-v1` server self-route is
supported, while external `full-v1` consumer evidence remains pending.

### Security

- Updated the MCP server's transitive dependency resolution to remove the
  high-severity `fast-uri` host-confusion advisory and current Hono and
  body-parser advisories covered by non-breaking dependency updates.

### Added

- **Cross-layer shard conformance matrix:** release claims now require complete,
  digest-pinned producer and consumer evidence across Fortemi, Fortemi React,
  PGlite, RecordStore, AIWG, and server round trips. Published-package fixtures
  cover deterministic bytes, semantic re-export, repeated import convergence,
  compatibility-window boundaries, malformed input, hierarchy cycles, resource
  limits, and zero mutation on every rejection path.
- **Knowledge Shard `record-v1` profile (#1057):** contract revision 4 enables
  the reduced RecordStore profile after an exact Fortemi React producer archive
  passed schema/checksum/relationship preflight, zero-mutation dry-run and
  reserved-profile rejection, two convergent replace imports, server re-export,
  and React return import. The profile covers notes, collections, tags,
  note-to-note links, and attachment projections with mandatory loss reporting;
  `full-v1` remains reserved.
- **OpenAPI response coverage (#1060):** every documented operation now
  publishes the global rate-limit middleware's schema-bearing RFC 9457 `429`
  response, and contract validation rejects missing statuses, media types, or
  `ProblemDetails` schema references.
- **Attachment sidecar staging prerequisite (#1058):** the filesystem backend
  can stream a declared attachment blob into an isolated shard-import staging
  namespace, verify its canonical BLAKE3 digest and length, atomically promote
  it, compensate idempotently, and sweep stale stages without traversing final
  blobs. `core-v1` REST exports can now opt into verified, digest-deduplicated
  `blobs/<digest>` entries with `include_blobs=true`; import validates referenced
  sidecars before writes, stages them outside the final namespace, restores
  filesystem-backed blobs inside the shard transaction, and cleans up on
  repeated imports and late component failures. Missing sidecars remain valid
  reference-only attachments. This bounded-buffered route slice does not claim
  streaming archive processing or `full-v1` conformance.

### Fixed

- **Browser CORS compatibility (#1062):** configured HotM origins may send the
  standard `Cache-Control` request header used by archive health and job
  polling while unrelated custom request headers remain rejected.
- **Knowledge Shard structured round trips (#1056):** default exports now
  include complete collection hierarchies, imports reject incoherent
  collection/note/template/link references before writes, and collection,
  template, and note timestamp identities survive clean and repeated imports.
- **Knowledge Shard attachment projections (#1057):** `core-v1` imports now
  restore stable attachment identities, filenames, extraction state and text,
  canonical digest metadata, and digest-deduplicated reference blobs inside the
  shard transaction. Attachment bytes remain outside the `core-v1` archive.
- **Knowledge Shard empty revisions (#1057):** named-profile imports now
  preserve an explicit empty revised body instead of treating it as a missing
  revision; unprofiled legacy imports retain their previous behavior.

### Security

- **Vault-backed release authority:** ordinary commits and stable release tags
  use distinct OpenBao-custodied GPG keys through TPM-sealed AppRoles. Signing
  material exists only in tmpfs, exact fingerprints are checked before use,
  and the release wrapper rejects prerelease versions, stale main, dirty trees,
  missing release artifacts, or unpublished public authority.
- **Bounded Knowledge Shard import (#923):** shard upload, base64 import, and
  on-disk swap now reject oversized compressed or expanded archives, unsafe or
  duplicate paths, non-regular tar entries, excessive entries, and oversized
  component records before checksum/schema validation or database mutation.
  Ordinary imports apply every selected database component in one
  schema-scoped transaction, fail closed on any database error, and enqueue NLP
  work only after commit. Destructive on-disk `wipe` swaps validate first, then
  wipe and apply in that same transaction so a late failure restores the
  previous core-v1 state; undocumented swap strategies are rejected.

## [2026.7.1] - 2026-07-13

Upgrade-reliability and Intel inference deployment release. This release fixes
the remaining February-baseline bundle upgrade blockers, adds a validated Intel
Arc/XPU host-vLLM deployment path, migrates release automation to OpenBao-backed
credentials, and ratifies the portable binary-attachment shard contract.

### Added

- **Intel Arc/XPU host-vLLM deployment:** added a Compose overlay that clears
  NVIDIA reservations and routes generation to a host OpenAI-compatible vLLM
  endpoint while retaining a separate embedding provider. The profile includes
  an example systemd service, environment guidance, a render validation gate,
  and a hardware-independent smoke test.

### Fixed

- **Legacy bundle authentication (#1048):** existing data directories created
  with an older password default now align the application role with the
  configured `POSTGRES_PASSWORD` before TCP clients start.
- **Pre-migration backup reliability (#1049, #1050):** bundle upgrades use
  compressed `pg_dump` output, preflight temporary storage, fall back to
  explicitly warned disk staging when shared memory is too small, and surface
  dump failures instead of failing silently.
- **Bulk reprocessing completeness (#1052):** archive-wide reprocessing now
  paginates past the repository's 100-note page cap up to the requested limit.
- **Intel inference routing:** `MATRIC_INFERENCE_DEFAULT` now selects a
  configured generation provider across synchronous and streaming chat, the
  runtime registry, health probes, and model reporting. The effective
  configuration endpoint reports env-only OpenAI settings and the real default
  instead of hard-coding Ollama, while OpenAI-compatible chat retains native
  token streaming. Production API builds now include the OpenAI-compatible
  backend required by the Intel host-vLLM overlay.
- **Bundle configuration (#1051):** `FORTEMI_ALLOW_LOCAL_ISSUER` is available
  to bundled deployments and remains disabled by default.
- **Release automation:** Intel overlay validation installs a pinned Compose
  plugin, and documentation deployment steps run explicitly under Bash.
- **Bundle image defaults:** optional component build arguments retain their
  declared defaults across Docker builders, preventing PostGIS, OCR, and
  FFmpeg from being silently omitted in builds without explicit overrides.
- **Bundle build context:** added Docker exclusions for Rust, Node, coverage,
  distribution, VCS, and local-secret artifacts so local and CI image builds
  send only source inputs to the daemon.

### Security

- **OpenBao-backed CI credentials:** Gitea build, image publication,
  documentation deployment, and release workflows now fetch scoped runtime
  secrets through the repository's OpenBao integration.

### Documentation

- **Portable shard sidecar contract (#1046):** a self-contained shard may store
  each distinct attachment blob once at `blobs/<64-char-lowercase-hex>`, with
  JSON records retaining only the matching `blake3:<hex>` checksum reference.
- **Reference-only compatibility:** shards without sidecar entries remain valid,
  unknown or unreferenced sidecar entries are ignored, and JSON projection
  records never inline raw bytes.
- **2026.7.1 implementation boundary:** that release's server shard export
  remained reference-only and did not restore attachment records or bytes.
  Self-contained server export/import was not a feature of that release.
- **Backup guidance and contract evidence:** reconciled the backup guide,
  architecture record, test plan, sample payloads, and documentation manifest
  with the current server behavior.
- **Documentation contract hygiene:** replaced two credential-shaped test DSNs
  that blocked the hosted-strict documentation contract while preserving the
  migration fixture's runtime behavior.

## [2026.7.0] - 2026-07-12

Migration-safety and release-publishing recovery release. This release restores a
safe upgrade path from the February `v2026.2.0` database state to current,
requires a successful pre-migration backup for bundled deployments, and verifies
that GHCR publishing is active again before cutting versioned public images.

### Fixed

- **February-to-current upgrade path:** exact `v2026.2.0` migration history is
  normalized before current migrations run, including legacy duplicate-version
  and checksum drift cases from the February tag.
- **SKOS embedding trigger compatibility:** legacy restore states with pgvector
  `IS DISTINCT FROM` trigger comparisons are repaired before backup/migration,
  preventing restore-time type errors on current PostgreSQL/pgvector.
- **Bundled upgrade backup gate:** the bundle entrypoint now fails closed if the
  pre-migration backup cannot be created before applying migrations.
- **GHCR release confidence:** release creation remains dependent on successful
  image publishing, and the post-merge dev publish path was verified before this
  tagged release.

### Documentation

- Added a February-to-current upgrade runbook, audit report, and fixture evidence
  covering exact `v2026.2.0` restore, 100k-note migration, backup restore drill,
  and post-February migration inventory.

## [2026.6.1] - 2026-06-30

Hardening and contract-cleanup release. The API error surface migrates to the RFC 9457 `problem+json` standard (a clean pre-GA break), a broad redaction pass removes secret/path/diagnostic leakage from errors and logs, HTTP responses gain security headers, and the incoming-webhook receiver moves to HMAC-only authentication. Documentation is reconciled to the shipped code.

### Changed

- **BREAKING:** API errors now return RFC 9457 `application/problem+json` (`type`, `title`, `status`, `detail`, request id) instead of ad-hoc `{"error", "message", "details"}` bodies; the problem-type contract is published in the OpenAPI spec. (#967)
- Auth scopes: the MCP scope is now separated from REST read/write scopes; realtime transport (SSE/WebSocket) requires the MCP scope.
- The API fails closed on invalid startup configuration.

### Added

- Security headers on all HTTP responses.

### Fixed

- The incoming-webhook receive endpoint authenticates via HMAC signature and no longer requires a bearer token.

### Security

- Error responses and logs no longer leak filenames, paths, secrets, or internal diagnostics across the API, core, jobs, and crypto surfaces (telemetry/secret redaction pass). (#968, #974)
- Bump `anyhow` 1.0.102 → 1.0.103 (RUSTSEC-2026-0190).

### Documentation

- Reconciled docs to the shipped contract: RFC 9457 error responses, the real inference endpoints (`/complete`, `/stream`, `/config`, `/providers`, `/test-connection`), MCP tool counts (43 core / 205 full) and annotations, and corrected environment variables (`MATRIC_INFERENCE_DEFAULT`, default generation model `qwen3.5:9b`).

## [2026.6.0] - 2026-06-15

Incoming streams milestone. This release builds out Fortémi's incoming/streaming surface end to end across four phases: token-by-token streaming chat over Server-Sent Events (Phase A); the incoming-webhook receiver surface with HMAC verification, per-receiver JSON-Schema validation, and idempotent delivery (Phase B); NDJSON streaming bulk ingest with backpressure, cursor resumption, per-stream auth, and finished TUS resumable uploads (Phase C); and a pluggable inbound external-event-source framework with Redis Stream, SSE, and (feature-gated) Kafka connectors (Phase D). Every accepted inbound event lands in the shared `event_outbox` and flows through the existing fan-out pipeline. A CI publish-pipeline defect that had silently stopped GHCR image publishing since ~February is also fixed.

### Highlights

| What Changed | Why You Care |
|--------------|--------------|
| `POST /api/v1/chat/stream` (SSE) | Assistant responses arrive token-by-token over SSE instead of one blocking JSON body — the basis for a live-typing chat UI. |
| Incoming webhook receivers | Register HMAC-verified receivers, validate payloads against per-receiver JSON Schema, and dedupe with `Idempotency-Key` — every accepted webhook captured to the outbox. |
| `POST /api/v1/ingest/stream` (NDJSON) | Long-running agents push notes/events as a resumable stream with per-line acks, backpressure (429), and `X-Ingest-Cursor` resumption. |
| Finished TUS resumable uploads | Multi-GB media uploads resume after interruption (TUS 1.0.0). |
| Inbound event-source connectors | Pull from external Redis Streams, upstream SSE, and (opt-in) Kafka into the shared outbox — at-least-once, with restart resumption and a DLQ. |
| Truthful GHCR publishing | The Docker image publishes to ghcr.io again; publish jobs now fail loudly instead of masking failed pushes. |

### Added — Streaming chat (Phase A · #811)

- **Streaming chat endpoint — `POST /api/v1/chat/stream` (#812).** Same request contract as `POST /api/v1/chat` (`input`, optional `model`, optional `context.conversation_history`), but the response is an SSE stream rather than a single JSON body. Events:
  - `delta` — `{"content": "<chunk>"}`, one per generated content chunk.
  - `done` — `{"finish_reason": "stop", "model": "<slug>"}`, terminal success event.
  - `error` — `{"error": "<message>", "code": "GENERATION_FAILED"}`, terminal failure event.

  The endpoint acquires an **owned** GPU semaphore permit held for the full stream lifetime (released on completion, error, or client disconnect) and returns **503** immediately when no permit is available — streaming chat never starves background jobs. Multi-turn fidelity is preserved (system prompt + conversation history + current turn). Auth requirements match `/api/v1/chat`.
- **Streaming-chat observability on `GET /api/v1/health/streaming` (#814).** A new `"chat"` block sits alongside `sse` and `rtp` with process-lifetime counters: `chat_stream_started_total`, `chat_stream_completed_total`, `chat_stream_errored_total`, `chat_stream_client_disconnect_total`, `chat_stream_tokens_total`, and `chat_stream_dropped_tokens_total`.
- **Multi-turn streaming backend — `OllamaBackend::chat_multi_turn_stream`.** Streams `/api/chat` with `stream: true`, sharing NDJSON line parsing with the existing single-turn streamer via a common `ollama_chat_ndjson_stream` helper.
- **`Last-Event-ID` resumption for `/api/v1/chat/stream` (#815).** Redis-backed per-stream cursor (60s TTL) lets a reconnecting client resume from the last delivered event id.

### Added — Incoming webhook receivers (Phase B · #817)

- **Receiver registration + receive + delete.** `POST /api/v1/webhooks/incoming` registers a receiver (HMAC secret + schema ref); `POST /api/v1/webhooks/incoming/{slug}` receives; `DELETE /api/v1/webhooks/incoming/{slug}` removes one (**204** / **404**, idempotent `delete_by_slug`).
- **HMAC signature verification (#820).** Incoming requests are verified against `sha256=<hex>` over the raw body; bad or missing signatures return **401**.
- **Schema-shape registry + server-side validation (#821).** A JSONB `schema_doc` column stores per-receiver JSON Schema; the built-in Twilio schemas were converted to embedded JSON Schema so every payload validates through one `jsonschema`-backed path, with field-level JSON-pointer **400s**. `PATCH /api/v1/webhooks/incoming/{slug}` updates a receiver's schema in place (slug/secret preserved).
- **`Idempotency-Key` dedupe via Redis, 24h TTL (#822).** An opt-in `Idempotency-Key` header maps to `idem:{slug}:{key}` storing `{body_hash, status, body}`: repeat key + matching body → cached **200** (no duplicate outbox row); repeat key + different body → **409**; no header → normal processing. Checked after HMAC verification; degrades to a no-op without Redis.
- **Generic incoming-webhook outbox capture (#818).** Every accepted receiver writes a durable `incoming_webhook.received` row to the shared `event_outbox` (`entity_type = "incoming_webhook"`, `entity_id = <receiver id>`, payload carries `slug`, `provider`, `schema_ref`, parsed `payload`, and `side_effect`) — in addition to any provider-specific side effect such as Twilio call-session events. An outbox-write failure is logged and does not fail the accepted webhook for the caller.

### Added — Streaming bulk ingest + TUS (Phase C · #824)

- **NDJSON bulk ingest — `POST /api/v1/ingest/stream` (#825).** `application/x-ndjson` request body parsed line-by-line with a per-line `insert_tx`; SSE `ack`/`done` response contract.
- **Per-line validation + progress frames (#826).** DB-free schema validation per line; `progress {processed:N}` every `FORTEMI_INGEST_PROGRESS_INTERVAL` (default 100); a malformed line errors only that line.
- **Backpressure — bounded buffer + 429 (#827).** Configurable `FORTEMI_INGEST_STREAM_BUFFER` channel with escalating thresholds: `warning` at 80%, `429 {retry_after_ms, INGEST_BACKPRESSURE}` at 95%, TCP block-sender backpressure at 100%; `ingest_stream_buffer_pressure` gauge + peak/warning/429 counters on `/health/streaming`.
- **Resumption — `X-Ingest-Cursor`, 60s TTL (#828).** Redis-backed per-ack cursor with server-authoritative skip-ahead on reconnect; `410 Gone` beyond TTL.
- **Per-stream bearer token auth + rate limit (#829).** `POST /api/v1/ingest/tokens` mint + `DELETE /api/v1/ingest/tokens/{token_id}` revoke (1h TTL, archive-bound); per-token lines/sec token-bucket pacing → `error {status:429, INGEST_RATE_LIMITED}`; fail-closed **401** when `INGEST_REQUIRE_TOKEN=true` (default). `ingest_stream_rate_limited_total` on `/health/streaming`.
- **Outbox integration (#830).** Each ingested note appends a `note.created` outbox row in the **same transaction** as the insert — outbox-count == ingested-count invariant, atomic per-line rollback.
- **Finished TUS 1.0.0 resumable uploads (#831, closes #544).** Note-scoped attachment uploads with Creation/Termination/Checksum extensions, on-disk staging for resume, the `tus_upload` table (offset + `expires_at`), and TTL cleanup — multi-GB uploads resume after interruption.

### Added — Inbound external event sources (Phase D · #832)

- **Pluggable `InboundEventSource` framework (#833).** Connector trait + registry; a lifecycle supervisor that validates each event, writes it to the shared `event_outbox`, then commits the upstream offset (at-least-once), with exponential-backoff retry and a dead-letter table (`inbound_dlq`); per-connector metrics (`events`/`errors`/`lag`) on `/health/streaming`; and `POST/GET/DELETE /api/v1/inbound-sources`. All connectors are opt-in via `INBOUND_EXTERNAL_SOURCES_ENABLED=false` (default — standby cost gate).
- **Redis Stream connector (#834).** Consumer-group `XREADGROUP` with `XACK` only after the durable outbox write; on restart it drains the pending-entries list then switches to new entries — no event loss.
- **SSE connector (#835).** Long-lived `text/event-stream` consumer with `Last-Event-ID` resumption seeded from the last committed id, supervisor-driven exponential-backoff reconnect, and an optional event-type filter.
- **Kafka connector (#836).** Consumer-group consume with manual offset commit (resume from last committed offset on restart), optional dead-letter topic, and SASL/SSL config. **Double-gated** per the cost-gate: a compile-time `kafka` Cargo feature (off by default, so default/edge builds never compile librdkafka — built self-contained via vendored OpenSSL) plus runtime `INBOUND_KAFKA_ENABLED=false`.

### Fixed

- **CI: GHCR/registry publish jobs no longer mask failed pushes (#882).** `push_with_retry` now `exit 1` on final failure (was an ignored `return 1`) and all four publish blocks (`publish-dev`, `publish-release`, `publish-github-dev`, `publish-github`) run under `set -euo pipefail`, so a failed `docker login`/`build`/`push` fails the job instead of reporting a false green. This restored GHCR publishing (`ghcr.io/fortemi/fortemi:main` verified republished). `workflow_dispatch` was also added to the CI workflow for manual re-runs.

### Behavior Notes

- **Backpressure / dropped tokens.** Each chat `delta` send has a window controlled by `CHAT_STREAM_SEND_TIMEOUT_SECS` (default `30`). If a client stops draining the bounded SSE buffer (capacity 256 events), the stalled token is **shed** and counted in `chat_stream_dropped_tokens_total` rather than holding the GPU permit indefinitely. A mid-stream client disconnect is likewise counted as dropped and recorded in `chat_stream_client_disconnect_total`. Under normal client pacing, no tokens are dropped.
- **Event shape consistency.** `/api/v1/chat/stream` uses the same `delta`/`done`/`error` SSE event vocabulary as the existing `POST /api/v1/inference/stream`, so a client can share one SSE parser across both.
- **POST-based SSE.** Because the streaming chat and ingest endpoints are initiated with `POST` (to carry the request body), browser `EventSource` cannot be used directly; consume them with a `fetch()` + `ReadableStream` reader or a POST-capable SSE client.

### Not Yet Included

- The HotM client-side consumer of `/api/v1/chat/stream` is tracked in the desktop-app repository (#813).
- Real-time provider integrations (Twilio Programmable Voice, WebRTC/SIP, recording providers, live video) are a separate epic — out of scope for the incoming-streams work in this release.

### Verification

- `cargo fmt --all -- --check`
- `cargo clippy --all-targets --all-features -- -D warnings`
- `cargo test -p matric-api -p matric-jobs` (streaming-chat, ingest, webhook, and inbound-connector contract + unit suites)
- `cargo test -p matric-jobs --features kafka` (Kafka connector unit tests)
- CI integration suite (real Postgres): generic-outbox capture, ingest count invariant + atomic rollback, webhook signature/schema/idempotency round-trips
- `docker manifest inspect ghcr.io/fortemi/fortemi:main` (GHCR publish restored)

## [2026.5.13] - 2026-05-25

Security maintenance release for the dependency advisory sweep after 2026.5.12. This release updates vulnerable Rust and npm transitive artifacts, removes obsolete advisory allowlists, and includes the post-2026.5.12 documentation/issue-tracking cleanup commits.

### Security

- **Rust advisory updates** - Updated `openssl` from `0.10.79` to `0.10.80`, `rand` `0.8.5` to `0.8.6`, and `rand` `0.9.2` to `0.9.3` in `Cargo.lock`.
- **npm advisory update** - Pinned the MCP server dependency graph to `qs` `6.15.2` via `mcp-server/package.json` overrides and lockfile update.
- **Advisory allowlist cleanup** - Removed the temporary `RUSTSEC-2026-0097` ignores from `cargo audit` and `cargo deny` configuration now that the patched `rand` lines are present.
- **Supply-chain review completed** - Verified crates.io/npm provenance and artifact integrity for the patched packages, diffed prior and patched artifacts, and closed Fortemi issue #857 with the evidence summary.

### Changed

- **Issue tracking preference** - Updated project guidance to prefer the canonical Gitea tracker.
- **Planning documentation** - Captured licensing and storage planning updates for the upcoming distribution work.

### Verification

- `cargo audit`
- `cargo deny check advisories`
- `npm ls qs`
- `npm audit --omit=dev`

## [2026.5.12] - 2026-05-25

Realtime provider integration milestone. This release adds the standards-shaped call transport foundation, the first Twilio Voice adapter, Deepgram live ASR, provider-neutral call event outbox contracts, and the batch transcription bridge for completed Twilio recordings. It also includes fail-closed authentication defaults and the incoming webhook receiver foundation used by provider control-plane callbacks.

### Highlights

| What Changed | Why You Care |
|--------------|--------------|
| Twilio Voice realtime adapter | Fortemi can accept signed Twilio Voice webhooks and Twilio Media Streams WebSocket audio for live call transcription. |
| Standards-shaped realtime contracts | Provider-specific wire formats stay inside adapters while call lifecycle, media frames, ASR events, and outbox rows stay provider-neutral. |
| Deepgram streaming ASR | Live call audio can produce partial/final transcript events with reconnect, failover accounting, and health metrics. |
| Recording-completed batch bridge | Twilio recordings are imported as audio attachments and queued through the existing `AudioTranscriptionHandler` for higher-quality post-call transcripts. |
| Fail-closed auth default | `/api/v1/*` endpoints now require auth by default unless an operator explicitly opts into anonymous local mode. |

### Added

- **Incoming webhook receivers** — `POST /api/v1/webhooks/incoming`, receiver lookup, payload validation, HMAC verification, and Twilio Voice schema support for provider control-plane callbacks.
- **Realtime call sessions** — persisted `call_sessions` metadata, call detail lookup at `GET /api/v1/calls/{call_id}`, realtime session metrics, and database coverage for active/completed call aggregation.
- **Realtime transport foundation** — provider-neutral `MediaFrame`, codec normalization, mock adapter fixtures, mock ASR backend, and Twilio adapter mapping helpers.
- **Twilio Voice + Media Streams support** — signed Voice webhooks create/update call sessions, `/api/v1/realtime/twilio/{CallSid}` accepts Twilio media streams, and recent-session gating rejects stale or unknown WebSocket attempts.
- **Deepgram streaming backend** — WebSocket ASR client with secure API-key handling, event parsing, reconnect/backoff behavior, failover to a configured fallback backend, and health metrics.
- **Transcript outbox foundation** — `event_outbox` table and helpers for realtime transcript/call events, including high-volume transcript emission coverage.
- **Twilio call-event outbox contract** — adapter-owned mapping for `call_started`, `state_change`, `recording_available`, and `ended` events so downstream consumers are insulated from Twilio status strings.
- **Twilio recording transcription bridge** — completed recording callbacks download the recording into file storage, create an audio attachment note, queue `AudioTranscription`, and link batch transcript policy metadata back to the call session.
- **Realtime provider setup documentation** — `docs/deployment/realtime-providers.md` now covers Twilio + Deepgram setup, consent/disclosure, troubleshooting, and contract completeness for local, single-tenant, multi-tenant, regulated, and future provider deployments.

### Changed

- **Authentication defaults are fail-closed** — `REQUIRE_AUTH` now defaults to `true`. Anonymous mode requires both `REQUIRE_AUTH=false` and `I_UNDERSTAND_NO_AUTH=true`; multi-tenant deployments reject anonymous mode regardless of acknowledgment.
- **CI and pre-commit provider-boundary checks** — realtime provider-specific imports are rejected outside adapter modules.
- **Docs site workflows** — docsite clone steps use the configured build token for authenticated source access.
- **Call-session schema stability** — call sessions no longer keep an archive foreign key that could deadlock archive registry operations.

### Fixed

- **Call API response shape** — call detail responses now align with the persisted session/transcript shape used by the realtime pipeline.
- **Prepared test database use** — call API tests now use the prepared DB path consistently.
- **Syntactic chunker performance guard** — relaxed an over-strict guard that could fail under noisy CI timing.

### Security

- **Fail-closed API authentication** (ADR-094, fixes Gitea fortemi/fortemi#709). Existing single-user desktop and local-dev deployments that intentionally run anonymous must add `I_UNDERSTAND_NO_AUTH=true` when setting `REQUIRE_AUTH=false`. Stock bundled compose files include that acknowledgment for local profiles.
- **Twilio webhook verification** — Twilio signatures are validated against the externally visible URL using the receiver secret; proxy deployments must preserve `X-Forwarded-Host` and `X-Forwarded-Proto` for validation to succeed.

### Migration Notes

- **Database migrations included** — this release adds incoming webhook receiver, realtime call-session, and event-outbox tables. Migrations run through the normal startup/migration path.
- **Auth opt-out must be explicit** — deployments that depended on the old implicit anonymous default will now start authenticated unless they set the two-variable local-mode acknowledgment.
- **Realtime recording batch transcripts require file storage** — Twilio `recording.completed` callbacks can only queue the batch transcription bridge when the API process has file storage configured and can reach the recording URL.

## [2026.5.11] - 2026-05-18

Maintenance tag. No functional change since 2026.5.10. Cuts a clean release tag that lands correctly on both the Gitea (`origin`) and GitHub (`github`) remotes — the 2026.5.7, 2026.5.8, and 2026.5.10 tags exist on GitHub but point at the pre-LLM-wizard commit (a stale mirror artifact). This release is the first post-workstation tag that is byte-identical across both remotes.

### What the 2026.5.7 → 2026.5.11 sequence delivered (roll-up)

For consumers landing on this changelog and wanting the short version of what shipped under the "workstation" theme:

- **2026.5.7** — `./workstation` wrapper, `docker-compose.workstation.yml` unified stack (Fortemi + HotM + Ollama), QUICKSTART.md, WORKSTATION-SETUP.md, three profiles (`--backend-only`, `--no-ui`, default-ui).
- **2026.5.8** — Pluggable LLM backend selector: `.env.workstation.example` template + `./workstation configure-llm` wizard covering ollama, vllm, openai, openrouter, llamacpp. `extra_hosts: host.docker.internal:host-gateway` wired into compose so the same URL works on Linux/macOS/Windows. Doctor probes the configured backend.
- **2026.5.9** — Correctness patch after validating against the `qwen36_vllm_autodeploy_basic.sh` reference: wizard now prompts for the served-model-name (not the HF path), defaults to `qwen3.5:9b` so model strings stay stable across backends.
- **2026.5.10** — Docs surfacing: WORKSTATION-SETUP.md LLM backend section, README workstation-block callout, docs/content/quickstart.md "Building features on a dev box?" sibling callout, docs/content/inference-backends.md top callout.

### No code changes

Bumped Cargo workspace + mcp-server to 2026.5.11. No schema, no behavior, no docs differ from 2026.5.10.

## [2026.5.10] - 2026-05-18

Docs-only release. The `configure-llm` wizard and the `.env.workstation` override layer landed in 2026.5.8–2026.5.9, but they were only discoverable via the wrapper's help output. This release threads them through the canonical docs so new users actually find them.

### Documentation

- **WORKSTATION-SETUP.md → new "LLM backend selection" section** — Canonical ops reference for the backend layer. Covers the `env_file:` mechanism, the wizard flow, the five backends with per-backend gotcha table, the served-name-vs-HF-path distinction for vLLM (with both the light Qwen2.5-7B and heavy 35B-on-3×A100 patterns), the doctor's backend-probe check, and the switch-backends procedure (file edit + restart, or runtime hot-swap via `/api/v1/inference/config`).
- **README.md → Local Workstation block** — Added a "Want a different LLM than Ollama?" callout pointing at `configure-llm`. Surfaces the backend flexibility at the discovery layer so users picking the workstation path see it from the start, not after `up`.
- **docs/content/quickstart.md → new "Building features on a dev box?" callout** — Sibling block to the existing "Looking for a desktop app?" callout. Routes developers at the workstation flow (with the `configure-llm` invocation) instead of the Docker-bundle server path that the rest of this guide covers.
- **docs/content/inference-backends.md → top callout** — One-line redirect for workstation users so they reach the wizard rather than reading the by-hand env-var guide. The guide itself remains the authoritative reference for Docker-bundle and from-source paths.

### No code changes

No version-affecting code, schema, or behavior changes. The version bump is for tag-gated CI release jobs (release notes are generated from the CHANGELOG entry on tag push).

## [2026.5.9] - 2026-05-18

Patch follow-up after validating the 2026.5.8 vLLM path against a real autodeploy reference script (Qwen3.6-35B-A3B served as `qwen3.6:35b` on port 11436). Fixed three correctness issues that would have produced HTTP 404 on first chat call against any vLLM instance.

### Fixed

- **vLLM served-name vs HF-path conflation** — The 2026.5.8 wizard prompted for "Generation model name" with default `meta-llama/Llama-3.1-8B-Instruct`. matric-api sends that string in the OpenAI `model` field; vLLM compares it against `--served-model-name`, NOT the HF path. If a user pasted the HF path (the obvious thing to do), every chat call would 404. The wizard now prompts explicitly for the served-model-name with an upfront explanation of the two names, and the template carries the same distinction inline.
- **Wizard default served name now `qwen3.5:9b`** — matches Fortemi's stable Ollama default. Same model string works across ollama / vllm / openrouter / openai backends, so switching backends doesn't require touching any UI or chat-side configuration. Was `meta-llama/Llama-3.1-8B-Instruct`.
- **Port hint includes the autodeploy convention** — Wizard prompt is now `vLLM port on host [8000, autodeploy script uses 11436]`. Template documents both common ports.

### Changed

- **`.env.workstation.example` vLLM block** — Expanded with hardware-friendly defaults (Qwen2.5-7B, Llama-3.1-8B, Phi-3.5-mini sized for 8GB-24GB VRAM) plus a heavy-iron section pointing at the `qwen36_vllm_autodeploy_basic.sh`-style 35B-on-3×A100 setup. The serve command in the comment now shows the canonical pattern: `vllm serve <HF/path> --served-model-name qwen3.5:9b`.

### No migration impact

- **2026.5.8 users on Ollama, OpenAI, OpenRouter, or llama.cpp**: nothing changes. Only the vLLM wizard branch and the vLLM section of `.env.workstation.example` are touched.
- **2026.5.8 users on vLLM**: if you already configured `.env.workstation` and chat works, no action needed. If chat is 404-ing, your `OPENAI_GEN_MODEL` is probably set to a HF path — change it to whatever you passed to vLLM's `--served-model-name`.

## [2026.5.8] - 2026-05-18

Picking a different LLM backend on the workstation no longer requires editing the compose file. New interactive wizard plus an `.env.workstation` override layer cover the five common cases (Ollama, vLLM, OpenAI, OpenRouter, llama.cpp) without Docker expertise.

### Added

- **`.env.workstation.example`** — Template with five copy-paste-ready provider blocks: `ollama-local` (default), `vllm-local`, `openai-cloud`, `openrouter`, `llamacpp-local`. Each block sets exactly the env vars the matric-api inference router needs, with inline guidance on host-to-container networking and the embedding pairing (cloud providers without embedding support automatically pair with the containerized Ollama). Copy to `.env.workstation` and uncomment one block.
- **`./workstation configure-llm`** — Interactive wizard that walks through the five options. Prompts API keys silently (no terminal echo), prompts host ports for local-on-host backends, writes `.env.workstation` with mode 600, backs up any existing file to `.env.workstation.bak`. Three aliases: `configure-llm`, `config-llm`, `llm`.
- **Doctor check #8: LLM backend** — Reports which backend is selected (from `.env.workstation` if present, else "ollama containerized default"), probes the configured endpoint, surfaces friendly remediation when the probe fails. Catches the most common "wrong port" / "vLLM not started" mistakes before `up`.
- **QUICKSTART Step 3.5** — New optional step with a decision table (have vLLM? have an OpenAI key? …) and a recommendation tree. Stays a skip-by-default step so users who just want the working ollama path see no extra friction.

### Changed

- **`docker-compose.workstation.yml` matric-api service** — Now loads `.env.workstation` via `env_file:` with `required: false` (compose 2.24+ spec), so it's silently no-op for users who don't create the file. When present, the override values supersede the inline `environment:` block. Also adds `extra_hosts: "host.docker.internal:host-gateway"` so vLLM/llama.cpp on the host work on Linux without IP juggling — same URL works on macOS, Windows, and Linux.

### Migration

- **No-op for existing users on Ollama.** `.env.workstation` is gitignored and not auto-created; if it doesn't exist, the workstation behaves exactly as in 2026.5.7.
- **Switching to a cloud provider now takes ~30 seconds.** `./workstation configure-llm` → pick option 3 or 4 → paste API key → done. No `docker-compose.yml` edits, no Dockerfile rebuild.

## [2026.5.7] - 2026-05-18

Local developer workstation: one command brings up Fortemi + HotM + Ollama in containers, with a friendly wrapper, pre-flight doctor, and step-by-step quickstart for users who have never touched Docker.

### Added

- **`./workstation` wrapper script** (#708) — Named subcommands for the full dev-box workflow: `up`, `down`, `status`, `doctor`, `models pull`, `open`, `logs`, `shell`, `psql`, `reset`, `help`. The `up` command waits for healthy state and prints the URL; `doctor` runs 7 pre-flight checks (Docker, compose, ports, native ollama, HotM sibling repo, GPU passthrough, models) with explicit remediation text for each failure.
- **`docker-compose.workstation.yml`** (#708) — Single unified stack replacing the fragmented per-repo compose files for local dev. Includes ollama (GPU passthrough, bind-mounted `~/.ollama/`), postgres (pg18 + pgvector + PostGIS), matric-api (auth off, permissive CORS, rate limit disabled), HotM agent-proxy, and the HotM UI. Three profiles select which services come up:
  - **default** (`./workstation up --backend-only`) — ollama + postgres + matric-api. HotM repo not required.
  - **`hotm` profile** (`./workstation up --no-ui`) — adds agent-proxy. Useful for API-only integrations.
  - **`ui` profile** (`./workstation up`, the default) — full stack including HotM UI at `http://localhost:4180`.
- **QUICKSTART.md** — Five-step walkthrough for users new to Docker. Covers cloning both repos as siblings (or `--backend-only` if you don't want HotM), running doctor, bringing the stack up, pulling models, and verifying in a browser. Includes "what if something breaks?" section for the six most common first-run failures.
- **WORKSTATION-SETUP.md** — Operations reference manual: full command list, day-2 troubleshooting beyond the happy path, native-ollama removal (the one step that requires `sudo` and a human), volume management, GPU verification.
- **README "Local workstation" section** — Surfaces the workstation path alongside the bundle and HotM-desktop options so new users know they have three install paths.

### Changed

- **`agent-proxy` is now profile-gated** — Was always-on in earlier workstation drafts; now only starts under `--profile hotm` or `--profile ui`. Users who don't have the HotM sibling repo can run `./workstation up --backend-only` and get a working API without ever pulling HotM.
- **Workstation host ports remapped** — Postgres on `5434` (was `5432`) and agent-proxy on `3011` (was `3001`) to avoid collisions with native postgres and the sysops dashboard commonly running on `3001`. matric-api stays on `3000`; UI stays on `4180`; ollama stays on `11434`.

### Notes

The workstation stack is for **local development** only. Production deployments continue to use `docker-compose.bundle.yml` (single-host headless backend) or the per-service `ghcr.io/fortemi/*` images. The workstation does not replace either path; it sits alongside them as the third option, optimized for "developer with a GPU laptop who wants to iterate end-to-end without setting up postgres by hand."

The full stack reaches healthy state in roughly **45 seconds** on a clean host with the docker base images already pulled. First-time clean-install (everything pulled from scratch) is dominated by the ollama image (~10.6 GB) and the matric-api Rust build.

## [2026.5.6] - 2026-05-10

Two small but high-impact fixes to support-archive seeding: imported notes now have titles, and the seed no longer pins the GPU for hours.

### Added

- **`defer_inference` flag on `POST /api/v1/backup/import`** (#677) — When `true`, imported notes land as raw content only; the full NLP pipeline (embeddings, metadata, NER, linking, title generation) is skipped. FTS works immediately via the insert-trigger-maintained tsvector. Semantic backfill is on-demand via `POST /api/v1/notes/reprocess`. Default `false` preserves prior behavior.
- **`title` field on `CreateNoteRequest` and `POST /api/v1/notes`** (#675) — Optional explicit title. When provided, the AI title-generation pipeline step is skipped (caller's value is authoritative). Bulk-create accepts it on every item. Threaded through to the underlying `INSERT INTO note`.
- **`SEED_WITH_INFERENCE` env var on `seed-support-archive.sh`** (#677) — Operators who want immediate inference at seed time set `SEED_WITH_INFERENCE=true`. Default `false` — the seed now passes `skip_embedding_regen=true` via env-driven toggle rather than the previously hard-coded flag.

### Fixed

- **Support archive notes had no titles** (#675) — `scripts/rebuild-docs-shard.sh` now derives a title for each doc: first H1 (skipping YAML front-matter) when available, otherwise the filename stem with hyphens/underscores normalised to spaces. Each note in the shard JSON now carries a `title` field that the API persists on insert.
- **Legacy `/backup/import` enqueued the full NLP pipeline unconditionally** (#677) — In the prior release a manual `/backup/import` of the support archive could produce ~965 background jobs for 193 notes and pin Ollama for hours on edge hardware. The newer `/knowledge-shard/upload` endpoint had `skip_embedding_regen`; `/backup/import` now has the equivalent `defer_inference` gate.

## [2026.5.5] - 2026-05-10

Docker bundle behavior change: the bundled `fortemi-docs` support archive is now opt-in to mirror the native build path.

### Changed

- **Support archive is opt-in by default** (#672) — The Docker bundle no longer auto-seeds the bundled Fortémi documentation on first boot. Behavior now matches the native `cargo run` path (which never auto-seeded). Two opt-in routes:
  - **Auto-seed on first boot**: set `LOAD_SUPPORT_MEMORY=true` in `.env` before `docker compose ... up`.
  - **One-command seed on a running instance**: `docker compose -f docker-compose.bundle.yml exec fortemi /app/seed-support-archive.sh` (idempotent; flag file on the persistent `pgdata` volume tracks state).
  - Legacy `DISABLE_SUPPORT_MEMORY=true` still wins as a force-skip — kept for back-compat with bundles that pre-date the flip. Used by `docker-compose.minimal.yml` to guarantee skip regardless of upstream config.
- **`docker/seed-support-archive.sh` is now safe to invoke manually** at any time inside a running container. The `MANUAL_INVOCATION` flag (default `true`) distinguishes operator-invoked from entrypoint-invoked runs; the entrypoint sets it to `false` so auto-seed requires explicit `LOAD_SUPPORT_MEMORY=true`.
- **README "Quick Start" updated** — no longer claims the bundle auto-seeds the support archive; points operators at the new dedicated section.

### Added

- **README "Support Archive (fortemi-docs)" section** — what the archive is, both opt-in paths, querying via the `X-Fortemi-Memory: fortemi-docs` header, the additional `POST /api/v1/notes/reprocess` opt-in for semantic search, and the refresh-on-upgrade procedure (drop archive + remove flag file + re-seed).
- **`.env.example` Support Memory Archive block** rewritten to document both opt-in paths with copy-paste recipes plus a quick search example.

### Migration notes

| Existing `.env` | Behavior after upgrade |
|---|---|
| `DISABLE_SUPPORT_MEMORY=true` | Unchanged — still skipped |
| `DISABLE_SUPPORT_MEMORY=false` (prior default) | **Changed** — no longer auto-seeds. Add `LOAD_SUPPORT_MEMORY=true` to restore. |
| `DISABLE_SUPPORT_MEMORY` unset | Was never explicit; still no auto-seed |
| Already-seeded instance (flag file present) | Unchanged — flag file persists across restarts; the existing archive stays |

No data loss for anyone. Worst case is a previously-default operator notices the docs aren't loaded on a fresh deploy and runs the one-command opt-in.

### Fixed (CI infrastructure, already in v2026.5.4 via re-tag but documented here for completeness)

- **`Create Gitea Release` and `Create GitHub Release` tag-gating** (#669) — Belt-and-suspenders `startsWith(github.ref, 'refs/tags/v')` clause on both job conditions. Gitea Actions' `needs.X.result == 'success'` evaluator doesn't propagate `skipped` upstream the way GitHub Actions does, leading to release-creation jobs firing on push-to-main with `tag_name: "main"` (rejected by both registries).
- **`Publish Dev Image` (Gitea + GitHub) tag-gating** (#670) — Same evaluator quirk; added `!startsWith(github.ref, 'refs/tags/')` to keep dev-publish jobs from running on tag pushes and contending with the proper tag-only release publishes. Also bounded the `Create GitHub Release` curl with `--connect-timeout 10 --max-time 60` so future hangs fail fast.
- **Shard-rebuild host-port collision** (#671) — `scripts/ci/rebuild-shard-in-ci.sh` now picks a unique host port (`30000 + ($$ % 5000)`) instead of fixed `3000`. The parallel `publish-release` (Gitea) and `publish-github` (ghcr.io) jobs share a runner; both invoke this script; the second-to-arrive previously crashed with "Bind for 0.0.0.0:3000 failed: port is already allocated".

## [2026.5.4] - 2026-05-10

First-class provider profiles for all advertised inference platforms (#654 series), three runtime-config follow-ups (#655 #656 #657), and CI hardening for the auto-shard-rebuild and release publication paths.

### Added — Inference: first-class provider parity (#654)

- **Provider profile catalog** (#658) — `crates/matric-inference/src/provider_profiles.rs` ships a `&'static [ProviderProfile]` describing the four v1 providers (Ollama, OpenAI, OpenRouter, llama.cpp). Each entry carries the wire protocol family (`BackendKind::Ollama` or `BackendKind::OpenAICompatible`), default base URL, required-vs-optional API key, capability list, env-var conventions, recommended default models, extra-header injection rules, and health/models endpoints. Future providers (vLLM, LiteLLM, LocalAI, Groq, Together, …) become 5-line additions to the catalog with no enum touching, no parser surface.
- **Catalog-driven `/api/v1/inference/providers`** (#659) — Replaces hard-coded match arms with a single loop over `provider_profiles::iter()`. Response gains a `supports_embeddings` field so BYOK UIs can render the OpenRouter-style "chat only" case correctly.
- **Profile-aware `/api/v1/inference/test-connection`** (#659) — Hints like `openrouter` or `llamacpp` route to the right wire-protocol probe (`BackendKind::Ollama` vs `OpenAICompatible`) instead of falling through to URL auto-detection.
- **OpenRouter native runtime config** (#660) — `POST /api/v1/inference/config` accepts an `openrouter` block alongside `ollama`/`openai`/`llamacpp`. `HTTP-Referer` / `X-Title` headers default to `https://fortemi.io` / `Fortemi`; overridable per-deployment via `OPENROUTER_HTTP_REFERER` / `OPENROUTER_APP_NAME` env vars or the runtime `http_referer` / `app_name` fields.
- **Independent embedding/generation routing** (#661) — `MATRIC_EMBEDDING_PROVIDER` env var and `embedding_backend` field on `POST /api/v1/inference/config` route embedding calls through a different provider than the active default. Killer use case: OpenRouter for chat (no embedding API), local Ollama or llama.cpp for embeddings. Validated against the catalog: pointing at a provider without the Embedding capability returns 400 with a descriptive error before persisting.
- **Atomic-swap and dry-run modes** (#659) — `POST /api/v1/inference/config?dry_run=true` validates the merged config and returns the would-be effective state without persisting or hot-swapping. `?atomic=true` probes every backend the request touches before committing; on any probe failure, abort with 503 + structured `failures: [...]` array. Avoids the brief error window where a half-applied config serves bad creds.

### Added — Runtime-config follow-ups

- **`InferenceConfigChanged` SSE event on hot-swap** (#657, #663) — New variant on `ServerEvent` emitted from `POST` and `DELETE` `/api/v1/inference/config`. Carries `default_backend`, `embedding_backend`, and a `changed_fields` array of dotted field names (`openrouter.api_key`, `embedding_backend`). API keys never appear in event payloads — only field names. Reactive UIs (HotM provider pill, MCP-tool clients, dashboards) can update without polling. `DELETE` events use the sentinel `changed_fields: ["__reset__"]`.
- **Inference config audit log** (#656, #664) — New `inference_config_audit` table records every operator-driven mutation: actor, timestamp, action (`set` / `reset` / `set_archive` / `reset_archive`), redacted before/after JSON blobs, source IP. New `GET /api/v1/inference/config/audit?limit=50&changed_by=&action=` endpoint returns recent entries with filter support. Best-effort writer — DB failure logs at `warn` but never blocks the live config change.
- **Per-archive inference provider override** (#655, #665) — Storage + API surface for multi-tenant routing: new `archive_inference_override` table keyed by `schema_name`. `GET` / `POST` / `DELETE` `/api/v1/inference/config` honor `X-Fortemi-Memory`; archive overrides shallow-merge on top of the global config (precedence: `archive_override > db_override > env > default`). Audit log distinguishes archive operations via `set_archive` / `reset_archive` actions. **Live runtime routing** (per-archive `ProviderRegistry` cache + request-time resolver) is filed as #666 — substantial scope, follow-up.

### Changed — Inference docs (#662)

- **README "Multi-Provider Inference"** rewritten with the catalog-driven profile table (backend protocol, API key requirement, embedding support, default models per profile), runtime reconfiguration recipes (`?dry_run=true`, `?atomic=true` curl examples), and the independent embedding/generation routing story.
- **README "Bring Your Own LLM"** uses native profile names (`MATRIC_INFERENCE_DEFAULT=llamacpp` / `openrouter`) instead of the legacy `MATRIC_INFERENCE_DEFAULT=openai` escape hatch. Legacy recipe preserved for unknown OpenAI-compatible endpoints (vLLM, LiteLLM, on-prem).
- **CLAUDE.md "Inference Providers"** expanded: dedicated OpenRouter section with all five env vars, new "Independent Embedding/Generation Routing" subsection, runtime hot-swap recipes for `embedding_backend` set/clear, `dry_run`, and `atomic`.
- **`.env.example`** — `MATRIC_INFERENCE_DEFAULT` lists all 4 valid ids; new `MATRIC_EMBEDDING_PROVIDER` block; `OPENROUTER_GEN_MODEL` / `OPENROUTER_APP_NAME` (renamed from `_X_TITLE` for runtime-field consistency); new llama.cpp section.

### Fixed

- **`matric-core` event variant count assertions** (#667) — Two test assertions hard-coded `47` for the variant count; #663 added a 48th. Failing CI runs from the prior release surfaced this. Fixed both `events.rs::test_all_variants_metadata_is_complete` and `asyncapi.rs::build_spec_produces_valid_structure` to expect 48.
- **Auto-shard-rebuild rate-limit** (#668) — `scripts/ci/rebuild-shard-in-ci.sh` now passes `RATE_LIMIT_ENABLED=false` to the transient API container. The rebuild fires ~200 `POST /api/v1/notes` calls in ~4 s; the bundle's default rate limiter (100 req / 60 s) was 429-ing the second half. Companion: `scripts/rebuild-docs-shard.sh` now aborts with `exit 1` if more than 5% of imports fail, so this kind of partial failure aborts loudly instead of silently emitting a half-empty `.shard`.
- **Release-job tag gating** (#669) — `Create Gitea Release` and `Create GitHub Release` jobs in `ci-builder.yaml` had `needs: publish-release|github` + `if: needs.X.result == 'success'`; on Gitea Actions this didn't propagate `skipped` correctly and `Create GitHub Release` fired on push-to-main, attempting a release with `tag_name: "main"`. Belt-and-suspenders fix adds explicit `startsWith(github.ref, 'refs/tags/v')` to both job conditions.

## [2026.5.3] - 2026-05-10

Support-archive pipeline overhaul: always-fresh, never-expensive on first boot.

### Added

- **CI-driven `fortemi-docs.shard` regeneration** (#652, PR #653) — `scripts/ci/rebuild-shard-in-ci.sh` stands up a transient Postgres + freshly-built API stack on an isolated Docker network, runs the existing `scripts/rebuild-docs-shard.sh` against it, sanity-checks the output (≥100 KB), and tears down via `trap cleanup EXIT`. Wired into all three bundle-publish jobs in `ci-builder.yaml` (`publish-dev`, `publish-release`, GitHub publish) so every bundle image is built against a shard regenerated from the source tree at the commit being published. Replaces the previous manual rebuild flow where the shard last updated 2026-02-19 and drifted three months out of date by the v2026.5.2 release. `set -euo pipefail` + size sanity check + cleanup trap means the bundle build fails loudly rather than silently shipping a stale archive. `build/README.md` documents both the automatic CI path and the manual local rebuild for ad-hoc testing.

### Changed

- **First-boot support-archive import is FTS-only by default** (PR #653) — `docker/seed-support-archive.sh` now passes `skip_embedding_regen=true` on `POST /api/v1/backup/knowledge-shard/upload`. Notes are imported and the Postgres `tsvector` triggers populate the FTS index on insert, so full-text search over the support archive works immediately. The NLP pipeline (embedding generation, auto-linking, AI revision, concept tagging) is no longer queued at seed time. This removes the implicit dependency on a working embedding provider for the bundle to be usable on first boot, and removes the cold-start CPU hit from the indexing pass.
- **Semantic search over the support archive is opt-in.** The seed script prints the opt-in command on import success, and the README "Resource Requirements" section documents it:
  ```bash
  curl -X POST http://localhost:3000/api/v1/notes/reprocess \
    -H 'X-Fortemi-Memory: fortemi-docs' \
    -H 'Content-Type: application/json' \
    -d '{"steps":["embedding"],"revision_mode":"none"}'
  ```
  Add `"linking"` to the `steps` array for auto-link generation, or drop `revision_mode:"none"` to also re-write notes with AI revision. Cost/quality trade-offs depend on the configured inference provider.

## [2026.5.2] - 2026-05-09

Three deployment-experience fixes plus a diagnostic update on a misfiled regression.

### Added

- **`docker-compose.llamacpp.yml` — bundled llama.cpp inference sidecar** (#646, PR #649) — `ghcr.io/ggml-org/llama.cpp:server` exposed on `:8080/v1` (OpenAI-compatible protocol). Brought up alongside the bundle via `docker compose -f docker-compose.bundle.yml -f docker-compose.llamacpp.yml up -d`. Tunable through `LLAMACPP_MODEL_FILE`, `LLAMACPP_CTX_SIZE`, `LLAMACPP_GPU_LAYERS`. NVIDIA GPU stanza commented out for opt-in. Unblocks operators who already run llama.cpp on the host and don't want Ollama.
- **`docker-compose.minimal.yml` — minimal-footprint overlay** (#648, PR #651) — Reduces idle bundle footprint to ~2 GB by disabling support-archive seeding, swapping the fast extraction model from `qwen3.5:9b` (~8 GB) to `qwen2.5:3b` (~2 GB), capping `JOB_MAX_CONCURRENT=1` + `GPU_MAX_CONCURRENT=1`, and trimming `MAX_MEMORIES=2`. Brought up via `docker compose -f docker-compose.bundle.yml -f docker-compose.minimal.yml up -d`. Trade-off: `qwen2.5:3b` chat quality is materially lower than the default — meant for resource-constrained hosts where "make it run" beats "make it good".
- **README "Bring Your Own LLM" subsection** (#646, PR #649) — Copy-paste `.env` recipes for routing inference to llama.cpp, OpenAI proper, or OpenRouter. Explicit instructions for disabling Ollama entirely (set `MATRIC_INFERENCE_DEFAULT=openai`; the Ollama backend is not constructed when it isn't the default, so `host.docker.internal:11434` is not probed). Ollama is now framed as one option among several, not the assumed default.
- **README "Resource Requirements" subsection** (#648, PR #651) — Per-component idle RAM table, prominent `DISABLE_SUPPORT_MEMORY=true` callout, minimal-overlay invocation, and the `qwen2.5:3b` chat-quality trade-off note. Surfaces resource expectations for operators sizing hosts.
- **CONTRIBUTING.md "sqlx compile-time query checks" subsection** (#647, PR #650) — Names the `missing graph`-class failure mode as a class, documents both resolution paths (live `DATABASE_URL` or `cargo sqlx prepare --workspace` + `SQLX_OFFLINE=true`), and explains when to refresh `.sqlx/`. README "From Source" section gets a callout pointing here so users who hit the error in the wild find the fix.

### Investigated, no code change required

- **#647 "missing graph" regression** — Reproducer test showed the codebase does not use `sqlx::query!` / `sqlx::query_as!` / `sqlx::query_scalar!` compile-time macros (only the runtime `sqlx::query("…")` API). `cargo check --workspace` succeeds on a fresh clone with no `DATABASE_URL`, no `.sqlx/`, and no `SQLX_OFFLINE`. `cargo sqlx prepare --workspace` against a clean migrated Postgres reports "no queries found". The error class the issue describes does not reproduce on `main`. Documentation from PR #650 stays merged as preventative coverage; awaiting the verbatim error text from the reporter to identify the actual source. See `crates/matric-jobs/src/pause.rs:173` and `crates/matric-db/src/schema_context.rs:108` for the runtime-only pattern this codebase uses.

### Changed

- **`Cargo.lock` refreshed** for the `2026.5.1` workspace version bump that landed in the prior release commit.

## [2026.5.1] - 2026-05-09

### Added

- **Sidecar release artifact: `matric-api-x86_64-apple-darwin`** (#644) — `publish-sidecar.yml` now cross-compiles `matric-api` for both `aarch64-apple-darwin` and `x86_64-apple-darwin` on the mutsu (M4 Mac mini) build host and publishes both binaries to `sidecar-latest` and versioned releases. The `build-macos` job loops over targets in one SSH session, pre-installs both rust-std targets idempotently via `rustup target add`, and uploads two artifacts. Both `publish-sidecar-latest` and `publish-versioned` include the new x86_64 binary in their copy/upload loops; release-body docs updated to advertise all three artifacts (Linux x86_64, macOS aarch64, macOS x86_64).
- **Doc site CI/CD for docs.fortemi.io** (#645) — Two new Gitea Actions workflows wire the existing `docs/` tree through the [`roctinam/dbbuilder`](https://git.integrolabs.net/roctinam/dbbuilder) publisher. `docsite-build.yml` validates builds on PRs and pushes to `main` when `docs/**` changes (`strictLinks: true` catches broken links at PR review). `docsite-deploy.yml` builds and rsyncs to the docs server on `v*` tag push (`strictLinks: false` so a broken link doesn't block a release). Uses the default dbbuilder template with the existing Fortemi-branded `docs/config.json`. Required secrets: `GT_ACCESS_TOKEN`, `DEPLOY_SSH_KEY`, `DEPLOY_HOST`, `DEPLOY_PORT`, `DEPLOY_USER`, `DEPLOY_PATH`.

### Fixed

- **Clippy `unnecessary_unwrap` in `unified_filter.rs`** — Replaced `is_some()` + `unwrap()` pattern with `if let` destructuring on `(security.include_shared, security.shared_with_user)`. Pre-existing on `main`; fixed in this release so the workspace passes `cargo clippy --workspace --all-targets -- -D warnings`.

## [2026.5.0] - 2026-05-03

### Fixed

- **Silent attachment data loss on filesystem backend** (#631) — Three-part hardening of the filesystem-backed attachment write/read path to close the failure mode where `attachment_blob` rows outlived their on-disk files. The atomic write path now performs a best-effort parent-directory fsync after rename and uses a `.bin.tmp` suffix that the startup sweeper can discriminate. `FilesystemBackend::sweep_temp_files()` runs at server boot and removes stale `.bin.tmp` orphans (default threshold 5 minutes) from prior crashed writes. Missing-blob reads now return a structured `404 {error: "blob_missing", attachment_id, expected_path, storage_backend}` distinct from the generic 500, so clients can surface a permanent-loss recovery UI instead of retrying a transient I/O fault.
- **CI Docker CLI / daemon API mismatch** (#632) — `build/Dockerfile.builder` now installs `docker-ce-cli` + `docker-buildx-plugin` from Docker's official apt repo instead of Debian bookworm's `docker.io` (CLI 20.10, API 1.41). Pins the in-builder CLI to track upstream Docker so it can talk to host daemons running Docker 25.0+ / API 1.44+. Unblocks `test.yml` and `ci-builder.yaml` after the runner host daemon was upgraded to Docker 29.x (API 1.52).

### Changed

- **Docs: surface HotM desktop app prominently** — Public-facing docs now lead with the [HotM (Hall of the Mind)](https://git.integrolabs.net/Fortemi/HotM) desktop app for end users and clarify that this Fortemi repo is the Docker-only backend service. Adds deep links to HotM prerequisite scripts and install guides.

## [2026.4.2] - 2026-04-22

### Added

- **Stateless inference endpoints with per-request BYOK** (#628) — Three new endpoints let downstream UIs and external integrations drive chat completions through Fortemi as a CORS-bypassing proxy without server-side key storage:
  - `POST /api/v1/inference/complete` — provider-agnostic chat completion with optional `{provider_id, api_key, base_url}` in the request body. Falls back to registered config then env vars. Supports `ollama`, `openai`, `openrouter`, `llamacpp`.
  - `POST /api/v1/inference/stream` — SSE streaming with real token-by-token output for Ollama; one-chunk fallback for other backends pending their streaming implementations.
  - `GET /api/v1/inference/providers` — lists known providers with `server_configured` + `requires_user_key` flags so BYOK UIs know which keys to prompt for.
  - `ProviderRegistry::resolve_generation_inline()` — factory that builds a fresh `Box<dyn GenerationBackend>` from transient credentials without mutating the registry. Never caches between calls.
  - `OllamaBackend::set_base_url()` — new setter for per-request base URL override.
- **Real token streaming for Ollama** (#629) — `POST /api/v1/inference/stream` now emits one SSE `delta` event per token for Ollama backends. `GenerationBackend` trait gains `stream_generate()` and `stream_generate_with_system()` with default one-chunk fallback for backends without a streaming implementation. Enables per-token visibility in HotM and other downstream UIs.
- **Periodic inference provider reprobe** (#630) — `capabilities.inference.available` no longer latches false permanently when a provider is unreachable at startup. A background probe re-checks every `INFERENCE_PROBE_INTERVAL_SECS` (default 30s) and updates `AppState.inference_available`. Chat handler returns 503 + `retry_after` when the provider is currently unreachable. Emits `InferenceAvailabilityChanged` SSE event on transitions so clients can clear/raise offline banners without polling `/health`.
- **Caller-defined extraction pipeline** — Optional `pipeline` field on `CreateNoteRequest` to opt-in to specific AI processing stages (`revision`, `title_generation`, `concept_tagging`, `reference_extraction`, `metadata_extraction`, `document_type_inference`). Empty array stores the note without any AI processing. Backwards compatible — omitting `pipeline` runs the full default pipeline.
- **Configurable archive extraction limits** — `ARCHIVE_MAX_EXTRACT_BYTES` (default 1 GB, was 100 MB) and `ARCHIVE_MAX_SINGLE_FILE_BYTES` (default 50 MB, was 10 MB) env vars replace hardcoded constants. `MAX_FILES` cap removed entirely.
- **Multi-provider installer manifest** — `setup.manifest.yaml` extended to support configuring multiple inference providers simultaneously during guided deployment. Complements the 8 installer scripts shipped in v2026.4.0.
- **README redesign** — Restructured with normalized design language: problem/solution framing, ASCII ingest-to-search pipeline diagram, API endpoint tables, full MCP tool table, search capabilities and media processing sections, multi-provider inference slug reference, and security model overview.
- **Feature and hardware requirements matrix** — New `docs/content/feature-hardware-matrix.md` maps every feature to its minimum hardware requirements, GPU VRAM tiers, and optional dependencies.

### Fixed

- **Revision mode "none" creates fake history** (#625) — Notes created or updated with `revision_mode=none` no longer write misleading `note_revision` records with "Original preserved (no AI revision)" rationale. New `sync_revised_to_original_tx` keeps FTS content synced without creating fake revision history.
- **Redis connection timeout** (#624) — 5-second timeout on `ConnectionManager::new()` prevents server startup from blocking indefinitely when Redis is unreachable. Bundle image defaults to `REDIS_ENABLED=false`.
- **arm64 optional components** (#623) — Build args `ENABLE_OPEN3D`, `ENABLE_POSTGIS`, `ENABLE_OCR`, `ENABLE_FFMPEG` allow disabling platform-specific components for cross-architecture builds.
- **Think tokens blocked streaming chunks** — Disabled Qwen3.5 `think` mode during streaming so content delta events flow immediately without waiting for the full `<think>…</think>` block to complete.
- **`:latest` Docker tag overwritten by dev builds** — CI now reserves `:latest` and `:bundle-latest` exclusively for tagged releases. Dev pushes produce `:main` and `:sha-<short>` only. Downstream consumers should pin to `:main` for rolling dev or `:<version>` for pinned releases. Fixes v2026.4.0 being masked on `ghcr.io` by later main builds.

## [2026.4.0] - 2026-04-04

### Added

- **Synchronous chat API** (#549) — `POST /api/v1/chat` provides direct LLM conversation with GPU concurrency semaphore, multi-turn history, and model selection. `GET /api/v1/chat/models` lists available models with metadata. Health endpoint exposes `capabilities.chat` for client availability detection.
- **Chunked audio transcription** (#540, #541, #542, #543) — Long audio files automatically split into chunks for parallel transcription via fan-out `AudioChunkTranscription` jobs with atomic dual fan-in for video assembly.
- **Content-type-aware AI revision** (#571) — Revision pipeline produces type-specific output (meetings get Decisions/Action Items, movies get Synopsis/Cast). Adaptive chunking, chunk-count-based revision budgets, and user-configurable `chunk_max_chars`/`chunk_overlap` per request.
- **Decomposed 3D model extraction** (#531, #533, #534, #535) — Atomic per-view vision jobs with `RENDER_GPU` tier, Open3D EGL GPU support, and AI revision after view assembly.
- **Video keyframe vision** (#550) — `KeyframeCharacterVision` and `KeyframeSettingVision` job types with improved scene-dialog interleaving and keyframe merging prompts.
- **MMR diversity search and access analytics** — Maximal Marginal Relevance for search diversity, access frequency tracking, cold-spot detection, and `agent-reflection` document type.
- **Inference runtime config API** (#568-570) — Runtime Ollama configuration with connection testing via `GET/PUT /api/v1/config/inference`. Extended with llama.cpp section; every PUT rebuilds the full provider registry for hot-swap without server restart.
- **llama.cpp provider** — Register llama.cpp as a first-class inference provider via `LLAMACPP_BASE_URL`. Routes through the existing `OpenAIBackend` (same HTTP protocol, zero new backend code). Use provider-qualified slugs (`llamacpp:model-name`) for per-request routing. `LLAMACPP_BASE_URL`, `LLAMACPP_API_KEY`, `OPENAI_API_KEY`, and `OPENROUTER_API_KEY` passed through in compose.
- **Inference resilience** (#545, #546, #547, #548) — Retry with exponential backoff, circuit breaker, fail-fast detection, and memory limits for sidecar services (Whisper, pyannote, GLiNER).
- **Edge-first hardware profiles** — `COMPOSE_PROFILES` selects deployment tier: `edge` (CPU sidecars, 6-8GB VRAM), `gpu-12gb`, `gpu-24gb`. Defaults target RTX 3060/4060/5060.
- **Qwen3.5 model family** — Default generation upgraded to `qwen3.5:9b` (262K context, natively multimodal). Single model serves generation, fast extraction, and vision with one ~6.5GB VRAM load.
- **HotM consumer contract tests** (#549) — Chat endpoint contract tests for HotM integration.
- **Installer scripts** — `setup.manifest.yaml` machine-readable install manifest for the AIWG installer framework. `installer/scripts/` contains 8 shell scripts for guided deployment: `clone.sh`, `configure.sh`, `deploy.sh`, `pull-models.sh`, `check-ports.sh`, `setup-nvidia.sh`, `verify.sh`, `reset.sh`.

### Changed

- **GPU sidecar defaults** — Whisper and pyannote now run on CPU by default to preserve GPU VRAM for inference. GPU variants available via `--profile gpu-12gb` or `--profile gpu-24gb`. **Breaking:** existing deployments using GPU sidecars must set `COMPOSE_PROFILES=gpu-12gb` or `gpu-24gb`.
- **GPU job scheduling** — GPU jobs serialize by default to prevent VRAM contention. Ollama models proactively unloaded between tier transitions.
- **Video chunk size** — `REVISION_VIDEO_CHUNK_SIZE_MAX` reduced from 60K to 20K characters to prevent job-level timeout on long videos.
- **Job timeout** — `JOB_TIMEOUT_SECS` default raised from 600s to 1800s; env-var clamp raised to 7200s.
- **Concept tagging pipeline** (#538, #539) — `ConceptTagging` chains from `AiRevision` (operates on enriched content). Enriches with existing DB concepts for better consistency.
- **Media-aware job ordering** (#578) — AI revision deferred for notes with pending media attachments; bypass on explicit reprocess.
- **MCP tools** — Purge tools exposed in core toolset (#530). Tool count updated to 43.
- **PG 18.3** — Reverted PG 18.2 TOAST workaround after upstream fix (#419). All `convert_from(convert_to(...))` instances reverted to `substring()`.
- **Workspace version**: `2026.2.13` → `2026.4.0`

### Fixed

- **3D rendering** (#538, #539) — Normalize extreme-scale models to prevent blank renders; validate render quality to prevent grey thumbnails; fix thumbnail MIME type.
- **Inference** — Disable thinking mode for Qwen3.5 generation (prevents empty responses from thinking models).
- **AI revision on non-default archives** — Single-note `reprocess_note` was missing the archive schema in the AI revision job payload, causing "Failed to fetch note" errors on non-default archives.
- **Video revision budget** — Total revision budget now computed as `Σ(per-chunk adaptive timeouts)`; deadline checked before each chunk so the loop exits cleanly rather than timing out mid-chunk.
- **TUS uploads** (#544) — Add GET handler for upload finalization and `DefaultBodyLimit` on TUS routes.
- **Migrations** — Use snake_case enum values for `job_type`; use correct singular `document_type` table name.
- **Archives** — Sync column drift in archive schemas on auto-migration; exclude identity columns from archive clone.
- **Docker** — Add NVIDIA EGL ICD for GPU rendering; add nvidia default runtime migration (#542).
- **Dependencies** — Patch security vulnerabilities in npm and Rust dependencies.
- **GLiNER OOM** — Increased default memory limit from 2GB to 4GB.

## [2026.2.13] - 2026-02-23

### Added

- **Independent sidecar CI/CD** — GLiNER and pyannote Docker images now have dedicated build-and-release workflows (`build-gliner.yaml`, `build-pyannote.yaml`) that publish to both internal and GHCR registries. Sidecar images are released independently from the main API/bundle via their own tags (`sidecar-gliner-v*`, `sidecar-pyannote-v*`), avoiding expensive ML image rebuilds on every core release.

### Changed

- **docker-compose.bundle.yml default tags** — Sidecar image tags changed from `*-main` (internal-only) to `*-latest` (available on both registries). Users setting `FORTEMI_REGISTRY=ghcr.io` no longer need to manually override `FORTEMI_GLINER_TAG` or `FORTEMI_PYANNOTE_TAG`.
- **Sidecar builds removed from main release pipeline** — `publish-release` and `publish-github` jobs in `ci-builder.yaml` no longer build GLiNER/pyannote, reducing release build time.
- **Workspace version**: `2026.2.12` → `2026.2.13`

## [2026.2.12] - 2026-02-22

### Added

- **TUS v1.0.0 Resumable Upload Protocol** (#528) — Standards-compliant [tus](https://tus.io/) resumable file uploads with Creation, Termination, and Checksum extensions. Enables reliable upload of large files over unreliable connections with automatic resume from the last successful byte. Endpoints at `/api/v1/attachments/{note_id}/tus`.
- **Atomic Per-Frame Keyframe Vision Pipeline** (#526) — Keyframe vision descriptions processed as individual `KeyframeVision` jobs instead of inline during extraction. Enables per-frame checkpointing, retry, parallel processing, and independent failure recovery. Keyframes persisted as derived attachments first, then described asynchronously.
- **Thumbnail Sprite Sheet Generation** (#525) — `ThumbnailSprite` handler generates CSS sprite sheets from video keyframes with WebVTT timestamp maps, enabling video preview scrubbing in UI clients.
- **Video Extraction Hardening** — Feature-length video support with adaptive keyframe budgets, timeout scaling, and memory-bounded frame processing.
- **3D Model Rendering as Derived Attachments** — Multi-view 3D renderings persisted as derived child attachments with individual AI descriptions per view and preview thumbnail. Ground-plane grid and off-white background for better visual clarity.
- **Speaker Diarization Pipeline** (#497) — pyannote-based speaker identification for audio and video transcripts. Runs as a GPU sidecar container (`DIARIZATION_BASE_URL`). Produces speaker-labeled VTT/SRT/TXT caption files and a speaker configuration block in note content. Speaker names editable via `SpeakerRelabel` job.
- **Speaker Diarization Foundation Types** (#497) — Core inference types and backend abstraction for diarization providers.
- **Media Optimize Handler** (#506) — Pre-generates streaming-friendly media variants during attachment upload using ffmpeg. Variant types: `faststart` (moov atom relocation), `web_compatible` (H.264+AAC remux), `audio_only` (extracted audio), `preview_720p` (downscaled preview), `web_audio` (AAC transcode), `audio_preview` (lossless→lossy). Variants stored as derived attachments and served via `?variant=` query parameter on the download endpoint.
- **Media Optimize Flag** (#506) — `media_optimize` parameter on attachment upload API and MCP `manage_attachments` tool. Defaults to true for video/audio content types.
- **Email Extraction Adapter** (#508–#512) — RFC 2822 / MIME email parsing (`.eml`, `.mbox`). Extracts message body, headers, and binary attachments as derived child attachments that trigger their own extraction jobs.
- **Spreadsheet Extraction Adapter** (#508–#512) — Excel (`.xlsx`, `.xls`) and ODS spreadsheet extraction. Converts each sheet to markdown tables.
- **Archive Extraction Adapter** (#514–#515) — ZIP, tar, and gzip archive extraction. Produces file listing with text content extraction (capped at 1000 files, 100 MB total).
- **Derived Attachment Storage** (#498, #502) — Thumbnails, transcripts (VTT, SRT, TXT), and media variants stored as child attachments linked to their source via `extracted_metadata` JSON.
- **Video Thumbnail & Audio Waveform** (#502, #503) — Auto-generated preview images persisted as derived attachments during extraction.
- **MP4 Faststart Optimization** (#503) — Automatic moov atom relocation during video extraction for progressive download.
- **Diagramming & Layout Document Types** (#516) — New document type category supporting SVG, Graphviz (DOT), Mermaid, D2, PlantUML, and layout formats.
- **HTTP Range Request Support** (#493) — Partial content download (`Range` header) for large attachment files.
- **Open3D GPU Renderer** (#492) — Replaces Three.js with Open3D for 3D model multi-view rendering. Supports EGL headless rendering on GPU.
- **Global Attachment Listing** — `GET /api/v1/attachments` endpoint for listing all attachments across notes.
- **Related Notes with LLM Summary** — `GET /api/v1/notes/{id}/related` endpoint returns related notes with AI-generated context summary.
- **Document Type Slug Validation** (#490, #491) — Accept `document_type` slug on note creation; validate `revision_mode` parameter.
- **Handler-Initiated SSE Events** — `job.queued` SSE events now emitted for downstream jobs queued by handlers (e.g., Extraction → Embedding), not just API-initiated jobs.

### Changed

- **axum 0.7→0.8 Framework Upgrade** (#524) — Major dependency upgrade: axum 0.7→0.8, tower 0.4→0.5, tower-http 0.5→0.6, tokio-tungstenite 0.24→0.28. Adapts all `Service` implementations to `call(&self)` signature change.
- **Workspace version**: `2026.2.11` → `2026.2.12` (56 commits)

### Fixed

- **KeyframeVision Jobs Silently Orphaned Without Vision Backend** (#529) — `KeyframeVisionHandler` is now always registered regardless of vision backend availability. When the vision backend is unavailable, jobs return `Retry` and stay in the queue until the backend is configured, rather than being silently orphaned with no handler to execute them. Added startup warning when vision backend is missing.
- **Keyframe DerivedFiles Lost to TempDir Drop** — Keyframe JPEG bytes now read inline before the temp directory is dropped, matching the audio extraction pattern. Previously all keyframe attachments were silently lost, breaking the entire downstream pipeline (no KeyframeVision jobs, no ThumbnailSprite content).
- **Keyframe Extraction Gated on Vision Backend** (#527) — Video keyframes now extract regardless of vision backend availability. Keyframes are valuable for thumbnails and sprite sheets even without AI descriptions.
- **Native uuidv7() for TUS Uploads** (#528) — Switched TUS upload tracking from application-generated UUIDs to PostgreSQL native `uuidv7()`; suppressed clippy `too_many_arguments` on upload handler.
- **Audio Transcript Key Normalization** (#523) — Unified `transcript_segments` key in API responses for UI consistency.
- **ETag Middleware Bypass for Downloads** (#522) — File download responses now skip ETag calculation, fixing slow responses for large attachments.
- **Video Audio Track and extracted_text** (#517–#521) — Populate `extracted_text` from transcription and persist video audio track as derived attachment.
- **GLB Adapter and Diagnostics Fixes** (#517–#521) — Multiple fixes for 3D model extraction, AI revision context, and diagnostic snapshot handling.
- **Derived Caption Deduplication** (#516) — Prevent duplicate VTT/SRT/TXT caption files; add speaker labels to diarized captions.
- **Pyannote 4.x Compatibility** — Handle `DiarizeOutput` from pyannote.audio 4.x, replace deprecated `use_auth_token` parameter, normalize audio to WAV before diarization.
- **Nginx Upload and Proxy Configuration** — Dedicated upload endpoint with `proxy_request_buffering off` for streaming; 1 GB upload limit; optimized proxy headers for large file operations.
- **AI Revision Cross-Contamination** (#494) — Prevent RAG revision from injecting unrelated note content.
- **Extraction Reliability** — Fix job deduplication, OGG format detection, and timeout handling.
- **Inline Disposition for Media** — Use inline content disposition for browser-playable media types; fix CORS headers for streaming.
- **Extraction Re-queue Logic** — Only re-queue downstream NLP jobs when extraction actually updates note content.
- **AI Description Propagation** (#492) — Persist `ai_description` from vision/3D extraction and propagate to note metadata.
- **SSE Progress Alignment** — Align progress events with documented checkpoint percentages across all handlers.
- **Clippy Lint Warnings** — Fix `nonminimal_bool`, `neg_cmp_op_on_partial_ord`, and `approx_constant` in test assertions.

### Documentation

- CPU-only deployment guide (`docs/content/cpu-only-deployment.md`)
- Job monitoring guide expanded with multi-chunk tracking, tier escalation, and SSE event emission completeness table
- Extraction pipeline design updated with all 13 extraction strategies and derived file documentation
- MediaOptimize handler documented in job monitoring guide (progress stages, variant types, download endpoint)
- KeyframeVision, KeyframeAssembly, and ThumbnailSprite handlers documented in job monitoring guide
- Media Integration Guide (`docs/content/media-integration-guide.md`) — frontend integration for streaming playback, subtitles, sprite sheets, TUS uploads, SSE events
- Full documentation sync with current code state

## [2026.2.11] - 2026-02-20

### Fixed

- **Stale Job Reaping** — Worker automatically reaps orphaned `running` jobs on startup. Jobs stuck longer than 2× the timeout threshold (600 s) are reset to `pending` (with retries remaining) or failed. Uses `FOR UPDATE SKIP LOCKED` CTE to avoid blocking concurrent workers. ([ADR-084](docs/architecture/adr/ADR-084-stale-job-reaping.md))
- **PDF Null Byte Sanitization** — `PdfTextAdapter` now strips null bytes (`\0`) from both `pdfinfo` metadata values and extracted text before database insertion, preventing PostgreSQL `22P05` encoding errors on legacy PDFs (Acrobat 3.0/4.0 era). ([ADR-085](docs/architecture/adr/ADR-085-null-byte-sanitization.md))
- **Ambiguous Column in Reap CTE** — Fully qualified `retry_count` reference in the stale-job reap query to prevent PostgreSQL ambiguity error.
- **Archive Note Counts** — `list_archive_schemas` now computes live note counts instead of returning stale cached values.

### Changed

- **Testdb `max_locks_per_transaction`** — Increased to 256 in the test database image to support parallel archive schema tests without lock exhaustion.

### Documentation

- ADR-084: Stale job reaping on worker startup
- ADR-085: Null byte sanitization in PDF extraction pipeline
- ADR index backfilled with all entries ADR-037 through ADR-085
- Operators guide: automatic stale job recovery section
- Troubleshooting: stale jobs, PDF null byte errors
- Retired stale UAT reports

## [2026.2.10] - 2026-02-19

### Highlights

This release delivers **86 commits**, **206 files changed**, **+19K/-41K lines** closing **64 issues** (#422–#485)
across three major themes: a complete **Graph Quality Overhaul** (Louvain community detection, SNN scoring,
PFNET sparsification, automated maintenance pipeline), a comprehensive **SSE Event System** (46 event types,
replay, filtering, backpressure), and a hardened **Extraction Pipeline** (GLiNER NER, tiered job architecture,
cascaded model routing, configurable document composition for embeddings).

| What Changed | Why You Care | Issues |
|--------------|--------------|--------|
| **Graph Quality Pipeline** | Automated normalize → SNN → PFNET → diagnostics in a single API call. Breaks the "seashell" pattern of noisy, unstructured graphs. | #470–#484 |
| **Louvain Community Detection** | Topically cohesive note clusters with SKOS-derived labels | #473 |
| **SNN + PFNET Graph Analysis** | Structural similarity scoring and topology-preserving edge pruning | #474, #476 |
| **SSE Event System Overhaul** | 46 event types, versioned envelope, replay, auth-scoped filtering, backpressure | #450–#465 |
| **Tiered Job Architecture** | Three-tier compute model (CPU_NER → FAST_GPU → STANDARD_GPU) with queue-based escalation | #436–#449 |
| **GLiNER NER Sidecar** | Zero-shot NER at <300ms/doc, CPU-only, enabled by default | #437 |
| **Configurable Embedding Composition** | Choose what goes into embeddings (title, content, concepts, tags) per embedding set | #485 |
| **Versioned Graph API** | v1 payload contract with community hints and server-side guardrails | #467–#469 |
| **Pause/Resume Jobs** | Global and per-archive job processing control, persisted across restarts | #466 |
| **Multi-Provider Inference** | Provider-qualified model slugs with discovery endpoint | #431 |
| **12 New ADRs** | Architecture decisions documented for graph, embeddings, jobs, inference, and branding | ADR-072–ADR-083 |

### Added

- **Graph Quality Maintenance Pipeline** (#482) — Automated `normalize → SNN → PFNET → diagnostics snapshot` pipeline triggered via `POST /api/v1/graph/maintenance`. Brings graph topology to a consistent, analytically useful state in a single operation.

- **Louvain Community Detection** (#473) — Partition the knowledge graph into topically cohesive communities using the Louvain algorithm. Community labels are derived from SKOS concept terms for human-readable groupings.

- **SNN Similarity Scoring** (#474) — Shared Nearest Neighbor (SNN) scoring for structural graph analysis. Identifies strongly connected note clusters based on neighborhood overlap rather than raw embedding distance.

- **PFNET Sparsification** (#476) — Pathfinder Network (PFNET) algorithm for topology-preserving edge pruning. Removes redundant edges while retaining the shortest-path skeleton of the knowledge graph.

- **MRL 64-dim Coarse Community Detection** (#477) — Fast community detection using 64-dimensional Matryoshka Representation Learning embeddings. Provides coarse-grained topic groupings at significantly lower compute cost than full-dimension clustering.

- **Edge Community Filter and Structural Collection Edges** (#480) — Filter graph edges by community membership (intra-community or inter-community). Structural edges from collection membership are included in graph payloads for richer topology.

- **Embedding Quality Diagnostics with Snapshot Comparison** (#483, #484) — Capture point-in-time embedding quality metrics (coverage, dimension statistics, cluster cohesion) and compare against prior snapshots to detect quality drift over time.

- **Graph Maintenance API Endpoint** (#482) — `POST /api/v1/graph/maintenance` triggers the full maintenance pipeline. Returns a structured report with per-step outcomes and timing.

- **7 New Graph API Endpoints** — New endpoints for graph maintenance, diagnostics, community inspection, SNN scoring, PFNET sparsification, coarse community detection, and edge community filtering.

- **2 New MCP Core Tools** — `trigger_graph_maintenance` and `coarse_community_detection` added to the core tool surface (37 core tools total).

- **20 Graph Algorithm Unit Tests** — Unit test coverage for normalization, SNN, Louvain, and PFNET implementations.

- **Pause/Resume Job Processing** (#466) — Global and per-archive pause/resume control for the job worker. State persisted in `system_config` table across container restarts. Endpoints: `GET /api/v1/jobs/status`, `POST /api/v1/jobs/pause`, `POST /api/v1/jobs/resume`, `POST /api/v1/jobs/pause/{archive}`, `POST /api/v1/jobs/resume/{archive}`.

- **Tiered Job Architecture** — Three-tier compute model: CPU_NER (tier 0, GLiNER), FAST_GPU (tier 1, qwen3:8b), STANDARD_GPU (tier 2, gpt-oss:20b). Queue-based tier escalation replaces inline model fallback — each job runs exactly one model, failures enqueue at the next tier.

- **GLiNER NER Sidecar** (#437) — Zero-shot named entity recognition via GLiNER (0.5B BERT, CPU-only, <300ms/doc). Runs as a Docker sidecar (`http://gliner:8090`). Enabled by default in Docker bundle; set `GLINER_BASE_URL=` to disable.

- **Fast-First Chunked Extraction** (#439) — Small model (qwen3:8b) handles concept tagging, reference extraction, and title generation with automatic document chunking. Large documents split into context-window-sized chunks and processed in parallel.

- **Related Concept Inference** (#435) — New pipeline step infers `skos:related` relationships between extracted concepts using LLM analysis.

- **Reference Extraction** — Bibliographic reference and entity extraction pipeline step with provenance metadata.

- **Metadata Extraction & Document Type Inference** (#430) — AI-extracted structured metadata (authors, year, venue, DOI) and automatic document type classification from filename/MIME/content.

- **SSE Event System Overhaul** (#451-#465) — Versioned envelope schema, memory-scoped auth routing, server-side type/entity filtering, `Last-Event-ID` replay, backpressure with event coalescing, health metrics, and expanded catalog to 46 event types covering notes, attachments, collections, archives, jobs, and system events.

- **Multi-Provider Inference Routing** (#431) — Provider-qualified model slugs (`ollama:qwen3:8b`, `openai:gpt-4o`) with model discovery endpoint and per-operation model selection.

- **SKOS Concept Scheme Management** — `manage_concepts` MCP tool extended with scheme CRUD operations.

- **Constrained JSON Decoding** — Structured JSON output for extraction jobs using Ollama's constrained generation.

- **SKOS Concepts in NoteFull** — API responses include SKOS concept tags on note detail endpoints.

- **Hierarchical SKOS Auto-Tagging** (#425) — Concept tagging uses hierarchical SKOS broader/narrower relationships for richer taxonomy.

- **AsyncAPI 3.0 Spec** — Runtime-generated AsyncAPI 3.0 specification for the SSE event catalog at `/api/v1/asyncapi`.

- **Configurable Embedding Document Composition** (#485) — Choose which fields compose embedding text (title, content, concepts, tags) per embedding set. Stored as `DocumentComposition` model with migration. MCP `manage_embeddings` tool extended with `document_composition` action.

- **Auto Re-embed on Composition Change** (#485) — Changing an embedding set's composition config automatically triggers re-embedding of all affected notes.

- **Versioned Graph API Payload Contract** (#467, #468, #469) — v1 versioned response format for all graph endpoints with community hints, neighborhood explainability, and server-side guardrails with tuning defaults.

- **Automatic Graph Maintenance After Embedding** — Graph maintenance pipeline auto-triggers after note ingest completes, keeping graph topology fresh without manual intervention.

- **RNG Linking Strategy** (#478) — Relative Neighborhood Graph for local edge sparsification, complementing PFNET for different graph density regimes.

- **Parallel Subtask Execution** (#441) — Extraction pipeline subtasks execute in parallel where dependencies allow, improving throughput on multi-core systems.

### Changed

- **Embedding enrichment instruction prefix** (#472) — Embeddings generated for graph use now include a `clustering:` instruction prefix, improving cluster cohesion in community detection.

- **Embedding content separated from record metadata** (#479) — Embedding payloads no longer bundle record metadata fields. Content and metadata are stored and retrieved separately, reducing payload size and eliminating cross-contamination during similarity scoring.

- **TF-IDF concept filtering excludes high-frequency concepts** (#475) — Concepts appearing in a large proportion of notes are treated as "stopword" concepts and excluded from graph edge weighting, reducing noise in dense graphs.

- **Edge weight normalization with configurable gamma** (#470) — Graph edge weights are normalized using a configurable gamma parameter, making weight distributions comparable across archives of different sizes.

- **GraphConfig extended with 10+ new tuning parameters** — New parameters cover SNN neighborhood size, PFNET `q` and `r` values, Louvain resolution, MRL dimension selection, gamma normalization, and community filter mode.

- **MCP core tools** expanded from 27 to 37: added `trigger_graph_maintenance`, `coarse_community_detection`, and 8 additional graph/observability tools.

- **Default concept target** lowered from 15 to 5 per note (`EXTRACTION_TARGET_CONCEPTS`).
- **Pipeline reorder** (#424) — Embedding now runs after concept tagging, using enriched content for better semantic search.
- **GLiNER extracted to sidecar** — Removed from bundle image, runs as independent container for simpler upgrades and resource isolation.
- **Inference endpoint** — Switched from `/api/generate` to `/api/chat` for Ollama generation.
- **Job handlers normalized** — MetadataExtraction, TitleGeneration, and RelatedConceptInference handlers now use queue-based tier escalation (matching ConceptTagging and ReferenceExtraction pattern).
- **Workspace version**: `2026.2.9` → `2026.2.10` (86 commits)

### Deprecated

- **Mutual k-NN filter** (#471) — Deferred as a no-op. The `create_reciprocal` step already enforces bidirectional edges, making a separate mutual k-NN filter redundant. The filter remains in the codebase but is not applied during graph construction.

### Fixed

- LLM returning object instead of array in JSON parsing for extraction jobs.
- SKOS breadth limit only counts promoted concepts toward the limit.
- SKOS breadth limit raised from 50 to 200 children per concept.
- WebSocket endpoint routing at `/api/v1/ws` (#423).
- Multi-memory schema context in extraction pipeline (#426).
- MCP StreamableHTTP transport JSON responses (#422).
- Default concept scheme seeding in new archives.
- Chunked extraction resilience to partial failures.
- Prevent 20B model escalation when GLiNER produces enough concepts.
- Three graph bugs causing stuck jobs and empty graph output (#485).
- Concept labels removed from default embedding text to reduce noise in similarity scoring (#485).
- Tiered job escalation: phase-2 and phase-3 jobs no longer queue prematurely on tier escalation (#444, #445).
- Escalation methods now use `queue_deduplicated()` instead of `queue()` (#446).
- Job `warmup()` timeout added to prevent stalling the drain loop (#447).
- Tier-0 NER skips DB round-trip when GLiNER backend is unavailable (#448).
- Clippy warnings resolved for Rust 1.92 compatibility.

### Documentation

- **Comprehensive documentation overhaul** — Rewrote and consolidated graph quality pipeline docs, extraction pipeline docs, and architecture guides.
- **12 new ADRs** (ADR-072 through ADR-083): inference provider abstraction, graph quality pipeline, Louvain community detection, PFNET sparsification, MRL coarse community detection, embedding content separation, SNN sparse graph guard, global job deduplication, auto graph maintenance, document composition, queue-based tier escalation, brand naming.
- **SSE event catalog and migration guide** rewritten (#461).
- **Tagging and inference docs** updated to clarify automatic vs manual tagging.
- **fortemi-docs shard** rebuilt from current sources.
- **CLAUDE.md accuracy pass** — Updated MCP core tool list to 37 tools, full tool count to 202, test isolation guidance to recommend UUIDs.
- **README.md accuracy pass** — Updated full tool count from 187 to 202.

### Issues Resolved

**64 issues closed** (#422–#485):

- **Epics**: #436 (RLM Extraction Pipeline), #450 (SSE Multi-Client Reactive State), #481 (Graph Quality Overhaul)
- **Graph Quality**: #467–#470, #471, #472, #473, #474, #475, #476, #477, #478, #479, #480, #482, #483, #484
- **SSE Events**: #451–#465
- **Extraction Pipeline**: #437, #438, #439, #440, #441, #442
- **Tiered Jobs**: #443–#449, #466
- **Embeddings**: #485
- **Multi-Provider Inference**: #431
- **SKOS/Tagging**: #425, #430, #435
- **Fixes**: #422, #423, #424, #426, #428, #429

## [2026.2.9] - 2026-02-16

### Highlights

This is the largest release since the project's inception — **290 commits**, **756 files changed**,
**+103,000 / -154,000 lines** across every layer of the stack. The headline feature is **Multi-Memory
Architecture**: fully isolated knowledge bases backed by PostgreSQL schema-per-memory isolation,
with zero-drift cloning, per-request routing, session-scoped MCP memory selection, federated
cross-memory search, and memory-scoped backup/restore.

Alongside multi-memory, this release resolves **100+ issues** discovered during comprehensive UAT
(530+ MCP test cases, 96.3% pass rate), upgrades PostgreSQL 16 → 18, enables SCRAM-SHA-256 auth,
ships native uuidv7() defaults, adds agent-friendly MCP tool surface (27 core tools with
discriminated-union pattern), hardens security with resource limits and SQL injection fixes,
rewrites the database restore pipeline, adds comprehensive content extraction framework,
ships multimodal capabilities (vision, audio, video, 3D models), and includes a built-in
243-note documentation archive loaded on first boot.

| What Changed | Why You Care | Learn More |
|--------------|--------------|------------|
| **Multi-Memory Architecture** | Create, switch, and isolate independent knowledge bases per PostgreSQL schema | [User Guide](docs/content/multi-memory.md) · [Design](docs/architecture/multi-memory-design.md) · [ADR-068](docs/adr/ADR-068-archive-isolation-routing.md) |
| **PostgreSQL 18 + SCRAM-SHA-256** | Major database upgrade with enhanced password authentication security | [ADR-096](docs/adr/ADR-096-scram-sha256-auth.md) |
| **MCP Agent-Friendly Tools** | 23-tool "core" mode with discriminated-union pattern (capture_knowledge, search, record_provenance, manage_tags, manage_collection, manage_concepts) | [MCP Guide](docs/content/mcp.md) · [ADR-095](docs/adr/ADR-095-mcp-tool-surface.md) |
| **X-Fortemi-Memory Header** | Per-request memory routing with 3-step fallback (header → default cache → public) | [Architecture](docs/content/architecture.md) |
| **MCP Session Memory** | `select_memory` / `get_active_memory` tools bind a memory to an AI agent session | [MCP Guide](docs/content/mcp.md) · [Agent Guide](docs/content/multi-memory-agent-guide.md) |
| **Federated Search** | Search across multiple memories in a single query | [Search Guide](docs/content/search-guide.md) |
| **Per-Archive Search** | Enable semantic and FTS search in non-default archives with schema-pinned connection pools | [Search Guide](docs/content/search-guide.md) |
| **Memory-Scoped Backup/Restore** | Per-memory `pg_dump --schema` and `DROP SCHEMA CASCADE` restore | [Backup Guide](docs/content/backup.md) · [Operations](docs/content/operations.md) |
| **Content Extraction Pipeline** | Document type registry (131 types), smart chunking, PDF/code/media adapters | [Document Types](docs/content/document-types-guide.md) · [Extraction Design](docs/content/extraction-pipeline-design.md) |
| **Video Multimodal Extraction** | Scene-detection keyframe extraction + audio-visual alignment + temporal context | [Video Guide](docs/content/video-guide.md) |
| **3D Model Understanding** | Multi-view rendering extraction via Three.js + vision model description | [3D Models Guide](docs/content/3d-models-guide.md) |
| **Auth Middleware & OAuth Scopes** | Centralized scope enforcement, configurable token lifetimes, API key support | [Authentication](docs/content/authentication.md) · [ADR-071](docs/architecture/ADR-071-auth-middleware.md) |
| **MCP File-Based I/O** | Replaced base64 binary tools with HTTP API upload/download for remote agents | [MCP Guide](docs/content/mcp.md) · [File Attachments](docs/content/file-attachments.md) |
| **Database Restore Rewrite** | Thread-safe psql pipe, extension-owned object exclusion, FTS index rebuild | [Backup Guide](docs/content/backup.md) |
| **Security Hardening** | SQL injection fixes, resource limits, input validation, wildcard injection prevention | [Security](docs/content/security.md) |
| **Multipart Shard Upload** | Upload knowledge shards via `multipart/form-data` — no base64 overhead, supports large shards | [Backup Guide](docs/content/backup.md) |
| **Built-in Documentation Archive** | 243-note `fortemi-docs` knowledge base automatically loaded on first boot | [Getting Started](docs/content/getting-started.md) |
| **Adaptive Tag-Boosted Linking** | Two-phase linking pipeline: tag-overlap candidates boosted before semantic scoring | [Knowledge Graph](docs/content/knowledge-graph-guide.md) |
| **Event-Driven Job Worker** | PostgreSQL NOTIFY/LISTEN wake pattern with concurrent job processing | [Configuration](docs/content/configuration.md) |
| **PG 18.2 TOAST Workaround** | Automatic workaround for PostgreSQL 18.2 substring/left() UTF-8 bug (#19406) | [Troubleshooting](docs/content/troubleshooting.md) |

### Added

- **Multipart Shard Upload** — `POST /api/v1/backup/knowledge-shard/upload` accepts `multipart/form-data` file uploads, eliminating base64 encoding overhead and ARG_MAX limits for large shards. JSON endpoint preserved for backward compatibility.

- **Built-in Documentation Archive** (#411) — On first boot, the Docker bundle automatically imports a 243-note `fortemi-docs` knowledge base containing all user guides, architecture docs, research papers, ADRs, and SDLC artifacts. Idempotent via flag file at `$PGDATA/.fortemi-docs-seeded`.

- **Adaptive Tag-Boosted Linking** (#420) — Two-phase auto-linking pipeline: Phase 1 discovers tag-overlap candidates and boosts their similarity scores; Phase 2 applies standard embedding-based linking. Produces denser, more meaningful knowledge graphs.

- **Event-Driven Job Worker** — PostgreSQL `NOTIFY`/`LISTEN` wake pattern replaces polling for immediate job pickup. Configurable concurrent processing via `JOB_MAX_CONCURRENT` (default: 4) with drain-loop shutdown.

- **MCP Core Tools Expanded** — Added `manage_archives`, `manage_encryption`, `manage_backups`, and `manage_embeddings` to the 23-tool core surface (now 27 core tools).

- **Vision and Audio Enabled by Default** — `OLLAMA_VISION_MODEL` and `WHISPER_BASE_URL` now configured by default in Docker bundle for out-of-box multimodal extraction.

- **Capacity Planning** — `MAX_MEMORIES` scales with hardware: 10 (8GB), 50 (16GB), 200 (32GB), 500 (64GB+). Documentation updated with sizing guidance.

- **Per-Archive Search** — Enable search in non-default archives
  - Per-schema connection pools with `search_path` pinned per archive
  - Cached `HybridSearchEngine` instances per schema
  - Removes the 400 guard for non-default archives
  - Enables semantic and FTS search in all memory archives

- **HNSW Algorithm 4 Graph Topology** (#386) — Graph topology statistics using HNSW Algorithm 4 for efficient neighbor traversal

- **Light Revision + Softer Licensing** — AI revision defaults to light mode with improved licensing messaging

- **Live Health Probe** — `/health/live` readiness probe with dependency checks for all critical services

- **Move Collection with Cycle Detection** — Move collections in hierarchy with circular reference prevention

- **PKE Keyset REST API** — Full REST API endpoints for PKE keyset management

- **Ad-hoc Image Description API** — `POST /api/v1/vision/describe` + MCP `describe_image` tool

- **Auto-Generated OpenAPI Spec** — utoipa replaces static OpenAPI spec with auto-generation from code annotations

- **EXIF Metadata Extraction** (#278) — Automatic EXIF metadata extraction on image upload

- **Note-Level Provenance** (#262) — Notes can have location + time provenance for spatial-temporal context

- **Provenance Creation MCP Tools** (#261) — MCP tools for recording W3C PROV provenance

#### Multi-Memory Architecture (#170 Epic, #171–#181)

The flagship feature of this release. Each "memory" is a fully isolated PostgreSQL schema containing
all per-memory tables (notes, tags, collections, links, embeddings, SKOS concepts, files, templates,
etc.) while sharing infrastructure tables (auth, jobs, migrations) in the public schema.

- **Zero-drift schema cloning** (#171) — `CREATE TABLE ... (LIKE public.table INCLUDING ALL)` with
  deny-list approach. New migrations automatically included without code changes. FK discovery from
  `information_schema` with proper schema-qualification.
- **Text search config cloning** (#172) — Custom FTS configurations (e.g., `matric_english`) cloned
  into each memory schema via `pg_ts_config` catalog queries.
- **Per-request memory selection** (#173) — `X-Fortemi-Memory` header on every API request. Middleware
  validates memory exists (404), resolves schema, injects `ArchiveContext`. 3-step fallback:
  header → `DefaultArchiveCache` (60s TTL) → public schema.
- **All 91 API handlers routed** — Every handler uses `SchemaContext` with `SET LOCAL search_path`
  per transaction. `_tx` method pattern on all repositories for transaction-scoped isolation.
- **MCP session memory selection** (#174) — `select_memory` and `get_active_memory` tools. Session
  state tracked per transport. All MCP API calls automatically include `X-Fortemi-Memory` header.
- **Memory-scoped backup** (#175) — `GET /api/v1/backup/memory/:name` using `pg_dump --schema`.
- **Memory-scoped restore** (#176) — `DROP SCHEMA IF EXISTS CASCADE` + `pg_restore`. Clean and atomic
  because memories are self-contained schemas.
- **Cross-memory federated search** (#177) — `POST /api/v1/search/federated` with dynamic UNION ALL
  across specified schemas. Results annotated with `memory_name`.
- **Memory clone endpoint** (#178) — `POST /api/v1/memories/:name/clone` with FK-ordered
  `INSERT...SELECT` via recursive CTE. Handles generated columns. No superuser required.
- **Memory API naming** (#179) — `/api/v1/memories/*` routes with `/api/v1/archives/*` backward
  compatibility. MCP tools use "memory" terminology.
- **Schema drift detection test** (#180) — CI-time integration test comparing archive table/column
  structure against public schema.
- **Default archive seed migration** (#158) — Fresh deployments now seed a default archive pointing
  to the public schema.
- **Archive schema version tracking** — `schema_version` column on `archive_registry` for
  auto-sync detection.

#### Video Multimodal Extraction

Enhanced video processing via attachment pipeline:
- Scene-detection keyframe extraction using ffmpeg (`select='gt(scene,0.3)'`)
- Frame-to-frame temporal context: sliding window of 3 previous descriptions in vision prompts
- Audio-visual alignment: transcript segments matched to frame timestamps (+/- 5s window)
- `KeyframeStrategy` enum: `Interval`, `SceneDetection`, `Hybrid` modes
- `VideoMultimodalAdapter` wired into extraction pipeline (requires ffmpeg + vision/whisper)
- MCP `process_video` guidance tool directs agents to attachment upload workflow
- MCP documentation topic (`get_documentation({ topic: "video" })`)
- `get_system_info` reports video extraction status (`extraction.video`)
- UAT Phase 2F with 10 test cases (4 always-execute, 6 conditional on ffmpeg)
- All video processing goes through attachment pipeline — no ad-hoc base64 API

#### 3D Model Understanding

Multi-view rendering extraction via attachment pipeline:
- `Glb3DModelAdapter` with Three.js headless multi-view rendering + vision model description
- `ExtractionStrategy::Glb3DModel` variant routes all `model/*` MIME types
- Lightweight Node.js renderer using Three.js + headless-gl (replaces heavyweight Blender)
- Configurable view count (default 6, min 3, max 15) from multiple camera angles
- Composite synthesis: individual view descriptions combined into holistic summary
- MCP `process_3d_model` guidance tool directs agents to attachment upload workflow
- MCP documentation topic (`get_documentation({ topic: "3d-models" })`)
- `get_system_info` reports 3D model extraction status (`extraction.3d_model`)
- Bundled Three.js renderer at `RENDERER_URL` (default: localhost:8080) + vision backend
- UAT Phase 2G with 10 test cases (5 always-execute, 5 conditional on renderer + vision)
- All 3D model processing goes through attachment pipeline — no ad-hoc base64 API

#### Audio Transcription

Ad-hoc audio transcription via Whisper-compatible backend:
- Wires existing `TranscriptionBackend` trait + `WhisperBackend` into API server
- `POST /api/v1/audio/transcribe` API endpoint (base64 audio, optional mime_type and language)
- MCP `transcribe_audio` tool for agent access
- `AudioTranscribeAdapter` registered in extraction pipeline for automatic attachment processing
- Configurable via `WHISPER_BASE_URL` and `WHISPER_MODEL` env vars
- Returns transcription text, timestamped segments, detected language, duration, model, and audio size
- 503 Service Unavailable when transcription backend not configured
- Health check integration via `get_system_info` (`extraction.audio.enabled`)
- Supports WAV, MP3, OGG, FLAC, AAC, WebM formats
- MCP documentation topic (`get_documentation({ topic: "audio" })`)
- Bundled with GPU Whisper by default in Docker bundle

#### Vision (Image Description)

Ad-hoc image description via Ollama vision LLM:
- `VisionBackend` trait + `OllamaVisionBackend` in `matric-inference` crate
- `POST /api/v1/vision/describe` API endpoint (base64 image, optional mime_type and prompt)
- MCP `describe_image` tool for agent access
- Configurable via `OLLAMA_VISION_MODEL` env var (e.g., `qwen3-vl:8b`, `llava`)
- Returns AI-generated description, model name, and decoded image size
- 503 Service Unavailable when vision model not configured
- Health check integration via `get_system_info` (`extraction.vision.available`)
- UAT Phase 2D with 8 test cases

#### Content Extraction Pipeline (#87–#99, #101, #102)

- Complete content extraction framework with pluggable adapters
- **Document Type Registry** — 131 pre-configured types across 19 categories
- Auto-detection from filename patterns, extensions, and content analysis
- Category-specific chunking strategies (semantic, syntactic, per_section, fixed)
- REST API and MCP tools for document type management
- See: [Document Types Guide](docs/content/document-types-guide.md), [Extraction Design](docs/content/extraction-pipeline-design.md)

#### Authentication & Security (#103, #111, #112, #114, #115, #118, #119)

- **Auth middleware** — Centralized Bearer token validation with `REQUIRE_AUTH` toggle
- **OAuth2 scope enforcement** — Centralized scope checks for all mutation endpoints
- **Configurable OAuth token lifetimes** — `ACCESS_TOKEN_TTL` and `REFRESH_TOKEN_TTL` env vars
- **API key system** — `POST /api/v1/api-keys` for programmatic access
- **PKE HTTP API** — Encryption tools accessible via REST (not just CLI binary)
- See: [Authentication Guide](docs/content/authentication.md), [ADR-071](docs/architecture/ADR-071-auth-middleware.md)

#### Archive Isolation Pipeline (#86, #107–#110, #113)

- Archive creation with full schema cloning
- Archive metadata (stats, version tracking)
- PKE keyset registry per archive
- Archive-scoped operations

#### MCP Server Improvements

- **Agent-friendly tool surface** (#365) — 23-tool "core" mode with discriminated-union pattern
  (capture_knowledge, search, record_provenance, manage_tags, manage_collection, manage_concepts).
  Set `MCP_TOOL_MODE=full` for all 187 tools.
- **File-based I/O pattern** — Replaced base64 binary tools with HTTP API upload/download.
  MCP tools now guide agents to use `POST /api/v1/attachments` multipart upload.
- **Tool definition extraction** — `tools.js` extracted from `index.js` for maintainability
- **Automated JSON Schema validation** — All 100+ MCP tool schemas validated against draft 2020-12
  on startup. One broken schema no longer blocks all tools.
- **MCP OAuth auto-registration** — Bundle entrypoint auto-registers OAuth client credentials
  on first startup. Credentials persisted at `$PGDATA/.fortemi-mcp-credentials`.
- **10+ tool descriptions updated** with memory scoping context and search limitation warnings
- **Session memory sync** — MCP session state sync when setting default archive (Issue #316)
- See: [MCP Guide](docs/content/mcp.md), [MCP Deployment](docs/content/mcp-deployment.md)

#### Eventing & Streaming Infrastructure

- Server-Sent Events (SSE) for real-time note change notifications
- WebSocket support for bidirectional streaming
- Webhook system for external integrations
- See: [Real-time Events](docs/content/real-time-events.md)

#### Documentation (10 files, +851/-216 lines)

- **NEW: Multi-Memory Agent Guide** — 15KB purpose-built guide for AI agents with decision matrix,
  5 segmentation strategies, tradeoffs table, and common mistakes.
  See: [Agent Guide](docs/content/multi-memory-agent-guide.md)
- **ADR-068 rewritten** — Full implementation status with all 91 handlers documented
- **Architecture docs updated** — Routing flow, transaction patterns, SchemaContext
- **Operations guide expanded** — Multi-memory monitoring, per-memory backup, troubleshooting
- **Backup guide expanded** — Per-memory backup procedures and restore caveats
- **MCP tool table expanded** — 8 → 12 memory management tools documented
- **CLAUDE.md updated** — Multi-memory section, MAX_MEMORIES config
- **Consolidated MCP docs** — Fixed public URLs, added OpenAPI CI export
- **UAT suite rewrite** — Rewrote UAT suite for 23-tool core surface

### Fixed

- **PG 18.2 TOAST UTF-8 bug** (#418) — Workaround for PostgreSQL bug #19406 where `substring()`/`left()` fail on TOAST-compressed text with multi-byte UTF-8 characters. Applied `left(convert_from(content::bytea, 'UTF8'), N)` pattern across 18 instances in 5 files. Revert tracked in #419 (after PG 18.3+).

- **Backup multi-memory headers** (#421) — All backup and restore handlers now properly respect the `X-Fortemi-Memory` header for memory-scoped operations, including knowledge-shard export and full backup endpoints.

- **Schema-qualified FTS configs** (#412) — Text search configurations now use schema-qualified names in all queries, fixing FTS failures in non-default memory archives.

- **Archive AI pipeline** — AI pipeline jobs (embedding, linking, title generation, concept tagging) now execute correctly for notes in non-default memory archives.

- **Orphaned job cleanup** — Archive deletion now cleans up orphaned jobs and FTS configurations, preventing stale job references.

- **MCP parameter validation** (#398) — Validate required params before search URLSearchParams serialization (prevents MCP crash on missing required search params)
- **Template tag merge** — Template instantiation now merges tags instead of override, preserving existing tags
- **Whisper transcription bundled** — Enable Whisper transcription by default with GPU in Docker bundle
- **MPEG-2/2.5 MP3 detection** — Detect MPEG-2/2.5 MP3 files for audio transcription (broader MP3 format support)
- **Attachment blob refcount** — Preserve shared blobs on sibling deletion (blob refcount safety)
- **Link similarity calibration** — Calibrate similarity thresholds by content type for better auto-linking accuracy
- **EXIF extraction gaps** — Resolve GPS, camera, and datetime extraction gaps (improved EXIF field coverage)
- **Temporal search null safety** — Resolve temporal search inconsistencies with null provenance
- **Content type validation** (#253) — Validate actual content type via magic bytes (security: prevent fake content type uploads)
- **Configurable upload size** (#257) — Make upload size limit configurable via `MATRIC_MAX_BODY_SIZE_BYTES` env var
- **Search cache invalidation** (#247) — Invalidate search cache on note delete/purge/restore (cache consistency)
- **Empty content support** — Accept empty content in create_note and bulk_create_notes (allow content-free notes for attachment-only)
- **Job deduplication** — Deduplicate against running jobs, not just pending (prevent duplicate job execution)
- **MCP numeric arguments** — Coerce numeric tool arguments to numbers before API calls (MCP parameter type safety)
- **MCP non-JSON responses** — Handle non-JSON responses in apiRequest (graceful error handling)
- **Binary media validation** — Enforce magic byte detection for binary media types (security: binary file validation)
- **Vision Ollama URL in Docker** — `OllamaVisionBackend` now reads `OLLAMA_BASE` env var first (matching embedding backend), fixing 500 errors in Docker containers where only `OLLAMA_BASE` is set

#### Database Restore Pipeline (Complete Rewrite)

The restore system was rewritten for correctness and robustness:

- **Thread-safe psql pipe** (#166) — `tokio::task::spawn_blocking` to prevent pipe deadlocks
  with large dumps
- **Extension-owned object exclusion** — DROP script queries `pg_depend` with `deptype = 'e'`
  to skip PostGIS-owned objects like `spatial_ref_sys`
- **Comprehensive object cleanup** — DROP tables, enum types, functions, text search configs,
  dictionaries, views, and sequences before restore
- **FTS index rebuild** — REINDEX + ANALYZE after restore to rebuild search indexes (#166)
- See: [Backup Guide](docs/content/backup.md)

#### UAT Wave 1: 17 Issues (#132–#151)

- **SKOS search fixes** (#132, #133, #134, #149) — `autocomplete_concepts` and `search_concepts`
  now work with custom schemes; `get_concept_full` returns complete data
- **Auth scope fixes** (#135, #138, #139, #140) — MCP tools for backup, archive, location search,
  and embedding config no longer return 403
- **Attachment upload** (#137, #150, #153, #154, #155) — File storage diagnostics, volume mount
  validation, HTTP API upload guidance for remote agents
- **MCP response fixes** (#141, #142) — `add_skos_collection_member` JSON parsing,
  `update_concept` null return
- **PKE address format** (#143) — PEM-stored keys now correctly converted to raw 32-byte binary
- **Time search validation** (#144–#148) — ISO 8601 timestamps with colons accepted; invalid
  coordinates rejected with 400
- **Job worker isolation** (#151) — Workers only claim jobs they have handlers for

#### UAT Wave 2: 18 Issues (#152–#169)

- **Error message sanitization** (#152, #163) — Raw SQL constraint names replaced with
  user-friendly messages
- **Attachment file I/O** (#153, #154, #155, #157) — Complete HTTP API workflow documented
  for remote MCP agents
- **MCP test tool names** (#156) — Attachment test references corrected
- **Default archive on fresh deploy** (#158) — `list_archives()` no longer returns empty
- **Archive note routing** (#159) — Notes now land in the active archive, not always public
- **SKOS relation cleanup** (#160) — `remove_related` cleans up inverse relations
- **SKOS export all schemes** (#161) — Export without scheme_id now exports all schemes
- **PKE remote access** (#162) — PKE tools work via API, not just local filesystem
- **Job reprocessing** (#164) — `reprocess_note` respects `steps` parameter
- **SKOS cascade delete** (#165) — `delete_concept_scheme(force=true)` cascade-deletes concepts
- **Archive schema completeness** (#169) — `note_original` table included in schema cloning

#### CI/CD & Build Fixes

- **Migration timestamp deduplication** — Duplicate prefixes cause `_sqlx_migrations_pkey` violations
- **CONCURRENTLY removed from migrations** — sqlx wraps migrations in transactions
- **COMMENT ON EXTENSION removed** — Requires superuser; non-owner can't comment
- **Env var race conditions eliminated** — Constructor injection replaces `std::env::set_var` in tests
- **Auto-migrate on startup** — `sqlx::migrate!()` runs on API startup from `main.rs`
- **Stale container cleanup** — CI kills containers by port before starting new ones

#### Refactoring

- **Centralized constants** (#60) — Magic numbers moved to `defaults.rs`
- **Algorithm config** (#61, #62) — Runtime-overridable algorithm parameters
- **Hardcoded chunking eliminated** — Chunking config now driven by document type registry

### Security

- **SQL injection prevention** (#215, #216, #217) — Critical SQL injection fixes across multiple endpoints
- **Public schema protection** (#244) — Prevent DROP SCHEMA public CASCADE in archive delete and restore (critical: prevent accidental public schema deletion)
- **Resource limits** (#218, #189) — Rate limiting, input size validation, connection pool limits
- **Input validation** (#218) — Comprehensive input validation across all endpoints
- **Wildcard injection prevention** (#216) — Prevent wildcard injection in pattern matching

### Changed

- **Workspace version**: `2026.2.7` → `2026.2.9` (290 commits)
- **PostgreSQL**: 16 → 18 (#396)
- **Authentication**: SCRAM-SHA-256 password authentication enabled (#397)
- **UUID generation**: Native uuidv7() function for UUID generation (#397)
- **MCP tool surface**: ~95 → 27 core tools (discriminated-union) / 187 full tools (#365)
- **Migration count**: 57 → 59+ migration files
- **API handler count**: 91 handlers, all schema-routed
- **Test infrastructure**: Two UAT passes (530+ MCP test cases, 96.3% pass rate)
- **UAT test cases**: 530+ MCP tests across multiple passes
- **Issues resolved**: 100+ issues since v2026.2.7

### Database Migrations

| Migration | Purpose |
|-----------|---------|
| `20260208000002_seed_default_archive.sql` | Seed default archive for fresh deployments |
| `20260208100000_archive_schema_version.sql` | Add schema_version tracking to archive_registry |
| PostgreSQL 18 upgrade | Major database engine upgrade |
| SCRAM-SHA-256 auth | Enhanced password authentication security |
| Native uuidv7() | Time-ordered UUID generation |

Plus significant refactoring of 28 existing migrations (removed CONCURRENTLY, fixed timestamps,
separated schema DDL from seed data).

### Breaking Changes

None. Full backward compatibility maintained:
- `/api/v1/archives/*` routes continue to work alongside new `/api/v1/memories/*`
- Default behavior (no `X-Fortemi-Memory` header) routes to public schema as before
- Existing MCP tool names preserved; new tools added with "memory" terminology

### Upgrade Notes

1. **Database migrations run automatically** on startup via `sqlx::migrate!()`
2. **PostgreSQL 18 upgrade** — Review upgrade notes in [ADR-096](docs/adr/ADR-096-postgresql-18.md)
3. **SCRAM-SHA-256 auth** — Existing passwords automatically upgraded on next login
4. **Fresh deployments** now seed a default archive — `list_archives()` returns the public schema
5. **MCP clients** should update tool descriptions — memory-scoping context added to 10+ tools
6. **Backup scripts** — If using custom backup scripts, consider switching to per-memory backup
   (`GET /api/v1/backup/memory/:name`) for targeted exports
7. **Docker bundle** — MCP OAuth credentials now auto-registered on first startup; manual
   registration no longer required
8. **Whisper transcription** — Now bundled by default with GPU in Docker bundle
9. **Shard import** — New `POST /api/v1/backup/knowledge-shard/upload` multipart endpoint available;
   existing JSON base64 endpoint remains for backward compatibility
10. **First-boot documentation** — Fresh Docker bundle deployments automatically load the
    `fortemi-docs` archive (243 notes of product documentation)

### Issues Resolved

**100+ issues closed** in this release:

- **Epic**: #170 (Multi-Memory Schema Isolation)
- **Multi-Memory**: #158, #159, #169, #171–#181
- **Auth & Security**: #135, #138, #139, #140, #152, #163, #215, #216, #217, #218, #244
- **MCP Server**: #134, #137, #141, #142, #149, #153, #174, #316, #365, #398
- **Backup & Restore**: #136, #166, #167, #168, #175, #176
- **Search**: #132, #133, #144–#148, #177
- **SKOS**: #160, #161, #165
- **Attachments**: #150, #154, #155, #157, #247, #253, #257
- **CI/Testing**: #151, #156, #319
- **PKE**: #143, #162
- **Jobs**: #164
- **Documentation**: #181
- **Database**: #396, #397
- **Extraction**: #278, #386
- **Provenance**: #261, #262
- **Linking**: #420
- **Seed**: #411
- **PG Compat**: #418

## [2026.2.7] - 2026-02-05

### Fixed
- **SKOS Collections MCP endpoints** - Fixed 404 errors on all SKOS collection tools (`list_skos_collections`, `create_skos_collection`, etc.) by correcting API paths from `/api/v1/skos/collections` to `/api/v1/concepts/collections` (#36)
- **SKOS Turtle export** - Fixed `export_skos_turtle` to use scheme_id as path parameter instead of query parameter (#36)
- **SKOS Collection create/update** - Fixed `ordered` → `is_ordered` field name mapping (#36)

## [2026.2.6] - 2026-02-05

### Changed
- **Repository reset** - Squashed history for clean baseline
- **License date updated** - BSL change date set to February 16th, 2030

## [2026.2.5] - 2026-02-05

### Fixed
- **Emoji search for ⭐ and arrow symbols** - Added missing Unicode range U+2B00-U+2BFF (Miscellaneous Symbols and Arrows) to emoji detection, fixing search for ⭐, ⬆️, ⬇️, etc.

### Documentation
- Updated search guide with comprehensive emoji Unicode range reference

## [2026.2.4] - 2026-02-05

### Fixed
- **MCP limit=0 parameter** - Fixed JavaScript falsy check that skipped `limit=0` parameter (#29)
  - Changed from `if (args.limit)` to `if (args.limit !== undefined && args.limit !== null)`
  - API now correctly returns 400 "limit must be >= 1"

### Verified
- **CJK 2+ character search** - Works correctly; single-char limitation is industry standard (#30)
- **Emoji search** - All patterns work: single, repeated, adjacent different emojis (#31)

## [2026.2.3] - 2026-02-05

### Fixed
- **UAT issues #29-#31 resolved**
  - `limit=0` now returns 400 "limit must be >= 1" instead of all notes (#29)
  - CJK single-character search now works (FTS flags enabled by default) (#30)
  - Emoji search now works (trigram fallback enabled) (#31)
- **OAuth endpoints routing** - Fixed nginx returning 405 HTML instead of proxying to API
- **CI/CD pipeline** - Fixed host runner PATH, duplicate docker socket mount, clippy compliance

### Added
- **Nginx proxy documentation** - `deploy/nginx/README.md` with SPA+API routing guidance

## [2026.2.2] - 2026-02-04

### Fixed
- **UAT findings resolved** (#13-#26) - All user acceptance testing issues addressed
- **MCP authorization_servers metadata** - Now correctly uses ISSUER_URL for OAuth discovery

### Changed
- README enhanced with plain-language vision statement
- Removed build status badge from README (unreliable external service)

## [2026.2.0] - 2026-02-02

### Highlights

| What Changed | Why You Care |
|--------------|--------------|
| **CI/CD Pipeline Stabilization** | All tests pass reliably - no more `#[ignore]` workarounds |
| **Redis Container Integration** | Test container now includes Redis for full integration testing |
| **Worker Test Infrastructure** | Background job tests run serially with proper isolation |

### Fixed
- **CI worker tests** - Converted from `#[sqlx::test]` to `#[tokio::test]` to avoid `CREATE INDEX CONCURRENTLY` transaction conflicts
- **CI slow tests** - Fixed table name (`note_revised_current`), unique identifiers, check_source constraint, tstzrange bounds
- **CI Test Container** - Added Redis container for search cache integration testing
- **Checksum test flakiness** - Fixed Base58 non-uniformity causing intermittent test failures
- **Hierarchical tag filtering** (#283) - Tags now match with hierarchical prefix (e.g., `project` matches `project/alpha`)
- **limit=0 parameter handling** (#284) - MCP server now correctly returns empty array when limit=0
- **Case-insensitive tag matching** (#290) - Tag queries now use `LOWER()` for case-insensitive comparison
- **Ollama connectivity in Docker** (#287, #320) - Added `extra_hosts` configuration for Linux Docker containers
  - `host.docker.internal:host-gateway` enables container-to-host Ollama communication
  - OLLAMA_BASE environment variable now properly configured

### Added
- **File Attachment System** (#430-#440) - Intelligent file processing with provenance tracking
  - Content-addressable storage with BLAKE3 deduplication
  - EXIF metadata extraction (GPS, camera info, timestamps)
  - Multi-layer file safety validation (magic bytes, blocklist, sanitization)
  - Support for images, documents, audio, video, 3D models, and code files
  - Automatic processing via extraction strategies (Vision, AudioTranscribe, CodeAst, etc.)
  - UUIDv7 filesystem paths for large files
- **Temporal-Spatial Memory Search** (#437) - PostGIS-powered memory queries
  - Search by geographic location (radius queries)
  - Search by time range (capture date filtering)
  - Combined location + time intersection queries
  - Full provenance chain retrieval (location, device, temporal context)
- **W3C PROV Integration** (#434) - Standards-based provenance tracking
  - prov:atLocation with PostGIS geography type
  - prov:wasGeneratedBy for device attribution
  - Temporal ranges with tstzrange for capture time uncertainty
- **3D File Analysis** (#438) - Support for GLB, STL, OBJ formats
  - Geometric metadata extraction (vertices, faces, bounds)
  - Thumbnail generation via trimesh
- **Structured Media Formats** (#439) - SVG, MIDI, tracker module support
- **Embedding config MCP tools** (#298)
  - `list_embedding_configs` - List all embedding configurations
  - `get_default_embedding_config` - Get the default embedding configuration
- **Document Type Registry** - 131 pre-configured document types across 19 categories (#391-#411)
  - Automatic detection from filename, extension, and content patterns
  - Category-specific chunking strategies (semantic, syntactic, per_section, etc.)
  - REST API and MCP tools for document type management
  - Extensible with custom document types

### Changed
- Tag filtering in `list_notes`, `search_notes`, `strict_filter`, and `embedding_sets` now supports:
  - Case-insensitive matching: `LOWER(tag_name) = LOWER($1)`
  - Hierarchical matching: `LOWER(tag_name) LIKE LOWER($1) || '/%'`

## [2026.1.12] - 2026-02-01

### Highlights

| What Changed | Why You Care |
|--------------|--------------|
| **FTS Unicode Normalization** | Search now matches accented/unaccented text (café ↔ cafe) |
| **MCP Security Hardening** | Error messages no longer leak implementation details |
| **Metadata API** | Notes can now store custom JSON metadata |
| **Tag Filtering in Search** | Search results can be filtered by tags |

### Added
- `metadata` field exposed in create/update note API endpoints (#359)
- `tags` parameter for `search_notes` MCP tool with strict filtering (#315)
- `validateUUID()` helper for clear parameter validation errors (#348)
- `sanitizeError()` helper to prevent information leakage (#346)
- FTS test suite for text search configuration verification

### Fixed
- **FTS accent/diacritic folding** - "café" now matches "cafe" search (#328)
  - Added `unaccent` PostgreSQL extension
  - Created `matric_english` text search configuration
  - All FTS queries updated to use new configuration
- **Embedding set ID assignment** - Embeddings now properly assigned to sets (#353)
  - `store()` method now sets `embedding_set_id` from default set
  - Migration backfills orphaned embeddings
- **MCP parameter validation** - Clear error messages for missing/invalid UUIDs (#348)
- **MCP error sanitization** - Internal errors no longer exposed to clients (#346)

### Changed
- All Rust FTS queries use `matric_english` config instead of `english`
- MCP error responses now return safe, user-friendly messages

### Database Migrations
- `20260131000000_fts_unicode_normalization.sql` - Unicode search support
- `20260131000001_fix_embedding_set_id.sql` - Embedding set backfill

## [2026.1.11] - 2026-01-31

### Fixed
- CI race condition when main branch and tag pushes run simultaneously
  - Container names now include `GITHUB_RUN_ID` for uniqueness
  - Database ports dynamically assigned to avoid conflicts
  - Affects both build and test-container jobs

## [2026.1.10] - 2026-01-31

### Highlights

| What Changed | Why You Care |
|--------------|--------------|
| **CI Consolidation** | Single builder-based CI workflow for consistent, reproducible builds |
| **Test Infrastructure** | PostgreSQL test database properly integrated in CI pipeline |

### Changed
- Consolidated CI to single builder-only workflow (`ci-builder.yaml`)
  - Removed redundant `ci.yaml` (bare runner)
  - All builds now use pre-built builder container for consistency
- CI workflow renamed from "CI (Builder)" to "CI"

### Fixed
- PostgreSQL test database now properly spun up in CI for database-dependent tests
- 16 tag_resolver tests no longer fail due to missing database connection

### Removed
- `ci.yaml` - redundant bare-runner workflow (superseded by builder-based CI)

## [2026.1.9] - 2026-01-30

### Highlights

| What Changed | Why You Care |
|--------------|--------------|
| **License Migration** | Moved from MIT/Apache-2.0 to BSL 1.1 with AGPL-3.0 change license |
| **Dependency Audit** | All 400+ dependencies verified BSL-compatible (no GPL conflicts) |
| **Licensing Documentation** | Plain-English licensing guide for users and enterprises |

### Changed
- **License**: Migrated from MIT/Apache-2.0 to Business Source License 1.1
  - Current: BSL 1.1 (production use requires commercial license)
  - After February 16, 2030: Converts to AGPL-3.0 (open source)
  - Personal, educational, and evaluation use remains free
  - See `docs/content/licensing.md` for plain-English explanation

### Added
- `LICENSE` - BSL 1.1 license terms with parameters
- `LICENSE.txt` - AGPL-3.0 full text (change license, effective 2030)
- `NOTICE` - Copyright and third-party attribution
- `docs/content/licensing.md` - Comprehensive licensing FAQ and guide

### Fixed
- Missing license metadata in `matric-search` crate Cargo.toml

### Security
- Completed dependency license audit: 400+ packages verified
- No GPL-only dependencies found (all permissive: MIT, Apache, BSD, ISC)
- All dependencies compatible with BSL 1.1 during proprietary period

## [2026.1.8] - 2026-01-30

### Highlights

| What Changed | Why You Care |
|--------------|--------------|
| **CI/CD Pipeline Hardened** | Both ci.yaml and ci-builder.yaml now pass reliably with proper isolation |
| **GPU Tests Fixed Properly** | NVML driver mismatch resolved - no tests skipped or bypassed |
| **Build Container Docs** | Clear rationale for why we use containerized builds at Integro Labs |

### Fixed
- **Issue #207**: NVML driver/library version mismatch causing GPU integration test failures
  - Root cause: Kernel module out of sync with userspace libraries after update
  - Resolution: System reboot to load updated NVIDIA kernel module
- ci-builder PostgreSQL connectivity issues in Docker-based runners
  - Changed from `services:` directive to manual container management
  - Used isolated port 15432 to avoid conflicts with host PostgreSQL
- Workflow execution order for builder image updates
  - Added `paths-ignore` to prevent CI race conditions with builder updates
  - Added `trigger-ci` job in build-builder.yaml to dispatch CI after builder publishes

### Added
- Build container architecture documentation in `build/RUNNER_SETUP.md`
  - Runner label strategy (matric-builder, titan, gpu)
  - Rationale: Isolation, reproducibility, no version conflicts on shared dev servers
- Comprehensive environment variables in `.env.example` and Dockerfile

### Changed
- ci-builder.yaml now uses port 15432 for PostgreSQL (isolated from host)
- build-builder.yaml triggers CI workflows after successful builder image push

## [2026.1.7] - 2026-01-30

### Highlights

| What Changed | Why You Care |
|--------------|--------------|
| **All-in-one Docker bundle** | Single container with PostgreSQL + API + MCP server for easy deployment |
| **matric-pke bundled** | PKE encryption binary included in container for MCP keyset operations |
| **Comprehensive env var docs** | All environment variables documented with comments in Dockerfile |

### Added
- All-in-one Docker bundle (`Dockerfile.bundle`, `docker-compose.bundle.yml`)
  - Embedded PostgreSQL 16 with pgvector extension
  - matric-api server on port 3000
  - MCP server on port 3001
  - `matric-pke` binary at `/usr/local/bin/matric-pke`
- Comprehensive environment variable documentation in Dockerfile
  - PostgreSQL, API, Ollama, OpenAI, and MCP configuration sections
  - Rate limiting controls (disabled by default in bundle)
  - OAuth/MCP client credential configuration

### Fixed
- MCP OAuth metadata now uses external `ISSUER_URL` instead of internal address
- MCP protected resource URL configurable via `MCP_BASE_URL`

## [2026.1.6] - 2026-01-30

### Highlights

| What Changed | Why You Care |
|--------------|--------------|
| **update_note returns entity** | API now returns full note object after update (REST best practice) |
| **Backup auto-provisioning** | Backup directory created automatically on first use |
| **PKE keyset management** | 7 new MCP tools for managing encryption identities |

### Fixed
- **Issue #203**: `update_note` now returns full `NoteFull` object instead of HTTP 204
- **Issue #204**: `backup_status` auto-creates backup directory with graceful permission handling
- **Issue #205**: Backup tools now work out of the box (resolved by #204)

### Added
- PKE keyset management MCP tools:
  - `pke_list_keysets` - List all keysets in ~/.matric/keys/
  - `pke_create_keyset` - Create new named keyset with passphrase
  - `pke_get_active_keyset` - Get currently active keyset info
  - `pke_set_active_keyset` - Set active keyset by name
  - `pke_export_keyset` - Export keyset to directory for backup/transfer
  - `pke_import_keyset` - Import keyset from files or export directory
  - `pke_delete_keyset` - Delete a keyset permanently
- Backup status now returns "cannot_create_directory: {error}" on permission failure

### Changed
- `update_note` MCP handler returns `{ success: true, note }` instead of just `{ success: true }`
- Backup directory defaults to `/var/backups/matric-memory` (auto-created)

## [2026.1.5] - 2026-01-29

### Highlights

| What Changed | Why You Care |
|--------------|--------------|
| **SQL Parameter Fix** | `update_note` with single field (archived/starred only) now works correctly |
| **String Tag Search** | `search_notes_strict` now accepts simple string tags, not just SKOS URIs |
| **MCP Content-Type Handling** | `diff_note_versions` returns plain text correctly |
| **PKE Deployment** | `matric-pke` encryption binary now deployed to production |

### Fixed
- **Issue #198**: SQL parameter mismatch in `update_note` when updating only `archived` or `starred`
- **Issue #199**: `search_notes_strict` with `required_tags` now supports simple string tags via fallback
- **Issue #201**: MCP server now handles `text/plain` responses (e.g., version diffs) correctly
- **Issue #202**: `matric-pke` binary built and deployed to `/usr/local/bin`

### Added
- `StrictTagFilter` now supports `required_string_tags`, `any_string_tags`, `excluded_string_tags`
- `simple_tag_exists()` method for simple tag lookup fallback
- Content-Type aware response parsing in MCP server

### Changed
- Dynamic SQL parameter indexing in note update operations
- Tag resolver tries SKOS concept first, falls back to simple tag if not found

## [2026.1.4] - 2026-01-29

### Highlights

| What Changed | Why You Care |
|--------------|--------------|
| **Semantic Search Isolation Fix** | Critical fix: strict_filter now applies to vector search, preventing data leakage |
| **SKOS ENUM Fixes** | All SKOS APIs now correctly handle PostgreSQL ENUM types |
| **MCP strict_filter Fix** | MCP server correctly passes strict_filter parameter |

### Fixed
- **Critical: Semantic search data isolation** - strict_filter was only applied to FTS, not vector search
- **SKOS ENUM type casting** (Issue #197) - All SELECT/INSERT queries now properly cast ENUMs
- **MCP server strict_filter parameter** - Changed from "filters" to "strict_filter"
- **API strict_filter JSON parsing** - Query string now correctly deserializes nested JSON

### Added
- `find_similar_with_strict_filter()` for isolated semantic search
- `test-skos-regression.sh` - 17 regression tests for SKOS ENUM fixes
- `test-strict-search.sh` - 7 data isolation tests for strict_filter

## [2026.1.0] - 2026-01-24 (previous)

### Added

#### Research-Backed Modules (#162-165, #167-170, #172, #174, #176-177)
- **W3C PROV provenance tracking** (#162) - Activity/entity/relation models with full CRUD and chain queries
- **Self-Refine iterative revision** (#163) - Multi-pass AI revision pipeline with quality scoring
- **ReAct agent pattern** (#164) - Thought/action/observation traces for structured reasoning
- **Reflexion self-improvement** (#165) - Episodic memory for learning from past revisions
- **E5 embedding model support** (#167) - Asymmetric prefix support, ReEmbedAll job type
- **Miller's Law context limits** (#168) - 7±2 chunk limits for cognitive load management
- **BM25F field-weighted scoring** (#169) - Weighted scoring across title/body/tags fields
- **FAIR metadata export** (#170) - Dublin Core (ISO 15836), JSON-LD, compliance scoring
- **Few-shot prompt builder** (#172) - Curated in-context learning examples
- **Semantic link classification** (#174) - Typed links: supports/contradicts/extends
- **Adaptive RRF k-parameter** (#176) - Query-dependent k tuning (default k=20)
- **Dynamic HNSW ef_search** (#177) - Recall/latency trade-off tuning
- **SKOS Collections** (#175) - W3C SKOS labeled/ordered concept groups with full CRUD
- **RRF parameter tuning** (#187) - K=60→K=20, adaptive weights, Relative Score Fusion (RSF)

#### Infrastructure
- **UUIDv7 identifiers** (#178) - Time-ordered UUIDs with timestamp extraction
- **Unified strict filter system** (#179-184) - Multi-dimensional pre-search filtering (tags, temporal, collections, security)
- **Docker builder pattern for CI/CD** - Multi-stage builds with isolated container testing
- **Container API test suite** - 64 assertions covering all major API endpoints
- **Pre-commit hooks** - Automated formatting and lint checks

#### Documentation
- Comprehensive operators guide (`docs/guides/operators-guide.md`)
- Research foundation analysis with paper-level citations
- Architecture Decision Records (ADR) and test strategy documentation
- Professionalized multi-audience documentation structure

### Fixed
- Note versioning: populate `note_revised_current` on creation, fix provenance column name
- Note revision INSERT statements: correct column names
- Note original table: add missing `id` column
- Database constraints: use UNIQUE instead of duplicate PRIMARY KEY
- Database indexes: remove non-IMMUTABLE `NOW()` from index predicates
- CI pipeline: restructured build-before-test, GPU runner for integration tests

### Changed
- RRF default k parameter from 60 to 20 (better discrimination for small result sets)
- Test count: 933 → 1,056 tests passing (6 ignored)

## [2026.1.0] - 2026-01-24

### Highlights

| What Changed | Why You Care |
|--------------|--------------|
| **Strict Tag Filtering** | Guaranteed data segregation by SKOS tags/schemes - enables multi-tenancy |
| **W3C SKOS Tagging** | Hierarchical semantic tagging with broader/narrower/related relations |
| **Hybrid Search** | FTS + semantic + RRF fusion for best-of-both-worlds search |
| **MCP Server** | 65+ tools for AI agent integration (Claude, etc.) |
| **PKE Encryption** | X25519 public-key encryption for secure note sharing |
| **OpenAI Backend** | Support for OpenAI-compatible APIs (OpenAI, vLLM, OpenRouter) |

### Added

#### Core Features
- **Hybrid search engine** with Reciprocal Rank Fusion (RRF)
  - Full-text search via PostgreSQL tsvector/GIN
  - Semantic search via pgvector cosine similarity
  - Configurable weights and modes (hybrid/fts/semantic)
- **AI enhancement pipeline** for notes
  - Automatic revision with context from related notes
  - Embedding generation for semantic search
  - Title generation from content
  - Bidirectional semantic link creation (>70% similarity)
- **W3C SKOS-compliant tagging system**
  - Hierarchical concepts with broader/narrower/related relations
  - Concept schemes for vocabulary organization
  - Faceted classification (PMEST facets)
  - Tag governance with candidate/controlled/deprecated status
- **Strict tag filtering** (Epic #145)
  - Pre-search WHERE clause filtering for guaranteed isolation
  - Filter types: required_tags (AND), any_tags (OR), excluded_tags (NOT)
  - Scheme isolation: required_schemes, excluded_schemes
  - Foundation for multi-tenancy without separate databases
- **Collections** - Hierarchical folder organization for notes
- **Templates** - Reusable note structures with {{variable}} substitution
- **Note versioning** - Dual-track versioning preserving original and revised content

#### Infrastructure
- **MCP Server** with 65+ tools for AI agent integration
  - Note management (CRUD, search, export)
  - Collection and template management
  - SKOS concept management
  - Backup and knowledge shard operations
  - PKE encryption tools
- **PKE encryption** (matric-crypto crate)
  - X25519 ECDH key exchange
  - AES-256-GCM symmetric encryption
  - Multi-recipient envelope encryption
  - Wallet-style addresses with checksums
  - Argon2id-protected private key storage
- **Pluggable inference backends**
  - Ollama (default) - local inference
  - OpenAI-compatible APIs (feature-gated)
  - Model capability registry for recommendations
- **Background job processing**
  - Async NLP pipelines (embedding, revision, linking, title generation)
  - Priority-based job queue
  - Status tracking and monitoring
- **CI/CD pipeline** via GitHub Actions
  - Format checking, linting, testing
  - Integration tests with GPU + Ollama
  - Docker image builds

#### API & Documentation
- RESTful API with OpenAPI 3.1 specification
- Swagger UI at `/docs`
- Comprehensive documentation
  - Architecture guide
  - Integration guide
  - API reference
  - MCP server documentation
  - Encryption guide

### Database
- PostgreSQL 14+ with pgvector extension
- HNSW indexes for vector similarity search
- GIN indexes for full-text search
- Optimized indexes for strict tag filtering

### Security
- Input validation on all endpoints
- CORS support for browser access
- TLS termination at reverse proxy
- No stored credentials in codebase

---

## Version Format

This project uses **CalVer** (Calendar Versioning):

- Format: `YYYY.M.PATCH` (e.g., `2026.1.0`, `2026.12.3`)
- Year: 4 digits
- Month: 1-2 digits, no leading zeros
- Patch: Resets each month, starts at 0

Tags use `v` prefix: `v2026.1.0`

[Unreleased]: https://github.com/fortemi/fortemi/compare/v2026.11.3...HEAD
[2026.11.3]: https://github.com/fortemi/fortemi/compare/v2026.11.2...v2026.11.3
[2026.11.2]: https://github.com/fortemi/fortemi/compare/v2026.11.1...v2026.11.2
[2026.11.1]: https://github.com/fortemi/fortemi/compare/v2026.10.14...v2026.11.1
[2026.10.14]: https://github.com/fortemi/fortemi/compare/v2026.10.12...v2026.10.14
[2026.10.13]: https://github.com/fortemi/fortemi/compare/v2026.10.12...v2026.10.13
[2026.10.11]: https://github.com/fortemi/fortemi/compare/v2026.10.10...v2026.10.11
[2026.10.10]: https://github.com/fortemi/fortemi/compare/v2026.10.9...v2026.10.10
[2026.10.8]: https://github.com/fortemi/fortemi/compare/v2026.10.7...v2026.10.8
[2026.10.7]: https://github.com/fortemi/fortemi/compare/v2026.10.6...v2026.10.7
[2026.10.6]: https://github.com/fortemi/fortemi/compare/v2026.10.5...v2026.10.6
[2026.10.0]: https://github.com/fortemi/fortemi/compare/v2026.9.11...v2026.10.0
[2026.9.11]: https://github.com/fortemi/fortemi/compare/v2026.9.10...v2026.9.11
[2026.9.10]: https://github.com/fortemi/fortemi/compare/v2026.9.9...v2026.9.10
[2026.9.9]: https://github.com/fortemi/fortemi/compare/v2026.9.8...v2026.9.9
[2026.9.8]: https://github.com/fortemi/fortemi/compare/v2026.9.7...v2026.9.8
[2026.9.7]: https://github.com/fortemi/fortemi/compare/v2026.9.6...v2026.9.7
[2026.9.6]: https://github.com/fortemi/fortemi/compare/v2026.9.5...v2026.9.6
[2026.9.5]: https://github.com/fortemi/fortemi/compare/v2026.9.4...v2026.9.5
[2026.9.4]: https://github.com/fortemi/fortemi/compare/v2026.9.3...v2026.9.4
[2026.9.3]: https://github.com/fortemi/fortemi/compare/v2026.9.2...v2026.9.3
[2026.9.2]: https://github.com/fortemi/fortemi/compare/v2026.9.1...v2026.9.2
[2026.9.1]: https://github.com/fortemi/fortemi/compare/v2026.9.0...v2026.9.1
[2026.9.0]: https://github.com/fortemi/fortemi/compare/v2026.8.3...v2026.9.0
[2026.8.3]: https://github.com/fortemi/fortemi/compare/v2026.8.2...v2026.8.3
[2026.8.2]: https://github.com/fortemi/fortemi/compare/v2026.8.1...v2026.8.2
[2026.8.1]: https://github.com/fortemi/fortemi/compare/v2026.8.0...v2026.8.1
[2026.8.0]: https://github.com/fortemi/fortemi/compare/v2026.7.26...v2026.8.0
[2026.7.26]: https://github.com/fortemi/fortemi/compare/v2026.7.25...v2026.7.26
[2026.7.25]: https://github.com/fortemi/fortemi/compare/v2026.7.24...v2026.7.25
[2026.7.24]: https://github.com/fortemi/fortemi/compare/v2026.7.23...v2026.7.24
[2026.7.23]: https://github.com/fortemi/fortemi/compare/v2026.7.22...v2026.7.23
[2026.7.22]: https://github.com/fortemi/fortemi/compare/v2026.7.21...v2026.7.22
[2026.7.21]: https://github.com/fortemi/fortemi/compare/v2026.7.20...v2026.7.21
[2026.7.20]: https://github.com/fortemi/fortemi/compare/v2026.7.19...v2026.7.20
[2026.7.19]: https://github.com/fortemi/fortemi/compare/v2026.7.18...v2026.7.19
[2026.7.12]: https://github.com/fortemi/fortemi/compare/v2026.7.11...v2026.7.12
[2026.7.11]: https://github.com/fortemi/fortemi/compare/v2026.7.10...v2026.7.11
[2026.7.10]: https://github.com/fortemi/fortemi/compare/v2026.7.1...v2026.7.10
[2026.7.1]: https://github.com/fortemi/fortemi/compare/v2026.7.0...v2026.7.1
[2026.7.0]: https://github.com/fortemi/fortemi/compare/v2026.6.1...v2026.7.0
[2026.6.1]: https://github.com/fortemi/fortemi/compare/v2026.6.0...v2026.6.1
[2026.6.0]: https://github.com/fortemi/fortemi/compare/v2026.5.13...v2026.6.0
[2026.5.13]: https://github.com/fortemi/fortemi/compare/v2026.5.12...v2026.5.13
[2026.5.12]: https://github.com/fortemi/fortemi/compare/v2026.5.11...v2026.5.12
[2026.5.11]: https://github.com/fortemi/fortemi/compare/v2026.5.10...v2026.5.11
[2026.5.10]: https://github.com/fortemi/fortemi/compare/v2026.5.9...v2026.5.10
[2026.5.9]: https://github.com/fortemi/fortemi/compare/v2026.5.8...v2026.5.9
[2026.5.8]: https://github.com/fortemi/fortemi/compare/v2026.5.7...v2026.5.8
[2026.5.7]: https://github.com/fortemi/fortemi/compare/v2026.5.6...v2026.5.7
[2026.5.6]: https://github.com/fortemi/fortemi/compare/v2026.5.5...v2026.5.6
[2026.5.5]: https://github.com/fortemi/fortemi/compare/v2026.5.4...v2026.5.5
[2026.5.4]: https://github.com/fortemi/fortemi/compare/v2026.5.3...v2026.5.4
[2026.5.3]: https://github.com/fortemi/fortemi/compare/v2026.5.2...v2026.5.3
[2026.5.2]: https://github.com/fortemi/fortemi/compare/v2026.5.1...v2026.5.2
[2026.5.1]: https://github.com/fortemi/fortemi/compare/v2026.5.0...v2026.5.1
[2026.5.0]: https://github.com/fortemi/fortemi/compare/v2026.4.2...v2026.5.0
[2026.2.12]: https://github.com/fortemi/fortemi/compare/v2026.2.11...v2026.2.12
[2026.2.11]: https://github.com/fortemi/fortemi/compare/v2026.2.10...v2026.2.11
[2026.2.10]: https://github.com/fortemi/fortemi/compare/v2026.2.9...v2026.2.10
[2026.2.9]: https://github.com/fortemi/fortemi/compare/v2026.2.7...v2026.2.9
[2026.2.7]: https://github.com/fortemi/fortemi/compare/v2026.2.6...v2026.2.7
[2026.2.6]: https://github.com/fortemi/fortemi/compare/v2026.2.5...v2026.2.6
[2026.2.5]: https://github.com/fortemi/fortemi/compare/v2026.2.4...v2026.2.5
[2026.2.4]: https://github.com/fortemi/fortemi/compare/v2026.2.3...v2026.2.4
[2026.2.3]: https://github.com/fortemi/fortemi/compare/v2026.2.2...v2026.2.3
[2026.2.2]: https://github.com/fortemi/fortemi/compare/v2026.2.0...v2026.2.2
[2026.2.0]: https://github.com/fortemi/fortemi/compare/v2026.1.12...v2026.2.0
[2026.1.12]: https://github.com/fortemi/fortemi/compare/v2026.1.11...v2026.1.12
[2026.1.0]: https://github.com/fortemi/fortemi/releases/tag/v2026.1.0

[2026.10.12]: https://github.com/Fortemi/fortemi/compare/v2026.10.11...v2026.10.12
