// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! A pull request under review, the findings of its reviewers, and what the
//! run has done with them.

use std::fmt::Write as _;

use mesher_sdk::workflow::Failure;
use mesher_workflow_kit::text;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The most bytes of a file's diff a check reads.
pub(crate) const CHECK_MAX_BYTES: usize = 20_000;

/// What the reviewers are told.
pub(crate) const SYSTEM: &str = "You review pull requests. Read the diff and report only real \
    problems in the changed lines: bugs, security holes, data loss, broken error handling, \
    missing tests for risky logic. For each finding give the file, the line in the new file \
    (0 when it is not one line), a severity (blocking: must be fixed before merging; major; \
    minor; nit), a one-line title and a short detail saying why and how to fix it. Cite only \
    code that is in the diff. Report at most 10 findings, the most serious first; report none \
    when the change is fine. Also give a two-sentence summary of the change.";

/// The question each finding is checked with.
pub(crate) const QUESTION: &str = "Is this review finding supported by the diff: is the problem \
    it describes really in the changed code shown, at that file?";

/// The severities, most serious first.
pub(crate) const SEVERITIES: [&str; 4] = ["blocking", "major", "minor", "nit"];

/// How serious `severity` is: 0 for blocking; an unknown one counts as minor.
pub(crate) fn rank(severity: &str) -> usize {
    SEVERITIES.iter().position(|s| *s == severity).unwrap_or(2)
}

/// The pull request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Pr {
    /// `owner/name`.
    pub(crate) repo: String,
    pub(crate) number: u64,
    pub(crate) title: String,
    pub(crate) branch: String,
    pub(crate) url: String,
    pub(crate) draft: bool,
}

impl Pr {
    /// The pull request of a github `pr.opened` or `pr.review_requested`.
    pub(crate) fn from_event(event: &str, payload: &Value) -> Result<Self, Failure> {
        if !["pr.opened", "pr.review_requested"].contains(&event) {
            return Err(
                Failure::new(format!("no pull request to review in {event:?}")).summary(format!(
                    "Stopped: {event:?} is not an event this workflow reads"
                )),
            );
        }
        let text = |pointer: &str| {
            payload
                .pointer(pointer)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let number = payload
            .pointer("/pull_request/number")
            .and_then(Value::as_u64);
        let repo = text("/repository/full_name");
        let (Some(number), false) = (number, repo.is_empty()) else {
            return Err(Failure::new("the payload has no pull request")
                .summary("Stopped: the event names no pull request"));
        };
        Ok(Self {
            repo,
            number,
            title: text("/pull_request/title"),
            branch: text("/pull_request/head/ref"),
            url: text("/pull_request/html_url"),
            draft: payload
                .pointer("/pull_request/draft")
                .and_then(Value::as_bool)
                == Some(true),
        })
    }

    /// `owner/name#number`.
    pub(crate) fn place(&self) -> String {
        format!("{}#{}", self.repo, self.number)
    }
}

/// One finding of a reviewer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Finding {
    pub(crate) file: String,
    pub(crate) line: u64,
    pub(crate) severity: String,
    pub(crate) title: String,
    pub(crate) detail: String,
    /// The reviewers that found it.
    pub(crate) providers: Vec<String>,
}

impl Finding {
    /// `file:line`, or the file alone.
    pub(crate) fn place(&self) -> String {
        if self.line == 0 {
            self.file.clone()
        } else {
            format!("{}:{}", self.file, self.line)
        }
    }

    /// Whether `other` reports the same problem: the same file, and lines
    /// at most 2 apart or the same title.
    pub(crate) fn same_as(&self, other: &Self) -> bool {
        self.file == other.file
            && (self.line.abs_diff(other.line) <= 2
                || self.title.trim().eq_ignore_ascii_case(other.title.trim()))
    }

