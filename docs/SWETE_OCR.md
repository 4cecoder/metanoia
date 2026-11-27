# Swete LXX: our own OCR + proofread CC0 transcription

Status: **prototype** (2026-11-26). Tracked as `CONTENT.swete-ocr` (decision recorded in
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
- Implement margin-strip re-OCR and running-head anchoring (section 4), then re-measure Genesis 1-3.
- Sidecar word boxes per verse for the review tool.
- Fixture note: `rust/tools/metanoia-content/tests/fixtures/swete/ps22_p257_tiny.tsv` is a trimmed tesseract TSV of one page we
  generated ourselves from the PD scan (no third-party text).
