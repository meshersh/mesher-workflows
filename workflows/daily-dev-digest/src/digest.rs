// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! What the digest gathers, from where, and what the run has done with it.

use std::fmt::Write as _;

use mesher_workflow_kit::agentrq::{IssueRow, TaskRow};
use mesher_workflow_kit::sentry::IssueRow as SentryIssue;
use mesher_workflow_kit::text;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// What the model is told.
pub(crate) const SYSTEM: &str = "You write a developer's morning digest from what their AI \
    agents, issues, pull requests, CI and error tracker did since yesterday. Lead with what \
    needs the reader: agents waiting on an answer, blocked issues, failing CI. Then what \
    shipped (completed tasks), pull requests to review, and new errors. Markdown with short \
    sections and bullets, names and numbers, no filler; leave out an empty section. Also a \
    one-line headline. Do not invent anything the data does not show.";

/// The most pull requests read per repository.
pub(crate) const MAX_PRS: usize = 30;

/// The most runs read per repository.
pub(crate) const RUNS: u32 = 30;

/// One thing to gather.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "repo")]
pub(crate) enum Gather {
    /// AgentRQ `task changes` since the last digest.
    Changes,
    /// AgentRQ `task listAll` of the tasks awaiting a reply.
    Awaiting,
    /// AgentRQ `issue search` of the ongoing issues.
    Ongoing,
    /// AgentRQ `issue search` of the blocked issues.
    Blocked,
    /// GitHub's open pull requests of a repository.
    PullRequests(String),
    /// GitHub Actions' finished runs of a repository.
    Runs(String),
    /// Sentry's new unresolved issues.
    Errors,
}

impl Gather {
    /// What it reads, for a summary and a failure.
    pub(crate) fn label(&self) -> String {
        match self {
            Self::Changes => "the task changes".to_owned(),
            Self::Awaiting => "the tasks awaiting a reply".to_owned(),
            Self::Ongoing => "the ongoing issues".to_owned(),
            Self::Blocked => "the blocked issues".to_owned(),
            Self::PullRequests(repo) => format!("the open pull requests of {repo}"),
            Self::Runs(repo) => format!("the CI runs of {repo}"),
            Self::Errors => "the new Sentry issues".to_owned(),
        }
    }
}

/// An open pull request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Pull {
    pub(crate) repo: String,
    pub(crate) number: u64,
    pub(crate) title: String,
    pub(crate) author: String,
    pub(crate) draft: bool,
    pub(crate) url: String,
}

impl Pull {
    /// A pull request as `list_pull_requests` has it.
    pub(crate) fn of(repo: &str, item: &Value) -> Self {
        let text = |pointer: &str| {
            item.pointer(pointer)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        Self {
            repo: repo.to_owned(),
            number: item.get("number").and_then(Value::as_u64).unwrap_or(0),
            title: text::line(&text("/title"), 200),
            author: text("/user/login"),
            draft: item.get("draft").and_then(Value::as_bool) == Some(true),
            url: text("/html_url"),
        }
    }
}

/// A workflow whose newest run on a branch failed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Failing {
    pub(crate) repo: String,
    pub(crate) workflow: String,
    pub(crate) branch: String,
    pub(crate) conclusion: String,
    pub(crate) url: String,
}

/// The workflows of `runs` (newest first) whose newest run on a branch
/// did not succeed: `failure`, `timed_out` or `startup_failure`.
pub(crate) fn failing(repo: &str, runs: &[Value]) -> Vec<Failing> {
    let mut seen: Vec<(String, String)> = Vec::new();
    let mut found = Vec::new();
    for run in runs {
        let text = |key: &str| {
            run.get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let at = (text("name"), text("head_branch"));
        if seen.contains(&at) {
            continue;
        }
        seen.push(at.clone());
        let conclusion = text("conclusion");
        if ["failure", "timed_out", "startup_failure"].contains(&conclusion.as_str()) {
            found.push(Failing {
                repo: repo.to_owned(),
                workflow: at.0,
                branch: at.1,
                conclusion,
                url: text("html_url"),
            });
        }
    }
    found
}

/// The model's digest.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Digest {
    pub(crate) headline: String,
    pub(crate) markdown: String,
}

/// The JSON schema the model answers in.
pub(crate) fn schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["headline", "markdown"],
        "properties": {"headline": {"type": "string"}, "markdown": {"type": "string"}}
    })
}

/// One thing the run does with the digest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    /// `pano save`.
    Save,
    /// A task for the human: "N things need you".
    HumanTask,
    /// A Discord message.
    Discord,
    /// An email.
    Email,
}

/// The actions, in order: each is skipped when it cannot be done.
pub(crate) const ACTIONS: [Action; 4] = [
    Action::Save,
    Action::HumanTask,
    Action::Discord,
    Action::Email,
];

impl Action {
    /// What it does, for a summary.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Save => "Saving the digest to Pano",
            Self::HumanTask => "Creating your task",
            Self::Discord => "Posting to Discord",
            Self::Email => "Emailing the digest",
        }
    }
}

