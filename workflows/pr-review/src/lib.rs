// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! `pr-review`: when a pull request is opened or a review is requested,
//! have one or two models review its diff, keep the findings the diff
//! supports, and post them as one review.
//!
//! The github hook starts it on `pr.opened` and `pr.review_requested`. The
//! diff (cut to `/limits/maxBytes`) goes to each reviewer in
//! `/review/providers` in turn: a run has no fan-in, so "in parallel" means
//! one after the other, each on the same diff, neither seeing the other's
//! answer. Their findings are merged (the same file and nearby line, or the
//! same title, is one finding), and a decision model `check`s each against
//! its file's diff: what the diff does not support is left out. The rest go
//! to the pull request as one review, and the blocking ones to the AgentRQ
//! task the pull request names, as a `task followUp`.

// A step function takes its Step by value: that is the SDK's StepFn.
#![allow(clippy::needless_pass_by_value)]

mod review;

use mesher_sdk::workflow::{self, Failure, Next, Step, StepFn, StepResult};
use mesher_sdk::{Connector, ConnectorError, ToolRequest, ToolResponse};
use mesher_workflow_kit::github::Repo;
use mesher_workflow_kit::{
    CallExt, Settings, agentrq, decide, llm, remote, settings, taskref, text,
};
use serde_json::json;

use review::{ACTIONS, Action, Pr, QUESTION, Review, SEVERITIES, State};

mesher_sdk::manifest!("manifest.json");

/// The workflow's name, as its messages are signed.
const NAME: &str = "pr-review";

/// The workflow.
#[derive(Debug)]
pub struct PrReview;

/// The step functions the manifest names.
const STEPS: &[(&str, StepFn)] = &[
    ("start", start),
    ("diff", diff),
    ("reviewed", reviewed),
    ("review_failed", review_failed),
    ("checked", checked),
    ("check_failed", check_failed),
    ("act", act),
    ("act_failed", act_failed),
];

impl Connector for PrReview {
    fn call_tool(request: ToolRequest) -> Result<ToolResponse, ConnectorError> {
        workflow::route(&request, STEPS)
    }
}

mesher_sdk::export_connector!(PrReview);

/// Reads the pull request; skips other repositories and drafts; reads the
/// diff.
fn start(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let event = step.run.input["event"].as_str().unwrap_or_default();
    let pr = Pr::from_event(event, &step.run.input["payload"])?;
    if !settings.has_repo(&pr.repo) {
        return Ok(Next::done(json!({"skipped": "repo"}))
            .summary(format!("Skipped: {} is not in /repos", pr.repo)));
    }
    let skip_drafts: bool = settings.or("/review/skipDrafts", true)?;
    if pr.draft && skip_drafts {
        return Ok(Next::done(json!({"skipped": "draft"}))
            .summary(format!("Skipped: {} is a draft", pr.place())));
    }
    let providers = providers(&settings)?;
    let repo = Repo::parse(&pr.repo).ok_or_else(|| {
        Failure::new(format!("{:?} is not owner/name", pr.repo))
            .summary("Stopped: the event names no repository")
    })?;
    let state = State {
        workspace_id: settings.repo(&pr.repo, "workspaceId")?,
        task_id: taskref::find(Some(&pr.title), Some(&pr.branch)).map(str::to_owned),
        providers,
        pr,
        ..State::default()
    };
    Ok(Next::new()
        .call_to(repo.diff(state.pr.number), "diff")
        .state(json!(state))
        .summary(format!("Reading the diff of {}", state.pr.place())))
}

