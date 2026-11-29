#!/usr/bin/env bash
# Build the patched qwentts.cpp CPU reference binary (qwen-tts) for parity goldens.
# Copies the pinned vendor tree into a scratch dir (never builds inside vendor/),
# applies dump.patch, configures CPU-only Release, builds qwen-tts.
# Output: $SCRATCH/build/qwen-tts
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
VENDOR="${QWENTTS_SRC:-/Users/fource/bytecats/bible/metanoia/vendor/qwentts.cpp}"
SCRATCH="${QWEN_ORACLE_SCRATCH:-/private/tmp/claude-502/-Users-fource-bytecats/39f0cda7-963f-43eb-a7b2-6e73048b076a/scratchpad/qwentts-oracle}"
JOBS="${JOBS:-4}"
PATCH="$HERE/dump.patch"

if [ ! -d "$VENDOR" ]; then echo "vendor tree not found: $VENDOR" >&2; exit 2; fi

echo "[build] copy $VENDOR -> $SCRATCH (no .git, no models)"
rm -rf "$SCRATCH"
mkdir -p "$SCRATCH"
( cd "$VENDOR" && tar --exclude=.git --exclude=./models --exclude=./docker --exclude=./docs \
    --exclude=./examples --exclude=./build -cf - . ) | ( cd "$SCRATCH" && tar -xf - )

echo "[build] apply dump.patch"
( cd "$SCRATCH" && patch -p1 --no-backup-if-mismatch < "$PATCH" )

echo "[build] configure (CPU only, Release, no Metal/CUDA/Vulkan/SYCL/BLAS)"
cmake -S "$SCRATCH" -B "$SCRATCH/build" -G Ninja \
    -DCMAKE_BUILD_TYPE=Release \
    -DGGML_METAL=OFF -DGGML_CUDA=OFF -DGGML_VULKAN=OFF -DGGML_SYCL=OFF -DGGML_BLAS=OFF \
    -DGGML_NATIVE=OFF

echo "[build] build qwen-tts (-j$JOBS)"
timeout 1500 cmake --build "$SCRATCH/build" --config Release --target qwen-tts -j "$JOBS"

test -x "$SCRATCH/build/qwen-tts"
echo "[build] OK: $SCRATCH/build/qwen-tts"
