# Swete LXX: our own OCR + proofread CC0 transcription

Status: **full draft run in progress** (2026-11-26; prototype results in section 4, margin-strip fix and full-run tooling in sections 8-11). Tracked as `CONTENT.swete-ocr` (decision recorded in
`docs/RUST_MIGRATION.md`, "Decisions"). Sources and licence reasoning: `docs/CONTENT_SOURCES.md` section 1.

Goal: a clean, CC0 transcription of H. B. Swete, *The Old Testament in Greek according to the Septuagint*
(Cambridge, 3 vols, 1887-1894, later editions to 1930; public domain), produced **only from public-domain scans plus
our own tools**, shipped as corpus-v2 witness `grc-swete`
(attribution: "Transcribed by Metanoia from Swete (PD scans: archive.org/<id>)").

## Provenance rule (read first)

- The transcription text comes from the scans and our OCR/post-processing code. Nothing is copied from GPL or unclear
  digital editions (eliranwong, grclxx, CCAT, Perseus).
- eBible `grclxx` (and eBible Brenton) are used **only as a private QA reference in the scratchpad** to *measure* error
  rates and verse-structure agreement. They are never committed, never shipped, never read by the OCR pipeline, and
  never used to auto-correct our text. `swete-ocr-post --qa-*` flags exist for measurement only; they write numbers and
  mismatch lists (`qa.json`), not reference text. Humans proofread against the page image, not against a digital text.
- grclxx is a different recension and orthography (Rahlfs-like, capitalised nomina sacra, different accents), so QA error
  rates are an **upper bound** on our real character error rate.

## 1. Scans (archive.org)

All three are University of Toronto scans (images 2034x3372 px, `_jp2.zip` and `.pdf` present, `_djvu.txt` present).
Metadata date field reads "1896-1905" (printing range of the 2nd-4th editions); the exact printing per volume must be
confirmed from each title page before shipping (open item).

| Vol | Contents | Identifier | Scan pages | URL |
| --- | --- | --- | --- | --- |
| I | Genesis - IV Kings | `oldtestamentingr01swetuoft` | 868 | https://archive.org/details/oldtestamentingr01swetuoft |
| II | I Chronicles onward incl. Psalms (leaves ~230-330); confirm range from its contents page | `oldtestamentingr02swetuoft` | 904 | https://archive.org/details/oldtestamentingr02swetuoft |
| III | Hosea onward (confirm range from its contents page) | `theoldtestamenti03swetuoft` | 936 | https://archive.org/details/theoldtestamenti03swetuoft |

Download one page without fetching the 400+ MB zip (archive.org extracts server-side):

```sh
id=oldtestamentingr01swetuoft; n=0033
curl -sL "https://archive.org/download/$id/${id}_jp2.zip/${id}_jp2%2F${id}_$n.jp2" -o p.jp2
sips -s format png p.jp2 --out p.png        # macOS; jp2 is not decoded by this ImageMagick build
```

Page index = archive leaf number. Prototype pages: Genesis 1-3 = vol I leaves 33-37; Psalm 22 (LXX) = vol II leaves 256-257.

Alternates (cross-check / second-engine-on-second-scan for double entry):

| Identifier | Notes |
| --- | --- |
| `oldtestamenting00dgoog` (vol 2, 1925), `oldtestamenting00presgoog` (vol 3, 1930) | Google scans of the later printings |
| `oldtestamenting03swet` (vol 3), `oldtestamenting02swet` (vol 2, 1907), `oldtestamenting01swet` | other volume scans |
| `oldtestamentingr01swet` (vol 1, 1887), `oldtestamentingr02swet` (vol 2, 1891), `oldtestamentingr02swet_0` | earliest printings |
| `cu31924012092437` (vol 2, 1895) | Cornell scan |
| `IntroductionToTheOTInGreek` | Swete's Introduction (provenance of each book's base MS) |

Licence check per volume: published 1887-1930, authors died long ago, so PD in the US and EU; scans are faithful
reproductions of PD pages (no new copyright). Record the title-page date for each volume we ship.

