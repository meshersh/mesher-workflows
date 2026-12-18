// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! The completed task, its pull request, what is wrong with it, and what
//! the guard says.

use std::fmt::Write as _;

use mesher_sdk::workflow::Failure;
use mesher_workflow_kit::github::{self, CheckRun};
use mesher_workflow_kit::{agentrq, taskref, text};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The workflow's name, for the line that signs its messages.
pub(crate) const NAME: &str = "task-completion-guard";

/// The question the docs check asks.
pub(crate) const DOCS_QUESTION: &str = "Does this change likely need a documentation update: \
    user docs, an API reference, a README, a changelog, configuration or command-line help? Yes \
    when it adds, removes or changes behaviour, an API, a setting, a command or a flag that users \
    or developers rely on. No for internal refactors, tests, CI, and fixes that change no \
    documented behaviour.";

/// The most characters of the task's body the docs check reads.
pub(crate) const BODY_CHARS: usize = 4000;

/// The completed task.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Task {
    pub(crate) id: String,
    pub(crate) workspace_id: String,
    pub(crate) title: String,
    pub(crate) body: String,
    pub(crate) assignee: String,
}

impl Task {
    /// The task the run's input names: the agentrq hook's
    /// `task.completed`, or a manual `{taskId, workspaceId}`.
    pub(crate) fn from_input(input: &Value) -> Result<Self, Failure> {
        let text = |root: &Value, key: &str| {
            root.get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let task = match input.get("event").and_then(Value::as_str) {
            Some("task.completed") => {
                let data = input.pointer("/payload/data").unwrap_or(&Value::Null);
                Self {
                    id: text(data, "id"),
                    workspace_id: text(data, "workspaceId"),
                    title: text(data, "title"),
                    body: text(data, "body"),
                    assignee: text(data, "assignee"),
                }
            }
            Some(other) => {
                return Err(
                    Failure::new(format!("the event {other:?} is not task.completed")).summary(
                        format!("Stopped: {other:?} is not an event this workflow reads"),
                    ),
                );
            }
            None => Self {
                id: text(input, "taskId"),
                workspace_id: text(input, "workspaceId"),
                ..Self::default()
            },
        };
        if !taskref::is_task_id(&task.id) || task.workspace_id.is_empty() {
            return Err(Failure::new("no task ID or workspace in the input")
                .summary("Stopped: the input names no task ID and workspace"));
        }
        Ok(task)
    }

    /// What the guard calls it.
    pub(crate) fn name(&self) -> String {
        if self.title.is_empty() {
            self.id.clone()
        } else {
            format!("\"{}\" ({})", text::line(&self.title, 80), self.id)
        }
    }
}

/// The task's pull request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Pull {
    pub(crate) number: u64,
    pub(crate) title: String,
    pub(crate) url: String,
    pub(crate) open: bool,
    pub(crate) merged: bool,
}

/// Whether `title` names the task `id` as a word of its own.
pub(crate) fn names_task(title: &str, id: &str) -> bool {
    title.match_indices(id).any(|(at, _)| {
        let before = title[..at].chars().next_back();
        let after = title[at + id.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

/// The task's pull request among a search's `items`: an open one first,
/// then a merged one, then a closed one, each the first the search lists.
pub(crate) fn pick(items: &[Value], id: &str) -> Option<Pull> {
    let pulls: Vec<Pull> = items
        .iter()
        .filter(|item| names_task(item["title"].as_str().unwrap_or_default(), id))
        .map(|item| Pull {
            number: item["number"].as_u64().unwrap_or(0),
            title: item["title"].as_str().unwrap_or_default().to_owned(),
            url: item["html_url"].as_str().unwrap_or_default().to_owned(),
            open: item["state"] == "open",
            merged: github::was_merged(item),
        })
        .collect();
    let first = |keep: fn(&Pull) -> bool| pulls.iter().find(|p| keep(p)).cloned();
    first(|p| p.open)
        .or_else(|| first(|p| p.merged))
        .or_else(|| pulls.first().cloned())
}

/// What is wrong with the completed task's work, if anything.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Problem {
    /// Nothing the guard sees.
    #[default]
    None,
    /// No pull request names the task.
    NoPull,
    /// Its pull request was closed without being merged.
    Closed,
    /// Checks fail on it: their names.
    Failing(Vec<String>),
}

/// One thing the run does once it knows the pull request and its checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    /// `task followUp` to the task's agent.
    FollowUp,
    /// A Discord message for a merged pull request.
    Announce,
    /// The decision model's docs check.
    DocsCheck,
    /// `task create` in the docs workspace.
    DocsTask,
}

/// The actions, in order: each is skipped when it cannot be done.
pub(crate) const ACTIONS: [Action; 4] = [
    Action::FollowUp,
    Action::Announce,
    Action::DocsCheck,
    Action::DocsTask,
];

impl Action {
    /// What it does, for a summary.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::FollowUp => "Following up with the agent",
            Self::Announce => "Posting to Discord",
            Self::DocsCheck => "Checking for a docs impact",
            Self::DocsTask => "Asking the docs workspace",
        }
    }
}

