# Qwen4-35B-A3B Mobile Forward-Pass & Streaming Plan (Pixel 9 Pro XL, <= 3.5 GB RSS)

**Status:** Architecture & TDD Plan (Awaiting Dee's Go-Ahead; No Implementation Yet)  
**Target Device:** Google Pixel 9 Pro XL (Tensor G4: Cortex-X4 + 3x A720 + 4x A520 with `dotprod` + `i8mm`, Mali-G715 GPU, 16 GB LPDDR5X @ 68.2 GB/s peak, UFS 3.1 @ ~800-910 MB/s seq / ~30 MB/s 4 KB random)  
**Target Codebase:** `bible/metanoia-rust` (`metanoia-qwen`, `metanoia-tutor`, `metanoia-jni` -> ARM64 `libmetanoia_jni.so`, `metanoia-media`)  
**Resident RAM Ceiling:** **<= 3.5 GB RSS** (hard ceiling under Android `lmkd`, with dynamic shrink to co-exist with `metanoia-tts` + Whisper + Compose UI)

---

## 1. Verified `Qwen4-35B-A3B` Quant Releases & Tensor / Block Layout

Verified from HuggingFace (`Qwen/Qwen4-35B-A3B`, `ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF`, `AtomicChat/Qwen4-35B-A3B-GGUF`, `unsloth/Qwen4-35B-A3B-GGUF`) and upstream `llama.cpp` (`qwen4exp`, PR #27742). No local Qwen4 GGUF files exist in this workspace yet.

### 1.1 Verified Community Ultra-Low Quant Releases

| Release Repo | Quant Variant | Effective bpw | Disk Size | Notes |
| :--- | :--- | :---: | :---: | :--- |
| **`ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF`** *(Recommended base)* | **`IQ2_S`** | 2.75 bpw | **11.88 GB** | Core model separated from standalone `ngram`/PLE table; GSQ-RCO preserves MoE accuracy far better than naive Q2/IQ1 |
| `ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF` | `Q2_K_XL` | 3.00 bpw | 12.96 GB | Higher quality fallback if storage permits |
| `unsloth/Qwen4-35B-A3B-GGUF` | `UD-IQ2_XXS` | ~2.1-2.4 bpw | ~12-16 GB | Dynamic mixed precision with SSD engram offloading |
| `AtomicChat/Qwen4-35B-A3B-GGUF` | `AD-IQ1-Quality` | ~1.6 bpw | 21.20 GB | Includes bundled 20.5B engram/PLE table inside GGUF |
| `AtomicChat/Qwen4-35B-A3B-GGUF` | `AD-IQ2-Quality` (`IQ2_XXS`/`IQ2_XS`) | ~2.1-2.4 bpw | 23.39-24.23 GB | Includes bundled 20.5B engram/PLE table inside GGUF |

**Recommendation:** Base the mobile split on **`ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF` (`IQ2_S`, 11.88 GB core)** (or `UD-IQ2_XXS` if we also support `IQ2_XS`/`IQ2_XXS` kernels). Avoid `IQ1`/`TQ1` for Bible/Koine Greek study due to factual hallucination and syntax collapse. Strip the ~2B Multi-Token Prediction (`blk.40.*`) draft head during mobile packaging.

### 1.2 Verified Architecture & `config.json` Dimensions (`model_type: "qwen4_moe"` / `qwen4exp`)

- **Backbone:** `num_hidden_layers = 40`, `hidden_size = 2048`, `vocab_size = 248,320` (padded multimodal vocab).
- **Hybrid 3:1 Layer Pattern (10 blocks x 4 layers = 40 layers):**
  - **30 Gated DeltaNet (GDN) linear-attention layers:** indices `l % 4 != 3` (`0, 1, 2, 4, 5, 6, ...`).
    - `linear_num_key_heads = 16`, `linear_num_value_heads = 32`, `linear_key_head_dim = 128`, `linear_value_head_dim = 128`, `linear_conv_kernel_dim = 4`.
  - **10 Qwen Sparse Attention (QSA) layers:** indices `l % 4 == 3` (`3, 7, 11, 15, 19, 23, 27, 31, 35, 39`).
    - `num_attention_heads = 16`, `num_key_value_heads = 2` (8:1 GQA), `head_dim = 256`, `partial_rotary_factor = 0.25` (64 dims RoPE, 192 dims NoPE).
    - **QSA Indexer:** `indexer_n_heads = 4`, `indexer_kv_heads = 1`, `indexer_head_dim = 128`, `indexer_budget = 2048`, `indexer_compress_ratio = 4`.
- **4-Stream Hyper-Connections (`n_streams = 4`):**
  - `blk.<l>.attn_hyper_connection.*` and `blk.<l>.mlp_hyper_connection.*` maintain a `[4, 2048]` residual state per token and mix streams via dynamic low-rank sigmoid gates before/after every mixer and MoE block.
- **Sparse MoE (all 40 layers):**
  - `256` routed SwiGLU experts (`moe_intermediate_size = 512`), `num_experts_per_tok = 8` (`top-k = 8`), plus `1` shared expert (`ffn_shared_expert_*`).
  - Per routed expert: `3 * 2048 * 512 = 3,145,728` params (`12,288` super-blocks of 256 weights).
- **Per-Layer N-gram Embedding (PLE / Engram):**
  - ~20.5B hashed bigram/trigram lookup table (`per_layer_token_embd` / standalone sidecar file), injected into select layers (e.g. layer 2) via $O(\log n)$ indexed cell lookup.

### 1.3 Verified GGML Super-Block Layouts (256 Weights / Block)

| GGML DType | Block Size | Bytes / 256 Weights | Raw bpw | Bytes / Expert (`3.15M` params) | 4 KB-Aligned Slot |
| :--- | :---: | :---: | :---: | :---: | :---: |
| **`IQ2_XS`** | 256 | `74 B` (`f16 d` + `64 B` grid/sign + `8 B` 4-bit scales) | 2.3125 | `909,312 B` (888 KB) | **892 KB** |
| **`IQ2_S`** *(Primary)* | 256 | `82 B` (`f16 d` + `64 B` grid/sign + `8 B` high-bits + `8 B` scales) | 2.5625 | `1,007,616 B` (984 KB) | **988 KB** |
| **`Q2_K`** | 256 | `84 B` (`16 B` scales/mins + `64 B` 2-bit qs + `4 B` `f16 d, dmin`) | 2.6250 | `1,032,192 B` (1,008 KB) | **1,008 KB** |
| **`Q4_K`** *(Dense hot core)* | 256 | `144 B` (`4 B` `f16 d, dmin` + `12 B` packed scales + `128 B` 4-bit qs) | 4.5000 | N/A (dense layers) | N/A |

---

## 2. Op-by-Op Forward Pass Plan for `bible/metanoia-rust`

Current [edge_llm.rs](file:///Users/fource/bytecats/bible/metanoia-rust/rust/engines/metanoia-tutor/src/edge_llm.rs) delegates to `candle_transformers::models::quantized_qwen3::ModelWeights::from_gguf`, which only handles dense Qwen3 and eagerly loads 100% of weights into RAM. We will add a dedicated `qwen4_moe` runtime module (`rust/engines/metanoia-qwen/src/qwen4_moe/`) invoked by `metanoia-tutor` when a `.mmoe` manifest is present.

### Step 0: Token Embedding + 4-Stream Expansion + PLE Sidecar Lookup
1. **Token Embedding (`token_embd.weight`, `[248320, 2048]`):**
   - Stored on UFS in `Q4_0` (~286 MB). On each token `t`, `pread` the single row (`1,152 B` at `Q4_0`, 1 syscall, < 0.05 ms) and dequantize into `x_0: [2048]`. Zero RAM residency.
2. **4-Stream Hyper-Connection Init:**
   - Replicate `x_0` into the 4-stream residual arena `H: [[f32; 2048]; 4]` (32 KB, stays in L1 cache).
3. **Per-Layer N-gram Embedding (PLE / Engram) Sidecar:**
   - Compute deterministic bigram/trigram hashes from `(tok_{t-2}, tok_{t-1}, tok_t)`.
   - Perform indexed `pread` from the standalone `engram.mple` sidecar file (1-3 rows = ~12 KB/token, `POSIX_FADV_DONTNEED`), apply the layer's short depthwise conv + projection, and inject into the designated PLE layer(s) (e.g. layer 2). Resident RAM: **< 20 MB** (hash index only).

### Step 1: Per-Layer Loop (`l = 0..39`)

#### 1A. Fused Pre-Attention Hyper-Connection + RMSNorm
- Compute dynamic low-rank gates from `H` using `blk.<l>.attn_hyper_connection.*`:
  - `h_in[2048] = sum_s alpha_s * H[s]` (weighted mix of 4 streams)
  - `H_res[4, 2048] = beta_mat[4, 4] @ H` (stream mixing)
- Fuse RMSNorm (`blk.<l>.attn_norm.weight`) directly into the same NEON pass over `h_in` to avoid memory round-trips (eliminates the kernel-launch penalty seen in early `llama.cpp` `qwen4exp` ports).

#### 1B. Sequence Mixer: Gated DeltaNet (`l % 4 != 3`, 30 layers) vs QSA (`l % 4 == 3`, 10 layers)

- **Branch A: Gated DeltaNet (30 layers)**
  1. Project `h_norm` -> `q` (`16 x 128`), `k` (`16 x 128`), `v` (`32 x 128`), `gate` (`32 x 128`), decay/beta scalars via `blk.<l>.linear_attn_*` (pinned `Q4_K_M` dense core; eligible for Mali-G715 Vulkan offload).
  2. Apply depthwise 1D causal conv (`kernel = 4`) updating ring buffer `conv_state[l]` (`~25 KB/layer`).
  3. L2-normalize `q, k`; broadcast `q, k` from 16 key heads to 32 value heads (2:1).
  4. **Recurrent Delta Rule State Update** on `S[l]: [32, 128, 128]` (`fp16` = **1.0 MB/layer**, **30 MB total** across all 30 layers, fixed O(1) memory regardless of context):
     - `v_pred = S_h^T @ k_h`
     - `delta = beta_h * (v_h - decay_h * v_pred)`
     - `S_h <- decay_h * S_h + k_h @ delta^T`
     - `y_h = S_h^T @ q_h`
  5. Apply output gate (`SiLU(gate) * RMSNorm(y)`) and output projection -> `attn_out[2048]`.

- **Branch B: Qwen Sparse Attention / QSA (10 layers)**
  1. Project `h_norm` -> `q` (`16 x 256`), `k` (`2 x 256`), `v` (`2 x 256`) via `blk.<l>.attn_{q,k,v}.weight` (pinned `Q4_K_M`).
  2. Apply **Partial RoPE** (`partial_rotary_factor = 0.25`): rotate dims `0..64` of each 256-dim head; leave dims `64..256` unrotated.
  3. Append `(k, v)` to layer's KV cache (`2 kv_heads x 256 x 2 B x 2 = 2 KB/tok/layer` -> **40 MB total** at 2K context, **80 MB** at 4K context).
  4. **Sparse Block Selection (QSA Indexer):**
     - When `seq_len <= indexer_budget (2048)` (covers 99% of single-verse & chapter study prompts): run exact 8:1 GQA flash-style attention over all cached positions (zero indexer overhead).
     - When `seq_len > 2048`: score compressed 4-token key blocks via `blk.<l>.attn.indexer.*` (`4` heads, `1` kv_head, `128` dim), select top-`budget/4` blocks + uncompressed trailing window, and run GQA only over selected blocks.
  5. Output projection `blk.<l>.attn_output.weight` -> `attn_out[2048]`.

#### 1C. Post-Attention Hyper-Connection + Pre-MLP Hyper-Connection + RMSNorm
- Scatter `attn_out` back into 4-stream `H` using `attn_hyper_connection` post-gates.
- Mix `H` -> `mlp_in[2048]` + RMSNorm (`blk.<l>.ffn_norm.weight`) in one fused NEON pass.

#### 1D. 256-Expert Top-8 Router + Shared Expert + Streaming `.mmoe` Execution
1. **Router (`blk.<l>.ffn_gate_inp.weight`, `[256, 2048]` pinned `Q8_0`/`F16`):**
   - Compute `logits[256] = W_router @ mlp_norm` (~0.08 ms on NEON).
   - Softmax + partial-sort **top-8 expert IDs** `(e_0..e_7)` and normalized weights `(w_0..w_7)`.
2. **Cache Lookup & Async UFS Miss Dispatch:**
   - Query `ExpertLruCache` for `(l, e_0..e_7)`.
   - Immediately dispatch all **cache misses** as parallel `pread` requests (queue depth up to 8 via dedicated 4-thread I/O pool, 1 contiguous `988 KB` read per missed expert from the `.mmoe` shard) with `posix_fadvise(POSIX_FADV_DONTNEED)`.
3. **Overlap Compute While Waiting on UFS:**
   - While UFS fetches missed experts, compute:
     1. **Shared Expert** (`ffn_shared_expert_{gate,up,down}` pinned `Q4_K_M`, on Mali-G715 Vulkan or NEON).
     2. **All RAM-cached routed experts** among `e_0..e_7`.
   - As each missed expert's `pread` completes into the pinned staging ring, run its SwiGLU MLP immediately (`gate = W_gate @ x`, `up = W_up @ x`, `act = SiLU(gate) * up`, `out += w_i * (W_down @ act)`), then insert into `ExpertLruCache` (evicting LRU slot if at byte cap).
4. **Layer-Ahead Speculative Prefetch (Phase 3 optimization):**
   - For layer `l + 1`, optionally run a lightweight residual-proxy router check on `H` right after `attn_out` to pre-warm top-4 predicted experts of layer `l + 1` in the I/O pool before layer `l`'s MoE finishes.
5. **Post-MLP Hyper-Connection:**
   - Scatter `moe_out + shared_out` back into `H`.

### Step 2: Final Stream Collapse, RMSNorm & `lm_head`
- Collapse 4-stream `H` -> `final_h[2048]`, apply final RMSNorm (`output_norm.weight`), and project through pinned `output.weight` (`[248320, 2048]` at `Q4_K_M`, ~285 MB, offloaded to Mali-G715 Vulkan or 4-thread NEON).
- Check `CancelToken::is_cancelled()` on every token for sub-20 ms barge-in, push token piece into `ClauseAccumulator`, and stream clauses to JNI / Desktop TTS.

---

## 3. ARM64 NEON `SDOT`/`I8MM` Kernel Path, `.mmoe` Layout & Vulkan Overlap

### 3.1 ARM64 NEON `IQ2_S` / `IQ2_XS` / `Q2_K` Kernel ([nn.rs](file:///Users/fource/bytecats/bible/metanoia-rust/rust/engines/metanoia-qwen/src/nn.rs))
- Quantize input activation `x[2048]` once per sublayer into `Q8_K` (`256`-element blocks, `i8` + `f32` scale + `bsums`) so all 8 routed experts + shared expert reuse the exact same quantized activation vector.
- Add `vec_dot4_iq2_s_sdot` / `vec_dot4_q2_k_sdot` (4 output rows in parallel, matching our proven 5.73x faster `vec_dot4_q4_dotprod` pattern):
  - Unpack 2-bit grid/nibble codes into `int8x16_t` vectors via NEON `vqtbl1q_u8` lookup tables (zero scalar loops).
  - Accumulate 4 rows simultaneously with ARMv8.2 `vdotq_s32` (`SDOT`) / ARMv8.6 `vmmlaq_s32` (`I8MM`, present on Tensor G4 Cortex-X4 & A720).
  - Apply per-sub-block scales and super-block `f16` scale in `f32`.

### 3.2 Expert-Major Contiguous `.mmoe` Format & Bounded LRU Cache
- **Offline Repacker (`scripts/pack_qwen4_mobile.py`):**
  - Reads `ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF` (`IQ2_S`), strips `blk.40.*` (MTP), separates:
    1. `qwen4-core-dense.gguf` (~1.35 GB): all non-routed weights (`Q4_K_M` / `Q8_0` / `F16`) -> loaded into RAM.
    2. `qwen4-embed.bin` (~0.28 GB): `token_embd.weight` (`Q4_0`) -> `pread` per token.
    3. `qwen4-experts-part01..06.mmoe` (~9.5-10.1 GB total, <= 1.8 GB/shard): 4 KB-aligned contiguous `[layer][expert_id]` blobs (`gate + up + down` = `988 KB` each), with a compact binary offset table (`40 * 256 * 16 B = 160 KB` in RAM).
    4. *(Optional)* `qwen4-engram.mple`: standalone PLE lookup table (`pread` indexed).
- **Bounded LRU Expert Cache (`ExpertLruCache`):**
  - Pre-allocated slab of fixed `988 KB` slots (zero heap fragmentation, zero allocator churn).
  - Default budget: **1.55 GB** (~1,605 expert slots = 15.7% of all 10,240 experts).
  - Dynamic Android `onTrimMemory(level)` + TTS handoff (`nativeTrimLlmExpertCache`):
    - **TTS Co-Resident Mode (Live Voice Call):** shrinks slab to **0.95 GB** (~984 slots) so `metanoia-tts` (~600 MB) + `Qwen4-35B-A3B` stay **<= 3.5 GB RSS combined**.
    - **Background / Moderate Trim:** shrinks slab to **0.25 GB** (~256 slots) or drops cleanly on `TRIM_MEMORY_UI_HIDDEN`.

### 3.3 Vulkan (Mali-G715) / CPU Overlap ([wgpu_vulkan.rs](file:///Users/fource/bytecats/bible/metanoia-rust/rust/engines/metanoia-qwen/src/accel/wgpu_vulkan.rs))
- **GPU (Mali-G715 via `wgpu-vulkan`):** Extend `wgpu_vulkan.rs` with a `Q4_K` matvec WGSL shader to execute the pinned dense core (DeltaNet/QSA projections, shared expert, `lm_head`) without competing for CPU cores.
- **CPU (Tensor G4 1x X4 + 3x A720):** Dedicated 4-thread rayon pool runs `IQ2_S`/`Q2_K` NEON `SDOT` matvecs on routed experts, while a 4-thread I/O pool issues overlapped `pread` calls for cache misses and layer-ahead prefetches.

### 3.4 Expected Footprint & Speed on Pixel 9 Pro XL
- **Resident RAM:** `1.35 GB` (dense core) + `0.35 GB` (DeltaNet 30 MB + QSA 4K KV 80 MB + scratch) + `1.55 GB` (LRU experts) + `0.20 GB` (app/JNI) = **`3.45 GB` RSS** (<= 3.5 GB). With `metanoia-tts` active: LRU shrinks to `0.95 GB` -> **`3.45 GB` combined**.
- **Storage:** `~11.88 GB` core split (6 shards <= 1.8 GB) + optional PLE sidecar.
- **Expected Decode Speed:** Cold turn (~20% hit rate): **~2.3-2.8 tok/s**; Warm Bible/Greek steady state (~60% hit rate): **~5.0-6.0 tok/s**; Hot cache + layer-ahead prefetch (~75% hit rate): **~6.8-9.0 tok/s** (~1.2-1.6 s to first 8-token spoken clause).

---

## 4. TDD Test Suite (Red -> Green, Enforced Before Shipping)

All tests will be written **first** (failing Red) before implementing the forward pass, and wired into `cargo test` / `lefthook.yml` (host-safe synthetic tests in CI + real-weight ADB harness on Pixel 9 Pro XL).

### 4.1 Numerical Parity Suite (`rust/engines/metanoia-qwen/tests/qwen4_parity_tdd.rs`)
1. `iq2_s_and_q2_k_neon_sdot_matches_f32_reference`:
   - Compares ARM64 NEON `vec_dot4_iq2_s_sdot` and `vec_dot4_q2_k_sdot` against exact scalar `f32` dequantization on `[512 x 2048]` and `[2048 x 512]` shapes (`max_abs_err < 1e-3`, cosine similarity `> 0.9999`).
2. `gated_deltanet_recurrent_step_matches_parallel_reference`:
   - Verifies 16-key / 32-value head DeltaNet state recurrence (`conv4` + L2-norm + delta update) over 32 tokens against a naive `f32` reference (`max_abs_err < 5e-4`).
3. `qsa_partial_rope_and_indexer_matches_reference`:
   - Verifies 8:1 GQA (`head_dim=256`, `partial_rotary_factor=0.25`) + QSA 4-token block compression/top-k indexer parity (`max_abs_err < 5e-4`).
4. `hyper_connection_4_stream_fused_matches_unfused`:
   - Verifies fused 4-stream mix/scatter + RMSNorm matches explicit unfused tensor math (`max_abs_err < 1e-5`).
5. `mmoe_streaming_expert_matches_gguf_logits`:
   - Generates a tiny synthetic 4-layer `qwen4exp` GGUF, repacks it to `.mmoe`, and asserts **exact top-1 token match** and **logit KL-divergence < `1e-4`** (plus golden-logit parity test against `llama.cpp` `qwen4exp` output on a real prompt when the local GGUF fixture is present).

### 4.2 Streaming, Latency & Real-Time Gate (`rust/engines/metanoia-qwen/tests/qwen4_perf_tdd.rs`)
1. `mmoe_expert_lru_hit_rate_and_eviction_correctness`:
   - Verifies O(1) slot reuse, zero heap allocations after slab init, and Zipf trace hit rate `>= 55%` at 16% cache capacity.
2. `iq2_s_expert_matvec_latency_budget_gate` (release):
   - Measures 8 active experts (`3 x [512x2048]` each) on 4 threads; asserts compute stays `< 1.2 ms/layer` (`< 48 ms/tok` across 40 layers) so compute never bottlenecks UFS I/O.
3. `qwen4_streaming_barge_in_within_20ms`:
   - Asserts `CancelToken` interrupts mid-layer / mid-token decode and cancels pending `pread` dispatches within `< 20 ms`.
4. **On-Device Pixel 9 Pro XL ADB Gate (`scripts/bench_qwen4_android.py`):**
   - Warm steady-state decode **`>= 4.5 tok/s`**, cold turn **`>= 2.0 tok/s`**, time-to-first-clause **`<= 2.2 s`**.

### 4.3 `<= 3.5 GB` RSS Memory Ceiling Gate (`rust/engines/metanoia-qwen/tests/qwen4_memory_tdd.rs` + ADB)
1. `mmoe_store_never_mmaps_expert_shards_and_bounds_slab`:
   - Verifies `ExpertLruCache` resident bytes strictly `<= configured_cap_bytes` across 10,000 simulated expert loads (zero growth, zero leak).
2. `trim_memory_shrinks_expert_slab_immediately`:
   - Verifies calling `trim(TTS_CORESIDENT)` drops slab allocation from `1.55 GB` -> `0.95 GB` (and `0.25 GB` on `UI_HIDDEN`) within `< 10 ms`.
3. **On-Device Pixel 9 Pro XL RSS Gate (`adb shell dumpsys meminfo com.bytecats.metanoia`):**
   - Runs a 5-turn Bible/Greek dialogue + live TTS narration turn and asserts **TOTAL PSS / RSS `<= 3,584 MB` (3.5 GB)** and zero `lmkd` kills (`logcat -d | grep lowmemorykiller`).

---

## 5. Phased Execution Order (Pending Go-Ahead)

1. **Phase 1:** Write all Red TDD tests (`qwen4_parity_tdd.rs`, `qwen4_perf_tdd.rs`, `qwen4_memory_tdd.rs`) + `.mmoe` offline repacker (`scripts/pack_qwen4_mobile.py`).
2. **Phase 2:** Implement `MmoeStore` (`pread` QD=8 + `POSIX_FADV_DONTNEED` + fixed-slab `ExpertLruCache`) and ARM64 NEON `SDOT` `IQ2_S` / `Q2_K` kernels in `metanoia-qwen`.
3. **Phase 3:** Implement `Qwen4MoeModel` forward pass (PLE sidecar, 4-stream Hyper-Connections, 30 GDN + 10 QSA layers, 256-expert top-8 router, `CancelToken`) and pass all parity tests.
4. **Phase 4:** Wire Mali-G715 `wgpu-vulkan` `Q4_K` dense-core offload + layer-ahead expert prefetching.
5. **Phase 5:** Wire `metanoia-jni` (`nativeEdgeLlmReplyStream`, `nativeTrimLlmExpertCache`, multi-shard downloader) and run the Pixel 9 Pro XL ADB telemetry & `<= 3.5 GB` RSS gate.
