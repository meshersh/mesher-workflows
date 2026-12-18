// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! The issue, what the run has learned of it, and what it does about it.

use std::fmt::Write as _;

use mesher_sdk::workflow::Failure;
use mesher_workflow_kit::agentrq;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The kinds an issue is classified as, with what each means.
pub(crate) const KINDS: [(&str, &str); 5] = [
    (
        "bug",
        "Something that used to work or should work is broken",
    ),
    (
        "feature",
        "A request for something new or a change in behaviour",
    ),
    ("question", "A question about how to use it, not a defect"),
    ("docs", "Missing, wrong or unclear documentation"),
    (
        "chore",
        "Maintenance: dependencies, build, tooling, clean-up",
    ),
];

/// The severities, lowest first.
pub(crate) const SEVERITIES: [&str; 4] = ["low", "medium", "high", "critical"];

/// The most AgentRQ issues the model compares the issue with.
const MAX_CANDIDATES: usize = 10;

/// What the model is told.
pub(crate) const SYSTEM: &str = "You triage GitHub issues into AgentRQ, a task manager for AI \
    coding agents. Given an issue, its kind and severity, and open AgentRQ issues that may be \
    the same, answer: duplicateOf, the identifier of the AgentRQ issue it duplicates, or \"\" \
    when none clearly does; title, a short imperative title for the work; and summary, \
    markdown an agent can act on: what is wrong or wanted, how to reproduce it, and how to \
    tell it is done. Do not invent facts the issue does not state.";

/// The GitHub issue.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Issue {
    pub(crate) repo: String,
    pub(crate) number: u64,
    pub(crate) title: String,
    pub(crate) body: String,
    pub(crate) url: String,
    pub(crate) labels: Vec<String>,
}

impl Issue {
    /// The issue of a GitHub `issues` webhook.
    pub(crate) fn from_payload(payload: &Value) -> Result<Self, Failure> {
        let text = |pointer: &str| payload.pointer(pointer).and_then(Value::as_str);
        let repo = text("/repository/full_name")
            .ok_or_else(|| crate::not_an_issue("no repository.full_name"))?;
        let number = payload
            .pointer("/issue/number")
            .and_then(Value::as_u64)
            .ok_or_else(|| crate::not_an_issue("no issue.number"))?;
        let labels = payload
            .pointer("/issue/labels")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|label| label["name"].as_str().map(str::to_owned))
            .collect();
        Ok(Self {
            repo: repo.to_owned(),
            number,
            title: text("/issue/title").unwrap_or_default().to_owned(),
            body: text("/issue/body").unwrap_or_default().to_owned(),
            url: text("/issue/html_url").unwrap_or_default().to_owned(),
            labels,
        })
    }
}

/// One thing the run does once the model has drafted the issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Action {
    /// `issue create` in AgentRQ.
    File,
    /// `issue workOn` in the repository's workspace.
    Dispatch,
    /// A comment on the GitHub issue.
    Comment,
    /// Labels on the GitHub issue.
    Label,
}

impl Action {
    /// What it does, for a summary.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::File => "Filing",
            Self::Dispatch => "Dispatching",
            Self::Comment => "Commenting on",
            Self::Label => "Labelling",
        }
    }
}

/// An AgentRQ issue that may be the same.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Candidate {
    pub(crate) identifier: String,
    pub(crate) title: String,
    pub(crate) status: String,
}

/// What the run knows, passed from step to step.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Triage {
    pub(crate) issue: Issue,
    pub(crate) project_id: String,
    pub(crate) workspace_id: Option<String>,
    /// The title, body and labels the decisions read.
    pub(crate) evidence: Value,
    /// Whether the body was cut to `/limits/maxBytes`.
    pub(crate) cut: bool,
    pub(crate) kind: String,
    pub(crate) severity: String,
    pub(crate) score: f64,
    pub(crate) candidates: Vec<Candidate>,
    pub(crate) duplicate_of: Option<String>,
    pub(crate) draft_title: String,
    pub(crate) draft_summary: String,
    pub(crate) actions: Vec<Action>,
    pub(crate) cursor: usize,
    pub(crate) filed: Option<String>,
    pub(crate) filed_id: Option<String>,
    pub(crate) dispatched: bool,
    pub(crate) failed: Vec<String>,
}

/// What the model answers.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Draft {
    #[serde(default)]
    duplicate_of: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    summary: String,
}

impl Triage {
    /// Notes the score as one of [`SEVERITIES`].
    pub(crate) fn set_severity(&mut self, score: f64) {
        self.score = score;
        // A score is 0 to 3: the cast keeps the level it rounds to.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let level = score.round().clamp(0.0, 3.0) as usize;
        SEVERITIES[level].clone_into(&mut self.severity);
    }

    /// The model's prompt: the issue, what the decisions said, and the
    /// candidates.
    pub(crate) fn prompt(&self) -> String {
        let mut prompt = format!(
            "GitHub issue {}#{}: {}\nKind: {}\nSeverity: {}\nLabels: {}\n\n{}\n\nOpen AgentRQ issues that may be the same:\n",
            self.issue.repo,
            self.issue.number,
            self.issue.title,
            self.kind,
            self.severity,
            self.issue.labels.join(", "),
            self.evidence["body"].as_str().unwrap_or_default(),
        );
        if self.candidates.is_empty() {
            prompt.push_str("(none)\n");
        }
        for c in &self.candidates {
            let _ = writeln!(prompt, "- {}: {} ({})", c.identifier, c.title, c.status);
        }
        prompt
    }

