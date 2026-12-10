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

/// One occurrence of a Strong's Greek lemma across Greek OT (LXX) or Greek NT.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConcordanceHit {
    pub witness: String,
    pub testament: String,
    pub work: String,
    pub chapter: u32,
    pub verse: u32,
    pub surface: String,
    pub text: String,
}

/// Cross-testament Strong's concordance result (inspired by AndBible's Strong's lookup).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConcordanceReport {
    pub strongs: String,
    pub ot_count: usize,
    pub nt_count: usize,
    pub hits: Vec<ConcordanceHit>,
}

/// One witness's rendering of a verse for side-by-side translation comparison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WitnessComparison {
    pub witness_id: String,
    pub witness_name: String,
    pub language: String,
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

    /// Cross-testament Strong's concordance across Greek OT (`grc-swete`) and Greek NT (`grc-rp2018`).
    /// Returns exact OT and NT occurrence counts plus up to `limit` hits balanced across both testaments.
    pub fn concordance_by_strongs(
        &self,
        strongs: &str,
        limit: usize,
    ) -> Result<ConcordanceReport, CorpusError> {
        let key = strongs.trim();
        let key = if !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit()) {
            format!("G{key}")
        } else {
            key.to_ascii_uppercase()
        };
        if key.is_empty() {
            return Ok(ConcordanceReport {
                strongs: String::new(),
                ot_count: 0,
                nt_count: 0,
                hits: Vec::new(),
            });
        }

        let per_testament = (limit / 2).max(1);
        let mut ot_count = 0usize;
        let mut nt_count = 0usize;
        let mut hits = Vec::new();

        for (witness_id, testament) in [("grc-swete", "OT"), ("grc-rp2018", "NT")] {
            let Ok(a) = self.alias(witness_id) else {
                continue;
            };
            let count: i64 = self
                .conn
                .query_row(
                    &format!("SELECT COUNT(DISTINCT unit_id) FROM {a}.tokens WHERE strongs = ?1"),
                    params![key],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            let count_usize = usize::try_from(count).unwrap_or(0);
            if testament == "OT" {
                ot_count = count_usize;
            } else {
                nt_count = count_usize;
            }
            if count_usize == 0 {
                continue;
            }
            let mut stmt = self.conn.prepare(&format!(
                "SELECT t.work, t.chapter, t.verse, MIN(k.surface), t.text
                 FROM {a}.tokens k
                 JOIN {a}.texts t ON t.unit_id = k.unit_id
                 WHERE k.strongs = ?1
                 GROUP BY t.unit_id
                 ORDER BY t.unit_id
                 LIMIT ?2"
            ))?;
            let rows = stmt.query_map(
                params![key, i64::try_from(per_testament).unwrap_or(40)],
                |r| {
                    Ok(ConcordanceHit {
                        witness: witness_id.to_string(),
                        testament: testament.to_string(),
                        work: r.get(0)?,
                        chapter: u32::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
                        verse: u32::try_from(r.get::<_, i64>(2)?).unwrap_or(0),
                        surface: r.get(3)?,
                        text: r.get(4)?,
                    })
                },
            )?;
            for row in rows {
                hits.push(row?);
            }
        }

        Ok(ConcordanceReport {
            strongs: key,
            ot_count,
            nt_count,
            hits,
        })
    }

    /// Fetches one canonical verse across every installed witness for side-by-side comparison.
    pub fn compare_verse(
        &self,
        work: &str,
        chapter: u32,
        verse: u32,
    ) -> Result<Vec<WitnessComparison>, CorpusError> {
        let mut out = Vec::new();
        for w in self.witnesses()? {
            let Ok(a) = self.alias(&w.id) else {
                continue;
            };
            let text: Option<String> = self
                .conn
                .query_row(
                    &format!(
                        "SELECT text FROM {a}.texts WHERE work = ?1 AND chapter = ?2 AND verse = ?3 LIMIT 1"
                    ),
                    params![work, i64::from(chapter), i64::from(verse)],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(t) = text.filter(|s| !s.trim().is_empty()) {
                out.push(WitnessComparison {
                    witness_id: w.id.clone(),
                    witness_name: w.name.clone(),
                    language: w.language.clone(),
                    text: t,
                });
            }
        }
        Ok(out)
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

        // 1. Explicit regex search: `/pattern/` or `re:pattern` (matches raw + diacritic-folded text).
        if let Some(pattern) = extract_regex_pattern(q) {
            return self.search_regex(pattern, &targets, limit);
        }

        // 2. Explicit fuzzy search (`~query`), quoted exact phrase (`"..."`), or negation (`-word`).
        if let Some(fuzzy_q) = q.strip_prefix('~').map(str::trim).filter(|s| !s.is_empty()) {
            return self.search_fuzzy(fuzzy_q, &targets, limit);
        }
        if q.contains('"')
            || q.split_whitespace()
                .any(|t| t.starts_with('-') && t.len() > 2)
        {
            return self.search_fuzzy(q, &targets, limit);
        }

        // 3. Direct Scripture reference (e.g. `John 3:16`, `Song of Solomon 4`).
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
        if hits.is_empty() {
            return self.search_fuzzy(q, &targets, limit);
        }
        Ok(hits)
    }

    /// Regex search across witnesses. Matches against both original text and diacritic-folded
    /// text (`fold_greek`) so patterns work identically on polytonic Greek, monotonic Greek,
    /// and English without typing accents.
    fn search_regex(
        &self,
        pattern: &str,
        targets: &[(String, String)],
        limit: usize,
    ) -> Result<Vec<CorpusHit>, CorpusError> {
        let Ok(re) = regex::RegexBuilder::new(pattern)
            .case_insensitive(true)
            .size_limit(2 * 1024 * 1024)
            .build()
        else {
            return Ok(Vec::new());
        };
        let mut hits = Vec::new();
        for (id, alias) in targets {
            if hits.len() >= limit {
                break;
            }
            let mut stmt = self.conn.prepare(&format!(
                "SELECT work, chapter, verse, text FROM {alias}.texts ORDER BY unit_id"
            ))?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    u32::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
                    u32::try_from(r.get::<_, i64>(2)?).unwrap_or(0),
                    r.get::<_, String>(3)?,
                ))
            })?;
            for row in rows {
                let (work, chapter, verse, text) = row?;
                if re.is_match(&text) || re.is_match(&fold_greek(&text)) {
                    hits.push(CorpusHit {
                        witness: id.clone(),
                        work,
                        chapter,
                        verse,
                        text,
                    });
                    if hits.len() >= limit {
                        break;
                    }
                }
            }
        }
        Ok(hits)
    }

    /// Cross-language advanced & fuzzy search:
    /// - Diacritic-insensitive across polytonic/monotonic Greek and English
    /// - Typo-tolerant via stack-allocated bounded Levenshtein (zero per-word heap allocs)
    /// - Latin-to-Greek transliteration aware (`logos` finds `λόγος`)
    /// - Supports quoted exact phrases (`"in the beginning"`), exclusions (`-world`),
    ///   and proximity bonus when query terms appear close together.
    fn search_fuzzy(
        &self,
        query: &str,
        targets: &[(String, String)],
        limit: usize,
    ) -> Result<Vec<CorpusHit>, CorpusError> {
        let parsed = parse_advanced_query(query);
        if parsed.include.is_empty() && parsed.phrases.is_empty() {
            return Ok(Vec::new());
        }

        let mut scored: Vec<(u32, CorpusHit)> = Vec::new();
        for (id, alias) in targets {
            let mut stmt = self.conn.prepare(&format!(
                "SELECT work, chapter, verse, text FROM {alias}.texts ORDER BY unit_id"
            ))?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    u32::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
                    u32::try_from(r.get::<_, i64>(2)?).unwrap_or(0),
                    r.get::<_, String>(3)?,
                ))
            })?;
            for row in rows {
                let (work, chapter, verse, text) = row?;
                if let Some(score) = score_advanced_verse(&text, &parsed) {
                    scored.push((
                        score,
                        CorpusHit {
                            witness: id.clone(),
                            work,
                            chapter,
                            verse,
                            text,
                        },
                    ));
                }
            }
        }
        scored.sort_by_key(|a| std::cmp::Reverse(a.0));
        scored.truncate(limit);
        Ok(scored.into_iter().map(|(_, hit)| hit).collect())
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

    /// Canonical work id for a book name or shorthand (`"jn"`, `"1cor"`, `"1 john"`,
    /// `"Song of Solomon"`, `"ps"`, `"sir"`), ignoring case, dots, and spaces.
    pub fn resolve_work(&self, raw: &str) -> Result<Option<String>, CorpusError> {
        let want = normalize_name(raw);
        let mapped = expand_book_shorthand(&want).map(normalize_name);
        let mut stmt = self.conn.prepare("SELECT id, title FROM main.works")?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        // 1. Exact match on raw or expanded shorthand.
        if let Some((id, _)) = rows.iter().find(|(id, title)| {
            let nid = normalize_name(id);
            let ntitle = normalize_name(title);
            nid == want
                || ntitle == want
                || mapped.as_deref().is_some_and(|m| nid == m || ntitle == m)
        }) {
            return Ok(Some(id.clone()));
        }
        // 2. Unambiguous prefix match (e.g. `genesis`, `revel`, `exod`) for >= 3 chars.
        if want.chars().count() >= 3 {
            let mut prefix_hits = rows.iter().filter(|(id, title)| {
                normalize_name(id).starts_with(&want) || normalize_name(title).starts_with(&want)
            });
            if let Some((first, _)) = prefix_hits.next() {
                if prefix_hits.next().is_none() {
                    return Ok(Some(first.clone()));
                }
            }
        }
        Ok(None)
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
        .filter(|c| !c.is_whitespace() && *c != '.')
        .flat_map(char::to_lowercase)
        .collect()
}

