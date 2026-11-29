# Content sources for the Septuagint-first pivot

Research for the "Content pivot: Septuagint-first" decision in `docs/RUST_MIGRATION.md`.
Scope: legally shippable digital sources, verified by fetch where stated. Nothing here
has been imported or executed. Scratch samples live under
`/private/tmp/claude-502/-Users-fource-bytecats/39f0cda7-963f-43eb-a7b2-6e73048b076a/scratchpad/sources/`
(`web-usfm/x/`, `brenton-usfm/x/`, `lxx-grclxx/x/`, `strongs-greek-dictionary.js`).

Verdict key: **ship** = public domain or CC0, no conditions. **attr** = ship with
attribution text in the pack. **sa-data** = CC-BY-SA data; ship only as a separate,
clearly labelled data file with its own license notice (share-alike applies to that
data). **no** = do not ship. **?** = license not established; treat as no until checked.

Confidence: **V** = verified by fetch or sample file in this session. **S** = secondhand
(search snippet only). **U** = UNVERIFIED, do not rely on it without checking.

---

## 1. Swete LXX (Greek OT base text)

No clean, verified, PD-licensed digital transcription was found. The print is PD; the
digital derivatives are not.

| Candidate | URL | Format | License | Verdict |
| --- | --- | --- | --- | --- |
| eliranwong/LXX-Swete-1930 | https://github.com/eliranwong/LXX-Swete-1930 | 4 CSV files (`00-Swete_versification.csv`, `01-…word_with_punctuations.csv`, `02-…word_without_punctuations.csv`, `03-…SBL_transliterations.csv`) | Repo GPL-3.0 (V, from repo page). Its README says the text was "supplied by Pasquale Amicarelli … previously compiled … as a bibleworks module" and cites archive.org Swete vols I–III as the public-domain source (V). Amicarelli's module license is unknown (U). | **?** (GPL on the repo does not cure an unknown upstream data license). Morphology: README mentions Tauber tagging as a goal, not confirmed in data (U). No Strong's (V from file list). |
| Perseus/CTS tlg0527 | https://cts.perseids.org/read/greekLit/tlg0527 | catalog; text not checked | Not established (U) | **?** Catalog lists Swete vols (Vol 1 Genesis–IV Kings, 1901; Vol 2 I Chronicles–Tobit, 1896) and a separate Hart Ecclesiasticus (S). Dates differ from the 1909–1930 edition named in the decision; reconcile before citing. |
| OpenGreekAndLatin First1KGreek | https://github.com/OpenGreekAndLatin/First1KGreek | CC-BY-SA-4.0 repo (V) | No Swete/LXX file found in the fetched page (U) | **no** for Swete (no evidence it holds Swete). |
| eBible `grclxx` (Orthodox Media Network, modern-Greek Septuagint) | https://eBible.org/Scriptures/grclxx_usfm.zip (1.7 MB, updated 2026-10-30) | USFM, 1 file per book, `\id`/`\h`/`\toc`/`\mt1`/`\c`/`\v` (V, sample `02-GENgrclxx.usfm`) | Page says "Public Domain" and also "℗ Orthodox Media Network"; publisher asks for attribution "as a minimum respect" (V). Not Swete; no edition named (V). Includes 2ES, 3MA, 1ES, S3Y, DAG (V). | **?** Two conflicting claims; do not ship without written clearance. It is not the Swete text, so it cannot be the base. |

**Recommended route (tier B):** build our own Swete transcription from the PD archive.org
scans of Swete vols I–III (1909–1930 edition; confirm the exact volume printing per book)
via OCR plus proofreading. The output is then our own derivative of a PD text, and we
hold its license. Estimate: large cleanup effort, but it is the only route with a clean
chain. Verify the scan's PD status (per volume and printing date) before starting.

**Morphology / Strong's on Swete:** none found that is PD/CC. Lemma/morphology would have to
come from our own tagging (or a PD tagging we can align to, which we have not found).

**Swete's Introduction to the OT in Greek (1900, PD)** is the citable reference for
book-by-book provenance (see section 10). It is on archive.org (V, URL
`https://archive.org/download/IntroductionToTheOTInGreek/IntroductionToTheOTInGreek.pdf`).

