//! Read path of the volatility-split content shards (`docs/RUST_MIGRATION.md`,
//! "Content packaging by volatility"): `core.db`, `witness-<id>.db`, `index.db` and
//! `lexicon-<id>.db`, attached to one read-only connection.
//!
//! Everything is addressed by the **canonical key** `(work, chapter, verse)`, which
//! follows LXX (Swete/Brenton) versification. Each witness keeps its own native
//! reference in `core.db`'s `versification` table, so WEB Psalm 23 and LXX Psalm 22
//! are the same canonical unit. User data (notes, highlights) is stored by canonical
//! key too.
//!
//! The shard *write* path stays in `metanoia-content` (a tool); it reuses the schema
//! constants and [`fold_greek`] from here, so the tiers only point downwards.

mod books;
pub mod fixture;
mod fold;
mod shard;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

pub use books::{is_new_testament, order_key, CanonFilter, Section, ORTHODOX_ORDER};
pub use fold::fold_greek;
pub use shard::{
    attach_index, attach_lexicon, attach_witness, fts_table, lexicon_alias, lexicon_path,
    list_db_files, open_shard, sanitize, shard_ids, witness_alias, witness_path, ShardSet,
    ANALYSIS_DDL, ANALYSIS_FILE, CORE_DDL, CORE_FILE, INDEX_ALIAS, INDEX_DDL, INDEX_FILE,
    LEXICON_DDL, LEXICON_PREFIX, SHARD_SCHEMA_VERSION, WITNESS_DDL, WITNESS_PREFIX,
};

/// Witness whose native references are the English (MT-style) numbering that the old
/// NKJV-keyed user data used.
pub const ENGLISH_NUMBERING_WITNESS: &str = "eng-web";

/// Composite witness: one continuous Greek Bible. Per book it resolves to `grc-swete`
/// (Greek OT, when that shard exists), else `eng-lxxe` for the OT (documented fallback
/// until the Swete OCR ships), and `grc-rp2018` for the NT.
pub const GREEK_BIBLE: &str = "greek-bible";
/// Composite witness: Brenton for the OT, WEB for the NT.
pub const ENGLISH_BIBLE: &str = "english-bible";

/// Concrete witness candidates for a composite, in preference order, for OT and NT.
fn composite_candidates(id: &str, new_testament: bool) -> Option<&'static [&'static str]> {
    match (id, new_testament) {
        (GREEK_BIBLE, false) => Some(&["grc-swete", "eng-lxxe"]),
        (GREEK_BIBLE, true) => Some(&["grc-rp2018", "eng-web"]),
        (ENGLISH_BIBLE, false) => Some(&["eng-lxxe", "eng-web"]),
        (ENGLISH_BIBLE, true) => Some(&["eng-web"]),
        _ => None,
    }
}

/// True for the composite ids [`GREEK_BIBLE`] and [`ENGLISH_BIBLE`].
pub fn is_composite(id: &str) -> bool {
    id == GREEK_BIBLE || id == ENGLISH_BIBLE
}

#[derive(Debug, thiserror::Error)]
pub enum CorpusError {
    #[error("io error at {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("sqlite error: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("shard not found: {0}")]
    ShardNotFound(String),
    #[error("invalid shard {path}: {message}")]
    InvalidShard { path: String, message: String },
    #[error("witness {0:?} is not available in this content directory")]
    UnknownWitness(String),
}

/// One row of the witness registry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WitnessInfo {
    pub id: String,
    pub name: String,
    /// ISO 639-3 (`eng`, `grc`, ...).
    pub language: String,
    /// ISO 15924 (`Latn`, `Grek`, ...).
    pub script: String,
    pub edition: String,
    pub source_url: String,
    pub license: String,
    pub attribution: String,
    /// Library layer the witness belongs to (`orthodox`, `ethiopian`, `other`).
    pub layer: String,
}

/// A book of the reader's book list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookEntry {
    /// Canonical work id (`"SongofSolomon"`).
    pub work: String,
    pub title: String,
    pub section: Section,
    pub chapters: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerseText {
    pub verse: u32,
    pub text: String,
}