/// Maps common Bible shorthand abbreviations (OT, Deuterocanon/LXX, NT) to canonical titles.
fn expand_book_shorthand(norm: &str) -> Option<&'static str> {
    Some(match norm {
        "gen" | "gn" | "ge" => "Genesis",
        "ex" | "exo" | "exod" => "Exodus",
        "lev" | "lv" | "le" => "Leviticus",
        "num" | "nm" | "nu" => "Numbers",
        "deut" | "dt" | "deu" => "Deuteronomy",
        "josh" | "jos" | "jsh" => "Joshua",
        "judg" | "jdg" | "jg" => "Judges",
        "ru" | "rth" | "rut" => "Ruth",
        "1sam" | "1sm" | "1sa" => "1 Samuel",
        "2sam" | "2sm" | "2sa" => "2 Samuel",
        "1kgs" | "1ki" | "1kg" | "1k" => "1 Kings",
        "2kgs" | "2ki" | "2kg" | "2k" => "2 Kings",
        "1chr" | "1ch" | "1chron" => "1 Chronicles",
        "2chr" | "2ch" | "2chron" => "2 Chronicles",
        "ezr" => "Ezra",
        "neh" | "ne" => "Nehemiah",
        "tob" | "tb" => "Tobit",
        "jdt" | "jdth" | "judith" => "Judith",
        "est" | "esth" => "Esther",
        "1macc" | "1mac" | "1mc" => "1 Maccabees",
        "2macc" | "2mac" | "2mc" => "2 Maccabees",
        "3macc" | "3mac" | "3mc" => "3 Maccabees",
        "4macc" | "4mac" | "4mc" => "4 Maccabees",
        "jb" => "Job",
        "ps" | "psa" | "pss" | "psalm" => "Psalms",
        "prov" | "prv" | "pr" | "pro" => "Proverbs",
        "eccl" | "ecc" | "ec" | "qoh" => "Ecclesiastes",
        "song" | "sos" | "sg" | "cant" | "ss" => "Song of Solomon",
        "wis" | "ws" | "wisd" => "Wisdom of Solomon",
        "sir" | "ecclus" | "sirach" => "Sirach",
        "isa" | "is" => "Isaiah",
        "jer" | "jr" | "je" => "Jeremiah",
        "lam" | "lm" | "la" => "Lamentations",
        "bar" => "Baruch",
        "ezek" | "ezk" | "ez" => "Ezekiel",
        "dan" | "dn" | "da" => "Daniel",
        "hos" | "ho" => "Hosea",
        "jl" | "joe" => "Joel",
        "am" | "amo" => "Amos",
        "ob" | "obad" => "Obadiah",
        "jon" | "jnh" => "Jonah",
        "mic" | "mi" => "Micah",
        "nah" | "na" => "Nahum",
        "hab" | "hb" => "Habakkuk",
        "zeph" | "zep" | "zp" => "Zephaniah",
        "hag" | "hg" => "Haggai",
        "zech" | "zec" | "zc" => "Zechariah",
        "mal" | "ml" => "Malachi",
        "mt" | "matt" | "mat" => "Matthew",
        "mk" | "mrk" | "mar" => "Mark",
        "lk" | "luk" | "lu" => "Luke",
        "jn" | "jhn" | "joh" => "John",
        "ac" | "act" => "Acts",
        "rom" | "rm" | "ro" => "Romans",
        "1cor" | "1co" => "1 Corinthians",
        "2cor" | "2co" => "2 Corinthians",
        "gal" | "ga" => "Galatians",
        "eph" | "ep" => "Ephesians",
        "phil" | "php" | "pp" => "Philippians",
        "col" => "Colossians",
        "1thess" | "1thes" | "1th" => "1 Thessalonians",
        "2thess" | "2thes" | "2th" => "2 Thessalonians",
        "1tim" | "1ti" | "1tm" => "1 Timothy",
        "2tim" | "2ti" | "2tm" => "2 Timothy",
        "tit" | "ti" => "Titus",
        "phlm" | "phm" | "pm" => "Philemon",
        "heb" | "he" => "Hebrews",
        "jas" | "jm" | "jam" => "James",
        "1pet" | "1pe" | "1pt" => "1 Peter",
        "2pet" | "2pe" | "2pt" => "2 Peter",
        "1jn" | "1jo" | "1jhn" => "1 John",
        "2jn" | "2jo" | "2jhn" => "2 John",
        "3jn" | "3jo" | "3jhn" => "3 John",
        "jud" | "jde" => "Jude",
        "rev" | "rv" | "re" | "apoc" => "Revelation",
        _ => return None,
    })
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

