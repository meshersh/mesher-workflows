// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! `pr-ci-loop`: when CI fails on a pull request, read the failed jobs'
//! logs, re-run the jobs when the failure looks flaky, and hand a real
//! failure back to the AgentRQ agent that opened the pull request.
//!
//! The github hook starts it on `ci.failed` (GitHub's `workflow_run`
//! webhook); buildkite `build.failed` and circleci `workflow.failed` start
//! it too, with what their webhooks say and no logs. The failure is
//! classified `flaky`, `infra` or `real`. A flaky or infra failure of a
//! GitHub run is re-run while its attempt is at most `/maxReruns`. Any
//! other gets a diagnosis from the model, which goes to the AgentRQ task the
//! pull request names (its title `(…)` or its branch `<id>/…`) as a
//! `task followUp`, or else to a new task in the repository's workspace,
//! and to the pull request as a comment.

// A step function takes its Step by value: that is the SDK's StepFn.
#![allow(clippy::needless_pass_by_value)]

mod ci;

use mesher_sdk::workflow::{self, Failure, Next, Step, StepFn, StepResult};
use mesher_sdk::{Connector, ConnectorError, ToolRequest, ToolResponse};
use mesher_workflow_kit::github::{self, Repo};
use mesher_workflow_kit::{CallExt, Settings, agentrq, decide, llm, taskref, text};
use serde_json::json;

use ci::{ACTIONS, Action, KINDS, Run, Source, State};

mesher_sdk::manifest!("manifest.json");

/// The workflow's name, as its messages are signed.
const NAME: &str = "pr-ci-loop";

/// The workflow.
#[derive(Debug)]
pub struct PrCiLoop;

/// The step functions the manifest names.
const STEPS: &[(&str, StepFn)] = &[
    ("start", start),
    ("logs", logs),
    ("classified", classified),
    ("rerun", rerun),
    ("rerun_failed", rerun_failed),
    ("diagnosed", diagnosed),
    ("act", act),
    ("act_failed", act_failed),
];

impl Connector for PrCiLoop {
    fn call_tool(request: ToolRequest) -> Result<ToolResponse, ConnectorError> {
        workflow::route(&request, STEPS)
    }
}

mesher_sdk::export_connector!(PrCiLoop);

/// Reads the run; fetches the failed jobs' logs of a GitHub run, or
/// classifies the others from what their webhook says.
fn start(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let event = step.run.input["event"].as_str().unwrap_or_default();
    let run = Run::from_event(event, &step.run.input["payload"])?;
    if !settings.has_repo(&run.repo) {
        return Ok(Next::done(json!({"skipped": "repo"}))
            .summary(format!("Skipped: {} is not in /repos", run.repo)));
    }
    let state = State {
        workspace_id: settings.repo(&run.repo, "workspaceId")?,
        task_id: taskref::find(run.title.as_deref(), Some(&run.branch)).map(str::to_owned),
        run,
        ..State::default()
    };
    let place = state.run.place();
    if let (Source::Github, Some(run_id), Some(repo)) =
        (state.run.source, state.run.id, Repo::parse(&state.run.repo))
    {
        let tail: u64 = settings.or("/logs/tailLines", 300)?;
        return Ok(Next::new()
            .call_to(repo.failed_job_logs(run_id, tail), "logs")
            .catch("logs")
            .state(json!(state))
            .summary(format!("Reading the failed jobs' logs of {place}")));
    }
    let state = State {
        no_logs: Some("the CI's webhook carries no logs".to_owned()),
        ..state
    };
    classify(&settings, state)
}

/// Notes the logs (or why there are none), then classifies the failure.
fn logs(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let mut state: State = step.state_as()?;
    if let Some(why) = &step.error {
        state.no_logs = Some(why.clone());
    } else {
        let cut = text::tail(&github::logs_text(&step.result)?, settings.max_bytes()?);
        state.logs_cut = cut.was_cut();
        state.logs = cut.text;
    }
    classify(&settings, state)
}

fn classify(settings: &Settings<'_>, state: State) -> StepResult {
    let call = decide::classify(
        settings,
        "Why did this CI run fail?",
        &KINDS,
        &state.evidence(),
    )?;
    let summary = format!("Classifying the failure on {}", state.run.place());
    Ok(Next::new()
        .call_to(call, "classified")
        .state(json!(state))
        .summary(summary))
}

