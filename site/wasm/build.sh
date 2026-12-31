#!/bin/sh
set -eu
clang --target=wasm32 -Oz -nostdlib -Wl,--no-entry -Wl,--strip-all \
  -Wl,--export=input -Wl,--export=distance -Wl,--export-memory \
  wasm/greek.c -o public/greek.wasm
node wasm/test.mjs
