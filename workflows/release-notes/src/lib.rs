// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! `release-notes`: when a release is published, write its notes from the
//! pull requests merged since the one before, and send them where people
//! read them.
//!
//! The github hook starts it on `release.published`; a manual run takes
//! `{repo, tag}`. It finds the release and the one before it with
//! `list_releases` (skipping drafts, and prereleases unless this is one),
//! searches the pull requests merged between the two, and has the model
//! group them into notes. The notes are saved as a Pano doc, sent to the
//! docs workspace as a task to publish the changelog, and announced on
//! Discord: one after the other, since a run has no fan-in. The release's
//! own body is left alone: GitHub's MCP server has no tool that edits a
//! release.

// A step function takes its Step by value: that is the SDK's StepFn.
#![allow(clippy::needless_pass_by_value)]

mod notes;

use std::fmt::Write as _;

use mesher_sdk::workflow::{self, Failure, Next, Step, StepFn, StepResult};
use mesher_sdk::{Connector, ConnectorError, ToolRequest, ToolResponse};
use mesher_workflow_kit::github::{self, Repo};
use mesher_workflow_kit::{CallExt, Settings, agentrq, llm, notify};
use serde_json::{Value, json};

use notes::{ACTIONS, Action, Notes, Pull, State};

mesher_sdk::manifest!("manifest.json");

/// The workflow's name, as its messages are signed.
const NAME: &str = "release-notes";

/// How many releases are read to find this one and the one before.
const RELEASES: u32 = 30;

/// The workflow.
#[derive(Debug)]
pub struct ReleaseNotes;

/// The step functions the manifest names.
const STEPS: &[(&str, StepFn)] = &[
    ("start", start),
    ("releases", releases),
    ("pulls", pulls),
    ("written", written),
    ("act", act),
    ("act_failed", act_failed),
];

impl Connector for ReleaseNotes {
    fn call_tool(request: ToolRequest) -> Result<ToolResponse, ConnectorError> {
        workflow::route(&request, STEPS)
    }
}

mesher_sdk::export_connector!(ReleaseNotes);

fn repo_of(full_name: &str) -> Result<Repo, Failure> {
    Repo::parse(full_name).ok_or_else(|| {
        Failure::new(format!("{full_name:?} is not owner/name"))
            .summary("Stopped: the repository is not owner/name")
    })
}

/// Reads which release; lists the newest releases to find it and the one
/// before.
fn start(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let (full_name, tag) = notes::target(&step.run.input)?;
    if !settings.has_repo(&full_name) {
        return Ok(Next::done(json!({"skipped": "repo"}))
            .summary(format!("Skipped: {full_name} is not in /repos")));
    }
    let repo = repo_of(&full_name)?;
    let state = State {
        repo: full_name,
        release: notes::Release {
            tag,
            ..notes::Release::default()
        },
        ..State::default()
    };
    Ok(Next::new()
        .call_to(repo.releases(RELEASES), "releases")
        .state(json!(state))
        .summary(format!("Finding the release before {}", state.place())))
}

/// Finds the release and the one before; searches the pull requests
/// merged between them.
fn releases(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let mut state: State = step.state_as()?;
    let list = github::items_of(&github::parse(&step.result)?, &["releases"]);
    let Some((release, previous)) = notes::this_and_previous(&list, &state.release.tag) else {
        return Err(Failure::new(format!(
            "no release {} among the newest {RELEASES}",
            state.release.tag
        ))
        .summary(format!(
            "Stopped: {} is not among the newest {RELEASES} releases",
            state.place()
        )));
    };
    let max: u32 = settings.or("/notes/maxPullRequests", 100)?;
    let since = previous
        .as_ref()
        .map(|p| p.at.clone())
        .filter(|at| !at.is_empty());
    let call = repo_of(&state.repo)?.merged_pull_requests(since.as_deref(), &release.at, max);
    state.release = release;
    state.previous = previous;
    let summary = format!("Collecting the pull requests merged for {}", state.place());
    Ok(Next::new()
        .call_to(call, "pulls")
        .state(json!(state))
        .summary(summary))
}

/// Keeps the pull requests; has the model write the notes.
fn pulls(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let mut state: State = step.state_as()?;
    let answer = github::parse(&step.result)?;
    let items = github::items_of(&answer, &["items"]);
    let max: usize = settings.or("/notes/maxPullRequests", 100)?;
    state.pulls = items.iter().take(max).map(Pull::of).collect();
    state.total = answer
        .get("total_count")
        .and_then(Value::as_u64)
        .unwrap_or(items.len() as u64);
    if state.pulls.is_empty() {
        state.notes = Notes {
            headline: "No pull requests were merged for this release.".to_owned(),
            sections: Vec::new(),
        };
        return next_action(&settings, state, 0);
    }
    let prompt = llm::Prompt::new(notes::SYSTEM, state.prompt(settings.max_bytes()?))
        .json("notes", notes::schema())
        .max_tokens(4000);
    let call = llm::request(&settings, &prompt)?;
    let summary = format!(
        "Writing notes for {} from {} pull requests",
        state.place(),
        state.pulls.len()
    );
    Ok(Next::new()
        .call_to(call, "written")
        .state(json!(state))
        .summary(summary))
}

/// Notes what the model wrote, then sends it on.
fn written(step: Step) -> StepResult {
    let mut state: State = step.state_as()?;
    state.notes = serde_json::from_value(llm::parse_json(&step.result)?).map_err(|err| {
        Failure::new(format!("the notes: {err}")).summary("The model's notes did not fit")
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
        Action::Docs => {
            state.docs_task =
                Some(agentrq::id_of(&agentrq::parse(&step.result)?).unwrap_or_default());
        }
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
    let ttl: Option<u32> = settings.get("/pano/ttlDays")?;
    let docs_workspace = match settings.repo(&state.repo, "docsWorkspaceId")? {
        Some(workspace) => Some(workspace),
        None => settings.get::<String>("/docs/workspaceId")?,
    };
    let channel: Option<String> = settings.get("/notify/discord/channelId")?;
    let markdown = state.markdown();
    for (index, action) in ACTIONS.iter().enumerate().skip(from) {
        let call = match action {
            Action::Save => Some(agentrq::pano_save(
                &format!("{} release notes", state.place()),
                &markdown,
                ttl,
            )),
            Action::Docs => docs_workspace.as_deref().map(|workspace| {
                let mut body = format!(
                    "Publish the release notes of {} to the changelog, as the project's docs do it.",
                    state.place()
                );
                if let Some(doc) = state.doc_id.as_deref().filter(|d| !d.is_empty()) {
                    let _ = write!(body, " They are also in the Pano doc {}.", agentrq::pano_link(doc));
                }
                body.push_str("\n\n");
                body.push_str(&markdown);
                agentrq::task_create(
                    workspace,
                    &format!("Publish the changelog for {}", state.place()),
                    &agentrq::signed(&body, NAME),
                )
            }),
            Action::Announce => channel.as_deref().map(|channel| {
                notify::discord(
                    channel,
                    &format!(
                        "**{}** is out: {} ({} pull requests) {}",
                        state.place(),
                        state.notes.headline,
                        state.pulls.len(),
                        state.release.url
                    ),
                )
            }),
        };
        if let Some(call) = call {
            state.cursor = index;
            let line = format!("{} for {}", action.label(), state.place());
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
