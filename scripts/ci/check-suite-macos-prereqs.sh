#!/usr/bin/env bash
# Run before touching the suite workspace, including when invoked over SSH.
set -euo pipefail

export HOMEBREW_NO_AUTO_UPDATE=1
missing=0
for tool in brew git cargo node npm npx python3 curl jq; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    printf 'Missing macOS suite executable: %s\n' "$tool" >&2
    missing=1
  fi
done

# This preflight is copied to the remote host before checkout.
if ! node -e 'process.exit(Number(process.versions.node.split(".")[0]) >= 24 ? 0 : 1)'; then
  echo "Node.js 24+ required for the macOS suite" >&2
  exit 2
fi

for formula in postgresql@18 postgis pgvector; do
  if ! brew list --versions "$formula" >/dev/null 2>&1; then
    printf 'Missing macOS suite Homebrew formula: %s\n' "$formula" >&2
    missing=1
  fi
done

python3 -c 'import hashlib, venv; assert hasattr(hashlib, "file_digest")' 2>/dev/null || {
  echo 'Missing macOS suite runtime: Python >=3.11 with venv' >&2
  missing=1
}
prefix="$(brew --prefix postgresql@18 2>/dev/null || true)"
for tool in initdb pg_ctl pg_isready createdb dropdb psql postgres; do
  if [[ -z "$prefix" || ! -x "$prefix/bin/$tool" ]]; then
    printf 'Missing macOS suite executable: %s/bin/%s\n' "$prefix" "$tool" >&2
    missing=1
  fi
done
if ((missing)); then
  echo 'Pre-provision the macOS runner before retrying.' >&2
  exit 2
fi
