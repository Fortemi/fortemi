#!/usr/bin/env bash
# Run before touching the suite workspace, including when invoked over SSH.
set -euo pipefail

for tool in brew git cargo node npm python3; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    printf 'Missing macOS suite executable: %s\n' "$tool" >&2
    exit 2
  fi
done

for formula in postgresql@18 postgis pgvector; do
  if ! brew list --versions "$formula" >/dev/null 2>&1; then
    printf 'Missing macOS suite Homebrew formula: %s\n' "$formula" >&2
    exit 2
  fi
done

prefix="$(brew --prefix postgresql@18)"
for tool in initdb pg_ctl pg_isready createdb dropdb psql postgres; do
  if [[ ! -x "$prefix/bin/$tool" ]]; then
    printf 'Missing macOS suite executable: %s/bin/%s\n' "$prefix" "$tool" >&2
    exit 2
  fi
done
