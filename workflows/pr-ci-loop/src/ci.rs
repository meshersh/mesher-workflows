// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! A failed CI run, read from GitHub, Buildkite or CircleCI, and what the
//! run has learned of it.

use std::fmt::Write as _;

use mesher_sdk::workflow::Failure;
use mesher_workflow_kit::text;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The kinds of failure, with what each means.
pub(crate) const KINDS: [(&str, &str); 3] = [
    (
        "flaky",
        "A test or job that fails now and then on the same code: a timeout, a race, a retry that ran out",
    ),
    (
        "infra",
        "The CI itself failed: a runner, the network, a registry, a cache, a quota",
    ),
    (
        "real",
        "The change broke the build or a test, and running it again will fail the same way",
    ),
];

/// The most bytes of the log the decision reads: the end, where it failed.
pub(crate) const DECIDE_MAX_BYTES: usize = 20_000;

/// What the model is told.
pub(crate) const SYSTEM: &str = "You diagnose failed CI runs for the AI coding agent that opened \
    the pull request. From the run and the end of its failed jobs' logs, answer: headline, one \
    line on what failed; cause, why, citing the log; fix, what to change, concretely; files, \
    the paths most likely involved. Say so when the logs do not show the cause. Do not invent \
    output the logs do not have.";

/// Where the run came from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Source {
    /// GitHub Actions: logs and re-runs through `github-actions`.
    #[default]
    Github,
    /// Buildkite: what the webhook says only.
    Buildkite,
    /// CircleCI: what the webhook says only.
    Circleci,
}

/// A failed run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Run {
    pub(crate) source: Source,
    /// `owner/name` on GitHub.
    pub(crate) repo: String,
    /// The Actions run's id.
    pub(crate) id: Option<u64>,
    /// 1 for the first attempt.
    pub(crate) attempt: u64,
    /// The workflow or pipeline.
    pub(crate) name: String,
    pub(crate) branch: String,
    pub(crate) url: String,
    /// The pull request's number.
    pub(crate) pr: Option<u64>,
    /// The pull request's title, when the payload has it.
    pub(crate) title: Option<String>,
}

impl Run {
    /// The run an event describes: github `ci.failed`, buildkite
    /// `build.failed` or circleci `workflow.failed`.
    pub(crate) fn from_event(event: &str, payload: &Value) -> Result<Self, Failure> {
        let text = |pointer: &str| {
            payload
                .pointer(pointer)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let run = match event {
            "ci.failed" => Self {
                source: Source::Github,
                repo: text("/repository/full_name"),
                id: payload.pointer("/workflow_run/id").and_then(Value::as_u64),
                attempt: payload
                    .pointer("/workflow_run/run_attempt")
                    .and_then(Value::as_u64)
                    .unwrap_or(1),
                name: text("/workflow_run/name"),
                branch: text("/workflow_run/head_branch"),
                url: text("/workflow_run/html_url"),
                pr: payload
                    .pointer("/workflow_run/pull_requests/0/number")
                    .and_then(Value::as_u64),
                title: payload
                    .pointer("/workflow_run/display_title")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            },
            "build.failed" => Self {
                source: Source::Buildkite,
                repo: repo_of_url(&text("/build/pipeline/repository")).unwrap_or_default(),
                attempt: 1,
                name: text("/build/pipeline/name"),
                branch: text("/build/branch"),
                url: text("/build/web_url"),
                pr: text("/build/pull_request/id").parse().ok(),
                ..Self::default()
            },
            "workflow.failed" => Self {
                source: Source::Circleci,
                repo: repo_of_url(&text("/pipeline/vcs/origin_repository_url")).unwrap_or_default(),
                attempt: 1,
                name: text("/workflow/name"),
                branch: text("/pipeline/vcs/branch"),
                url: text("/workflow/url"),
                ..Self::default()
            },
            other => {
                return Err(
                    Failure::new(format!("no failed run in the event {other:?}")).summary(format!(
                        "Stopped: {other:?} is not a CI failure this workflow reads"
                    )),
                );
            }
        };
        if run.repo.is_empty() {
            return Err(Failure::new("the payload names no GitHub repository")
                .summary("Stopped: the CI run names no GitHub repository"));
        }
        Ok(run)
    }

    /// `owner/name#pr`, or the branch when there is no pull request.
    pub(crate) fn place(&self) -> String {
        match self.pr {
            Some(pr) => format!("{}#{pr}", self.repo),
            None => format!("{}@{}", self.repo, self.branch),
        }
    }

    /// What the decision and the model read of the run.
    pub(crate) fn facts(&self) -> Value {
        json!({
            "ci": self.source,
            "repository": self.repo,
            "workflow": self.name,
            "branch": self.branch,
            "attempt": self.attempt,
            "url": self.url,
        })
    }
}

/// `owner/name` of a GitHub repository URL: `https://github.com/o/n`,
/// `git@github.com:o/n.git`.
pub(crate) fn repo_of_url(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("git@github.com:"))?;
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let mut parts = rest.split('/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(owner), Some(name), None) if !owner.is_empty() && !name.is_empty() => {
            Some(format!("{owner}/{name}"))
        }
        _ => None,
    }
}

