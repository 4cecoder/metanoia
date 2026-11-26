# Real-world use cases (acceptance gate)

"Finished" means every use case below passes **headed, end to end**, via `cargo mh ui usecase_<id>` on macOS. Android cases run via `mh app --target android` once the APK exists. Each case has a scenario in `rust/scenarios/usecase_*.json`, plus timing budgets.

| # | Use case | Steps (user's view) | Must hold |
|---|---|---|---|
| U1 | **Morning reading** | Open app → it resumes where I left off → read John 3 → next chapter → close | Resume ≤ 300 ms cold start; chapter switch ≤ 16 ms; position restored after restart |
| U2 | **Find a verse I half-remember** | ⌘K → "living water" → pick John 4:10 → it opens with the verse selected | FTS results ≤ 50 ms; correct hits (John 4:10-11, 7:38); Esc returns |
| U3 | **Mark it up** | Select John 3:16 → Highlight gold → add note "for Sunday" → bookmark → quit → reopen | Highlight, note and bookmark persist; visible in Notes + Library tabs; no personal data leaves user.db |
| U4 | **Word study** | Select John 3:16 → Study → tap "ἠγάπησεν" → lexicon entry (G25) → cross refs | Interlinear row shown; Strong's joins lexicon; Hebrew RTL renders for an OT verse (Gen 1:1, H7225) |
| U5 | **Listen to a chapter** | Reader → Play narration (default voice) → words/verses follow along → pause/resume → stop | First audio ≤ 1.5 s; no gaps between verses; RTF ≤ 0.5 on M-series; follows the current verse |
| U6 | **Narrate in a cloned voice** | Voice tab → choose "jordan" (or record/import a 10–20 s clip + transcript) → play Psalm 23 | Speaker similarity ≥ C++ − 0.02; transcript WER ≤ 5%; works offline |
| U7 | **Septuagint comparison** | Switch version NKJV ↔ LXXE on Genesis 1 / Psalm 23 | Version switch ≤ 16 ms; verse alignment correct; LXX numbering differences handled |
| U8 | **Track my reading** | Read for a few minutes across chapters → Stats tab | Chapters-read and streaks update (30 s rule); no CPU when idle |
| U9 | **Make it mine** | Settings → Day theme, larger scripture font, reduce motion, glass Static | Applies instantly; persists; reduce motion stops all animation |
| U10 | **Phone continuity** (Android) | Install over adb → same features U1–U5 on Pixel → inspect from Mac via `mh android attach` | Notes migrate from the old app's bible.db; OBB packs resolve; crash reports readable from the Mac |
| U11 | **Survive abuse** (adversarial) | `mh qa`: rapid nav, giant/empty/unicode searches, resize storms, kill -9 mid-write, corrupt settings | No panic; state valid; user.db intact (WAL); crash file written on forced panic |

Status for each case lives in `rust/migration/parity.toml` (ids `usecase.U1`…`usecase.U11`) and shows in `cargo mh status`.
