#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_telemetry::{redact, RedactRules};
use serde_json::json;

#[test]
fn default_rules_replace_user_text_with_length() {
    let v = json!({ "title": "Psalm", "note": "my private thought", "body": "abc" });
    let out = redact(&v, &RedactRules::default());
    assert_eq!(out["title"], "Psalm");
    assert_eq!(out["note"], "[redacted len=18]");
    assert_eq!(out["body"], "[redacted len=3]");
}

#[test]
fn default_rules_match_keys_case_insensitively_and_by_substring() {
    let v = json!({ "userNote": "hi", "Annotation": "x", "text_user": "yo", "free_text": "z" });
    let out = redact(&v, &RedactRules::default());
    assert_eq!(out["userNote"], "[redacted len=2]");
    assert_eq!(out["Annotation"], "[redacted len=1]");
    assert_eq!(out["text_user"], "[redacted len=2]");
    assert_eq!(out["free_text"], "[redacted len=1]");
}

#[test]
fn verses_are_reduced_to_a_count_everywhere() {
    let v = json!({
        "screen": "reader",
        "reader": { "verses": [ "In the beginning", "God created" ] },
        "list": [ { "verses": ["x"] } ]
    });
    let out = redact(&v, &RedactRules::default());
    assert_eq!(out["screen"], "reader");
    assert_eq!(out["reader"]["verses"], 2);
    assert_eq!(out["list"][0]["verses"], 1);
    assert!(!out.to_string().contains("beginning"));
}

#[test]
fn non_matching_values_pass_through_unchanged() {
    let v = json!({ "count": 4, "nested": { "ok": true, "items": [1, "two"] } });
    let out = redact(&v, &RedactRules::default());
    assert_eq!(out, v);
}

#[test]
fn custom_rules_replace_the_defaults() {
    let rules = RedactRules {
        replace_keys: vec!["secret".into()],
        count_keys: vec![],
    };
    let v = json!({ "note": "kept", "secret": "gone" });
    let out = redact(&v, &rules);
    assert_eq!(out["note"], "kept");
    assert_eq!(out["secret"], "[redacted len=4]");
}
