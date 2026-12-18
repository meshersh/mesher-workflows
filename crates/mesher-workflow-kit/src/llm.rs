// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! One prompt to whichever model the settings choose, and its answer.
//!
//! `/llm/provider` picks the connector (`anthropic`, `openai`,
//! `google-vertex-key` or `google-vertex`; `anthropic` when unset) and
//! `/llm/model` the model (the connector's default when unset). A
//! [`Prompt`] with a JSON schema asks each connector for schema-constrained
//! JSON, which every one of them supports and answers parsed, in `json`.
//!
//! ```
//! use mesher_workflow_kit::{Settings, llm};
//! use serde_json::json;
//!
//! let settings = json!({"llm": {"provider": "openai"}});
//! let prompt = llm::Prompt::new("You triage bugs.", "Is this a bug?")
//!     .json("verdict", json!({"type": "object"}));
//! let call = llm::request(&Settings::new(&settings), &prompt).unwrap();
//! assert_eq!((call.connector.as_str(), call.tool.as_str()), ("openai", "createResponse"));
//! ```

use mesher_sdk::workflow::Failure;
use serde_json::{Map, Value, json};

use crate::{Call, Settings};

/// A model connector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    /// `anthropic.createMessage`.
    Anthropic,
    /// `openai.createResponse`.
    OpenAi,
    /// `google-vertex-key.generateContent`.
    VertexKey,
    /// `google-vertex.generateContent`.
    Vertex,
}

/// The provider names `/llm/provider` takes.
pub const PROVIDERS: [&str; 4] = ["anthropic", "openai", "google-vertex-key", "google-vertex"];

impl Provider {
    /// The provider named `name`, one of [`PROVIDERS`].
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "anthropic" => Some(Self::Anthropic),
            "openai" => Some(Self::OpenAi),
            "google-vertex-key" => Some(Self::VertexKey),
            "google-vertex" => Some(Self::Vertex),
            _ => None,
        }
    }

    /// The provider `/llm/provider` names, else [`Provider::Anthropic`].
    ///
    /// # Errors
    ///
    /// A [`Failure`] when the setting names no provider.
    pub fn from_settings(settings: &Settings<'_>) -> Result<Self, Failure> {
        let name: String = settings.or("/llm/provider", "anthropic".to_owned())?;
        Self::from_name(&name).ok_or_else(|| {
            Failure::new(format!(
                "setting /llm/provider: {name:?} is not one of {}",
                PROVIDERS.join(", ")
            ))
        })
    }

    /// The connector's name.
    #[must_use]
    pub fn connector(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenAi => "openai",
            Self::VertexKey => "google-vertex-key",
            Self::Vertex => "google-vertex",
        }
    }

    /// The tool that answers a prompt.
    #[must_use]
    pub fn tool(self) -> &'static str {
        match self {
            Self::Anthropic => "createMessage",
            Self::OpenAi => "createResponse",
            Self::VertexKey | Self::Vertex => "generateContent",
        }
    }
}

/// A prompt: who the model is, what to answer, and in what shape.
#[derive(Debug, Clone, PartialEq)]
pub struct Prompt {
    system: String,
    user: String,
    schema: Option<(String, Value)>,
    max_tokens: Option<u32>,
}

impl Prompt {
    /// A prompt with a system prompt and a user message.
    #[must_use]
    pub fn new(system: impl Into<String>, prompt: impl Into<String>) -> Self {
        Self {
            system: system.into(),
            user: prompt.into(),
            schema: None,
            max_tokens: None,
        }
    }

    /// Asks for JSON matching `schema`, called `name`. Write the schema the
    /// strictest connector takes: every property required and
    /// `additionalProperties: false` on each object, no `oneOf`.
    #[must_use]
    pub fn json(mut self, name: &str, schema: Value) -> Self {
        self.schema = Some((name.to_owned(), schema));
        self
    }

    /// Bounds the answer to `max_tokens` output tokens.
    #[must_use]
    pub fn max_tokens(mut self, max_tokens: u32) -> Self {
        self.max_tokens = Some(max_tokens);
        self
    }
}