## 2. Tooling and setup

- tesseract 5 (`/opt/homebrew/bin/tesseract`), ImageMagick `magick`, `sips` (macOS jp2 decode). No Python anywhere in the
  shipped pipeline (Python was used only for ad-hoc scratch edits while prototyping).
- Traineddata in a scratch dir, system tessdata untouched:

```sh
T=/private/tmp/claude-502/-Users-fource-bytecats/39f0cda7-963f-43eb-a7b2-6e73048b076a/scratchpad/tessdata
mkdir -p $T && cp -R /opt/homebrew/share/tessdata/configs $T/      # needed for the tsv/hocr output configs
for l in grc ell; do curl -sL -o $T/$l.traineddata https://github.com/tesseract-ocr/tessdata_best/raw/main/$l.traineddata; done
export TESSDATA_PREFIX=$T
```

- Preprocess (grayscale, normalise contrast; deskew is optional and slow, the scans are straight):
  `magick page.png -colorspace Gray -normalize -level 20%,80% pre.png`.
- OCR: `tesseract pre.png out -l grc --psm 4 tsv hocr txt` (about 40 s per page under load, 7 s CPU). Keep the TSV/hOCR:
  they carry the word boxes and confidences that everything downstream uses.
- Post-process (Rust, `rust/tools/metanoia-content/src/swete.rs`):

```sh
cargo run -p metanoia-content -- swete-ocr-post ocr/*_0033_grc.tsv ocr/*_0034_grc.tsv ... \
  --work Genesis --scan-id oldtestamentingr01swetuoft --start 1:1 \
  --out-dir out-gen --db out-gen/corpus.db            # --db is optional
# QA only (private reference, scratch only):
  --qa-ref-usfm grclxx/02-GEN.usfm --qa-brenton-usfm brenton/02-GEN.usfm --qa-chapters 1,2,3
```

Outputs per run:

| File | Content |
| --- | --- |
| `verses.jsonl` | one row per verse: work, chapter, verse, native_ref, text, status, mean_conf, pages, flags, partial |
| `apparatus.jsonl` | critical-apparatus lines, **raw and separate** (page, text, mean_conf): variant data, never mixed into text |
| `lowconf.tsv` | proofreading word list (chapter, verse, page, conf, text, reasons) |
| `corpus.db` (optional) | corpus-v2 tables: witness `grc-swete`, `ships = 0`, license `CC0-1.0`, plus `swete_proof` (status per unit) |
| `qa.json` (optional) | CER and verse-structure numbers |

## 3. What the post-processor does

1. **Parse** tesseract TSV or hOCR into words with boxes and confidences.
2. **Layout** per page: running head (`I 15`, first verse starting on a verso, last on a recto; used as a cross-check),
   footer (page number, signature mark), noise lines (accent specks tesseract reports as lines are dropped by a
   "wordiness" test), duplicate lines (tesseract sometimes emits a line twice) and **apparatus split** (first
   vertical gap wider than 1.3x line pitch in the lower page, ignoring gaps left by a psalm-number heading). Margin
   numerals, roman chapter numerals and manuscript sigla (A, B, D, E, section marks) are peeled off the margin
   columns (left on recto pages, right on verso pages); numerals that tesseract reported as separate lines are salvaged
   and re-attached to the nearest text line.
3. **Verse segmentation** from margin numerals plus inline superscript markers (which OCR reads as digits, junk, or a
   letter fused onto the first word, e.g. "ὁκαὶ"). A margin numeral 1 deep in a chapter means a chapter start when the
   roman numeral was missed; a Greek-numeral heading (`ΚΒ'`) starts a psalm and puts the unnumbered title in verse 0.
   Every inference leaves a flag in the row (`boundary-inferred-junk`, `boundary-forced`, `verse-gap`,
   `verse-inferred`, `chapter-inferred`, `marker-stripped`, ...).
4. **Hyphenation joins** across lines and pages (`Γενη-` + `θήτω` -> `Γενηθήτω`).
5. **Word cleaning**: NFC, quote junk removed, apostrophes unified to U+2019, Latin look-alikes (`o v x a e i u p k y`,
   capitals) mapped to Greek by script context, medial/final sigma repaired.
