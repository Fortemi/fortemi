# Third-Party Container Dependency Trust

Fortemi treats consumed third-party containers and image-build package feeds as
a separate trust domain from Fortemi-published images. Fortemi release
provenance, SBOMs, signatures, or registry digests do not attest to Redis,
Speaches, Ollama, llama.cpp, Docker Official Images, pgvector, or an
external package repository.

The machine-readable authority is
`docker/third-party-dependencies.json`. It records each reviewed source tag,
multi-architecture manifest digest, role, privilege boundary, source class,
surface, review date and cadence, rollback behavior, and mirror policy.
`scripts/ci/verify-third-party-dependencies.py` fails CI when a Compose or
Dockerfile input is absent from that record, lacks a digest, drifts across
surfaces, exceeds its review cadence, or introduces an unreviewed package feed.
Python packages installed into the GLiNER and pyannote sidecars have a separate
machine-readable authority at `docker/python-sidecar-locks.json`.
`scripts/ci/verify-python-sidecar-locks.py` rejects input or lock checksum
drift, open-ended requirements, unhashed distributions, unreviewed indexes,
unsupported platforms, and CPU/CUDA graph mismatches.

## Runtime Inventory

| Dependency | Role | Main privilege boundary |
|---|---|---|
| Redis 7 Alpine | Required bundle cache | Bundle network and cache volume |
| Speaches CPU | Optional CPU transcription | Bundle network and model cache |
| Speaches CUDA 12.6.3 | Optional accelerated transcription | GPU device, bundle network, and model cache |
| Ollama | Workstation/demo inference | GPU device, host model path, and published host port |
| llama.cpp server | Optional inference | Read-only model path, published host port, optional GPU |
| pgvector PostgreSQL 18 | Bundle/test runtime base | Database files and runtime package sources |
| Debian, Node, Python, Rust | Runtime/build bases | Files copied into release images or trusted build execution |

The verifier also checks the CI builder's Docker CLI and Buildx artifacts in
`docker/builder-packages.json` against `build/Dockerfile.builder`. Node and npm
come from the reviewed, digest-pinned Docker Official Image. Neither the bundle
nor the builder uses NodeSource.

## Disabled Autoheal

