# AWS Marketplace delivery plan — #1336

Proposed for a buyer-operated, single-tenant deployment. The [decision record
and owner gates](README.md#owner-decisions--gated-actions) apply to every step.
The suite chart and commercial integrations are planned work.

## Product choice and budget

| Option | Fit and trade-off | Planning estimate after prerequisites |
| --- | --- | --- |
| Container product, Helm 3 on EKS | Recommended. Reuse split workloads and independent scaling. Buyer operates persistence, ingress and identity. Regional image rewriting and license tests are the main risks. | 4–6 engineering weeks |
| EKS add-on | Intended for cluster operational capabilities. An application with its own database migration and sign-in lifecycle is a poor fit. Eligibility would need confirmation. | At least the Helm work plus eligibility and compatibility testing |
| AMI | Useful for VM-only buyers. Adds OS patching, bootstrapping, backup and HA work and a second update path. | 6–9 engineering weeks |
| SaaS | Removes cluster work for buyers. Transfers data custody, tenancy, uptime, provisioning and billing operations to the seller. | 12+ engineering weeks plus ongoing service operations |

These are effort estimates for one experienced team with qualified component
images and a working identity stack. For Helm, allow 1–2 weeks for composition,
2 for entitlement and verification, then 1–2 for install, restore and review
evidence. Registration, licensing clearance, fixing qualification failures and
AWS review are additional elapsed time. AWS describes automated review in
hours and flagged reviews typically taking 3–5 business days in its
[container lifecycle](https://docs.aws.amazon.com/marketplace/latest/userguide/container-product-getting-started.html).
Allow another submission cycle. No date is committed.

For planning, AWS lists a 20% standard public server offer fee, including
containers, versus 3% for public SaaS. At $1,000 gross that is $200 versus
$30 before taxes or adjustments. Recheck [listing fees](https://docs.aws.amazon.com/marketplace/latest/userguide/listing-fees.html)
for private offers, region and actual terms. Separately budget engineering,
seller staging clusters, transfer, scans, signing and support. Size buyer cost
from EKS hours, node replicas, database and Redis capacity, storage, load
balancing, transfer, logging and KMS requests in the selected region. Obtain
an approved estimate before any infrastructure or paid test.

## Target deployment

One namespace per installation. TLS ingress sends the browser origin to
web-auth. Keycloak handles OIDC login. The BFF keeps tokens server-side,
serves approved HotM files and proxies only profile-allowed requests to the
private Core API. Enforce exact redirect URI, origin, CSRF protection, secure
cookies and the signed scope ceiling. Core still verifies issuer, audience,
tenant and permissions. No direct browser path to the worker, management
listeners or database. MCP uses a separate authenticated route and client.

| Image slot | Pod or Job | Required wiring |
| --- | --- | --- |
| `core` | API, worker, pre-install/pre-upgrade migration Job | Same hosted image with auth and AWS KMS support. Worker enabled only in worker role. Job uses `--migrate-only` and a hook service account. |
| `mcp` | MCP Deployment | Private Core upstream, external HTTPS base URL and dedicated OAuth introspection credentials. No browser session reuse. |
| `hotm` | Proposed asset init container in BFF pod | Package a reviewed UI build with a non-root copy entry point. Stage static files into a shared ephemeral volume. Check inventory and profile digest before serving read-only. No second public UI server. |
| `webAuth` | BFF Deployment and Service | Mount versioned profile, packet, public trust and secret files. Gate readiness on verified assets, OIDC, session store and Core compatibility. |

The existing hosted chart supplies the first two rows. Build a separate,
self-contained suite chart with the other two. The stock UI image is not
assumed to have the staging entry point. Verify the resulting asset inventory
against the BFF overlay before qualification. Adapt the API network policy to
admit the BFF pod selector and MCP only. Default-deny other ingress and
restrict egress to DNS, required stores, OIDC, KMS, licensing and explicit
service routes. Use non-root processes, read-only roots, bounded scratch
volumes, dropped capabilities and resource limits.

### Values and secret contract

- Supply namespace, origin, exact Keycloak realm `ISSUER_URL`, API
  `FORTEMI_AUTH_AUDIENCE`, tenant claim, registered callback, MCP base URL,
  CA references and role bindings. Verify certificates and discovery. Start
  with attachments and external inference disabled.
- Prepare PostgreSQL 18 with vector and PostGIS. Project distinct
  `DATABASE_URL` and `MIGRATION_DATABASE_URL` Secrets. Hosted startup currently
  requires the migration URL in server pods too. Review that exposure and
  role separation before submission. Supply TLS Redis for shared quota via
  `FORTEMI_QUOTA_REDIS_URL`. Keep the BFF session store separate.
- Target a dedicated PostgreSQL database and restricted login for encrypted
  BFF sessions. Mount verified CA, database credential, OIDC client secret and
  session keyring as files. Qualify the PostgreSQL chart wiring separately
  from older Redis session deployments. No automatic fallback or session copy.
- Project `MCP_CLIENT_ID`, `MCP_CLIENT_SECRET` and `FORTEMI_AWS_KMS_KEY_ID`
  from buyer-managed objects. Use workload roles for KMS and licensing.
  Image pull permissions belong to the buyer's pull identity. Never inject
  AWS keys. Provision secrets before hooks via the buyer's secret store.
  Values contain names only. Keep secrets out of Helm history and Git.

## Marketplace packaging and review

Follow [container policies](https://docs.aws.amazon.com/marketplace/latest/userguide/container-product-policies.html)
and the [version workflow](https://docs.aws.amazon.com/marketplace/latest/userguide/container-add-version.html).

1. Confirm [seller eligibility](https://docs.aws.amazon.com/marketplace/latest/userguide/seller-eligibility.html)
   and complete [registration](https://docs.aws.amazon.com/marketplace/latest/userguide/registration-process.html)
   only after owner approval. Prepare support, EULA, refund terms, data flow,
   regions, product metadata, pricing and buyer instructions. Resolve external
   database, Redis and IdP prerequisites against self-service, dependency,
   password and additional-cost rules. Require passwordless access to product
   services. Block submission if a required dependency or auth flow conflicts.
2. Reserve one Marketplace-owned ECR repository per image and one ending in
   `fortemi-suite` for the OCI chart. Follow the [release contract](README.md#release-and-verification-contract).
   Use new immutable tags, SemVer chart version matching its OCI tag and a
   locked component mapping. Declare every image including init and hook uses.
   No external chart downloads, bootstrap pulls or bundled third-party sidecars
   outside this inventory.
3. Project each fixture image's `registry`, `repository` and `tag` into the
   packaged `values.yaml` with actual assigned values. Templates must use
   those fields directly for every image. For example, changing
   `images.core.registry` to the approved regional registry must change API,
   worker and migration together. Keep the signed tag-to-digest map outside
   the chart. Resolve tags before launch and enforce approved digests at
   admission. Verify the actual running platform IDs. The existing Core
   digest overlay alone does not test this regional chart.
4. Run Helm 3.19+ lint, template and schema checks, scan all Linux images for
   vulnerabilities, secrets, malware and unsupported software, and validate
   buyer instructions. Upload only approved artifacts. Start in Limited
   visibility. Read back regional chart and image identities from a separate
   authorized buyer account. If regionalization changes chart bytes, require
   a signed regional mapping and verify the diff permits only approved
   registry substitutions. Reject unaccounted changes. Verify receipt and
   referrer availability without seller credentials.
5. Submit test evidence and usage instructions for review only after all
   gates pass. Resolve findings, repeat tests and obtain separate launch
   approval. Monitor scan deadlines and restrict unsafe versions.

## Entitlement and metering design

Propose one floating `deployment` unit per active installation, subject to
pricing approval. Follow [container contracts and License Manager](https://docs.aws.amazon.com/marketplace/latest/userguide/container-license-manager-integration.html).
The licensing owner defines rights. The enterprise billing adapter implements
the following behavior. No production adapter is claimed.

- Elect one coordinator in the hosted service per installation with a
  fenced lease. Use the buyer's pod role for `CheckoutLicense` with trusted
  issuer, product ID, dimension, quantity one, provisional checkout and a
  stable retry token. Validate the response and expiry. Protect the consumption
  token and share only a bounded decision with replicas. Extend before expiry
  using `ExtendLicenseConsumption`, recheck contract changes, and
  `CheckInLicense` on shutdown. Reconcile outstanding leases on failover.
- Require a valid lease for new licensed API operations, job admission, MCP
  and BFF sessions. Keep liveness and authorized recovery available. On
  timeout retry with bounded backoff within the existing lease. Denial,
  revocation or expiry stops new work. Drain safely and audit a reason code
  without payloads or tokens. Never fall through to another license mode.
- Core's `UsageMeter.record` and PostgreSQL ledger can retain idempotent
  usage events. Use `QuotaPolicy.reserve/finalize/release` for capacity.
  Neither proves a purchase. The contract path sends no hourly usage charges.
- If pricing changes, choose **one** alternative. For
  [per-pod billing](https://docs.aws.amazon.com/marketplace/latest/userguide/container-metering-registerusage.html)
  use `RegisterUsage` at startup in each billable pod and verify the response.
  Model autoscaling costs first. For [custom units](https://docs.aws.amazon.com/marketplace/latest/userguide/container-metering-meterusage.html)
  map approved ledger events to `MeterUsage`. Persist one immutable hourly
  record per billing scope and dimension, retry identical requests, reconcile
  acknowledgements and quarantine conflicts. Test subscription denial,
  outages, replay and failover before enabling charges. Do not export user data.

## Buyer install, migration and upgrade rehearsal

1. After approval, subscribe in the intended account and select the qualified
   version and region. Prepare EKS, identity, DNS, TLS, roles, data services,
   backups and secret projections above. Obtain the regional chart through
   the delivery instructions. Verify the packet and actual artifacts first.
2. Edit only `values.yaml` using the approved regional image tuple and
   nonsecret settings. Render locally, then check all six bindings, grants,
   network policies and hook ordering. These commands assume a future
   verified suite chart and prepared namespace. The fixture cannot be installed.

   ```sh
   helm template suite ./fortemi-suite -n fortemi -f values.yaml
   # Only after review and deployment approval
   helm upgrade --install suite ./fortemi-suite -n fortemi -f values.yaml --atomic --wait
   ```

3. For a hand-assembled installation, inventory current image digests, UI
   profile, routes, claims, secret revisions and data ownership. Reconcile
   mirror pins against copy receipts. Rehearse in an isolated namespace
   with restored data and a separate callback. Never run two workers on the
   live queue. Drain writes and jobs, snapshot again, run the migration once
   and cut traffic over only after checks pass. Invalidate old sessions and
   require fresh login when switching stores.
4. Check migration success, lease, Core `/livez` and `/readyz`, BFF
   `/internal/livez`, `/internal/ui-readyz` and `/internal/readyz` privately.
   Test browser login, allowed API operation, SSE reconnect, denied tenant
   and scope, logout, worker completion and MCP access with its own token.
   Save redacted results, live image IDs, packet identity and operator sign-off.
5. Review dependencies monthly and on urgent advisories. Refresh evidence
   independently before its deadline. For each change repeat qualification,
   Limited testing and an N−1 upgrade/restore drill. On failure stop writers,
   restore the previous qualified set and routing only if schema-compatible.
   Otherwise restore the coordinated data snapshot first and reconcile writes.
   Helm rollback cannot undo SQL or revive expired evidence. Retain the old
   path until buyer acceptance and separately approved retirement.