6. **Polytonic validation**: more than one accent/breathing/diaeresis on a letter, marks on letters that cannot carry
   them (accent on a consonant, iota subscript on epsilon), leftover Latin letters, stray digits/symbols, sigma in the
   wrong position. Each hit goes on the low-confidence list with its reason.
7. **Status**: rows with no flag and no low-confidence word get `auto-checked`, all others `ocr`. Nothing is `proofread`
   or `verified` until a human sets it; the witness stays `ships = 0` (draft).
8. **Margin geometry and strip re-OCR** (added 2026-11-26, section 8): margin columns are detected per page from word
   boxes, numerals are re-read from cropped strips, old-style numerals (`ιο` = 10) are normalised.
9. **Structural prior** (section 8): Brenton verse counts per chapter, counts only, place chapter boundaries and reject
   implausible numerals. Lacuna brackets and editorial signs become per-word token flags.

## 4. Prototype results (private QA, scratchpad only)

OCR engine: tesseract 5, `tessdata_best`, `--psm 4`, one pass per page. Reference: eBible grclxx (different recension).

**Psalm 22 (vol II leaves 256-257, one verso, one recto)**

| Measure | grc | grc+ell |
| --- | --- | --- |
| Verses found in ch. 22 / Brenton | 6 / 6 (equal) | 6 / 6 |
| Verse identity agreement (best-matching reference verse has the same number) | 100% | not measured |
| CER, per-verse best match, letters only (accents/case/punctuation folded) | **7.3%** | 23.7% |
| CER, per-verse best match, strict (accents, breathings, punctuation) | **11.5%** | 29.0% |
| CER, aligned by verse number, folded | 6.2% | 18.5% |
| CER, aligned by verse number, strict | 9.4% | 22.1% |

`grc` alone is clearly better than `grc+ell` on this typeface; do not mix `ell`.

"Before post-processing" baseline: raw tesseract text of the whole page (header, margin junk, noise lines, apparatus,
footer) against the same chapter is 467% of the reference length, and the body zone alone 243%, i.e. the raw output is
unusable as text because of the noise lines and the apparatus; the cleaned, separated verses are at 6-9%. The word-level
cleanups (look-alikes, sigma, junk) move CER by well under one point; the big win is layout separation.

**Genesis 1-3 (vol I leaves 33-37): partial, honest failure analysis**

| Measure | Result |
| --- | --- |
| Verses found | ch. 1: 27 of 31, ch. 2: 31 (25 true: runs on), ch. 3: 0 of 24 |
| Verse identity agreement | 57% |
| CER per-verse best match, folded | 39% |

Reasons: (a) Swete's Genesis 1-3 is the hardest text in the work: it prints Codex Alexandrinus with editorial brackets
for lacunae (`[τοῖ]ς`), many sigla, and tiny stacked margin numerals; (b) tesseract drops or garbles those small
numerals ("II" of chapter 2 was not read at all, "16" came out as "τ6"), so verse starts are inferred and drift;
(c) the running head is read in a garbled form on some pages, so it cannot always re-anchor the count. The OCR text
itself is good where read (conf 90-97 on most words). Fixes to build before the real run:

1. Re-OCR margin strips separately (crop the left/right 13% columns, `--psm 6`, digits whitelist `0123456789IVXL`),
   which should recover most numerals. 2. Use the running head to re-anchor (chapter, verse) at page boundaries and
   force agreement. 3. Optional: cross-check verse counts per chapter with a Brenton-shaped skeleton (counts only).
4. Treat lacuna brackets as data: keep them in text, flag the verse `lacuna`.

Expected quality for typical books (Psalms-like pages, no lacunae): about 90% of verses segmented correctly on the first
pass, at most 1 in 11 words on the low-confidence list.

Verse structure vs Brenton (counts only): Psalm 22: 6 = 6. Genesis: mismatches listed above (ch1 missing 1, 2, 11, 14;
ch2 over-run past verse 25; ch3 not reached because the chapter 3 start was not detected). Counts equal Brenton is a
required automated gate before a book can leave `ocr`.