/// What the run knows, passed from step to step.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct State {
    /// The date of the digest, in the digest's time zone.
    pub(crate) date: String,
    /// Since when, RFC 3339.
    pub(crate) since: String,
    /// How many hours back that is.
    pub(crate) hours: i64,
    pub(crate) plan: Vec<Gather>,
    /// The next thing to gather.
    pub(crate) gathering: usize,
    pub(crate) changes: Vec<TaskRow>,
    pub(crate) awaiting: Vec<TaskRow>,
    pub(crate) ongoing: Vec<IssueRow>,
    pub(crate) blocked: Vec<IssueRow>,
    pub(crate) pulls: Vec<Pull>,
    pub(crate) failing: Vec<Failing>,
    pub(crate) errors: Vec<SentryIssue>,
    pub(crate) digest: Digest,
    pub(crate) cursor: usize,
    pub(crate) doc_id: Option<String>,
    pub(crate) task_id: Option<String>,
    pub(crate) posted: bool,
    pub(crate) emailed: bool,
    pub(crate) failed: Vec<String>,
}

impl State {
    /// How many things need the reader: tasks awaiting a reply, blocked
    /// issues and failing workflows.
    pub(crate) fn needs_you(&self) -> usize {
        self.awaiting.len() + self.blocked.len() + self.failing.len()
    }

    /// "N things need you".
    pub(crate) fn needs_you_line(&self) -> String {
        match self.needs_you() {
            1 => "1 thing needs you".to_owned(),
            n => format!("{n} things need you"),
        }
    }

    /// Everything gathered, for the model, cut to `max_bytes`.
    pub(crate) fn prompt(&self, max_bytes: usize) -> String {
        let data = json!({
            "since": self.since,
            "taskChanges": self.changes,
            "tasksAwaitingReply": self.awaiting,
            "ongoingIssues": self.ongoing,
            "blockedIssues": self.blocked,
            "openPullRequests": self.pulls,
            "failingWorkflows": self.failing,
            "newErrors": self.errors,
            "couldNotRead": self.failed,
        });
        text::head(
            &format!("Digest for {}. What happened:\n{data:#}", self.date),
            max_bytes,
        )
        .text
    }

    /// The Pano doc's markdown.
    pub(crate) fn markdown(&self) -> String {
        let mut md = format!(
            "# Dev digest {}\n\n**{}.** {}\n\n{}",
            self.date,
            self.needs_you_line(),
            self.digest.headline,
            self.digest.markdown.trim()
        );
        let _ = write!(
            md,
            "\n\n<sub>Since {}: {} task changes, {} ongoing issues, {} open pull requests, {} new errors.",
            self.since,
            self.changes.len(),
            self.ongoing.len(),
            self.pulls.len(),
            self.errors.len()
        );
        if !self.failed.is_empty() {
            let _ = write!(md, " Could not read {}.", self.failed.join("; "));
        }
        md.push_str("</sub>");
        md
    }

    /// The human task's body: what needs them, and the doc.
    pub(crate) fn task_body(&self) -> String {
        let mut body = format!("{}.", self.needs_you_line());
        for task in &self.awaiting {
            let _ = write!(body, "\n- Task **{}** waits on your answer.", task.title);
        }
        for issue in &self.blocked {
            let _ = write!(
                body,
                "\n- Issue {} {} is blocked.",
                issue.identifier, issue.title
            );
        }
        for run in &self.failing {
            let _ = write!(
                body,
                "\n- {} on `{}` of {}: {} ({})",
                run.workflow, run.branch, run.repo, run.conclusion, run.url
            );
        }
        if let Some(doc) = self.doc_id.as_deref().filter(|d| !d.is_empty()) {
            let _ = write!(
                body,
                "\n\nThe digest: [{}]({})",
                self.date,
                mesher_workflow_kit::agentrq::pano_link(doc)
            );
        }
        body
    }

    /// What the run did, in a line: counts only.
    pub(crate) fn summary(&self) -> String {
        let mut line = format!(
            "Digest {}: {}, {} task changes, {} open pull requests, {} new errors",
            self.date,
            self.needs_you_line(),
            self.changes.len(),
            self.pulls.len(),
            self.errors.len()
        );
        if self.doc_id.is_some() {
            line.push_str("; saved to Pano");
        }
        if self.task_id.is_some() {
            line.push_str("; your task created");
        }
        if self.posted {
            line.push_str("; posted to Discord");
        }
        if self.emailed {
            line.push_str("; emailed");
        }
        if !self.failed.is_empty() {
            let _ = write!(line, "; {} steps failed", self.failed.len());
        }
        line
    }

    /// What the run leaves behind.
    pub(crate) fn outcome(&self) -> Value {
        json!({
            "date": self.date,
            "since": self.since,
            "needsYou": self.needs_you(),
            "docId": self.doc_id,
            "taskId": self.task_id,
            "posted": self.posted,
            "emailed": self.emailed,
            "failed": self.failed,
            "headline": self.digest.headline,
        })
    }
}
