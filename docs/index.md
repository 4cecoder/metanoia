# Metanoia docs

## Current (pure-Rust revamp)

| Doc | What it covers |
| --- | --- |
| [RUST_MIGRATION.md](RUST_MIGRATION.md) | Architecture, volatility tiers, split binaries, asset packs, state model, Qwen port plan, control protocol, telemetry, harness |
| [DESIGN_SYSTEM.md](DESIGN_SYSTEM.md) | "Tokyo Night Glass" tokens, type, motion, liquid glass renderer, layout and accessible-label contract |
| [FEATURE_INVENTORY.md](FEATURE_INVENTORY.md) | Every user-facing function from GTK/Android/iOS mapped to desktop tabs and parity ids |
| [ANDROID_RUST_BRIDGE.md](ANDROID_RUST_BRIDGE.md) | JNI surface, threading, OBB packs, Kotlin cutover plan, remote inspection |
| [HANDOFF-2026-11-26.md](HANDOFF-2026-11-26.md) | **Start here when resuming**: state, parked tasks, artifacts, next steps |
| [HYGIENE.md](HYGIENE.md) | Hooks, CI, lint policy, repo audit |
| [DEEP_LINKING_GUIDE.md](DEEP_LINKING_GUIDE.md), [ANDROID_DEEP_LINKS.md](ANDROID_DEEP_LINKS.md) | URL formats (ported to `metanoia-core::deeplink`) |
| [PACKAGING.md](PACKAGING.md) | Release packaging (to be updated for Rust binaries + packs) |

Machine-readable tracking:

- `rust/migration/tasks.toml`: task ledger (waves, owners, deps, acceptance)
- `rust/migration/parity.toml`: feature parity rows, rendered by `mh status`
- `rust/scenarios/*.json`: headed UI scenarios, run by `mh ui`
- `rust/tools/qwen-oracle/README.md`: TTS parity oracle and goldens

## Legacy (Zig/GTK + Python era)

`legacy/zig-gtk/` holds the docs for the code being removed: the GTK kit, signal safety, Zig nightly notes, the Zig split-binary plan, the old roadmap, gateway deprecation, DB sharding, maintenance postmortems, and research. They stay for reference until `mh zig` reports zero remaining lines.
