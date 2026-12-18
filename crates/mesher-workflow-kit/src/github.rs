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

    /// `pull_request_read get_diff`: a pull request's unified diff.
    #[must_use]
    pub fn diff(&self, number: u64) -> Call {
        Call::new(
            GITHUB,
            "pull_request_read",
            self.args(json!({"method": "get_diff", "pullNumber": number})),
        )
    }

    /// `pull_request_review_write create` with an `event` (`COMMENT`,
    /// `REQUEST_CHANGES` or `APPROVE`): one submitted review of a pull
    /// request, with `body` as its text.
    #[must_use]
    pub fn review(&self, number: u64, body: &str, event: &str) -> Call {
        Call::new(
            GITHUB,
            "pull_request_review_write",
            self.args(
                json!({"method": "create", "pullNumber": number, "body": body, "event": event}),
            ),
        )
    }

    /// `list_releases`: the newest `per_page` releases, newest first.
    #[must_use]
    pub fn releases(&self, per_page: u32) -> Call {
        Call::new(
            GITHUB,
            "list_releases",
            self.args(json!({"perPage": per_page})),
        )
    }

    /// `search_pull_requests`: the pull requests merged after `since` (when
    /// given) and up to `until`, both RFC 3339, most recent first.
    #[must_use]
    pub fn merged_pull_requests(&self, since: Option<&str>, until: &str, per_page: u32) -> Call {
        let merged = match since {
            Some(since) => format!("merged:{since}..{until}"),
            None => format!("merged:<={until}"),
        };
        Call::new(
            GITHUB,
            "search_pull_requests",
            self.args(json!({
                "query": format!("repo:{} is:pr is:merged {merged}", self.full_name()),
                "sort": "updated",
                "order": "desc",
                "perPage": per_page,
            })),
        )
    }

    /// `search_pull_requests`: the pull requests, open or closed, whose
    /// title has `words` (such as an AgentRQ task ID), most recently
    /// updated first.
    #[must_use]
    pub fn pull_requests_titled(&self, words: &str, per_page: u32) -> Call {
        Call::new(
            GITHUB,
            "search_pull_requests",
            self.args(json!({
                "query": format!("repo:{} is:pr {words} in:title", self.full_name()),
                "sort": "updated",
                "order": "desc",
                "perPage": per_page,
            })),
        )
    }

    /// `pull_request_read get_check_runs`: the check runs of a pull
    /// request's head commit.
    #[must_use]
    pub fn check_runs(&self, number: u64) -> Call {
        Call::new(
            GITHUB,
            "pull_request_read",
            self.args(json!({"method": "get_check_runs", "pullNumber": number})),
        )
    }

    /// `list_pull_requests`: the open pull requests, most recently updated
    /// first.
    #[must_use]
    pub fn open_pull_requests(&self, per_page: u32) -> Call {
        Call::new(
            GITHUB,
            "list_pull_requests",
            self.args(json!({"state": "open", "sort": "updated", "direction": "desc", "perPage": per_page})),
        )
    }

    /// `actions_list list_workflow_runs`: the newest finished Actions runs
    /// (the filter takes a status, not a conclusion: read `conclusion`).
    #[must_use]
    pub fn finished_runs(&self, per_page: u32) -> Call {
        Call::new(
            ACTIONS,
            "actions_list",
            self.args(json!({
                "method": "list_workflow_runs",
                "workflow_runs_filter": {"status": "completed"},
                "perPage": per_page,
            })),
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

/// The list in an answer: the answer itself when it is a list, else the
/// first of `keys` that holds one (`items` of a search, `workflow_runs` of
/// `actions_list`, …); empty when there is none.
#[must_use]
pub fn items_of(answer: &Value, keys: &[&str]) -> Vec<Value> {
    answer
        .as_array()
        .or_else(|| keys.iter().find_map(|key| answer.get(*key)?.as_array()))
        .cloned()
        .unwrap_or_default()
}

/// One check run of a pull request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckRun {
    /// Its name, such as `test`.
    pub name: String,
    /// `queued`, `in_progress` or `completed`.
    pub status: String,
    /// When completed: `success`, `failure`, `timed_out`, `cancelled`, …
    pub conclusion: String,
    /// Its page.
    pub url: String,
}

impl CheckRun {
    /// Whether it finished and did not pass: failed, timed out, was
    /// cancelled, or needs an action.
    #[must_use]
    pub fn failed(&self) -> bool {
        matches!(
            self.conclusion.as_str(),
            "failure" | "timed_out" | "cancelled" | "action_required" | "startup_failure"
        )
    }

    /// Whether it has not finished yet.
    #[must_use]
    pub fn pending(&self) -> bool {
        self.status != "completed" && self.conclusion.is_empty()
    }
}

/// The check runs of a `get_check_runs` answer: its `check_runs`, as the
/// text answer has them or under `CheckRuns` in the structured one.
#[must_use]
pub fn check_runs_of(answer: &Value) -> Vec<CheckRun> {
    let runs = answer.get("CheckRuns").unwrap_or(answer);
    items_of(runs, &["check_runs"])
        .iter()
        .map(|run| {
            let text = |key: &str| {
                run.get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            CheckRun {
                name: text("name"),
                status: text("status"),
                conclusion: text("conclusion"),
                url: text("html_url"),
            }
        })
        .collect()
}

/// Whether a pull request in a search or `get` answer was merged: its
/// `merged`, or a `merged_at` of its own or under `pull_request`.
#[must_use]
pub fn was_merged(pull: &Value) -> bool {
    let at = |pointer: &str| {
        pull.pointer(pointer)
            .and_then(Value::as_str)
            .is_some_and(|at| !at.is_empty())
    };
    pull.get("merged").and_then(Value::as_bool) == Some(true)
        || at("/merged_at")
        || at("/pull_request/merged_at")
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
    fn builds_review_and_release_calls() {
        let r = repo();
        assert_eq!(
            r.diff(5).input,
            json!({"owner": "acme", "repo": "api", "method": "get_diff", "pullNumber": 5})
        );
        let c = r.review(5, "ok", "COMMENT");
        assert_eq!(c.tool, "pull_request_review_write");
        assert_eq!(
            (&c.input["method"], &c.input["event"], &c.input["body"]),
            (&json!("create"), &json!("COMMENT"), &json!("ok"))
        );
        assert_eq!(r.releases(20).input["perPage"], 20);
        assert_eq!(
            r.merged_pull_requests(Some("2026-01-01T00:00:00Z"), "2026-02-01T00:00:00Z", 100)
                .input["query"],
            "repo:acme/api is:pr is:merged merged:2026-01-01T00:00:00Z..2026-02-01T00:00:00Z"
        );
        assert_eq!(
            r.merged_pull_requests(None, "2026-02-01T00:00:00Z", 100)
                .input["query"],
            "repo:acme/api is:pr is:merged merged:<=2026-02-01T00:00:00Z"
        );
        assert_eq!(r.open_pull_requests(30).input["state"], "open");
        let c = r.finished_runs(30);
        assert_eq!(
            (c.connector.as_str(), c.tool.as_str()),
            (ACTIONS, "actions_list")
        );
        assert_eq!(c.input["workflow_runs_filter"]["status"], "completed");
    }

    #[test]
    fn reads_lists() {
        assert_eq!(items_of(&json!([1]), &["items"]), [json!(1)]);
        assert_eq!(
            items_of(&json!({"items": [2]}), &["x", "items"]),
            [json!(2)]
        );
        assert_eq!(
            items_of(&json!({"items": 3}), &["items"]),
            Vec::<Value>::new()
        );
        assert_eq!(items_of(&json!("text"), &["items"]), Vec::<Value>::new());
    }

    #[test]
    fn finds_pull_requests_and_their_checks() {
        let r = repo();
        let c = r.pull_requests_titled("0kGogHmaqvZ", 5);
        assert_eq!(c.tool, "search_pull_requests");
        assert_eq!(c.input["query"], "repo:acme/api is:pr 0kGogHmaqvZ in:title");
        assert_eq!(
            r.check_runs(5).input,
            json!({"owner": "acme", "repo": "api", "method": "get_check_runs", "pullNumber": 5})
        );
        let runs = json!({"total_count": 3, "check_runs": [
            {"name": "test", "status": "completed", "conclusion": "failure", "html_url": "u"},
            {"name": "lint", "status": "in_progress"},
            {"name": "doc", "status": "completed", "conclusion": "success"}
        ]});
        let read = check_runs_of(&runs);
        assert_eq!(read.len(), 3);
        assert_eq!(read[0].url, "u");
        assert_eq!(
            read.iter()
                .map(|r| (r.failed(), r.pending()))
                .collect::<Vec<_>>(),
            [(true, false), (false, true), (false, false)]
        );
        let structured = json!({"CheckRuns": runs});
        assert_eq!(check_runs_of(&structured), read);
        assert_eq!(check_runs_of(&json!("none")), []);
        assert!(was_merged(&json!({"merged": true})));
        assert!(was_merged(&json!({"merged_at": "2026-12-01T00:00:00Z"})));
        assert!(was_merged(
            &json!({"pull_request": {"merged_at": "2026-12-01T00:00:00Z"}})
        ));
        assert!(!was_merged(
            &json!({"merged": false, "merged_at": "", "pull_request": {"merged_at": null}})
        ));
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