    /// What a check reads: the finding and the diff of its file.
    pub(crate) fn evidence(&self, diff: &str) -> Value {
        json!({
            "finding": {"file": self.file, "line": self.line, "title": self.title, "detail": self.detail},
            "diff": text::head(file_diff(diff, &self.file), CHECK_MAX_BYTES).text,
        })
    }

    /// The finding as a markdown list item.
    fn markdown(&self) -> String {
        format!(
            "- **{}** `{}`: {}\n  {}",
            self.severity,
            self.place(),
            self.title,
            self.detail
        )
    }
}

/// The part of `diff` about `file`: from its `diff --git` line to the
/// next. All of it when no part names the file.
pub(crate) fn file_diff<'a>(diff: &'a str, file: &str) -> &'a str {
    let header = format!(" b/{file}\n");
    let mut start = None;
    let mut at = 0;
    for line in diff.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            if let Some(start) = start {
                return &diff[start..at];
            }
            if line.ends_with(&header) {
                start = Some(at);
            }
        }
        at += line.len();
    }
    start.map_or(diff, |start| &diff[start..])
}

/// The findings of all reviewers, one per problem, most serious first, at
/// most `max`: a duplicate adds its reviewer to the first and keeps the
/// more serious severity.
pub(crate) fn dedupe(findings: Vec<Finding>, max: usize) -> (Vec<Finding>, usize) {
    let mut kept: Vec<Finding> = Vec::new();
    let mut duplicates = 0;
    for finding in findings {
        if let Some(first) = kept.iter_mut().find(|f| f.same_as(&finding)) {
            duplicates += 1;
            for provider in finding.providers {
                if !first.providers.contains(&provider) {
                    first.providers.push(provider);
                }
            }
            if rank(&finding.severity) < rank(&first.severity) {
                first.severity = finding.severity;
            }
        } else {
            kept.push(finding);
        }
    }
    kept.sort_by_key(|f| rank(&f.severity));
    kept.truncate(max);
    (kept, duplicates)
}

/// The JSON schema a reviewer answers in.
pub(crate) fn schema() -> Value {
    let text = json!({"type": "string"});
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["summary", "findings"],
        "properties": {
            "summary": text,
            "findings": {
                "type": "array",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["file", "line", "severity", "title", "detail"],
                    "properties": {
                        "file": text,
                        "line": {"type": "integer"},
                        "severity": {"type": "string", "enum": SEVERITIES},
                        "title": text,
                        "detail": text
                    }
                }
            }
        }
    })
}

/// A reviewer's answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Review {
    pub(crate) summary: String,
    pub(crate) findings: Vec<Finding>,
}

/// One thing the run does once the findings are checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    /// One review on the pull request.
    Review,
    /// `task followUp` with the blocking findings.
    FollowUp,
}

/// The actions, in order: each is skipped when it cannot be done.
pub(crate) const ACTIONS: [Action; 2] = [Action::Review, Action::FollowUp];

impl Action {
    /// What it does, for a summary.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Review => "Posting the review",
            Self::FollowUp => "Following up on the agent's task",
        }
    }
}

/// What the run knows, passed from step to step.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct State {
    pub(crate) pr: Pr,
    pub(crate) workspace_id: Option<String>,
    pub(crate) task_id: Option<String>,
    pub(crate) diff: String,
    pub(crate) diff_cut: bool,
    /// The reviewers, in the order they are asked.
    pub(crate) providers: Vec<String>,
    /// The reviewer being asked.
    pub(crate) reviewer: usize,
    /// The reviewers that answered.
    pub(crate) answered: Vec<String>,
    pub(crate) summaries: Vec<String>,
    /// Every finding, then (once all have answered) the deduplicated ones.
    pub(crate) findings: Vec<Finding>,
    pub(crate) duplicates: usize,
    /// The finding being checked.
    pub(crate) checking: usize,
    /// The findings the checks kept.
    pub(crate) kept: Vec<Finding>,
    pub(crate) unsupported: usize,
    pub(crate) unchecked: usize,
    pub(crate) cursor: usize,
    pub(crate) reviewed: bool,
    pub(crate) followed_up: bool,
    pub(crate) failed: Vec<String>,
}

