#!/usr/bin/env bash
# Generate parity goldens from the patched qwentts.cpp CPU reference (qwen-tts).
# Reference only: nothing in the Rust build links to qwentts.cpp.
#
# Cases (both: seed 42, default sampling chain pinned explicitly, CPU, English):
#   plain        text only, Base model, no reference voice
#   clone_jordan same text, in-context voice clone from data/jordan_ref.wav + its
#                transcript from data/voices.json ("jordan")
#
# Env overrides:
#   QWEN_TTS_BIN   path to patched binary (default: build.sh output in scratch)
#   OUT_DIR        golden output dir (default: rust/engines/metanoia-qwen/tests/golden)
#   METANOIA_MODEL_DIR  dir holding the two GGUFs
#   WORK_DIR       scratch work dir (dumps, wavs, timings; never in the repo)
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
VENDOR="${QWENTTS_SRC:-/Users/fource/bytecats/bible/metanoia/vendor/qwentts.cpp}"
SCRATCH="${QWEN_ORACLE_SCRATCH:-/private/tmp/claude-502/-Users-fource-bytecats/39f0cda7-963f-43eb-a7b2-6e73048b076a/scratchpad/qwentts-oracle}"
BIN="${QWEN_TTS_BIN:-$SCRATCH/build/qwen-tts}"
MODEL_DIR="${METANOIA_MODEL_DIR:-$HOME/Library/Application Support/Metanoia/models/qwen3}"
TALKER="$MODEL_DIR/qwen-talker-0.6b-base-Q8_0.gguf"
CODEC="$MODEL_DIR/qwen-tokenizer-12hz-Q8_0.gguf"
OUT_DIR="${OUT_DIR:-$REPO/rust/engines/metanoia-qwen/tests/golden}"
WORK_DIR="${WORK_DIR:-$SCRATCH/gen-work}"
DATA="$REPO/data"

TEXT="In the beginning God created the heavens and the earth."
SEED=42
# Sampling chain, pinned explicitly (these equal the qwentts defaults):
# repetition penalty -> temperature -> top-k -> top-p -> multinomial (Philox).
SAMPLING=(--seed "$SEED" --temp 0.9 --top-k 50 --top-p 1.0 --rep-pen 1.05
          --sub-temp 0.9 --sub-top-k 50 --sub-top-p 1.0 --max-new 512 --format wav16 --lang English)

[ -x "$BIN" ] || { echo "missing $BIN; run rust/tools/qwen-oracle/build.sh first" >&2; exit 2; }
[ -f "$TALKER" ] && [ -f "$CODEC" ] || { echo "missing GGUFs in $MODEL_DIR" >&2; exit 2; }
[ -f "$DATA/jordan_ref.wav" ] || { echo "missing $DATA/jordan_ref.wav" >&2; exit 2; }

rm -rf "$WORK_DIR"
mkdir -p "$WORK_DIR" "$OUT_DIR"

# Inputs for the cases (text files fed on stdin / --ref-text, exact bytes, no trailing newline).
printf '%s' "$TEXT" > "$WORK_DIR/text.txt"
python3 -I -c '
import json, sys
v = json.load(open(sys.argv[1], encoding="utf-8"))["jordan"]
assert v["audio"] == "data/jordan_ref.wav", v["audio"]
open(sys.argv[2], "w", encoding="utf-8").write(v["text"])
' "$DATA/voices.json" "$WORK_DIR/ref.txt"

run_case() {
  local case="$1"; shift
  local cdir="$WORK_DIR/$case"
  rm -rf "$cdir"; mkdir -p "$cdir/dump"
  local t0 t1
  t0=$(date +%s)
  QWEN_DUMP_DIR="$cdir/dump" timeout 1200 "$BIN" \
      --model "$TALKER" --codec "$CODEC" "${SAMPLING[@]}" "$@" \
      -o "$cdir/out.wav" < "$WORK_DIR/text.txt" > "$cdir/stdout.log" 2> "$cdir/stderr.log"
  t1=$(date +%s)
  echo "$((t1 - t0))" > "$cdir/wall_seconds.txt"
  echo "[gen] $case done in $((t1 - t0)) s"
}

