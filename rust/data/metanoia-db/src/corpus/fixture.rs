//! A tiny, self-contained shard directory for tests of every crate above the data tier.
//!
//! It mirrors the real layout (`core.db`, three witness shards, `index.db`, a lexicon
//! shard) with a handful of verses: Genesis 1, Psalms 22 (WEB Psalm 23 in English
//! numbering), Tobit 1, John 1-21 (chapter 3 and 4 detailed) and Acts 1. It never
//! needs the 150 MB production shards.

use std::collections::BTreeMap;
use std::path::Path;

use rusqlite::{params, Connection};

use super::{
    fold_greek, fts_table, lexicon_path, witness_path, CorpusError, ANALYSIS_DDL, ANALYSIS_FILE,
    CORE_DDL, CORE_FILE, INDEX_DDL, INDEX_FILE, LEXICON_DDL, SHARD_SCHEMA_VERSION, WITNESS_DDL,
};

/// Witness ids in the fixture.
pub const LXXE: &str = "eng-lxxe";
pub const WEB: &str = "eng-web";
pub const RP: &str = "grc-rp2018";

type Verse = (&'static str, u32, u32, String);

struct Witness {
    id: &'static str,
    name: &'static str,
    language: &'static str,
    script: &'static str,
    license: &'static str,
    attribution: &'static str,
    texts: Vec<Verse>,
    /// Native reference overrides by canonical key (default `"<title> <ch>:<v>"`).
    native: BTreeMap<(&'static str, u32, u32), String>,
}

const WORKS: &[(&str, &str, &str, &str)] = &[
    (
        "Genesis",
        "Genesis",
        "Pentateuch",
        "Protestant,Catholic,Orthodox,Ethiopian",
    ),
    (
        "Psalms",
        "Psalms",
        "Wisdom",
        "Protestant,Catholic,Orthodox,Ethiopian",
    ),
    (
        "Tobit",
        "Tobit",
        "Deuterocanonical",
        "Catholic,Orthodox,Ethiopian",
    ),
    (
        "John",
        "John",
        "Gospels",
        "Protestant,Catholic,Orthodox,Ethiopian",
    ),
    (
        "Acts",
        "Acts",
        "Acts",
        "Protestant,Catholic,Orthodox,Ethiopian",
    ),
    ("Enoch", "Enoch", "EthiopianCanon", "Ethiopian"),
];

fn john_chapters(f: impl Fn(u32, u32) -> String, detailed: &[u32]) -> Vec<Verse> {
    let mut out = Vec::new();
    for ch in 1..=21u32 {
        let verses: u32 = if detailed.contains(&ch) { 36 } else { 2 };
        for v in 1..=verses {
            out.push(("John", ch, v, f(ch, v)));
        }
    }
    out
}

fn witnesses() -> Vec<Witness> {
    let mut lxxe: Vec<Verse> = vec![
        (
            "Genesis",
            1,
            1,
            "In the beginning God made the heaven and the earth.".into(),
        ),
        (
            "Genesis",
            1,
            2,
            "But the earth was unsightly and unfurnished.".into(),
        ),
        (
            "Genesis",
            1,
            3,
            "And God said, Let there be light: and there was light.".into(),
        ),
        (
            "Psalms",
            21,
            1,
            "O God, my God, attend to me: why hast thou forsaken me?".into(),
        ),
        (
            "Psalms",
            22,
            1,
            "A Psalm of David. The Lord tends me as a shepherd, and I shall lack nothing.".into(),
        ),
        (
            "Psalms",
            22,
            2,
            "In a place of green pasture, there he has made me dwell.".into(),
        ),
        (
            "Psalms",
            22,
            3,
            "He has restored my soul: he has led me in paths of righteousness.".into(),
        ),
        (
            "Psalms",
            22,
            4,
            "Though I should walk in the midst of the shadow of death, I will fear no evil.".into(),
        ),
        (
            "Psalms",
            22,
            5,
            "Thou hast prepared a table before me in the presence of them that afflict me.".into(),
        ),
        (
            "Psalms",
            22,
            6,
            "Thy mercy shall follow me all the days of my life.".into(),
        ),
        (
            "Tobit",
            1,
            1,
            "The book of the words of Tobit, son of Tobiel.".into(),
        ),
    ];
    lxxe.shrink_to_fit();

    let mut web: Vec<Verse> = vec![
        ("Genesis", 1, 1, "In the beginning, God created the heavens and the earth.".into()),
        ("Genesis", 1, 2, "The earth was formless and empty.".into()),
        ("Genesis", 1, 3, "God said, \"Let there be light,\" and there was light.".into()),
        ("Psalms", 21, 1, "My God, my God, why have you forsaken me?".into()),
        ("Psalms", 22, 1, "Yahweh is my shepherd; I shall lack nothing.".into()),
        ("Psalms", 22, 2, "He makes me lie down in green pastures.".into()),
        ("Psalms", 22, 3, "He restores my soul.".into()),
        ("Psalms", 22, 4, "Even though I walk through the valley of the shadow of death, I will fear no evil.".into()),
        ("Psalms", 22, 5, "You prepare a table before me in the presence of my enemies.".into()),
        ("Psalms", 22, 6, "Surely goodness and loving kindness shall follow me all the days of my life.".into()),
        ("Acts", 1, 1, "The first book I wrote, Theophilus, concerned all that Jesus began to do and to teach.".into()),
        ("Acts", 1, 2, "Until the day in which he was received up.".into()),
    ];
    web.extend(john_chapters(
        |ch, v| match (ch, v) {
            (1, 1) => "In the beginning was the Word, and the Word was with God, and the Word was God.".into(),
            (3, 16) => "For God so loved the world, that he gave his only born Son, that whoever believes in him should not perish, but have eternal life.".into(),
            (4, 10) => "Jesus answered her, \"If you knew the gift of God, he would have given you living water.\"".into(),
            _ => format!("John {ch}:{v} text."),
        },
        &[3, 4],
    ));

    let rp: Vec<Verse> = vec![
        (
            "John",
            1,
            1,
            "Ἐν ἀρχῇ ἦν ὁ λόγος, καὶ ὁ λόγος ἦν πρὸς τὸν θεόν, καὶ θεὸς ἦν ὁ λόγος.".into(),
        ),
        (
            "John",
            3,
            16,
            "Οὕτως γὰρ ἠγάπησεν ὁ θεὸς τὸν κόσμον, ὥστε τὸν υἱὸν αὐτοῦ τὸν μονογενῆ ἔδωκεν.".into(),
        ),
    ];

    let mut web_native = BTreeMap::new();
    // English numbering is one chapter ahead of the LXX for these psalms.
    for v in 1..=6 {
        web_native.insert(("Psalms", 22, v), format!("Psalms 23:{v}"));
    }
    web_native.insert(("Psalms", 21, 1), "Psalms 22:1".to_string());

    vec![
        Witness {
            id: LXXE,
            name: "Brenton's English Septuagint (LXXE)",
            language: "eng",
            script: "Latn",
            license: "Public Domain",
            attribution: "Brenton 1851, eBible eng-Brenton_usfm",
            texts: lxxe,
            native: BTreeMap::new(),
        },
        Witness {
            id: WEB,
            name: "World English Bible (WEB)",
            language: "eng",
            script: "Latn",
            license: "Public Domain",
            attribution: "World English Bible, public domain",
            texts: web,
            native: web_native,
        },
        Witness {
            id: RP,
            name: "Robinson-Pierpont Byzantine text (RP2018)",
            language: "grc",
            script: "Grek",
            license: "CC0",
            attribution: "Robinson-Pierpont Byzantine text 2018",
            texts: rp,
            native: BTreeMap::new(),
        },
    ]
}

/// (surface, lemma, morph, strongs, gloss)
type TokenSpec = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
);

const RP_TOKENS: &[(u32, u32, &[TokenSpec])] = &[
    (
        1,
        1,
        &[
            ("Ἐν", "ἐν", "PREP", "G1722", "in"),
            ("ἀρχῇ", "ἀρχή", "N-DSF", "G746", "beginning"),
            ("ἦν", "εἰμί", "V-IAI-3S", "G1510", "was"),
            ("ὁ", "ὁ", "T-NSM", "G3588", "the"),
            ("λόγος", "λόγος", "N-NSM", "G3056", "word"),
        ],
    ),
    (
        3,
        16,
        &[
            ("Οὕτως", "οὕτως", "ADV", "G3779", "thus"),
            ("γὰρ", "γάρ", "CONJ", "G1063", "for"),
            ("ἠγάπησεν", "ἀγαπάω", "V-AAI-3S", "G25", "loved"),
            ("ὁ", "ὁ", "T-NSM", "G3588", "the"),
            ("θεὸς", "θεός", "N-NSM", "G2316", "God"),
        ],
    ),
];

const LEXICON: &[(&str, &str, &str, &str, &str, &str)] = &[
    (
        "G25",
        "ἀγαπάω",
        "agapaō",
        "perhaps from ἄγαν (much);",
        "to love (in a social or moral sense)",
        "(be-)love(-ed)",
    ),
    (
        "G26",
        "ἀγάπη",
        "agápē",
        "from G25 (ἀγαπάω);",
        "love, i.e. affection or benevolence",
        "(feast of) charity, dear, love",
    ),
    (
        "G746",
        "ἀρχή",
        "archē",
        "from G756;",
        "(properly abstract) a commencement",
        "beginning, corner, first",
    ),
    (
        "G1063",
        "γάρ",
        "gar",
        "a primary particle;",
        "properly, assigning a reason",
        "and, as, for, indeed",
    ),
    (
        "G1510",
        "εἰμί",
        "eimi",
        "the first person singular present indicative;",
        "I exist (used only when emphatic)",
        "am, have been, was",
    ),
    (
        "G2316",
        "θεός",
        "theos",
        "of uncertain affinity;",
        "a deity, especially the supreme Divinity",
        "God, god(-ly, -ward)",
    ),
    (
        "G3056",
        "λόγος",
        "logos",
        "from G3004;",
        "something said (including the thought)",
        "word, saying, account",
    ),
    (
        "G3779",
        "οὕτως",
        "houtōs",
        "adverb from G3778;",
        "in this way",
        "after (in) this manner, thus",
    ),
];

fn fresh(path: &Path) -> Result<Connection, CorpusError> {
    if path.exists() {
        std::fs::remove_file(path).map_err(|source| CorpusError::Io {
            path: path.display().to_string(),
            source,
        })?;
    }
    Ok(Connection::open(path)?)
}

fn stamp(conn: &Connection, kind: &str, id: Option<&str>) -> Result<(), CorpusError> {
    conn.execute_batch("CREATE TABLE shard_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);")?;
    conn.execute(
        "INSERT INTO shard_meta (key, value) VALUES ('kind', ?1), ('schema_version', ?2)",
        params![kind, SHARD_SCHEMA_VERSION.to_string()],
    )?;
    if let Some(id) = id {
        conn.execute(
            "INSERT INTO shard_meta (key, value) VALUES ('id', ?1)",
            params![id],
        )?;
    }
    conn.pragma_update(None, "user_version", SHARD_SCHEMA_VERSION)?;
    Ok(())
}

/// Writes the fixture shards into `dir` (created if missing).
pub fn write_fixture(dir: &Path) -> Result<(), CorpusError> {
    std::fs::create_dir_all(dir).map_err(|source| CorpusError::Io {
        path: dir.display().to_string(),
        source,
    })?;
    let witnesses = witnesses();

    // Unit ids: one per distinct canonical key across witnesses.
    let mut units: BTreeMap<(&str, u32, u32), i64> = BTreeMap::new();
    for w in &witnesses {
        for (work, ch, v, _) in &w.texts {
            units.insert((work, *ch, *v), 0);
        }
    }
    for (i, id) in units.values_mut().enumerate() {
        *id = i64::try_from(i).unwrap_or(0) + 1;
    }

    let core = fresh(&dir.join(CORE_FILE))?;
    core.execute_batch(CORE_DDL)?;
    for (id, title, grp, canons) in WORKS {
        core.execute(
            "INSERT INTO works (id, title, grp, canons) VALUES (?1, ?2, ?3, ?4)",
            params![id, title, grp, canons],
        )?;
    }
    for w in &witnesses {
        core.execute(
            "INSERT INTO witnesses (id, name, language, script, edition, source_url, license, attribution, ships)
             VALUES (?1, ?2, ?3, ?4, 'fixture', '', ?5, ?6, 1)",
            params![w.id, w.name, w.language, w.script, w.license, w.attribution],
        )?;
    }
    for ((work, ch, v), id) in &units {
        core.execute(
            "INSERT INTO units (id, work, chapter, verse, sub) VALUES (?1, ?2, ?3, ?4, '')",
            params![id, work, ch, v],
        )?;
    }
    for w in &witnesses {
        for (work, ch, v, _) in &w.texts {
            let native = w
                .native
                .get(&(*work, *ch, *v))
                .cloned()
                .unwrap_or_else(|| format!("{work} {ch}:{v}"));
            core.execute(
                "INSERT INTO versification (witness_id, unit_id, native_ref) VALUES (?1, ?2, ?3)",
                params![w.id, units[&(*work, *ch, *v)], native],
            )?;
        }
    }
    stamp(&core, "core", None)?;
    drop(core);

    let analysis = fresh(&dir.join(ANALYSIS_FILE))?;
    analysis.execute_batch(ANALYSIS_DDL)?;
    stamp(&analysis, "analysis", None)?;
    drop(analysis);

    for w in &witnesses {
        let conn = fresh(&witness_path(dir, w.id))?;
        conn.execute_batch(WITNESS_DDL)?;
        for (work, ch, v, text) in &w.texts {
            conn.execute(
                "INSERT INTO texts (unit_id, work, chapter, verse, sub, text, rtl)
                 VALUES (?1, ?2, ?3, ?4, '', ?5, 0)",
                params![units[&(*work, *ch, *v)], work, ch, v, text],
            )?;
        }
        if w.id == RP {
            for (ch, v, tokens) in RP_TOKENS {
                for (idx, (surface, lemma, morph, strongs, gloss)) in tokens.iter().enumerate() {
                    conn.execute(
                        "INSERT INTO tokens (unit_id, idx, surface, lemma, morph, strongs, gloss)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                        params![
                            units[&("John", *ch, *v)],
                            i64::try_from(idx).unwrap_or(0),
                            surface,
                            lemma,
                            morph,
                            strongs,
                            gloss
                        ],
                    )?;
                }
            }
        }
        stamp(&conn, "witness", Some(w.id))?;
    }

    let index = fresh(&dir.join(INDEX_FILE))?;
    index.execute_batch(INDEX_DDL)?;
    for w in &witnesses {
        let table = fts_table(w.id);
        index.execute_batch(&format!(
            "CREATE VIRTUAL TABLE {table} USING fts5(
               text, unit_id UNINDEXED, tokenize = 'unicode61 remove_diacritics 2');"
        ))?;
        for (work, ch, v, text) in &w.texts {
            let id = units[&(*work, *ch, *v)];
            index.execute(
                &format!("INSERT INTO {table} (rowid, text, unit_id) VALUES (?1, ?2, ?1)"),
                params![id, fold_greek(text)],
            )?;
        }
        index.execute(
            "INSERT INTO index_meta (witness_id, fts_table, rows) VALUES (?1, ?2, ?3)",
            params![w.id, table, i64::try_from(w.texts.len()).unwrap_or(0)],
        )?;
    }
    stamp(&index, "index", None)?;
    drop(index);

    let lex = fresh(&lexicon_path(dir, "strongs-greek"))?;
    lex.execute_batch(LEXICON_DDL)?;
    for (s, lemma, translit, derivation, def, kjv) in LEXICON {
        lex.execute(
            "INSERT INTO entries (strongs, lemma, translit, derivation, strongs_def, kjv_def)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![s, lemma, translit, derivation, def, kjv],
        )?;
    }
    for (k, v) in [
        ("id", "strongs-greek"),
        ("language", "grc"),
        ("license", "CC-BY-SA"),
        (
            "attribution",
            "Strong's Exhaustive Concordance (1890) Greek dictionary, JSON form by Open Scriptures, CC BY-SA.",
        ),
        ("source_url", "https://github.com/openscriptures/strongs"),
    ] {
        lex.execute("INSERT INTO lexicon_meta (key, value) VALUES (?1, ?2)", params![k, v])?;
    }
    stamp(&lex, "lexicon", Some("strongs-greek"))?;
    Ok(())
}
