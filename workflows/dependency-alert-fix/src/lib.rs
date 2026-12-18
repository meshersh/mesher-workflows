// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! `dependency-alert-fix`: when a security alert comes in, score it, write
//! an advisory and an upgrade plan, and hand the ones that matter to the
//! repository's agents.
//!
//! The github (`dependabot.alert`, `security.alert`) and snyk
//! (`issues.found`) hooks start it. The alert is normalised to one shape
//! with a key (`dependabot:<repo>#<n>`, `code-scanning:…`,
//! `secret-scanning:…`, `snyk:<issue>@<project>`). An open AgentRQ issue
//! with that key in its title ends the run. Otherwise a decision model
//! scores how exploitable and relevant it is (severity, runtime or
//! development dependency, a fixed version or none), the model writes an
//! advisory and an upgrade plan, and it is filed in AgentRQ. At or above
//! `/threshold` the issue is `high` (`urgent` when critical) and dispatched
//! with `issue workOn` to the repository's workspace ("bump X to Y, run the
//! tests, open a PR"); below it, it is filed `low` and left there.

// A step function takes its Step by value: that is the SDK's StepFn.
#![allow(clippy::needless_pass_by_value)]

mod alert;

use mesher_sdk::workflow::{self, Failure, Next, Step, StepFn, StepResult};
use mesher_sdk::{Connector, ConnectorError, ToolRequest, ToolResponse};
use mesher_workflow_kit::agentrq::{self, NewIssue};
use mesher_workflow_kit::{CallExt, Settings, decide, llm};
use serde_json::json;

use alert::{ACTIONS, Action, Alert, State};

mesher_sdk::manifest!("manifest.json");

/// The workflow.
#[derive(Debug)]
pub struct DependencyAlertFix;

/// The step functions the manifest names.
const STEPS: &[(&str, StepFn)] = &[
    ("start", start),
    ("searched", searched),
    ("scored", scored),
    ("advised", advised),
    ("act", act),
    ("act_failed", act_failed),
];

/// The score from which an alert is dispatched when `/threshold` is unset.
const THRESHOLD: f64 = 2.0;

impl Connector for DependencyAlertFix {
    fn call_tool(request: ToolRequest) -> Result<ToolResponse, ConnectorError> {
        workflow::route(&request, STEPS)
    }
}

mesher_sdk::export_connector!(DependencyAlertFix);

/// Normalises the alert, then looks for an open issue filed for it.
fn start(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let event = step.run.input["event"].as_str().unwrap_or_default();
    let alert = Alert::from_event(event, &step.run.input["payload"])?;
    let (project, workspace) = if alert.repo.is_empty() {
        (None, None)
    } else {
        (
            settings.repo::<String>(&alert.repo, "projectId")?,
            settings.repo::<String>(&alert.repo, "workspaceId")?,
        )
    };
    let project_id = match project {
        Some(project) => project,
        None => settings.require("/agentrq/projectId")?,
    };
    let workspace_id = match workspace {
        Some(workspace) => Some(workspace),
        None => settings.get("/defaultWorkspaceId")?,
    };
    let search = agentrq::issue_search_where(json!({"projectId": project_id, "q": alert.key}));
    let summary = format!("Looking for an open issue for {}", alert.key);
    let state = State {
        alert,
        project_id,
        workspace_id,
        ..State::default()
    };
    Ok(Next::new()
        .call_to(search, "searched")
        .catch("searched")
        .state(json!(state))
        .summary(summary))
}

/// Ends the run when the alert is already filed and open; else scores it.
fn searched(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let mut state: State = step.state_as()?;
    if let Some(why) = &step.error {
        state.failed.push(format!("Looking for duplicates: {why}"));
    } else {
        let rows = agentrq::issues_of(&agentrq::parse(&step.result)?);
        if let Some(open) = alert::open_duplicate(&rows, &state.alert.key) {
            return Ok(
                Next::done(json!({"duplicate": open.identifier})).summary(format!(
                    "Skipped: {} is already open as {}",
                    state.alert.key, open.identifier
                )),
            );
        }
    }
    let call = decide::score(
        &settings,
        alert::QUESTION,
        &alert::LEVELS,
        &state.alert.facts(),
    )?;
    let summary = format!("Scoring {}", state.alert.key);
    Ok(Next::new()
        .call_to(call, "scored")
        .state(json!(state))
        .summary(summary))
}

/// Sets the priority from the score, then asks for the advisory.
fn scored(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let mut state: State = step.state_as()?;
    state.score = decide::parse_score(&step.result)?;
    state.threshold = settings.or("/threshold", THRESHOLD)?;
    let priority = match (state.above(), state.alert.severity.as_str()) {
        (true, "critical") => "urgent",
        (true, _) => "high",
        (false, _) => "low",
    };
    priority.clone_into(&mut state.priority);
    let prompt = llm::Prompt::new(alert::SYSTEM, state.prompt())
        .json("advisory", alert::schema())
        .max_tokens(1500);
    let call = llm::request(&settings, &prompt)?;
    let summary = format!(
        "Scored {} {:.1} of 3 ({priority}); writing the advisory",
        state.alert.key, state.score
    );
    Ok(Next::new()
        .call_to(call, "advised")
        .state(json!(state))
        .summary(summary))
}

/// Notes the advisory, then files the issue.
fn advised(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    state.advice = serde_json::from_value(llm::parse_json(&step.result)?).map_err(|err| {
        Failure::new(format!("the advisory: {err}")).summary("The model's advisory did not fit")
    })?;
    Ok(next_action(state, 0))
}

/// An action answered: notes what it made, then does the next.
fn act(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    match ACTIONS[state.cursor] {
        Action::File => {
            let issue = agentrq::parse(&step.result)?;
            state.issue_id = agentrq::id_of(&issue);
            state.identifier = agentrq::identifier_of(&issue).or_else(|| state.issue_id.clone());
        }
        Action::Dispatch => state.dispatched = true,
    }
    let cursor = state.cursor + 1;
    Ok(next_action(state, cursor))
}

/// An action failed: notes it, then does the next.
fn act_failed(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    let why = step.error.clone().unwrap_or_default();
    state
        .failed
        .push(format!("{}: {why}", ACTIONS[state.cursor].label()));
    let cursor = state.cursor + 1;
    Ok(next_action(state, cursor))
}

/// Does the first action from `from` on that can be done, or ends the run.
fn next_action(mut state: State, from: usize) -> Next {
    for (index, action) in ACTIONS.iter().enumerate().skip(from) {
        let call = match action {
            Action::File => Some(agentrq::issue_create(&NewIssue {
                project_id: &state.project_id,
                title: &state.alert.issue_title(),
                description: &state.description(),
                priority: Some(state.priority.as_str()),
                milestone_id: None,
            })),
            Action::Dispatch => state
                .issue_id
                .as_deref()
                .zip(state.workspace_id.as_deref())
                .filter(|_| state.above())
                .map(|(issue, workspace)| agentrq::issue_work_on(issue, workspace)),
        };
        if let Some(call) = call {
            state.cursor = index;
            let line = format!("{} for {}", action.label(), state.alert.key);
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

#[cfg(test)]
mod tests;