/// The reviewers: `/review/providers`, else `/llm/provider`, one or two
/// distinct LLM connectors.
fn providers(settings: &Settings<'_>) -> Result<Vec<String>, Failure> {
    let names: Vec<String> = match settings.get("/review/providers")? {
        Some(names) => names,
        None => vec![settings.or("/llm/provider", "anthropic".to_owned())?],
    };
    let mut providers: Vec<String> = Vec::new();
    for name in names {
        if llm::Provider::from_name(&name).is_none() {
            return Err(Failure::new(format!(
                "setting /review/providers: {name:?} is not one of {}",
                llm::PROVIDERS.join(", ")
            )));
        }
        if !providers.contains(&name) {
            providers.push(name);
        }
    }
    if providers.is_empty() || providers.len() > 2 {
        return Err(
            Failure::new("setting /review/providers: name one or two providers")
                .summary("Stopped: /review/providers names one or two providers"),
        );
    }
    Ok(providers)
}

/// The model of the reviewer `name`: `/review/models/<name>`, else
/// `/llm/model` when it is the `/llm/provider`, else the connector's.
fn model_for(settings: &Settings<'_>, name: &str) -> Result<Option<String>, Failure> {
    if let Some(model) = settings.get(&format!("/review/models/{}", settings::token(name)))? {
        return Ok(Some(model));
    }
    let primary: String = settings.or("/llm/provider", "anthropic".to_owned())?;
    if primary == name {
        settings.get("/llm/model")
    } else {
        Ok(None)
    }
}

/// Keeps the diff, cut to `/limits/maxBytes`, and asks the first reviewer.
fn diff(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let mut state: State = step.state_as()?;
    let full = remote::text(&step.result)?;
    if full.trim().is_empty() {
        return Ok(Next::done(json!({"skipped": "empty diff"}))
            .summary(format!("Skipped: {} has an empty diff", state.pr.place())));
    }
    let cut = text::head(&full, settings.max_bytes()?);
    state.diff_cut = cut.was_cut();
    state.diff = cut.text;
    ask(&settings, state)
}

/// Asks the reviewer `state.reviewer` for its findings.
fn ask(settings: &Settings<'_>, state: State) -> StepResult {
    let name = state
        .providers
        .get(state.reviewer)
        .cloned()
        .unwrap_or_default();
    let provider = llm::Provider::from_name(&name)
        .ok_or_else(|| Failure::new(format!("{name:?} is not a reviewer")))?;
    let prompt = llm::Prompt::new(review::SYSTEM, state.prompt())
        .json("review", review::schema())
        .max_tokens(4000);
    let call = llm::build(provider, model_for(settings, &name)?.as_deref(), &prompt);
    let summary = format!("Asking {name} to review {}", state.pr.place());
    Ok(Next::new()
        .call_to(call, "reviewed")
        .catch("review_failed")
        .state(json!(state))
        .summary(summary))
}

/// Notes a reviewer's findings, then asks the next one or checks them.
fn reviewed(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    let answer: Review = serde_json::from_value(llm::parse_json(&step.result)?).map_err(|err| {
        Failure::new(format!("the review: {err}")).summary("The model's review did not fit")
    })?;
    let name = state
        .providers
        .get(state.reviewer)
        .cloned()
        .unwrap_or_default();
    for mut finding in answer.findings {
        if !SEVERITIES.contains(&finding.severity.as_str()) {
            "minor".clone_into(&mut finding.severity);
        }
        finding.providers = vec![name.clone()];
        state.findings.push(finding);
    }
    if !answer.summary.trim().is_empty() {
        state.summaries.push(answer.summary);
    }
    state.answered.push(name);
    next_reviewer(&Settings::of(&step), state)
}

/// A reviewer failed: notes it and goes on.
fn review_failed(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    let name = state
        .providers
        .get(state.reviewer)
        .cloned()
        .unwrap_or_default();
    let why = step.error.clone().unwrap_or_default();
    state.failed.push(format!("Review by {name}: {why}"));
    next_reviewer(&Settings::of(&step), state)
}