/// One verse across several witnesses; `texts[i]` belongs to the i-th requested witness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParallelVerse {
    pub verse: u32,
    pub texts: Vec<Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenRow {
    pub idx: u32,
    pub surface: String,
    pub lemma: Option<String>,
    pub morph: Option<String>,
    pub strongs: Option<String>,
    pub gloss: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LexiconSource {
    pub id: String,
    pub license: String,
    pub attribution: String,
    pub source_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LexiconEntry {
    pub strongs: String,
    pub lemma: String,
    pub translit: String,
    pub derivation: String,
    pub definition: String,
    pub usage: String,
    pub source: LexiconSource,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorpusHit {
    pub witness: String,
    pub work: String,
    pub chapter: u32,
    pub verse: u32,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CanonicalKey {
    pub work: String,
    pub chapter: u32,
    pub verse: u32,
}

/// Read-only handle over a shard directory. Not `Sync`: open one per thread.
#[derive(Debug)]
pub struct Corpus {
    conn: Connection,
    dir: PathBuf,
    witness_ids: Vec<String>,
    lexicon_ids: Vec<String>,
    has_index: bool,
}

impl Corpus {
    /// Opens core plus every witness, the index and every lexicon found in `dir`.
    pub fn open(dir: &Path) -> Result<Corpus, CorpusError> {
        let conn = ShardSet::open(dir)?;
        Ok(Corpus {
            conn,
            dir: dir.to_path_buf(),
            witness_ids: shard_ids(dir, WITNESS_PREFIX)?,
            lexicon_ids: shard_ids(dir, LEXICON_PREFIX)?,
            has_index: dir.join(INDEX_FILE).is_file(),
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Ids of the witness shards present.
    pub fn witness_ids(&self) -> &[String] {
        &self.witness_ids
    }

    /// Resolves a witness id for one book: composites pick the first available
    /// candidate for the book's testament; concrete ids are returned as they are
    /// (even when absent, so the caller reports that witness by name).
    pub fn resolve_witness(&self, id: &str, work: &str) -> String {
        match composite_candidates(id, is_new_testament(work)) {
            Some(candidates) => candidates
                .iter()
                .find(|c| self.witness_ids.iter().any(|w| w == *c))
                .map_or_else(
                    || candidates[candidates.len() - 1].to_string(),
                    |c| (*c).to_string(),
                ),
            None => id.to_string(),
        }
    }

    /// The concrete witnesses a picker id stands for: a composite resolves to the
    /// witness it uses for an OT book and for an NT book (deduplicated).
    pub fn concrete_witnesses(&self, id: &str) -> Vec<String> {
        if !is_composite(id) {
            return vec![id.to_string()];
        }
        let mut out = vec![self.resolve_witness(id, "Genesis")];
        let nt = self.resolve_witness(id, "John");
        if !out.contains(&nt) {
            out.push(nt);
        }
        out
    }

    /// Like [`Corpus::books`], for a picker id: the union of the witnesses the
    /// composite can resolve to (all witnesses for an empty id list).
    pub fn books_for(
        &self,
        canon: CanonFilter,
        picker_id: &str,
    ) -> Result<Vec<BookEntry>, CorpusError> {
        let mut ids: Vec<&str> = Vec::new();
        for nt in [false, true] {
            match composite_candidates(picker_id, nt) {
                Some(c) => ids.extend(
                    c.iter()
                        .copied()
                        .filter(|c| self.witness_ids.iter().any(|w| w == c)),
                ),
                None => ids.push(picker_id),
            }
        }
        ids.sort_unstable();
        ids.dedup();
        self.books(canon, &ids)
    }

    fn alias(&self, witness: &str) -> Result<String, CorpusError> {
        if self.witness_ids.iter().any(|w| w == witness) {
            Ok(witness_alias(witness))
        } else {
            Err(CorpusError::UnknownWitness(witness.to_string()))
        }
    }

    fn aliases_for(&self, witnesses: &[&str]) -> Result<Vec<(String, String)>, CorpusError> {
        if witnesses.is_empty() {
            return Ok(self
                .witness_ids
                .iter()
                .map(|w| (w.clone(), witness_alias(w)))
                .collect());
        }
        witnesses
            .iter()
            .map(|w| Ok(((*w).to_string(), self.alias(w)?)))
            .collect()
    }

    /// The shipping witnesses that have a shard here, ordered by id.
    pub fn witnesses(&self) -> Result<Vec<WitnessInfo>, CorpusError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, language, script, edition, source_url, license, attribution
             FROM main.witnesses WHERE ships = 1 ORDER BY id",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(WitnessInfo {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    language: r.get(2)?,
                    script: r.get(3)?,
                    edition: r.get(4)?,
                    source_url: r.get(5)?,
                    license: r.get(6)?,
                    attribution: r.get(7)?,
                    layer: String::new(),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut out = Vec::new();
        for mut info in rows {
            if !self.witness_ids.contains(&info.id) {
                continue;
            }
            info.layer = self.layer_of(&info.id)?;
            out.push(info);
        }
        Ok(out)
    }

    /// `orthodox` when the witness covers any Orthodox-canon work, else `ethiopian`
    /// when it covers an Ethiopian one, else `other`.
    fn layer_of(&self, witness: &str) -> Result<String, CorpusError> {
        let a = witness_alias(witness);
        for (canon, layer) in [("Orthodox", "orthodox"), ("Ethiopian", "ethiopian")] {
            let hit: Option<i64> = self
                .conn
                .query_row(
                    &format!(
                        "SELECT 1 FROM main.works w WHERE w.canons LIKE ?1
                         AND EXISTS (SELECT 1 FROM {a}.texts t WHERE t.work = w.id) LIMIT 1"
                    ),
                    params![format!("%{canon}%")],
                    |r| r.get(0),
                )
                .optional()?;
            if hit.is_some() {
                return Ok(layer.to_string());
            }
        }
        Ok("other".to_string())
    }

    /// Books with text in any of `witnesses` (all witnesses when empty), filtered to
    /// `canon` and returned in Orthodox/LXX order.
    pub fn books(
        &self,
        canon: CanonFilter,
        witnesses: &[&str],
    ) -> Result<Vec<BookEntry>, CorpusError> {
        let mut chapters: BTreeMap<String, u32> = BTreeMap::new();
        for (_, alias) in self.aliases_for(witnesses)? {
            let mut stmt = self.conn.prepare(&format!(
                "SELECT work, MAX(chapter) FROM {alias}.texts GROUP BY work"
            ))?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
            for row in rows {
                let (work, n) = row?;
                let slot = chapters.entry(work).or_insert(0);
                *slot = (*slot).max(u32::try_from(n).unwrap_or(0));
            }
        }
        let mut stmt = self
            .conn
            .prepare("SELECT id, title, grp, canons FROM main.works")?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut keyed: Vec<((usize, String), BookEntry)> = Vec::new();
        for (id, title, grp, canons) in rows {
            let Some(&count) = chapters.get(&id) else {
                continue;
            };
            if let Some(name) = canon.canon_name() {
                if !canons.split(',').any(|c| c.trim() == name) {
                    continue;
                }
            }
            let (pos, section) = order_key(&id, &grp);
            keyed.push((
                (pos, title.clone()),
                BookEntry {
                    work: id,
                    title,
                    section,
                    chapters: count,
                },
            ));
        }
        keyed.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(keyed.into_iter().map(|(_, b)| b).collect())
    }

    /// Verses of one chapter (canonical numbering) in `witness`.
    pub fn chapter(
        &self,
        witness: &str,
        work: &str,
        chapter: u32,
    ) -> Result<Vec<VerseText>, CorpusError> {
        let a = self.alias(witness)?;
        let mut stmt = self.conn.prepare(&format!(
            "SELECT verse, text FROM {a}.texts WHERE work = ?1 AND chapter = ?2 ORDER BY verse, sub"
        ))?;
        let rows = stmt.query_map(params![work, i64::from(chapter)], |r| {
            Ok(VerseText {
                verse: u32::try_from(r.get::<_, i64>(0)?).unwrap_or(0),
                text: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// One chapter in several witnesses, aligned by canonical verse number.
    pub fn parallel(
        &self,
        witnesses: &[&str],
        work: &str,
        chapter: u32,
    ) -> Result<Vec<ParallelVerse>, CorpusError> {
        let mut by_verse: BTreeMap<u32, Vec<Option<String>>> = BTreeMap::new();
        for (i, witness) in witnesses.iter().enumerate() {
            for v in self.chapter(witness, work, chapter)? {
                let row = by_verse
                    .entry(v.verse)
                    .or_insert_with(|| vec![None; witnesses.len()]);
                row[i] = Some(match row[i].take() {
                    Some(prev) => format!("{prev} {}", v.text),
                    None => v.text,
                });
            }
        }
        Ok(by_verse
            .into_iter()
            .map(|(verse, texts)| ParallelVerse { verse, texts })
            .collect())
    }

    /// Word-level rows (surface, lemma, morphology, Strong's, gloss) of one verse.
    pub fn tokens(
        &self,
        witness: &str,
        work: &str,
        chapter: u32,
        verse: u32,
    ) -> Result<Vec<TokenRow>, CorpusError> {
        let a = self.alias(witness)?;
        let mut stmt = self.conn.prepare(&format!(
            "SELECT k.idx, k.surface, k.lemma, k.morph, k.strongs, k.gloss
             FROM {a}.tokens k JOIN {a}.texts t ON t.unit_id = k.unit_id
             WHERE t.work = ?1 AND t.chapter = ?2 AND t.verse = ?3 ORDER BY k.idx"
        ))?;
        let rows = stmt.query_map(params![work, i64::from(chapter), i64::from(verse)], |r| {
            let some = |v: Option<String>| v.filter(|s| !s.is_empty());
            Ok(TokenRow {
                idx: u32::try_from(r.get::<_, i64>(0)?).unwrap_or(0),
                surface: r.get(1)?,
                lemma: some(r.get(2)?),
                morph: some(r.get(3)?),
                strongs: some(r.get(4)?),
                gloss: some(r.get(5)?),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The lexicon entry for a Strong's number (`G26`, or bare `26`), from the first
    /// lexicon shard that has it.
    pub fn lexicon(&self, strongs: &str) -> Result<Option<LexiconEntry>, CorpusError> {
        let key = strongs.trim();
        let key = if !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit()) {
            format!("G{key}")
        } else {
            key.to_string()
        };
        for id in &self.lexicon_ids {
            let a = lexicon_alias(id);
            let row = self
                .conn
                .query_row(
                    &format!(
                        "SELECT strongs, lemma, translit, derivation, strongs_def, kjv_def
                         FROM {a}.entries WHERE strongs = ?1"
                    ),
                    params![key],
                    |r| {
                        let text = |i| -> rusqlite::Result<String> {
                            Ok(r.get::<_, Option<String>>(i)?.unwrap_or_default())
                        };
                        Ok((
                            r.get::<_, String>(0)?,
                            text(1)?,
                            text(2)?,
                            text(3)?,
                            text(4)?,
                            text(5)?,
                        ))
                    },
                )
                .optional()?;
            if let Some((strongs, lemma, translit, derivation, definition, usage)) = row {
                let source = self.lexicon_source_of(id)?;
                return Ok(Some(LexiconEntry {
                    strongs,
                    lemma,
                    translit,
                    derivation: derivation.trim().to_string(),
                    definition: definition.trim().to_string(),
                    usage: usage.trim().to_string(),
                    source,
                }));
            }
        }
        Ok(None)
    }

    /// License and attribution of the first lexicon shard, if any.
    pub fn lexicon_source(&self) -> Result<Option<LexiconSource>, CorpusError> {
        match self.lexicon_ids.first() {
            Some(id) => Ok(Some(self.lexicon_source_of(id)?)),
            None => Ok(None),
        }
    }

    fn lexicon_source_of(&self, id: &str) -> Result<LexiconSource, CorpusError> {
        let a = lexicon_alias(id);
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT key, value FROM {a}.lexicon_meta"))?;
        let meta: BTreeMap<String, String> = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<_, _>>()?;
        let get = |k: &str| meta.get(k).cloned().unwrap_or_default();
        Ok(LexiconSource {
            id: id.to_string(),
            license: get("license"),
            attribution: get("attribution"),
            source_url: get("source_url"),
        })
    }

    /// Full-text search over `witnesses` (all when empty). A reference such as
    /// `John 3:16` or `Song of Solomon 4` resolves to its verses first. Otherwise the
    /// query is Greek-folded and matched as AND-ed prefix terms through `index.db`
    /// (a substring scan when the index is missing). Hits come back per witness, in
    /// canonical-unit order, at most `limit` in total.
    pub fn search(
        &self,
        query: &str,
        witnesses: &[&str],
        limit: usize,
    ) -> Result<Vec<CorpusHit>, CorpusError> {
        let q = query.trim();
        if q.chars().count() < 2 || limit == 0 {
            return Ok(Vec::new());
        }
        let targets = self.aliases_for(witnesses)?;
        if let Some((raw_book, chapter, verse)) = crate::parse_reference(q) {
            if let Some(work) = self.resolve_work(raw_book)? {
                let mut hits = Vec::new();
                for (id, _) in &targets {
                    for v in self.chapter(id, &work, chapter)? {
                        if verse.is_none_or(|n| n == v.verse) {
                            hits.push(CorpusHit {
                                witness: id.clone(),
                                work: work.clone(),
                                chapter,
                                verse: v.verse,
                                text: v.text,
                            });
                        }
                    }
                }
                hits.truncate(limit);
                if !hits.is_empty() {
                    return Ok(hits);
                }
            }
        }
        let limit_i = i64::try_from(limit).unwrap_or(i64::MAX);
        let folded = fold_greek(q);
        let terms: Vec<String> = folded
            .split(|c: char| !c.is_alphanumeric())
            .filter(|t| !t.is_empty())
            .map(|t| format!("\"{t}\"*"))
            .collect();
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let mut hits = Vec::new();
        for (id, alias) in &targets {
            let remaining = limit_i - i64::try_from(hits.len()).unwrap_or(0);
            if remaining <= 0 {
                break;
            }
            let row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<CorpusHit> {
                Ok(CorpusHit {
                    witness: id.clone(),
                    work: r.get(0)?,
                    chapter: u32::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
                    verse: u32::try_from(r.get::<_, i64>(2)?).unwrap_or(0),
                    text: r.get(3)?,
                })
            };
            if self.has_index && self.index_covers(id)? {
                let fts = fts_table(id);
                let mut stmt = self.conn.prepare(&format!(
                    "SELECT t.work, t.chapter, t.verse, t.text
                     FROM {INDEX_ALIAS}.{fts} f JOIN {alias}.texts t ON t.unit_id = f.rowid
                     WHERE f.text MATCH ?1 ORDER BY f.rowid LIMIT ?2"
                ))?;
                let rows = stmt.query_map(params![terms.join(" "), remaining], row)?;
                for r in rows {
                    hits.push(r?);
                }
            } else {
                let mut stmt = self.conn.prepare(&format!(
                    "SELECT work, chapter, verse, text FROM {alias}.texts
                     WHERE text LIKE ?1 ESCAPE '\\' ORDER BY unit_id LIMIT ?2"
                ))?;
                let pattern = format!("%{}%", escape_like(q));
                let rows = stmt.query_map(params![pattern, remaining], row)?;
                for r in rows {
                    hits.push(r?);
                }
            }
        }
        Ok(hits)
    }

    fn index_covers(&self, witness: &str) -> Result<bool, CorpusError> {
        let hit: Option<i64> = self
            .conn
            .query_row(
                &format!("SELECT 1 FROM {INDEX_ALIAS}.index_meta WHERE witness_id = ?1"),
                params![witness],
                |r| r.get(0),
            )
            .optional()?;
        Ok(hit.is_some())
    }

    /// Canonical work id for a book name as typed (`"1 john"`, `"Song of Solomon"`,
    /// `"SongofSolomon"`), ignoring case and spaces.
    pub fn resolve_work(&self, raw: &str) -> Result<Option<String>, CorpusError> {
        let want = normalize_name(raw);
        let mut stmt = self.conn.prepare("SELECT id, title FROM main.works")?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .find(|(id, title)| normalize_name(id) == want || normalize_name(title) == want)
            .map(|(id, _)| id))
    }

    /// Canonical key for a witness's native reference such as `"Psalms 23:1"`.
    pub fn to_canonical(
        &self,
        witness: &str,
        native_ref: &str,
    ) -> Result<Option<CanonicalKey>, CorpusError> {
        Ok(self
            .conn
            .query_row(
                "SELECT u.work, u.chapter, u.verse FROM main.versification v
                 JOIN main.units u ON u.id = v.unit_id
                 WHERE v.witness_id = ?1 AND v.native_ref = ?2",
                params![witness, native_ref],
                key_row,
            )
            .optional()?)
    }

    /// The witness's own reference for a canonical key (`LXX Psalms 22:1` becomes
    /// `"Psalms 23:1"` in WEB).
    pub fn to_native(
        &self,
        witness: &str,
        key: &CanonicalKey,
    ) -> Result<Option<String>, CorpusError> {
        Ok(self
            .conn
            .query_row(
                "SELECT v.native_ref FROM main.versification v
                 JOIN main.units u ON u.id = v.unit_id
                 WHERE v.witness_id = ?1 AND u.work = ?2 AND u.chapter = ?3 AND u.verse = ?4
                 AND u.sub = ''",
                params![
                    witness,
                    key.work,
                    i64::from(key.chapter),
                    i64::from(key.verse)
                ],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Maps a position in the English/MT-style numbering the NKJV-keyed user data used
    /// (`Psalms 23:1`) to its canonical LXX key. Positions without a versification row
    /// (books numbered identically) map to themselves.
    pub fn english_to_canonical(
        &self,
        work: &str,
        chapter: u32,
        verse: u32,
    ) -> Result<CanonicalKey, CorpusError> {
        let identity = CanonicalKey {
            work: work.to_string(),
            chapter,
            verse,
        };
        let title: Option<String> = self
            .conn
            .query_row(
                "SELECT title FROM main.works WHERE id = ?1",
                params![work],
                |r| r.get(0),
            )
            .optional()?;
        let Some(title) = title else {
            return Ok(identity);
        };
        if !self
            .witness_ids
            .iter()
            .any(|w| w == ENGLISH_NUMBERING_WITNESS)
            && !self.registry_has(ENGLISH_NUMBERING_WITNESS)?
        {
            return Ok(identity);
        }
        Ok(self
            .to_canonical(
                ENGLISH_NUMBERING_WITNESS,
                &format!("{title} {chapter}:{verse}"),
            )?
            .unwrap_or(identity))
    }

    fn registry_has(&self, witness: &str) -> Result<bool, CorpusError> {
        let hit: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM main.witnesses WHERE id = ?1",
                params![witness],
                |r| r.get(0),
            )
            .optional()?;
        Ok(hit.is_some())
    }

    /// Chapters, per work, that any of the given witnesses covers: handy for tests.
    pub fn works_with_text(&self, witnesses: &[&str]) -> Result<BTreeSet<String>, CorpusError> {
        Ok(self
            .books(CanonFilter::All, witnesses)?
            .into_iter()
            .map(|b| b.work)
            .collect())
    }
}

fn key_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<CanonicalKey> {
    Ok(CanonicalKey {
        work: r.get(0)?,
        chapter: u32::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
        verse: u32::try_from(r.get::<_, i64>(2)?).unwrap_or(0),
    })
}

fn normalize_name(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

fn escape_like(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}
