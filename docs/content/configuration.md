# Configuration Reference

This document is the single source of truth for all Fortémi configuration options. It covers environment variables, TOML configuration files, feature flags, and deployment-specific settings.

## Overview

### Configuration Hierarchy

Fortemi uses a layered configuration approach:

1. **TOML configuration files** - Structured config for inference backends
2. **Environment variables** - Runtime settings, overrides, and secrets
3. **Built-in defaults** - Sensible defaults for most use cases

Environment variables take precedence over TOML files, which take precedence over defaults.

### Configuration Files

| File | Location | Purpose |
|------|----------|---------|
| `.env` | Project root | Environment variables for local development |
| `inference.toml` | Config directory | Inference backend configuration |
| `docker-compose.bundle.yml` | Project root | Docker environment variables |

### Docker Bundle Considerations

In Docker bundle deployments:
- Environment variables are set in `docker-compose.bundle.yml` or `.env` file
- The API container reads environment variables on startup
- Changes require container restart: `docker compose -f docker-compose.bundle.yml down && docker compose -f docker-compose.bundle.yml up -d`
- Use `host.docker.internal` to access services on the Docker host (e.g., Ollama)
- Use `172.17.0.1` on Linux when `host.docker.internal` is unavailable

## Environment Variables

### Database

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `DATABASE_URL` | String | `<DATABASE_URL>` | PostgreSQL connection URL with user, password, host, port, and database name |

**Example:**
```bash
DATABASE_URL=<DATABASE_URL>
```