## 5. Proofreading workflow (design)

Per-verse status, stored in `swete_proof.status` and echoed in `verses.jsonl`:

`ocr` -> `auto-checked` -> `proofread` -> `verified`

- **ocr**: raw pipeline output with any flag; **auto-checked**: no flag, no word under the confidence threshold, verse
  count per chapter equals Brenton's; **proofread**: a human compared text against the page image and fixed it;
  **verified**: second independent pass (below) agrees.
- A book ships only when every verse is `proofread` or better and the witness `ships` flag is set by hand
  (`corpus::license_ships` already accepts `CC0`).

Review tool (later, desktop dev tool in egui, not shipped to users): page image on the left with the verse's word boxes
highlighted (boxes come from the TSV; keep them in a sidecar), editable text on the right, flagged words highlighted
and jumped between with the keyboard; accent/breathing palette; apparatus lines for the page shown below; status buttons
per verse. Until then: `lowconf.tsv` plus page image in any image viewer is enough for a human.

Double entry options (pick per book by risk):

1. **Second engine**: run a second OCR (tesseract with a different model such as `grc` fast or a retrained model, or an
   independent engine) and diff; only disagreements need a human. Cheapest, catches random errors only.
2. **Second scan**: OCR the same pages from another printing (`oldtestamenting00dgoog`/`...presgoog` for vols II/III)
   and diff after normalisation; catches scan-specific damage and, via print differences, real textual corrections.
3. **Second proofreader** on a 10-20% random sample plus all flagged verses; estimate residual error from the sample.

Release gate per book: per-chapter verse counts equal Brenton's, zero validator hits, 100% verses `proofread`, sampled
second-pass error rate under 1 per 5,000 words.

## 6. Effort estimate

- Pages: about 2,700 scan leaves in total (868 + 904 + 936), roughly 2,450 pages of Greek text after front matter
  and introductions. Swete's OT is roughly 600,000 words.
- OCR compute: about 40 s per page under load (7 s CPU), under 30 hours one-off, parallelisable (the work is idle-box
  friendly; run on beasty via `brun`).
- Expected raw character error rate on typical (non-lacuna) pages: 3-6% (prototype upper bound 7-9% against a different
  recension); on lacuna/sigla-heavy books (Genesis, parts of Judges and Kings) 10%+.
- Words needing review: low-confidence/validator list was about 9% of words on Psalm pages (28 of about 300 words per two
  pages), higher on Genesis: plan 60-90k flagged words overall, plus every verse gets one full human read against the image.
- Human time: full read at about 6 min per page (about 250 hours) + flagged-word fixing (about 60 hours) + second pass
  on a sample (about 40 hours): **roughly 350 hours**, about two person-months, spread over the books. Margin-numeral
  re-OCR and head-anchoring (section 4) should cut verse-structure repair time by more than half.
- Order: Psalms first (clean pages, highest use), then Pentateuch/histories (bracket-heavy ones last), prophets, poetic
  books, deuterocanon. Check the book-to-volume table against each volume's contents page before committing
  (open item from `CONTENT_SOURCES.md`).

## 7. Open items

- Confirm printing/edition per volume from title pages and record in the witness `edition` field.
- ~~Implement margin-strip re-OCR~~ (done, section 8). Running-head anchoring is still only a cross-check
  (`head_mismatches`); using it to re-anchor chapter/verse at page boundaries is open.
- Genesis 2-3: Swete's versification differs from Brenton's (section 8); a Swete-to-canonical verse map is needed.
- Double texts (Judges A/B, Daniel OG/Theodotion, Tobit BA/S, Joshua, Judith): the second text is kept raw in
  `apparatus.jsonl`; segment it into `sub` units (section 10).
- Sidecar word boxes per verse for the review tool.
- Fixture note: `rust/tools/metanoia-content/tests/fixtures/swete/ps22_p257_tiny.tsv` is a trimmed tesseract TSV of one page we
  generated ourselves from the PD scan (no third-party text).

