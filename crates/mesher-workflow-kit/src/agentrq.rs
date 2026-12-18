// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! AgentRQ's MCP server, the `agentrq` remote connector
//! (`https://mcp.agentrq.com/mcp`, from the catalog repo `agentrq/agentrq`).
//!
//! Each of its tools (`task`, `issue`, `project`, `pano`, `workspace`, …)
//! takes `{"action", "payload"}`. [`call`] builds any of them; the helpers
//! below build the ones the workflows use, with the field names of the
//! server's own `help`. An answer often arrives as text that holds JSON:
//! [`parse`] reads every form (see [`crate::remote`]).
//!
//! Every message a workflow posts to an AgentRQ task ends with
//! [`signed`]'s line, `[sent by mesher workflow <name>]`.

use mesher_sdk::workflow::Failure;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{Call, remote};

/// The connector's name.
pub const CONNECTOR: &str = "agentrq";

/// A call of `tool` with `action` and `payload`.
#[must_use]
pub fn call(tool: &str, action: &str, payload: Value) -> Call {
    let mut input = Map::new();
    input.insert("action".into(), json!(action));
    input.insert("payload".into(), payload);
    Call::new(CONNECTOR, tool, Value::Object(input))
}

/// `text` with the line that says which workflow sent it.
#[must_use]
pub fn signed(text: &str, workflow: &str) -> String {
    format!(
        "{}\n\n[sent by mesher workflow {workflow}]",
        text.trim_end()
    )
}

/// `task create`: a task for an agent in `workspace_id`.
#[must_use]
pub fn task_create(workspace_id: &str, title: &str, body: &str) -> Call {
    task_create_for(workspace_id, title, body, "agent")
}

/// `task create` for `assignee`, `agent` or `human`: a human's task waits
/// in the workspace for a person.
#[must_use]
pub fn task_create_for(workspace_id: &str, title: &str, body: &str, assignee: &str) -> Call {
    call(
        "task",
        "create",
        json!({"workspaceId": workspace_id, "title": title, "body": body, "assignee": assignee}),
    )
}

/// `task listAll`: the tasks of every workspace, as summaries, narrowed by
/// `filter` (`status`, `awaitingReply`, `createdBy`, `limit` up to 50).
#[must_use]
pub fn task_list_all(filter: Value) -> Call {
    call("task", "listAll", filter)
}

/// `task changes`: the tasks whose status changed or that got messages
/// after `since` (RFC 3339), at most `limit` (up to 100).
#[must_use]
pub fn task_changes(since: &str, limit: u32) -> Call {
    call("task", "changes", json!({"since": since, "limit": limit}))
}

/// `task followUp`: asks the agent of `task_id` for more; the task reopens
/// and its agent reads `text` first.
#[must_use]
pub fn task_follow_up(workspace_id: &str, task_id: &str, text: &str) -> Call {
    call(
        "task",
        "followUp",
        json!({"workspaceId": workspace_id, "taskId": task_id, "text": text}),
    )
}

/// An issue to file with [`issue_create`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewIssue<'a> {
    /// The project it goes in.
    pub project_id: &'a str,
    /// Its title.
    pub title: &'a str,
    /// Its description, markdown.
    pub description: &'a str,
    /// `urgent`, `high`, `medium` or `low`.
    pub priority: Option<&'a str>,
    /// The milestone it belongs to.
    pub milestone_id: Option<&'a str>,
}

/// `issue create`.
#[must_use]
pub fn issue_create(issue: &NewIssue<'_>) -> Call {
    let mut payload = Map::new();
    payload.insert("projectId".into(), json!(issue.project_id));
    payload.insert("title".into(), json!(issue.title));
    payload.insert("description".into(), json!(issue.description));
    if let Some(priority) = issue.priority {
        payload.insert("priority".into(), json!(priority));
    }
    if let Some(milestone) = issue.milestone_id {
        payload.insert("milestoneId".into(), json!(milestone));
    }
    call("issue", "create", Value::Object(payload))
}

/// `issue search` by title words in a project.
#[must_use]
pub fn issue_search(project_id: &str, q: &str) -> Call {
    call("issue", "search", json!({"projectId": project_id, "q": q}))
}

/// `issue search` with `filter`: any of `q`, `projectId`, `status`
/// (`backlog`, `notstarted`, `ongoing`, `blocked`, `completed`, …),
/// `blocked` (has an open blocker), `assignee`, `workedBy` and `parentId`.
/// Without `projectId` it searches every project of the workspace.
#[must_use]
pub fn issue_search_where(filter: Value) -> Call {
    call("issue", "search", filter)
}

