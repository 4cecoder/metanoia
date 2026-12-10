#!/usr/bin/env python3
"""Build `witness-grc-swete.db` (Greek Septuagint OT texts + word-by-word interlinear tokens)
from local `*grclxx.usfm` files + `witness-grc-rp2018.db` + `lexicon-strongs-greek.db`,
and register `grc-swete` in `core.db`."""

from __future__ import annotations

import glob
import os
import re
import shutil
import sqlite3
import sys
import unicodedata
from collections import Counter, defaultdict
from pathlib import Path

USFM_TO_WORK: dict[str, str] = {
    "GEN": "Genesis",
    "EXO": "Exodus",
    "LEV": "Leviticus",
    "NUM": "Numbers",
    "DEU": "Deuteronomy",
    "JOS": "Joshua",
    "JDG": "Judges",
    "RUT": "Ruth",
    "1SA": "1Samuel",
    "2SA": "2Samuel",
    "1KI": "1Kings",
    "2KI": "2Kings",
    "1CH": "1Chronicles",
    "2CH": "2Chronicles",
    "EZR": "Ezra",
    "NEH": "Nehemiah",
    "EST": "Esther",
    "JOB": "Job",
    "PSA": "Psalms",
    "PRO": "Proverbs",
    "ECC": "Ecclesiastes",
    "SNG": "SongofSolomon",
    "ISA": "Isaiah",
    "JER": "Jeremiah",
    "LAM": "Lamentations",
    "EZK": "Ezekiel",
    "DAN": "Daniel",
    "DAG": "Daniel",
    "HOS": "Hosea",
    "JOL": "Joel",
    "AMO": "Amos",
    "OBA": "Obadiah",
    "JON": "Jonah",
    "MIC": "Micah",
    "NAM": "Nahum",
    "HAB": "Habakkuk",
    "ZEP": "Zephaniah",
    "HAG": "Haggai",
    "ZEC": "Zechariah",
    "MAL": "Malachi",
    "TOB": "Tobit",
    "JDT": "Judith",
    "ESG": "Esther",
    "WIS": "Wisdom",
    "SIR": "Sirach",
    "BAR": "Baruch",
    "LJE": "LetterofJeremiah",
    "S3Y": "PrayerofManasseh",
    "SUS": "Susanna",
    "BEL": "Bel",
    "1MA": "1Maccabees",
    "2MA": "2Maccabees",
    "3MA": "3Maccabees",
    "4MA": "4Maccabees",
    "1ES": "1Esdras",
    "2ES": "1Esdras",
    "MAN": "PrayerofManasseh",
    "PS2": "Psalm151",
    "ODA": "Odes",
}

GREEK_WORD_RE = re.compile(r"[\u0370-\u03FF\u1F00-\u1FFF]+")
FOOTNOTE_RE = re.compile(r"\\f\b.*?\\f\*", re.DOTALL)
XREF_RE = re.compile(r"\\x\b.*?\\x\*", re.DOTALL)
TAG_RE = re.compile(r"\\[a-zA-Z0-9]+\*?")


def fold_greek(text: str) -> str:
    nfd = unicodedata.normalize("NFD", text.lower())
    stripped = "".join(ch for ch in nfd if unicodedata.category(ch) != "Mn")
    return stripped.replace("ς", "σ")


def short_gloss(strongs_def: str | None, kjv_def: str | None) -> str:
    for raw in (strongs_def, kjv_def):
        if not raw:
            continue
        cleaned = raw.strip().lstrip(":-- ").strip()
        for sep in (";", ".", "--"):
            if sep in cleaned:
                first = cleaned.split(sep, 1)[0].strip()
                if len(first) >= 2:
                    cleaned = first
                    break
        cleaned = re.sub(r"\s+", " ", cleaned)
        if cleaned:
            return cleaned[:56]
    return ""