/// The call that sends `prompt` to the provider and model the settings
/// choose.
///
/// # Errors
///
/// A [`Failure`] when `/llm/provider` or `/llm/model` is wrong.
pub fn request(settings: &Settings<'_>, prompt: &Prompt) -> Result<Call, Failure> {
    let provider = Provider::from_settings(settings)?;
    let model: Option<String> = settings.get("/llm/model")?;
    Ok(build(provider, model.as_deref(), prompt))
}

/// The call that sends `prompt` to `provider`, with `model` or its default.
#[must_use]
pub fn build(provider: Provider, model: Option<&str>, prompt: &Prompt) -> Call {
    let (system_key, max_key) = match provider {
        Provider::Anthropic => ("system", "maxTokens"),
        Provider::OpenAi => ("instructions", "maxOutputTokens"),
        Provider::VertexKey | Provider::Vertex => ("systemInstruction", "maxOutputTokens"),
    };
    let mut input = Map::new();
    input.insert("prompt".into(), json!(prompt.user));
    input.insert(system_key.into(), json!(prompt.system));
    if let Some(model) = model {
        input.insert("model".into(), json!(model));
    }
    if let Some(max) = prompt.max_tokens {
        input.insert(max_key.into(), json!(max));
    }
    if let Some((name, schema)) = &prompt.schema {
        let schema = match provider {
            Provider::OpenAi => json!({"name": name, "schema": schema, "strict": true}),
            _ => schema.clone(),
        };
        input.insert("jsonSchema".into(), schema);
    }
    Call::new(provider.connector(), provider.tool(), Value::Object(input))
}

/// The answer's text.
///
/// # Errors
///
/// A [`Failure`] when the model declined, was blocked or failed.
pub fn parse_text(result: &Value) -> Result<String, Failure> {
    refused(result)?;
    Ok(result
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned())
}

/// The answer as JSON: the connector's parsed `json`, else its text read as
/// JSON (in a code fence or not).
///
/// # Errors
///
/// A [`Failure`] when the model declined, or its answer is not JSON.
pub fn parse_json(result: &Value) -> Result<Value, Failure> {
    if let Some(parsed) = result.get("json").filter(|v| !v.is_null()) {
        refused(result)?;
        return Ok(parsed.clone());
    }
    let text = parse_text(result)?;
    serde_json::from_str(unfenced(&text)).map_err(|err| {
        Failure::new(format!("the model's answer is not JSON: {err}"))
            .summary("The model did not answer with JSON")
    })
}

/// `text` without a surrounding markdown code fence.
fn unfenced(text: &str) -> &str {
    let text = text.trim();
    let Some(rest) = text.strip_prefix("```") else {
        return text;
    };
    let body = rest.split_once('\n').map_or("", |(_, body)| body);
    body.trim_end().strip_suffix("```").unwrap_or(body).trim()
}