---

## 2. Byzantine Robinson-Pierpont (NT Greek, parsing + Strong's)

- Repo: https://github.com/byztxt/byzantine-majority-text (V, README and LICENSE fetched)
- License (V): "THIS REPOSITORY, INCLUDING CODE AND TEXTUAL CONTENTS, IS IN THE PUBLIC
  DOMAIN." followed by the Creative Commons Legal Code (CC0). **Verdict: ship.**
- Format (V from README): Beta-code source files produced by Robinson, plus generated
  Unicode CSV and TEI-XML. Current text: `rp2018-2023` (2018 edition plus 2023
  adjustments; parsing tags corrected 2026). Edition folders: `editions/rp2018-2023/`
  (CSV and TEI), `editions/rp2018/`, `editions/rp2005/`, `editions/rp2005-2019/`.
- Parsing and Strong's: the README says the repo has morphological parsing tags and
  Strong's numbers (V); the per-field layout of the CSV/TEI was **not** inspected (U). Check
  one `editions/rp2018-2023/` CSV row before the importer is written.
- Recommended: RP2018 (`rp2018-2023`), per the README's own recommendation over RP2005.
- Coverage: NT, all 27 books (U; standard for RP, confirm by row count per book).
- Versification: NT standard (Greek NT verse numbering; no LXX issues).
- Textual basis: the RP Greek is a Byzantine-priority text with variants. The printed PDFs
  are in the repo (`data/raw/print/…`), and their publisher URLs/hashes are in
  `data/provenance/pdfs.toml` (V).

---

## 3. WEB (World English Bible), USFM

- URL (V): `https://eBible.org/Scriptures/eng-web_usfm.zip` (3.1 MB; updated 2026-11-24)
  - Also listed: `eng-web_html.zip`, `eng-web_usfx.zip`, `eng-web_xetex.zip`, Sword module.
- License (V, eBible copyright page `copr.htm`): "The World English Bible is in the Public
  Domain." "World English Bible" is a trademark of eBible.org; changed text must not be
  called WEB. **Verdict: ship.** Note the trademark restriction in the pack credits; do not
  call a modified text "WEB".
- Variant: the eBible listing names "World English Bible Classic" in the `copr.htm` title
  (V). The USFM header uses "World English Bible (WEB)". Confirm which edition the
  `\id`/`\h` header identifies for the zip we ship.
- Files (V): 87 files, one per book, e.g. `03-EXOeng-web.usfm`, `40-MATeng-web.usfm`,
  `96-REVeng-web.usfm`, plus `00-FRTeng-web.usfm` front matter. Apocrypha files present
  (`40-MAL`, `41-TOB`, `42-JDT`, `43-ESG`, listed in the zip) (V for names; content U).
- Markers in the zip (V, frequency count): `\id \ide \h \toc1-3 \mt1-3 \c \p \q1 \q2 \v \w
  \+w \+wh \wj \f \ft \fr \fqa \x \xo \xt \b \d \ili \k \li1 \qs \sp \fl \bk \ip \m \pi1`.
  Word-level Strong's appear as `\w Now|strong="H3478"\w*` (V, `03-EXOeng-web.usfm`).
- Importer check (read against `rust/tools/metanoia-content/src/usfm.rs`, **not executed**):
  - `strip_inline` covers `\f…\f*`, `\x…\x*`, `\w word|attrs\w*`, `\+w`, `\+wh`, and drops
    other character markers while keeping `\c` and `\v`. This handles the WEB set above.
  - `parse_usfm` drops text before the first `\c` (so `\id \h \toc \mt` headers are
    dropped) and treats `\p`, `\q1`, `\q2`, `\b` lines as paragraph continuations.
  - Risk: WEB Strong's are Hebrew (`H`) in the OT (V). NT Strong's (`G`) could not be
    confirmed in the NT files (the glob returned nothing for `4*.usfm`; U). Do not claim
    NT Strong's from WEB until checked.
  - Risk: `\+w` nested inside `\w` is handled by the regex, but this was not tested on a
    real file. Run the importer on one book (Exodus) before wiring it in.

