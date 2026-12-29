# Synthetic assurance evidence for #1356

Use this rehearsal to check package integrity and surface outstanding evidence.
It cannot authorize a deployment, establish a breach, determine whether controls
exist, or close the issues below. No service, database, model or registry is used.

## Generate and replay

Use a trusted clean checkout at the revision under review, Python 3.11+ with
`jsonschema` 4 supporting Draft 2020-12, and Git with `--no-lazy-fetch`.
Run from the repository root. Choose a fresh directory in operator-controlled
storage. Never pass credentials, private keys, prompts, personal data, tenant
content or environment dumps, even in paths. Only the three fixture names
below are accepted as test input. The output path is omitted from evidence
and represented by the literal placeholder `PACKAGE`.

```sh
package="$(mktemp -d)/evidence"
pin=$(python3 scripts/assurance/evidence.py generate "$package" intact)
printf '%s\n' "$pin"
python3 scripts/assurance/evidence.py verify "$package" "$pin"
python3 scripts/assurance/evidence.py gate "$package" "$pin"
```

Generation prints the SHA-256 of canonical `manifest.json`. Preserve that pin
separately in a trusted change record with the source commit. Retain the
two-file package in immutable storage according to local custody policy.
Generation refuses reuse and writes read-only files. File permissions and the
adjacent `manifest.sha256` cannot prevent an owner replacing both files.
For later verification retrieve the independent pin and check out the same
trusted commit. Verification checks both hashes, the closed
[schema and matrix](../../contracts/assurance/1.0.0/manifest.schema.json)
and exact offline replay. Reject incomplete packages and use a fresh directory
after any interruption. Never regenerate the pin from suspect evidence.

- Exit 0 from generate or verify means the package operation succeeded.
- Exit 1 from gate is expected. Every required cell must be PASSED. FAILED,
  NOT RUN, missing or inapplicable required cells block readiness. This
  synthetic profile always withholds certification.
- Exit 2 indicates rejected input, malformed or inconsistent evidence, or a
  package operation error. Stop and investigate. Any nonzero gate exit blocks.

The source is Git HEAD and the release is its Cargo workspace version.
The offline-v1 profile hashes fixed synthetic image bytes, not a deployed
OCI artifact. The reference is SHA-256 of `fortemi-synthetic-image-v1`
followed by a single LF. Use `intact` for a PASSED comparison, `altered`
for FAILED (an exclamation mark before LF), or `skip` for NOT RUN
(identity recorded, comparison omitted). Release owns this comparison.
Physical media inventory alone is NOT APPLICABLE because no media is handled.

## Independent reconciliation

Each row remains required and NOT RUN here. Owners identify the responsible
role for obtaining separate evidence. A fixture result cannot satisfy any row.

| Scope | Owner | Evidence still required |
|---|---|---|
| #1314 | Storage | Interrupted import recovery after restart |
| #1139 | Operations | Clean restore with measured RPO and RTO |
| #1141 | Performance | Authorized bounded production load against limits |
| #1099 | Inference | Live failure, fallback and error observations |
| #1353 | Auth | Repeated expiry regression timing results |
| #1348 | Search | Search workload and latency budget results |
| #1350 | Security | Egress policy coverage of inference destinations |
| #1378 | Inference | Configured and effective Ollama destination agreement |
| #1355 | Release | Suite results across supported environments |
| #1357 | Security | Expired advisory exception blocks release |
| #1358 | Incident response | Verified DFIR custody records |
| #1359 | Release | Requirement, test and release evidence links |
| Deployment readback | Operations | Separately authorized post-merge comparison of live release, image and configuration |

Keep live evidence outside this harness. Resolve discrepancies with each owner
before any independent production decision.