## 8. Segmentation fix (margin columns, strip re-OCR, structural prior)

Code: `swete.rs` (`page_geometry`, `classify_margin`, decoder), `swete_margin.rs` (strip pass), tests in
`tests/swete_segmentation.rs` with trimmed fixtures of our own OCR (`tests/fixtures/swete/gen_p33_tiny*.tsv`).

What changed:

1. **Margin columns from word-box geometry.** `page_geometry` takes the 10th percentile of line-start x and the 90th
   percentile of line-end x over wordy lines in the upper 62% of the page (the apparatus below runs full width and
   skews the edges; verse pages are ragged, so a mode does not work). Words outside that column are margin material
   (replaces the fixed 0.13 / 0.90 fractions).
2. **Strip re-OCR** (`swete-margin-ocr`). For every body line a strip is cut on each side (height 0.6 line pitch, 9% of
   the page width, upscaled 3x, white border) with one `magick` call per page, then read with one tesseract call per
   page over the image list (`grc --psm 7`, about 3 s per page). Readings go to `<stem>_margin.tsv` and are merged
   by `post_process`. Tried and rejected: `--psm 8` and digit-whitelist passes added as extra readings (they add spurious
   numerals: Genesis 1-3 identity fell from 84% to 68%); `psm 6/11` on a whole column strip (misses half of the numerals).
   The option is kept (`--extra-digits`, `--digits`) for experiments.
3. **Old-style numerals.** Swete prints 1 as a small `ι`/`I` and 0 as `o` for 10-19: `ιο` = 10, `ιι` = 11, `τ6` = 16 (tau
   misread), a lone `ο` is an unreadable digit. Roman capitals stay chapter numerals; a roman token that is not the next
   chapter (or is far from the chapter end, when a prior exists) is read as verse digits (`II` = 11).
4. **Stacked numerals.** A single-digit group stacked beside a wide line (`1` over `2`) is merged into the line instead
   of replacing it (this alone restored the missing first line of Genesis).
5. **Structural prior.** `--structure-usfm` (Brenton USFM) is read for verses-per-chapter counts only. A numeral 1 opens
   a chapter only when the chapter has reached its length (one verse early tolerated), a lost verse 1 is inferred when
   2-3 follow the chapter end, numerals beyond the length are rejected, and a leading digit lost to a bracket (`15` read
   as `5`) is repaired against the sequence. Without a prior the old rule (a `1` after verse 3) applies.
6. **Token flags.** `lacuna-open/-inside/-close` for bracketed text and `editorial` for `§ † ¶`; the verse gets the flags
   `lacuna` / `editorial-mark`. Stored in `verses.jsonl` (`token_flags`).

Results (private QA against grclxx and Brenton, scratch only; Genesis = vol I leaves 33-37, Psalm 22 = vol II leaves 256-257):

| Measure | Before | After |
| --- | --- | --- |
| Gen 1: verses found / Brenton | 27 / 31 | **31 / 31** |
| Gen 2: verses found / Brenton | 31 / 25 (ran on) | 24 / 25 (missing 2:18) |
| Gen 3: verses found / Brenton | 0 / 24 | 21 / 24 (missing 3:1, 3:19, 3:24) |
| Verse identity agreement (Gen 1-3) | 57% | **84%** (target 95% **not reached**) |
| CER per-verse best match, folded (Gen 1-3) | 39% | **16.6%** |
| Psalm 22 verses / identity / CER folded | 6 / 100% / 7.3% | 6 / 100% / **7.1%** (no regression) |

