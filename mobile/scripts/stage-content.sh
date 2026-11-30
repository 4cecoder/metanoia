#!/usr/bin/env bash
# Stage the release content shards into the APK assets (gitignored).
# Usage: scripts/stage-content.sh /path/to/metanoia-content-<ver>.zip
set -euo pipefail
zip="${1:?usage: stage-content.sh <metanoia-content-VERSION.zip>}"
dest="$(cd "$(dirname "$0")/.." && pwd)/app/src/main/assets/content"
rm -rf "$dest"; mkdir -p "$dest"
unzip -oq "$zip" '*.db' -d "$dest"
ver="$(basename "$zip" .zip)"; ver="${ver#metanoia-content-}"
printf '%s' "$ver" > "$dest/CONTENT_VERSION"
ls -la "$dest"