/// What the run knows, passed from step to step.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct State {
    pub(crate) task: Task,
    pub(crate) repo: String,
    pub(crate) pull: Option<Pull>,
    pub(crate) problem: Problem,
    /// Checks still running when the guard looked.
    pub(crate) pending: Vec<String>,
    pub(crate) cursor: usize,
    pub(crate) followed_up: bool,
    pub(crate) announced: bool,
    /// The docs check's probability, once asked.
    pub(crate) docs: Option<f64>,
    pub(crate) docs_task: Option<String>,
    pub(crate) failed: Vec<String>,
}

impl State {
    /// Notes the problem the checks show.
    pub(crate) fn checked(&mut self, runs: &[CheckRun]) {
        let failing: Vec<String> = runs
            .iter()
            .filter(|run| run.failed())
            .map(|run| run.name.clone())
            .collect();
        self.pending = runs
            .iter()
            .filter(|run| run.pending())
            .map(|run| run.name.clone())
            .collect();
        if !failing.is_empty() {
            self.problem = Problem::Failing(failing);
        }
    }

    /// The message to the task's agent, when there is a problem.
    pub(crate) fn follow_up(&self) -> Option<String> {
        let id = &self.task.id;
        let text = match (&self.problem, &self.pull) {
            (Problem::NoPull, _) => format!(
                "You completed the task but no pull request in {} has the task ID {id} in its \
                 title. If the task changed code, open a pull request with `({id})` in its title. \
                 If it needed no code change, say so here.",
                self.repo
            ),
            (Problem::Closed, Some(pull)) => format!(
                "You completed the task but its pull request #{} ({}) was closed without being \
                 merged. Reopen it or open a new one with `({id})` in its title, or say here why \
                 the change is not needed.",
                pull.number, pull.url
            ),
            (Problem::Failing(names), Some(pull)) => format!(
                "You completed the task but checks fail on its pull request #{} ({}): {}. Fix \
                 them and push to the same branch.",
                pull.number,
                pull.url,
                names.join(", ")
            ),
            _ => return None,
        };
        Some(agentrq::signed(&text, NAME))
    }

    /// The Discord message for a merged pull request: names, no body.
    pub(crate) fn announcement(&self) -> Option<String> {
        let pull = self.pull.as_ref().filter(|p| p.merged)?;
        (self.problem == Problem::None).then(|| {
            format!(
                "Merged **{}#{}**: {}. It completes the AgentRQ task {}. {}",
                self.repo,
                pull.number,
                text::line(&pull.title, 200),
                self.task.name(),
                pull.url
            )
        })
    }

    /// What the docs check reads.
    pub(crate) fn docs_evidence(&self) -> Value {
        let pull = self.pull.clone().unwrap_or_default();
        json!({
            "task": {"title": self.task.title, "body": text::head(&self.task.body, BODY_CHARS).text},
            "pullRequest": {"title": pull.title, "url": pull.url, "merged": pull.merged},
        })
    }

    /// The docs workspace's task: its title and body.
    pub(crate) fn docs_task_text(&self) -> (String, String) {
        let pull = self.pull.clone().unwrap_or_default();
        let title = format!("Document: {}", text::line(&pull.title, 100));
        let state = if pull.merged { "merged" } else { "open" };
        let body = format!(
            "The AgentRQ task {} was completed with the pull request {}#{} ({state}): {}\n\nA \
             decision model judged it likely to need a documentation update ({:.2}). Read the \
             change, then update the docs, the README or the changelog it affects, or say here \
             that none is needed.",
            self.task.name(),
            self.repo,
            pull.number,
            pull.url,
            self.docs.unwrap_or_default()
        );
        (title, agentrq::signed(&body, NAME))
    }

    /// What the run did, in a line.
    pub(crate) fn summary(&self) -> String {
        let id = &self.task.id;
        let mut line = match (&self.problem, &self.pull) {
            (Problem::NoPull, _) => format!("{id}: no pull request in {}", self.repo),
            (problem, Some(pull)) => {
                let what = match problem {
                    Problem::Closed => "closed without merging".to_owned(),
                    Problem::Failing(names) => format!("{} checks failing", names.len()),
                    _ if pull.merged => "merged".to_owned(),
                    _ => "open, no check failing".to_owned(),
                };
                format!("{id}: {}#{} {what}", self.repo, pull.number)
            }
            (_, None) => format!("{id}: no pull request read"),
        };
        if !self.pending.is_empty() {
            let _ = write!(line, " ({} still running)", self.pending.len());
        }
        if self.followed_up {
            line.push_str("; followed up with the agent");
        }
        if self.announced {
            line.push_str("; posted to Discord");
        }
        if let Some(task) = &self.docs_task {
            let _ = write!(line, "; docs task {task}");
        } else if let Some(p) = self.docs {
            let _ = write!(line, "; no docs impact ({p:.2})");
        }
        if !self.failed.is_empty() {
            let _ = write!(line, "; {} steps failed", self.failed.len());
        }
        line
    }

    /// What the run leaves behind.
    pub(crate) fn outcome(&self) -> Value {
        json!({
            "taskId": self.task.id,
            "repo": self.repo,
            "pullRequest": self.pull,
            "problem": self.problem,
            "pending": self.pending,
            "followedUp": self.followed_up,
            "announced": self.announced,
            "docs": self.docs,
            "docsTask": self.docs_task,
            "failed": self.failed,
        })
    }
}