/// `issue workOn`: starts a task on the issue in `workspace_id`.
#[must_use]
pub fn issue_work_on(issue_id: &str, workspace_id: &str) -> Call {
    call(
        "issue",
        "workOn",
        json!({"issueId": issue_id, "workspaceId": workspace_id}),
    )
}

/// `issue addBlocker`: `issue_id` waits on `blocker_id`.
#[must_use]
pub fn issue_add_blocker(issue_id: &str, blocker_id: &str) -> Call {
    call(
        "issue",
        "addBlocker",
        json!({"issueId": issue_id, "blockerId": blocker_id}),
    )
}

/// `project create`, in `team_id` when the account has several teams.
#[must_use]
pub fn project_create(name: &str, summary: &str, team_id: Option<&str>) -> Call {
    let mut payload = Map::new();
    payload.insert("name".into(), json!(name));
    payload.insert("summary".into(), json!(summary));
    if let Some(team) = team_id {
        payload.insert("teamId".into(), json!(team));
    }
    call("project", "create", Value::Object(payload))
}

/// `project addMilestone`.
#[must_use]
pub fn project_add_milestone(project_id: &str, name: &str) -> Call {
    call(
        "project",
        "addMilestone",
        json!({"projectId": project_id, "name": name}),
    )
}

/// `pano read`: a Pano doc's markdown.
#[must_use]
pub fn pano_read(id: &str) -> Call {
    call("pano", "read", json!({"id": id}))
}

/// `pano save`: a new Pano doc, deleted `ttl_days` after this save (the
/// server's default when `None`). The answer's `id` is the doc's.
#[must_use]
pub fn pano_save(title: &str, markdown: &str, ttl_days: Option<u32>) -> Call {
    let mut payload = Map::new();
    payload.insert("title".into(), json!(title));
    payload.insert("markdown".into(), json!(markdown));
    if let Some(days) = ttl_days {
        payload.insert("ttlDays".into(), json!(days));
    }
    call("pano", "save", Value::Object(payload))
}

/// `pano save` with an `id`: replaces the title and markdown of the doc
/// `id`, read at `version` (refused if it changed since). `ttl_days` as in
/// [`pano_save`].
#[must_use]
pub fn pano_replace(
    id: &str,
    version: u64,
    title: &str,
    markdown: &str,
    ttl_days: Option<u32>,
) -> Call {
    let mut save = pano_save(title, markdown, ttl_days);
    save.input["payload"]["id"] = json!(id);
    save.input["payload"]["version"] = json!(version);
    save
}

/// The version in a `pano read` or `pano save` answer: its `version`, or
/// its `doc`'s.
#[must_use]
pub fn version_of(answer: &Value) -> Option<u64> {
    answer
        .get("version")
        .or_else(|| answer.pointer("/doc/version"))
        .and_then(Value::as_u64)
}

/// The link to the Pano doc `id`, from an AgentRQ task or doc.
#[must_use]
pub fn pano_link(id: &str) -> String {
    format!("/pano/{id}")
}

/// What a tool answered, as JSON where it holds JSON.
///
/// # Errors
///
/// A [`Failure`] when the tool answered with an error.
pub fn parse(result: &Value) -> Result<Value, Failure> {
    remote::payload(result)
}

/// The ID in an answer: its `id`, or the `id` of the `issue`, `task`,
/// `project` or `milestone` it holds.
#[must_use]
pub fn id_of(answer: &Value) -> Option<String> {
    field_of(answer, "id")
}

/// The identifier in an answer, such as `ENG-42`.
#[must_use]
pub fn identifier_of(answer: &Value) -> Option<String> {
    field_of(answer, "identifier")
}

fn field_of(answer: &Value, key: &str) -> Option<String> {
    let direct = answer.get(key).and_then(Value::as_str);
    direct
        .or_else(|| {
            ["issue", "task", "project", "milestone"]
                .iter()
                .find_map(|kind| answer.get(kind)?.get(key)?.as_str())
        })
        .map(str::to_owned)
}

/// The markdown of a `pano read` answer: its `markdown`, else its text.
#[must_use]
pub fn markdown_of(answer: &Value) -> String {
    match answer {
        Value::String(text) => text.clone(),
        other => other
            .get("markdown")
            .or_else(|| other.pointer("/doc/markdown"))
            .and_then(Value::as_str)
            .map_or_else(|| other.to_string(), str::to_owned),
    }
}

/// One row of an `issue search` answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct IssueRow {
    /// Its ID.
    pub id: String,
    /// Its identifier, such as `ENG-42`; its ID when there is none.
    pub identifier: String,
    /// Its title.
    pub title: String,
    /// Its status, such as `ongoing`.
    pub status: String,
}