/// The model's diagnosis.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Diagnosis {
    pub(crate) headline: String,
    pub(crate) cause: String,
    pub(crate) fix: String,
    pub(crate) files: Vec<String>,
}

impl Diagnosis {
    /// The diagnosis as markdown, for a follow-up, a task or a comment.
    pub(crate) fn markdown(&self, run: &Run, kind: &str) -> String {
        let mut text = format!(
            "**CI failed** on `{}` ({}, attempt {}): {}\n\n{}\n\n**Cause:** {}\n\n**Fix:** {}",
            run.branch, run.name, run.attempt, kind, self.headline, self.cause, self.fix
        );
        if !self.files.is_empty() {
            let _ = write!(text, "\n\n**Files:** {}", self.files.join(", "));
        }
        if !run.url.is_empty() {
            let _ = write!(text, "\n\nRun: {}", run.url);
        }
        text
    }
}

/// The JSON schema the model answers in.
pub(crate) fn schema() -> Value {
    let text = json!({"type": "string"});
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["headline", "cause", "fix", "files"],
        "properties": {
            "headline": text,
            "cause": text,
            "fix": text,
            "files": {"type": "array", "items": {"type": "string"}}
        }
    })
}

/// One thing the run does once it has a diagnosis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Action {
    /// Read the pull request's title, to find the task in it.
    ReadPr,
    /// `task followUp` on the task the pull request names.
    FollowUp,
    /// `task create` in the repository's workspace, when no task took it.
    NewTask,
    /// A comment on the pull request.
    Comment,
}

/// The actions, in order: each is skipped when it cannot be done.
pub(crate) const ACTIONS: [Action; 4] = [
    Action::ReadPr,
    Action::FollowUp,
    Action::NewTask,
    Action::Comment,
];

impl Action {
    /// What it does, for a summary.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::ReadPr => "Reading the pull request",
            Self::FollowUp => "Following up on the agent's task",
            Self::NewTask => "Creating a task for an agent",
            Self::Comment => "Commenting on the pull request",
        }
    }
}

/// What the run knows, passed from step to step.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct State {
    pub(crate) run: Run,
    pub(crate) workspace_id: Option<String>,
    /// The end of the failed jobs' logs.
    pub(crate) logs: String,
    /// Why there are no logs, when there are none.
    pub(crate) no_logs: Option<String>,
    pub(crate) logs_cut: bool,
    pub(crate) kind: String,
    pub(crate) diagnosis: Diagnosis,
    pub(crate) task_id: Option<String>,
    pub(crate) cursor: usize,
    pub(crate) followed_up: bool,
    pub(crate) new_task: Option<String>,
    pub(crate) commented: bool,
    pub(crate) failed: Vec<String>,
}

impl State {
    /// What the decision reads: the run and the end of its logs.
    pub(crate) fn evidence(&self) -> Value {
        let mut facts = self.run.facts();
        facts["logs"] = json!(text::tail(&self.logs, DECIDE_MAX_BYTES).text);
        facts
    }

    /// The model's prompt.
    pub(crate) fn prompt(&self) -> String {
        let logs = match &self.no_logs {
            Some(why) => format!("(no logs: {why})"),
            None => self.logs.clone(),
        };
        format!(
            "Run: {}\nClassified as: {}\n\nEnd of the failed jobs' logs:\n{logs}",
            self.run.facts(),
            self.kind
        )
    }

    /// What the run did, in a line: counts and names, no log, no message.
    pub(crate) fn summary(&self) -> String {
        let mut line = format!("CI failure on {} ({})", self.run.place(), self.kind);
        if self.followed_up {
            let _ = write!(
                line,
                ": diagnosis sent to task {}",
                self.task_id.as_deref().unwrap_or_default()
            );
        } else if let Some(task) = &self.new_task {
            let _ = write!(line, ": new task {task} created");
        } else {
            line.push_str(": diagnosed; no AgentRQ task took it");
        }
        if self.commented {
            line.push_str("; commented on the pull request");
        }
        if !self.failed.is_empty() {
            let _ = write!(line, "; {} actions failed", self.failed.len());
        }
        if self.logs_cut {
            line.push_str("; logs cut to /limits/maxBytes");
        }
        line
    }

    /// What the run leaves behind.
    pub(crate) fn outcome(&self) -> Value {
        json!({
            "repo": self.run.repo,
            "pr": self.run.pr,
            "kind": self.kind,
            "taskId": self.task_id,
            "followedUp": self.followed_up,
            "newTask": self.new_task,
            "commented": self.commented,
            "failed": self.failed,
            "diagnosis": self.diagnosis,
        })
    }
}
