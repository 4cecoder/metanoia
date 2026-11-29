#!/usr/bin/env bash
# Dev-only oracle fixture regenerator (per docs/MEDIAGRAB.md).
# Runs a pinned yt-dlp in a scratch uv venv to regenerate offline test fixtures.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CRATE_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
YTDLP_VERSION="${YTDLP_VERSION:-2025.03.21}"

echo "Oracle generator pinned to yt-dlp==${YTDLP_VERSION}"
echo "Fixtures directory: ${CRATE_DIR}/fixtures"
echo "Run with: uvx --from yt-dlp==${YTDLP_VERSION} python -c '...'"