---

## 4. Brenton LXX (English OT, incl. deuterocanon)

- URL (V): `https://ebible.org/Scriptures/eng-Brenton_usfm.zip` (1.4 MB, updated 2026-11-04).
  HTML (`eng-Brenton_html.zip`) is the current import path; USFM is the cleaner route.
- License (V): "Translation of the Greek Septuagint into English by Sir Lancelot Charles
  Lee Brenton. Published in 1851, and now in the Public Domain." (eBible page and copyright
  page). **Verdict: ship.** Note: the eBible page is labelled "2026-11-04 c" (V); the "c"
  is unexplained (U).
- Files (V, 66 books, `NN-XXXeng-Brenton.usfm`): OT books in LXX order, plus deuterocanon:
  `41-TOB` Tobit, `42-JDT` Judith, `43-ESG` Esther (Greek), `45-WIS` Wisdom, `46-SIR`
  Sirach, `47-BAR` Baruch, `48-LJE` Epistle of Jeremiah, `50-SUS` Susanna, `51-BEL` Bel,
  `52-1MA`, `53-2MA`, `54-1ES`, `55-MAN` Prayer of Manasseh, `57-3MA`, `59-4MA`, `66-DAG`
  Daniel (Greek). Front matter `XXA` (Jeremiah order table), `XXB` (1844 preface), `XXC`
  (errata), `97-BAK` appendix, `98-OTH` apocrypha header.
- Gaps (V by file list): no Psalms of Solomon, no Odes, no Ascension, no 4 Ezra file (no
  `2ES`), no Psalm 151 as a separate file (may sit inside `20-PSA`: U).
- Markers (V): `\id \h \toc1-3 \mt1 \c \p \v \add \sc \ft \fqa \fr \f \x \xo \xt \im \ip \ib
  \it \vp \d \sc`. `\add` marks translator additions (italics in print); the importer keeps
  the text and drops the marker, which is right for English reading (U on whether we want to
  keep the `\add` distinction).
- Versification: LXX (Vaticanus-based) numbering, per the decision doc; book keys use the
  Brenton file codes. Jeremiah order table is in `XXA`; Daniel Greek is a separate file
  `DAG` (V).

---

## 5. Greek lexicon keyed by Strong's G numbers

**Strong's Greek dictionary (openscriptures/strongs)**

- File (V): `https://raw.githubusercontent.com/openscriptures/strongs/master/greek/strongs-greek-dictionary.js`
  (1.1 MB; the `.zip` path returned 404 at the tested URL).
- Header (V): "Strong's Exhaustive Concordance … 1890. JSON version. Copyright 2009,
  Open Scriptures. **CC-BY-SA.** Derived from XML." Fields per entry: `lemma`,
  `translit`, `kjv_def`, `strongs_def`, `derivation` (V, `"G3052"`, `"G3049"`).
- Repo `LICENSE` file: the GitHub API returned `license: null` (V). Searches also turned up
  a fork (`raysolva/strongs`) saying GPL-3.0 and PD for Greek (S), and a MorphGNT XML repo
  saying CC0 (S). Upstream terms are not settled (U).
- **Verdict: sa-data.** Ship only as a separate data file, with the CC-BY-SA notice and
  attribution, and treat the lexicon table derived from it as share-alike. This is a
  decision for the founder: a closed commercial app can ship it only with that notice.

**Other lexicons (not checked this session; U):** Thayer (1889) and Abbott-Smith (1922)
are PD by age in the US. Dodson is PD. None was fetched. Digitizations (CCEL, sacred-texts,
Perseus) need checking for their exact text license and whether the digital copy is
structured by G number.

---

## 6. LXX-to-English versification mapping

- SWORD LXX versification exists (added in SWORD 1.7.2; S from the CrossWire wiki). The
  wiki says a Plantinga mapping study exists but is "probably not a prospective source
  of data for Sword, due to errors" (S).
- 2025 sword-devel threads report Psalm 69:22 mapping to a Psalms 69–70 range in LXX
  (verseconvert) and question whether I Enoch belongs in LXX v11n (S). Treat the SWORD
  v11n as **unreliable** until tested against our own examples.
