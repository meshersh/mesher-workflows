// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! `model-eval`: runs a prompt suite against each model in the settings,
//! has a decision model judge every answer, and keeps the results in Pano.
//!
//! A manual run or a nightly schedule starts it. The suite is inline
//! (`{"cases": [{id, prompt, expect}]}`) or in a Pano doc (`panoDocId`, or
//! `/suite/panoDocId`). Each case goes to each model of `/providers`
//! (`anthropic`, `openai`, `google-vertex-key`), and `check` judges each
//! answer against the case's `expect`. The results, a table per model, are
//! saved with `pano save`: into `/results/panoDocId` when it is set, whose
//! earlier rates the run compares against, else into a new doc. A pass rate
//! below `/threshold`, or a drop of more than `/maxDrop` from the earlier
//! rate, files an AgentRQ issue.
//!
//! A run has no fan-in, so the pairs run one after the other, two steps
//! each, and at most `eval::MAX_PAIRS` of them.

// A step function takes its Step by value: that is the SDK's StepFn.
#![allow(clippy::needless_pass_by_value)]

mod eval;

use mesher_sdk::workflow::{self, Failure, Next, Step, StepFn, StepResult};
use mesher_sdk::{Connector, ConnectorError, ToolRequest, ToolResponse};
use mesher_workflow_kit::agentrq::{self, NewIssue};
use mesher_workflow_kit::{CallExt, Settings, decide, llm};
use serde_json::{Value, json};

use eval::{MAX_PAIRS, State, Suite, Target};

mesher_sdk::manifest!("manifest.json");

/// The workflow.
#[derive(Debug)]
pub struct ModelEval;

/// The step functions the manifest names.
const STEPS: &[(&str, StepFn)] = &[
    ("start", start),
    ("suite_read", suite_read),
    ("previous_read", previous_read),
    ("answered", answered),
    ("answer_failed", answer_failed),
    ("judged", judged),
    ("judge_failed", judge_failed),
    ("saved", saved),
    ("save_failed", save_failed),
    ("filed", filed),
    ("file_failed", file_failed),
];

/// What the model is told when `/eval/system` is unset.
const SYSTEM: &str = "Answer the question. Be correct and concise.";

impl Connector for ModelEval {
    fn call_tool(request: ToolRequest) -> Result<ToolResponse, ConnectorError> {
        workflow::route(&request, STEPS)
    }
}

mesher_sdk::export_connector!(ModelEval);

/// The models the settings name.
fn targets(settings: &Settings<'_>) -> Result<Vec<Target>, Failure> {
    let default = vec![Target {
        provider: "anthropic".to_owned(),
        model: None,
    }];
    let targets: Vec<Target> = settings.or("/providers", default)?;
    if targets.is_empty() {
        return Err(Failure::new("setting /providers is empty")
            .summary("Stopped: /providers names no model"));
    }
    for target in &targets {
        target.provider()?;
    }
    Ok(targets)
}

/// Reads the suite: inline, or from a Pano doc.
fn start(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let state = State {
        targets: targets(&settings)?,
        ..State::default()
    };
    let input = &step.run.input;
    if input.get("cases").is_some() {
        let suite = Suite::from_value(input, "the input")?;
        return begin(&settings, state, suite);
    }
    let doc = match input["panoDocId"].as_str() {
        Some(doc) => doc.to_owned(),
        None => settings.get("/suite/panoDocId")?.ok_or_else(|| {
            Failure::new("no suite")
                .summary("Stopped: give cases or a panoDocId, or set /suite/panoDocId")
        })?,
    };
    let summary = format!("Reading the suite from the Pano doc {doc}");
    Ok(Next::new()
        .call_to(agentrq::pano_read(&doc), "suite_read")
        .state(json!(state))
        .summary(summary))
}

/// Reads the suite from the doc.
fn suite_read(step: Step) -> StepResult {
    let state: State = step.state_as()?;
    let markdown = agentrq::markdown_of(&agentrq::parse(&step.result)?);
    let suite = Suite::from_markdown(&markdown)?;
    begin(&Settings::of(&step), state, suite)
}

