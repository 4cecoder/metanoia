#!/usr/bin/env python3
"""Golden generator for metanoia-content DB-side tools (Python oracle).

Usage: make_db_goldens.py REPO_ROOT REAL_DB_COPY WORK_DIR GOLDEN_DIR FIXTURE_OUT

- Builds a small fixture DB (books Genesis, Jude, John) from REAL_DB_COPY and
  writes it to FIXTURE_OUT.
- Runs tools/bible/split_db.py, split_user_data_db.py (paths patched to the
  work dir), migrate_add_interlinear_source.py (paths patched), and the
  DB-side detection of recover_missing.py (scraper calls omitted).
- Writes normalized JSON goldens to GOLDEN_DIR.
"""
import hashlib, json, os, re, shutil, sqlite3, subprocess, sys

REPO, REAL, WORK, GOLD, FIXTURE = sys.argv[1:6]
BOOKS = ("Genesis", "Jude", "John")  # fixture: Jude + John 3-4 (see KEEP_SQL)
KEEP_SQL = "book = 'Jude' OR (book = 'John' AND chapter IN (3, 4))"
os.makedirs(WORK, exist_ok=True)
os.makedirs(GOLD, exist_ok=True)
os.makedirs(os.path.dirname(FIXTURE), exist_ok=True)


def sha_bytes(b):
    return hashlib.sha256(b).hexdigest()


def canon_row(row):
    return json.dumps(list(row), ensure_ascii=False, separators=(",", ":"))