- License of the SWORD v11n file: not found (U). Do not copy it.
- Other candidates (U, not fetched): STEPBible-Data (github.com/STEPBible/STEPBible-Data),
  Freely-Given OBD versification (github.com/Freely-Given-org), bcv-commons versification
  dataset (huggingface.co/datasets/bcv-commons/versification). Check each license.
- **Recommendation:** write our own `versification` table from the known rules in the
  decision doc (Psalms 9–147, Jeremiah 25–51 order, Daniel/Esther additions, 3–4 Kingdoms,
  Odes). Verify each range against Brenton and WEB files. Facts are not copyrightable, and
  a table we author ourselves carries no upstream license. Cite the sources we used for
  the facts (not their files).

---

## 7. Deuterocanon (Greek and English)

**Coverage matrix (book → Greek source / English source)**

| Book | Greek (Swete) | Greek (eBible grclxx, ?) | English Brenton (PD) USFM | Notes |
| --- | --- | --- | --- | --- |
| Tobit (both recensions) | Swete vol II (per CTS: through Tobit) (S) | yes (`41-TOB`) | `41-TOB` (V, short text; long recension: U) | Two recensions (GI, GII): U which one Brenton renders. |
| Judith | U | yes (`42-JDT`) | `42-JDT` (V) | |
| Wisdom | U | yes (`45-WIS`) | `45-WIS` (V) | |
| Sirach (incl. prologue) | Hart ed. (S) | yes (`46-SIR`) | `46-SIR` (V) | Prologue presence in Brenton: U. |
| Baruch + Ep. Jeremiah | U | `47-BAR`, `48-LJE` (V) | `47-BAR`, `48-LJE` (V) | |
| 1–2 Maccabees | U | `52-1MA`, `53-2MA` (V) | `52-1MA`, `53-2MA` (V) | |
| 3 Maccabees | U | `57-3MA` (V) | `57-3MA` (V) | |
| 4 Maccabees | U | not in file list (V) | `59-4MA` (V) | **Gap in Greek** (no Greek source found). |
| 1 Esdras | U | `54-1ES` (V) | `54-1ES` (V) | |
| 2 Esdras (4 Ezra) | U | `58-2ES` (V) | not in file list (V) | English gap in Brenton. |
| Esther additions | U | `43-ESG` (V) | `43-ESG` (V) | |
| Daniel additions (Susanna, Bel, Prayer of Azariah / Song of Three) | U | `50-SUS`, `51-BEL`, `49-S3Y`, `66-DAG` (V) | `50-SUS`, `51-BEL`, `66-DAG` (V) | Prayer of Azariah/Song of Three inside `DAG` (U). |
| Prayer of Manasseh | U | not in file list (V) | `55-MAN` (V) | |
| Psalm 151 | U | U | inside `20-PSA`? (U) | **Gap to verify.** |
| Odes | U | U | not in file list (V) | **Gap.** |
| Psalms of Solomon | U | U | not in file list (V) | **Gap.** Greek source is Charles (see section 8). |

- Swete coverage per book is **U** for everything except the CTS volume split (S). Do not
  cite Swete for a deuterocanonical book until the scan's table of contents is read.
- Canon table (`rust/foundation/metanoia-core/src/canon.rs`, V via grep): present are
  Tobit, Judith, 1Maccabees, 2Maccabees, Wisdom, Sirach, Baruch (Deuterocanonical/Wisdom
  sections) and Enoch and Jubilees (Ethiopian-only). **Absent:** 1 Esdras, 2 Esdras/4 Ezra,
  3 Maccabees, 4 Maccabees, Prayer of Manasseh, Psalm 151, Odes, Psalms of Solomon, Letter
  of Jeremiah, Susanna/Bel/Prayer of Azariah/Song of Three (as separate or additions),
  Esther additions, Testaments of the Twelve Patriarchs, 2 and 3 Baruch, Letter of Aristeas,
  Ascension of Isaiah, Apocalypse of Abraham, Life of Adam and Eve, 4 Ezra. Add these as
  canon rows before importing the deuterocanon.