def load_lexicon_maps(rp_db: Path, lex_db: Path):
    """Build folded-surface -> (lemma, morph, strongs, gloss) from RP2018 + Strong's Greek."""
    rp_counts: dict[str, Counter[tuple[str, str, str, str]]] = defaultdict(Counter)
    if rp_db.is_file():
        con = sqlite3.connect(rp_db)
        for surface, lemma, morph, strongs, gloss in con.execute(
            "SELECT surface, COALESCE(lemma,''), COALESCE(morph,''), COALESCE(strongs,''), COALESCE(gloss,'') FROM tokens"
        ):
            key = fold_greek(surface)
            if key and strongs:
                rp_counts[key][(lemma, morph, strongs, gloss)] += 1
        con.close()

    surface_map: dict[str, tuple[str, str, str, str]] = {}
    for key, counter in rp_counts.items():
        surface_map[key] = counter.most_common(1)[0][0]

    lemma_map: dict[str, tuple[str, str, str]] = {}
    stem_map: dict[str, tuple[str, str, str]] = {}
    by_strongs: dict[str, tuple[str, str]] = {}
    if lex_db.is_file():
        con = sqlite3.connect(lex_db)
        for strongs, lemma, sdef, kdef in con.execute(
            "SELECT strongs, COALESCE(lemma,''), COALESCE(strongs_def,''), COALESCE(kjv_def,'') FROM entries"
        ):
            if not lemma:
                continue
            gloss = short_gloss(sdef, kdef)
            by_strongs[strongs] = (lemma, gloss)
            folded = fold_greek(lemma)
            if folded and folded not in lemma_map:
                lemma_map[folded] = (lemma, strongs, gloss)
            # Also index stem (without common endings) for inflected OT words not in NT
            for suffix in ("ομαι", "ω", "οσ", "ησ", "ον", "η", "α", "ισ", "ευσ", "μα"):
                if folded.endswith(suffix) and len(folded) - len(suffix) >= 3:
                    stem = folded[: -len(suffix)]
                    if stem not in stem_map:
                        stem_map[stem] = (lemma, strongs, gloss)
                    break
        con.close()

    # Backfill lemma and short gloss from Strong's lexicon for every RP2018 surface hit
    for key, (lemma, morph, strongs, gloss) in list(surface_map.items()):
        if strongs in by_strongs:
            lex_lemma, lex_gloss = by_strongs[strongs]
            surface_map[key] = (
                lemma or lex_lemma,
                morph,
                strongs,
                gloss or lex_gloss,
            )

    return surface_map, lemma_map, stem_map


INFLECT_SUFFIXES = (
    "ομενοσ", "ομενη", "ομενον", "ομενων", "ομενουσ",
    "θησαν", "θησεται", "σαντεσ", "σαντα", "σατε",
    "ουσιν", "ωσιν", "ονται", "εσθαι", "αμενη", "αμενοσ",
    "οισ", "αισ", "ουσ", "ων", "ου", "ησ", "ασ", "αν", "ον", "ην", "εισ", "ειν", "εν", "εσ", "οσ", "η", "α", "ω", "ι", "ν", "σ",
)


def lookup_token(
    word: str,
    surface_map: dict[str, tuple[str, str, str, str]],
    lemma_map: dict[str, tuple[str, str, str]],
    stem_map: dict[str, tuple[str, str, str]],
) -> tuple[str | None, str | None, str | None, str | None]:
    key = fold_greek(word)
    if not key:
        return None, None, None, None
    if key in surface_map:
        lemma, morph, strongs, gloss = surface_map[key]
        return lemma or None, morph or None, strongs or None, gloss or None
    if key in lemma_map:
        lemma, strongs, gloss = lemma_map[key]
        return lemma, None, strongs, gloss or None
    for suf in INFLECT_SUFFIXES:
        if key.endswith(suf) and len(key) - len(suf) >= 3:
            stem = key[: -len(suf)]
            if stem in lemma_map:
                lemma, strongs, gloss = lemma_map[stem]
                return lemma, None, strongs, gloss or None
            if stem in stem_map:
                lemma, strongs, gloss = stem_map[stem]
                return lemma, None, strongs, gloss or None
    return None, None, None, None


