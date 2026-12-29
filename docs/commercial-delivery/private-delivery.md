# Private commercial delivery — #1337

**Primary** — private GHCR with package-level read access for a dedicated
buyer identity, where classic PATs and outbound registry access are allowed.
This avoids a separate cloud integration per buyer. Authorize only the
contracted package set. Never distribute a shared publisher token.

**Fallback** — a signed OCI image-layout bundle for disconnected sites,
classic-token bans or an unqualified registry/referrer path. It costs more to
assemble and refresh, but the buyer can verify and import it without public
registry credentials. Offer ECR replication by exception for AWS fleets that
need native pulls at scale. Reserve source mirrors and Cargo for buyers with
explicit audit or build rights.

This is a proposed alternative to [Marketplace](marketplace.md). Keep the
current delivery in place until a replacement passes qualification.
[Owner Decisions & Gated Actions](README.md#owner-decisions--gated-actions)
apply before provisioning, sharing, spending or changing access.

## Comparison

Costs are relative operating drivers, excluding license prices. Air-gap means
an install without contacting the vendor. A cached layer alone is insufficient.

| Channel | Security and access lifecycle | Entitlement boundary | Air-gap / buyer build | Operator load and cost | Buyer friction |
| --- | --- | --- | --- | --- | --- |
| Private GHCR | Classic PAT with `read:packages` plus isolated package ACL. Rotate with overlap, remove ACL and revoke token. | Gate package reads per grant. Verify runtime license separately. | Online / images only | Low infrastructure, moderate identity reviews. Container storage and bandwidth currently free. | Low if permitted. SSO and classic-token policies can block. |
| Private GitHub source mirror | Selected repository, read-only Contents via App or supported fine-grained PAT. Remove installation access or revoke PAT. Clones persist. | Separate source license per release. Local builds require their own qualification and runtime rights. | Offline after complete export / yes | High history, dependency, seat and support review | High. Buyer needs locked toolchain and licensed dependencies. |
| Vendor ECR to buyer ECR replication | Restrict source prefix and destination registry policy. Remove rule and grant. Buyer retains copies. | Enable only entitled destinations. Check license locally even for retained images. | Connected sync / images only | Medium to high per-account IAM, storage, scanning and transfer | Medium setup, low ongoing AWS-native pulls |
| Buyer ECR pull-through cache | Restrict upstream reader and downstream IAM. Rotate upstream secret and remove rule on exit. Cache can serve stale content. | Gate upstream and buyer reads separately. Local license covers cached copies. | No guaranteed offline set / images only | Medium. Storage, transfer, secrets and refresh monitoring | Medium. Needs supported upstream and secret integration. |
| Signed OCI bundle via portal, S3 or approved media | Buyer-scoped encrypted delivery, short-lived download grants, trusted signing roots. Revoke access and refresh trust. Bytes persist. | Signed offline grant, explicit expiry and renewal | Yes / only with separately licensed source kit | High assembly, transport, storage, media custody and refresh cost | Medium to high. Local importer, trust bootstrap and reliable clock required. |
| Private Cargo registry | Sparse authenticated index and per-crate read token via credential provider. Rotate and revoke independently of publisher. | Per-crate source/build grant plus runtime license | Only after vendoring / Rust crates only | High hosting, availability, audit, backups and advisory feed | High. Requires registry configuration, locked graph and compiler. |

### What each credential actually permits

GitHub documents [classic PATs for external registry authentication](https://docs.github.com/en/packages/working-with-a-github-packages-registry/working-with-the-container-registry).
Do not design direct Docker or kubelet pulls around fine-grained PATs or
GitHub App installation tokens. A repository's `GITHUB_TOKEN` is an option
inside authorized Actions workflows with explicit package read access.
A classic token's scope does not isolate a package. Review
[package permissions and inheritance](https://docs.github.com/en/packages/learn-github-packages/about-permissions-for-github-packages)
and remove unintended repository or organization access. Recheck
[GHCR billing](https://docs.github.com/en/billing/concepts/product-billing/github-packages)
before quoting costs.

For source, prefer a dedicated
[GitHub App installation](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/authenticating-as-a-github-app-installation)
with one-hour installation tokens minted on demand. Keep the signing key
in a managed issuer. Limit any [fine-grained PAT](https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/managing-your-personal-access-tokens)
to an approved user, repository, read permission and expiry where supported.
Never mirror the entire development history by default. Export an allowlisted
snapshot after history, submodule, lockfile, license and secret review.
Require a clean build with no private development endpoints. If sanitizing
changes the tree, sign the new tree and mapping to the reviewed source.
Do not reuse the original signature for changed bytes.

### AWS-specific alternatives

- [Cross-account replication](https://docs.aws.amazon.com/AmazonECR/latest/userguide/replication.html)
  starts from seller ECR. Scope rules to an approved repository prefix and
  destination account/region. Precreate restricted repositories and grant
  the source `ecr:ReplicateImage` there. Grant `ecr:CreateRepository` only
  if creation is approved. Plan explicit backfill for earlier releases.
  Check destination policies, encryption, scan settings, index, children and
  evidence independently. Replication success alone does not authorize install.
- [Pull-through cache](https://docs.aws.amazon.com/AmazonECR/latest/userguide/pull-through-cache.html)
  fetches on demand. For GHCR, use a dedicated upstream credential in the
  buyer's [Secrets Manager configuration](https://docs.aws.amazon.com/AmazonECR/latest/userguide/pull-through-cache-creating-secret.html).
  Restrict cache creation and reads. ECR may reuse an image within the
  24-hour validation window or after an upstream failure. Prewarm the approved
  set, check the resolved digest and transport missing evidence separately.
  Reject stale or unverified updates. A classic-token ban also rules out a
  GHCR cache backed by that token.

### Private crates

Keep the [Cargo registry](https://doc.rust-lang.org/cargo/reference/registries.html)
path gated for enterprise crates. Review the earlier
`check-private-cargo-registry-preflight.sh` and
`verify-private-cargo-registry-plan.sh` results against the chosen provider.
Require an authenticated index, enforced per-crate ACLs, separate publication
authority and a [credential provider](https://doc.rust-lang.org/cargo/reference/registry-authentication.html).
Demonstrate locked resolution, checksum verification, denied unrelated reads,
revoked access, restore and audit before admitting the channel. Keep secrets
out of Cargo config, URLs and lockfiles. A crate registry alone cannot deliver
the browser and service stack.

## Buyer onboarding

1. Record the approved organization, named custodians, package list, permitted
   sites and architectures, runtime and source rights, expiration, renewal
   contact and incident route. Check network, SSO, token policy, local registry,
   supported chart version and ability to refresh evidence in time. Choose
   the signed bundle if direct pulls are disallowed.
2. Issue a proposed signed grant binding customer ID, installation ID,
   edition, features, limits, validity interval and monotonic revision to
   the approved product. Enroll grant and release public roots over an
   independent authenticated channel. Keep the grant in the buyer's secret
   store. Treat it as a separate artifact from the shared release.
3. For GHCR, grant the dedicated buyer principal read access only to the
   contracted packages. The buyer creates its own expiring classic PAT,
   authorizes SSO if required and projects a namespace-scoped pull Secret
   from its secret manager. Reference only the Secret name in
   `imagePullSecrets`, including migration and staging pods. Use a temporary
   credential helper for buyer tooling. Never put credentials in Git, values,
   command arguments, tickets, build layers or logs.
4. Supply the signed suite manifest, chart archive, profile packet, trust
   metadata and evidence index alongside the four image digests in the
   [package contract](README.md#release-and-verification-contract). Substitute
   the `privateDelivery` registry for all four images, preserving repository
   paths and digests. Replace the Marketplace entitlement block with the
   signed-grant reference and use the buyer's pull-secret name.
   Require fresh destination receipts. Do not use the fixture.
5. Verify a cold pull in a clean namespace, package isolation, signature and
   platform checks, and an expired-grant denial. Run the [install rehearsal](marketplace.md#buyer-install-migration-and-upgrade-rehearsal)
   using private digests and the grant instead of AWS subscription and lease
   steps. Record redacted receipt IDs, grant revision, owner and next refresh.

The proposed licensed-server verifier checks issuer, signature, audience,
site binding, time, revision and revocation state at startup and periodically.
Reject rollback to older grants. Deny new licensed work on invalid or expired
rights, even with a valid pull. Preserve authorized recovery. For disconnected
buyers agree a maximum offline interval, trusted time source and signed
revocation update schedule. Renew before the earliest grant, trust or packet
deadline. Immediate remote revocation of offline copies is impossible.

## Offline bundle and verification

Package one encrypted delivery per authorized recipient. Include the following
contents, with the license grant delivered separately.

| Path | Required contents |
| --- | --- |
| `release.json`, `release.sigstore.json` | Canonical inventory of payload file hashes, release sequence, image subjects and packet identity, plus detached signature bundle |
| `oci/` | OCI layout with index, both Linux platforms, configs, all layers and mapped referrers for each image |
| `chart/`, `qualification/` | Signed chart archive, nonsecret values, configuration contract, complete runtime packet and checksums |
| `evidence/`, `trust/` | Per-subject signatures, SPDX and SLSA evidence, copy receipts, signed trust updates, expiry and revocation material |

Use a recipient-scoped, expiring portal or S3 grant, or tracked encrypted
media. Transfer decryption material independently. In quarantine reject
unsafe paths, links, duplicates and undeclared files. With a pinned compatible
[Cosign verifier](https://docs.sigstore.dev/cosign/verifying/verify/) and a
key-backed detached bundle, supply both the release public key and
independently enrolled local trust material per the
[verify-blob reference](https://github.com/sigstore/cosign/blob/main/doc/cosign_verify-blob.md).
Run the first check with egress disabled.

```sh
cosign verify-blob --key "$PINNED_RELEASE_PUBLIC_KEY" \
  --trusted-root "$PINNED_SIGSTORE_ROOT" --bundle release.sigstore.json release.json
```

Require offline-verifiable evidence compatible with the enrolled signing
policy. If the policy requires transparency
proof, include it with independently trusted verification material. Block
delivery when unavailable. Do not weaken verification or upload private
metadata to a public log. Verify every inventory hash, signature role,
platform graph, SBOM, provenance, packet and grant before import. An
independently approved [Notation trust policy](https://learn.microsoft.com/en-us/azure/container-registry/container-registry-tutorial-sign-build-push)
may add certificate-based OCI verification for a buyer. Scope it to the
registry and signer, enforce strict verification and preserve the original
Cosign evidence. Import by digest into an isolated buyer registry, read back
the graph and reverify before enabling workloads. Log the resulting mapping.

## Token rotation and revocation runbook

Proposed operating targets are a 30-day maximum static token life and a
seven-day renewal alert, shortened by buyer policy. Track principal, token
ID, ACL, scope, expiry, secret revision and last successful test, never values.

1. **Routine rotation.** Reconfirm the grant. Create a replacement with equal
   or narrower read access. Update the buyer's secret store, wait for
   projection and check every relevant namespace or cache credential.
   Refresh App installation tokens on demand and rotate issuer keys separately.
2. **Prove the switch.** Use a clean runner without other credentials and an
   uncached private manifest. Confirm the new identity can pull the exact
   approved digest. Check effective permissions deny write/delete and an
   unrelated package. Rehearse write denial only in an approved test registry.
   If projection fails, revert to the still-valid old revision only for a
   routine rotation and retry before expiry.
3. **Retire the old token.** The issuer revokes it. Clear helper sessions and
   superseded projections. After any issued session expires verify a fresh
   request using the old credential is denied and the replacement still works.
   A running pod or warm cache cannot demonstrate revocation.
4. **Compromise or offboarding.** Skip overlap. Remove package ACLs, repository
   grants, App installation access, Cargo grants, replication policies,
   upstream credentials and download rights as applicable. Invalidate issuer
   credentials, disable license renewal and issue a signed revocation. Quarantine
   affected releases and assess logs since last known good access. Coordinate
   buyer-side cache and replica disposal under retention policy. Do not assume
   replicas, clones, active sessions or offline media disappeared.
5. **Close the record.** Repeat cold denial tests at origin and each controlled
   destination. Check license denial independently. Record UTC timestamps,
   redacted audit IDs, residual access windows, exceptions and buyer disposal
   confirmation. Escalate failures to the designated owner. Reissue only
   after scope review and explicit authorization.
