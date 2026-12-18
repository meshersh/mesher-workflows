// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! Decisions: `check` (yes or no), `classify` (one of some options) and
//! `score` (a level of a rubric), on `typesafe-jev` or `openai-decisions` as
//! `/decide/provider` says (`typesafe-jev` when unset), with `/decide/model`
//! when set.
//!
//! The two connectors take their arguments differently; the builders here
//! take one shape and write each connector's, and the parsers read both
//! answers.

use mesher_sdk::workflow::Failure;
use serde_json::{Map, Value, json};

use crate::{Call, Settings};

/// A decision connector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    /// `typesafe-jev`.
    Jev,
    /// `openai-decisions`.
    OpenAiDecisions,
}

/// The provider names `/decide/provider` takes.
pub const PROVIDERS: [&str; 2] = ["typesafe-jev", "openai-decisions"];

impl Provider {
    /// The provider named `name`, one of [`PROVIDERS`].
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "typesafe-jev" => Some(Self::Jev),
            "openai-decisions" => Some(Self::OpenAiDecisions),
            _ => None,
        }
    }

    /// The connector's name.
    #[must_use]
    pub fn connector(self) -> &'static str {
        match self {
            Self::Jev => "typesafe-jev",
            Self::OpenAiDecisions => "openai-decisions",
        }
    }
}

/// The provider and model the settings choose.
fn chosen(settings: &Settings<'_>) -> Result<(Provider, Option<String>), Failure> {
    let name: String = settings.or("/decide/provider", "typesafe-jev".to_owned())?;
    let provider = Provider::from_name(&name).ok_or_else(|| {
        Failure::new(format!(
            "setting /decide/provider: {name:?} is not one of {}",
            PROVIDERS.join(", ")
        ))
    })?;
    Ok((provider, settings.get("/decide/model")?))
}

/// The input every decision shares: the evidence and the model.
fn base(provider: Provider, model: Option<String>, evidence: &Value) -> Map<String, Value> {
    let mut input = Map::new();
    match (provider, evidence) {
        (Provider::Jev, _) => {
            input.insert("state".into(), evidence.clone());
        }
        (Provider::OpenAiDecisions, Value::String(text)) => {
            input.insert("input".into(), json!(text));
        }
        (Provider::OpenAiDecisions, Value::Object(_)) => {
            input.insert("json".into(), evidence.clone());
        }
        (Provider::OpenAiDecisions, other) => {
            input.insert("json".into(), json!({"evidence": other}));
        }
    }
    if let Some(model) = model {
        input.insert("model".into(), json!(model));
    }
    input
}

/// Asks whether `question` holds of `evidence` (text or JSON).
///
/// # Errors
///
/// A [`Failure`] when `/decide/provider` or `/decide/model` is wrong.
pub fn check(settings: &Settings<'_>, question: &str, evidence: &Value) -> Result<Call, Failure> {
    let (provider, model) = chosen(settings)?;
    let mut input = base(provider, model, evidence);
    input.insert("question".into(), json!(question));
    Ok(Call::new(
        provider.connector(),
        "check",
        Value::Object(input),
    ))
}

/// Asks which of `options` (a name and what it means, each) fits
/// `evidence`.
///
/// # Errors
///
/// As [`check`].
pub fn classify(
    settings: &Settings<'_>,
    question: &str,
    options: &[(&str, &str)],
    evidence: &Value,
) -> Result<Call, Failure> {
    let (provider, model) = chosen(settings)?;
    let mut input = base(provider, model, evidence);
    match provider {
        Provider::Jev => {
            let options: Map<String, Value> = options
                .iter()
                .map(|(name, meaning)| ((*name).to_owned(), json!(meaning)))
                .collect();
            input.insert("instructions".into(), json!(question));
            input.insert("options".into(), Value::Object(options));
        }
        Provider::OpenAiDecisions => {
            let choices: Vec<Value> = options
                .iter()
                .map(|(name, meaning)| json!({"value": name, "description": meaning}))
                .collect();
            input.insert("question".into(), json!(question));
            input.insert("choices".into(), json!(choices));
        }
    }
    Ok(Call::new(
        provider.connector(),
        "classify",
        Value::Object(input),
    ))
}

/// Asks which of `levels`, lowest first, `evidence` is at.
///
/// # Errors
///
/// As [`check`].
pub fn score(
    settings: &Settings<'_>,
    question: &str,
    levels: &[&str],
    evidence: &Value,
) -> Result<Call, Failure> {
    let (provider, model) = chosen(settings)?;
    let mut input = base(provider, model, evidence);
    let key = match provider {
        Provider::Jev => "instructions",
        Provider::OpenAiDecisions => "question",
    };
    input.insert(key.into(), json!(question));
    input.insert("levels".into(), json!(levels));
    Ok(Call::new(
        provider.connector(),
        "score",
        Value::Object(input),
    ))
}

/// The answer of [`classify`].
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    /// The option chosen.
    pub choice: String,
    /// How sure, 0 to 1.
    pub confidence: f64,
}

/// The probability that the question of [`check`] holds.
///
/// # Errors
///
/// A [`Failure`] when the model declined or the answer has no probability.
pub fn parse_check(result: &Value) -> Result<f64, Failure> {
    number(result, "probability")
}

/// The option [`classify`] chose.
///
/// # Errors
///
/// A [`Failure`] when the model declined or the answer has no choice.
pub fn parse_classify(result: &Value) -> Result<Choice, Failure> {
    declined(result)?;
    let choice = match result.get("choice") {
        Some(Value::String(choice)) => choice.clone(),
        Some(Value::Bool(choice)) => choice.to_string(),
        _ => return Err(no_answer("choice")),
    };
    let confidence = result
        .get("confidence")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    Ok(Choice { choice, confidence })
}