**Tier for deuterocanon English:** A (Brenton USFM, PD, verified files) for Tobit, Judith,
Wisdom, Sirach, Baruch, Letter of Jeremiah, 1–4 Maccabees, 1 Esdras, Esther/Daniel
additions, Prayer of Manasseh. Gaps: 2 Esdras, Psalms of Solomon, Odes, Psalm 151.

---

## 8. Pseudepigrapha

**R.H. Charles, *Apocrypha and Pseudepigrapha of the Old Testament* (Clarendon, 1913)**

- Public domain. Volume 2 scan marked NOT_IN_COPYRIGHT on archive.org (S):
  `https://archive.org/details/apocryphapseudep02charuoft`. Volume 1 (Apocrypha):
  `https://archive.org/details/apocryphapseudep01charuoft`.
- CCEL HTML (V, `https://www.ccel.org/c/charles/otpseudepig/home.html`): book list for
  Volume II: Jubilees, Letter of Aristeas, Books of Adam and Eve (Life + Apocalypse of
  Moses), Martyrdom of Isaiah, 1 Enoch, Testaments of the XII Patriarchs, Sibylline Oracles,
  Assumption of Moses, 2 Enoch, 2 Baruch, 3 Baruch, 4 Ezra, Psalms of Solomon, 4
  Maccabees, Pirke Aboth, Story of Ahikar, Zadokite Fragment (V).
- Not in that CCEL list (V): Ascension of Isaiah (Martyrdom of Isaiah is the closest, see
  note), Apocalypse of Abraham, Odes of Solomon. Odes is in Harris (1909) instead (U).
- CCEL format (V): HTML pages per book (e.g. `enoch/ENOCH_1.HTM`), no zip, no plain text.
  Verse numbering in the HTML: **U** (not stated; check a page before import).
- **Verdict: ship (PD).** English text from Charles is a PD source, but the OCR/HTML needs
  cleanup. **Tier B.**

**Greek originals and their status**

| Work | Greek original | Digital, PD/CC transcription found? | Verdict |
| --- | --- | --- | --- |
| 1 Enoch | Greek fragments (Codex Panopolitanus etc.) (U on MS names) | No (S: HathiTrust page images only) | **C** |
| Jubilees | Ethiopic (base); Hebrew/Qumran fragments exist (S) | No Greek; English via Charles (archive.org PDF scan, S) | English **B** |
| Testaments of the Twelve Patriarchs | Greek (Charles 1908 Greek ed., Clarendon) | No digital text found (S). A GitHub PDF of unknown source exists (S, unverified) | Greek **C** |
| Psalms of Solomon | Greek | U | **C** (Greek); English in Charles **B** |
| 2 Baruch | Syriac (base); Greek fragments (U) | U | English (Charles) **B**; Syriac **C** until checked |
| 4 Ezra | Latin/Greek fragments; English in Charles (V on listing) | U | English **B** |
| Ascension of Isaiah | Ethiopic/Latin/Greek fragments (U) | U | **C** |
| Life of Adam and Eve | Greek (Apocalypse of Moses) (U) | U | **C** |
| Letter of Aristeas | Greek (U) | U | English (Charles) **B** |
| Apocalypse of Abraham | Slavonic (U) | U | **C** |
| 3 Baruch | Greek (U) | U | English (Charles) **B** |
| Odes of Solomon | Syriac (U) | U | English (Harris 1909, PD, U) **B**; Syriac **C** |

**Recommendation for Pseudepigrapha:** ship Charles English as **tier B** (clean PD source,
OCR/HTML cleanup, verse numbering to verify). Do not ship any Greek pseudepigraphon until a
transcription with a PD/CC license is found. Our own transcription of the 1908 Greek
Testaments (PD print) is the fallback.

---

## 9. Multi-witness corpus (original-language and ancient versions)

Matrix: rows = works, columns = witness languages. Cells: **A** = ship-ready, **B** = needs
cleanup/OCR, **C** = no clean source, blank = not applicable / not researched.