/// Extracts a regex pattern from `/pattern/`, `/pattern/i`, or `re:pattern`.
fn extract_regex_pattern(q: &str) -> Option<&str> {
    if let Some(rest) = q.strip_prefix("re:") {
        let p = rest.trim();
        return (!p.is_empty()).then_some(p);
    }
    if let Some(rest) = q.strip_prefix('/') {
        let inner = rest.strip_suffix("/i").or_else(|| rest.strip_suffix('/'))?;
        let p = inner.trim();
        return (!p.is_empty()).then_some(p);
    }
    None
}

/// Transliterates ASCII Latin input into monotonic Greek (for cross-language fuzzy queries
/// like `logos` -> `λογοσ`, `theos` -> `θεοσ`, `agape` -> `αγαπη`, `metanoia` -> `μετανοια`).
fn transliterate_latin_to_greek(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() * 2);
    let mut i = 0;
    while i < bytes.len() {
        let rem = &s[i..];
        if rem.starts_with("th") {
            out.push('θ');
            i += 2;
        } else if rem.starts_with("ph") {
            out.push('φ');
            i += 2;
        } else if rem.starts_with("ch") || rem.starts_with("kh") {
            out.push('χ');
            i += 2;
        } else if rem.starts_with("ps") {
            out.push('ψ');
            i += 2;
        } else {
            let mapped = match bytes[i] {
                b'a' => Some('α'),
                b'b' => Some('β'),
                b'g' => Some('γ'),
                b'd' => Some('δ'),
                b'e' => Some('ε'),
                b'z' => Some('ζ'),
                b'i' => Some('ι'),
                b'k' | b'c' => Some('κ'),
                b'l' => Some('λ'),
                b'm' => Some('μ'),
                b'n' => Some('ν'),
                b'x' => Some('ξ'),
                b'o' => Some('ο'),
                b'p' => Some('π'),
                b'r' => Some('ρ'),
                b's' => Some('σ'),
                b't' => Some('τ'),
                b'u' | b'y' => Some('υ'),
                b'f' => Some('φ'),
                b'w' => Some('ω'),
                b'h' => Some('η'),
                _ => None,
            };
            if let Some(ch) = mapped {
                out.push(ch);
            }
            i += 1;
        }
    }
    out
}