/// The level [`score`] gave, 0 for the lowest; it may fall between levels.
///
/// # Errors
///
/// A [`Failure`] when the model declined or the answer has no score.
pub fn parse_score(result: &Value) -> Result<f64, Failure> {
    number(result, "score")
}

fn number(result: &Value, key: &str) -> Result<f64, Failure> {
    declined(result)?;
    result
        .get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| no_answer(key))
}

fn declined(result: &Value) -> Result<(), Failure> {
    if result.get("refused").and_then(Value::as_bool) == Some(true) {
        return Err(Failure::new("the decision model declined to answer")
            .summary("The decision model declined to answer"));
    }
    Ok(())
}

fn no_answer(key: &str) -> Failure {
    Failure::new(format!("the decision has no {key}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jev() -> Value {
        json!({})
    }

    fn decisions() -> Value {
        json!({"decide": {"provider": "openai-decisions", "model": "gpt-6-luna"}})
    }

    #[test]
    fn names_both_providers() {
        for name in PROVIDERS {
            assert_eq!(Provider::from_name(name).unwrap().connector(), name);
        }
        assert_eq!(Provider::from_name("x"), None);
        let wrong = json!({"decide": {"provider": "x"}});
        assert_eq!(
            check(&Settings::new(&wrong), "q", &json!("e"))
                .unwrap_err()
                .message(),
            "setting /decide/provider: \"x\" is not one of typesafe-jev, openai-decisions"
        );
        let bad_model = json!({"decide": {"model": 1}});
        assert!(check(&Settings::new(&bad_model), "q", &json!("e")).is_err());
    }

    #[test]
    fn a_wrong_setting_stops_every_decision() {
        let wrong = json!({"decide": {"provider": 3}});
        let s = Settings::new(&wrong);
        assert!(check(&s, "q", &json!("e")).is_err());
        assert!(classify(&s, "q", &[("a", "b")], &json!("e")).is_err());
        assert!(score(&s, "q", &["a"], &json!("e")).is_err());
    }

    #[test]
    fn builds_jev_inputs() {
        let s = jev();
        let s = Settings::new(&s);
        let call = check(&s, "Is it a bug?", &json!({"title": "x"})).unwrap();
        assert_eq!(call.connector, "typesafe-jev");
        assert_eq!(
            call.input,
            json!({"state": {"title": "x"}, "question": "Is it a bug?"})
        );
        let call = classify(
            &s,
            "What kind?",
            &[("bug", "broken"), ("feature", "new")],
            &json!("t"),
        )
        .unwrap();
        assert_eq!(
            call.input,
            json!({"state": "t", "instructions": "What kind?", "options": {"bug": "broken", "feature": "new"}})
        );
        let call = score(&s, "How bad?", &["low", "high"], &json!("t")).unwrap();
        assert_eq!(call.tool, "score");
        assert_eq!(
            call.input,
            json!({"state": "t", "instructions": "How bad?", "levels": ["low", "high"]})
        );
    }

    #[test]
    fn builds_openai_decisions_inputs() {
        let s = decisions();
        let s = Settings::new(&s);
        let call = check(&s, "Is it a bug?", &json!("text")).unwrap();
        assert_eq!(call.connector, "openai-decisions");
        assert_eq!(
            call.input,
            json!({"input": "text", "question": "Is it a bug?", "model": "gpt-6-luna"})
        );
        let call = classify(
            &s,
            "What kind?",
            &[("bug", "broken"), ("feature", "new")],
            &json!({"a": 1}),
        )
        .unwrap();
        assert_eq!(
            call.input,
            json!({"json": {"a": 1}, "model": "gpt-6-luna", "question": "What kind?",
                   "choices": [{"value": "bug", "description": "broken"}, {"value": "feature", "description": "new"}]})
        );
        let call = score(&s, "How bad?", &["low", "high"], &json!([1])).unwrap();
        assert_eq!(
            call.input,
            json!({"json": {"evidence": [1]}, "model": "gpt-6-luna", "question": "How bad?", "levels": ["low", "high"]})
        );
    }

    #[test]
    fn parses_both_answers() {
        assert!((parse_check(&json!({"probability": 0.9})).unwrap() - 0.9).abs() < f64::EPSILON);
        assert!(
            (parse_score(&json!({"score": 2.5, "refused": false})).unwrap() - 2.5).abs()
                < f64::EPSILON
        );
        let choice = parse_classify(&json!({"choice": "bug", "confidence": 0.8})).unwrap();
        assert_eq!(choice.choice, "bug");
        assert!((choice.confidence - 0.8).abs() < f64::EPSILON);
        let choice = parse_classify(&json!({"choice": true})).unwrap();
        assert_eq!(
            choice,
            Choice {
                choice: "true".into(),
                confidence: 0.0
            }
        );
    }

    #[test]
    fn says_why_there_is_no_decision() {
        let refused = json!({"refused": true, "probability": null});
        assert_eq!(
            parse_check(&refused).unwrap_err().message(),
            "the decision model declined to answer"
        );
        assert!(parse_classify(&refused).is_err());
        assert_eq!(
            parse_score(&json!({"score": null})).unwrap_err().message(),
            "the decision has no score"
        );
        assert_eq!(
            parse_classify(&json!({"choice": null}))
                .unwrap_err()
                .message(),
            "the decision has no choice"
        );
    }
}