| Work | Greek | English | Ge'ez | Syriac | Coptic | Latin | Heb/Aram (non-MT) | Other |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Genesis–Malachi (protocanon) | B (Swete, see 1) | A (Brenton, WEB) | | C (ETCBC, see below) | | A (Clementine, see below) | (MT removed by decision) | |
| Psalms | B | A | | C | | A | | |
| Tobit | B | A | | C | | A | C (Aramaic/Hebrew: U) | |
| Judith | B | A | | | | A | | |
| Wisdom | B | A | | | | A | | |
| Sirach | B | A | | | | A | C (Hebrew: Masada/Genizah, see below) | |
| Baruch / Ep. Jer. | B | A | | | | A | | |
| 1–4 Maccabees | B (Swete, 4MA: C) | A | | | | A | | |
| 1 Esdras / 2 Esdras | B | A (1ES); C (2ES) | | | | A | | |
| Prayer of Manasseh | B | A | | | | A | | |
| Psalm 151 | U | U | | | | | | |
| Odes of Solomon | C | B (Harris) | | C | | | | |
| Psalms of Solomon | C | B (Charles) | | | | | | |
| 1 Enoch | C | B (Charles) | C (Dillmann) | | | | C (Qumran Aram.: see below) | |
| Jubilees | C | B (Charles) | C (Dillmann) | | | | C (Qumran Heb.: see below) | |
| Testaments of XII | C | B (Charles) | | | | | | |
| 2 Baruch | | B (Charles) | | C | | | | |
| 3 Baruch | | B (Charles) | | | | | | |
| 4 Ezra | | B (Charles) | | | | C | | |
| Ascension of Isaiah | C | | C (Ethiopic) | | | C (Latin) | | |
| Life of Adam and Eve | C | | | | | | | |
| Letter of Aristeas | | B (Charles) | | | | | | |
| Apocalypse of Abraham | | B (Charles) | | | | | | C (Slavonic) |
| NT (RP) | A (RP2018, see 2) | A (WEB) | C (Ethiopic NT, see below) | C (Peshitta NT, see below) | B (Sahidic/Bohairic, see below) | C (Vulgate NT, see below) | | |

**Per-language notes**

- **Ge'ez (Ethiopic):** no verified digital text with a license. Tel Aviv University
  (Hacohen) site offers digital Ethiopic OT books and the NT (S, search snippet) — format and
  license U. Gutenberg 77815 is a PD *English* translation from Ethiopic (S). Dillmann's
  Ethiopic Enoch (1853) is PD by age (U on digital text). Beta maṣāḥǝft license: not checked (U).
  **Verdict: C** until a source with a stated license is found.
- **Syriac (Peshitta):** github.com/ETCBC/peshitta (OT research environment, Text-Fabric) —
  license not fetched; ecosyste.ms lists MIT (S). Verify on the repo's own LICENSE file.
  github.com/ETCBC/syrnt (Syriac NT) — license not found (U). SEDRA 3 / Beth Mardutho BFBS
  Peshitta NT (S via machshev bible-modules) — terms U. **Verdict: ?** until LICENSE files read.
  Syriac 2 Baruch and Odes of Solomon: no digital source found (U). **C.**
- **Coptic:** Coptic Scriptorium corpora are **CC-BY 3.0/4.0** (S, from CopticScriptorium
  corpora repo; the TEI XML carries fewer annotations than the other formats). **Exception:**
  the Sahidica NT (J. Warren Wells) has its own terms: free use in free electronic editions of
  the NT **with the full title and copyright credited** (S). Not a plain CC-BY; read the exact
  license text before shipping. **Verdict: attr** for the CC-BY corpora; **?** for Sahidica.
  Bohairic NT: no license found for the TEI XML (S: the UD Bohairic treebank is CC BY 4.0,
  a different file set) — **?**. Coptic is a candidate witness for the NT only; OT Coptic not
  researched (U).
- **Latin:** Clementine Vulgate on eBible (`https://ebible.org/Bible/details.php?id=latVUC`,
  S: "public domain", PDF and ePub listed; USFM not confirmed on that page). Open Bible Data
  (`https://freely-given.org/OBD/ClVg/details.htm`, S) credits eBible for USFM. Verify the USFM
  zip exists before relying on it. **Verdict: attr/ship (PD)** once the USFM link is verified.
  Oxford Text Archive Vulgate (biblelat-0319) is **CC BY-NC-SA 3.0: do not ship** (S).
  Nova Vulgata: copyrighted, **do not ship**. Vetus Latina: not researched (U).
  Latin 4 Ezra: the Clementine 3–4 Esdras appendix (U).
