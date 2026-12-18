// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! The plan the model makes of a spec, and the AgentRQ calls that carry it
//! out, one at a time.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The most milestones a plan keeps.
pub(crate) const MAX_MILESTONES: usize = 8;

/// The most issues a plan keeps: with a milestone each, a blocker each and
/// a dispatch each, a run stays well under its 100 steps.
pub(crate) const MAX_ISSUES: usize = 20;

/// The most blockers a plan keeps.
pub(crate) const MAX_BLOCKERS: usize = 20;

/// A project plan.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Plan {
    pub(crate) project: Project,
    #[serde(default)]
    pub(crate) milestones: Vec<String>,
    #[serde(default)]
    pub(crate) issues: Vec<Issue>,
}

/// The project.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Project {
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) summary: String,
}

/// One issue of the plan.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Issue {
    pub(crate) key: String,
    pub(crate) title: String,
    #[serde(default)]
    pub(crate) description: String,
    #[serde(default)]
    pub(crate) milestone: String,
    #[serde(default)]
    pub(crate) priority: String,
    #[serde(default)]
    pub(crate) blocked_by: Vec<String>,
}

/// What [`Plan::tidy`] left out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Dropped {
    pub(crate) issues: usize,
    pub(crate) blockers: usize,
}

impl Plan {
    /// Keeps the plan within the limits and its references sound: at most
    /// `max_issues` issues with distinct keys and a title, milestones that
    /// exist, known priorities, and blockers that name an earlier-filed
    /// issue other than itself.
    pub(crate) fn tidy(&mut self, max_issues: usize) -> Dropped {
        let mut dropped = Dropped::default();
        let mut names = BTreeSet::new();
        self.milestones
            .retain(|name| !name.trim().is_empty() && names.insert(name.clone()));
        self.milestones.truncate(MAX_MILESTONES);
        let milestones: BTreeSet<String> = self.milestones.iter().cloned().collect();

        let before = self.issues.len();
        let mut keys = BTreeSet::new();
        self.issues
            .retain(|issue| !issue.title.trim().is_empty() && keys.insert(issue.key.clone()));
        self.issues.truncate(max_issues.min(MAX_ISSUES));
        dropped.issues = before - self.issues.len();

        let keys: BTreeSet<String> = self.issues.iter().map(|i| i.key.clone()).collect();
        let mut kept_blockers = 0;
        for issue in &mut self.issues {
            if !milestones.contains(&issue.milestone) {
                issue.milestone.clear();
            }
            if !["urgent", "high", "medium", "low"].contains(&issue.priority.as_str()) {
                "medium".clone_into(&mut issue.priority);
            }
            let wanted = issue.blocked_by.len();
            let own = issue.key.clone();
            let mut seen = BTreeSet::new();
            issue
                .blocked_by
                .retain(|key| *key != own && keys.contains(key) && seen.insert(key.clone()));
            let room = MAX_BLOCKERS - kept_blockers;
            issue.blocked_by.truncate(room);
            kept_blockers += issue.blocked_by.len();
            dropped.blockers += wanted - issue.blocked_by.len();
        }
        dropped
    }

    /// The calls that carry the plan out, in order: the project, its
    /// milestones, its issues, their blockers, then (with `dispatch`) a
    /// task for each issue nothing blocks.
    pub(crate) fn ops(&self, dispatch: bool) -> Vec<Op> {
        let mut ops = vec![Op::Project];
        ops.extend((0..self.milestones.len()).map(Op::Milestone));
        ops.extend((0..self.issues.len()).map(Op::Issue));
        for issue in &self.issues {
            for blocker in &issue.blocked_by {
                ops.push(Op::Blocker(issue.key.clone(), blocker.clone()));
            }
        }
        if dispatch {
            ops.extend(
                self.issues
                    .iter()
                    .filter(|issue| issue.blocked_by.is_empty())
                    .map(|issue| Op::Dispatch(issue.key.clone())),
            );
        }
        ops
    }
}

/// One AgentRQ call of the plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Op {
    /// `project create`.
    Project,
    /// `project addMilestone`, for the milestone at this index.
    Milestone(usize),
    /// `issue create`, for the issue at this index.
    Issue(usize),
    /// `issue addBlocker`: the issue with the first key waits on the second.
    Blocker(String, String),
    /// `issue workOn`, for the issue with this key.
    Dispatch(String),
}

/// An issue filed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Filed {
    pub(crate) id: String,
    pub(crate) identifier: String,
}

/// What the run has done so far, passed from step to step.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Progress {
    pub(crate) plan: Plan,
    /// The op whose answer comes next.
    pub(crate) cursor: usize,
    pub(crate) project_id: Option<String>,
    pub(crate) milestones: BTreeMap<String, String>,
    pub(crate) issues: BTreeMap<String, Filed>,
    pub(crate) blockers: usize,
    pub(crate) dispatched: Vec<String>,
    pub(crate) failed: Vec<String>,
    pub(crate) dropped_issues: usize,
    pub(crate) dropped_blockers: usize,
    /// Issues dispatched since the run last paused for AgentRQ's limit on
    /// new tasks.
    pub(crate) since_pause: usize,
}

impl Progress {
    /// What the run leaves behind.
    pub(crate) fn outcome(&self) -> Value {
        let issues: Vec<Value> = self
            .plan
            .issues
            .iter()
            .filter_map(|issue| {
                let filed = self.issues.get(&issue.key)?;
                Some(json!({"key": issue.key, "id": filed.id, "identifier": filed.identifier}))
            })
            .collect();
        json!({
            "projectId": self.project_id,
            "issues": issues,
            "blockers": self.blockers,
            "dispatched": self.dispatched,
            "failed": self.failed,
        })
    }

    /// What the run did, in a line: counts only.
    pub(crate) fn summary(&self) -> String {
        let mut line = format!(
            "Filed {} of {} issues in a new AgentRQ project ({} milestones, {} blockers); dispatched {}",
            self.issues.len(),
            self.plan.issues.len(),
            self.milestones.len(),
            self.blockers,
            self.dispatched.len()
        );
        if !self.failed.is_empty() {
            let _ = write!(line, "; {} calls failed", self.failed.len());
        }
        if self.dropped_issues > 0 {
            let _ = write!(
                line,
                "; {} issues over the limit left out",
                self.dropped_issues
            );
        }
        line
    }
}

/// The JSON schema the model answers in: strict, as `openai` needs it.
pub(crate) fn schema() -> Value {
    let text = json!({"type": "string"});
    let texts = json!({"type": "array", "items": {"type": "string"}});
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["project", "milestones", "issues"],
        "properties": {
            "project": {
                "type": "object",
                "additionalProperties": false,
                "required": ["name", "summary"],
                "properties": {"name": text, "summary": text}
            },
            "milestones": texts,
            "issues": {
                "type": "array",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["key", "title", "description", "milestone", "priority", "blockedBy"],
                    "properties": {
                        "key": text,
                        "title": text,
                        "description": text,
                        "milestone": text,
                        "priority": {"type": "string", "enum": ["urgent", "high", "medium", "low"]},
                        "blockedBy": texts
                    }
                }
            }
        }
    })
}
