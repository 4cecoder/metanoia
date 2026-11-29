//! OpenAI-compatible `chat/completions` client used by the optional study features.
//!
//! The endpoint is user configured (`settings.llm_endpoint`, for example a local Ollama at
//! `http://127.0.0.1:11434/v1`). An empty endpoint turns the feature off: `LlmClient::new`
//! returns `None` and nothing touches the network.

use std::time::Duration;

use serde_json::{json, Value};
use thiserror::Error;

/// Upper bound for one completion. Local CPU inference can be slow.
const TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Debug, Error, PartialEq, Eq)]
pub enum LlmError {
    #[error("could not reach the LLM endpoint: {0}")]
    Transport(String),
    #[error("the LLM endpoint answered with HTTP {0}")]
    Status(u16),
    #[error("unexpected LLM reply: {0}")]
    Parse(String),
}

/// A configured client. Cheap to clone; holds no connection between calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmClient {
    url: String,
    model: String,
}

impl LlmClient {
    /// `None` when the endpoint is blank (feature off).
    pub fn new(endpoint: &str, model: &str) -> Option<Self> {
        let endpoint = endpoint.trim();
        if endpoint.is_empty() {
            return None;
        }
        Some(Self {
            url: chat_completions_url(endpoint),
            model: model.trim().to_string(),
        })
    }

    /// The URL a request is posted to.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Sends one system + user exchange and returns the assistant text.
    pub fn chat(&self, system: &str, user: &str) -> Result<String, LlmError> {
        let client = reqwest::blocking::Client::builder()
            .timeout(TIMEOUT)
            .no_proxy()
            .build()
            .map_err(|e| LlmError::Transport(e.to_string()))?;
        let response = client
            .post(&self.url)
            .json(&request_body(&self.model, system, user))
            .send()
            .map_err(|e| LlmError::Transport(e.to_string()))?;
        let status = response.status();
        if !status.is_success() {
            return Err(LlmError::Status(status.as_u16()));
        }
        let text = response
            .text()
            .map_err(|e| LlmError::Transport(e.to_string()))?;
        parse_reply(&text)
    }
}

/// `<base>/chat/completions`, accepting a base with or without a trailing slash or the suffix.
pub fn chat_completions_url(endpoint: &str) -> String {
    let base = endpoint.trim().trim_end_matches('/');
    if base.ends_with("/chat/completions") {
        base.to_string()
    } else {
        format!("{base}/chat/completions")
    }
}

/// Request payload: low temperature, non-streaming.
pub fn request_body(model: &str, system: &str, user: &str) -> Value {
    json!({
        "model": model,
        "temperature": 0.2,
        "stream": false,
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": user },
        ],
    })
}

/// Extracts `choices[0].message.content` from a completion response body.
pub fn parse_reply(body: &str) -> Result<String, LlmError> {
    let value: Value = serde_json::from_str(body).map_err(|e| LlmError::Parse(e.to_string()))?;
    let content = value
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .ok_or_else(|| LlmError::Parse("no choices[0].message.content".to_string()))?
        .trim();
    if content.is_empty() {
        return Err(LlmError::Parse("empty completion".to_string()));
    }
    Ok(content.to_string())
}

/// System prompt for a chapter summary.
pub const SUMMARY_SYSTEM: &str = "You are a careful Bible study assistant. Summarise the passage in plain English in at most eight sentences. Do not invent details that are not in the text.";

/// System prompt for a verse study.
pub const VERSE_SYSTEM: &str = "You are a careful Bible study assistant. Explain the verse: its context, key terms and how it connects to the rest of Scripture. Keep it under 200 words.";

/// System prompt for a single word study.
pub const WORD_SYSTEM: &str = "You are a careful Bible study assistant. Explain the original-language word: its lemma, range of meaning and how the verse uses it. Keep it under 150 words.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_endpoint_turns_the_feature_off() {
        assert!(LlmClient::new("", "m").is_none());
        assert!(LlmClient::new("   ", "m").is_none());
    }

    #[test]
    fn url_accepts_base_with_or_without_slash_and_completions_suffix() {
        assert_eq!(
            chat_completions_url("http://h:1/v1"),
            "http://h:1/v1/chat/completions"
        );
        assert_eq!(
            chat_completions_url("http://h:1/v1/"),
            "http://h:1/v1/chat/completions"
        );
        assert_eq!(
            chat_completions_url("http://h:1/v1/chat/completions"),
            "http://h:1/v1/chat/completions"
        );
    }

    #[test]
    fn request_has_system_and_user_messages() {
        let body = request_body("qwen", "sys", "usr");
        assert_eq!(body["model"], "qwen");
        assert_eq!(body["stream"], false);
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][0]["content"], "sys");
        assert_eq!(body["messages"][1]["role"], "user");
        assert_eq!(body["messages"][1]["content"], "usr");
    }

    #[test]
    fn parse_reply_reads_first_choice_and_trims() {
        let body =
            r#"{"choices":[{"message":{"role":"assistant","content":"  In the beginning.  "}}]}"#;
        assert_eq!(parse_reply(body).unwrap(), "In the beginning.");
    }

    #[test]
    fn parse_reply_rejects_missing_or_empty_content() {
        assert!(matches!(parse_reply("{}"), Err(LlmError::Parse(_))));
        let empty = r#"{"choices":[{"message":{"content":"   "}}]}"#;
        assert!(matches!(parse_reply(empty), Err(LlmError::Parse(_))));
        assert!(matches!(parse_reply("not json"), Err(LlmError::Parse(_))));
    }
}