/// Re-runs a flaky GitHub run while it has re-runs left; otherwise has the
/// model diagnose the failure.
fn classified(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let mut state: State = step.state_as()?;
    state.kind = decide::parse_classify(&step.result)?.choice;
    let max_reruns: u64 = settings.or("/maxReruns", 1)?;
    let retry =
        ["flaky", "infra"].contains(&state.kind.as_str()) && state.run.attempt <= max_reruns;
    if let (true, Source::Github, Some(run_id), Some(repo)) = (
        retry,
        state.run.source,
        state.run.id,
        Repo::parse(&state.run.repo),
    ) {
        let summary = format!(
            "Re-running the failed jobs on {} ({}, attempt {} of {})",
            state.run.place(),
            state.kind,
            state.run.attempt,
            max_reruns + 1
        );
        return Ok(Next::new()
            .call_to(repo.rerun_failed_jobs(run_id), "rerun")
            .catch("rerun_failed")
            .state(json!(state))
            .summary(summary));
    }
    diagnose(&settings, state)
}

fn diagnose(settings: &Settings<'_>, state: State) -> StepResult {
    let prompt = llm::Prompt::new(ci::SYSTEM, state.prompt())
        .json("diagnosis", ci::schema())
        .max_tokens(2000);
    let call = llm::request(settings, &prompt)?;
    let summary = format!(
        "Diagnosing the {} failure on {}",
        state.kind,
        state.run.place()
    );
    Ok(Next::new()
        .call_to(call, "diagnosed")
        .state(json!(state))
        .summary(summary))
}

/// The jobs run again: the run ends here.
fn rerun(step: Step) -> StepResult {
    let state: State = step.state_as()?;
    Ok(
        Next::done(json!({"rerun": true, "kind": state.kind, "attempt": state.run.attempt}))
            .summary(format!(
                "Re-ran the failed jobs on {}: the failure looked {}",
                state.run.place(),
                state.kind
            )),
    )
}

/// The re-run was refused: diagnose it instead.
fn rerun_failed(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    let why = step.error.clone().unwrap_or_default();
    state.failed.push(format!("Re-running: {why}"));
    diagnose(&Settings::of(&step), state)
}

/// Notes the diagnosis, then hands it on.
fn diagnosed(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    state.diagnosis = serde_json::from_value(llm::parse_json(&step.result)?).map_err(|err| {
        Failure::new(format!("the diagnosis: {err}")).summary("The model's diagnosis did not fit")
    })?;
    next_action(&Settings::of(&step), state, 0)
}

/// An action answered: notes what it made, then does the next.
fn act(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    match ACTIONS[state.cursor] {
        Action::ReadPr => {
            let pr = github::parse(&step.result)?;
            let title = pr["title"].as_str().unwrap_or_default();
            state.task_id = taskref::in_title(title).map(str::to_owned);
        }
        Action::FollowUp => state.followed_up = true,
        Action::NewTask => {
            let task = agentrq::parse(&step.result)?;
            state.new_task = Some(agentrq::id_of(&task).unwrap_or_default());
        }
        Action::Comment => state.commented = true,
    }
    let cursor = state.cursor + 1;
    next_action(&Settings::of(&step), state, cursor)
}

/// An action failed: notes it and does the next. A refused follow-up
/// (the task is in another workspace, say) falls back to a new task.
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
    let comment: bool = settings.or("/github/comment", true)?;
    let repo = Repo::parse(&state.run.repo);
    let markdown = state.diagnosis.markdown(&state.run, &state.kind);
    for (index, action) in ACTIONS.iter().enumerate().skip(from) {
        let workspace = state.workspace_id.as_deref();
        let call = match action {
            Action::ReadPr => match (&state.task_id, state.run.pr, state.run.source, &repo) {
                (None, Some(pr), Source::Github, Some(repo)) => Some(repo.pull_request(pr)),
                _ => None,
            },
            Action::FollowUp => state.task_id.as_deref().zip(workspace).map(|(task, ws)| {
                agentrq::task_follow_up(ws, task, &agentrq::signed(&markdown, NAME))
            }),
            Action::NewTask => workspace.filter(|_| !state.followed_up).map(|ws| {
                let title = text::line(
                    &format!(
                        "Fix CI on {}: {}",
                        state.run.place(),
                        state.diagnosis.headline
                    ),
                    120,
                );
                agentrq::task_create(ws, &title, &agentrq::signed(&markdown, NAME))
            }),
            Action::Comment => match (state.run.pr, &repo) {
                (Some(pr), Some(repo)) if comment => Some(repo.comment(
                    pr,
                    &format!("{markdown}\n\n<sub>mesher workflow {NAME}</sub>"),
                )),
                _ => None,
            },
        };
        if let Some(call) = call {
            state.cursor = index;
            let line = format!("{} for {}", action.label(), state.run.place());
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
