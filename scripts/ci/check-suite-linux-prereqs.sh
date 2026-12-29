#!/usr/bin/env bash
# Read-only preflight for both the native runner and the isolated ARM builder.
set -euo pipefail
missing=0
require() {
  printf 'Missing Linux suite %s: %s\n' "$1" "$2" >&2
  missing=1
}
tools=(git cargo node npm npx python3 curl jq cc make pkg-config patchelf ldconfig)
if [[ -n "${SUITE_PLATFORM_MANAGED_DATABASE_URL:-}" ]]; then
  tools+=(psql createdb dropdb)
else
  tools+=(docker)
fi
for tool in "${tools[@]}"; do
  command -v "$tool" >/dev/null || require executable "$tool"
done
python3 -c 'import hashlib, jsonschema; assert hasattr(hashlib, "file_digest")' 2>/dev/null ||
  require runtime 'Python >=3.11 with jsonschema'
for module in webkit2gtk-4.1 gtk+-3.0 libsoup-3.0 javascriptcoregtk-4.1 librsvg-2.0 ayatana-appindicator3-0.1 openssl; do
  pkg-config --exists "$module" 2>/dev/null || require 'development module' "$module"
done
libraries="$(ldconfig -p 2>/dev/null || true)"
for lib in libnss3 libnspr4 libatk-1.0 libatk-bridge-2.0 libcups libdrm libdbus-1 \
  libX11 libXcomposite libXdamage libXext libXfixes libXrandr libgbm libxcb \
  libxkbcommon libasound libpango-1.0 libcairo; do
  [[ "$libraries" == *"$lib.so."* ]] || require 'Chromium library' "$lib"
done
if ((missing)); then
  echo 'Pre-provision the runner or rebuild the suite image before retrying.' >&2
  exit 2
fi