struct QueryVariant {
    text: String,
    chars: Vec<char>,
    mask: u64,
    max_dist: usize,
}

struct ParsedQuery {
    include: Vec<Vec<QueryVariant>>,
    exclude: Vec<String>,
    phrases: Vec<String>,
}

fn char_bitmask(chars: &[char]) -> u64 {
    let mut m = 0u64;
    for &c in chars {
        m |= 1u64 << ((c as u32) & 63);
    }
    m
}

fn make_variants(tok: &str) -> Vec<QueryVariant> {
    let mut raw = vec![tok.to_owned()];
    if tok.chars().all(|c| c.is_ascii_alphabetic()) {
        let grk = transliterate_latin_to_greek(tok);
        if grk.chars().count() >= 2 {
            raw.push(grk);
        }
    }
    raw.into_iter()
        .map(|text| {
            let chars: Vec<char> = text.chars().collect();
            let max_dist = match chars.len() {
                0..=3 => 0,
                4..=6 => 1,
                _ => 2,
            };
            let mask = char_bitmask(&chars);
            QueryVariant {
                text,
                chars,
                mask,
                max_dist,
            }
        })
        .collect()
}

/// Parses quoted phrases (`"in the beginning"`), negated terms (`-world`), and fuzzy tokens.
fn parse_advanced_query(query: &str) -> ParsedQuery {
    let mut phrases = Vec::new();
    let mut remainder = String::with_capacity(query.len());
    let mut in_quote = false;
    let mut current_phrase = String::new();
    for ch in query.chars() {
        if ch == '"' {
            if in_quote {
                let f = fold_greek(current_phrase.trim());
                if f.chars().count() >= 2 {
                    phrases.push(f);
                }
                current_phrase.clear();
            }
            in_quote = !in_quote;
        } else if in_quote {
            current_phrase.push(ch);
        } else {
            remainder.push(ch);
        }
    }
    if !current_phrase.is_empty() {
        remainder.push_str(&current_phrase);
    }

    let mut include = Vec::new();
    let mut exclude = Vec::new();
    for part in remainder.split_whitespace() {
        if let Some(neg) = part.strip_prefix('-') {
            let f = fold_greek(neg);
            let clean: String = f.chars().filter(|c| c.is_alphanumeric()).collect();
            if clean.chars().count() >= 2 {
                exclude.push(clean);
            }
            continue;
        }
        let f = fold_greek(part);
        for tok in f.split(|c: char| !c.is_alphanumeric()) {
            if tok.chars().count() >= 2 {
                include.push(make_variants(tok));
            }
        }
    }
    ParsedQuery {
        include,
        exclude,
        phrases,
    }
}

