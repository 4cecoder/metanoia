# qwen-oracle: parity oracle for the pure-Rust Qwen3-TTS port

qwentts.cpp (pinned commit `90efdc60`, vendored at `bible/metanoia/vendor/qwentts.cpp`)
is used **only** to generate expected outputs. Nothing in the Rust build links to it,
and nothing here modifies `vendor/`. Goldens land in
`rust/engines/metanoia-qwen/tests/golden/`.

## Files

| File | Purpose |
| --- | --- |
| `build.sh` | Copies the vendor tree to a scratch dir (no `.git`, no models), applies `dump.patch`, configures CPU-only Release (Metal, CUDA, Vulkan, SYCL, BLAS off; `GGML_NATIVE=OFF`), builds `qwen-tts`. |
| `dump.patch` | Patch for `tools/qwen-tts.cpp`. With `QWEN_DUMP_DIR` set it writes `bpe-text.json` (input text ids), `bpe-ref.json` (transcript ids), `prompt-ref-ids.json` (ICL only: chat-wrapped reference ids `<|im_start|>assistant\n{ref}<|im_end|>\n<|im_start|>assistant\n`; the assembled ICL sequence is these ids followed by the text prompt ids, with codec frames interleaved as embeddings, not ids), `philox-seed42.json` (raw Philox4x32-10 words and uniform bit patterns for subsequences 0..63, seed 42), and turns on the existing debug dumper (`prompt-ids.bin`, `spk-emb.bin`, `codes-full.bin`, `talker-hidden-*.bin`, `output-audio.bin`, ...). No effect on synthesis. |
| `gen_goldens.sh` | Runs the patched binary for the two cases and writes goldens plus `manifest.json`. |
| `summarize.py` | Stdlib-only helper: turns a dump dir and WAV into golden files (`tensors.json`, `codes.json`, `prompt-ids.json`, `case.json`). |

## Regenerate

```sh
rust/tools/qwen-oracle/build.sh          # ~3 min first time, -j4
rust/tools/qwen-oracle/gen_goldens.sh    # ~5 min for both cases
```

Env overrides: `QWENTTS_SRC`, `QWEN_ORACLE_SCRATCH` (scratch copy and build dir),
`QWEN_TTS_BIN`, `METANOIA_MODEL_DIR` (default `~/Library/Application Support/Metanoia/models/qwen3`),
`OUT_DIR`, `WORK_DIR`. Wall-clock timings go to `WORK_DIR`, not to the goldens, so
goldens stay byte-identical across runs.

## Cases and CLI

Both cases use the 0.6B Base talker (`qwen-talker-0.6b-base-Q8_0.gguf`) and
`qwen-tokenizer-12hz-Q8_0.gguf`, English, seed 42, and the default sampling chain with
every value pinned explicitly (repetition penalty -> temperature -> top-k -> top-p ->
multinomial from Philox). Greedy was not used because it would skip the Philox draw
that the PRNG golden is meant to cover.

```
qwen-tts --model <talker> --codec <codec> --lang English --seed 42 \
  --temp 0.9 --top-k 50 --top-p 1.0 --rep-pen 1.05 \
  --sub-temp 0.9 --sub-top-k 50 --sub-top-p 1.0 --max-new 512 --format wav16 \
  [--ref-wav data/jordan_ref.wav --ref-text <transcript>] -o out.wav < text.txt
```

- `plain`: text `In the beginning God created the heavens and the earth.`, no reference voice.
- `clone_jordan`: same text, in-context (ICL) clone from `data/jordan_ref.wav` with the
  transcript for `jordan` in `data/voices.json`.

## Golden files

Root: `manifest.json` records the qwentts commit, the sha256 of both GGUFs and of the
reference binary and patch, the CLI args, and the sampling settings. It holds no
timestamps or machine paths.

Per case (`plain/`, `clone_jordan/`):

- `case.json`: input text (and transcript for clone), WAV sample count, sample rate, WAV
  sha256, and output-audio f32 stats (first 8, L2, sha256 of the raw dump).
- `codes.json`: final code matrix `frames x 16` as ints. Row t is `[semantic, acoustic 1..15]`
  for talker step t. `first3_frames` covers the first three steps. Exact integer compare.
- `codes-full.bin`: the same matrix as the debug-dumper binary (int32 ndims, shape, float32
  data holding ints).
- `prompt-ids.json` / `prompt-ids.bin`: text-side prompt ids from prompt-builder (exact ints).
  Both cases have 19 ids (`<|im_start|>assistant\n{text}<|im_end|>\n<|im_start|>assistant\n`). The ICL reference ids are in `prompt-ref-ids.json`, not here.
- `bpe-text.json`: BPE ids for the input text (`plain` = `[641, 279, 7167, 4264, 3465, 279, 62780, 323, 279, 9393, 13]`).
- `bpe-ref.json` (clone only): BPE ids for the transcript (without role wrapper).
- `prompt-ref-ids.json` (clone only): see the note above.
- `philox-seed42.json`: first 64 Philox4x32-10 output words `[x, y, z, w]` for counter
  `(0, 0, k, 0)` and key 42, plus the f32 bit patterns of the uniforms. Exact uint32 compare.
- `tensors.json`: every dumped tensor with shape, first 8 values, L2 norm and sha256 of the
  `.bin`. For 2-D tensors it also records the last row (first 8, L2), which is the last
  prefill position. `talker-hidden-prefill-l0` and `talker-hidden-prefill-final` are the
  hidden-state checks; `spk-emb` is the speaker x-vector (clone only).
- `*.bin` (<= 16 KiB): raw dumper files copied as-is: `talker-hidden-step1`, `next-emb-step0`,
  `tts-pad-embed`, `trailing-text-hidden`, `talker-logits-prefill`, `spk-emb`, `ref-codes`,
  `mel-hann`, `spk-asp`, `codes-step0`. Layout: int32 ndims, int32 shape[ndims], float32 data
  (little endian).

The output WAV is not stored (about 130 KB). Its sha256 is in `case.json`.

## Tolerances

- Exact equality: BPE ids, prompt ids, Philox words and bits, all codes (`codes.json`,
  `codes-full.bin`), WAV sample count. The WAV sha256 is exact only if the Rust side
  reproduces the quantised output bit-for-bit. Treat it as informational until the float
  path is proven.
- Float paths (`tensors.json` entries, `.bin` hidden states, speaker x-vector, output-audio
  f32): compare with `max_abs_err` (initial bound 1e-3 for F32 hidden states, looser for
  Q8_0 matmul paths; tighten once the Rust port is measured). Use `l2` and `first8` as cheap
  smoke checks before the full tensor compare.
- Reference is CPU-only. Expect some drift from a GPU reference, not from this one.

## Determinism

`gen_goldens.sh` was run twice into separate output dirs and the trees were compared with
`diff -r` with identical results (all files byte-identical, manifest identical). Any byte
difference means a non-deterministic reference and must be investigated before trusting the goldens.
