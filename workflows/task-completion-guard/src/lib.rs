// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! `task-completion-guard`: when an agent completes an AgentRQ task, check
//! that the work shipped.
//!
//! The agentrq hook's `task.completed` starts it (or a manual
//! `{taskId, workspaceId}`). Only the workspaces in `/workspaces` are
//! guarded, each with its repository; an agent's task elsewhere, and a
//! person's, are skipped. The guard searches the repository for a pull
//! request with the task ID in its title. No pull request, one closed
//! without merging, or failing checks get a `task followUp` to the agent:
//! "you completed the task but …". A merged pull request can be posted to
//! Discord. When the work looks fine, a decision model checks whether it
//! likely changes documented behaviour, and if so the docs workspace gets a
//! task.

// A step function takes its Step by value: that is the SDK's StepFn.
#![allow(clippy::needless_pass_by_value)]

mod guard;

use mesher_sdk::workflow::{self, Failure, Next, Step, StepFn, StepResult};
use mesher_sdk::{Connector, ConnectorError, ToolRequest, ToolResponse};
use mesher_workflow_kit::github::{self, Repo};
use mesher_workflow_kit::{CallExt, Settings, agentrq, decide, notify, settings};
use serde_json::json;

use guard::{ACTIONS, Action, Problem, State, Task};

mesher_sdk::manifest!("manifest.json");

/// The workflow.
#[derive(Debug)]
pub struct TaskCompletionGuard;

/// The step functions the manifest names.
const STEPS: &[(&str, StepFn)] = &[
    ("start", start),
    ("found", found),
    ("checked", checked),
    ("act", act),
    ("act_failed", act_failed),
];

/// How many pull requests the search reads.
const SEARCH: u32 = 10;

/// The docs check's probability from which the docs workspace gets a task,
/// when `/docs/threshold` is unset.
const DOCS_THRESHOLD: f64 = 0.6;

impl Connector for TaskCompletionGuard {
    fn call_tool(request: ToolRequest) -> Result<ToolResponse, ConnectorError> {
        workflow::route(&request, STEPS)
    }
}

mesher_sdk::export_connector!(TaskCompletionGuard);

/// The repository `full_name`, or why the setting is wrong.
fn repo_of(full_name: &str) -> Result<Repo, Failure> {
    Repo::parse(full_name).ok_or_else(|| {
        Failure::new(format!("{full_name:?} is not owner/name"))
            .summary(format!("Stopped: the repo {full_name:?} is not owner/name"))
    })
}

/// Reads the task; searches its workspace's repository for its pull
/// request.
fn start(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let task = Task::from_input(&step.run.input)?;
    if task.assignee == "human" {
        return Ok(Next::done(json!({"skipped": "human"}))
            .summary(format!("Skipped: {} is a person's task", task.id)));
    }
    let pointer = format!("/workspaces/{}/repo", settings::token(&task.workspace_id));
    let Some(full_name) = settings.get::<String>(&pointer)? else {
        return Ok(Next::done(json!({"skipped": "workspace"})).summary(format!(
            "Skipped: the workspace of {} is not in /workspaces",
            task.id
        )));
    };
    let repo = repo_of(&full_name)?;
    let call = repo.pull_requests_titled(&task.id, SEARCH);
    let summary = format!("Looking for the pull request of {} in {full_name}", task.id);
    let state = State {
        task,
        repo: full_name,
        ..State::default()
    };
    Ok(Next::new()
        .call_to(call, "found")
        .state(json!(state))
        .summary(summary))
}

/// Picks the task's pull request; reads its checks, or follows up when
/// there is none or it was closed.
fn found(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let mut state: State = step.state_as()?;
    let items = github::items_of(&github::parse(&step.result)?, &["items"]);
    match guard::pick(&items, &state.task.id) {
        None => state.problem = Problem::NoPull,
        Some(pull) if !pull.open && !pull.merged => {
            state.problem = Problem::Closed;
            state.pull = Some(pull);
        }
        Some(pull) => {
            let call = repo_of(&state.repo)?.check_runs(pull.number);
            let summary = format!("Reading the checks of {}#{}", state.repo, pull.number);
            state.pull = Some(pull);
            return Ok(Next::new()
                .call_to(call, "checked")
                .catch("checked")
                .state(json!(state))
                .summary(summary));
        }
    }
    next_action(&settings, state, 0)
}

/// Notes the failing checks (or why they could not be read), then acts.
fn checked(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    if let Some(why) = &step.error {
        state.failed.push(format!("Reading the checks: {why}"));
    } else {
        let runs = github::check_runs_of(&github::parse(&step.result)?);
        state.checked(&runs);
    }
    next_action(&Settings::of(&step), state, 0)
}

/// An action answered: notes what it did, then does the next.
fn act(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    match ACTIONS[state.cursor] {
        Action::FollowUp => state.followed_up = true,
        Action::Announce => state.announced = true,
        Action::DocsCheck => state.docs = Some(decide::parse_check(&step.result)?),
        Action::DocsTask => {
            let task = agentrq::parse(&step.result)?;
            state.docs_task = agentrq::id_of(&task).or_else(|| Some("created".to_owned()));
        }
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
    let channel: Option<String> = settings.get("/notify/discord/channelId")?;
    let docs: Option<String> = settings.get("/docs/workspaceId")?;
    let threshold: f64 = settings.or("/docs/threshold", DOCS_THRESHOLD)?;
    let fine = state.problem == Problem::None && state.pull.is_some();
    for (index, action) in ACTIONS.iter().enumerate().skip(from) {
        let call = match action {
            Action::FollowUp => state.follow_up().map(|text| {
                agentrq::task_follow_up(&state.task.workspace_id, &state.task.id, &text)
            }),
            Action::Announce => channel
                .as_deref()
                .zip(state.announcement())
                .map(|(channel, text)| notify::discord(channel, &text)),
            Action::DocsCheck if fine && docs.is_some() => Some(decide::check(
                settings,
                guard::DOCS_QUESTION,
                &state.docs_evidence(),
            )?),
            Action::DocsCheck => None,
            Action::DocsTask => docs
                .as_deref()
                .filter(|_| state.docs.is_some_and(|p| p >= threshold))
                .map(|workspace| {
                    let (title, body) = state.docs_task_text();
                    agentrq::task_create(workspace, &title, &body)
                }),
        };
        if let Some(call) = call {
            state.cursor = index;
            let line = format!("{} for {}", action.label(), state.task.id);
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