/// Scores a verse against a parsed advanced query:
/// - Rejects any verse containing an excluded term (`-word`) or missing a quoted phrase.
/// - Matches every included token via exact, prefix, or zero-alloc bounded Levenshtein.
/// - Awards a proximity bonus when matched tokens appear close together in the verse.
fn score_advanced_verse(verse_text: &str, parsed: &ParsedQuery) -> Option<u32> {
    let folded_verse = fold_greek(verse_text);
    for phrase in &parsed.phrases {
        if !folded_verse.contains(phrase.as_str()) {
            return None;
        }
    }
    let words: Vec<&str> = folded_verse
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() {
        return None;
    }
    for ex in &parsed.exclude {
        if words.iter().any(|&w| w == ex || w.starts_with(ex.as_str())) {
            return None;
        }
    }

    let mut total_score = (parsed.phrases.len() as u32) * 120;
    let mut match_positions = Vec::with_capacity(parsed.include.len());
    let mut w_buf = ['\0'; 64];

    for variants in &parsed.include {
        let mut best_score = 0u32;
        let mut best_pos = 0usize;
        for q in variants {
            let q_len = q.chars.len();
            for (pos, &word) in words.iter().enumerate() {
                if word == q.text {
                    best_score = 100;
                    best_pos = pos;
                    break;
                }
                if word.starts_with(q.text.as_str()) {
                    if 85 > best_score {
                        best_score = 85;
                        best_pos = pos;
                    }
                    continue;
                }
                if q.max_dist > 0 {
                    let mut w_len = 0usize;
                    let mut w_mask = 0u64;
                    for c in word.chars() {
                        if w_len < w_buf.len() {
                            w_buf[w_len] = c;
                            w_mask |= 1u64 << ((c as u32) & 63);
                            w_len += 1;
                        } else {
                            w_len = usize::MAX;
                            break;
                        }
                    }
                    if w_len == usize::MAX || w_len.abs_diff(q_len) > q.max_dist {
                        continue;
                    }
                    if (q.mask & !w_mask).count_ones() as usize > q.max_dist {
                        continue;
                    }
                    if let Some(d) =
                        bounded_levenshtein_stack(&q.chars, &w_buf[..w_len], q.max_dist)
                    {
                        let s = match d {
                            0 => 100,
                            1 => 70,
                            _ => 50,
                        };
                        if s > best_score {
                            best_score = s;
                            best_pos = pos;
                        }
                    }
                }
            }
            if best_score == 100 {
                break;
            }
        }
        if best_score == 0 {
            return None;
        }
        total_score += best_score;
        match_positions.push(best_pos);
    }

    if match_positions.len() >= 2 {
        let min_p = match_positions.iter().copied().min().unwrap_or(0);
        let max_p = match_positions.iter().copied().max().unwrap_or(0);
        let span = max_p.saturating_sub(min_p);
        if span <= 6 {
            total_score += (7 - span as u32) * 5;
        }
    }

    Some(total_score)
}

