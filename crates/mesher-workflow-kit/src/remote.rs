// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! The answer of a remote MCP tool, as a step gets it.
//!
//! mesher puts a tool's `structuredContent` in `step.result` when there is
//! one. Otherwise it puts the tool's text blocks there, joined into one
//! string and not parsed: JSON from most tools (GitHub's, AgentRQ's), and
//! prose from some writes. A tool error (`isError`), or a connector that
//! still needs a sign-in, fails the call instead, so the run goes to its
//! catch step. [`payload`] reads all of these, and also the raw MCP forms
//! (a `content` array, an `isError` answer) a test or another host may hand
//! over.

use mesher_sdk::workflow::Failure;
use serde_json::Value;

/// What the tool answered, as JSON where it holds JSON.
///
/// # Errors
///
/// A [`Failure`] when the tool answered with an error (`isError: true`),
/// carrying the error's text.
pub fn payload(result: &Value) -> Result<Value, Failure> {
    if let Value::Object(map) = result {
        let failed = map.get("isError").and_then(Value::as_bool) == Some(true);
        if failed {
            let why = map.get("content").map_or_else(String::new, joined);
            return Err(Failure::new(format!("the tool failed: {why}")));
        }
        if let Some(structured) = map.get("structuredContent").filter(|v| !v.is_null()) {
            return Ok(structured.clone());
        }
        if let Some(content @ Value::Array(_)) = map.get("content") {
            return Ok(parse_text(&joined(content)));
        }
    }
    Ok(match result {
        Value::String(text) => parse_text(text),
        other => other.clone(),
    })
}

/// What the tool answered, as text: a string as it is, anything else as
/// JSON.
///
/// # Errors
///
/// As [`payload`].
pub fn text(result: &Value) -> Result<String, Failure> {
    Ok(match payload(result)? {
        Value::String(text) => text,
        other => other.to_string(),
    })
}

/// The text of the text blocks in `content`, one after the other.
fn joined(content: &Value) -> String {
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|block| block.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `text` as JSON when it is JSON, else as a string.
fn parse_text(text: &str) -> Value {
    serde_json::from_str(text.trim()).unwrap_or_else(|_| Value::String(text.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_every_form_of_an_answer() {
        let want = json!({"id": "x"});
        let text_block = json!({"content": [{"type": "text", "text": "{\"id\": \"x\"}"}]});
        assert_eq!(payload(&text_block).unwrap(), want);
        let structured = json!({"content": [], "structuredContent": {"id": "x"}});
        assert_eq!(payload(&structured).unwrap(), want);
        let null_structured =
            json!({"structuredContent": null, "content": [{"type": "text", "text": "done"}]});
        assert_eq!(payload(&null_structured).unwrap(), json!("done"));
        assert_eq!(payload(&json!("{\"id\": \"x\"}")).unwrap(), want);
        assert_eq!(payload(&json!("plain")).unwrap(), json!("plain"));
        assert_eq!(payload(&want).unwrap(), want);
        assert_eq!(payload(&json!([1])).unwrap(), json!([1]));
        let two = json!({"content": [{"type": "text", "text": "a"}, {"type": "image"}, {"type": "text", "text": "b"}]});
        assert_eq!(payload(&two).unwrap(), json!("a\nb"));
    }

    #[test]
    fn a_tool_error_is_a_failure() {
        let failed = json!({"isError": true, "content": [{"type": "text", "text": "not found"}]});
        assert_eq!(
            payload(&failed).unwrap_err().message(),
            "the tool failed: not found"
        );
        let bare = json!({"isError": true});
        assert_eq!(payload(&bare).unwrap_err().message(), "the tool failed: ");
        assert!(text(&failed).is_err());
        let not_failed = json!({"isError": false, "content": [{"type": "text", "text": "ok"}]});
        assert_eq!(text(&not_failed).unwrap(), "ok");
    }

    #[test]
    fn text_is_a_string_or_json() {
        assert_eq!(text(&json!({"a": 1})).unwrap(), r#"{"a":1}"#);
        assert_eq!(text(&json!("log line")).unwrap(), "log line");
    }
}