    /// Notes the model's draft: a duplicate only when it names one of the
    /// candidates.
    pub(crate) fn set_draft(&mut self, answer: &Value) -> Result<(), Failure> {
        let draft: Draft = serde_json::from_value(answer.clone()).map_err(|err| {
            Failure::new(format!("the draft: {err}")).summary("The model's draft did not fit")
        })?;
        self.duplicate_of = self
            .candidates
            .iter()
            .find(|c| c.identifier == draft.duplicate_of.trim())
            .map(|c| c.identifier.clone());
        self.draft_title = if draft.title.trim().is_empty() {
            self.issue.title.clone()
        } else {
            draft.title.trim().to_owned()
        };
        self.draft_summary = draft.summary;
        Ok(())
    }

    /// What to do: file it (or not, for a duplicate), dispatch a bug at or
    /// over `threshold` when the repository has a workspace, comment and
    /// label as the settings say.
    pub(crate) fn plan(&mut self, threshold: &str, comment: bool, labels: bool) {
        let at = SEVERITIES.iter().position(|s| *s == threshold).unwrap_or(2);
        let level = SEVERITIES
            .iter()
            .position(|s| *s == self.severity)
            .unwrap_or(0);
        let mut actions = Vec::new();
        if self.duplicate_of.is_none() {
            actions.push(Action::File);
            if self.kind == "bug" && level >= at && self.workspace_id.is_some() {
                actions.push(Action::Dispatch);
            }
        }
        if comment {
            actions.push(Action::Comment);
        }
        if labels {
            actions.push(Action::Label);
        }
        self.actions = actions;
    }

    /// The AgentRQ issue's description.
    pub(crate) fn description(&self) -> String {
        format!(
            "{}\n\n---\nFrom GitHub: {} ({}#{})\nKind: {} · Severity: {} (score {:.1})",
            self.draft_summary.trim(),
            self.issue.url,
            self.issue.repo,
            self.issue.number,
            self.kind,
            self.severity,
            self.score
        )
    }

    /// The comment on the GitHub issue.
    pub(crate) fn comment(&self) -> String {
        let mut comment = format!(
            "Thanks for the report. Triaged as **{}**, severity **{}**.",
            self.kind, self.severity
        );
        if let Some(dup) = &self.duplicate_of {
            let _ = write!(
                comment,
                " It looks like a duplicate of {dup}, which is already tracked."
            );
        } else if let Some(filed) = &self.filed {
            let _ = write!(comment, " Tracked as {filed}.");
            if self.dispatched {
                comment.push_str(" An agent is working on it.");
            }
        }
        let _ = write!(comment, "\n\n<sub>mesher workflow {}</sub>", crate::NAME);
        comment
    }

    /// The issue's labels: its own, then the kind, the severity and, for a
    /// duplicate, `duplicate`.
    pub(crate) fn labels(&self) -> Vec<String> {
        let mut labels = self.issue.labels.clone();
        let mut add = vec![self.kind.clone(), format!("severity: {}", self.severity)];
        if self.duplicate_of.is_some() {
            add.push("duplicate".to_owned());
        }
        for label in add {
            if !labels.contains(&label) {
                labels.push(label);
            }
        }
        labels
    }

    /// What the run did, in a line: no title, no body.
    pub(crate) fn summary(&self) -> String {
        let issue = format!("{}#{}", self.issue.repo, self.issue.number);
        let mut line = match (&self.duplicate_of, &self.filed) {
            (Some(dup), _) => format!("{issue} looks like a duplicate of {dup}"),
            (None, Some(filed)) => format!("Filed {filed} for {issue}"),
            (None, None) => format!("Triaged {issue} without filing it"),
        };
        let _ = write!(line, " ({}, {})", self.kind, self.severity);
        if self.dispatched {
            line.push_str("; dispatched to an agent");
        }
        if !self.failed.is_empty() {
            let _ = write!(line, "; {} actions failed", self.failed.len());
        }
        if self.cut {
            line.push_str("; body cut to /limits/maxBytes");
        }
        line
    }

    /// What the run leaves behind.
    pub(crate) fn outcome(&self) -> Value {
        json!({
            "repo": self.issue.repo,
            "number": self.issue.number,
            "kind": self.kind,
            "severity": self.severity,
            "filed": self.filed,
            "duplicateOf": self.duplicate_of,
            "dispatched": self.dispatched,
            "failed": self.failed,
        })
    }
}

/// The AgentRQ priority for a severity.
pub(crate) fn priority(severity: &str) -> &'static str {
    match severity {
        "critical" => "urgent",
        "high" => "high",
        "medium" => "medium",
        _ => "low",
    }
}

/// The words of a title worth searching for: up to five of at least four
/// letters.
pub(crate) fn search_words(title: &str) -> String {
    title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= 4)
        .take(5)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The open issues of an `issue search` answer, at most
/// [`MAX_CANDIDATES`].
pub(crate) fn open_candidates(answer: &Value) -> Vec<Candidate> {
    agentrq::issues_of(answer)
        .into_iter()
        .filter(|row| {
            !["completed", "rejected", "canceled", "cancelled"].contains(&row.status.as_str())
        })
        .take(MAX_CANDIDATES)
        .map(|row| Candidate {
            identifier: row.identifier,
            title: row.title,
            status: row.status,
        })
        .collect()
}

/// The JSON schema the model answers in.
pub(crate) fn schema() -> Value {
    let text = json!({"type": "string"});
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["duplicateOf", "title", "summary"],
        "properties": {"duplicateOf": text, "title": text, "summary": text}
    })
}