run_case plain
run_case clone_jordan --ref-wav "$DATA/jordan_ref.wav" --ref-text "$WORK_DIR/ref.txt"

# Goldens (deterministic content only; wall times stay in WORK_DIR).
for case in plain clone_jordan; do
  rm -rf "$OUT_DIR/$case"
  python3 -I "$HERE/summarize.py" --dump "$WORK_DIR/$case/dump" --wav "$WORK_DIR/$case/out.wav" \
      --out "$OUT_DIR/$case" --case "$case" --text "$WORK_DIR/text.txt" \
      $([ "$case" = clone_jordan ] && echo --ref-text "$WORK_DIR/ref.txt")
done

# Manifest: qwentts commit, model hashes, CLI args, sampling. No timestamps or machine paths.
QWENTTS_COMMIT="$(git -C "$VENDOR" rev-parse HEAD 2>/dev/null || echo unknown)"
TALKER_SHA="$(shasum -a 256 "$TALKER" | cut -d' ' -f1)"
CODEC_SHA="$(shasum -a 256 "$CODEC" | cut -d' ' -f1)"
BIN_SHA="$(shasum -a 256 "$BIN" | cut -d' ' -f1)"
python3 -I - "$OUT_DIR/manifest.json" "$QWENTTS_COMMIT" "$TALKER_SHA" "$CODEC_SHA" "$BIN_SHA" \
    "$(basename "$TALKER")" "$(basename "$CODEC")" "$SEED" "$HERE/dump.patch" "$(shasum -a 256 "$HERE/dump.patch" | cut -d' ' -f1)" <<'PY'
import json, sys
(out, commit, talker_sha, codec_sha, bin_sha, talker_name, codec_name, seed, patch_path, patch_sha) = sys.argv[1:]
manifest = {
    "description": "Parity goldens from patched qwentts.cpp CPU reference. Regenerate with rust/tools/qwen-oracle/gen_goldens.sh",
    "qwentts_commit": commit,
    "qwentts_pin": "90efdc60",
    "dump_patch_sha256": patch_sha,
    "reference_binary_sha256": bin_sha,
    "models": {
        "talker": {"file": talker_name, "sha256": talker_sha},
        "codec": {"file": codec_name, "sha256": codec_sha},
    },
    "backend": "cpu (GGML_METAL/CUDA/VULKAN/SYCL/BLAS off, not native)",
    "sampling": {
        "seed": int(seed),
        "chain": "repetition_penalty -> temperature -> top_k -> top_p -> multinomial (Philox)",
        "talker": {"temperature": 0.9, "top_k": 50, "top_p": 1.0, "repetition_penalty": 1.05},
        "subtalker": {"temperature": 0.9, "top_k": 50, "top_p": 1.0},
        "max_new_frames": 512,
        "greedy": False,
    },
    "format": "wav16",
    "lang": "English",
    "cases": {
        "plain": {
            "argv": ["--model", "<talker>", "--codec", "<codec>", "--seed 42", "--temp 0.9", "--top-k 50",
                     "--top-p 1.0", "--rep-pen 1.05", "--sub-temp 0.9", "--sub-top-k 50", "--sub-top-p 1.0",
                     "--max-new 512", "--format wav16", "--lang English", "-o out.wav", "< text.txt"],
        },
        "clone_jordan": {
            "argv": ["(same as plain)", "--ref-wav data/jordan_ref.wav", "--ref-text <voices.json jordan text>"],
            "mode": "in-context (ICL) clone",
        },
    },
    "files_per_case": ["case.json", "codes.json", "prompt-ids.json", "bpe-text.json", "bpe-ref.json (clone only)", "prompt-ref-ids.json (clone only)",
                       "philox-seed42.json", "tensors.json", "*.bin <=16KiB"],
}
with open(out, "w", encoding="utf-8") as f:
    json.dump(manifest, f, indent=2, sort_keys=True)
    f.write("\n")
PY

echo "[gen] goldens written to $OUT_DIR"
echo "[gen] timings: $(cat "$WORK_DIR/plain/wall_seconds.txt")s plain, $(cat "$WORK_DIR/clone_jordan/wall_seconds.txt")s clone_jordan"
