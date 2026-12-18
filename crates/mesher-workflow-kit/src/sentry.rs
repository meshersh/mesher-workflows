// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! Sentry's own MCP server, the `sentry` remote connector
//! (`https://mcp.sentry.dev/mcp`, signed in with OAuth).
//!
//! The tool names and arguments are those of getsentry/sentry-mcp
//! (December 2026). Its answers carry `structuredContent`. An issue summary
//! can hold an assignee's or a reporter's email address: [`issues_of`] keeps
//! none of that, so nothing personal reaches a prompt or a summary.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Call;

/// The connector's name.
pub const CONNECTOR: &str = "sentry";

/// `get_issue_details` by the issue's URL (its `web_url` or `permalink`),
/// which names the organization too: the issue and its latest event, with
/// the stack trace.
#[must_use]
pub fn issue_details(issue_url: &str) -> Call {
    Call::new(
        CONNECTOR,
        "get_issue_details",
        json!({"issueUrl": issue_url}),
    )
}

/// `search_issues`: the unresolved issues of `organization` first seen in
/// `period` (`1h`, `24h`, `7d`, `14d`, …), newest first, at most `limit`.
#[must_use]
pub fn new_unresolved_issues(organization: &str, period: &str, limit: u32) -> Call {
    Call::new(
        CONNECTOR,
        "search_issues",
        json!({
            "organizationSlug": organization,
            "query": "is:unresolved",
            "sort": "new",
            "period": period,
            "limit": limit,
        }),
    )
}

/// One issue of a `search_issues` answer, without anyone's name or email.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct IssueRow {
    /// Its short ID, such as `API-1A`.
    pub short_id: String,
    /// Its title.
    pub title: String,
    /// Its page in Sentry.
    pub url: String,
    /// How many events it has.
    pub occurrences: u64,
    /// How many users it hit.
    pub users: u64,
}

/// The issues of a `search_issues` answer (its `issues`).
#[must_use]
pub fn issues_of(answer: &Value) -> Vec<IssueRow> {
    answer
        .get("issues")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let text = |key| row.get(key).and_then(Value::as_str).map(str::to_owned);
            let count = |key| row.get(key).and_then(Value::as_u64).unwrap_or(0);
            Some(IssueRow {
                short_id: text("shortId")?,
                title: text("title").unwrap_or_default(),
                url: text("url").unwrap_or_default(),
                occurrences: count("occurrences"),
                users: count("usersImpacted"),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_sentry_calls() {
        let c = issue_details("https://acme.sentry.io/issues/1/");
        assert_eq!(
            (c.connector.as_str(), c.tool.as_str()),
            ("sentry", "get_issue_details")
        );
        assert_eq!(c.input["issueUrl"], "https://acme.sentry.io/issues/1/");
        let c = new_unresolved_issues("acme", "24h", 10);
        assert_eq!(c.tool, "search_issues");
        assert_eq!(
            c.input,
            json!({"organizationSlug": "acme", "query": "is:unresolved", "sort": "new", "period": "24h", "limit": 10})
        );
    }

    #[test]
    fn reads_issues_without_people() {
        let answer = json!({"issues": [
            {"shortId": "API-1", "title": "boom", "url": "u", "occurrences": 4, "usersImpacted": 2,
             "assigneeEmail": "<an email address>"},
            {"title": "no short id"}
        ]});
        assert_eq!(
            issues_of(&answer),
            [IssueRow {
                short_id: "API-1".into(),
                title: "boom".into(),
                url: "u".into(),
                occurrences: 4,
                users: 2,
            }]
        );
        assert_eq!(
            issues_of(&json!({"issues": [{"shortId": "B"}]}))[0].occurrences,
            0
        );
        assert_eq!(issues_of(&json!("text")), []);
    }
}