### API Server

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `HOST` | String | `0.0.0.0` | IP address to bind the API server (0.0.0.0 = all interfaces) |
| `PORT` | Integer | `3000` | Port number for the HTTP API server |
| `API_STARTUP_TIMEOUT_SECONDS` | Integer | `7200` in Docker bundle | Bundle entrypoint wait, in seconds, for `/health` before MCP credential validation/registration. Set `0` to wait indefinitely while the API process remains alive. |
| `API_STARTUP_PROGRESS_SECONDS` | Integer | `30` in Docker bundle | Progress log interval, in seconds, while the bundle waits through extended API startup or migrations. |
| `FORTEMI_PRE_MIGRATION_REUSE_MAX_AGE_SECONDS` | Integer | `86400` in Docker bundle | Maximum age, in seconds, for reusing a verified pre-migration recovery point whose artifact, database, migration, and logical-state bindings still match. Set `0` to disable reuse and always create a new verified backup. |
| `ALLOWED_ORIGINS` | String | `http://localhost:3000` | Comma-separated list of allowed CORS origins |
| `FORTEMI_TRUSTED_PROXY_CIDRS` | CIDR list | None | Comma-separated numeric CIDRs for immediate reverse-proxy peers whose canonical forwarding metadata Fortemi may consume. Unset trusts no proxy. |
| `MATRIC_SHUTDOWN_GRACE_SECS` | Integer | `30` | Maximum graceful HTTP drain window after SIGINT/SIGTERM, from 1 through 300 seconds. Set the orchestrator stop grace period to at least this value. |
| `MATRIC_MAX_BODY_SIZE_BYTES` | Integer | `2147483648` | Global request-body ceiling in bytes (default: 2 GB, needed for database backup uploads). This does not increase the per-file attachment limit. |
| `MATRIC_MAX_UPLOAD_SIZE_BYTES` | Integer | `52428800` | Maximum decoded attachment or provider-media file size in bytes (default: 50 MB). JSON/base64, multipart, tus finalization, and provider downloads enforce this limit before storage. |
| `FORTEMI_ATTACHMENTS_ENABLED` | Boolean | `true` | Operator switch for attachment ingestion in every deployment mode. Accepts only `true`, `false`, `1`, or `0`; invalid values fail startup. When `false`, attachment upload, download, and derivative routes (including tus uploads, thumbnails, sprites, subtitles, and range downloads) return `404` with problem code `attachments_disabled`, the scanner and attachment storage are not startup prerequisites, and the `MATRIC_ATTACHMENT_*` scanner variables are ignored. See [disabling attachments](#/core-systems-attachments). |
| `MATRIC_ATTACHMENT_SCAN_MODE` | Enum | Required explicitly | Managed attachment scan policy: `required` or local-only `disabled`. Hosted/multi-tenant mode requires `required`; a missing value fails startup. Not consulted when `FORTEMI_ATTACHMENTS_ENABLED=false`. |
| `MATRIC_ATTACHMENT_CLAMD_ADDR` | IP socket | None | Numeric clamd TCP address used with `INSTREAM`, for example `127.0.0.1:3310`. Required in scan mode `required`. Keep this unauthenticated protocol on a trusted private boundary. |
| `MATRIC_ATTACHMENT_SCAN_TIMEOUT_MS` | Integer | `30000` | Per-command and per-scan clamd timeout, from 100 through 300000 milliseconds. |
| `MATRIC_ATTACHMENT_SCAN_MAX_BYTES` | Integer | Upload maximum | Maximum bytes presented to clamd. In required mode it must be at least `MATRIC_MAX_UPLOAD_SIZE_BYTES`; over-limit scanner verdicts fail closed as unsupported. |
| `FORTEMI_SHARD_SIGNING_KEY_FILE` | File path | None | Private Ed25519 signing-key file for `full-v1` exports. The file must be a regular, non-symlink file with no group/world permission bits and match `contracts/knowledge-shard/operator/signing-key-file.schema.json`. |
| `FORTEMI_SHARD_TRUSTED_KEYS_FILE` | File path | None | Allowlisted Knowledge Shard publisher public keys. The file must match `contracts/knowledge-shard/operator/trusted-keys-file.schema.json`. Mutually exclusive with `FORTEMI_SHARD_TRUSTED_KEYS_JSON`. |
| `FORTEMI_SHARD_TRUSTED_KEYS_JSON` | JSON array | None | Legacy inline form of the trusted publisher public-key allowlist. Mutually exclusive with `FORTEMI_SHARD_TRUSTED_KEYS_FILE`. When either trust-store form is configured, shard imports default to signature policy `require`. |

**Example:**
```bash
HOST=127.0.0.1  # Localhost only
PORT=8080       # Custom port
API_STARTUP_TIMEOUT_SECONDS=7200
API_STARTUP_PROGRESS_SECONDS=30
FORTEMI_PRE_MIGRATION_REUSE_MAX_AGE_SECONDS=86400
ALLOWED_ORIGINS=https://memory.example.com,http://localhost:3000
FORTEMI_TRUSTED_PROXY_CIDRS=127.0.0.1/32,::1/128
MATRIC_MAX_BODY_SIZE_BYTES=2147483648
MATRIC_MAX_UPLOAD_SIZE_BYTES=104857600  # 100 MB
MATRIC_ATTACHMENT_SCAN_MODE=required
MATRIC_ATTACHMENT_CLAMD_ADDR=127.0.0.1:3310
MATRIC_ATTACHMENT_SCAN_MAX_BYTES=104857600
FORTEMI_SHARD_TRUSTED_KEYS_JSON='[{"key_id":"publisher-1","public_key":"<BASE64URL_PUBLIC_KEY>"}]'
```

#### Docker bundle pre-migration recovery

These settings apply to the Docker bundle entrypoint before database migrations run on an existing non-empty database with pending migrations:

| Variable | Default | Description |
|----------|---------|-------------|
| `BACKUP_DEST` | `/var/backups/matric-memory` in the bundle | Directory for pre-migration backup artifacts, recovery metadata, and the helper lock file. The entrypoint creates it as `postgres` with mode `0700`. |
| `BACKUP_TEMP_DIR` | `/dev/shm/fortemi-pre-migration-backup` | Private scratch directory for `pg_dump` staging and verification. It must not be shared `/tmp`; standalone `backup.sh` requires tmpfs/ramfs or `BACKUP_TEMP_TRUSTED_ENCRYPTED=true`. |
| `BACKUP_TEMP_TRUSTED_ENCRYPTED` | `false` | Set `true` only when an operator-supplied `BACKUP_TEMP_DIR` is encrypted at rest. |
| `PRE_MIGRATION_BACKUP_RETAIN` | `7` days | Retention window for `pre-migration-*.sql*` artifacts after a new recovery point has passed final validation and metadata publication. |
| `PRE_MIGRATION_BACKUP_ACK_NO_BACKUP` | `false` | Emergency bypass. Set `true` only after accepting rollback risk and confirming an external recovery point. |
| `FORTEMI_PRE_MIGRATION_REUSE_MAX_AGE_SECONDS` | `86400` | Maximum age for reusing a verified recovery point whose artifact, database identity, migration versions, migration manifest, and snapshot-bound logical state still match. `0` disables reuse and forces a new verified backup on each qualifying startup. |

The recovery helper uses PostgreSQL exported read-only snapshots for consistent fingerprinting and for `pg_dump --snapshot`. It does not set a persistent database-wide read-only mode and does not terminate other clients. It rejects reuse when artifact metadata is missing or stale, migrations changed, schema/data/large-object fingerprints differ, or materialized-view state changes. Startup then requires a newly verified recovery point. Sequence movement during the final validation check prevents publishing a verified replacement. PostgreSQL sequences are not MVCC, so a sequence-movement failure means retry after writers are idle rather than treating reuse as safe.

Large databases need enough scratch headroom for the staged dump and verification. Prefer increasing Docker `shm_size` or pointing `BACKUP_TEMP_DIR` at a larger tmpfs. If the bundle helper has to fall back from `/dev/shm` to private staging under `BACKUP_DEST`, it logs the disk fallback because plaintext dump bytes may touch the backup volume unless that storage is encrypted by the operator.

The reusable recovery-point path is a Linux container bundle feature. Windows-native HotM/MSI installs do not run these shell/Python backup helpers. On Windows Docker Desktop with WSL2, validate capacity and mount behavior inside the Linux container/WSL environment.

Forwarded request metadata is a security boundary. Fortemi ignores
`Forwarded`, `X-Forwarded-Host`, `X-Forwarded-Proto`, `X-Forwarded-Port`,
`X-Forwarded-For`, and `X-Real-IP` unless the immediate socket peer matches
`FORTEMI_TRUSTED_PROXY_CIDRS`. Configure only the final proxy hop that connects
directly to Fortemi. The edge proxy must remove client-supplied forwarding
fields and set canonical values; do not add local traffic-inspection proxies
to this allowlist. In hosted deployments, bind Fortemi to a private or loopback
interface so clients cannot bypass the trusted edge.

Attachment routes derive their request-body ceilings from
`MATRIC_MAX_UPLOAD_SIZE_BYTES`: JSON uploads include base64 expansion and a
small metadata allowance, while multipart uploads include framing and metadata
overhead. `MATRIC_MAX_BODY_SIZE_BYTES` remains the global upper bound, primarily
for large backup operations; if it is lower than a route-specific ceiling, the
lower global value wins.

Managed attachment scanning is separate from file-type validation and from the
Referenced-archive secret pre-scan. Required mode stages managed uploads as
`pending`, streams their bounded bytes to clamd with `INSTREAM`, and releases
extraction, EXIF, media optimization, transcription, and download only after a
clean verdict. `infected`, `error`, `unsupported`, `pending`, and legacy
`unknown` rows remain fail closed. Local `disabled` mode records `bypassed`
explicitly and emits a security warning; it never records those bytes as clean.
Knowledge Shard attachment sidecars enter the same policy on import, and shard
exports refuse sidecar bytes whose attachment verdict does not match the blob.

### Knowledge Shard Publisher Keys

`full-v1` exports contain `signature.json` when
`FORTEMI_SHARD_SIGNING_KEY_FILE` is configured. The signature commits to the
exact serialized manifest and every declared attachment digest. The public
envelope never contains the private seed. If the signing-key file is absent,
the exporter remains available but emits an unsigned archive; a consumer using
the `require` signature policy rejects it before database or blob mutation.

Provision the private file through the deployment's secret manager, mount it
read-only, and set its mode to `0600` (or stricter). Its shape is:

```json
{
  "key_id": "publisher-2026-07",
  "private_key": "<UNPADDED_BASE64URL_32_BYTE_ED25519_SEED>"
}
```

Set only its path in the environment:

```bash
FORTEMI_SHARD_SIGNING_KEY_FILE=/run/secrets/fortemi-shard-signing-key.json
FORTEMI_SHARD_TRUSTED_KEYS_FILE=/etc/fortemi/shard-trusted-keys.json
```

For the Docker bundle, add read-only secret/config mounts for those paths in a
Compose override. The bundle passes the path variables through but does not
copy key material into the container.

The public trust file contains one or more publisher keys:

```json
[
  {
    "key_id": "publisher-2026-07",
    "public_key": "<UNPADDED_BASE64URL_32_BYTE_ED25519_PUBLIC_KEY>",
    "revoked": false
  }
]
```

For planned rotation, deploy the new private key under a new `key_id`, add its
public key to every consumer allowlist, restart the consumers, then restart the
producer with the new signing-key path. Keep the prior public key trusted only
for the required archive-retention window. For compromise response, mark the
old allowlist entry `"revoked": true` and restart consumers before issuing a
new signing key. A revoked key fails closed even when its signature is
cryptographically valid.

Never place the private file in `.env`, Compose YAML, an image layer, a
Knowledge Shard, logs, fixtures, support bundles, or source control. Do not
configure both trust-store environment variables; ambiguous configuration is
rejected.

### Authentication

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `REQUIRE_AUTH` | Boolean | `true` | Require authentication on protected endpoints. Anonymous local sidecar/dev mode requires `REQUIRE_AUTH=false` plus `I_UNDERSTAND_NO_AUTH=true`. Security booleans accept only `true`, `false`, `1`, or `0`; invalid values fail startup. |
| `I_UNDERSTAND_NO_AUTH` | Boolean | `false` | Required companion flag for anonymous local sidecar/dev mode. Invalid values fail startup. |
| `FORTEMI_OAUTH_AUTHORIZE_OWNER_AUTH` | String | `none` (`disabled` when `FORTEMI_MULTI_TENANT=true`) | How `/oauth/authorize` authenticates the resource owner before a code is issued: `none` (approve-only, the pre-#943 behavior; less secure, warned at startup), `api_key` (a Fortémi credential entered on the consent page), `trusted_header` (a signed-in user from a trusted proxy), `api_key,trusted_header`, or `disabled`. Recommended: `api_key`, or `trusted_header` behind oauth2-proxy. Hosted mode accepts only `disabled`. Redirect validation, CSRF binding and framing protection apply in every mode. See [Authentication](#/security-authentication). |
| `FORTEMI_OAUTH_OWNER_HEADER` | String | None | Header carrying the proxy-signed-in user (for example `X-Forwarded-Email`). Required with `trusted_header`, which also requires `FORTEMI_TRUSTED_PROXY_CIDRS`. |
| `FORTEMI_OAUTH_DYNAMIC_REGISTRATION` | String | `enabled` (`disabled` when `FORTEMI_MULTI_TENANT=true`) | `POST /oauth/register` policy: `enabled` (open, advertised in discovery), `admin` (requires an `admin`-scope bearer credential, not advertised) or `disabled` (stable `403`, not advertised). Hosted mode refuses `enabled`. First-party clients use `matric-api admin oauth-client register`. See [Authentication](#/security-authentication). |
| `FORTEMI_MULTI_TENANT` | Boolean | `false` | Hosted/multi-tenant mode. Requires authentication and an explicit hosted-safe `ISSUER_URL`; invalid values fail startup. |
| `FORTEMI_ALLOW_LOCAL_ISSUER` | Boolean | `false` | Permits a local or private issuer host (loopback, private address, single-label name, `.local`/`.lan`/`.internal`), over HTTP or HTTPS. It never permits plain HTTP to a public host and is not needed for path-bearing issuers. Do not enable for hosted deployments. |
| `FORTEMI_AUTH_CLAIM_POLICY_FILE` | Path | unset | Hosted OIDC only. JSON claim policy mapping IdP groups/roles to `read`/`write`/`admin`/`mcp` and defining allowed and service clients. Read once at startup; an invalid file fails startup. See [group and role mapping](#/security-authentication). |
| `ISSUER_URL` | String | `http://<HOST>:<PORT>` local fallback only | External base URL for OAuth, MCP, and AsyncAPI metadata (e.g., https://memory.example.com). Required when `FORTEMI_MULTI_TENANT=true`; hosted values must be public HTTPS with no query, fragment, userinfo or private/listen/loopback host. A path such as Keycloak's `/realms/<name>` is allowed; trailing slashes are removed and the token `iss` must match the rest exactly. See [Issuer URL rules](#/security-authentication). |
| `OAUTH_TOKEN_LIFETIME_SECS` | Integer | `3600` | OAuth access token lifetime in seconds (1 hour). Shorter = more secure; longer = less re-authentication friction. |
| `OAUTH_MCP_TOKEN_LIFETIME_SECS` | Integer | `86400` | MCP OAuth access token lifetime in seconds (24 hours). MCP sessions are interactive — shorter tokens cause mid-session disconnects. |

**Example (Personal Use):**
```bash
REQUIRE_AUTH=true
```

**Example (Local OAuth/MCP testing):**
```bash
REQUIRE_AUTH=true
ISSUER_URL=http://localhost:3000
FORTEMI_ALLOW_LOCAL_ISSUER=true
```

**Example (shared Community Edition deployment):**
```bash
scripts/init-bundle-env.sh
cat >> .env <<'EOF'
FORTEMI_EXPOSURE_PROFILE=shared
API_HOST_BIND=0.0.0.0
MCP_HOST_BIND=0.0.0.0
REQUIRE_AUTH=true
ISSUER_URL=https://memory.team.com
MCP_BASE_URL=https://memory.team.com/mcp
ALLOWED_ORIGINS=https://memory.team.com
OAUTH_TOKEN_LIFETIME_SECS=3600
OAUTH_MCP_TOKEN_LIFETIME_SECS=86400
EOF
```

Every Docker bundle profile requires a unique `POSTGRES_PASSWORD`; there is no
image or Compose fallback. The installer and `scripts/init-bundle-env.sh`
generate a 64-hex-character value in `.env` with mode `0600` when the operator
does not supply one. An operator may instead place a unique value in the
ignored `.env` before running the bootstrap. The bootstrap is idempotent,
replaces known reusable defaults during upgrade, and does not print the value.

Docker bundle publishing defaults to `127.0.0.1` for API and MCP. Before
starting or resetting the bundle, run `scripts/validate-bundle-exposure.sh`.
The `shared` profile fails validation unless authentication, public HTTPS
issuer/resource/origin metadata, and a generated or operator-supplied database
password are all present. A reverse proxy must terminate TLS and the host
firewall must limit direct API/MCP access.

### Internal hosted startup profile

Hosted multi-tenant mode is an internal, feature-gated deployment profile; the
public Community Edition bundle is not a hosted-ready image. Startup fails
closed unless all of the following classes are configured and healthy:

- a binary built with `hosted-auth` and the selected `kms-vault` or `kms-aws` backend;
- `FORTEMI_MULTI_TENANT=true`, `REQUIRE_AUTH=true`, a hosted-safe
  `ISSUER_URL`, and the external OIDC settings below;
- distinct `MIGRATION_DATABASE_URL` and `DATABASE_URL` credentials following
  `docs/deployment/hosted-postgresql-role.md`;
- a durable PostgreSQL audit sink and a successful selected-provider generate/decrypt
  startup canary;
- shared Redis admission, required attachment scanning, and the outbound
  inference destination policy.

Required attachment scanning applies only while attachments are enabled.
Deployments that ingest only structured notes and facts can set
`FORTEMI_ATTACHMENTS_ENABLED=false`: hosted startup then succeeds without a
clamd scanner or shared attachment volume, every attachment route fails closed
with `404` and problem code `attachments_disabled`, `GET /health` reports
`capabilities.attachments_enabled: false`, `/api/v1/system/compatibility`
reports the `attachments` capability as `unavailable`, and the operator
OpenAPI document omits attachment operations. Setting the switch back to
`true` restores the scanner, worker, and storage prerequisites above.

| Variable | Default | Hosted contract |
|---|---|---|
| `FORTEMI_AUTH_AUDIENCE` | None | Required external OIDC audience. |
| `FORTEMI_AUTH_TENANT_CLAIM` | `fortemi:tenant_id` | Claim containing the canonical tenant identifier. |
| `FORTEMI_AUTH_CLOCK_SKEW_SECONDS` | `60` | Accepted clock skew, bounded to `0..60`. |
| `FORTEMI_AUTH_JWKS_CACHE_CAPACITY` | `128` | JWKS cache entries, bounded to `1..4096`. |
| `FORTEMI_AUTH_HTTP_TIMEOUT_SECONDS` | `5` | OIDC/JWKS HTTP timeout, bounded to `1..30`. |
| `FORTEMI_AUTH_CA_BUNDLE` | Unset | PEM file containing additional OIDC discovery/JWKS trust roots. Read once at verifier startup; explicit empty, unreadable, or invalid bundles fail startup. Default roots remain enabled. See [custom OIDC trust](#/security-authentication). |
| `MIGRATION_DATABASE_URL` | None | Privileged migration connection; must differ from `DATABASE_URL`. |
| `FORTEMI_KEY_PROVIDER` | `aws-kms` | Select `vault-transit` for OpenBao; explicit unsupported backends fail closed. |
| `FORTEMI_KMS_HEALTH_CANARY_SECS` | `60` | Interval of the low-rate key-provider health canary that keeps `/readyz` current; `0` disables it, values 1–9 fail startup. See [key-provider readiness](#/operations-guide). |
| `FORTEMI_VAULT_CA_BUNDLE` | Unset | Independent additive OpenBao trust bundle. See [OpenBao KMS](#/security-openbao-kms) for exact token-file, strategy and runtime policy configuration. |
| `FORTEMI_AWS_KMS_KEY_ID` | None | Required only for the AWS backend, injected by the hosted secret/configuration authority. |

The standard Dockerfiles include `hosted-auth` through the
`FORTEMI_API_FEATURES` build argument; runtime hosted mode remains opt-in and
the separate KMS and service admission checks still apply. See
[custom OIDC trust](#/security-authentication) for image
build selection and the issuer URL rules, including Keycloak realm paths.

These are configuration names, not example credential values. Inject database,
Redis, identity-provider, and cloud credentials from the hosted secret manager.
See `docs/operations/hosted-user-credentials.md`,
`docs/operations/key-rotation.md`, `docs/ops/postgresql-audit-sink.md`, and
`docs/operations/inference-destination-policy.md`.

### Rate Limiting

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `RATE_LIMIT_ENABLED` | Boolean | `true` | Enable the current process-local API rate limiter. Accepts only `true`, `false`, `1`, or `0`; invalid values fail startup. |
| `RATE_LIMIT_REQUESTS` | Integer | `100` | Default burst capacity and requests replenished per period. Must be `1..1000000`; parse failures, zero, and overflow fail startup. |
| `RATE_LIMIT_CLIENT_OVERRIDES` | JSON object | `{}` | Map unique, case-sensitive client IDs (1–256 visible ASCII characters) to integer request counts in `1..1000000`. Invalid entries fail startup. |
| `RATE_LIMIT_PERIOD_SECS` | Integer | `60` | Rate limit time window in seconds. Must be `1..86400`; parse failures and zero fail startup. |
| `FORTEMI_QUOTA_REDIS_URL` | Redis URL | None | Required when `FORTEMI_MULTI_TENANT=true`. Hosted startup sends `PING` and fails closed when shared quota state is unavailable. Not used by CE. |
| `FORTEMI_AUTH_FAILURE_RATE_LIMIT` | Integer | `20` | Authentication failures allowed per client IP per 60 s before the API answers 429 with `Retry-After`, enforced before token verification. `0` disables. Must be `1..10000`. The `Authorization` header value is additionally capped at 8 KiB (larger values receive 431). See [bearer front door](https://git.integrolabs.net/Fortemi/fortemi/src/branch/main/docs/deployment/front-door.md). |
| `FORTEMI_QUOTA_REQUESTS` | Integer | `600` | Hosted authenticated request limit per fixed window and identity tuple. Must be `1..1000000`. This preview is not a tenant plan or billing limit. |
| `FORTEMI_QUOTA_WINDOW_SECS` | Integer | `60` | Hosted fixed-window duration in seconds. Must be `1..86400`. |

For example, give the loader its own burst of 12,000 requests and a sustained
rate of 20 requests per second. The web client has a separate 600-request
bucket. All other callers share the 100-request default.

```bash
RATE_LIMIT_ENABLED=true
RATE_LIMIT_REQUESTS=100
RATE_LIMIT_PERIOD_SECS=600
RATE_LIMIT_CLIENT_OVERRIDES='{"loader":12000,"web-auth":600}'
```

Each process starts with full buckets and replenishes them continuously over
the same period. Matching uses the verified OIDC token's `azp` or the local
OAuth access token's client ID. Unlisted or missing IDs, API keys, personal
access tokens, anonymous requests and pre-auth routes use the default bucket.
The liveness and readiness probes remain exempt. Omit the map or set it to
`{}` to keep one shared bucket and the original response headers.

Hosted multi-tenant mode ignores the process-local limiter for authenticated
non-exempt API routes and requires shared Redis admission instead:

```bash
FORTEMI_MULTI_TENANT=true
FORTEMI_QUOTA_REDIS_URL=redis://quota.internal:6379/0
FORTEMI_QUOTA_REQUESTS=600
FORTEMI_QUOTA_WINDOW_SECS=60
```

The Redis URL may contain credentials and must be injected through the hosted
secret-management path, not committed to an environment file. The probes at `/livez`, `/readyz` and
`/health/live` are exempt. Hosted `/readyz` checks PostgreSQL, durable audit flush, Redis
quota health and cached key-provider health. CE readiness checks PostgreSQL
only. In hosted mode, `/api/v1/rate-limit/status`
reports bounded policy identity and shared-state health metadata without limits,
credentials, or tenant identifiers. The generic dimension and reservation
coordinator is implemented and live-Redis tested, but tenant-plan selection and
non-request producer integration are not runtime-configured; see ADR-098 and
#714.

### Hosted inference and credential lifecycle controls

| Variable | Default | Description |
|---|---|---|
| `FORTEMI_INFERENCE_BREAKER_FAILURE_THRESHOLD` | `3` | Consecutive failures before the account-scoped circuit opens. |
| `FORTEMI_INFERENCE_BREAKER_COOLDOWN_SECS` | `30` | Open-state cooldown before a bounded half-open probe. |
| `FORTEMI_INFERENCE_BREAKER_CAPACITY` | `4096` | Maximum bounded provider/model/account breaker entries. |
| `FORTEMI_USER_SECRET_REWRAP_TENANT_ID` | None | Internal tenant UUID for one leased rewrap job; must be paired with the job ID. |
| `FORTEMI_USER_SECRET_REWRAP_JOB_ID` | None | Internal rewrap job UUID; must be paired with the tenant ID. |
| `FORTEMI_USER_SECRET_REWRAP_BATCH_SIZE` | `100` | Rewrap rows per batch, bounded to `1..1000`. |

These controls are hosted-only and are read at process startup. Restart after
changing them. Configure both rewrap identifiers or neither; a partial pair,
nil UUID, invalid breaker value, or out-of-range batch size fails startup. See
`docs/operations/hosted-inference-resilience.md` and
`docs/operations/hosted-user-credentials.md`. These
controls do not by themselves establish hosted launch approval, a complete
backup profile, or tenant plan/billing integration.

### Logging

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `RUST_LOG` | String | `info` | `tracing` filter directives for the stdout/file log sink; debug/trace require explicit operator opt-in. Exported OTLP spans use `FORTEMI_OTEL_TRACES_FILTER` |
| `LOG_FORMAT` | String | `text` | Log output format: exactly `text` or `json`; invalid values fail startup |
| `LOG_FILE` | String | None | Path to log file (logs to stdout if not set) |
| `LOG_ANSI` | Boolean | auto | Optional strict `true`/`false` or `1`/`0` override for text logs; file text logs default to no ANSI |
| `FORTEMI_DIAGNOSTIC_PROFILE` | String | None | Set to `jobs` for targeted job/API/inference debug events with JSON output and ANSI disabled |

**Common Configurations:**

**Hosted/production JSON profile:**
```bash
RUST_LOG=info
LOG_FORMAT=json
LOG_FILE=/var/log/matric/api.log
LOG_ANSI=false
```

Debug and trace filters are a protected diagnostic mode, not a hosted
operational default. Enable them explicitly, keep the interval time-bound, and
apply the sink/access/redaction controls in the
`docs/architecture/hosted-telemetry-classification.md` contract (#974).

The `jobs` profile supplies defaults only. Explicit `RUST_LOG`, `LOG_FORMAT`,
`LOG_FILE`, and `LOG_ANSI` values take precedence, so an existing `.env` can
deliberately narrow the filter or select a different sink. The profile emits
stage names, an opaque per-process job correlation token, counts, lengths,
durations, configured limits, and stable reason codes. It does not intentionally
emit note content, prompts, vectors, request or response bodies, authorization
values, or database credentials.

### OpenTelemetry (OTLP)

Traces and metrics export over OTLP is **off by default** and requires a
binary built with the `otel` feature (the published images include it). A
signal is exported only when `OTEL_{TRACES,METRICS}_EXPORTER=otlp`, or when
that exporter variable is unset and an OTLP endpoint variable is set. See
[Observability](#/operations-observability) for spans, metrics, propagation and
redaction.

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `OTEL_SDK_DISABLED` | Boolean | `false` | `true` disables all export regardless of other variables |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | URL | None | Collector endpoint for both signals; setting it enables traces and metrics unless an exporter variable says `none` |
| `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT` / `OTEL_EXPORTER_OTLP_METRICS_ENDPOINT` | URL | None | Per-signal endpoint; enables that signal |
| `OTEL_TRACES_EXPORTER` / `OTEL_METRICS_EXPORTER` | String | unset | `otlp` enables, `none` disables; any other value fails startup |
| `OTEL_EXPORTER_OTLP_PROTOCOL` | String | `http/protobuf` | `http/protobuf` or `grpc`; per-signal `OTEL_EXPORTER_OTLP_{TRACES,METRICS}_PROTOCOL` override it; other values fail startup |
| `OTEL_EXPORTER_OTLP_HEADERS` | String | None | Collector authentication headers (secret); per-signal variants supported |
| `OTEL_EXPORTER_OTLP_TIMEOUT` | Integer (ms) | `10000` | Export timeout |
| `OTEL_SERVICE_NAME` | String | `fortemi-api` | `service.name` resource attribute |
| `OTEL_RESOURCE_ATTRIBUTES` | String | None | Extra resource attributes; never put tenant ids or secrets here |
| `OTEL_TRACES_SAMPLER` / `OTEL_TRACES_SAMPLER_ARG` | String | `parentbased_always_on` | Standard sampler selection |
| `OTEL_METRIC_EXPORT_INTERVAL` | Integer (ms) | `60000` | Metric push interval |
| `OTEL_BSP_SCHEDULE_DELAY` | Integer (ms) | `5000` | Span batch delay (other `OTEL_BSP_*` variables also apply) |
| `FORTEMI_OTEL_TRACES_FILTER` | String | `info` | `tracing` filter directives selecting which spans are exported; invalid directives fail startup |
| `OTEL_LOGS_EXPORTER` | String | — | Not supported; values other than `none` log a warning. Use `LOG_FORMAT=json`, whose request and job lines carry `trace_id`/`span_id` |

**API debugging:**
```bash
RUST_LOG=matric_api=debug,info
```

**Inference debugging:**
```bash
RUST_LOG=matric_inference=debug,info
```

**Search debugging:**
```bash
RUST_LOG=matric_db=debug,matric_search=debug,info
```

**Full debug (verbose):**
```bash
RUST_LOG=debug
```

**Specific module debugging:**
```bash
RUST_LOG=matric_api::routes::search=trace,info
```

### Background Worker

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `WORKER_ENABLED` | Boolean | `true` | Enable background job processing (embeddings, linking, cleanup). Alias: `JOB_WORKER_ENABLED`. |
| `JOB_WORKER_ENABLED` | Boolean | `true` | Enable/disable job processing in the worker process (takes precedence when set). |
| `WORKER_THREADS` | Integer | CPU cores | Number of Tokio worker threads for background jobs |
| `JOB_POLL_INTERVAL_MS` | Integer | `60000` | Safety-net polling interval in milliseconds. The worker is event-driven (woken by NOTIFY); this interval only triggers as a fallback for crash recovery and race conditions. |
| `JOB_MAX_CONCURRENT` | Integer | `4` | Maximum number of jobs that can run concurrently in the worker |
| `JOB_TIMEOUT_SECS` | Integer | `1800` (`600` in the bundle) | Outer wall-clock limit for every handler. Provider request timeouts remain separate. Must be 30-7200. |
| `JOB_STALE_REAP_INTERVAL_SECS` | Integer | `30` | Periodic stale-running recovery cadence. Must be 1-300. The stale age is always derived as 2x `JOB_TIMEOUT_SECS`. |
| `JOB_RETRY_BASE_DELAY_MS` | Integer | `5000` | Base delay for transient retries |
| `JOB_RETRY_RATE_LIMIT_BASE_DELAY_MS` | Integer | `30000` | Base delay for rate-limited upstream retries |
| `JOB_RETRY_TIMEOUT_BASE_DELAY_MS` | Integer | `15000` | Base delay for timed-out jobs |
| `JOB_RETRY_STALE_BASE_DELAY_MS` | Integer | `30000` | Base delay after stale-worker recovery |
| `JOB_RETRY_MAX_DELAY_MS` | Integer | `3600000` | Finite cap for every retry delay |
| `JOB_RETRY_JITTER_PERCENT` | Integer | `20` | Deterministic jitter window, from 0 through 100 |

**Example:**
```bash
WORKER_ENABLED=true
WORKER_THREADS=4
JOB_POLL_INTERVAL_MS=60000
JOB_MAX_CONCURRENT=4
JOB_TIMEOUT_SECS=120
JOB_STALE_REAP_INTERVAL_SECS=30
JOB_RETRY_BASE_DELAY_MS=5000
JOB_RETRY_MAX_DELAY_MS=3600000
JOB_RETRY_JITTER_PERCENT=20
```

Worker safety settings are parsed strictly. Invalid booleans, zero or
out-of-range concurrency, poll intervals outside 100-300000 ms, retry bases
outside 100-600000 ms, retry caps below a configured base, and jitter outside
0-100 stop startup with a configuration error. `JOB_TIMEOUT_SECS=120`, for
example, produces a 240-second stale threshold at runtime; it does not use the
compiled default.

### Chat (Synchronous LLM)

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `CHAT_MAX_CONCURRENT` | Integer | `1` | Maximum concurrent chat requests hitting the GPU. Chat bypasses the job queue and calls Ollama directly via a `tokio::Semaphore`. When all permits are in use, new requests return 503. Increase if VRAM allows parallel inference. |

**Example:**
```bash
# Allow 2 concurrent chat sessions (requires sufficient VRAM)
CHAT_MAX_CONCURRENT=2
```

### Real-Time Events

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `MATRIC_EVENT_BUS_CAPACITY` | Integer | `256` | Broadcast channel capacity for the internal event bus. Increase for high-traffic deployments. |
| `SSE_REPLAY_BUFFER_SIZE` | Integer | `1024` | Number of past events retained in the SSE replay buffer for `Last-Event-ID` reconnection support. |
| `SSE_COALESCE_WINDOW_MS` | Integer | `500` | Deduplication window in milliseconds for low-priority SSE events (e.g., `job.progress`). Events with the same coalescing key are deduplicated within this window, keeping only the latest. Set to `0` to disable. |
| `MATRIC_WEBHOOK_TIMEOUT_SECS` | Integer | `10` | Timeout in seconds for outgoing webhook HTTP requests. |

**Example:**
```bash
MATRIC_EVENT_BUS_CAPACITY=512
SSE_REPLAY_BUFFER_SIZE=2048
SSE_COALESCE_WINDOW_MS=500
MATRIC_WEBHOOK_TIMEOUT_SECS=10
```

### File Storage

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `FILE_STORAGE_PATH` | String | `/var/lib/matric/files` | Directory for storing uploaded file attachments on disk |

**Example:**
```bash
FILE_STORAGE_PATH=/mnt/data/matric/files
```

### Tus Resumable Uploads

Settings for the tus v1.0.0 resumable upload protocol. See [File Attachments Guide](#/core-systems-attachments) for protocol details.

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `TUS_UPLOAD_EXPIRY_HOURS` | Integer | `24` | Hours before an incomplete tus upload session expires and is cleaned up |
| `TUS_CHUNK_MAX_SIZE` | Integer | `52428800` | Maximum chunk size in bytes for tus PATCH requests (default: 50 MB) |

**Example:**
```bash
TUS_UPLOAD_EXPIRY_HOURS=48       # 2 days for slow connections
TUS_CHUNK_MAX_SIZE=104857600     # 100 MB chunks for fast networks
```

### Memory Management

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `MAX_MEMORIES` | Integer | `10` | Maximum number of **live** memory archives in the database |
| `DEFAULT_ARCHIVE_CACHE_TTL` | Integer | `60` | Cache TTL in seconds for the default archive lookup. Reduces database lookups for the default memory on high-traffic deployments. |
| `DISABLE_SUPPORT_MEMORY` | Boolean | `false` | Set to `true` to skip automatic loading of the built-in `fortemi-docs` support archive on first boot. |

**Example:**
```bash
# Scale with your hardware (see capacity formula below)
MAX_MEMORIES=50   # 16GB RAM, 100GB disk
MAX_MEMORIES=200  # 32GB RAM, 500GB disk
MAX_MEMORIES=500  # 64GB+ RAM, 1TB+ disk
```

**Capacity Planning:**

Each empty memory adds ~1MB schema overhead (41 tables + indexes). The real cost is data growth within each memory. Average storage per note (with 20% attachment rate):

| Component | Per Note | Per 1,000 Notes |
|-----------|----------|-----------------|
| Note metadata + content | ~11 KB | 11 MB |
| Embeddings (768-dim) | ~3 KB | 3 MB |
| Attachments (avg 500KB, 20% rate) | ~100 KB | 100 MB |
| Thumbnails (100KB, 20% rate) | ~20 KB | 20 MB |
| **Total average** | **~134 KB** | **~134 MB** |

**Capacity formula:**
```
max_total_notes = available_storage / 134 KB
MAX_MEMORIES = max_total_notes / target_notes_per_memory
```

**Recommended limits by hardware tier:**

| Tier | RAM | Storage | MAX_MEMORIES | Notes per Memory | Total Notes |
|------|-----|---------|--------------|------------------|-------------|
| Tier 1 (Minimum) | 8 GB | 10 GB | 10 | ~5,000 | ~50,000 |
| Tier 2 (Standard) | 16 GB | 100 GB | 50 | ~20,000 | ~1,000,000 |
| Tier 3 (Performance) | 32 GB | 500 GB | 200 | ~50,000 | ~10,000,000 |
| Tier 4 (Professional) | 64 GB+ | 1 TB+ | 500 | ~50,000 | ~25,000,000 |

**Memory Limits:**
- `MAX_MEMORIES` limits **live** memories (schemas in the database), not the total number you can ever create
- Export memories as shards (`POST /api/v1/shards/export`), delete them to free slots, and re-import later — there is no limit on the number of archived shards you can store on disk
- Attempting to create memories beyond `MAX_MEMORIES` returns HTTP 400
- Check current usage via `GET /api/v1/memories/overview`
- Each memory adds minimal overhead (<1MB metadata + indexes); data growth is the real constraint
- Notes without attachments are much smaller (~14 KB each) — adjust estimates for your workload

### Request Headers

| Header | Values | Description |
|--------|--------|-------------|
| `X-Fortemi-Memory` | Memory name | Routes request to specified memory (default: "default") |
| `Authorization` | Bearer token | API authentication (when `REQUIRE_AUTH=true`) |

The `X-Fortemi-Memory` header routes all API requests to a specific memory archive. Without this header, requests operate on the `default` memory. See the [Multi-Memory Guide](#/core-systems-multi-memory) for details.

### Ollama Inference

Ollama is the default inference backend for local LLM inference without API costs.

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `OLLAMA_BASE` | String | `http://127.0.0.1:11434` | Ollama API endpoint URL (primary variable read by the backend) |
| `OLLAMA_URL` | String | `http://127.0.0.1:11434` | Alias for `OLLAMA_BASE` (checked as fallback by the vision handler and content summarizer) |
| `OLLAMA_HOST` | String | `http://localhost:11434` | Alias used by the Ollama discovery service |
| `OLLAMA_EMBED_MODEL` | String | `nomic-embed-text` | Model name for generating embeddings |
| `OLLAMA_GEN_MODEL` | String | `qwen3.5:9b` | Model name for text generation (standard/failover tier) |
| `OLLAMA_EMBED_DIM` | Integer | `768` | Vector dimensionality for embeddings. Must match the model's output dimension. |
| `MATRIC_EMBED_TIMEOUT_SECS` | Integer | `30` | Timeout in seconds for embedding requests to Ollama |
| `MATRIC_GEN_TIMEOUT_SECS` | Integer | `120` | Timeout in seconds for generation requests to Ollama |
| `MATRIC_OLLAMA_URL` | String | `http://127.0.0.1:11434` | Ollama URL used by the TOML-based inference config path |
| `MATRIC_OLLAMA_EMBEDDING_MODEL` | String | `nomic-embed-text` | Embedding model used by the TOML-based inference config path |
| `MATRIC_OLLAMA_GENERATION_MODEL` | String | `qwen3.5:9b` | Generation model used by the TOML-based inference config path |

**Example (Docker Desktop - macOS/Windows):**
```bash
OLLAMA_BASE=http://host.docker.internal:11434
OLLAMA_EMBED_MODEL=nomic-embed-text
OLLAMA_GEN_MODEL=llama3.2:3b
OLLAMA_EMBED_DIM=768
```

**Example (Linux with Docker):**
```bash
OLLAMA_BASE=http://host.docker.internal:11434
OLLAMA_EMBED_MODEL=nomic-embed-text
OLLAMA_GEN_MODEL=qwen2.5:7b
OLLAMA_EMBED_DIM=768
```

The URL requires the compose `host-gateway` mapping and an Ollama listener on
the exact Docker gateway address. Follow
[Ollama Connectivity](#/operations-ollama-connectivity); do not assume a
fixed bridge IP.

**Example (Performance Tuning):**
```bash
OLLAMA_BASE=http://localhost:11434
OLLAMA_EMBED_MODEL=nomic-embed-text
OLLAMA_GEN_MODEL=qwen2.5:7b
MATRIC_EMBED_TIMEOUT_SECS=30
MATRIC_GEN_TIMEOUT_SECS=180
```

### OpenAI Inference

The OpenAI backend supports OpenAI's cloud API and any OpenAI-compatible endpoint (Azure OpenAI, vLLM, LocalAI, LM Studio, etc.).

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `MATRIC_INFERENCE_DEFAULT` | String | `ollama` | Default inference provider selection: `ollama`, `openai`, `openrouter`, or `llamacpp` |
| `OPENAI_API_KEY` | String | None | API key for OpenAI cloud (required for OpenAI cloud) |
| `OPENAI_BASE_URL` | String | `https://api.openai.com/v1` | OpenAI API base URL or compatible endpoint |
| `OPENAI_EMBED_MODEL` | String | `text-embedding-3-small` | Model name for embeddings |
| `OPENAI_GEN_MODEL` | String | `gpt-oss:20b` | Model name for text generation |
| `OPENAI_EMBED_DIM` | Integer | `1536` | Vector dimensionality for embeddings |
| `OPENAI_TIMEOUT` | Integer | `30` | Request timeout in seconds |
| `OPENAI_SKIP_TLS_VERIFY` | Boolean | `false` | Disable TLS certificate verification (insecure, for testing only) |
| `OPENAI_HTTP_REFERER` | String | None | Optional `HTTP-Referer` header sent with requests (useful for OpenRouter and compatible proxies) |
| `OPENAI_X_TITLE` | String | None | Optional `X-Title` header for identification in compatible API dashboards |
| `MATRIC_OPENAI_URL` | String | `https://api.openai.com/v1` | OpenAI URL used by the TOML-based inference config path |
| `MATRIC_OPENAI_API_KEY` | String | None | API key used by the TOML-based inference config path |
| `MATRIC_OPENAI_EMBEDDING_MODEL` | String | `text-embedding-3-small` | Embedding model used by the TOML-based inference config path |
| `MATRIC_OPENAI_GENERATION_MODEL` | String | `gpt-4o-mini` | Generation model used by the TOML-based inference config path |

**Example (OpenAI Cloud):**
```bash
MATRIC_INFERENCE_DEFAULT=openai
OPENAI_API_KEY=<OPENAI_API_KEY>
OPENAI_BASE_URL=https://api.openai.com/v1
OPENAI_EMBED_MODEL=text-embedding-3-small
OPENAI_GEN_MODEL=gpt-4o-mini
OPENAI_EMBED_DIM=1536
OPENAI_TIMEOUT=120
```

**Example (Azure OpenAI):**
```bash
MATRIC_INFERENCE_DEFAULT=openai
OPENAI_API_KEY=your-azure-key
OPENAI_BASE_URL=https://your-resource.openai.azure.com/openai/deployments/your-deployment
OPENAI_EMBED_MODEL=text-embedding-ada-002
OPENAI_GEN_MODEL=gpt-4
```

**Example (vLLM Self-Hosted):**
```bash
MATRIC_INFERENCE_DEFAULT=openai
OPENAI_API_KEY=token
OPENAI_BASE_URL=http://vllm-server:8000/v1
OPENAI_GEN_MODEL=meta-llama/Llama-3.1-8B-Instruct
OPENAI_TIMEOUT=180
```

**Example (LocalAI):**
```bash
MATRIC_INFERENCE_DEFAULT=openai
OPENAI_API_KEY=localai
OPENAI_BASE_URL=http://localhost:8080/v1
OPENAI_EMBED_MODEL=text-embedding-ada-002
OPENAI_GEN_MODEL=gpt-3.5-turbo
```

### MCP Server

The MCP (Model Context Protocol) server provides Claude/AI integration.

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `ISSUER_URL` | String | None | External base URL for OAuth and MCP discovery (required for MCP) |
| `MCP_CLIENT_ID` | String | None | OAuth client ID for token introspection (required for MCP auth) |
| `MCP_CLIENT_SECRET` | String | None | OAuth client secret for token introspection (required for MCP auth) |
| `MCP_BASE_URL` | String | `${ISSUER_URL}/mcp` | MCP protected resource URL (derived from ISSUER_URL) |
| `MCP_TRANSPORT` | String | `http` | Transport mode: `stdio` (direct process) or `http` (network) |
| `MCP_PORT` | Integer | `3001` | Port for MCP HTTP server (when transport=http) |
| `MCP_BASE_PATH` | String | `/mcp` | URL path prefix for the MCP server (when transport=http) |
| `MATRIC_API_URL` | URL | None | API server URL for the MCP server. Checked first. HTTP(S) only; embedded credentials are rejected. |
| `FORTEMI_URL` | URL | None | API server URL used when `MATRIC_API_URL` is unset. |
| `MCP_API_LAYOUT` | String | None | `bundle` or `sidecar` declares that the API runs alongside the MCP server; with neither URL set the MCP server then uses `http://127.0.0.1:${MCP_LOCAL_API_PORT}`. The Docker bundle sets `bundle`. |
| `MCP_LOCAL_API_PORT` | Integer | `3000` | Local API port for `MCP_API_LAYOUT`. |
| `REQUIRE_AUTH` / `I_UNDERSTAND_NO_AUTH` | Boolean | `true` / `false` | The MCP HTTP transport follows the API pairing: a bearer token is required unless `REQUIRE_AUTH=false` is paired with `I_UNDERSTAND_NO_AUTH=true`. `REQUIRE_AUTH=false` alone, or with `FORTEMI_MULTI_TENANT=true`, stops startup. |
| `MCP_RESOURCE_DOCUMENTATION_URL` | URL | `https://docs.fortemi.com/server/#/developers-mcp` | Public curated MCP guide advertised through protected-resource metadata. HTTP(S) only; embedded credentials are rejected. |
| `FORTEMI_API_KEY` | String | None | API key for the MCP server to authenticate with the Fortemi API (when `REQUIRE_AUTH=true`). |

The MCP server has no hosted default (#1171). It resolves the API as
`MATRIC_API_URL`, then `FORTEMI_URL`, then the co-located API when
`MCP_API_LAYOUT` is set; otherwise it exits at startup with a configuration error.
`ISSUER_URL` is never used as the API address. Links shown to users (upload and
download commands) use `ISSUER_URL` when set, otherwise the resolved API URL.

**Example (Docker Bundle):**
```bash
ISSUER_URL=https://memory.example.com
MCP_CLIENT_ID=<MCP_CLIENT_ID>
MCP_CLIENT_SECRET=<MCP_CLIENT_SECRET>
MCP_BASE_URL=https://memory.example.com/mcp
MCP_TRANSPORT=http
MCP_PORT=3001
```

**Example (Claude Desktop - stdio):**
```bash
MCP_TRANSPORT=stdio
MATRIC_API_URL=http://localhost:3000
```

**OAuth Client Registration:**

Before configuring MCP, register an OAuth client for token introspection:

```bash
curl -X POST http://localhost:3000/oauth/register \
  -H "Content-Type: application/json" \
  -d '{
    "client_name": "MCP Server",
    "grant_types": ["client_credentials"],
    "scope": "mcp read write"
  }'
```

Save the returned `client_id` and `client_secret` to `MCP_CLIENT_ID` and `MCP_CLIENT_SECRET`.

### Search Tuning

These feature flags control advanced search capabilities. They are disabled by default because they increase database complexity and require specific PostgreSQL extensions.

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `FTS_WEBSEARCH_TO_TSQUERY` | Boolean | `true` | Enable search operators (OR, NOT, phrase search with quotes) |
| `FTS_SCRIPT_DETECTION` | Boolean | `false` | Auto-detect query language/script for optimal tokenization |
| `FTS_TRIGRAM_FALLBACK` | Boolean | `false` | Enable emoji and symbol search via pg_trgm trigram indexes |
| `FTS_BIGRAM_CJK` | Boolean | `false` | Enable optimized CJK (Chinese/Japanese/Korean) search via pg_bigm |
| `FTS_MULTILINGUAL_CONFIGS` | Boolean | `false` | Enable language-specific FTS configurations for stemming |

**Why These Are Disabled by Default:**

- **FTS_SCRIPT_DETECTION**: Adds complexity to query processing; only needed for mixed-language queries
- **FTS_TRIGRAM_FALLBACK**: Requires pg_trgm extension; only needed for emoji/symbol search
- **FTS_BIGRAM_CJK**: Requires pg_bigm extension (not installed by default); only for CJK languages
- **FTS_MULTILINGUAL_CONFIGS**: Requires multiple FTS dictionaries; increases storage and index size

**Example (Minimal - English Only):**
```bash
FTS_WEBSEARCH_TO_TSQUERY=true
FTS_SCRIPT_DETECTION=false
FTS_TRIGRAM_FALLBACK=false
FTS_BIGRAM_CJK=false
FTS_MULTILINGUAL_CONFIGS=false
```

**Example (Multilingual Team):**
```bash
FTS_WEBSEARCH_TO_TSQUERY=true
FTS_SCRIPT_DETECTION=true
FTS_TRIGRAM_FALLBACK=true
FTS_BIGRAM_CJK=false
FTS_MULTILINGUAL_CONFIGS=true
```

**Example (Full CJK Support):**
```bash
FTS_WEBSEARCH_TO_TSQUERY=true
FTS_SCRIPT_DETECTION=true
FTS_TRIGRAM_FALLBACK=true
FTS_BIGRAM_CJK=true
FTS_MULTILINGUAL_CONFIGS=true
```

**Performance Impact:**

Enabling all flags increases:
- Index storage by approximately 30-50%
- Index build time by 2-3x
- Query planning overhead by 10-20ms per query

For small installations (< 10,000 notes), enable only the features you need. For large installations (> 100,000 notes), test performance impact before enabling.

### Extraction Pipeline

These variables control the multi-tier concept extraction cascade: GLiNER (tier 0, CPU-based NER) → fast model (tier 1) → standard model (tier 2).

#### Concept Extraction

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `GLINER_BASE_URL` | String | `http://gliner:8090` (Docker bundle) | GLiNER NER service URL for CPU-based entity extraction (tier 0). Set to empty to disable. |
| `GLINER_MODEL` | String | (set by GLiNER sidecar) | GLiNER model name, consumed by the GLiNER sidecar container (e.g., `urchade/gliner_large-v2.1`). |
| `GLINER_THRESHOLD` | Float | (set by GLiNER sidecar) | Entity confidence threshold for the GLiNER sidecar (e.g., `0.3`). |
| `EXTRACTION_TARGET_CONCEPTS` | Integer | `5` | Target number of concepts to extract per note. GLiNER→fast model escalation triggers when below this threshold; fast→standard model escalation triggers at < target/2 (i.e., 3 with the default of 5). |
| `MATRIC_FAST_GEN_MODEL` | String | `qwen3.5:9b` | Fast generation model (tier 1) used for concept tagging and reference extraction when GLiNER yields too few results. Large documents are automatically chunked. Set to empty to disable. |
| `MATRIC_FAST_GEN_TIMEOUT_SECS` | Integer | `60` | Timeout in seconds for fast model generation requests. |
| `OLLAMA_GEN_MODEL` | String | `qwen3.5:9b` | Standard generation model (tier 2) used as failover when the fast model also yields insufficient concepts. |

**Extraction cascade:**
```
GLiNER (tier 0, ~300ms, CPU)
  → if concepts < EXTRACTION_TARGET_CONCEPTS
    → MATRIC_FAST_GEN_MODEL (tier 1, chunked)
      → if concepts < EXTRACTION_TARGET_CONCEPTS / 2
        → OLLAMA_GEN_MODEL (tier 2, full context)
```

**Example (Docker bundle defaults):**
```bash
GLINER_BASE_URL=http://gliner:8090
EXTRACTION_TARGET_CONCEPTS=5
MATRIC_FAST_GEN_MODEL=qwen3.5:9b
OLLAMA_GEN_MODEL=qwen3.5:9b
```

**Example (disable GLiNER, LLM-only extraction):**
```bash
GLINER_BASE_URL=
EXTRACTION_TARGET_CONCEPTS=5
MATRIC_FAST_GEN_MODEL=qwen3.5:9b
OLLAMA_GEN_MODEL=qwen3.5:9b
```

**Example (higher concept density for rich taxonomies):**
```bash
EXTRACTION_TARGET_CONCEPTS=10
MATRIC_FAST_GEN_MODEL=qwen3.5:9b
OLLAMA_GEN_MODEL=qwen3.5:9b
```

#### Embedding Enrichment

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `EMBED_CONCEPT_MAX_DOC_FREQ` | Float | `0.8` | Maximum document frequency ratio for concepts included in embedding text enrichment. Concepts appearing in more than this fraction of notes are treated as "stopwords" and excluded. Range: 0.01–1.0. |
| `EMBED_INSTRUCTION_PREFIX` | String | `clustering: ` | Instruction prefix prepended to embedding text. `nomic-embed-text` supports `clustering: `, `search_document: `, and `classification: `. Set to empty string to disable. |

**Example:**
```bash
EMBED_CONCEPT_MAX_DOC_FREQ=0.8
EMBED_INSTRUCTION_PREFIX=clustering:
```

#### Vision (Image Description)

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `OLLAMA_VISION_MODEL` | String | `qwen3.5:9b` | Ollama vision model for image description and 3D model rendering. Set to empty to disable image extraction. Requires Ollama with a vision-capable model pulled. qwen3.5:9b is natively multimodal (unified generation and vision). |

**Example:**
```bash
OLLAMA_VISION_MODEL=qwen3.5:9b  # natively multimodal; also used as fast gen model
# OLLAMA_VISION_MODEL=llava:7b  # Alternative (vision-only model)
# OLLAMA_VISION_MODEL=          # Disable
```

#### Audio Transcription (Whisper)

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `WHISPER_BASE_URL` | String | `http://localhost:8000` | URL for the Whisper-compatible transcription service. Set to empty to disable audio transcription. Deploy via `docker-compose.whisper.yml`. |
| `WHISPER_MODEL` | String | `Systran/faster-distil-whisper-large-v3` | Whisper model name to use for transcription. |

**Example:**
```bash
WHISPER_BASE_URL=http://host.docker.internal:8000
WHISPER_MODEL=Systran/faster-distil-whisper-large-v3
```

#### 3D Model Rendering

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `RENDERER_URL` | String | `http://localhost:8080` | URL for the Open3D renderer used for GLB/3D model multi-view rendering. The Docker bundle includes the renderer at this default address. Set to a custom URL for external renderer deployments. |

**Example:**
```bash
RENDERER_URL=http://localhost:8080
```

#### OCR and Document Processing

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `OCR_ENABLED` | Boolean | `false` | Enable OCR-based text extraction for scanned PDFs and images. Requires LibreOffice and Tesseract. |
| `LIBREOFFICE_PATH` | String | `/usr/bin/libreoffice` | Path to the LibreOffice binary for document conversion (DOCX, XLSX, PPTX to PDF). |

**Example:**
```bash
OCR_ENABLED=true
LIBREOFFICE_PATH=/usr/bin/libreoffice
```

### Graph Linking

These variables tune the knowledge graph structure. All graph variables are read at job execution time — no restart required for changes.

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `GRAPH_LINKING_STRATEGY` | String | `hnsw_heuristic` | Linking strategy: `hnsw_heuristic` (HNSW Algorithm 4, diverse neighbor selection — recommended) or `threshold` (legacy epsilon-threshold). |
| `GRAPH_K_NEIGHBORS` | Integer | `0` (adaptive) | Maximum neighbors per node (M in HNSW). `0` enables adaptive mode: k = log₂(N) clamped to [5, 15]. Set explicitly (e.g., `8`) to override adaptive computation. |
| `GRAPH_MIN_SIMILARITY` | Float | `0.5` | Absolute similarity floor — no edges are created below this cosine similarity regardless of strategy. Range: 0.0–1.0. |
| `GRAPH_EXTEND_CANDIDATES` | Boolean | `false` | Extend HNSW candidate set with neighbors-of-neighbors (Algorithm 4 option). Increases recall at the cost of more comparisons. |
| `GRAPH_KEEP_PRUNED` | Boolean | `false` | Fill remaining neighbor slots from pruned candidates when the candidate set is exhausted (Algorithm 4 option). |
| `GRAPH_TAG_BOOST_WEIGHT` | Float | `0.3` | Weight for SKOS tag overlap in the blended linking score. `blended = (embedding_sim * (1 - w)) + (tag_overlap * w)`. Set to `0.0` to disable tag-based boost. Range: 0.0–1.0. |
| `GRAPH_NORMALIZATION_GAMMA` | Float | `1.0` | Gamma exponent for edge weight normalization during graph traversal. Applied as `normalized = ((score - min) / (max - min)) ^ gamma`. Values >1.0 amplify top-end differences; <1.0 compress them. Range: 0.1–5.0. |
| `GRAPH_SNN_THRESHOLD` | Float | `0.10` | Shared Nearest Neighbor pruning threshold. Edges with SNN score below this are pruned during `recompute_snn_scores`. SNN(A,B) = \|kNN(A) ∩ kNN(B)\| / k. Range: 0.0–1.0. |
| `GRAPH_SNN_MIN_RETENTION_RATIO` | Float | `0.05` | Fail-closed minimum fraction of semantic edges an SNN plan may retain. A lower plan is safety-aborted before mutation. Range: 0.0–1.0. |
| `GRAPH_SNN_MIN_RETAINED_MEAN_DEGREE` | Float | `1.0` | Fail-closed minimum mean degree after proposed SNN pruning across previously linked nodes. Range: 0.0–100.0. |
| `GRAPH_SNN_ALLOW_AGGRESSIVE_PRUNING` | Boolean | `false` | Explicit job-time override for a plan that violates either SNN retention guard. Use only after reviewing a dry-run. |
| `GRAPH_COMMUNITY_RESOLUTION` | Float | `1.0` | Louvain community detection resolution parameter. Higher = more, smaller communities; lower = fewer, larger communities. Range: 0.1–10.0. |
| `GRAPH_PFNET_Q` | Integer | `2` | PFNET graph sparsification q parameter. q=2 is equivalent to the Relative Neighborhood Graph (Toussaint 1980). Higher q produces sparser graphs approaching the MST. Range: 2–10. |
| `GRAPH_STRUCTURAL_SCORE` | Float | `0.5` | Edge score assigned to structural (same-collection) edges. Controls the "gravity well" strength pulling exploration toward notes in the same collection. Range: 0.0–1.0. |

**Example (defaults — suitable for most deployments):**
```bash
GRAPH_LINKING_STRATEGY=hnsw_heuristic
GRAPH_K_NEIGHBORS=0
GRAPH_MIN_SIMILARITY=0.5
GRAPH_EXTEND_CANDIDATES=false
GRAPH_KEEP_PRUNED=false
GRAPH_TAG_BOOST_WEIGHT=0.3
GRAPH_NORMALIZATION_GAMMA=1.0
GRAPH_SNN_THRESHOLD=0.10
GRAPH_SNN_MIN_RETENTION_RATIO=0.05
GRAPH_SNN_MIN_RETAINED_MEAN_DEGREE=1.0
GRAPH_SNN_ALLOW_AGGRESSIVE_PRUNING=false
GRAPH_COMMUNITY_RESOLUTION=1.0
GRAPH_PFNET_Q=2
GRAPH_STRUCTURAL_SCORE=0.5
```

**Example (denser graph for tightly-related content):**
```bash
GRAPH_LINKING_STRATEGY=hnsw_heuristic
GRAPH_K_NEIGHBORS=12
GRAPH_MIN_SIMILARITY=0.6
GRAPH_TAG_BOOST_WEIGHT=0.4
GRAPH_NORMALIZATION_GAMMA=1.5
```

### OpenRouter Inference

OpenRouter provides access to 100+ LLMs via a single API. It is opt-in: the `OPENROUTER_API_KEY` variable activates the provider.

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `OPENROUTER_API_KEY` | String | None | OpenRouter API key. Setting this variable enables the OpenRouter provider for generation tasks. |
| `OPENROUTER_BASE_URL` | String | `https://openrouter.ai/api/v1` | OpenRouter API base URL. |
| `OPENROUTER_TIMEOUT` | Integer | `300` | Request timeout in seconds for OpenRouter calls. |
| `OPENROUTER_HTTP_REFERER` | String | None | Optional `HTTP-Referer` header sent to OpenRouter for attribution and rate limit exemptions. |
| `OPENROUTER_X_TITLE` | String | None | Optional `X-Title` header sent to OpenRouter for display in the OpenRouter dashboard. |

**Example:**
```bash
OPENROUTER_API_KEY=<OPENROUTER_API_KEY>
OPENROUTER_BASE_URL=https://openrouter.ai/api/v1
OPENROUTER_TIMEOUT=300
OPENROUTER_HTTP_REFERER=https://memory.example.com
OPENROUTER_X_TITLE=Matric Memory
```

### Build Information

These variables are set automatically by the CI/CD pipeline and are read-only at runtime. They are exposed via the `/health` endpoint for build tracing.

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `MATRIC_GIT_SHA` | String | `unknown` | Git commit SHA of the running build. Set by CI during image build. |
| `MATRIC_BUILD_DATE` | String | `unknown` | Build timestamp. Set by CI during image build. |

## Inference Configuration (inference.toml)

The `inference.toml` file provides structured configuration for inference backends. It supports both Ollama and OpenAI configurations, with the ability to use different backends for different operations.

### File Location

```bash
# Development
./inference.toml

# Production (Docker)
/app/inference.toml
```

### Full Configuration Example

```toml
# =============================================================================
# Inference Backend Configuration
# =============================================================================
# This file configures LLM inference backends for embeddings and generation.
# Supports Ollama (local) and OpenAI (cloud or compatible APIs).

[inference]
# Backend selection: "ollama" or "openai"
# Can be overridden by MATRIC_INFERENCE_DEFAULT environment variable
backend = "ollama"

# =============================================================================
# Ollama Configuration (Local LLM)
# =============================================================================
[inference.ollama]
# Ollama API endpoint
url = "http://localhost:11434"

# Model for generating embeddings
# Recommended: nomic-embed-text (768d), mxbai-embed-large (1024d)
embedding_model = "nomic-embed-text"

# Model for text generation (optional)
# Recommended: llama3.2:3b (fast), qwen2.5:7b (quality), llama3.1:8b (balanced)
generation_model = "llama3.2:3b"

# Embedding vector dimensionality
# Must match the model's output dimension
embedding_dimension = 768

# Context window size in tokens (optional)
# Larger values allow more context but use more memory
# num_ctx = 8192

# GPU layers to offload (optional)
# 99 = all layers on GPU (recommended for dedicated GPU)
# 0 = CPU only
# num_gpu = 99

# Concurrent request processing (optional)
# Higher values improve throughput but increase memory usage
# num_parallel = 1

# =============================================================================
# OpenAI Configuration (Cloud or Compatible APIs)
# =============================================================================
[inference.openai]
# OpenAI API base URL
# OpenAI cloud: https://api.openai.com/v1
# Azure: https://YOUR-RESOURCE.openai.azure.com/openai/deployments/YOUR-DEPLOYMENT
# vLLM: http://localhost:8000/v1
# LocalAI: http://localhost:8080/v1
base_url = "https://api.openai.com/v1"

# API key (can use environment variable reference)
# For cloud: <OPENAI_API_KEY>
# For local servers: any value (usually ignored)
api_key = "${OPENAI_API_KEY}"

# Model for generating embeddings
# OpenAI: text-embedding-3-small, text-embedding-3-large
# Azure: text-embedding-ada-002
embedding_model = "text-embedding-3-small"

# Model for text generation
# OpenAI: gpt-4o-mini, gpt-4o, gpt-4-turbo
# Azure: gpt-4, gpt-35-turbo
generation_model = "gpt-4o-mini"

# Embedding vector dimensionality
# text-embedding-3-small: 1536
# text-embedding-3-large: 3072
embedding_dimension = 1536

# Request timeout in seconds (optional)
# timeout = 120

# Maximum retry attempts (optional)
# max_retries = 3

# Disable TLS verification (insecure, testing only)
# skip_tls_verify = false
```

### Backend Selection

The `[inference]` section controls which backend is used at runtime:

```toml
[inference]
backend = "ollama"  # Use Ollama
```

```toml
[inference]
backend = "openai"  # Use OpenAI
```

This can be overridden by the `MATRIC_INFERENCE_DEFAULT` environment variable:

```bash
export MATRIC_INFERENCE_DEFAULT=openai
```

### Routing by Operation

You can configure different backends for embeddings vs generation by using both configurations and selecting models:

**Use local Ollama for embeddings, cloud OpenAI for generation:**

```toml
[inference]
backend = "ollama"  # Default to Ollama

[inference.ollama]
url = "http://localhost:11434"
embedding_model = "nomic-embed-text"
embedding_dimension = 768
# No generation_model specified

[inference.openai]
base_url = "https://api.openai.com/v1"
api_key = "${OPENAI_API_KEY}"
generation_model = "gpt-4o-mini"
```

The system will use Ollama for embeddings (cost-free, private) and OpenAI for generation (higher quality).

### Fallback Chains

To implement fallback behavior (try local first, fall back to cloud):

1. Configure both backends in `inference.toml`
2. Set primary backend: `backend = "ollama"`
3. When Ollama fails (connection refused, model not found), manually switch to OpenAI via API retry or configuration update

Current implementation does not support automatic fallback. For high availability, consider deploying multiple Ollama instances with load balancing.

## MCP Server Configuration

The MCP server enables integration with Claude Desktop, Claude Code, and other MCP-compatible clients.

### OAuth Setup

Before using the MCP server, you must configure OAuth:

**Step 1: Set ISSUER_URL**

The ISSUER_URL is the external base URL where your Fortémi API is accessible:

```bash
# .env
ISSUER_URL=https://memory.example.com
```

This URL is used for OAuth discovery, token verification, and MCP resource identification.

**Step 2: Register OAuth Client**

Register a client for the MCP server to introspect tokens:

```bash
curl -X POST https://memory.example.com/oauth/register \
  -H "Content-Type: application/json" \
  -d '{
    "client_name": "MCP Server",
    "grant_types": ["client_credentials"],
    "scope": "mcp read write"
  }'
```

Response:
```json
{
  "client_id": "mm_xxxxxxxxxxxxx",
  "client_secret": "xxxxxxxxxxxxx",
  "client_name": "MCP Server",
  "grant_types": ["client_credentials"],
  "scope": "mcp read write"
}
```

**Step 3: Configure MCP Credentials**

Add the credentials to `.env`:

```bash
# .env
ISSUER_URL=https://memory.example.com
MCP_CLIENT_ID=<MCP_CLIENT_ID>
MCP_CLIENT_SECRET=<MCP_CLIENT_SECRET>
```

**Step 4: Restart Services**

```bash
docker compose -f docker-compose.bundle.yml down
docker compose -f docker-compose.bundle.yml up -d
```

**Step 5: Verify**

```bash
curl https://memory.example.com/mcp/.well-known/oauth-protected-resource
```

Expected response:
```json
{
  "resource": "https://memory.example.com/mcp",
  "authorization_servers": ["https://memory.example.com"],
  "scopes_supported": ["read", "write", "mcp"]
}
```

### Transport Modes

The MCP server supports two transport modes:

#### HTTP Transport (Default)

Used for Docker bundle deployments and network access:

```bash
# .env
MCP_TRANSPORT=http
MCP_PORT=3001
MCP_BASE_URL=https://memory.example.com/mcp
```

The MCP server listens on port 3001 and is accessible via HTTP. Configure nginx to proxy `/mcp` to `localhost:3001`.

#### stdio Transport

Used for Claude Desktop when running as a direct subprocess:

```bash
# .env
MCP_TRANSPORT=stdio
MATRIC_API_URL=http://localhost:3000
```

The MCP server communicates via stdin/stdout instead of HTTP. This is configured in Claude Desktop's configuration file.

### Claude Desktop Integration

To connect to Fortemi via stdio transport:

**Configuration File Location:**
- macOS: `~/Library/Application Support/Claude/claude_desktop_config.json`
- Windows: `%APPDATA%\Claude\claude_desktop_config.json`
- Linux: `~/.config/Claude/claude_desktop_config.json`

**Configuration:**

```json
{
  "mcpServers": {
    "fortemi": {
      "command": "node",
      "args": [
        "/absolute/path/to/Fortémi/mcp-server/build/index.js"
      ],
      "env": {
        "MCP_TRANSPORT": "stdio",
        "MATRIC_API_URL": "http://localhost:3000"
      }
    }
  }
}
```

Restart Claude Desktop to load the configuration.

### Claude Code Integration

Claude Code uses URL-based MCP transport:

**Project .mcp.json:**

```json
{
  "mcpServers": {
    "fortemi": {
      "url": "https://memory.example.com/mcp"
    }
  }
}
```

Claude Code will authenticate using OAuth and connect to the MCP server via HTTPS.

## Example Configurations

### Personal (Minimal)

For personal use with local Ollama, no authentication:

```bash
# .env
DATABASE_URL=<DATABASE_URL>
OLLAMA_BASE=http://localhost:11434
OLLAMA_EMBED_MODEL=nomic-embed-text
OLLAMA_EMBED_DIM=768
RUST_LOG=info
REQUIRE_AUTH=false
I_UNDERSTAND_NO_AUTH=true
RATE_LIMIT_ENABLED=false
```

This provides:
- Full-text search (immediate)
- Semantic search (after embedding generation)
- No rate limiting or authentication
- Local inference (no API costs)

### Team (With Auth)

For team deployment with authentication and rate limiting:

```bash
# .env
DATABASE_URL=<DATABASE_URL>
HOST=0.0.0.0
PORT=3000
RUST_LOG=info

# Authentication
REQUIRE_AUTH=true
RATE_LIMIT_ENABLED=true
RATE_LIMIT_REQUESTS=1000
RATE_LIMIT_PERIOD_SECS=60
ISSUER_URL=https://memory.team.com

# MCP (for Claude integration)
MCP_CLIENT_ID=<MCP_CLIENT_ID>
MCP_CLIENT_SECRET=<MCP_CLIENT_SECRET>
MCP_BASE_URL=https://memory.team.com/mcp
MCP_TRANSPORT=http
MCP_PORT=3001

# Ollama (local inference)
OLLAMA_BASE=http://ollama.internal:11434
OLLAMA_EMBED_MODEL=nomic-embed-text
OLLAMA_GEN_MODEL=qwen2.5:7b
OLLAMA_EMBED_DIM=768

# Background worker
WORKER_ENABLED=true
WORKER_THREADS=8
JOB_POLL_INTERVAL_MS=60000

# Logging
LOG_FORMAT=json
LOG_FILE=/var/log/matric/api.log
LOG_ANSI=false
```

This provides:
- OAuth authentication for all API endpoints
- Rate limiting (1000 requests/minute per user)
- MCP integration for Claude
- Optimized Ollama configuration for performance
- Structured JSON logging for analysis

### Enterprise (Full)

For large enterprise deployment with multilingual search, cloud AI, and monitoring:

```bash
# .env
DATABASE_URL=<DATABASE_URL>
HOST=0.0.0.0
PORT=3000
RUST_LOG=matric_api=info,matric_db=warn,matric_inference=info

# Authentication and rate limiting
REQUIRE_AUTH=true
RATE_LIMIT_ENABLED=true
RATE_LIMIT_REQUESTS=10000
RATE_LIMIT_PERIOD_SECS=60
ISSUER_URL=https://knowledge.corp.com

# MCP server
MCP_CLIENT_ID=<MCP_CLIENT_ID>
MCP_CLIENT_SECRET=<MCP_CLIENT_SECRET>
MCP_BASE_URL=https://knowledge.corp.com/mcp
MCP_TRANSPORT=http
MCP_PORT=3001

# Hybrid inference: Local embeddings + Cloud generation
MATRIC_INFERENCE_DEFAULT=ollama
OLLAMA_BASE=http://ollama-cluster.internal:11434
OLLAMA_EMBED_MODEL=nomic-embed-text
OLLAMA_EMBED_DIM=768

OPENAI_API_KEY=<OPENAI_API_KEY>
OPENAI_BASE_URL=https://api.openai.com/v1
OPENAI_GEN_MODEL=gpt-4o
OPENAI_TIMEOUT=180

# Multilingual full-text search
FTS_WEBSEARCH_TO_TSQUERY=true
FTS_SCRIPT_DETECTION=true
FTS_TRIGRAM_FALLBACK=true
FTS_BIGRAM_CJK=false
FTS_MULTILINGUAL_CONFIGS=true

# Background worker optimization
WORKER_ENABLED=true
WORKER_THREADS=16
JOB_POLL_INTERVAL_MS=60000

# Production logging
LOG_FORMAT=json
LOG_FILE=/var/log/matric/api.log
LOG_ANSI=false

# Backup configuration
BACKUP_DEST=/var/backups/Fortémi
BACKUP_SCRIPT_PATH=/app/scripts/backup.sh
```

This provides:
- Enterprise-grade authentication and rate limiting
- Hybrid inference (local embeddings for privacy, cloud generation for quality)
- Full multilingual search support
- Optimized worker configuration for high throughput
- Structured logging for monitoring and analysis
- Automated backup configuration

## Docker-Specific Considerations

### Accessing Services on Docker Host

When running Fortemi in Docker and accessing services on the host machine:

**macOS and Windows (Docker Desktop):**
```bash
# Use host.docker.internal to access host services
OLLAMA_BASE=http://host.docker.internal:11434
```

**Linux:**
```bash
# docker-compose.bundle.yml maps this name with host-gateway.
OLLAMA_BASE=http://host.docker.internal:11434
```

The host Ollama listener must bind only to the resolved gateway address or sit
behind an access-controlled proxy. See
[Ollama Connectivity](#/operations-ollama-connectivity). Host networking
removes network-namespace isolation and is not a connectivity shortcut.

### Environment Variable Files

Docker Compose loads `.env` automatically from the project root. Variables set in `docker-compose.bundle.yml` take precedence over `.env`.

**Precedence (highest to lowest):**
1. Environment variables set in shell
2. Environment variables in `docker-compose.bundle.yml`
3. Variables in `.env` file
4. Built-in defaults

### Container Restart After Changes

Environment variable changes require container restart:

```bash
docker compose -f docker-compose.bundle.yml down
docker compose -f docker-compose.bundle.yml up -d
```

Configuration changes take effect immediately on startup.

## Related Documentation

- [Inference Backends](#/core-systems-inference) - Detailed backend documentation and model selection
- [Operations Guide](./operations.md) - Deployment, monitoring, and troubleshooting
- [Getting Started](./getting-started.md) - Quick start guide for new users
- [MCP Server](#/developers-mcp) - Claude integration and MCP protocol details
- [Multilingual FTS](#/core-systems-multilingual-fts) - Search feature flags and language support
- [Authentication](#/security-authentication) - OAuth setup and user management
- [Multi-Memory Guide](#/core-systems-multi-memory) - Parallel memory archives and federated search
- [Search Guide](#/core-systems-search) - Search modes and query syntax
- [Hardware Planning](#/operations-hardware) - Capacity planning and performance optimization
