// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! `github-issue-triage`: a new GitHub issue is classified, given a
//! severity, checked for duplicates in AgentRQ and filed there; a bug at or
//! above the threshold goes to the repository's agent workspace, and the
//! GitHub issue gets a comment and labels.
//!
//! The github hook starts it on `issue.opened` and `issue.reopened` with
//! `{"event", "payload"}`, the payload being GitHub's `issues` webhook as
//! sent. Each repository it triages has an entry in `/repos` with the
//! AgentRQ `projectId` to file in and, to dispatch, a `workspaceId`; an
//! issue of any other repository is left alone.

// A step function takes its Step by value: that is the SDK's StepFn.
#![allow(clippy::needless_pass_by_value)]

mod triage;

use mesher_sdk::workflow::{self, Failure, Next, Step, StepFn, StepResult};
use mesher_sdk::{Connector, ConnectorError, ToolRequest, ToolResponse};
use mesher_workflow_kit::agentrq::{self, NewIssue};
use mesher_workflow_kit::github::Repo;
use mesher_workflow_kit::{CallExt, Settings, decide, llm, text};
use serde_json::json;

use triage::{Action, Issue, KINDS, SEVERITIES, Triage};

mesher_sdk::manifest!("manifest.json");

/// The workflow's name, as its messages are signed.
const NAME: &str = "github-issue-triage";

/// The workflow.
#[derive(Debug)]
pub struct GithubIssueTriage;

/// The step functions the manifest names.
const STEPS: &[(&str, StepFn)] = &[
    ("start", start),
    ("classified", classified),
    ("scored", scored),
    ("searched", searched),
    ("drafted", drafted),
    ("act", act),
    ("act_failed", act_failed),
];

impl Connector for GithubIssueTriage {
    fn call_tool(request: ToolRequest) -> Result<ToolResponse, ConnectorError> {
        workflow::route(&request, STEPS)
    }
}

mesher_sdk::export_connector!(GithubIssueTriage);

/// Reads the issue and asks what kind it is; leaves alone what is not an
/// issue of a repository in `/repos`.
fn start(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let event = step.run.input["event"].as_str().unwrap_or_default();
    if !["issue.opened", "issue.reopened"].contains(&event) {
        return Ok(Next::done(json!({"skipped": "event"})).summary(format!(
            "Skipped: {event:?} is not issue.opened or issue.reopened"
        )));
    }
    let issue = Issue::from_payload(&step.run.input["payload"])?;
    let Some(project_id) = settings.repo::<String>(&issue.repo, "projectId")? else {
        return Ok(Next::done(json!({"skipped": "repo"}))
            .summary(format!("Skipped: {} is not in /repos", issue.repo)));
    };
    let workspace_id = settings.repo::<String>(&issue.repo, "workspaceId")?;
    let body = text::head(&issue.body, settings.max_bytes()?);
    let state = Triage {
        project_id,
        workspace_id,
        cut: body.was_cut(),
        evidence: json!({
            "title": issue.title,
            "body": body.text,
            "labels": issue.labels,
        }),
        issue,
        ..Triage::default()
    };
    let call = decide::classify(
        &settings,
        "What kind of GitHub issue is this?",
        &KINDS,
        &state.evidence,
    )?;
    let summary = format!("Classifying {}#{}", state.issue.repo, state.issue.number);
    Ok(Next::new()
        .call_to(call, "classified")
        .state(json!(state))
        .summary(summary))
}

/// Notes the kind, then asks how severe it is.
fn classified(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let choice = decide::parse_classify(&step.result)?;
    let mut state: Triage = step.state_as()?;
    state.kind.clone_from(&choice.choice);
    let call = decide::score(
        &settings,
        "How severe is this issue for the people who use the software?",
        &SEVERITIES,
        &state.evidence,
    )?;
    Ok(Next::new()
        .call_to(call, "scored")
        .state(json!(state))
        .summary(format!("Classified as {}", choice.choice)))
}