def dump_db(path):
    conn = sqlite3.connect(path)
    schema = [r[0] for r in conn.execute("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name")]
    tables = {}
    names = [r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")]
    for t in names:
        rows = conn.execute(f"SELECT * FROM {t} ORDER BY rowid").fetchall()
        digest = hashlib.sha256("\n".join(canon_row(r) for r in rows).encode("utf-8")).hexdigest()
        tables[t] = {
            "count": len(rows),
            "digest": digest,
            "first": [list(r) for r in rows[:2]],
            "last": [list(r) for r in rows[-1:]],
        }
    conn.close()
    return {"schema": schema, "tables": tables}


def build_fixture():
    if os.path.exists(FIXTURE):
        os.remove(FIXTURE)
    src = sqlite3.connect(REAL)
    src.execute(f"VACUUM INTO '{FIXTURE}'")
    src.close()
    conn = sqlite3.connect(FIXTURE)
    conn.execute(f"DELETE FROM verses WHERE NOT ({KEEP_SQL})")
    conn.execute(f"DELETE FROM interlinear WHERE NOT ({KEEP_SQL})")
    conn.execute("DELETE FROM chapter_summaries")
    conn.execute("DELETE FROM book_metadata")
    conn.commit()
    conn.execute("VACUUM")
    conn.close()


def patch_script(src_rel, dst, replacements):
    text = open(os.path.join(REPO, src_rel), encoding="utf-8").read()
    for pat, rep in replacements:
        new, n = re.subn(pat, rep, text, flags=re.M)
        assert n >= 1, (src_rel, pat)
        text = new
    open(dst, "w", encoding="utf-8").write(text)


build_fixture()
fixture_bytes = open(FIXTURE, "rb").read()

# ---- split_db.py -------------------------------------------------------
split_out = os.path.join(WORK, "split_py")
shutil.rmtree(split_out, ignore_errors=True)
subprocess.run([sys.executable, "-I", os.path.join(REPO, "tools/bible/split_db.py"),
                "--source", FIXTURE, "--out", split_out], check=True, stdout=subprocess.DEVNULL)
manifest = json.load(open(os.path.join(split_out, "manifest.json")))
raw_manifest = json.loads(json.dumps(manifest))
norm = {k: v for k, v in manifest.items() if k not in ("generated", "source", "source_bytes")}
norm["source_name"] = os.path.basename(FIXTURE)
norm["shards"] = []
for s in manifest["shards"]:
    s2 = {k: v for k, v in s.items() if k not in ("bytes", "sha256")}
    norm["shards"].append(s2)
shard_dumps = {}
for s in manifest["shards"]:
    shard_dumps[s["file"]] = dump_db(os.path.join(split_out, s["file"]))
split_golden = {"manifest": norm, "shards": shard_dumps,
                "fixture_sha256": sha_bytes(fixture_bytes), "shard_bytes_sha256_python": {
                    s["file"]: {"bytes": s["bytes"], "sha256": s["sha256"]} for s in manifest["shards"]}}
json.dump(split_golden, open(os.path.join(GOLD, "split.json"), "w", encoding="utf-8"), ensure_ascii=False, indent=1)

# ---- split_user_data_db.py --------------------------------------------
content_copy = os.path.join(WORK, "user_content.db")
library = os.path.join(WORK, "library.db")
for p in (content_copy, library):
    if os.path.exists(p):
        os.remove(p)
shutil.copy(FIXTURE, content_copy)
script = os.path.join(WORK, "split_user_data_db_patched.py")
patch_script("tools/bible/split_user_data_db.py", script, [
    (r'^_CONTENT_DB = .*$', f'_CONTENT_DB = {content_copy!r}'),
    (r'^_LIBRARY_DB = .*$', f'_LIBRARY_DB = {library!r}'),
])
out = subprocess.run([sys.executable, "-I", script], check=True, capture_output=True, text=True).stdout
user_golden = {"stdout": out.replace(content_copy, "<CONTENT>").replace(library, "<LIBRARY>"),
               "library": dump_db(library), "content_after": dump_db(content_copy)}
json.dump(user_golden, open(os.path.join(GOLD, "split_user.json"), "w", encoding="utf-8"), ensure_ascii=False, indent=1)

# ---- migrate_add_interlinear_source.py --------------------------------
legacy = os.path.join(WORK, "legacy.db")
if os.path.exists(legacy):
    os.remove(legacy)
shutil.copy(FIXTURE, legacy)
c = sqlite3.connect(legacy)
c.execute("DROP INDEX idx_interlinear_source")
c.execute("DROP INDEX idx_interlinear_unique")
c.execute("ALTER TABLE interlinear DROP COLUMN source")
c.execute("CREATE UNIQUE INDEX idx_interlinear_unique ON interlinear (book, chapter, verse, word_index)")
c.commit()
c.execute("VACUUM")
c.close()
legacy_dump = dump_db(legacy)
script = os.path.join(WORK, "migrate_patched.py")
patch_script("tools/bible/migrate_add_interlinear_source.py", script, [
    (r'^_DB_PATH = .*$', f'_DB_PATH = {legacy!r}'),
    (r'^_BIBLE_BOOKS_PATH = .*$', f'_BIBLE_BOOKS_PATH = {os.path.join(REPO, "tools/bible_books.json")!r}'),
])
run1 = subprocess.run([sys.executable, "-I", script], check=True, capture_output=True, text=True).stdout
after1 = dump_db(legacy)
run2 = subprocess.run([sys.executable, "-I", script], check=True, capture_output=True, text=True).stdout
after2 = dump_db(legacy)
assert after1 == after2, "python migration not idempotent?"
json.dump({"legacy_before": legacy_dump, "run1_stdout": run1, "run2_stdout": run2,
           "after": after1}, open(os.path.join(GOLD, "migrate.json"), "w", encoding="utf-8"), ensure_ascii=False, indent=1)

# ---- recover_missing.py DB-side detection (no scraping) ---------------
BIBLE_BOOKS = None
src_text = open(os.path.join(REPO, "tools/bible/recover_missing.py"), encoding="utf-8").read()
m = re.search(r"^BIBLE_BOOKS = (\{.*?\n\})", src_text, re.S | re.M)
BIBLE_BOOKS = json.loads(re.sub(r'"', '"', m.group(1)).replace("\n", " "))
conn = sqlite3.connect(FIXTURE)
report = {}
for version in ("NKJV", "LXXE"):
    result = []
    for book, chapters in BIBLE_BOOKS.items():
        existing = {r[0] for r in conn.execute("SELECT DISTINCT chapter FROM verses WHERE book=? AND version=?", (book, version))}
        missing = [c for c in range(1, chapters + 1) if c not in existing]
        result.append({"book": book, "expected": chapters, "missing": missing})
    report[version] = result
json.dump(report, open(os.path.join(GOLD, "recover_detect.json"), "w", encoding="utf-8"), ensure_ascii=False, indent=1)
print("goldens written to", GOLD)
