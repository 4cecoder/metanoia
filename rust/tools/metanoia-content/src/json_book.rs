//! Per-book JSON loader: a port of `load_json_book` and the file-selection
//! logic in `import_web.py` (`Books.json` order, else sorted `*.json` scan).

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::error::{io_err, ContentError, Result};
use crate::usfm::Verse;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookEntry {
    pub name: String,
    pub chapters: Vec<JsonChapter>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonChapter {
    pub chapter: u32,
    pub verses: Vec<Verse>,
}

fn json_err(path: &Path, message: impl Into<String>) -> ContentError {
    ContentError::Json {
        path: path.display().to_string(),
        message: message.into(),
    }
}

/// Python `int(x)` for the JSON shapes the importer accepts.
fn py_int(value: &Value, path: &Path, context: &str) -> Result<u32> {
    let parsed = match value {
        Value::Number(n) => n.as_f64().map(|f| f.trunc() as i64),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    };
    parsed
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| ContentError::InvalidNumber {
            context: format!("{context} ({})", path.display()),
            value: value.to_string(),
        })
}

/// Python `str(txt).strip()` for string or numeric text; other shapes are skipped.
fn text_of(value: &Value) -> Option<String> {
    let text = match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

pub fn load_json_book(path: &Path) -> Result<BookEntry> {
    let raw = std::fs::read_to_string(path).map_err(io_err(path))?;
    let data: Value = serde_json::from_str(&raw).map_err(|e| json_err(path, e.to_string()))?;
    let obj = data
        .as_object()
        .ok_or_else(|| json_err(path, "top-level value is not an object"))?;

    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name = ["book", "englishName"]
        .iter()
        .filter_map(|k| obj.get(*k).and_then(Value::as_str))
        .find(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or(stem);

    let mut chapters = Vec::new();
    for ch in obj
        .get("chapters")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
    {
        let Some(ch_obj) = ch.as_object() else {
            continue;
        };
        let mut verses = Vec::new();
        for v in ch_obj
            .get("verses")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[])
        {
            let Some(v_obj) = v.as_object() else {
                continue;
            };
            let Some(text) = v_obj.get("text").and_then(text_of) else {
                continue;
            };
            let vnum = match v_obj.get("verse") {
                Some(value) => value,
                None => v_obj
                    .get("number")
                    .ok_or_else(|| ContentError::MissingField {
                        path: path.display().to_string(),
                        field: "verse",
                    })?,
            };
            verses.push(Verse {
                verse: py_int(vnum, path, "verse")?,
                text,
            });
        }
        if !verses.is_empty() {
            let cnum = ch_obj
                .get("chapter")
                .ok_or_else(|| ContentError::MissingField {
                    path: path.display().to_string(),
                    field: "chapter",
                })?;
            chapters.push(JsonChapter {
                chapter: py_int(cnum, path, "chapter")?,
                verses,
            });
        }
    }
    Ok(BookEntry { name, chapters })
}

/// Files to import from a per-book directory, in import order.
pub fn book_files(dir: &Path) -> Result<Vec<PathBuf>> {
    if !dir.is_dir() {
        return Err(ContentError::NotADirectory(dir.display().to_string()));
    }
    let books_json = dir.join("Books.json");
    if books_json.exists() {
        let raw = std::fs::read_to_string(&books_json).map_err(io_err(&books_json))?;
        let names: Vec<String> =
            serde_json::from_str(&raw).map_err(|e| json_err(&books_json, e.to_string()))?;
        return Ok(names
            .iter()
            .map(|n| dir.join(format!("{}.json", n.replace(' ', ""))))
            .collect());
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(io_err(dir))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file())
        .filter(|p| {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned());
            name.is_some_and(|n| {
                n.ends_with(".json") && !n.starts_with('.') && n.to_lowercase() != "books.json"
            })
        })
        .collect();
    files.sort();
    Ok(files)
}