/// Notes the severity, then looks for the issue in AgentRQ already.
fn scored(step: Step) -> StepResult {
    let score = decide::parse_score(&step.result)?;
    let mut state: Triage = step.state_as()?;
    state.set_severity(score);
    let call = agentrq::issue_search(&state.project_id, &triage::search_words(&state.issue.title));
    let summary = format!("Severity {}; looking for duplicates", state.severity);
    Ok(Next::new()
        .call_to(call, "searched")
        .catch("searched")
        .state(json!(state))
        .summary(summary))
}

/// Has the model check the candidates and write the AgentRQ issue. A
/// search that failed counts as no candidates.
fn searched(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let mut state: Triage = step.state_as()?;
    if step.error.is_none() {
        state.candidates = triage::open_candidates(&agentrq::parse(&step.result)?);
    }
    let prompt = llm::Prompt::new(triage::SYSTEM, state.prompt())
        .json("triage", triage::schema())
        .max_tokens(2000);
    let call = llm::request(&settings, &prompt)?;
    let summary = format!("{} possible duplicates in AgentRQ", state.candidates.len());
    Ok(Next::new()
        .call_to(call, "drafted")
        .state(json!(state))
        .summary(summary))
}

/// Reads the model's draft, decides what to do, and does the first thing.
fn drafted(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let mut state: Triage = step.state_as()?;
    state.set_draft(&llm::parse_json(&step.result)?)?;
    let threshold: String = settings.or("/triage/dispatchAt", "high".to_owned())?;
    let comment: bool = settings.or("/github/comment", true)?;
    let labels: bool = settings.or("/github/labels", true)?;
    state.plan(&threshold, comment, labels);
    Ok(next_action(state, 0))
}

/// An action answered: notes what it made, then does the next.
fn act(step: Step) -> StepResult {
    let mut state: Triage = step.state_as()?;
    if state.actions[state.cursor] == Action::File {
        let answer = agentrq::parse(&step.result)?;
        state.filed = agentrq::identifier_of(&answer);
        state.filed_id = agentrq::id_of(&answer);
    } else if state.actions[state.cursor] == Action::Dispatch {
        state.dispatched = true;
    }
    let cursor = state.cursor + 1;
    Ok(next_action(state, cursor))
}

/// An action failed: notes it and does the next; without a filed issue
/// there is nothing to dispatch.
fn act_failed(step: Step) -> StepResult {
    let mut state: Triage = step.state_as()?;
    let action = state.actions[state.cursor];
    let why = step.error.clone().unwrap_or_default();
    state.failed.push(format!("{}: {why}", action.label()));
    let cursor = state.cursor + 1;
    Ok(next_action(state, cursor))
}

/// Does the action at `from` that can be done, or ends the run.
fn next_action(mut state: Triage, from: usize) -> Next {
    let repo = Repo::parse(&state.issue.repo);
    for index in from..state.actions.len() {
        let call = match state.actions[index] {
            Action::File => {
                let description = agentrq::signed(&state.description(), NAME);
                Some(agentrq::issue_create(&NewIssue {
                    project_id: &state.project_id,
                    title: &state.draft_title,
                    description: &description,
                    priority: Some(triage::priority(&state.severity)),
                    milestone_id: None,
                }))
            }
            Action::Dispatch => state
                .filed_id
                .as_deref()
                .zip(state.workspace_id.as_deref())
                .map(|(issue, workspace)| agentrq::issue_work_on(issue, workspace)),
            Action::Comment => repo
                .as_ref()
                .map(|repo| repo.comment(state.issue.number, &state.comment())),
            Action::Label => repo
                .as_ref()
                .map(|repo| repo.set_labels(state.issue.number, &state.labels())),
        };
        if let Some(call) = call {
            state.cursor = index;
            let line = format!(
                "{} {}#{}",
                state.actions[index].label(),
                state.issue.repo,
                state.issue.number
            );
            return Next::new()
                .call_to(call, "act")
                .catch("act_failed")
                .state(json!(state))
                .summary(line);
        }
    }
    let summary = state.summary();
    Next::done(state.outcome()).summary(summary)
}

/// A failure for an input that is not GitHub's `issues` webhook.
fn not_an_issue(why: &str) -> Failure {
    Failure::new(format!("the payload is not a GitHub issues webhook: {why}"))
        .summary("Stopped: the payload is not a GitHub issue")
}

#[cfg(test)]
mod tests;
