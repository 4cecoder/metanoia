# mediagrab: scoped pure-Rust port of yt-dlp's YouTube audio path

A standalone library (`rust/libs/mediagrab`, no Metanoia dependencies, MIT OR Apache-2.0, ported from yt-dlp, which is Unlicense) plus a tiny CLI. Purpose: get **a short audio clip** from a YouTube URL or a direct media URL, for voice-cloning reference clips. Metanoia uses it through `adapters/metanoia-media`.

## In scope (only this)

1. **URL parsing → video id:** `youtube.com/watch?v=`, `youtu.be/`, `/shorts/`, `/embed/`, `m.` and `music.` hosts, `t=`/`start=` timestamps (→ default clip start).
2. **Player response:** the innertube `player` API request using the same client profiles and order yt-dlp uses for audio by default, with fallback between clients. Parse `streamingData.adaptiveFormats`, `playabilityStatus`, `videoDetails` (title, length, author).
3. **Audio format selection:** prefer opus/webm, then m4a/aac, by bitrate. Mirror yt-dlp's `bestaudio` ordering for these fields only.
4. **Signature and `n` handling:**
   - Fetch the player `base.js`.
   - Extract the signature-decipher and `n`-transform functions as yt-dlp does (its regexes and extraction logic for these two only).
   - Evaluate them with the **boa** JS engine (pure Rust).
   - Cache them per player version.
5. **Download:** chunked HTTP Range requests (yt-dlp chunk size behaviour, to avoid throttling), with resume and timeout/retry policy.
6. **Clip:** download just enough bytes for `[start, end]` when the container index allows (webm cues / mp4 sidx), else download fully and trim after decode. Output is 24 kHz mono PCM/WAV via symphonia (decode) and a resampler.
7. **Direct media URLs:** sniff content-type and extension (mp3, m4a, ogg/opus, flac, wav, webm audio) and go straight to download plus clip.
8. **Errors as types:** unavailable, private, age-restricted, live, geo-blocked, player-changed (extraction failed), network.

## Out of scope

Playlists and channels; login, cookies and age-restricted bypass; live streams; video tracks; subtitles; the other ~1,800 extractors; post-processors other than audio decode and trim; format conversion beyond WAV.

## TDD with yt-dlp as the oracle

The oracle is the real yt-dlp (pinned version), run **once, offline, in a scratch venv**. Its inputs and outputs are saved as fixtures; Python is never a runtime or CI dependency.

| Test area | Fixture | Expected (from yt-dlp) |
| --- | --- | --- |
| URL → id | table of 40+ URL forms | `YoutubeIE._match_id` results |
| Player response parsing | saved player JSON for 3–5 videos (short PD / CC-licensed clips) | format lists, chosen best-audio itag |
| Signature extraction | 3+ saved `base.js` player versions | yt-dlp's extracted function names and code ranges |
| Signature decipher | (player, s-input) pairs | yt-dlp's deciphered signature strings |
| `n` transform | (player, n-input) pairs | yt-dlp's transformed `n` values |
| Clip | a saved short audio file | sample count and duration for `[start, end]`; trim boundaries within 1 frame |
| Direct URL | local HTTP test server serving files | correct sniffing and decoding |

- An oracle script, `rust/libs/mediagrab/oracle/gen_fixtures.sh` (dev only), regenerates the fixtures with a pinned yt-dlp version recorded in `fixtures/manifest.json`.
- The **live smoke test**, `cargo mh media smoke`, runs the full path against 2–3 stable CC videos and reports which stage broke. It's not part of CI, and its purpose is early warning when YouTube changes.
- **Maintenance loop:** when smoke fails, regenerate the oracle fixtures with the latest yt-dlp, diff the extraction logic changes, port, and turn the tests green. The change is contained to `mediagrab`.
