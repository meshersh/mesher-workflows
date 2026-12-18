// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! `incident-to-fix`: when production alerts, file it in AgentRQ with a
//! root-cause hypothesis and hand it to the service's agents.
//!
//! The sentry (`issue.created`, `issue.regressed`, `issue.escalating`),
//! datadog (`monitor.triggered`), alertmanager (`alert.firing`) and
//! pagerduty (`incident.triggered`) hooks start it. The alert is normalised
//! to one shape with a key (a Sentry short ID, `dd-<monitor>`,
//! `am-<fingerprint>`, `pd-<incident>`). An open AgentRQ issue with that key
//! in its title ends the run: it is already being handled. Otherwise a
//! decision model scores it, the model writes a root-cause hypothesis
//! (after reading the Sentry event, for a Sentry issue), and it is filed as
//! an `urgent` or `high` issue, dispatched with `issue workOn` to the
//! service's workspace, and posted to Discord.

// A step function takes its Step by value: that is the SDK's StepFn.
#![allow(clippy::needless_pass_by_value)]

mod incident;

use mesher_sdk::workflow::{self, Failure, Next, Step, StepFn, StepResult};
use mesher_sdk::{Connector, ConnectorError, ToolRequest, ToolResponse};
use mesher_workflow_kit::agentrq::{self, NewIssue};
use mesher_workflow_kit::{CallExt, Settings, decide, llm, notify, remote, sentry, settings};
use serde_json::json;

use incident::{ACTIONS, Action, Incident, Source, State};

mesher_sdk::manifest!("manifest.json");

/// The workflow.
#[derive(Debug)]
pub struct IncidentToFix;

/// The step functions the manifest names.
const STEPS: &[(&str, StepFn)] = &[
    ("start", start),
    ("searched", searched),
    ("scored", scored),
    ("sentry_read", sentry_read),
    ("hypothesised", hypothesised),
    ("act", act),
    ("act_failed", act_failed),
];

impl Connector for IncidentToFix {
    fn call_tool(request: ToolRequest) -> Result<ToolResponse, ConnectorError> {
        workflow::route(&request, STEPS)
    }
}

mesher_sdk::export_connector!(IncidentToFix);

/// The setting `key` of the service `service`, at `/services/<service>/<key>`.
fn service_setting(
    settings: &Settings<'_>,
    service: &str,
    key: &str,
) -> Result<Option<String>, Failure> {
    settings.get(&format!(
        "/services/{}/{}",
        settings::token(service),
        settings::token(key)
    ))
}

/// Normalises the alert, then looks for an open issue filed for it.
fn start(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let event = step.run.input["event"].as_str().unwrap_or_default();
    let incident = Incident::from_event(event, &step.run.input["payload"])?;
    let project_id = match service_setting(&settings, &incident.service, "projectId")? {
        Some(project) => project,
        None => settings.require("/agentrq/projectId")?,
    };
    let workspace_id = match service_setting(&settings, &incident.service, "workspaceId")? {
        Some(workspace) => Some(workspace),
        None => settings.get("/defaultWorkspaceId")?,
    };
    let search = agentrq::issue_search_where(json!({"projectId": project_id, "q": incident.key}));
    let summary = format!("Looking for an open issue for {}", incident.key);
    let state = State {
        incident,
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
        if let Some(open) = incident::open_duplicate(&rows, &state.incident.key) {
            return Ok(
                Next::done(json!({"duplicate": open.identifier})).summary(format!(
                    "Skipped: {} is already open as {}",
                    state.incident.key, open.identifier
                )),
            );
        }
    }
    let call = decide::score(
        &settings,
        incident::QUESTION,
        &incident::LEVELS,
        &state.incident.facts(),
    )?;
    let summary = format!("Scoring {}", state.incident.key);
    Ok(Next::new()
        .call_to(call, "scored")
        .state(json!(state))
        .summary(summary))
}

/// Notes the score; reads the Sentry event of a Sentry issue, then asks
/// for a hypothesis.
fn scored(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let mut state: State = step.state_as()?;
    state.score = decide::parse_score(&step.result)?;
    let urgent_at: f64 = settings.or("/incident/urgentAt", 2.5)?;
    let priority = if state.score >= urgent_at {
        "urgent"
    } else {
        "high"
    };
    priority.clone_into(&mut state.priority);
    let read: bool = settings.or("/sentry/read", true)?;
    if read && state.incident.source == Source::Sentry && !state.incident.url.is_empty() {
        let summary = format!("Reading the Sentry event of {}", state.incident.key);
        return Ok(Next::new()
            .call_to(sentry::issue_details(&state.incident.url), "sentry_read")
            .catch("sentry_read")
            .state(json!(state))
            .summary(summary));
    }
    hypothesise(&settings, state)
}

/// Keeps the Sentry event (or why there is none), then asks for a
/// hypothesis.
fn sentry_read(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    if let Some(why) = &step.error {
        state
            .failed
            .push(format!("Reading the Sentry event: {why}"));
    } else {
        state.event_text = Some(incident::event_text(&remote::text(&step.result)?));
    }
    hypothesise(&Settings::of(&step), state)
}

fn hypothesise(settings: &Settings<'_>, state: State) -> StepResult {
    let prompt = llm::Prompt::new(incident::SYSTEM, state.prompt())
        .json("hypothesis", incident::schema())
        .max_tokens(2000);
    let call = llm::request(settings, &prompt)?;
    let summary = format!("Writing a hypothesis for {}", state.incident.key);
    Ok(Next::new()
        .call_to(call, "hypothesised")
        .state(json!(state))
        .summary(summary))
}

/// Notes the hypothesis, then files the issue.
fn hypothesised(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    state.hypothesis = serde_json::from_value(llm::parse_json(&step.result)?).map_err(|err| {
        Failure::new(format!("the hypothesis: {err}")).summary("The model's hypothesis did not fit")
    })?;
    next_action(&Settings::of(&step), state, 0)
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
        Action::Announce => state.announced = true,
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
    for (index, action) in ACTIONS.iter().enumerate().skip(from) {
        let call = match action {
            Action::File => Some(agentrq::issue_create(&NewIssue {
                project_id: &state.project_id,
                title: &state.incident.issue_title(),
                description: &state.description(),
                priority: Some(state.priority.as_str()),
                milestone_id: None,
            })),
            Action::Dispatch => state
                .issue_id
                .as_deref()
                .zip(state.workspace_id.as_deref())
                .map(|(issue, workspace)| agentrq::issue_work_on(issue, workspace)),
            Action::Announce => channel
                .as_deref()
                .map(|channel| notify::discord(channel, &state.announcement())),
        };
        if let Some(call) = call {
            state.cursor = index;
            let line = format!("{} for {}", action.label(), state.incident.key);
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