/// A [`Failure`] when the answer says the model declined, was blocked, or
/// failed.
fn refused(result: &Value) -> Result<(), Failure> {
    let text = |key: &str| {
        result
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let why = if result.get("stopReason").and_then(Value::as_str) == Some("refusal") {
        Some("the model declined to answer".to_owned())
    } else if let Some(refusal) = text("refusal") {
        Some(format!("the model declined: {refusal}"))
    } else if result.get("status").and_then(Value::as_str) == Some("failed") {
        Some(format!(
            "the model failed: {}",
            text("error").unwrap_or("no reason given")
        ))
    } else {
        result
            .pointer("/blockReason/blockReason")
            .and_then(Value::as_str)
            .map(|reason| format!("the prompt was blocked: {reason}"))
    };
    match why {
        Some(why) => Err(Failure::new(why).summary("The model gave no answer")),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prompt() -> Prompt {
        Prompt::new("sys", "hi")
            .json("answer", json!({"type": "object"}))
            .max_tokens(100)
    }

    #[test]
    fn names_every_provider() {
        for name in PROVIDERS {
            let provider = Provider::from_name(name).unwrap();
            assert_eq!(provider.connector(), name);
        }
        assert_eq!(Provider::from_name("mistral"), None);
        assert_eq!(Provider::Vertex.tool(), "generateContent");
    }

    #[test]
    fn reads_the_provider_from_settings() {
        let empty = json!({});
        assert_eq!(
            Provider::from_settings(&Settings::new(&empty)).unwrap(),
            Provider::Anthropic
        );
        let wrong = json!({"llm": {"provider": "mistral"}});
        assert_eq!(
            request(&Settings::new(&wrong), &prompt())
                .unwrap_err()
                .message(),
            "setting /llm/provider: \"mistral\" is not one of anthropic, openai, google-vertex-key, google-vertex"
        );
        let not_text = json!({"llm": {"provider": 3}});
        assert!(Provider::from_settings(&Settings::new(&not_text)).is_err());
        let bad_model = json!({"llm": {"model": 3}});
        assert!(request(&Settings::new(&bad_model), &prompt()).is_err());
    }

    #[test]
    fn builds_each_connector_s_input() {
        let s = json!({"llm": {"provider": "anthropic", "model": "claude-sonnet-5-5"}});
        let call = request(&Settings::new(&s), &prompt()).unwrap();
        assert_eq!(call.tool, "createMessage");
        assert_eq!(
            call.input,
            json!({"prompt": "hi", "system": "sys", "model": "claude-sonnet-5-5", "maxTokens": 100, "jsonSchema": {"type": "object"}})
        );
        let call = build(Provider::OpenAi, None, &prompt());
        assert_eq!(
            call.input,
            json!({"prompt": "hi", "instructions": "sys", "maxOutputTokens": 100,
                   "jsonSchema": {"name": "answer", "schema": {"type": "object"}, "strict": true}})
        );
        let call = build(Provider::VertexKey, None, &Prompt::new("sys", "hi"));
        assert_eq!(call.connector, "google-vertex-key");
        assert_eq!(
            call.input,
            json!({"prompt": "hi", "systemInstruction": "sys"})
        );
        let call = build(Provider::Vertex, Some("gemini"), &prompt());
        assert_eq!(call.input["maxOutputTokens"], 100);
        assert_eq!(call.input["jsonSchema"], json!({"type": "object"}));
    }

    #[test]
    fn parses_json_answers() {
        assert_eq!(
            parse_json(&json!({"json": {"a": 1}, "text": "{}"})).unwrap(),
            json!({"a": 1})
        );
        assert_eq!(
            parse_json(&json!({"json": null, "text": "{\"a\": 2}"})).unwrap(),
            json!({"a": 2})
        );
        assert_eq!(
            parse_json(&json!({"text": "```json\n{\"a\": 3}\n```"})).unwrap(),
            json!({"a": 3})
        );
        assert_eq!(
            parse_json(&json!({"text": "```\n[1]```"})).unwrap(),
            json!([1])
        );
        assert_eq!(unfenced("```"), "");
        assert_eq!(unfenced("```json\n{}"), "{}");
        let err = parse_json(&json!({"text": "sure!"})).unwrap_err();
        assert!(err.message().starts_with("the model's answer is not JSON"));
        assert!(parse_json(&json!({"refusal": "no"})).is_err());
        let refused = json!({"json": {"a": 1}, "stopReason": "refusal"});
        assert_eq!(
            parse_json(&refused).unwrap_err().message(),
            "the model declined to answer"
        );
    }

    #[test]
    fn says_why_there_is_no_answer() {
        assert_eq!(parse_text(&json!({"text": "ok"})).unwrap(), "ok");
        assert_eq!(parse_text(&json!({})).unwrap(), "");
        assert_eq!(
            parse_text(&json!({"text": "ok", "refusal": ""})).unwrap(),
            "ok"
        );
        let cases = [
            (
                json!({"stopReason": "refusal"}),
                "the model declined to answer",
            ),
            (json!({"refusal": "no"}), "the model declined: no"),
            (
                json!({"status": "failed", "error": "rate_limit: slow down"}),
                "the model failed: rate_limit: slow down",
            ),
            (
                json!({"status": "failed"}),
                "the model failed: no reason given",
            ),
            (
                json!({"blockReason": {"blockReason": "SAFETY"}}),
                "the prompt was blocked: SAFETY",
            ),
        ];
        for (result, why) in cases {
            let err = parse_text(&result).unwrap_err();
            assert_eq!(err.message(), why);
            assert_eq!(
                mesher_sdk::workflow::answer(Err(err))["summary"],
                "The model gave no answer"
            );
        }
    }
}
