// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! GitHub's remote MCP server: `github` (`https://api.githubcopilot.com/mcp/`,
//! its default toolsets) and `github-actions` (`/mcp/x/actions`, job logs and
//! re-runs).
//!
//! The tool names and arguments here are the ones the live servers list
//! (`tools/list`, December 2026). What the workflows needed and the servers
//! do not have is in the repository's README, under "Gaps".

use mesher_sdk::workflow::Failure;
use serde_json::{Value, json};

use crate::{Call, remote};

/// The connector with GitHub's default toolsets.
pub const GITHUB: &str = "github";

/// The connector with GitHub's Actions toolset.
pub const ACTIONS: &str = "github-actions";

/// A repository, `owner/name`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    /// Its owner, a user or an organization.
    pub owner: String,
    /// Its name.
    pub name: String,
}

impl Repo {
    /// The repository `full_name` names, `owner/name`.
    #[must_use]
    pub fn parse(full_name: &str) -> Option<Self> {
        let (owner, name) = full_name.split_once('/')?;
        let ok = |part: &str| !part.is_empty() && !part.contains('/');
        (ok(owner) && ok(name)).then(|| Self {
            owner: owner.to_owned(),
            name: name.to_owned(),
        })
    }

    /// `owner/name`.
    #[must_use]
    pub fn full_name(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }

    /// `args` (an object) with the owner and the repository's name.
    fn args(&self, mut args: Value) -> Value {
        args["owner"] = json!(self.owner);
        args["repo"] = json!(self.name);
        args
    }

    /// `issue_read get`: an issue.
    #[must_use]
    pub fn issue(&self, number: u64) -> Call {
        Call::new(
            GITHUB,
            "issue_read",
            self.args(json!({"method": "get", "issue_number": number})),
        )
    }

    /// `add_issue_comment`: a comment on an issue or a pull request.
    #[must_use]
    pub fn comment(&self, number: u64, body: &str) -> Call {
        Call::new(
            GITHUB,
            "add_issue_comment",
            self.args(json!({"issue_number": number, "body": body})),
        )
    }

    /// `issue_write update`: sets an issue's labels to `labels`, all of
    /// them (GitHub makes a label that does not exist yet).
    #[must_use]
    pub fn set_labels(&self, number: u64, labels: &[String]) -> Call {
        Call::new(
            GITHUB,
            "issue_write",
            self.args(json!({"method": "update", "issue_number": number, "labels": labels})),
        )
    }

    /// `pull_request_read get`: a pull request.
    #[must_use]
    pub fn pull_request(&self, number: u64) -> Call {
        Call::new(
            GITHUB,
            "pull_request_read",
            self.args(json!({"method": "get", "pullNumber": number})),
        )
    }

    /// `get_job_logs`: the logs of every failed job of an Actions run, their
    /// last `tail_lines` lines each.
    #[must_use]
    pub fn failed_job_logs(&self, run_id: u64, tail_lines: u64) -> Call {
        Call::new(
            ACTIONS,
            "get_job_logs",
            self.args(json!({
                "run_id": run_id,
                "failed_only": true,
                "return_content": true,
                "tail_lines": tail_lines,
            })),
        )
    }

    /// `actions_run_trigger rerun_failed_jobs`: runs the failed jobs of an
    /// Actions run again.
    #[must_use]
    pub fn rerun_failed_jobs(&self, run_id: u64) -> Call {
        Call::new(
            ACTIONS,
            "actions_run_trigger",
            self.args(json!({"method": "rerun_failed_jobs", "run_id": run_id})),
        )
    }
}

/// What a tool answered, as JSON where it holds JSON.
///
/// # Errors
///
/// A [`Failure`] when the tool answered with an error.
pub fn parse(result: &Value) -> Result<Value, Failure> {
    remote::payload(result)
}

/// The text of the logs in a `get_job_logs` answer: each job's name and
/// content, or the answer's own text when it has no `logs` list.
///
/// # Errors
///
/// As [`parse`].
pub fn logs_text(result: &Value) -> Result<String, Failure> {
    let answer = parse(result)?;
    let Some(jobs) = answer.get("logs").and_then(Value::as_array) else {
        return remote::text(&answer);
    };
    let text = |job: &Value, keys: &[&str]| {
        keys.iter()
            .find_map(|key| job.get(*key).and_then(Value::as_str))
            .unwrap_or_default()
            .to_owned()
    };
    Ok(jobs
        .iter()
        .map(|job| {
            format!(
                "## {}\n{}",
                text(job, &["job_name", "name"]),
                text(job, &["logs_content", "content", "logs"])
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> Repo {
        Repo::parse("acme/api").unwrap()
    }

    #[test]
    fn parses_a_full_name() {
        assert_eq!(repo().full_name(), "acme/api");
        assert_eq!(Repo::parse("acme"), None);
        assert_eq!(Repo::parse("/api"), None);
        assert_eq!(Repo::parse("acme/"), None);
        assert_eq!(Repo::parse("a/b/c"), None);
    }

    #[test]
    fn builds_github_calls() {
        let r = repo();
        let c = r.issue(7);
        assert_eq!(
            (c.connector.as_str(), c.tool.as_str()),
            ("github", "issue_read")
        );
        assert_eq!(
            c.input,
            json!({"owner": "acme", "repo": "api", "method": "get", "issue_number": 7})
        );
        assert_eq!(r.comment(7, "hi").input["body"], "hi");
        assert_eq!(
            r.set_labels(7, &["bug".into()]).input["labels"],
            json!(["bug"])
        );
        assert_eq!(r.pull_request(9).input["pullNumber"], 9);
    }

    #[test]
    fn builds_actions_calls() {
        let r = repo();
        let c = r.failed_job_logs(42, 300);
        assert_eq!(
            (c.connector.as_str(), c.tool.as_str()),
            ("github-actions", "get_job_logs")
        );
        assert_eq!(c.input["failed_only"], true);
        assert_eq!(c.input["tail_lines"], 300);
        let c = r.rerun_failed_jobs(42);
        assert_eq!(c.input["method"], "rerun_failed_jobs");
        assert_eq!(c.input["run_id"], 42);
    }

    #[test]
    fn reads_job_logs() {
        let answer = json!({"logs": [
            {"job_name": "test", "logs_content": "boom"},
            {"name": "lint", "content": "warn"},
            {}
        ]});
        assert_eq!(
            logs_text(&answer).unwrap(),
            "## test\nboom\n\n## lint\nwarn\n\n## \n"
        );
        let text = json!({"content": [{"type": "text", "text": "raw log"}]});
        assert_eq!(logs_text(&text).unwrap(), "raw log");
        assert!(logs_text(&json!({"isError": true})).is_err());
        assert!(parse(&json!({"isError": true})).is_err());
    }
}