- **Armenian, Old Church Slavonic, Georgian:** no verified open license found. Armenian
  Church "Paratext" and the Ararat 1869 UBS text have no license stated (S). Wikisource OCS
  Bible: license not checked (U). **C** for all three.
- **Hebrew / Aramaic (non-MT witnesses):** Leon Levy / IAA Dead Sea Scrolls Digital Library
  (deadseascrolls.org.il): no reuse terms found for images or text (S). Brill/BYU Dead Sea
  Scrolls Electronic Library CD-ROM: separate product, terms U. Ben Sira Hebrew (Masada,
  Genizah) and Qumran Aramaic Enoch: no open text source verified. **C / do-not-ship** until
  the IAA terms are read. Flag clearly as non-MT witnesses in the pack if ever included.

---

## 10. Provenance seed (citable sources for the `manuscripts` table)

Rule followed: a field is stated only with a citation; anything not checked is UNVERIFIED.
Citable reference works (PD unless noted):

- Swete, *Introduction to the Old Testament in Greek* (1900, PD) —
  `https://archive.org/download/IntroductionToTheOTInGreek/IntroductionToTheOTInGreek.pdf`
  (V the URL and title; per-chapter contents U). Use it for LXX book-by-book provenance.
- Charles, *Apocrypha and Pseudepigrapha* (1913, PD) — CCEL and archive.org (see section 8);
  each book has an introduction with MS basis and date (U per book until read).
- Charles, *The Greek Versions of the Testaments of the Twelve Patriarchs* (1908, PD) (S).
- Brenton (1851, PD): preface and base text note (Vaticanus-based numbering per the decision
  doc; the preface itself not fetched, U).
- Manuscript catalogues: Rahlfs, *Verzeichnis der griechischen Handschriften des Alten
  Testaments* (1914, PD, sigla lists) (U); INTF/NTVMR Liste (license U); Trismegistos (license
  U); Pinakes (U); Beta maṣāḥǝft (Ethiopic MS catalogue, license U); e-ktobe (Syriac MS
  catalogue, license U). Check each for a machine-readable export before using it.

Seed table (ten works). Columns: original language, date range, base MSS in the chosen
edition, translation chain, citation.