/// Asks the next reviewer; after the last, merges the findings and starts
/// checking them.
fn next_reviewer(settings: &Settings<'_>, mut state: State) -> StepResult {
    state.reviewer += 1;
    if state.reviewer < state.providers.len() {
        return ask(settings, state);
    }
    if state.answered.is_empty() {
        return Err(
            Failure::new(format!("no reviewer answered: {}", state.failed.join("; "))).summary(
                format!("Stopped: no reviewer answered for {}", state.pr.place()),
            ),
        );
    }
    let max: usize = settings.or("/review/maxFindings", 10)?;
    let (findings, duplicates) = review::dedupe(std::mem::take(&mut state.findings), max);
    state.findings = findings;
    state.duplicates = duplicates;
    check_next(settings, state)
}

/// Checks the next finding against the diff, or acts once all are checked.
fn check_next(settings: &Settings<'_>, state: State) -> StepResult {
    let Some(finding) = state.findings.get(state.checking) else {
        return next_action(settings, state, 0);
    };
    let call = decide::check(settings, QUESTION, &finding.evidence(&state.diff))?;
    let summary = format!(
        "Checking finding {} of {} on {}",
        state.checking + 1,
        state.findings.len(),
        state.pr.place()
    );
    Ok(Next::new()
        .call_to(call, "checked")
        .catch("check_failed")
        .state(json!(state))
        .summary(summary))
}

/// Keeps the finding when the diff supports it.
fn checked(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let mut state: State = step.state_as()?;
    let probability = decide::parse_check(&step.result)?;
    let min: f64 = settings.or("/review/minSupport", 0.5)?;
    let finding = state
        .findings
        .get(state.checking)
        .cloned()
        .unwrap_or_default();
    if probability >= min {
        state.kept.push(finding);
    } else {
        state.unsupported += 1;
    }
    state.checking += 1;
    check_next(&settings, state)
}

/// The check failed: the finding is kept, marked as not checked.
fn check_failed(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    let finding = state
        .findings
        .get(state.checking)
        .cloned()
        .unwrap_or_default();
    state.kept.push(finding);
    state.unchecked += 1;
    state.checking += 1;
    check_next(&Settings::of(&step), state)
}

/// An action answered: notes it, then does the next.
fn act(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    match ACTIONS[state.cursor] {
        Action::Review => state.reviewed = true,
        Action::FollowUp => state.followed_up = true,
    }
    let cursor = state.cursor + 1;
    next_action(&Settings::of(&step), state, cursor)
}

/// An action failed: notes it, then does the next.
fn act_failed(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    let why = step.error.clone().unwrap_or_default();
    state
        .failed
        .push(format!("{}: {why}", ACTIONS[state.cursor].label()));
    let cursor = state.cursor + 1;
    next_action(&Settings::of(&step), state, cursor)
}

/// Does the first action from `from` on that can be done, or ends the run.
fn next_action(settings: &Settings<'_>, mut state: State, from: usize) -> StepResult {
    let request_changes: bool = settings.or("/review/requestChanges", false)?;
    let decider: String = settings.or("/decide/provider", "typesafe-jev".to_owned())?;
    let repo = Repo::parse(&state.pr.repo);
    let blocking = !state.blocking().is_empty();
    for (index, action) in ACTIONS.iter().enumerate().skip(from) {
        let call = match action {
            Action::Review => repo.as_ref().map(|repo| {
                let event = if request_changes && blocking {
                    "REQUEST_CHANGES"
                } else {
                    "COMMENT"
                };
                repo.review(state.pr.number, &state.review_body(NAME, &decider), event)
            }),
            Action::FollowUp => match (&state.task_id, &state.workspace_id) {
                (Some(task), Some(workspace)) if blocking => Some(agentrq::task_follow_up(
                    workspace,
                    task,
                    &agentrq::signed(&state.follow_up(), NAME),
                )),
                _ => None,
            },
        };
        if let Some(call) = call {
            state.cursor = index;
            let line = format!("{} on {}", action.label(), state.pr.place());
            return Ok(Next::new()
                .call_to(call, "act")
                .catch("act_failed")
                .state(json!(state))
                .summary(line));
        }
    }
    let summary = state.summary();
    Ok(Next::done(state.outcome()).summary(summary))
}

#[cfg(test)]
mod tests;