impl State {
    /// The reviewers' prompt.
    pub(crate) fn prompt(&self) -> String {
        format!(
            "Pull request: {} \"{}\" (branch {})\n\nDiff{}:\n{}",
            self.pr.place(),
            self.pr.title,
            self.pr.branch,
            if self.diff_cut { ", cut" } else { "" },
            self.diff
        )
    }

    /// How many kept findings are blocking.
    pub(crate) fn blocking(&self) -> Vec<&Finding> {
        self.kept
            .iter()
            .filter(|f| rank(&f.severity) == 0)
            .collect()
    }

    /// The review's markdown.
    pub(crate) fn review_body(&self, workflow: &str, decider: &str) -> String {
        let mut body = format!(
            "**Automated review** by {}: {} finding{} ({} blocking).",
            self.answered.join(" and "),
            self.kept.len(),
            if self.kept.len() == 1 { "" } else { "s" },
            self.blocking().len()
        );
        for summary in &self.summaries {
            let _ = write!(body, "\n\n> {}", text::line(summary, 600));
        }
        for finding in &self.kept {
            let _ = write!(body, "\n\n{}", finding.markdown());
        }
        let _ = write!(
            body,
            "\n\n<sub>mesher workflow {workflow}: each finding checked against the diff by {decider}"
        );
        if self.unsupported > 0 {
            let _ = write!(
                body,
                "; {} not supported by the diff, left out",
                self.unsupported
            );
        }
        if self.diff_cut {
            body.push_str("; the diff was cut to /limits/maxBytes");
        }
        body.push_str("</sub>");
        body
    }

    /// The follow-up for the agent: the blocking findings.
    pub(crate) fn follow_up(&self) -> String {
        let mut text = format!(
            "**Review of {}**: {} blocking finding{} to fix before merging.",
            self.pr.url,
            self.blocking().len(),
            if self.blocking().len() == 1 { "" } else { "s" }
        );
        for finding in self.blocking() {
            let _ = write!(text, "\n\n{}", finding.markdown());
        }
        text
    }

    /// What the run did, in a line: counts and names only.
    pub(crate) fn summary(&self) -> String {
        let mut line = format!(
            "Reviewed {} with {}: {} findings ({} blocking)",
            self.pr.place(),
            self.answered.join(" and "),
            self.kept.len(),
            self.blocking().len()
        );
        if self.unsupported + self.duplicates > 0 {
            let _ = write!(
                line,
                ", {} unsupported and {} duplicates dropped",
                self.unsupported, self.duplicates
            );
        }
        line.push_str(if self.reviewed {
            "; review posted"
        } else {
            "; no review posted"
        });
        if self.followed_up {
            let _ = write!(
                line,
                "; blocking findings sent to task {}",
                self.task_id.as_deref().unwrap_or_default()
            );
        }
        if self.unchecked > 0 {
            let _ = write!(line, "; {} not checked", self.unchecked);
        }
        if !self.failed.is_empty() {
            let _ = write!(line, "; {} steps failed", self.failed.len());
        }
        if self.diff_cut {
            line.push_str("; diff cut to /limits/maxBytes");
        }
        line
    }

    /// What the run leaves behind.
    pub(crate) fn outcome(&self) -> Value {
        json!({
            "repo": self.pr.repo,
            "pr": self.pr.number,
            "reviewers": self.answered,
            "findings": self.kept,
            "unsupported": self.unsupported,
            "duplicates": self.duplicates,
            "unchecked": self.unchecked,
            "reviewed": self.reviewed,
            "taskId": self.task_id,
            "followedUp": self.followed_up,
            "failed": self.failed,
        })
    }
}
