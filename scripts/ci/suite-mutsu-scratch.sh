#!/usr/bin/env bash
# Sourced by the coordinator. Keep transfers separate from the locked VM lifetime.
set -euo pipefail
[[ "$GITHUB_RUN_ID" =~ ^[0-9]+$ && "$CHAIN_SOURCE_SHA" =~ ^[0-9a-f]{40}$ ]] || exit 2
remote_root="$(ssh -F "$SUITE_SSH/config" mutsu-suite mktemp -d /Volumes/build/tmp/s.XXXXXXXXXXXX)"
[[ "$remote_root" =~ ^/Volumes/build/tmp/s\.[a-zA-Z0-9]{12}$ ]] || exit 2
lock_helper="$remote_root/lock"
export build_dir="$remote_root/build"
output_tar="$remote_root/output.tar.gz"
cleanup_transfer() {
  # Never recursively remove a workspace that may still have a running SSH job.
  ssh -F "$SUITE_SSH/config" mutsu-suite rm -f "$lock_helper" "${lock_helper}.prereqs" "$output_tar" || true
  ssh -F "$SUITE_SSH/config" mutsu-suite rmdir "$remote_root" || true
}
trap cleanup_transfer EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP
