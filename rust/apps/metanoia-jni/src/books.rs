//! The book list for the picker, read from the content shards (`metanoia-db`), so the
//! Kotlin side keeps no copy of the canon. Order and sections come from the core.

use std::path::Path;

use metanoia_db::corpus::{CanonFilter, Corpus};
use serde_json::{json, Value};

use crate::error::JniError;

/// `[{"id","title","section","chapters"}, ...]` in the canon's order (Orthodox by
/// default, deuterocanon as "Anagignoskomena"). Chapter counts are the maximum across
/// all witnesses, so a book one witness lacks is still listed; the reader shows
/// "Not in <witness>" for it.
pub fn list(content_dir: &Path, canon: &str) -> Result<Value, JniError> {
    let corpus = Corpus::open(content_dir).map_err(|e| JniError::Init(e.to_string()))?;
    let books = corpus
        .books(CanonFilter::from_name(canon), &[])
        .map_err(|e| JniError::Runtime(e.to_string()))?;
    Ok(Value::Array(
        books
            .into_iter()
            .map(|b| {
                json!({
                    "id": b.work,
                    "title": b.title,
                    "section": b.section.label(),
                    "chapters": b.chapters,
                })
            })
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn lists_books_with_sections_and_chapters() -> TestResult {
        let dir = std::env::temp_dir().join(format!("metanoia-jni-books-{}", std::process::id()));
        metanoia_db::corpus::fixture::write_fixture(&dir)?;
        let v = list(&dir, "orthodox")?;
        let arr = v.as_array().ok_or("not an array")?;
        assert!(!arr.is_empty());
        for b in arr {
            assert!(b["id"].is_string() && b["title"].is_string());
            assert!(b["section"].is_string());
            assert!(b["chapters"].as_u64().is_some_and(|n| n >= 1));
        }
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn missing_dir_is_an_error_not_a_panic() {
        assert!(list(Path::new("/nonexistent/metanoia"), "orthodox").is_err());
    }
}
