use serde_json::Value;

/// Rules for scrubbing snapshots before they are written to disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedactRules {
    /// Case-insensitive key substrings. A matching value becomes `"[redacted len=N]"`.
    pub replace_keys: Vec<String>,
    /// Case-insensitive key substrings. A matching array or object becomes its element count,
    /// and any other value becomes `"[omitted]"`. Used for verse text.
    pub count_keys: Vec<String>,
}

impl Default for RedactRules {
    fn default() -> Self {
        Self {
            replace_keys: [
                "note",
                "annotation",
                "text_user",
                "body",
                "content",
                "free_text",
            ]
            .map(String::from)
            .to_vec(),
            count_keys: vec!["verses".into()],
        }
    }
}

/// Returns a copy of `value` with every matching key redacted, recursively.
pub fn redact(value: &Value, rules: &RedactRules) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, v)| {
                    let lower = key.to_ascii_lowercase();
                    let matches = |patterns: &[String]| {
                        patterns
                            .iter()
                            .any(|p| lower.contains(&p.to_ascii_lowercase()))
                    };
                    let out = if matches(&rules.count_keys) {
                        count_only(v)
                    } else if matches(&rules.replace_keys) {
                        Value::String(format!("[redacted len={}]", length_of(v)))
                    } else {
                        redact(v, rules)
                    };
                    (key.clone(), out)
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(|v| redact(v, rules)).collect()),
        other => other.clone(),
    }
}

fn count_only(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::from(u64::try_from(items.len()).unwrap_or(u64::MAX)),
        Value::Object(map) => Value::from(u64::try_from(map.len()).unwrap_or(u64::MAX)),
        _ => Value::String("[omitted]".into()),
    }
}

fn length_of(value: &Value) -> usize {
    match value {
        Value::String(s) => s.chars().count(),
        other => other.to_string().chars().count(),
    }
}
