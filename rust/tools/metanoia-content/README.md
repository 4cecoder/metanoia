# metanoia-content

Content importers and DB tools. Schema v2 (multi-witness corpus) lives in `src/corpus.rs`;
v1 importers (`web.rs`, `brenton.rs`) are unchanged.

## Sources and download notes (v2)

All downloads go to a scratch directory, never into the repo. Verdicts and licenses are in
`docs/CONTENT_SOURCES.md`.

```sh
S=<scratch>/sources
# RP2018 (NT Greek, CC0): repo archive, then edition dir editions/rp2018-2023
mkdir -p $S/rp2018 && curl -sSL -o $S/rp2018/rp.zip \
  https://github.com/byztxt/byzantine-majority-text/archive/refs/heads/master.zip
unzip -oq $S/rp2018/rp.zip -d $S/rp2018/x
#   -> $S/rp2018/x/byzantine-majority-text-master/editions/rp2018-2023

# WEB (public domain, trademark note in attribution)
mkdir -p $S/v2-web/x && curl -sSL -o $S/v2-web/eng-web_usfm.zip https://eBible.org/Scriptures/eng-web_usfm.zip
unzip -oq $S/v2-web/eng-web_usfm.zip -d $S/v2-web/x

# Brenton LXXE (public domain, incl. deuterocanon)
mkdir -p $S/v2-brenton/x && curl -sSL -o $S/v2-brenton/eng-Brenton_usfm.zip https://ebible.org/Scriptures/eng-Brenton_usfm.zip
unzip -oq $S/v2-brenton/eng-Brenton_usfm.zip -d $S/v2-brenton/x
```

## Build a v2 corpus DB

```sh
B=target/debug/metanoia-content   # from rust/
$B import-rp --src $S/rp2018/x/byzantine-majority-text-master/editions/rp2018-2023 --db corpus-v2.db
$B import-usfm-witness --usfm-dir $S/v2-web/x --witness web --db corpus-v2.db
$B import-usfm-witness --usfm-dir $S/v2-brenton/x --witness brenton --db corpus-v2.db
$B corpus-counts --db corpus-v2.db
$B corpus-export --src corpus-v2.db --out pack-v2.db   # shipping witnesses only
```

## Known gaps

- WEB Psalms 9, 10, 114, 115, 116, 147 are not keyed (MT to LXX chapter mapping is ambiguous);
  they need the verse-level versification table.
- Brenton `EZR` chapters 11-23 duplicate Nehemiah and are skipped.
- WEB `DAG` (Greek Daniel) and `ESG` (Greek Esther) are not keyed; they would duplicate MT units.
- RP2018 CSVs carry no lemma column; `lemma` is NULL.
