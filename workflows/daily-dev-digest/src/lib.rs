// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! `daily-dev-digest`: each weekday morning, what shipped, what is blocked,
//! what waits on you, which pull requests to review and which errors are
//! new, as one Pano doc.
//!
//! A schedule starts it (`0 9 * * mon-fri`, in the time zone chosen at
//! import). It asks the built-in `time` connector for the time, then reads
//! everything since the last digest (24 hours; 72 on a Monday): AgentRQ
//! `task changes`, the tasks awaiting a reply (`task listAll`), the ongoing
//! and blocked issues (`issue search`), each repository's open pull
//! requests and failing GitHub Actions workflows, and optionally Sentry's
//! new issues. A run has no fan-in, so they are read one after the other,
//! and one that fails is noted and skipped. The model writes the digest; it
//! is saved as a Pano doc (14 days), and, when something needs you, a task
//! for you ("N things need you") links to it. A Discord or Gmail copy is
//! optional.

// A step function takes its Step by value: that is the SDK's StepFn.
#![allow(clippy::needless_pass_by_value)]

mod digest;

use mesher_sdk::workflow::{self, Failure, Next, Step, StepFn, StepResult};
use mesher_sdk::{Connector, ConnectorError, ToolRequest, ToolResponse};
use mesher_workflow_kit::github::{self, Repo};
use mesher_workflow_kit::{Call, CallExt, Settings, agentrq, clock, llm, notify, remote, sentry};
use serde_json::{Map, Value, json};

use digest::{ACTIONS, Action, Gather, Pull, State};

mesher_sdk::manifest!("manifest.json");

/// The workflow's name, as its messages are signed.
const NAME: &str = "daily-dev-digest";

/// The most repositories read.
const MAX_REPOS: usize = 10;

/// The workflow.
#[derive(Debug)]
pub struct DailyDevDigest;

/// The step functions the manifest names.
const STEPS: &[(&str, StepFn)] = &[
    ("start", start),
    ("clock", clock_read),
    ("gathered", gathered),
    ("gather_failed", gather_failed),
    ("written", written),
    ("act", act),
    ("act_failed", act_failed),
];

impl Connector for DailyDevDigest {
    fn call_tool(request: ToolRequest) -> Result<ToolResponse, ConnectorError> {
        workflow::route(&request, STEPS)
    }
}

mesher_sdk::export_connector!(DailyDevDigest);

/// Asks for the time in the digest's time zone.
fn start(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let zone: String = settings.or("/digest/timeZone", "UTC".to_owned())?;
    Ok(Next::new()
        .call_to(clock::now(Some(&zone)), "clock")
        .summary(format!("Reading the time in {zone}")))
}

/// Works out since when, and what to read; reads the first.
fn clock_read(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let now = clock::parse_now(&step.result)?;
    let monday = if now.weekday == "Monday" { 72 } else { 24 };
    let hours = match step.run.input.get("lookbackHours").and_then(Value::as_i64) {
        Some(hours) => hours,
        None => settings.or("/digest/lookbackHours", monday)?,
    };
    let mut plan = vec![
        Gather::Changes,
        Gather::Awaiting,
        Gather::Ongoing,
        Gather::Blocked,
    ];
    let repos: Map<String, Value> = settings.or("/repos", Map::new())?;
    for repo in repos.keys().take(MAX_REPOS) {
        plan.push(Gather::PullRequests(repo.clone()));
        plan.push(Gather::Runs(repo.clone()));
    }
    let organization: Option<String> = settings.get("/sentry/organizationSlug")?;
    if organization.is_some() {
        plan.push(Gather::Errors);
    }
    let state = State {
        date: now.date.clone(),
        since: now.hours_ago(hours),
        hours,
        plan,
        ..State::default()
    };
    gather_next(&settings, state)
}

/// The call that reads `what`, or `None` when it cannot be read.
fn call_for(
    settings: &Settings<'_>,
    what: &Gather,
    state: &State,
) -> Result<Option<Call>, Failure> {
    let project: Option<String> = settings.get("/agentrq/projectId")?;
    let issues = |mut filter: Value| {
        if let Some(project) = &project {
            filter["projectId"] = json!(project);
        }
        agentrq::issue_search_where(filter)
    };
    Ok(match what {
        Gather::Changes => Some(agentrq::task_changes(&state.since, 100)),
        Gather::Awaiting => Some(agentrq::task_list_all(
            json!({"awaitingReply": true, "limit": 50}),
        )),
        Gather::Ongoing => Some(issues(json!({"status": "ongoing"}))),
        Gather::Blocked => Some(issues(json!({"blocked": true}))),
        Gather::PullRequests(repo) => Repo::parse(repo).map(|r| r.open_pull_requests(30)),
        Gather::Runs(repo) => Repo::parse(repo).map(|r| r.finished_runs(digest::RUNS)),
        Gather::Errors => {
            let organization: String = settings.require("/sentry/organizationSlug")?;
            let period = if state.hours <= 24 { "24h" } else { "7d" };
            Some(sentry::new_unresolved_issues(&organization, period, 10))
        }
    })
}