/// Zero-allocation stack-buffered bounded Levenshtein distance (for words up to 63 chars).
fn bounded_levenshtein_stack(a: &[char], b: &[char], max_dist: usize) -> Option<usize> {
    let m = a.len();
    let n = b.len();
    if m.abs_diff(n) > max_dist || n >= 64 {
        return None;
    }
    let mut prev = [0usize; 64];
    let mut curr = [0usize; 64];
    for (j, slot) in prev.iter_mut().enumerate().take(n + 1) {
        *slot = j;
    }
    for (i, &ac) in a.iter().enumerate() {
        curr[0] = i + 1;
        let mut row_min = curr[0];
        for (j, &bc) in b.iter().enumerate() {
            let cost = usize::from(ac != bc);
            let v = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
            curr[j + 1] = v;
            row_min = row_min.min(v);
        }
        if row_min > max_dist {
            return None;
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    let d = prev[n];
    (d <= max_dist).then_some(d)
}

#[cfg(test)]
mod search_tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn extracts_regex_patterns() {
        assert_eq!(extract_regex_pattern("/λογ.*θεο/"), Some("λογ.*θεο"));
        assert_eq!(extract_regex_pattern("/word/i"), Some("word"));
        assert_eq!(
            extract_regex_pattern("re:\\bbeginning\\b"),
            Some("\\bbeginning\\b")
        );
        assert_eq!(extract_regex_pattern("John 3:16"), None);
    }

    #[test]
    fn fuzzy_matches_typos_phrases_exclusions_and_cross_language_greek() {
        let greek = "Ἐν ἀρχῇ ἦν ὁ λόγος, καὶ ὁ λόγος ἦν πρὸς τὸν θεόν.";
        let english = "In the beginning was the Word, and the Word was with God.";

        assert!(score_advanced_verse(english, &parse_advanced_query("beggining")).is_some());
        assert!(score_advanced_verse(greek, &parse_advanced_query("logos")).is_some());
        assert!(score_advanced_verse(greek, &parse_advanced_query("\"εν αρχη\"")).is_some());
        assert!(
            score_advanced_verse(english, &parse_advanced_query("\"in the beginning\"")).is_some()
        );
        assert!(score_advanced_verse(english, &parse_advanced_query("word -god")).is_none());
        assert!(score_advanced_verse(english, &parse_advanced_query("word -world")).is_some());
    }
}