/// Keeps the cases that fit, then reads the results doc or asks the first
/// pair.
fn begin(settings: &Settings<'_>, mut state: State, suite: Suite) -> StepResult {
    let fit = (MAX_PAIRS / state.targets.len()).max(1);
    state.cut = suite.cases.len().saturating_sub(fit);
    state.cases = suite.cases.into_iter().take(fit).collect();
    state.doc_id = settings.get("/results/panoDocId")?;
    if let Some(doc) = &state.doc_id {
        let summary = format!("Reading the earlier results in {doc}");
        return Ok(Next::new()
            .call_to(agentrq::pano_read(doc), "previous_read")
            .catch("previous_read")
            .state(json!(state))
            .summary(summary));
    }
    ask(settings, state)
}

/// Keeps the earlier rates and the doc's version, then asks the first
/// pair.
fn previous_read(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    if let Some(why) = &step.error {
        state.failed.push(format!("Reading the results doc: {why}"));
        state.doc_id = None;
    } else {
        let doc = agentrq::parse(&step.result)?;
        state.doc_version = agentrq::version_of(&doc);
        state.previous = eval::stored_rates(&agentrq::markdown_of(&doc));
    }
    ask(&Settings::of(&step), state)
}

/// Asks the pair at the cursor, or saves the results when all are done.
fn ask(settings: &Settings<'_>, state: State) -> StepResult {
    if state.cursor >= state.pairs() {
        return save(settings, state);
    }
    let system: String = settings.or("/eval/system", SYSTEM.to_owned())?;
    let max_tokens: u32 = settings.or("/eval/maxOutput", 1000)?;
    let (case, target) = state.pair();
    let prompt = llm::Prompt::new(system, case.prompt.clone()).max_tokens(max_tokens);
    let call = llm::build(target.provider()?, target.model.as_deref(), &prompt);
    let summary = format!(
        "Asking {} case {} ({} of {})",
        target.label(),
        case.id,
        state.cursor + 1,
        state.pairs()
    );
    Ok(Next::new()
        .call_to(call, "answered")
        .catch("answer_failed")
        .state(json!(state))
        .summary(summary))
}

/// Has the judge check the answer against the case's expectation.
fn answered(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let mut state: State = step.state_as()?;
    let answer = match llm::parse_text(&step.result) {
        Ok(answer) => answer,
        Err(why) => return next_pair(&settings, state, String::new(), why.message()),
    };
    let (case, target) = state.pair();
    let evidence = json!({"prompt": case.prompt, "expect": case.expect, "answer": answer});
    let call = decide::check(&settings, eval::QUESTION, &evidence)?;
    let summary = format!("Judging {}'s answer to {}", target.label(), case.id);
    state.record(answer, None, false, String::new());
    Ok(Next::new()
        .call_to(call, "judged")
        .catch("judge_failed")
        .state(json!(state))
        .summary(summary))
}

/// The model failed: the pair fails, and the next is asked.
fn answer_failed(step: Step) -> StepResult {
    let state: State = step.state_as()?;
    let why = step.error.clone().unwrap_or_default();
    next_pair(&Settings::of(&step), state, String::new(), &why)
}

/// Notes the pair as failed with `why`, then asks the next.
fn next_pair(settings: &Settings<'_>, mut state: State, answer: String, why: &str) -> StepResult {
    state.record(answer, None, false, format!("no answer: {why}"));
    state.cursor += 1;
    ask(settings, state)
}

/// Notes the verdict, then asks the next pair.
fn judged(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let mut state: State = step.state_as()?;
    let probability = decide::parse_check(&step.result)?;
    let pass_at: f64 = settings.or("/eval/passAt", 0.5)?;
    if let Some(outcome) = state.outcomes.last_mut() {
        outcome.probability = Some(probability);
        outcome.pass = probability >= pass_at;
    }
    state.cursor += 1;
    ask(&settings, state)
}

