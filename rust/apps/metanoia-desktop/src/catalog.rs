//! Witness and book lists for the pickers, read once from the content shards.

use std::path::Path;

use metanoia_db::corpus::{
    is_composite, BookEntry, CanonFilter, Corpus, CorpusError, LexiconSource, Section, WitnessInfo,
    ENGLISH_BIBLE, GREEK_BIBLE,
};

/// Witnesses and, in Orthodox order, the books of the chosen canon.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Catalog {
    witnesses: Vec<WitnessInfo>,
    books: Vec<BookEntry>,
    lexicon: Option<LexiconSource>,
}

/// Display name of a language code.
pub fn language_name(code: &str) -> &str {
    match code {
        "eng" => "English",
        "grc" => "Greek",
        "heb" | "hbo" => "Hebrew",
        "lat" => "Latin",
        "syc" => "Syriac",
        "cop" => "Coptic",
        "gez" => "Ge'ez",
        other => other,
    }
}

/// Picker label of a composite witness.
pub fn composite_label(id: &str) -> Option<&'static str> {
    match id {
        GREEK_BIBLE => Some("Greek Bible"),
        ENGLISH_BIBLE => Some("English Bible"),
        _ => None,
    }
}

impl Catalog {
    /// Reads the shipping witnesses and the books of `canon` (a settings value such as
    /// `"orthodox"`) from the shards in `content_dir`.
    pub fn load(content_dir: &Path, canon: &str) -> Result<Catalog, CorpusError> {
        let corpus = Corpus::open(content_dir)?;
        Ok(Catalog {
            witnesses: corpus.witnesses()?,
            books: corpus.books(CanonFilter::from_name(canon), &[])?,
            lexicon: corpus.lexicon_source()?,
        })
    }

    pub fn witnesses(&self) -> &[WitnessInfo] {
        &self.witnesses
    }

    pub fn witness(&self, id: &str) -> Option<&WitnessInfo> {
        self.witnesses.iter().find(|w| w.id == id)
    }

    /// True for a composite id or a witness this directory ships.
    pub fn knows_witness(&self, id: &str) -> bool {
        is_composite(id) || self.witness(id).is_some()
    }

    /// Shipping witnesses grouped by language name, languages and witnesses sorted.
    pub fn language_groups(&self) -> Vec<(String, Vec<&WitnessInfo>)> {
        let mut groups: Vec<(String, Vec<&WitnessInfo>)> = Vec::new();
        for w in &self.witnesses {
            let name = language_name(&w.language).to_string();
            match groups.iter_mut().find(|(n, _)| *n == name) {
                Some((_, list)) => list.push(w),
                None => groups.push((name, vec![w])),
            }
        }
        groups.sort_by(|a, b| a.0.cmp(&b.0));
        groups
    }

    /// Human label for a witness id: composites and registry names, else the id.
    pub fn witness_label(&self, id: &str) -> String {
        if let Some(label) = composite_label(id) {
            return label.to_string();
        }
        self.witness(id)
            .map_or_else(|| id.to_string(), |w| w.name.clone())
    }

    /// The concrete witnesses behind a picker id (the id itself for a concrete witness),
    /// for the source card.
    pub fn concrete_witnesses(&self, id: &str) -> Vec<&WitnessInfo> {
        let ids: &[&str] = match id {
            GREEK_BIBLE => &["grc-swete", "grc-rp2018", "eng-lxxe"],
            ENGLISH_BIBLE => &["eng-lxxe", "eng-web"],
            _ => return self.witness(id).into_iter().collect(),
        };
        ids.iter().filter_map(|i| self.witness(i)).collect()
    }

    /// Books grouped under their section headers, in order.
    pub fn sections(&self) -> Vec<(Section, Vec<&BookEntry>)> {
        let mut out: Vec<(Section, Vec<&BookEntry>)> = Vec::new();
        for b in &self.books {
            match out.last_mut() {
                Some((s, list)) if *s == b.section => list.push(b),
                _ => out.push((b.section, vec![b])),
            }
        }
        out
    }

    /// Book names in canonical (Orthodox) order.
    pub fn book_names(&self) -> Vec<String> {
        self.books.iter().map(|b| b.work.clone()).collect()
    }

    /// Chapter count of `book`, if the shards have it.
    pub fn chapter_count(&self, book: &str) -> Option<u16> {
        self.books
            .iter()
            .find(|b| b.work == book)
            .map(|b| u16::try_from(b.chapters).unwrap_or(u16::MAX))
    }

    /// License and attribution of the lexicon shard, for the inspector footer.
    pub fn lexicon_source(&self) -> Option<&LexiconSource> {
        self.lexicon.as_ref()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    fn fixture() -> (tempfile::TempDir, Catalog) {
        let dir = tempfile::tempdir().unwrap();
        metanoia_db::corpus::fixture::write_fixture(dir.path()).unwrap();
        let c = Catalog::load(dir.path(), "orthodox").unwrap();
        (dir, c)
    }

    #[test]
    fn books_are_orthodox_with_section_headers() {
        let (_d, c) = fixture();
        assert_eq!(
            c.book_names(),
            ["Genesis", "Psalms", "Tobit", "John", "Acts"]
        );
        let labels: Vec<_> = c.sections().iter().map(|(s, _)| s.label()).collect();
        assert_eq!(
            labels,
            ["Law", "Wisdom", "Anagignoskomena", "Gospels", "Acts"]
        );
    }

    #[test]
    fn witnesses_group_by_language_and_have_source_cards() {
        let (_d, c) = fixture();
        let groups = c.language_groups();
        let names: Vec<_> = groups.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["English", "Greek"]);
        assert_eq!(groups[0].1.len(), 2);
        let rp = c.witness("grc-rp2018").unwrap();
        assert_eq!(rp.license, "CC0");
        assert!(c.witness("nkjv").is_none());
        assert_eq!(c.witness_label("greek-bible"), "Greek Bible");
        assert_eq!(c.concrete_witnesses("english-bible").len(), 2);
        assert!(c.knows_witness("greek-bible") && !c.knows_witness("NKJV"));
    }

    #[test]
    fn chapter_counts_and_lexicon_source() {
        let (_d, c) = fixture();
        assert_eq!(c.chapter_count("John"), Some(21));
        assert_eq!(c.chapter_count("Nope"), None);
        assert_eq!(c.lexicon_source().unwrap().license, "CC-BY-SA");
    }
}