Why 95% was not reached, and a finding about the prior: **Swete's Genesis versification is not Brenton's.** On leaf 35 the
margin reads `II 1` beside `λίαν. καὶ ἐγένετο ἑσπέρα...` (Brenton's 1:31b) and `2` beside `Καὶ συνετελέσθησαν` (Brenton's
2:1); on leaf 36 chapter III starts at `καὶ ἦσαν οἱ δύο γυμνοί` (Brenton's 2:25) printed with a superscript 1. So per-chapter
counts and the identity metric against Brenton are systematically off in Gen 2-3 even for a perfect transcription; the
prior is soft for that reason (it never forces a count) and a Swete-to-canonical verse map is an open item. The remaining
losses are (a) verses whose margin numeral the strip pass cannot read (2:18, 3:19; the old-style `ιο`/`ιι` forms read
well, stacked pairs such as `13` over `14` do not), and (b) a chapter start whose roman numeral is lost (3:1).

## 9. Full run (all three volumes)

Commands (all in `metanoia-content`; scratch layout `raw/ pre/ ocr/` under one work dir):

```sh
export TESSDATA_PREFIX=.../tessdata
metanoia-content swete-ocr-run   --vol 1 --work-dir W --tessdata T --jobs 6 --delay-ms 1500 --log W/run.log   # also --vol 2, 3
metanoia-content swete-margin-ocr --vol 1 --work-dir W --tessdata T --jobs 6                                  # margin strips
metanoia-content swete-assemble  --work-dir W --out-dir W/asm --brenton-dir BRENTON --ref-dir GRCLXX          # books, db, report
```

- `swete-ocr-run`: per leaf, `curl` of the single `.jp2` out of the archive.org zip (server-side extraction, one request
  per leaf, a global minimum spacing of `--delay-ms` between request starts across all workers, 4 retries with growing
  backoff, a descriptive User-Agent), `sips` to PNG, `magick` (gray, normalise, level), `tesseract grc --psm 4 tsv` with one
  OpenMP thread per process. Up to `--jobs` leaves in flight. **Resumable**: a leaf whose `ocr/<stem>_grc.tsv` exists is
  skipped, files are written atomically (`.part`, `.tmp` then rename). The raw jp2/png are deleted after preprocessing;
  `pre/<stem>.png` (about 1.2 MB each, about 3.3 GB for all leaves) is kept because the margin pass and the proof crops need it.
- Progress is appended to `run.log` (one line per leaf with seconds, counters and an ETA).
- `swete-assemble` reads every leaf, reads the running head (Greek book name, fuzzy match against `swete_books::BOOKS`),
  assigns leaves to books, runs the post-processor per book with the Brenton counts as prior, writes
  `books/<canon>/{verses,apparatus,lowconf}.jsonl|tsv`, the combined `grc-swete.db` and `report.json` / `report.md`.
- Private references (grclxx) are used only inside `swete-assemble --ref-dir` to compute CER and identity; nothing from
  them is written to any output.

## 10. Book mapping and double texts (decisions)

- **Book boundaries** come from running heads, not from page numbers: Greek capitals such as `ΓΕΝΕΣΙΣ`, `ΕΞΟΔΟΣ`,
  `ΒΑΣΙΛΕΙΩΝ Γ`; OCR forms such as `ΤΈΝΕΣΙΣ` and `ΛΔΛΕΥΕΙΤΙΚΟΝ` match within an edit distance of a quarter of the name.
  A title page has no running head; it is claimed when a large-print line (>= 1.4x the median word height) matches
  strongly, or as the headless leaf before a book's first head. A new book must be confirmed by a following leaf, and a
  span with fewer than 2 head hits and fewer than 3 leaves is folded back into the surrounding book.
- **Canon ids**: Swete's Kingdoms A-D are `1Samuel`, `2Samuel`, `1Kings`, `2Kings`; Chronicles `1/2Chronicles`; Esdras A is
  `1Esdras`; **Esdras B is split at chapter 10/11 into `Ezra` and `Nehemiah`** (Nehemiah chapters renumbered 1-13); Odes
  (`ΩΔΑΙ`) is the existing canon id `Odes` (Anagignoskomena section, directly after the Psalms where Swete prints it);
  Psalms of Solomon is `PsalmsofSolomon` (not in `ORTHODOX_ORDER`, section "Other writings" until the canon table gets it);
  Susanna, Bel, Baruch, Letter of Jeremiah, 1-4 Maccabees, Wisdom, Sirach, Judith, Tobit are the existing Anagignoskomena ids.
  Psalm 151 and the Prayer of Manasseh are not separate headed books in Swete and stay inside Psalms / Odes.
- **Double texts** (Swete prints two recensions on the same pages: Judges A and B, Joshua, Tobit BA and S, Judith, Daniel
  OG and Theodotion, Susanna and Bel in both): the **upper/primary text is the base witness text (`units.sub = ''`)**, the
  second text is **kept raw in `apparatus.jsonl`** (the apparatus splitter puts the lower block there) and the book row
  in the report is marked `double text`. Reason: canonical alignment only joins `sub = ''` units
  (`corpus/mod.rs`), the lower text has its own verse numbering and sigla, and merging it would silently mix recensions.
  Next step: run the post-processor a second time over the lower block per page and store the result as `sub = 'B'` (Judges),
  `'S'` (Tobit), `'Th'` (Daniel) units of the same witness `grc-swete`, flagged `recension` in `swete_proof.flags`.
- `works.grp` comes from `order_key`, so works in the Orthodox order land in their section and unknown ones in "Other writings".

## 11. Proofreading tooling (no model calls)

Code: `swete_proof.rs`, tests in `tests/swete_proof.rs`.

`swete-proof-queue --books-dir W/asm/books --pre-dir W/pre --out-dir Q [--only Genesis,Psalms] [--max-conf 85] [--limit N]`
writes `Q/queue.jsonl` (lowest confidence first; validator hits are always included) and `Q/crops/*.png`. One record per
flagged word:

```json
{"id":"Genesis/1:1/1","work":"Genesis","chapter":1,"verse":1,"word_index":1,"page_id":"oldtestamentingr01swetuoft_0033",
 "bbox":[434,940,152,37],"line_crop":"Q/crops/..._940_434_1.png","bbox_in_crop":[434,28,152,37],
 "ocr_text":"ΑΡΧΗ","confidence":90.0,"reasons":["conf<85"],"verse_text":"ΕΝ ΑΡΧΗ ἐποίησεν ..."}
```

The crop is a full-width strip of the page (word box plus 28 px above and below), cut with one `magick` call per page; a
vision model or a human gets the crop, the box inside it, the OCR reading and the verse as context.

`swete-proof-apply --db grc-swete.db --corrections C.json [--dry-run]` applies a JSON array of corrections:

```json
[{"work":"Genesis","chapter":1,"verse":1,"action":"edit","word_index":1,"from":"ΑΡΧΗ","to":"ἀρχῇ","reviewer":"human:anna"},
 {"work":"Genesis","chapter":1,"verse":2,"action":"accept","reviewer":"model:vision-x"},
 {"work":"Genesis","chapter":1,"verse":1,"action":"verify","reviewer":"human:ben"}]
```

- Actions: `edit` (one word by `word_index` with an optional `from` guard against stale queues, or the whole verse
  with `text`), `accept` (read against the image, correct as it stands), `verify` (second independent human pass).
- `reviewer` is `human`, `human:<name>` or `model:<name>`; every applied step is appended to `proof_log` with reviewer,
  RFC 3339 timestamp, action, word index, before/after text and status before/after.
- Status rules: a model moves `ocr` to `auto-checked` at most and cannot touch text a human already proofread or verify;
  a human edit or accept moves to `proofread`; `verify` needs `proofread` and a **different** human; a human text edit of
  a verified verse drops it back to `proofread`.
- Each correction is independent: rejected ones (stale `from`, bad index, unknown verse, bad reviewer) are listed with
  a reason and the rest apply, in one transaction (`--dry-run` rolls it back).

## 12. Per-book results so far (vol I only, first full assembly, 2026-11-26)

Private QA against grclxx/Brenton; CER is an upper bound (different recension) and is **only meaningful where chapters
segment correctly**. Vol II and III OCR was still running; this table must be regenerated with
`swete-assemble` (`report.md`) when all volumes are done.

| Book | Vol | Leaves | Pages | Verses | vs Brenton | Chapters = Brenton | Words | Validator hits | Low-conf words | CER (private) | Identity | Notes |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Genesis | 1 | 33-135 | 103 | 1046 | 1531 | 4/50 | 33019 | 82 | 4257 | 99.8% | 29.2% |  |
| Exodus | 1 | 136-219 | 84 | 755 | 1163 | 3/40 | 24411 | 49 | 2511 | 103.0% | 20.8% |  |
| Leviticus | 1 | 220-282 | 63 | 486 | 859 | 2/27 | 18409 | 12 | 1787 | 108.9% | 22.1% |  |
| Numbers | 1 | 283-370 | 88 | 754 | 1288 | 0/36 | 24682 | 80 | 3434 | 106.8% | 18.8% |  |
| Deuteronomy | 1 | 371-451 | 81 | 581 | 958 | 1/34 | 22729 | 38 | 2571 | 108.7% | 23.9% |  |
| Joshua | 1 | 452-506 | 55 | 397 | 643 | 2/24 | 14702 | 29 | 1789 | 98.9% | 26.9% | double text: A text below the B text |
| Judges | 1 | 507-569 | 63 | 453 | 618 | 1/21 | 16175 | 42 | 2219 | 81.0% | 38.6% | double text: A and B texts |
| Ruth | 1 | 570-576 | 7 | 77 | 85 | 1/4 | 2068 | 0 | 229 | 23.3% | 76.3% |  |
| 1Samuel | 1 | 577-662 | 86 | 783 | 791 | 3/31 | 27278 | 75 | 3199 | 93.8% | 24.4% |  |
| Job | 1 | 663-690 | 28 | 249 | 1068 | 0/42 | 9618 | 14 | 964 | 179.5% | 15.7% |  |
| 1Samuel | 1 | 691-749 | 59 | 414 | 791 | 1/31 | 16795 | 40 | 2055 | 118.5% | 22.6% |  |
| Obadiah | 1 | 750-754 | 5 | 37 | 21 | 0/1 | 1297 | 1 | 148 | 137.1% | 36.4% |  |
| 1Samuel | 1 | 755-773 | 19 | 119 | 791 | 0/31 | 5495 | 19 | 929 | 121.6% | 21.3% |  |
| 2Kings | 1 | 774-838 | 65 | 515 | 719 | 1/25 | 19415 | 59 | 2714 | 98.8% | 21.6% |  |
| Exodus | 1 | 839-842 | 4 | 10 | 1163 | 0/40 | 1749 | 154 | 1193 | 656.2% | 22.2% |  |
| Leviticus | 1 | 843-845 | 3 | 12 | 859 | 0/27 | 1016 | 81 | 657 | 147.8% | 27.3% |  |
| Numbers | 1 | 846-856 | 11 | 32 | 1288 | 0/36 | 3374 | 244 | 2168 | 285.5% | 12.9% |  |
| 1Kings | 1 | 857-868 | 11 | 15 | 754 | 0/22 | 1311 | 91 | 792 | 253.7% | 21.4% |  |

Reading the table honestly:

- **Book mapping works for Genesis-Ruth** (leaf ranges match the running heads) but **fails for the Kingdoms and the end of
  vol I**: the letter after `ΒΑΣΙΛΕΙΩΝ` is not read reliably, so 1-4 Kingdoms split into spurious spans (1Samuel x3, Job,
  Obadiah, 2Kings) and the last leaves (839-868, back matter/indices) land in Exodus/Leviticus/Numbers/1Kings. Needs
  the letter read from a tighter crop, a monotone book-order constraint per volume, and an end-of-text cutoff.
- **Chapter segmentation does not yet hold over whole books**: only 0-4 chapters per book have the Brenton verse count, and
  CER near 100% means verses drift out of alignment after the first chapter errors. The Genesis 1-3 gains (section 8) were
  measured on five leaves; a lost chapter start propagates. Next steps: use the running-head chapter (roman, noisy) plus
  the head verse to re-anchor at every page, and resynchronise when the strip numerals disagree with the count.
- Ruth (7 leaves) is the one book that segments well (76% identity, 23% CER).
