# mediagrab

Standalone pure-Rust library and CLI for extracting short 24 kHz mono PCM/WAV audio clips from YouTube URLs or direct media URLs.

## Scope

- **URL parsing**: YouTube (`youtube.com/watch`, `youtu.be`, `/shorts/`, `/embed/`, `m.` and `music.` hosts, `t=`/`start=` timestamps) and direct audio URLs (`wav`, `mp3`, `ogg`/`opus`, `m4a`/`aac`, `flac`, `webm`).
- **Innertube player API**: Client-profile request builder with fallback across clients, `playabilityStatus` error typing, `videoDetails`, and `streamingData.adaptiveFormats` parsing.
- **Audio format selection**: Prefers `opus`/`webm`, then `m4a`/`aac`, ordered by bitrate.
- **Signature and `n`-parameter deciphering**: Extracts decipher and `n`-transform functions from player `base.js`, evaluates them via the pluggable `JsEvaluator` trait (with a built-in pure-Rust JS subset evaluator), and caches extracted functions per player version.
- **Chunked Range download**: Chunked HTTP Range requests with resume and retry policy.
- **Audio decode, trim, and resample**: Decodes WAV/MP3/OGG/Vorbis, trims `[start, end]`, mixes down to mono, resamples to 24 kHz, and writes 16-bit PCM WAV.

## CLI Usage

```sh
mediagrab "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=15" --end 25 -o clip.wav
mediagrab "https://example.com/sample.wav" --start 1.5 --end 5.0 -o clip.wav
mediagrab "https://youtu.be/dQw4w9WgXcQ" --info
```

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.
Ported in part from yt-dlp's YouTube audio extraction logic (yt-dlp is Unlicense).