def clean_verse_text(raw: str) -> str:
    s = FOOTNOTE_RE.sub("", raw)
    s = XREF_RE.sub("", s)
    s = TAG_RE.sub(" ", s)
    return re.sub(r"\s+", " ", s).strip()


def parse_usfm(path: Path) -> tuple[str | None, list[tuple[int, int, str]]]:
    text = path.read_text(encoding="utf-8", errors="replace")
    book_code: str | None = None
    chapter = 0
    verses: list[tuple[int, int, str]] = []
    cur_verse: int | None = None
    cur_parts: list[str] = []

    def flush():
        nonlocal cur_verse, cur_parts
        if cur_verse is not None and chapter > 0:
            cleaned = clean_verse_text(" ".join(cur_parts))
            if cleaned:
                verses.append((chapter, cur_verse, cleaned))
        cur_verse = None
        cur_parts = []

    for raw_line in text.splitlines():
        line = raw_line.strip()
        if not line:
            continue
        if line.startswith("\\id "):
            book_code = line.split()[1].upper()
            continue
        if line.startswith("\\c "):
            flush()
            m = re.match(r"\\c\s+(\d+)", line)
            if m:
                chapter = int(m.group(1))
            continue
        if line.startswith("\\v "):
            flush()
            m = re.match(r"\\v\s+(\d+)(?:-\d+)?[a-z]?\s*(.*)", line)
            if m:
                cur_verse = int(m.group(1))
                cur_parts = [m.group(2)]
            continue
        if line.startswith(("\\h ", "\\toc", "\\mt", "\\rem ", "\\s", "\\ms", "\\mr", "\\r ", "\\d ")):
            continue
        if cur_verse is not None:
            cur_parts.append(line)

    flush()
    return book_code, verses