| Work | Original language | Date (approx.) | Base MSS in chosen edition | Translation chain | Citation |
| --- | --- | --- | --- | --- | --- |
| Genesis | Hebrew (original) → Greek (LXX) | Greek: 3rd–2nd c. BCE (U) | Swete: Vaticanus (B) base, Alexandrinus (A) / Sinaiticus (א) supplements (U, believed) | Swete Greek → Brenton English (1851) → WEB (MT-free; WEB is based on ASV) | Swete 1900 Intro (Pentateuch chapter) (U page); Brenton preface (U) |
| Psalms | Hebrew (original) → Greek (LXX), numbering offset 9–147 | 3rd–1st c. BCE (U) | Swete: B base (U) | Swete → Brenton → WEB (WEB numbering = MT; mapping needed) | Swete 1900 Intro (U); decision doc (V) |
| Tobit | Aramaic/Hebrew (original, lost in full) → Greek (two recensions GI, GII) | 3rd–2nd c. BCE (U) | Swete: uses Sinaiticus (S) for the short recension (U) | Greek (GI, GII) → Brenton (V: short text rendering, recension U) | Swete vol II (S for vol split); Charles intro (U) |
| Sirach | Hebrew (original, partly from Masada/Genizah) → Greek (grandson's translation, c. 132 BCE) | 2nd c. BCE (U) | Greek from Hart edition (S); MS basis U | Hebrew → Greek → Brenton | Hart ed. (S); Charles intro (U) |
| Wisdom | Greek (original, Alexandrian Jewish) | 1st c. BCE (U) | Swete: B base (U) | Greek → Brenton → WEB (U) | Swete 1900 Intro (U) |
| 1 Enoch | Aramaic (original, Qumran fragments) → Greek fragments → Ethiopic (Ge'ez) base | 3rd c. BCE – 1st c. CE (U) | Ethiopic MSS for English (Charles from Dillmann's Ethiopic MSS, U); Greek Codex Panopolitanus (U) | Aramaic → Greek fragments / Ethiopic → Charles English (1912) | Charles APOT vol 2, Enoch intro (U page); Charles 1912 (U) |
| Jubilees | Hebrew (original, Qumran fragments) → Ethiopic (Ge'ez) | 2nd c. BCE (U) | Four complete Ge'ez MSS, 15th–16th c. (S, Wikipedia snippet) | Hebrew → Ge'ez → Charles English (1902, U) | Charles APOT vol 2, Jubilees intro (U); Wikipedia snippet (S) |
| Psalms of Solomon | Greek (original, Jerusalem, 1st c. BCE, U) | 1st c. BCE (U) | Greek MSS (Charles, U) | Greek → Charles English (1913, U) | Charles APOT vol 2 (U page) |
| Odes of Solomon | Syriac (original, U) | 1st–2nd c. CE (U) | Syriac MS (Harris 1909, U) | Syriac → Harris English (1909, U) | Harris (U); Charles APOT (not in CCEL list, V) |
| John | Greek (original NT) | c. 90–110 CE (U) | RP2018 Byzantine text, MS basis per RP apparatus (U); WEB NT base (U) | Greek → WEB (U on NT base text) | RP2018 PDF in repo (`data/raw/print/rp2018/…`, V); WEB copr (V) |

Every cell marked (U) must be checked against the cited page before it goes into the
`manuscripts` or `versions` table. Nothing in this seed table has been checked against the
Swete or Charles page text.

---

## Summary matrix (recommendation)

| Role | Recommended source | Verdict | Status |
| --- | --- | --- | --- |
| OT Greek base (Swete) | Build our own OCR transcription of PD Swete vols I–III | tier B | No clean digital source found; eliranwong CSV is **?** |
| OT English | Brenton USFM (eBible) | ship (PD) | Verified file list and copr |
| NT Greek | RP2018 (byztxt, CC0) | ship | LICENSE verified; file layout to confirm |
| NT English | WEB USFM (eBible) | ship (PD, trademark note) | Verified; importer read-through only |
| Lexicon (G) | openscriptures Strong's Greek JSON | sa-data (CC-BY-SA) | Header verified; separate data file |
| Versification | Own table, from facts | ship (own work) | SWORD v11n not usable as-is |
| Deuterocanon English | Brenton USFM (same) | ship (PD) | Gaps: 2 Esdras, Psalms of Solomon, Odes, Psalm 151 |
| Deuterocanon Greek | Swete (tier B), Greek grclxx **?** | B / ? | Swete per-book coverage U |
| Pseudepigrapha English | Charles APOT 1913 (PD) | tier B | HTML/OCR cleanup |
| Pseudepigrapha Greek | none | C | 1908 Charles Greek Testaments: own transcription fallback |
| Coptic NT | Coptic Scriptorium TEI (CC-BY) | attr; Sahidica **?** | |
| Latin | Clementine Vulgate (eBible PD) | attr/ship once USFM verified | OTA Vulgate **no** (NC-SA) |
| Ge'ez, Syriac, Armenian, OCS, Hebrew/Aram non-MT | none verified | C / ? | See section 9 |

**Risks**

1. Swete is the base text for the whole OT, and no PD-verified digital copy exists. This is the
   critical-path risk. Our own transcription is the only clean route.
2. The Strong's lexicon is CC-BY-SA. Shipping it in a closed commercial app needs the
   share-alike data-file decision.
3. The eBible `grclxx` Greek is labelled both PD and ℗ Orthodox Media Network. Do not ship it.
4. WEB's trademark clause: modified text cannot be called WEB.
5. The importer read-through (WEB, Brenton) is by reading `usfm.rs`, not by running it. Run it
   against one real book before wiring the pack.
6. Several claims marked (S) come from search snippets and must be checked on the page.
