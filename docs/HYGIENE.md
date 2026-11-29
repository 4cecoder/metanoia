# Repository hygiene

Status: living doc. Rust migration context lives in `docs/RUST_MIGRATION.md`.

## Hygiene rules

- **Hooks** (`lefthook.yml`, install once with `lefthook install`):
  - pre-commit (parallel): `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, scoped to `rust/`.
  - pre-push: `cargo test --workspace`.
  - Never bypass with `LEFTHOOK=0` or `--no-verify`. Fix the cause.
- **CI** (`.github/workflows/rust.yml`): runs on changes to `rust/**` or `data/bible.db` on ubuntu and macOS. Steps: fmt check, clippy `-D warnings`, `cargo test --workspace`, then `mh status` as an informational step (`continue-on-error`).
- **Supply chain**: `rust/deny.toml` (`cargo deny check` from `rust/`). Permissive licenses only (MIT, Apache-2.0, BSD-2/3, ISC, Unicode-3.0, Zlib, MPL-2.0). No GPL/AGPL/BSL. Duplicate crate versions warn only.
- **Toolchain**: `rust/rust-toolchain.toml` pins `stable` with rustfmt and clippy, and the three targets (macOS arm64, Linux x86_64, Android arm64).
- **Formatting**: `.editorconfig` sets UTF-8, LF, final newline, trimmed trailing whitespace. Four spaces for rs/kt/zig, two for json/yml/toml/md/ts. Rust formatting is in `rust/rustfmt.toml`.
- **Ignored build output**: `rust/target/` (also ignored by `rust/.gitignore`).
- **Do not track**: `vendor/` (native build deps and GGUF weights, gitignored on purpose). Anything under `data/` except the tracked `bible.db` and voice WAVs listed in `docs/MAINTENANCE.md`.

### Running `mh` (metanoia harness)

The harness crate is `rust/crates/metanoia-harness` (binary `mh`). It is not in the workspace yet, so the CI step currently fails and is marked `continue-on-error`. Once it exists, run from `rust/`:

```
cargo run -p metanoia-harness -- status   # migration dashboard
cargo run -p metanoia-harness -- test     # per-crate tests
cargo run -p metanoia-harness -- all      # test + ui + status
```

## Repo-root audit (2026-11-26)

Report only. Nothing was deleted or moved.

| Path | Size | Finding | Recommendation |
| --- | --- | --- | --- |
| `git-push.py` | 4.0K | One-off script with hard-coded `/Users/fource/bytecats/metanoia` path. It commits and runs `git push origin master`. | **Delete.** It is a push-to-master hazard and violates the no-push rule in CLAUDE.md. |
| `git-push.sh` | 4.0K | Same as above, shell version. | **Delete.** Same reason. |
| `test_tts_transcription.py` | 12K | End-to-end TTS/Whisper script at repo root, not a test in `tests/`. | **Move to `tools/`** (or `tests/` if it is a real test). |
| `TTS_WHISPER_TEST_RESULTS.md` | 4.0K | Dated experiment notes at root. | **Move to `docs/`** or delete once folded into `docs/MAINTENANCE.md`. |
| `CORPUS_INDEXING_ARCHITECTURE.md` | 12K | Design doc at root. | **Move to `docs/`**. |
| `index.html` | 24K | Root page; `CLAUDE.md` marks the Next.js frontend as primary and this as deprecated for chkm8, but this repo is metanoia. Confirm. | **Keep** if served by Pages; otherwise move to `site/` or delete. |
| `uv.lock` | 180K | Python lockfile for `pyproject.toml`. | **Keep** (in use by `make test`). |
| `build.zig`, `build.zig.zon` | 36K, 8K | Zig build, to be removed in W6 of the migration. | **Keep until Zig removal.** |
| `docker-compose.yml`, `Makefile`, `pyproject.toml`, `.gitattributes`, `.gitignore`, `README.md`, `CLAUDE.md` | small | Core config and docs. | **Keep.** |

Other tracked items to review (outside the root):

- `vendor/ui-kit/` (1.1M, including `.cursor/` and `CLAUDE.md`) and `site/vendor/ui-kit/` (1.1M, a duplicate copy). The `vendor/` rule says native deps are never committed. Confirm whether `vendor/ui-kit` should be tracked at all, and remove the duplicate under `site/`.
- `mobile/app/src/test/resources/biblehub/*.html` and `scraper_html/*.html` (up to 352K each). Fixtures, so **keep**.
- `site/bun.lock` (224K). Lockfile, **keep**.

Not found tracked: `.DS_Store`, `htmlcov/`, `.playwright-mcp/`, `uploads/`, `cache/`, `*.pyc`, `*.log`, `*.bak`, `*.orig`.

### Large tracked files (top 20, KB)

| Size (KB) | Path | Notes |
| --- | --- | --- |
| 43944 | `data/bible.db` | Intentional (see CLAUDE.md). Under the GitHub 100 MB limit. |
| 2816 | `data/roumie_perfect_15s.wav` | Voice reference clip. Intentional. |
| 704 | `data/tommy.wav`, `data/shamoun_ref.wav`, `data/mari_ref.wav`, `data/lennox_ref.wav`, `data/jordan_ref.wav` | Voice clips. Intentional. |
| 704 | `aikit/testdata/tommy.wav` | Example clip. Intentional. |
| 472 | `data/shapiro.wav` | Referenced by `data/voices.json`. **Keep.** |
| 364 | `assets/metanoia.ico` | Icon. Keep. |
| 348 | `mobile/app/src/test/resources/biblehub/genesis_1.html` | Fixture. Keep. |
| 316 | `mobile/app/src/test/resources/biblehub/1_corinthians_1.html` | Fixture. Keep. |
| 224 | `site/bun.lock` | Lockfile. Keep. |
| 180 | `uv.lock` | Lockfile. Keep. |
| 176 | `vendor/ui-kit/dist/index.cjs.map`, `site/vendor/ui-kit/dist/index.cjs.map` | Source maps for a vendored dist. **Review**: drop the maps or the vendored copy. |
| 172 | `vendor/ui-kit/dist/index.js.map`, `site/vendor/ui-kit/dist/index.js.map` | Same as above. |
| 176, 172 | `mobile/app/src/test/resources/scraper_html/biblegateway_*.html` | Fixtures. Keep. |