/// Reads the next thing; after the last, asks the model for the digest.
fn gather_next(settings: &Settings<'_>, mut state: State) -> StepResult {
    while let Some(what) = state.plan.get(state.gathering).cloned() {
        if let Some(call) = call_for(settings, &what, &state)? {
            let summary = format!("Reading {}", what.label());
            return Ok(Next::new()
                .call_to(call, "gathered")
                .catch("gather_failed")
                .state(json!(state))
                .summary(summary));
        }
        state
            .failed
            .push(format!("{}: not owner/name", what.label()));
        state.gathering += 1;
    }
    let prompt = llm::Prompt::new(digest::SYSTEM, state.prompt(settings.max_bytes()?))
        .json("digest", digest::schema())
        .max_tokens(3000);
    let call = llm::request(settings, &prompt)?;
    let summary = format!("Writing the digest for {}", state.date);
    Ok(Next::new()
        .call_to(call, "written")
        .state(json!(state))
        .summary(summary))
}

/// Keeps what was read; reads the next.
fn gathered(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    let what = state.plan.get(state.gathering).cloned();
    let answer = remote::payload(&step.result)?;
    match what {
        Some(Gather::Changes) => state.changes = agentrq::tasks_of(&answer),
        Some(Gather::Awaiting) => state.awaiting = agentrq::tasks_of(&answer),
        Some(Gather::Ongoing) => state.ongoing = agentrq::issues_of(&answer),
        Some(Gather::Blocked) => state.blocked = agentrq::issues_of(&answer),
        Some(Gather::PullRequests(repo)) => state.pulls.extend(
            github::items_of(&answer, &["items", "pull_requests"])
                .iter()
                .take(digest::MAX_PRS)
                .map(|item| Pull::of(&repo, item)),
        ),
        Some(Gather::Runs(repo)) => state.failing.extend(digest::failing(
            &repo,
            &github::items_of(&answer, &["workflow_runs"]),
        )),
        Some(Gather::Errors) => state.errors = sentry::issues_of(&answer),
        None => {}
    }
    state.gathering += 1;
    gather_next(&Settings::of(&step), state)
}

/// A read failed: notes it, reads the next.
fn gather_failed(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    let label = state
        .plan
        .get(state.gathering)
        .map_or_else(String::new, Gather::label);
    let why = step.error.clone().unwrap_or_default();
    state.failed.push(format!("{label}: {why}"));
    state.gathering += 1;
    gather_next(&Settings::of(&step), state)
}

/// Keeps the digest, then saves and sends it.
fn written(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    state.digest = serde_json::from_value(llm::parse_json(&step.result)?).map_err(|err| {
        Failure::new(format!("the digest: {err}")).summary("The model's digest did not fit")
    })?;
    next_action(&Settings::of(&step), state, 0)
}

/// An action answered: notes what it made, then does the next.
fn act(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    match ACTIONS[state.cursor] {
        Action::Save => {
            state.doc_id = Some(agentrq::id_of(&agentrq::parse(&step.result)?).unwrap_or_default());
        }
        Action::HumanTask => {
            state.task_id =
                Some(agentrq::id_of(&agentrq::parse(&step.result)?).unwrap_or_default());
        }
        Action::Discord => state.posted = true,
        Action::Email => state.emailed = true,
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
    let ttl: u32 = settings.or("/digest/ttlDays", 14)?;
    let human_task: bool = settings.or("/digest/humanTask", true)?;
    let workspace: Option<String> = settings.get("/agentrq/workspaceId")?;
    let channel: Option<String> = settings.get("/notify/discord/channelId")?;
    let to: Vec<String> = settings.or("/notify/email/to", Vec::new())?;
    for (index, action) in ACTIONS.iter().enumerate().skip(from) {
        let call = match action {
            Action::Save => Some(agentrq::pano_save(
                &format!("Dev digest {}", state.date),
                &state.markdown(),
                Some(ttl),
            )),
            Action::HumanTask => workspace
                .as_deref()
                .filter(|_| human_task && state.needs_you() > 0)
                .map(|workspace| {
                    agentrq::task_create_for(
                        workspace,
                        &state.needs_you_line(),
                        &agentrq::signed(&state.task_body(), NAME),
                        "human",
                    )
                }),
            Action::Discord => channel.as_deref().map(|channel| {
                notify::discord(
                    channel,
                    &format!(
                        "**Dev digest {}**: {}. {}\n\n{}",
                        state.date,
                        state.needs_you_line(),
                        state.digest.headline,
                        state.digest.markdown.trim()
                    ),
                )
            }),
            Action::Email => (!to.is_empty()).then(|| {
                notify::email(
                    &to,
                    &format!("Dev digest {}: {}", state.date, state.needs_you_line()),
                    &state.markdown(),
                )
            }),
        };
        if let Some(call) = call {
            state.cursor = index;
            let line = format!("{} for {}", action.label(), state.date);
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
