# Metanoia documentation index

[Back to Metanoia](../README.md) · [Download the app](../README.md#download-metanoia)

## Using the app

- [Learn Biblical Greek](GREEK.md) with the [web course](https://4cecoder.github.io/metanoia/learn/grammar/), alphabet, vocabulary cards and daily readings. See [text sources and licenses](GREEK.md#texts-and-credits).

- [Read John 1](../README.md#spend-five-minutes-in-john-1) with Greek and English side by side.
- [Reading guide](READING.md) covers search, study, notes, Psalm numbers and [narration by release](READING.md#listen-to-a-chapter).
- [Install the Gentoo build](LINUX.md#install-on-gentoo), [set up narration and voice cloning](LINUX.md#listen-on-gentoo) or [open the older Linux archive](LINUX.md#older-linux-archive).
- [Gentoo 2026.12.25](https://github.com/4cecoder/metanoia/releases/tag/gentoo-2026.12.25), [Windows, Mac and other Linux 2026.12.01](https://github.com/4cecoder/metanoia/releases/tag/2026.12.01) and [Android 2026.12.13](https://github.com/4cecoder/metanoia/releases/tag/2026.12.13) have separate downloads. A later Android release can appear in the desktop update banner.

## Working on Metanoia

| Task | Reference |
| --- | --- |
| Build the web course | [Next.js, WebAssembly and GitHub Pages](DEVELOPMENT.md#website), [lesson data](GREEK.md#texts-and-credits) |
| Work on mobile | [Android and JNI](DEVELOPMENT.md#android), [manual iOS builds](DEVELOPMENT.md#ios) |
| Measure custom voice generation | [Qwen3-TTS tests and timing](DEVELOPMENT.md#speech-performance) |
| Run the app and tests | [Developer guide](DEVELOPMENT.md), [test harness](DEVELOPMENT.md#the-metanoia-harness), [UI scenarios](../rust/scenarios/) |
| Understand the architecture | [Rust migration decisions](RUST_MIGRATION.md), [visual design and accessibility](DESIGN_SYSTEM.md) |
| Find work in progress | [Tasks](../rust/migration/tasks.toml), [feature parity](../rust/migration/parity.toml), [acceptance scenarios](USE_CASES.md) |
| Prepare a contribution or release | [Repository hygiene](HYGIENE.md), [Rust CI](../.github/workflows/rust.yml), [desktop release workflow](../.github/workflows/release.yml) |
| Prepare the texts | [Build content from source](DEVELOPMENT.md#build-content-from-source), [edition research](CONTENT_SOURCES.md), [Swete transcription project](SWETE_OCR.md) |
| Open a passage from another app | [Android links](ANDROID_DEEP_LINKS.md), [link formats](DEEP_LINKING_GUIDE.md) |
| Investigate narration | [Speech parity tests](../rust/tools/qwen-oracle/README.md), [media import](MEDIAGRAB.md) |

## Research and design proposals

These documents describe experiments and proposed work. For the features included in a download, follow the release links above.

- [Mobile inference plan](QWEN4_35B_A3B_MOBILE_FORWARD_PASS_PLAN.md)
- [Fluid simulation](research/fluid_simulation_agsl.md) and [lighting](research/pbr_lighting_agsl.md) for Android graphics

## Historical records

Keep these documents for context when tracing a decision. Their commands and progress estimates reflect the time they were written.

- [November 26 handoff](HANDOFF-2026-11-26.md), [November roadmap](ROADMAP.md) and [release planning](RELEASE_PLAN.md)
- [Feature inventory](FEATURE_INVENTORY.md) and [Android bridge plan](ANDROID_RUST_BRIDGE.md)
- [Earlier packaging](PACKAGING.md), [migration lessons](legacy/LESSONS.md) and [Zig, GTK and Python archive](legacy/zig-gtk/)
