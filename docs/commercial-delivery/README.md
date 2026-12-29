# Proposed ADR — commercial delivery of the Fortemi suite

2026-12-29 · Refs #1336, #1337 · Proposed for adoption by the distribution team.
This record covers licensed-server packaging only. It changes neither the open
build nor existing delivery. Offers, entitlement enforcement and release
execution remain pending. Keep the current working deployment in place.

## Decision requested

Ship one qualified set of Core, MCP, HotM and web-auth artifacts through
two independently approved channels.

- [AWS Marketplace](marketplace.md) is the target for buyers procuring through
  AWS. Package a container product with Helm on EKS and propose a contract per
  deployment. Replicas should scale without changing the bill.
- [Private delivery](private-delivery.md) defaults to private GHCR for connected
  buyers who permit classic tokens. Use a signed offline OCI bundle when they
  cannot use that access model. Source and crate access require separate grants.

Share artifact identity, tests and receipts across channels. Separate the
right to download, the right to run, and user authorization. This costs an
extra verification step per destination and requires timely packet refresh.
It avoids a new build per buyer and lets operators reject a stale mirror
without changing their application. A buyer who needs a different build or
profile gets a newly qualified set.

## Offline packaging check

From the repository root with Python 3, PyYAML and Helm 3 installed, run

```sh
python3 docs/commercial-delivery/check-package.py
```

[package.example.json](package.example.json) is a **non-installable fixture**.
The checker validates the four image slots, six workload bindings, profile,
sample evidence pins, timing and selected configuration constraints. It overlays
Core and MCP digests and nonsecret values on the existing hosted single-tenant
chart, lints and checks the API, worker, migration Job and MCP renders for
both registry overlays, including the private pull-secret reference. Nine
deliberately invalid cases must fail. The two browser workload bindings describe
the target chart only. No cluster, credentials or registry are needed.

The preview version, reserved domains, repeated-digit hashes and fixed clock are
synthetic. Never accept a fixture or operator-supplied clock in release admission.
The example cannot validate signatures, actual image contents, commercial terms,
AWS regional rewriting, IAM, networking or runtime compatibility.

## Release and verification contract

1. **Freeze inputs.** Reconcile each intended source commit with its signed
   release and dependency locks, including the UI revision, auth provider and
   browser overlay. A mirror head alone proves nothing. Require reproducible
   build inputs with approved redistribution rights. Keep private dependencies
   out of buyer builds unless separately licensed.
2. **Establish identity.** After release approval, use the release-tag wrapper
   and independently verify the signed annotated tag, version, source commit,
   approved release role, key binding and revocation state. A documentation
   commit signature has no release authority. Record the controlled builder,
   exact inputs and build policy. Scan the chart and every Linux amd64/arm64
   image. Keep attestations outside runnable platform lists.
3. **Bind the set.** For each OCI index and each child require a role-authorized
   signature, SPDX SBOM and SLSA provenance bound to that subject. Verify
   builder identity and source revision. Sign the chart archive and record its
   hash and OCI descriptor separately. The evidence index inventories those
   subjects, signatures, checksums, approved destination mappings and component
   versions. Use public-safe provenance identities from the build. Block
   publication if evidence leaks private locations or credentials. Never edit
   signed claims to sanitize them.
4. **Qualify the exact install.** Produce image, install and application-profile
   receipts for the selected Core, MCP, browser assets, BFF, route/scope ceiling,
   issuer, backend and chart configuration. Bind pins, asset inventory,
   admission policy, mount plan, checksums, receipts and runtime evidence into
   the packet. A detached signed release manifest binds the packet and evidence
   index hashes to the artifacts. Keep destination readbacks as separate signed
   receipts referencing that manifest, avoiding circular hashes.
5. **Admit at destination.** Independently enroll public trust roots and signer
   roles. Resolve the destination, compare the actual index and both children,
   and verify all evidence, including detached evidence if referrers did not
   transfer. Reject missing, additional or altered subjects, revoked signers,
   pending mirror status or conflicting receipts. Never substitute a tag, rebuild
   or silently drop an attestation. Repeat after any transfer.
6. **Check freshness.** Use trusted UTC and the earliest applicable signed
   evidence expiry as `validUntilCeiling`. Require
   `now < refreshBefore <= validUntilCeiling - 72h` before promotion, install,
   upgrade or rollback. Alert before refresh, renew and requalify in time.
   Block new admissions at refresh and treat expired evidence as invalid.
   Any image, profile, mount or configuration change needs a new matching
   packet. Never extend a timestamp by hand. Evidence lifetime is independent
   of subscription lifetime.

## Owner Decisions & Gated Actions

All items below are **pending**. Approval of a design does not authorize
execution. Record an accountable approver, scope, spend limit where applicable,
expiry and evidence for each action before proceeding.

| Owner | Separate decisions and actions requiring approval |
| --- | --- |
| Product, distribution and legal | Adopt the ADR, approve component and dependency redistribution, source/build rights, edition boundary, pricing and dimensions, terms/EULA, privacy and data flows, support regions, SLA, maintenance, refund, expiry, grace and offline renewal policy. |
| Finance and seller administrator | Approve seller entity, account, terms, registration, tax, banking, identity checks, payouts, fees and budgets. Authorize all AWS use and spend, including test accounts, EKS, databases, networking, ECR, S3, logging, keys and metering tests, plus paid seats, runners, portal and registry services. |
| Security and release | Approve builder and signing roles, key enrollment/rotation, trust distribution, scan results, provenance disclosure, production signing, release tags, release branches, pushes, promotion, mirroring, replication, retention, deletion and publication of every image, chart, package, bundle, receipt or source snapshot. |
| Marketplace operator | Create product, repositories and offers, configure IAM and pricing, upload artifacts, submit metadata or versions, allowlist buyers, test paid integrations, respond to review, change visibility, launch, update, restrict or withdraw. Limited visibility is also external. |
| Access and customer operators | Create accounts, apps, tokens, grants, licenses, private mirrors, caches, cross-account policies, secret projections or invitations. Authorize credential rotation/revocation, data access, backup/restore, pilot installation, migration, DNS cutover, rollback and decommissioning. |
| Communications and tracker owners | Approve customer or vendor contact, external tests, support notices, shared documentation, public announcements, filing or updating issues and PRs, and closure. |

## Draft implementation issues and acceptance criteria

These are local work definitions. Both parent issues remain open.

| Parent and owner | Work | Evidence required before acceptance |
| --- | --- | --- |
| #1336 · Distribution | Compose regional suite chart and chart schema | Lint and render two regions and both architectures. Verify all six bindings, no external image, no inline credentials, correct pre-install order and permitted BFF-to-API traffic only. Reject a substituted asset. |
| #1336 · Billing and licensing | Implement deployment lease and entitlement enforcement | Simulate denial, timeout, leader loss, renewal, expiry, cancellation and two replicas. Show one checkout, no double billing, no bypass via MCP or worker and no sensitive logs. Then obtain approved seller test receipts. |
| #1336 · Release and operations | Qualify, review and rehearse migration | Capture scan, signed regional readback, buyer-account install, browser and API checks, denied access, restored database and rollback evidence. Require review and launch authorization separately. |
| #1337 · Distribution and security | Implement GHCR grant automation and bundle export/import | Prove isolated reads, denied writes and cross-buyer access, rotation, cold-pull revocation, offline verification and rejection of tampered, missing, expired and replayed material. |
| #1337 · Platform | Qualify optional ECR, source and Cargo paths | Demonstrate destination readback, stale cache rejection, mirror history review, locked clean build, denied unrelated crates, offboarding and independent entitlement denial. |