def build_shard(ref_dir: Path, content_dir: Path) -> None:
    rp_db = content_dir / "witness-grc-rp2018.db"
    lex_db = content_dir / "lexicon-strongs-greek.db"
    out_db = content_dir / "witness-grc-swete.db"
    core_db = content_dir / "core.db"

    surface_map, lemma_map, stem_map = load_lexicon_maps(rp_db, lex_db)
    print(
        f"Loaded {len(surface_map):,} RP2018 inflected forms, "
        f"{len(lemma_map):,} Strong's lemmas, {len(stem_map):,} stems."
    )

    tmp_db = out_db.with_suffix(".db.tmp")
    if tmp_db.exists():
        tmp_db.unlink()

    con = sqlite3.connect(tmp_db)
    con.executescript(
        """
        PRAGMA journal_mode = OFF;
        PRAGMA synchronous = OFF;
        PRAGMA user_version = 2;
        CREATE TABLE texts (
          unit_id INTEGER PRIMARY KEY,
          work TEXT NOT NULL,
          chapter INTEGER NOT NULL,
          verse INTEGER NOT NULL,
          sub TEXT NOT NULL DEFAULT '',
          text TEXT NOT NULL,
          rtl INTEGER NOT NULL DEFAULT 0,
          UNIQUE (work, chapter, verse, sub)
        );
        CREATE TABLE tokens (
          id INTEGER PRIMARY KEY,
          unit_id INTEGER NOT NULL,
          idx INTEGER NOT NULL,
          surface TEXT NOT NULL,
          lemma TEXT,
          morph TEXT,
          strongs TEXT,
          gloss TEXT,
          UNIQUE (unit_id, idx)
        );
        CREATE TABLE shard_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
        """
    )
    con.executemany(
        "INSERT INTO shard_meta (key, value) VALUES (?, ?)",
        [("kind", "witness"), ("schema_version", "2"), ("id", "grc-swete")],
    )

    usfm_files = sorted(ref_dir.glob("*grclxx.usfm"))
    # Avoid duplicate work overwrites (prefer DAN over DAG, EST over ESG, 1ES over 2ES)
    seen_works: set[str] = set()
    unit_id = 1
    token_id = 1
    total_verses = 0
    total_tokens = 0
    matched_tokens = 0

    for usfm in usfm_files:
        code, verses = parse_usfm(usfm)
        if not code or code not in USFM_TO_WORK:
            continue
        work = USFM_TO_WORK[code]
        if work in seen_works:
            continue
        seen_works.add(work)

        seen_cv: set[tuple[int, int]] = set()
        text_rows = []
        token_rows = []
        for ch, vs, txt in verses:
            if (ch, vs) in seen_cv:
                continue
            seen_cv.add((ch, vs))
            uid = unit_id
            unit_id += 1
            text_rows.append((uid, work, ch, vs, "", txt, 0))
            total_verses += 1

            for idx, m in enumerate(GREEK_WORD_RE.finditer(txt)):
                w = m.group(0)
                lemma, morph, strongs, gloss = lookup_token(w, surface_map, lemma_map, stem_map)
                if strongs:
                    matched_tokens += 1
                token_rows.append((token_id, uid, idx, w, lemma, morph, strongs, gloss))
                token_id += 1
                total_tokens += 1

        con.executemany(
            "INSERT INTO texts (unit_id, work, chapter, verse, sub, text, rtl) VALUES (?, ?, ?, ?, ?, ?, ?)",
            text_rows,
        )
        con.executemany(
            "INSERT INTO tokens (id, unit_id, idx, surface, lemma, morph, strongs, gloss) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            token_rows,
        )

    con.executescript(
        """
        CREATE INDEX idx_texts_work_ch_v ON texts (work, chapter, verse);
        CREATE INDEX idx_tokens_unit ON tokens (unit_id, idx);
        ANALYZE;
        """
    )
    con.commit()
    con.close()
    shutil.move(tmp_db, out_db)

    # Register grc-swete in core.db
    core = sqlite3.connect(core_db)
    core.execute(
        """
        INSERT OR REPLACE INTO witnesses
          (id, name, language, script, edition, source_url, license, attribution, ships)
        VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
        """,
        (
            "grc-swete",
            "Septuagint Greek Old Testament (LXX)",
            "grc",
            "Grek",
            "Greek Septuagint (LXX) Old Testament, eBible grclxx",
            "https://ebible.org/Scriptures/grclxx_usfm.zip",
            "Public Domain",
            "Greek Septuagint (LXX) Old Testament with Strong's Greek lexical mapping (Public Domain).",
            1,
        ),
    )
    core.commit()
    core.close()

    pct = (matched_tokens * 100.0 / total_tokens) if total_tokens else 0.0
    size_mb = out_db.stat().st_size / (1024 * 1024)
    print(
        f"Built {out_db} ({size_mb:.2f} MB): {len(seen_works)} OT books, "
        f"{total_verses:,} verses, {total_tokens:,} Greek tokens "
        f"({matched_tokens:,} matched to Strong's = {pct:.1f}%)."
    )


if __name__ == "__main__":
    ref = Path("/Users/fource/bytecats/bible/metanoia-cache/2026-11-26/ref")
    targets = [
        Path("/Applications/Metanoia.app/Contents/Resources/content"),
        Path("/Users/fource/bytecats/bible/metanoia-rust/mobile/app/src/main/assets/content"),
        Path("/Users/fource/bytecats/bible/metanoia-cache/2026-11-26/shards"),
    ]
    # Build once in the first target, then copy witness-grc-swete.db + updated core.db + bump CONTENT_VERSION
    primary = targets[0]
    build_shard(ref, primary)
    for dest in targets[1:]:
        if dest.is_dir():
            shutil.copy2(primary / "witness-grc-swete.db", dest / "witness-grc-swete.db")
            shutil.copy2(primary / "core.db", dest / "core.db")
            cv = dest / "CONTENT_VERSION"
            if cv.exists():
                cv.write_text("2026-12-10\n", encoding="utf-8")
            print(f"Synced witness-grc-swete.db + core.db -> {dest}")
    cv0 = primary / "CONTENT_VERSION"
    if cv0.exists():
        cv0.write_text("2026-12-10\n", encoding="utf-8")
