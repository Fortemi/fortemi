#!/usr/bin/env bash
# Stage only the committed, orchestrator-owned Linux test database inputs.
set -euo pipefail

if [[ $# != 2 ]]; then
  printf 'Usage: %s ORCHESTRATOR_CHECKOUT NEW_CONTEXT_DIR\n' "$0" >&2
  exit 2
fi

source_repo="$1"
context="$2"
revision="$(git -C "$source_repo" rev-parse --verify 'HEAD^{commit}')"
mkdir -- "$context"
git -C "$source_repo" archive "$revision" -- \
  build/Dockerfile.testdb build/init-extensions.sh | tar -x -C "$context"

printf 'orchestrator_commit=%s\n' "$revision"
(
  cd "$context"
  sha256sum build/Dockerfile.testdb build/init-extensions.sh
)
