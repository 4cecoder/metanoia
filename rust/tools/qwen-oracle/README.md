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

## Code predictor dumps (parity debugging)

`dump.patch` also patches `src/code-predictor-forward.h` and `src/pipeline-tts.cpp`. With
`QWEN_DUMP_DIR` set (for the talker hidden dumps) and `QWEN_CP_DUMP_DIR=<dir>` set, one run writes
per frame `t` (raw little-endian f32, no header):

| File | Content |
| --- | --- |
| `cp-logits-f{t:03}.bin` | the 15 group logits `[15, 2048]` (before temperature) |
| `cp-layers-f{t:03}.bin` | every layer output of every pass: pass 0 is `[2, 1024]`, passes 1..14 `[1, 1024]`, 5 layers each, pass-major |
| `cp-stages-f{t:03}.bin` | 10 intra-layer stages per layer per pass: norm1, q_proj, k_proj, v_proj, q_rope, k_rope, attn (pre o_proj), x_attn, norm2, ffn_gu |

`QWEN_DUMP_DIR` additionally writes `talker-hidden-step{t}.bin` for every step `t >= 1` (the
post-norm hidden that feeds frame `t`; frame 0 is the last row of `talker-hidden-prefill-final.bin`).
These are scratch-only (about 140 KB per frame set for logits, several MB for stages), not goldens.
The taps use `ggml_set_output`, which changes buffer reuse but not values (codes verified identical).

Run in the scratch dir, then point the Rust tests at the dumps:

```sh
QWEN_CP_DUMP_DIR=$D/plain QWEN_DUMP_DIR=$D/plain qwen-tts ...same args as gen_goldens.sh... < text.txt
QWEN_CP_DUMP_PLAIN=$D/plain QWEN_CP_DUMP_CLONE=$D/clone \
  cargo test --release -p metanoia-qwen --test code_predictor_tf -- --ignored --nocapture
```

`*_cp_oracle_hidden` feeds the predictor the oracle's own talker hidden and asserts >= 98% (it is
100%, bit-exact logits). `*_cp_stage_bisect` asserts every intra-layer stage is bit-identical and
otherwise names the first differing (pass, layer, stage). `plain_cp_logits_trace` prints per-group
logits error and whether the Rust sampler reproduces the golden code from the C++ logits.

### Findings (2026-11-26)

- Sampler, Philox schedule (`16t + k`), pass structure and KV handling were already correct:
  `sample_sub` on the C++ logits reproduces every golden code.
- Predictor logits were off by 0.2 to 1.3 once a rare ulp difference flipped a Q8_0 activation
  rounding. Two causes, both fixed: (1) RoPE: the oracle is built with FP contraction, so
  `x0*cos - x1*sin` is `fma(x0, cos, -(x1*sin))` and `x0*sin + x1*cos` is `fma(x0, sin, x1*cos)`;
  (2) softmax*V in the predictor is `ggml_vec_dot_f32` over the 16-key padded window (four 4-lane
  accumulators, then `x0+=x2`, `x1+=x3`, `x0+=x1`, pairwise horizontal add), not a `key % 4` fma chain.
- The remaining gap with the Rust talker hidden was the talker itself, fixed in the talker bisect below.

## Talker dumps (parity debugging)

With `QWEN_TK_DUMP_DIR=<dir>` set, the patched `talker-forward.h` writes, for the prefill
(`tk-stages-prefill.bin`) and the first 8 decode steps (`tk-stages-step{1..8}.bin`, step `n`
produces `talker-hidden-step{n}`), every intra-layer tensor of every layer as records of
`[ne0, ne1, ne2, ne3: i32][f32 data]`. 19 per layer: attn_norm, q_proj, k_proj, v_proj, q_norm,
k_norm, q_rope, k_rope, scores (raw `K^T Q`, `[n_pad, T, nq]`), probs (after `soft_max_ext`), attn
(before o_proj), o_proj, x_attn, ffn_norm, gate, up, silu*up, down, x_out. Scratch-only (about 80 MB
for a plain prefill). Together with `QWEN_DUMP_DIR` (`talker-hidden-step{t}.bin`, per-layer prefill
outputs) one `--max-new 9` run is enough:

```sh
QWEN_TK_DUMP_DIR=$D/plain QWEN_DUMP_DIR=$D/plain qwen-tts ... --max-new 9 < text.txt   # same args as gen_goldens.sh
QWEN_TK_DUMP_PLAIN=$D/plain QWEN_TK_DUMP_CLONE=$D/clone \
  cargo test --release -p metanoia-qwen --test code_predictor_tf -- --ignored --nocapture talker_stage_bisect
```

`*_talker_stage_bisect` asserts every stage of every layer is bit-identical (prefill and decode
steps 1..6, `QWEN_TK_STEPS` to change) and names the first differing (layer, stage) otherwise.
`*_code_predictor_tf` also compares the talker hidden of every step against the oracle dumps
(`QWEN_CP_DUMP_PLAIN` / `QWEN_CP_DUMP_CLONE`) and asserts relative L2 < 1e-5.

### Findings (talker, 2026-11-26)

Everything up to the QK-norm output was already bit-exact; two causes, both numeric:

1. `MRope` was unfused. The oracle's `ggml_rope_ext` NEOX is FMA-contracted exactly as in the
   predictor (`fma(x0, cos, -(x1*sin))`, `fma(x0, sin, x1*cos)`). The earlier "fusing drops
   agreement to 97%" result came from the attention error below masking the rope fix, not from a
   different kernel: with the fused rope, scores and softmax probabilities are bit-exact.
2. softmax*V was modelled as a tinyBLAS `key % 4` chain. The talker's `mul_mat(vt, probs)` is
   `ggml_vec_dot_f32` over the padded window, the same 4x4-accumulator reduction as the predictor
   (`nn::value_sum_ggml`, now shared). Zero-probability padding does not change the result, so the
   pad length (256) is irrelevant.

Result: prefill (28 layers) and decode hidden bit-identical, 34/34 (plain) and 32/32 (clone) steps.