/// The rows of an `issue search` answer: a list, or a list under `issues`,
/// `results` or `rows`.
#[must_use]
pub fn issues_of(answer: &Value) -> Vec<IssueRow> {
    let rows = ["issues", "results", "rows"]
        .iter()
        .find_map(|key| answer.get(key).and_then(Value::as_array))
        .or_else(|| answer.as_array());
    rows.into_iter()
        .flatten()
        .filter_map(|row| {
            let text = |key| row.get(key).and_then(Value::as_str).map(str::to_owned);
            let id = text("id")?;
            Some(IssueRow {
                identifier: text("identifier").unwrap_or_else(|| id.clone()),
                title: text("title").unwrap_or_default(),
                status: text("status").unwrap_or_default(),
                id,
            })
        })
        .collect()
}

/// One row of a `task listAll` or `task changes` answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskRow {
    /// Its ID (`id`, or `taskId` in `changes`).
    pub id: String,
    /// The workspace it is in.
    pub workspace_id: String,
    /// Its title.
    pub title: String,
    /// Its status, such as `ongoing`.
    pub status: String,
    /// Whether its agent waits on an answer.
    pub awaiting_reply: bool,
    /// How many messages it got (`changes` only).
    pub new_messages: u64,
}

/// The rows of a `task listAll` or `task changes` answer: a list, or a
/// list under `tasks`, `changes` or `results`.
#[must_use]
pub fn tasks_of(answer: &Value) -> Vec<TaskRow> {
    let rows = ["tasks", "changes", "results"]
        .iter()
        .find_map(|key| answer.get(key).and_then(Value::as_array))
        .or_else(|| answer.as_array());
    rows.into_iter()
        .flatten()
        .filter_map(|row| {
            let text = |key| row.get(key).and_then(Value::as_str).map(str::to_owned);
            Some(TaskRow {
                id: text("id").or_else(|| text("taskId"))?,
                workspace_id: text("workspaceId").unwrap_or_default(),
                title: text("title").unwrap_or_default(),
                status: text("status").unwrap_or_default(),
                awaiting_reply: row.get("awaitingReply").and_then(Value::as_bool) == Some(true),
                new_messages: row.get("newMessages").and_then(Value::as_u64).unwrap_or(0),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_the_batch_2_calls() {
        let c = task_create_for("<ws>", "T", "B", "human");
        assert_eq!(c.input["payload"]["assignee"], "human");
        assert_eq!(
            task_list_all(json!({"awaitingReply": true})).input,
            json!({"action": "listAll", "payload": {"awaitingReply": true}})
        );
        assert_eq!(
            task_changes("2026-12-17T09:00:00Z", 50).input["payload"],
            json!({"since": "2026-12-17T09:00:00Z", "limit": 50})
        );
        assert_eq!(
            issue_search_where(json!({"status": "blocked"})).input,
            json!({"action": "search", "payload": {"status": "blocked"}})
        );
        assert_eq!(
            pano_save("T", "# T", Some(14)).input["payload"],
            json!({"title": "T", "markdown": "# T", "ttlDays": 14})
        );
        assert_eq!(
            pano_save("T", "# T", None).input["payload"],
            json!({"title": "T", "markdown": "# T"})
        );
        assert_eq!(pano_link("0kGogHmaqvZ"), "/pano/0kGogHmaqvZ");
        assert_eq!(
            pano_replace("0kGogHmaqvZ", 3, "T", "# T", None).input,
            json!({"action": "save", "payload": {"id": "0kGogHmaqvZ", "version": 3, "title": "T", "markdown": "# T"}})
        );
        assert_eq!(version_of(&json!({"id": "d", "version": 4})), Some(4));
        assert_eq!(version_of(&json!({"doc": {"version": 5}})), Some(5));
        assert_eq!(version_of(&json!("saved")), None);
    }

    #[test]
    fn reads_task_rows() {
        let list = json!({"tasks": [
            {"id": "a", "workspaceId": "w", "title": "T", "status": "ongoing", "awaitingReply": true},
            {"title": "no id"}
        ]});
        assert_eq!(
            tasks_of(&list),
            [TaskRow {
                id: "a".into(),
                workspace_id: "w".into(),
                title: "T".into(),
                status: "ongoing".into(),
                awaiting_reply: true,
                new_messages: 0,
            }]
        );
        let changes = json!({"now": "x", "changes": [{"taskId": "b", "newMessages": 2}]});
        let rows = tasks_of(&changes);
        assert_eq!((rows[0].id.as_str(), rows[0].new_messages), ("b", 2));
        assert!(!rows[0].awaiting_reply);
        assert_eq!(tasks_of(&json!([{"id": "c"}]))[0].id, "c");
        assert_eq!(tasks_of(&json!({"results": []})), []);
        assert_eq!(tasks_of(&json!("none")), []);
    }

    #[test]
    fn every_call_is_action_and_payload() {
        let c = task_create("<ws>", "T", "B");
        assert_eq!(c.connector, "agentrq");
        assert_eq!(c.tool, "task");
        assert_eq!(
            c.input,
            json!({"action": "create", "payload": {"workspaceId": "<ws>", "title": "T", "body": "B", "assignee": "agent"}})
        );
        assert_eq!(
            task_follow_up("<ws>", "0kGogHmaqvZ", "more").input["payload"],
            json!({"workspaceId": "<ws>", "taskId": "0kGogHmaqvZ", "text": "more"})
        );
        assert_eq!(issue_search("<p>", "login").input["action"], "search");
        assert_eq!(
            issue_work_on("ENG-1", "<ws>").input["payload"]["workspaceId"],
            "<ws>"
        );
        assert_eq!(
            issue_add_blocker("a", "b").input["payload"],
            json!({"issueId": "a", "blockerId": "b"})
        );
        assert_eq!(
            project_add_milestone("<p>", "Beta").input["payload"]["name"],
            "Beta"
        );
        assert_eq!(
            pano_read("0kGogHmaqvZ").input,
            json!({"action": "read", "payload": {"id": "0kGogHmaqvZ"}})
        );
    }

    #[test]
    fn optional_fields_are_left_out() {
        let bare = issue_create(&NewIssue {
            project_id: "<p>",
            title: "T",
            description: "D",
            ..NewIssue::default()
        });
        assert_eq!(
            bare.input["payload"],
            json!({"projectId": "<p>", "title": "T", "description": "D"})
        );
        let full = issue_create(&NewIssue {
            project_id: "<p>",
            title: "T",
            description: "D",
            priority: Some("high"),
            milestone_id: Some("<m>"),
        });
        assert_eq!(full.input["payload"]["priority"], "high");
        assert_eq!(full.input["payload"]["milestoneId"], "<m>");
        assert_eq!(
            project_create("P", "S", None).input["payload"],
            json!({"name": "P", "summary": "S"})
        );
        assert_eq!(
            project_create("P", "S", Some("<t>")).input["payload"]["teamId"],
            "<t>"
        );
    }

    #[test]
    fn signs_messages() {
        assert_eq!(
            signed("Done.\n", "pr-ci-loop"),
            "Done.\n\n[sent by mesher workflow pr-ci-loop]"
        );
    }

    #[test]
    fn reads_answers() {
        let answer = parse(&json!({"content": [{"type": "text", "text": "{\"id\": \"i1\", \"identifier\": \"ENG-1\"}"}]})).unwrap();
        assert_eq!(id_of(&answer).as_deref(), Some("i1"));
        assert_eq!(identifier_of(&answer).as_deref(), Some("ENG-1"));
        assert_eq!(
            id_of(&json!({"project": {"id": "p1"}})).as_deref(),
            Some("p1")
        );
        assert_eq!(id_of(&json!({"milestone": {"name": "x"}})), None);
        assert_eq!(id_of(&json!("text")), None);
        assert_eq!(markdown_of(&json!({"markdown": "# Spec"})), "# Spec");
        assert_eq!(markdown_of(&json!({"doc": {"markdown": "# Doc"}})), "# Doc");
        assert_eq!(markdown_of(&json!("# Plain")), "# Plain");
        assert_eq!(markdown_of(&json!({"other": 1})), r#"{"other":1}"#);
    }

    #[test]
    fn reads_search_rows() {
        let want = vec![IssueRow {
            id: "i1".into(),
            identifier: "ENG-1".into(),
            title: "Login fails".into(),
            status: "ongoing".into(),
        }];
        let row =
            json!({"id": "i1", "identifier": "ENG-1", "title": "Login fails", "status": "ongoing"});
        assert_eq!(issues_of(&json!({"issues": [row]})), want);
        assert_eq!(issues_of(&json!({"results": [row]})), want);
        assert_eq!(issues_of(&json!([row, {"title": "no id"}])), want);
        let bare = issues_of(&json!({"rows": [{"id": "i2"}]}));
        assert_eq!(bare[0].identifier, "i2");
        assert_eq!(bare[0].title, "");
        assert_eq!(issues_of(&json!({"none": []})), Vec::new());
    }
}