`ops-autoheal` is disabled pending a reviewed replacement tracked in the
project issue tracker. The package review of
`willfarrell/autoheal:1.2.0` found unpatched HIGH/CRITICAL advisories in its
installed packages on both amd64 and arm64. Its Alpine 3.13 base reached
[end of support on 2022-11-01](https://alpinelinux.org/releases/).
[Alpine's public 3.13 security database](https://secdb.alpinelinux.org/v3.13/main.json)
records fixes newer than the installed curl 7.77.0-r1
([CVE-2021-22945](https://curl.se/docs/CVE-2021-22945.html)), zlib 1.2.11-r3
([CVE-2022-37434](https://nvd.nist.gov/vuln/detail/CVE-2022-37434)), and apk-tools
2.12.5-r0 ([CVE-2021-36159](https://nvd.nist.gov/vuln/detail/CVE-2021-36159)).
The image review was not renewed.

The autoheal service and its image inventory entry are removed. The manifest
schema requires live surfaces and has no disabled-image representation. The
installer rejects `FORTEMI_AUTOHEAL_MODE=ops-autoheal` and `COMPOSE_PROFILES`
containing `ops-autoheal`; the exposure preflight rejects that profile, a
rendered autoheal service, and all Docker socket mounts. Keep
`FORTEMI_AUTOHEAL_MODE=disabled` and remove the profile from existing settings.
Use service restart policies with operator health monitoring.

Re-enablement requires a reviewed replacement, restoration of the
small service block from Git history and its inventory entry, and coordinated
updates to the installer, preflight, tests, and operator guidance. Docker socket
access remains root-equivalent host control even with a read-only mount.

## Builder Package Review (2026-12-28)

Fortemi/fortemi#1365 retires `docker-debian-ci`. Its exception expired on
2026-12-22 without renewal. Fortemi CI maintainers review the four artifacts
every 90 days. The builder mounts the lock read-only, verifies its SHA-256,
then checks both local packages against the selected architecture, hashes,
names and versions before running `dpkg -i`. It adds no Docker APT source or key.

On December 28, `gpgv` verified Docker's [Bookworm InRelease](https://download.docker.com/linux/debian/dists/bookworm/InRelease)
dated 2026-12-16 21:53:10 UTC. The primary fingerprint in `VALIDSIG` matched
`9DC858229FC7DD38854AE2D88D81803C0EBFCD88`. Both uncompressed stable indexes
matched the signed SHA-256 entries. For each exact package version we resolved
`Filename` against `https://download.docker.com/linux/debian/`, downloaded the
file and checked its size, SHA-256 and control fields.

| Reviewed input | SHA-256 |
|---|---|
| InRelease | `c0fa422a8eefcd3b4b60094fbe895fcc981d322b4e15dba653983cefb7f13ffd` |
| [amd64 Packages](https://download.docker.com/linux/debian/dists/bookworm/stable/binary-amd64/Packages) | `3cc169020b629ef88275bcfa01c8c52a7c9d475c7831a8612572e903655d782e` |
| [arm64 Packages](https://download.docker.com/linux/debian/dists/bookworm/stable/binary-arm64/Packages) | `ecaab451c1f1c3b35fa2a4c77ba68c84d81ab4748730a844136f274acc157d3d` |
| amd64 docker-ce-cli | `23585389cd1f92d7b2a61e0127a93c11011261aadf7fdf83e28a7817bd89e0aa` |
| arm64 docker-ce-cli | `50c7e64dec8530341f9137613e4b8127c5269f3d45219dcf1a197cd8ef5b8512` |
| amd64 docker-buildx-plugin | `4c8cea81b803b004e95ab646743a6c5f1d5dae19ff69f7fdced5a32299ce8383` |
| arm64 docker-buildx-plugin | `26012080cd0b07ffd1cbc57059db87ed4f2388082213800ff234cddbddcd61ca` |

Both indexes retain `docker-ce-cli=5:29.9.3-1~debian.12~bookworm` and
`docker-buildx-plugin=0.38.1-1~debian.12~bookworm`. Buildx 0.38.1 includes the
[basename](https://github.com/docker/buildx/security/advisories/GHSA-rghq-x9hf-hc3r)
and [multi-target](https://github.com/docker/buildx/security/advisories/GHSA-xg6v-cv2h-2w5h)
Bake fixes. The Bake and rawjson prohibitions remain in force. Docker lists
further Go and networking updates in [29.10.2](https://docs.docker.com/engine/release-notes/29/#29102).
Assess these separately before publication. This change preserves the existing
versions and leaves host tooling and the published builder unchanged.

The local amd64 image reported Docker 29.9.3 and Buildx v0.38.1 with both exact
versions in the TSV. The identical CLI negotiated API 1.55 with Engine 29.6.2.
Native arm64 execution remains pending on mutsu.

For updates, repeat signature, index, package and advisory checks. Update
the lock, its `sha256sum` in the Dockerfile and the two version arguments
together. Rerun the verifier and qualify both architectures. For rollback,
select the last qualified builder by immutable digest or restore its reviewed
lock and Dockerfile together. Recheck `docker --version`, `docker buildx version`
and `/usr/share/fortemi/builder-third-party-packages.tsv` before use. If an
artifact disappears, stop the build and keep the expired feed disabled.

## Builder Feed Review (2026-11-22)

This review was checked **2026-11-22** using public upstream sources, after the
2026-10-18 exception expired on 2026-11-17 and failed the third-party
dependency gate. It supersedes the 2026-10-18 pins below.

The builder pins move to `docker-ce-cli=5:29.9.3-1~debian.12~bookworm` and
`docker-buildx-plugin=0.38.1-1~debian.12~bookworm`. Both are published in
Docker's Debian bookworm stable Packages indexes for
[amd64](https://download.docker.com/linux/debian/dists/bookworm/stable/binary-amd64/Packages.gz)
and [arm64](https://download.docker.com/linux/debian/dists/bookworm/stable/binary-arm64/Packages.gz).
The bookworm `InRelease` (dated 2026-11-20) verified with a good signature from
the Docker Release (CE deb) key whose primary fingerprint is
`9DC858229FC7DD38854AE2D88D81803C0EBFCD88`, the fingerprint already pinned in
the manifest. The previous pins are still served.

### Advisory evidence

- **CVE-2026-121541 (MEDIUM, buildx):** untrusted Bake definitions could bypass
  filesystem entitlement checks in multi-target builds. Buildx v0.19.0 through
  v0.38.0 are affected, so the previous `0.38.0` pin was affected; v0.38.1 fixes
  it. This tree does not invoke Bake (the Buildx invocation policy rejects it),
  which limits exposure, but the pin moves to the fixed patch release.
- **docker-ce-cli 29.9.2 and 29.9.3:** the
  [Engine 29 release notes](https://docs.docker.com/engine/release-notes/29/)
  list security fixes: 29.9.2 updates the Go runtime for CVE-2026-111943, and
  29.9.3 fixes CVE-2026-116587, CVE-2026-116591, CVE-2026-115538,
  CVE-2026-115539 and two BuildKit advisories (GHSA-2fqp-xg6f-v7gj,
  GHSA-w26x-xg27-7qjc). 29.9.3 is the newest patch release in the 29.9 line.
- **Not adopted:** docker-ce-cli 29.10.0 (a feature release with a breaking
  insecure-registry change and no listed security fixes) and buildx 0.39.x
  (a minor release). Both stay outside this patch-only review.

### Qualification

This review changes only the two apt pins. The builder image was not rebuilt
locally for this review; the published `fortemi-builder` image is rebuilt only
by the next release tag through `build-builder.yaml`, and
`scripts/ci/verify-third-party-dependencies.py` passes on the updated manifest.
The exception now expires on 2026-12-22.

## Builder Feed Review (2026-10-18)

This review is tracked in the project issue tracker and was checked
**2026-10-18** using public upstream sources. The proposed builder pins
are `docker-ce-cli=5:29.9.1-1~debian.12~bookworm` and
`docker-buildx-plugin=0.38.0-1~debian.12~bookworm`. Both are published in Docker's
Debian bookworm stable Packages indexes for
[amd64](https://download.docker.com/linux/debian/dists/bookworm/stable/binary-amd64/Packages.gz)
and [arm64](https://download.docker.com/linux/debian/dists/bookworm/stable/binary-arm64/Packages.gz).
Comparing the indexed versions with Debian version ordering found these to be
the newest versions of both packages on both architectures at review time.

### Advisory evidence

- **GHSA-gwr2-q96m-6682 / CVE-2026-93325 (HIGH):**
  [the advisory](https://github.com/docker/buildx/security/advisories/GHSA-gwr2-q96m-6682)
  describes Bake entitlement consent bypass with `--progress=rawjson`. Its
  structured fields still report `>=0.21.0` and no patched version, but its
  Patches section says v0.37.2 fixes the issue. Independently, the
  [v0.37.2 release notes](https://github.com/docker/buildx/releases/tag/v0.37.2)
  explicitly link this GHSA and record that raw JSON progress now enforces
  entitlement consent. The subsequent
  [v0.38.0 release](https://github.com/docker/buildx/releases/tag/v0.38.0)
  includes that fix; the incomplete structured range is not evidence that
  0.38.0 remains affected.
- **GHSA-p54p-jq4x-rc28 / CVE-2026-103433 (MEDIUM):**
  [the advisory](https://github.com/docker/buildx/security/advisories/GHSA-p54p-jq4x-rc28)
  lists affected versions through v0.37.1 and patched versions **v0.37.2+**.
  The v0.37.2 release notes also record the fixes for implicit secret paths and
  local OCI layout contexts. Therefore 0.38.0 includes this fix too.
- **Docker CLI 29.9.1 notice check:** reviewed all published advisories in
  [docker/cli](https://github.com/docker/cli/security/advisories) (2) and
  [moby/moby](https://github.com/moby/moby/security/advisories) (26), using their
  public repository advisory APIs with `per_page=100`. The CLI's HIGH
  [GHSA-p436-gjf2-799p](https://github.com/docker/cli/security/advisories/GHSA-p436-gjf2-799p)
  is Windows-only and fixed in 29.2.0; its other notice is fixed in 20.10.9.
  Moby's published version ranges and fixes do not identify an outstanding
  HIGH or CRITICAL affecting this CLI pin. For example, the latest HIGH
  [GHSA-7cfq-22r6-qp73](https://github.com/moby/moby/security/advisories/GHSA-7cfq-22r6-qp73)
  is fixed in Engine 29.8.2. The
  [Docker 29.9.1 release notes](https://docs.docker.com/engine/release-notes/29/#2991)
  were checked alongside earlier security fixes: the new security notices in
  29.9.1 concern containerd fixes, rather than an unresolved CLI notice. This
  builder installs the client; the Docker daemon runs on its host.
- **Buildx 0.38.0 notice check:** reviewed all 3 published
  [docker/buildx advisories](https://github.com/docker/buildx/security/advisories)
  and the 0.37.2/0.38.0 release notes. Besides the two fixes above,
  [GHSA-m4gq-fm9h-8q75](https://github.com/docker/buildx/security/advisories/GHSA-m4gq-fm9h-8q75)
  is MEDIUM and fixed in 0.21.3. No outstanding HIGH or CRITICAL affecting
  0.38.0 was identified in these notices.
- **OSV cross-check:** POSTs to the public
  [OSV query API](https://google.github.io/osv.dev/post-v1-query/) at
  `https://api.osv.dev/v1/query`, with ecosystem `Go`, package
  `github.com/docker/cli`, version `29.9.1`, and package
  `github.com/docker/buildx`, version `0.38.0`, each returned `{}` (no notices).
  A supplemental query for `github.com/docker/docker` at `29.9.1` returned
  GHSA-pxq6-2prw-chj9 and GO-2026-4883, GO-2026-4887, GO-2026-5617,
  GO-2026-5668, GO-2026-5746. Those legacy module records have open-ended
  ranges. Their corresponding upstream Engine advisories place fixes at
  29.3.1 (plugin privilege/AuthZ checks) or 29.5.1 (`docker cp`/archive
  extraction); they concern daemon code rather than this CLI package.
  Empty OSV results alone are not proof of absence: the upstream notices and
  explicit Buildx fix evidence above determine this review's conclusion.

This public notice review found no HIGH or CRITICAL affecting either proposed
pin. It does not constitute a binary or transitive-package scan of a rebuilt
image. The apt feed remains a digest exception, retaining HTTPS, the verified
signing-key fingerprint and exact package versions. Its review date is
2026-10-18 and its exception expires **2026-11-17**.

### Remaining builder exposures and qualification

- The published **fortemi-builder:latest still carries Buildx 0.35.0** until
  the next release tag publishes the rebuilt image via `build-builder.yaml`.
  That version is affected by both Bake advisories above. Per the operator's
  acceptance criteria, **titan-host-runner is inactive** and is the only
  runner mapping `matric-builder` to that image; no active runner uses it.
  Tracked in the project issue tracker.
- **Titan host Buildx v0.30.1** remains exposed to both Bake advisories. Its
  upgrade is owned by sysops and tracked in its issue tracker.
  This source-pin change does not upgrade the host binary.

The ci-builder Lint step runs `scripts/ci/check-buildx-policy.py` over every
file under `.gitea/`, `scripts/` and `build/`, excluding the check and its test.
It does not try to parse shell, YAML or Dockerfile syntax. It joins line
continuations and removes quote characters and backslashes. Because `buildx`
is used in this tree, any line containing the substring `bake` then fails, and
so does any line containing `rawjson`. Escaped spellings such as `bake\n`
still match. The rule applies across the whole tree, so a command assembled
from a variable defined in another file is caught.

Unrelated mentions are allowed only as exact lines listed in the check, each
with a reason. Deliberate obfuscation, such as splitting the word across
variables or decoding it at run time, is left to code review.

The pinned builder was qualified locally on 2026-10-18 without publishing it.
It was built with a resource-capped, throwaway BuildKit builder, and nothing
was pushed or tagged in a registry. Inside the image:

- the installed packages are `docker-ce-cli=5:29.9.1-1~debian.12~bookworm` and
  `docker-buildx-plugin=0.38.0-1~debian.12~bookworm`;
- `docker buildx version` reports v0.38.0;
- `scripts/ci/verify-third-party-dependencies.py` passes.

The local image ID was
`sha256:45173a34a77bf828b3648e4b6872239b4e0a85547df329ff59705d3466a56700`, and
its `containerimage.digest` was
`sha256:3a583a74d105eb2d4919b5c6108976b4a42b3e5bdbeec1dc352b6d39330967fb`. The
published image is rebuilt only by the next release tag. Autoheal's separate
criterion 7 package check is complete: HIGH/CRITICAL advisories were found,
the retired image inventory entry was removed, and the profile remains disabled
pending the reviewed replacement tracked in the project issue tracker.

## Python Sidecar Locks

GLiNER is a CPU-only image published for `linux/amd64` and `linux/arm64`. Its
lock selects the PyTorch CPU wheel channel and rejects NVIDIA, CUDA, and Triton
packages. pyannote is published for `linux/amd64`; one CUDA 12.6-capable image
serves both the GPU profiles and the edge CPU profile. Its coordinated
`torch`/`torchaudio` pair can execute without a GPU while retaining CUDA 12.6
support when the NVIDIA device is present. TorchCodec is pinned to the CPU wheel
from the release line compatible with the coordinated PyTorch version. A strict
identity specifier prevents pip from substituting a same-version CUDA wheel, so
built-in audio decoding does not silently load a different CUDA ABI.

Both Dockerfiles install only wheels from the reviewed lock with
`--require-hashes` and `--only-binary=:all:`. PyPI, the PyTorch CPU index, and
the PyTorch CUDA 12.6 index are the only package feeds. Exact versions plus
the lock's SHA-256 allowlist prevent another artifact or dependency from being
accepted merely because an index returns it first.

To update either graph, install exactly `uv 0.9.26`, edit the direct
`requirements.txt`, and regenerate both locks:

```bash
scripts/lock-python-sidecars.sh
python3 scripts/ci/verify-python-sidecar-locks.py
python3 -m unittest tests/test_verify_python_sidecar_locks.py
```

Review every version and feed change, update the checksums and review date in
`docker/python-sidecar-locks.json`, then build both sidecars. The regeneration
script resolves for Python 3.12, excludes releases newer than its recorded
cutoff, forbids source distributions, and proves the GLiNER graph is identical
for amd64 and arm64.

Rollback the direct requirement file and its generated lock as one unit from
the prior reviewed commit. Rebuild GLiNER on both architectures. For pyannote,
prove CPU-mode startup, TorchCodec audio decoding, and CUDA 12.6 imports before
republishing; never reuse a rolling sidecar tag as rollback evidence.

## Verify a Dependency

Always verify the complete `tag@sha256` reference from the manifest. A tag by
itself is a discovery alias, not trust evidence.

```bash
image='redis:7-alpine@sha256:6ab0b6e7381779332f97b8ca76193e45b0756f38d4c0dcda72dbb3c32061ab99'
docker pull "$image"
docker image inspect "$image" --format '{{json .RepoDigests}}'
```

For an index with multiple platforms, inspect the registry manifest before
rollout and confirm the index digest remains the reviewed value:

```bash
docker manifest inspect \
  'ghcr.io/ggml-org/llama.cpp:server@sha256:b832a7b7252a90a79a1e8d23d9be3ac5261a33224f60682dff0cade412fa55d3'
```

Do not replace a reviewed digest merely because the source tag moved. Review
the upstream change, supported architectures, vulnerability/SBOM evidence, and
runtime compatibility; update the manifest and every declared surface in one
change; then run:

```bash
python3 scripts/ci/verify-third-party-dependencies.py
```

Rollback restores the prior reviewed digest. Preserve database/model volumes
unless that dependency's manifest entry requires a compatibility migration.
Autoheal remains disabled pending a reviewed replacement; do not restore its
retired image.

## Customer and Air-Gapped Mirrors

Copy every platform required by the deployment and verify the resulting mirror
manifest. Registry copies are accepted only as complete `tag@sha256`
references; a mirror tag alone is not sufficient. If a registry rewrites the
manifest and produces a different digest, review and record that mirror digest
under the customer's change-control process.

Set the relevant override to the complete approved mirror reference:

```bash
FORTEMI_REDIS_IMAGE=registry.example/approved/redis:7-alpine@sha256:<APPROVED_MIRROR_DIGEST>
FORTEMI_SPEACHES_CPU_IMAGE=registry.example/approved/speaches:cpu@sha256:<APPROVED_MIRROR_DIGEST>
FORTEMI_SPEACHES_CUDA_IMAGE=registry.example/approved/speaches:cuda@sha256:<APPROVED_MIRROR_DIGEST>
FORTEMI_WORKSTATION_OLLAMA_IMAGE=registry.example/approved/ollama:workstation@sha256:<APPROVED_MIRROR_DIGEST>
FORTEMI_LLAMACPP_IMAGE=registry.example/approved/llama.cpp:server@sha256:<APPROVED_MIRROR_DIGEST>
```

The bundle exposure preflight rejects mutable overrides for bundle services.
Customer-specific mirror digests are deployment approvals and do not silently
replace the repository's reviewed defaults.

## Ownership

- #990 owns consumed third-party image/feed inventory, digest locks, review
  cadence, mirror guidance, and drift lint.
- #888 owns Fortemi-published image digest, SBOM, provenance, and signing
  evidence.
- #937 established the explicit Docker socket trust boundary; re-enablement of
  the disabled `ops-autoheal` service is tracked in the project issue tracker.
- #1075 owns removal of the retired llama.cpp registry namespace.
- #1076 owns exact, hash-locked Python package graphs, supported sidecar
  platforms, and the PyTorch CPU/CUDA compatibility boundary.

## Retained image review 2026-10-28

The eleven image entries last reviewed on September 24 were reviewed again against
their recorded origin, privilege boundary, live source surfaces, mirror and rollback
policy. Their registry manifests were fetched read-only from Docker Hub or GHCR;
every raw SHA-256 matched its existing immutable pin. The public manifests and
value-free receipt are retained in `docs/evidence/container-dependency-review-20261028/`.
No layers were downloaded or executed, and no mutable tags or running services
were changed. The Keycloak entry and package-feed review dates retain their own
existing reviews.

The disposition retains these exact revisions for their current declared roles.
This renews the inventory review; it does not claim current vulnerability freedom,
upstream signatures, fresh runtime acceptance, or suitability for a broader privilege
boundary. Existing dependency audits, runtime package freshness, release validation,
and signed publication remain required. Review cadence and failure policy remain
unchanged. Any version/digest update requires its own compatibility validation.

## Retained Python sidecar review 2026-10-28

The two sidecar lock records retain their exact requirements and lock SHA-256
identities, platforms, CPU/CUDA package sources and rollback procedures. The three
recorded package-feed endpoints returned HTTPS200 to read-only HEAD requests.
The source guards continue to require hashes, binary distributions and the declared
backend/platform split. Public receipt: `docs/evidence/python-sidecar-review-20261028/`.
No wheel, model or runtime was downloaded or executed, and no lock was regenerated.
This is a trust-inventory renewal, not a vulnerability scan or new platform/runtime
qualification. Existing sidecar verification and release gates remain required;
the 30-day review cadence is unchanged.

## Keycloak reference-realm image review 2026-11-13

The CI-only `keycloak-reference-realm` entry was reviewed again. The public manifest
for `quay.io/keycloak/keycloak@sha256:ff4257d0d64efbe99ed1ddfaf07765cc3c36dc7518bf8324d41961327f441c54`
was fetched read-only from quay.io and its raw SHA-256 matched the existing pin. The
manifest and value-free receipt are retained in
`docs/evidence/container-dependency-review-20261113/`. No layers were downloaded or
executed, and no mutable tags or running services were changed.

The pin is the `26.7.3-0` build (image created 2026-08-31). The mutable `26.7.3` tag
has since moved to a rebuild, `26.7.3-1` (`sha256:29be7252...`, created 2026-09-14),
so the tag no longer identifies the pinned digest; the `@sha256` reference keeps the
pin exact. Keycloak 26.7.4 and 26.7.5 are published upstream with security fixes
(for example GHSA-xpwp-2pcm-8xq3 / CVE-2026-90997, fixed in 26.7.4, affects
26.7.0 through 26.7.3). The pin is retained unchanged for its declared CI-only role
because the same digest is pinned elsewhere and any version/digest update requires
its own compatibility validation; moving to 26.7.5 is tracked as follow-up work.

This renews the inventory review; it does not claim current vulnerability freedom,
upstream signatures, or fresh runtime acceptance. Review cadence and failure policy
remain unchanged.

## Retained image review 2026-11-28

The eleven image entries last reviewed on October 28 were reviewed again against
their recorded origin, privilege boundary, live source surfaces, mirror and rollback
policy. Their registry manifests were fetched read-only from Docker Hub or GHCR by
digest. All eleven raw manifest SHA-256 values matched their immutable pins. The public
manifests and value-free receipt are retained in
`docs/evidence/container-dependency-review-20261128/`. No layers were downloaded or
executed, and no mutable tags or running services were changed. The Keycloak entry
and package-feed review dates retain their own existing reviews.

**Mutable tag observations on 2026-11-28**

The review notes recorded the following observations separately. No tag response
bytes were retained, so the digest receipt cannot verify these observations or
establish where the tags resolve today.

Four tags reportedly matched their pins on that date: `rust:1.92.0-slim-bookworm`,
`rust:1.92-bookworm`, and the two `speaches` tags. The review notes listed different
digests for seven tags: `debian:bookworm-slim` (`sha256:e67eeead...`),
`pgvector/pgvector:pg18` (`sha256:38681dc6...`), `node:22-bookworm-slim`
(`sha256:be979e55...`), `python:3.12-slim` (`sha256:5b5fe805...`), `redis:7-alpine`
(`sha256:7f7d30b7...`), `ollama/ollama:latest` (`sha256:7e8c7ba3...`), and
`ghcr.io/ggml-org/llama.cpp:server` (`sha256:472fde76...`). Moving any pin to its
newer upstream build is separate work that requires its own compatibility validation.

The disposition retains these exact revisions for their current declared roles.
This renews the inventory review; it does not claim current vulnerability freedom,
upstream signatures, fresh runtime acceptance, or suitability for a broader privilege
boundary. Existing dependency audits, runtime package freshness, release validation,
and signed publication remain required. Review cadence and failure policy remain
unchanged. Any version/digest update requires its own compatibility validation.

## Retained Python sidecar review 2026-11-28

The two sidecar lock records retain their exact requirements and lock SHA-256
identities, platforms, CPU/CUDA package sources and rollback procedures. The
requirements and lock files are unchanged since the 2026-10-28 review and their
SHA-256 values still match the recorded identities. The three recorded package-feed
endpoints returned HTTPS200 to read-only HEAD requests.
The source guards continue to require hashes, binary distributions and the declared
backend/platform split. Public receipt: `docs/evidence/python-sidecar-review-20261128/`.
No wheel, model or runtime was downloaded or executed, and no lock was regenerated.
This is a trust-inventory renewal, not a vulnerability scan or new platform/runtime
qualification. Existing sidecar verification and release gates remain required;
the 30-day review cadence is unchanged.

## PGDG archive feed review (2026-11-28)

The bundle and test database retain `postgresql-18-postgis-3` and
`postgresql-18-postgis-3-scripts` at `3.6.4+dfsg-2.pgdg12+1`. The active
`bookworm-pgdg` feed removed that revision, causing main CI 119954 to fail
while building the bundle. PostGIS 3.7.0 fails to load on the digest-pinned
PostgreSQL 18.4/pgvector base (Fortemi/fortemi#1345). The coordinated base
and PostGIS update in Fortemi/fortemi#1344 is the exit from this exception.

Following the operator's archive decision, both Dockerfiles temporarily add
PGDG's official [archive feed](https://apt-archive.postgresql.org/pub/repos/apt)
with suite `bookworm-pgdg-archive` and component `main`, over HTTPS. They reuse
the base image's `/usr/local/share/keyrings/postgres.gpg.asc` through apt
`signed-by`; the PGDG key fingerprint is
`B97B0AFCAA1A47F044F244A07FCC7D46ACCC4CF8`. No new signing key or trust root
is introduced. The base-image source configuration was recorded in the prior
#1345 apt-policy evidence; the locally installed PGDG public key confirms the
fingerprint. The review uses the operator-supplied archive/package finding;
it does not claim a fresh online signature or package-availability check.

APT preferences give the two named packages at the exact `POSTGIS_VERSION`
priority 990 and all other archive candidates priority -1. The existing
`=${POSTGIS_VERSION}` install arguments remain mandatory. Dependencies continue
to resolve from existing sources. Each install removes the temporary archive
source, preferences and apt lists in the same layer, including the bundle's
optional PostGIS path. The feed exception expires on **2026-12-28**, with a
30-day review cadence. Roll back to prior reviewed image digests if acceptance
fails; never replace the pin with 3.7.0 on this base.

Local acceptance covers the dependency inventory, bundle exposure, Buildx and
Docker daemon guidance policies, documentation shard baseline freshness and
hosted-strict documentation contract. Root must still verify signed archive
metadata, amd64/arm64 package resolution (including the scripts package),
bundle/testdb builds, and PostGIS extension loading on the pinned base. This
review does not claim fresh SBOM, vulnerability or runtime qualification.

## Container review 2026-12-29

For #1383, raw Docker Hub and GHCR responses fetched by digest for all eleven
images below matched the full SHA-256 values in the inventory and the bytes in
`docs/evidence/container-dependency-review-20261128/*.manifest.json`. The
amd64 child manifests and configs also matched their parent descriptors.
Only the two Rust and two Speaches tags still resolved to the pinned digests.
Keep using the immutable references. The table gives digest prefixes in
manifest order and the disposition of the upstream advisory review.

**Urgent follow-up.** Keep the optional llama.cpp and workstation Ollama
endpoints isolated from untrusted clients pending qualified upgrades. The
review date records findings, including outstanding risk. It does not clear
these images for deployment or attest to every installed package.

| Image | Verified pin | Advisory findings and action |
|---|---|---|
| Rust 1.92.0 slim | `f1f73538ebe6` | [Cargo extraction advisory](https://blog.rust-lang.org/2026/05/25/cve-2026-5223/) fixed in 1.96. The lock uses crates.io for registry packages. Keep alternative registries disabled until the toolchain upgrade. |
| Debian Bookworm slim | `7b140f374b28` | The July 13 amd64 base has APT 2.6.1. [CVE-2026-109518](https://security-tracker.debian.org/tracker/CVE-2026-109518) requires immediate attention for HTTP builds with retries. Move to 2.6.2 or disable APT retries before package installs. The two database builds below apply this mitigation. The API build still needs remediation. |
| pgvector 0.8.5 / PostgreSQL 18.4 | `12a379b47ad6` | Prioritize #1344. [PostgreSQL 18.7](https://www.postgresql.org/support/security/18/) fixes row-security and extension issues (CVE-2026-120154 and CVE-2026-120153). [pgvector 0.8.7](https://github.com/pgvector/pgvector/blob/master/CHANGELOG.md) fixes an IVFFlat build overflow. Test the database and extension upgrade together. |
| Node 22.23.1 | `6c74791e557c` | Schedule [22.24.0](https://nodejs.org/en/blog/vulnerability/december-2026-security-releases) for HTTP/2 and TLS fixes. The [critical JSON.parse notice](https://nodejs.org/en/blog/vulnerability/december-2026-json-parse-vulnerability) explicitly excludes 22. |
| Rust 1.92.0 builder | `e90e846de412` | Same registry constraint as slim. [Cargo sparse registry handling](https://blog.rust-lang.org/2026/05/25/cve-2026-5222/) also requires 1.96 for the fix. Upgrade both build paths together. |
| Python 3.12.13 | `57cd7c3a7a27` | Rebuild both sidecars on a patched 3.12 base. [3.12.14](https://www.python.org/downloads/release/python-31214/) includes tar extraction fixes. Avoid untrusted archives. |
| Redis 7.4.9 | `6ab0b6e73817` | [7.4.10–12](https://github.com/redis/redis/blob/7.4/00-RELEASENOTES) fix RESTORE, RDB loading and cluster issues. Prioritize a patch refresh. The default cache has no published port or cluster mode. Do not allow untrusted cache clients or dumps. |
| Speaches CUDA 12.6.3 | `c0da392c37e7` | [CVE-2026-112145](https://nvd.nist.gov/vuln/detail/CVE-2026-112145) concerns a [diarization change](https://github.com/speaches-ai/speaches/commit/870e1e16a73452496e99d49f759eabd692a8e0e0) from March 2026, after this September 2025 build. No immediate bump identified for that notice. Restrict the standalone published port. |
| Speaches CPU | `21e3df06d842` | Also built September 19, 2025, before the affected change. Same assessment for the CPU profile. |
| Ollama 0.32.1 | `6345fbc18bd7` | Docker Hub's version tag matched the digest. [CVE-2026-103663](https://cert.pl/en/posts/2026/10/CVE-2026-103663/) affects model pulls. Upgrade urgently to a tested release with the 0.35.0 fix or later. Preserve the loopback binding and restrict pulls. |
| llama.cpp b10068 | `b832a7b7252a` | The optional overlay publishes 8080. [CVE-2026-107183](https://www.vulncheck.com/advisories/llama-cpp-before-b11393-use-after-free-via-common-chat-peg-mapper-chat-parser) affects this HTTP server. Upgrade urgently beyond the affected range (fixed in b11393), checking [later server advisories](https://nvd.nist.gov/vuln/detail/CVE-2026-131837) before selection. |

These pins remain unchanged pending compatibility tests. Review the Compose
defaults, CI digest assertions and mirror references together on replacement.
The review used upstream notices, NVD, Debian's security tracker and the
[December 28 CISA catalog](https://www.cisa.gov/known-exploited-vulnerabilities-catalog).
Absence from that catalog does not establish safety.

## Python sidecar review 2026-12-29

Both requirements files and both locks matched the full SHA-256 identities in
`docker/python-sidecar-locks.json`. The verifier checked exact direct versions,
wheel-only hashed installs, feed URLs, backend constraints and CI platforms.
Compared the lock allowlists with published SHA-256 metadata on PyPI and the
PyTorch CPU and cu126 indexes. All 1,004 GLiNER hashes (52 packages, amd64
and arm64) and 2,062 pyannote hashes (119 packages, amd64) matched. This
checks published metadata without downloading or executing the wheels.

[OSV batch queries](https://google.github.io/osv.dev/post-v1-querybatch/) for
139 distinct PyPI name/version pairs returned notices for 15 pairs. Both
graphs have findings for certifi and filelock. GLiNER also has setuptools
83.0.0, Starlette and Transformers findings. pyannote also has aiohttp,
lightning, Mako, multidict, opentelemetry-api, Pillow, pytorch-lightning,
setuptools 81.0.0, torch and urllib3 findings. Advisory aliases can overlap.

Prioritize [Transformers 5.1.0](https://osv.dev/vulnerability/GHSA-29pf-2h5f-8g72)
and [Lightning 2.6.5](https://osv.dev/vulnerability/GHSA-qqmf-gpg7-g8gw)
because both services load models at startup. Restrict models and checkpoints
to trusted sources. The notices identify fixes in 5.3.0 and 2.6.6 respectively.
Review [torch 2.11.0](https://osv.dev/vulnerability/GHSA-rrmf-rvhw-rf47)
with torchaudio, CUDA 12.6 and TorchCodec before changing pyannote. Package
matches alone do not prove reachability. This review retains both graphs and
the 30-day cadence pending regeneration, advisory recheck and runtime tests.

## PostGIS archive retirement 2026-12-29

The mutable archive feed and its exception ended with #1383. For
`3.6.4+dfsg-2.pgdg12+1`, gpgv verified the December 28
[InRelease](https://apt-archive.postgresql.org/pub/repos/apt/dists/bookworm-pgdg-archive/InRelease)
with primary fingerprint `B97B0AFCAA1A47F044F244A07FCC7D46ACCC4CF8`.
Its SHA-256 was `95b68a4431ad15cab739793061ff570907b9a40744fa439e5013e0ab69a7e48b`.
Both signed `main/binary-*/Packages.bz2` hashes matched. Downloaded
`postgresql-18-postgis-3` for amd64 and arm64 and the common
`postgresql-18-postgis-3-scripts` package matched the indexed SHA-256
values recorded under `postgis_artifacts`. Both indexes agree on the
architecture-independent scripts file.

APT simulations used each pinned platform's dpkg status and only Debian
Bookworm, updates and security. PostgreSQL 18.4 was already installed.
Beyond the two local packages, 81 packages on amd64 and 80 on arm64 came
from Debian, with zero upgrades or removals. Neither build needs another
PGDG package. Both remove the inherited active PGDG source before APT runs.
`apt-helper download-file` checks the expected SHA-256 before local
installation. A deliberately incorrect hash failed with a hash mismatch.

The amd64 test database loaded PostGIS 3.6.4, vector 0.8.5 and pg_trgm 1.6.
A spatial query returned `POINT(1 2)`. The isolated bundle runtime stage through
the PostGIS step installed both packages when enabled and neither when disabled
(OCR and FFmpeg off). Arm64 verification covered artifacts
and resolution only. For future updates repeat the signature, index and file
checks and update the manifest and both Dockerfiles together. Roll back
to the prior reviewed image if acceptance fails. Keep the PostgreSQL and
PostGIS upgrade coordinated under #1344.

## Keycloak reference-realm source candidate review 2026-12-15

Fortemi #1364 replaces the CI-only `26.7.3` pin with
`quay.io/keycloak/keycloak:26.8.2@sha256:8671e6d0c04be1cbad611282a4f01180c548af08a2b028686b00245e90c24406`
as a source candidate. The initial review took place on **2026-12-15**. The
30-day cadence and existing privilege, mirror and rollback policies remain.
The earlier review above remains historical evidence.

The supplied upstream review reports public read-only checks on 2026-12-15 UTC against
[Quay](https://quay.io/repository/keycloak/keycloak) by tag and immutable digest:
raw index bytes and SHA-256 matched, tag metadata agreed, and linux/amd64 and
linux/arm64 descriptors were present. The first direct digest request returned
HTTP 404; a later read-only direct lookup succeeded with identical bytes.
This does not establish uninterrupted availability. The supplied
[GitHub release-list](https://github.com/keycloak/keycloak/releases) review
identified [26.8.2](https://github.com/keycloak/keycloak/releases/tag/26.8.2)
as the newest non-prerelease and reported upstream security fixes.
The supplied index is copied byte-for-byte with its scoped receipt under
`docs/evidence/container-dependency-review-20261215/`; local inspection checked its
raw hash and descriptors without network requests.

Advisory metadata is concern-only: GHSA-xpwp-2pcm-8xq3 / CVE-2026-90997 lists
the old `26.7.3` version in an affected range. GHSA-f8m4-v488-rmrm /
CVE-2026-16443 includes a suspicious `< 26.37.1` range that numerically includes
the candidate; its interpretation remains unresolved. Missing patched-version
fields and this snapshot cannot establish vulnerability freedom. Index identity
does not establish layer contents, signature verification or runtime compatibility.

The December 15 source review did not include builds or tests. Its original
receipt records the outstanding runtime and independent review requirements.

## Keycloak 26.8.2 runtime verification 2026-12-29

For #1364, both [the Quay tag](https://quay.io/v2/keycloak/keycloak/manifests/26.8.2)
and [the immutable digest](https://quay.io/v2/keycloak/keycloak/manifests/sha256:8671e6d0c04be1cbad611282a4f01180c548af08a2b028686b00245e90c24406)
returned the same 2,364 bytes as the December 15 OCI index. Docker pulled that
digest and reported version 26.8.2 on linux/amd64. The CI-only inventory
review dated 2026-12-29 is valid through 2027-01-28 on the 30-day cadence.

The static realm check and eight unit tests passed. The self-test rejected
all 29 invalid fixtures. On `noodle`, the following command exited 0 using
the shipped realm, claim policy and locally built test database.

```sh
TMPDIR=/var/tmp/fortemi-rm CARGO_TARGET_DIR=/var/tmp/fortemi-rm/cargo-target bash scripts/test-keycloak-reference-realm.sh
```

The harness reports setup separately from its 21 cases.

```text
[keycloak-it] PASS: verified TLS, unmodified realm import, users and service setup
[keycloak-it] PASS: JWKS contains non-signing key
[keycloak-it] PASS: public protected-resource metadata /
[keycloak-it] PASS: public protected-resource metadata /mcp
[keycloak-it] PASS: public 404 /.well-known/oauth-authorization-server
[keycloak-it] PASS: public 404 /.well-known/oauth-protected-resource/unknown
[keycloak-it] PASS: public 404 /.well-known/oauth-protected-resource/mcp%2F
[keycloak-it] PASS: public 404 /.well-known/oauth-protected-resource/mcp/
[keycloak-it] PASS: MCP public protected-resource metadata
[keycloak-it] PASS: MCP external mode authorization-server metadata 404
[keycloak-it] PASS: MCP unauthenticated POST metadata challenge
[keycloak-it] PASS: claude-code tester PKCE advertised scopes + audiences
[keycloak-it] PASS: claude-code tester /me role mapping and ceiling
[keycloak-it] PASS: claude-code tester MCP initialize
[keycloak-it] PASS: fortemi-cli tester PKCE advertised scopes + audiences
[keycloak-it] PASS: fortemi-cli tester /me role mapping and ceiling
[keycloak-it] PASS: fortemi-cli admin-tester PKCE advertised scopes + audiences
[keycloak-it] PASS: fortemi-cli admin-tester /me role mapping and ceiling
[keycloak-it] PASS: service client credentials + audience
[keycloak-it] PASS: service /me kind and scopes
[keycloak-it] PASS: service MCP insufficient_scope
[keycloak-it] PASS: no tokens/passwords/client secrets in API, MCP or script output
[keycloak-it] 21 passed, 0 failed
[keycloak-it] PASS: Keycloak reference realm
```

This receipt covers local linux/amd64 compatibility. Independent review,
hosted CI and comprehensive Tests remain pending. The advisory questions
from the December 15 review remain open.