/// The judge failed: the pair counts as failed, and the next is asked.
fn judge_failed(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    let why = step.error.clone().unwrap_or_default();
    if let Some(outcome) = state.outcomes.last_mut() {
        outcome.note = format!("not judged: {why}");
    }
    state.cursor += 1;
    ask(&Settings::of(&step), state)
}

/// The rates, as the settings judge them.
fn rates_of(settings: &Settings<'_>, state: &State) -> Result<Vec<eval::Rate>, Failure> {
    let threshold: f64 = settings.or("/threshold", 0.8)?;
    let max_drop: f64 = settings.or("/maxDrop", 0.1)?;
    Ok(state.rates(threshold, max_drop))
}

/// The results doc's title.
fn title(settings: &Settings<'_>) -> Result<String, Failure> {
    settings.or("/results/title", "Model eval".to_owned())
}

/// Saves the results doc: replaces `/results/panoDocId`, or makes one.
fn save(settings: &Settings<'_>, state: State) -> StepResult {
    let rates = rates_of(settings, &state)?;
    let title = title(settings)?;
    let markdown = state.markdown(&title, &rates);
    let ttl: Option<u32> = settings.get("/results/ttlDays")?;
    let call = match (&state.doc_id, state.doc_version) {
        (Some(doc), Some(version)) => agentrq::pano_replace(doc, version, &title, &markdown, ttl),
        _ => agentrq::pano_save(&title, &markdown, ttl),
    };
    let summary = format!("Saving the results of {} pairs", state.outcomes.len());
    Ok(Next::new()
        .call_to(call, "saved")
        .catch("save_failed")
        .state(json!(state))
        .summary(summary))
}

/// Notes the doc, then files an issue when a model regressed.
fn saved(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    let doc = agentrq::parse(&step.result)?;
    if let Some(id) = agentrq::id_of(&doc) {
        state.doc_id = Some(id);
    }
    file(&Settings::of(&step), state)
}

/// The doc could not be saved: notes it, then files an issue when a model
/// regressed.
fn save_failed(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    let why = step.error.clone().unwrap_or_default();
    state.failed.push(format!("Saving the results: {why}"));
    state.doc_id = None;
    file(&Settings::of(&step), state)
}

/// Files an issue for the regressions, or ends the run.
fn file(settings: &Settings<'_>, state: State) -> StepResult {
    let rates = rates_of(settings, &state)?;
    if rates.iter().all(|r| r.regression.is_none()) {
        return Ok(finish(&state, &rates));
    }
    let project: String = settings.require("/agentrq/projectId")?;
    let link = state.doc_id.as_deref().map(agentrq::pano_link);
    let (title, body) = eval::issue_text(&title(settings)?, &rates, link.as_deref());
    let call = agentrq::issue_create(&NewIssue {
        project_id: &project,
        title: &title,
        description: &body,
        priority: Some("high"),
        milestone_id: None,
    });
    Ok(Next::new()
        .call_to(call, "filed")
        .catch("file_failed")
        .state(json!(state))
        .summary("Filing an issue for the regression"))
}

/// Notes the issue, then ends the run.
fn filed(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let mut state: State = step.state_as()?;
    let issue = agentrq::parse(&step.result)?;
    state.issue = agentrq::identifier_of(&issue)
        .or_else(|| agentrq::id_of(&issue))
        .or_else(|| Some("an issue".to_owned()));
    let rates = rates_of(&settings, &state)?;
    Ok(finish(&state, &rates))
}

/// The issue could not be filed: notes it, then ends the run.
fn file_failed(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let mut state: State = step.state_as()?;
    let why = step.error.clone().unwrap_or_default();
    state.failed.push(format!("Filing the issue: {why}"));
    let rates = rates_of(&settings, &state)?;
    Ok(finish(&state, &rates))
}

/// The run's end.
fn finish(state: &State, rates: &[eval::Rate]) -> Next {
    let out: Value = json!({
        "rates": rates,
        "docId": state.doc_id,
        "issue": state.issue,
        "cut": state.cut,
        "failed": state.failed,
    });
    Next::done(out).summary(state.summary(rates))
}

#[cfg(test)]
mod tests;
