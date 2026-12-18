// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use guard::Pull;
use mesher_workflow_kit::testing::{self, Ran};
use serde_json::Value;

const COMPLETED: &str = include_str!("../fixtures/agentrq-task-completed.json");
const OPEN: &str = include_str!("../fixtures/github-search-pull-requests-open.json");
const MERGED: &str = include_str!("../fixtures/github-search-pull-requests-merged.json");
const CLOSED: &str = include_str!("../fixtures/github-search-pull-requests-closed.json");
const NONE: &str = include_str!("../fixtures/github-search-pull-requests-none.json");
const PASSING: &str = include_str!("../fixtures/github-check-runs-passing.json");
const FAILING: &str = include_str!("../fixtures/github-check-runs-failing.json");
const FOLLOW_UP: &str = include_str!("../fixtures/agentrq-task-followup.json");
const CREATE: &str = include_str!("../fixtures/agentrq-task-create.json");
const DOCS: &str = include_str!("../fixtures/typesafe-jev-check-docs.json");
const DISCORD: &str = include_str!("../fixtures/discord-send-message.json");
const EX_COMPLETED: &str = include_str!("../examples/task-completed.json");
const EX_MANUAL: &str = include_str!("../examples/manual.json");

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn settings() -> Value {
    json!({
        "workspaces": {"0exampleWs1": {"repo": "octocat/Hello-World"}},
        "docs": {"workspaceId": "<AgentRQ docs workspace id>"},
        "notify": {"discord": {"channelId": "<Discord channel id>"}}
    })
}

/// Connectors that answer with the fixtures: `search` and `checks` are
/// what the search and the checks answer; `fail` names tools that fail
/// once.
struct Fake {
    calls: Vec<(String, String, Value)>,
    fail: Vec<&'static str>,
    search: &'static str,
    checks: &'static str,
    docs: Value,
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            calls: Vec::new(),
            fail: Vec::new(),
            search: OPEN,
            checks: PASSING,
            docs: parse(DOCS),
        }
    }
}

impl Fake {
    fn name(tool: &str, input: &Value) -> String {
        match input["action"].as_str() {
            Some(action) => format!("{tool}.{action}"),
            None => tool.to_owned(),
        }
    }

    fn answer(&mut self, connector: &str, tool: &str, input: &Value) -> Result<Value, String> {
        self.calls
            .push((connector.to_owned(), tool.to_owned(), input.clone()));
        let what = Self::name(tool, input);
        if let Some(at) = self.fail.iter().position(|f| *f == what) {
            self.fail.remove(at);
            return Err(format!("{what} failed"));
        }
        Ok(match what.as_str() {
            "search_pull_requests" => parse(self.search),
            "pull_request_read" => parse(self.checks),
            "check" => self.docs.clone(),
            "task.followUp" => parse(FOLLOW_UP),
            "task.create" => parse(CREATE),
            _ => parse(DISCORD),
        })
    }

    fn run(&mut self, input: &Value, settings: &Value) -> Vec<Ran> {
        testing::simulate(
            STEPS,
            "start",
            input,
            settings,
            &mut |c, t, i| self.answer(c, t, i),
            &mut |_| None,
        )
    }

    fn tools(&self) -> Vec<String> {
        self.calls
            .iter()
            .map(|(_, t, i)| Self::name(t, i))
            .collect()
    }

    fn input_of(&self, what: &str) -> &Value {
        &self
            .calls
            .iter()
            .find(|(_, t, i)| Self::name(t, i) == what)
            .unwrap()
            .2
    }
}

fn last(ran: &[Ran]) -> &Value {
    &ran.last().unwrap().answer
}

#[test]
fn an_open_pull_request_with_passing_checks_gets_a_docs_task() {
    let mut fake = Fake::default();
    let ran = fake.run(&parse(EX_COMPLETED), &settings());
    let out = last(&ran);
    assert_eq!(
        out["summary"],
        "0exampleTk1: octocat/Hello-World#1361 open, no check failing; docs task 0tAsKdOcs01"
    );
    assert_eq!(
        fake.tools(),
        [
            "search_pull_requests",
            "pull_request_read",
            "check",
            "task.create"
        ]
    );
    assert_eq!(
        fake.input_of("search_pull_requests")["query"],
        "repo:octocat/Hello-World is:pr 0exampleTk1 in:title"
    );
    assert_eq!(
        fake.input_of("pull_request_read"),
        &json!({"owner": "octocat", "repo": "Hello-World", "method": "get_check_runs", "pullNumber": 1361})
    );
    let evidence = &fake.input_of("check")["state"];
    assert_eq!(evidence["task"]["title"], "Add the agentrq hook");
    assert_eq!(
        evidence["pullRequest"]["title"],
        "Add the agentrq hook (0exampleTk1)"
    );
    let task = &fake.input_of("task.create")["payload"];
    assert_eq!(task["workspaceId"], "<AgentRQ docs workspace id>");
    assert_eq!(
        task["title"],
        "Document: Add the agentrq hook (0exampleTk1)"
    );
    let body = task["body"].as_str().unwrap();
    assert!(body.starts_with(
        "The AgentRQ task \"Add the agentrq hook\" (0exampleTk1) was completed with the pull request octocat/Hello-World#1361 (open)"
    ));
    assert!(body.contains("(0.81)"));
    assert!(body.ends_with("[sent by mesher workflow task-completion-guard]"));
    // Below the threshold: no docs task.
    let mut fake = Fake {
        docs: json!({"probability": 0.2}),
        ..Fake::default()
    };
    let ran = fake.run(&parse(EX_COMPLETED), &settings());
    assert_eq!(
        last(&ran)["summary"],
        "0exampleTk1: octocat/Hello-World#1361 open, no check failing; no docs impact (0.20)"
    );
}

#[test]
fn failing_checks_go_back_to_the_agent() {
    let mut fake = Fake {
        checks: FAILING,
        ..Fake::default()
    };
    let ran = fake.run(&parse(EX_COMPLETED), &settings());
    assert_eq!(
        last(&ran)["summary"],
        "0exampleTk1: octocat/Hello-World#1361 1 checks failing (1 still running); followed up with the agent"
    );
    assert_eq!(
        fake.tools(),
        ["search_pull_requests", "pull_request_read", "task.followUp"]
    );
    let follow = &fake.input_of("task.followUp")["payload"];
    assert_eq!(
        (&follow["workspaceId"], &follow["taskId"]),
        (&json!("0exampleWs1"), &json!("0exampleTk1"))
    );
    assert_eq!(
        follow["text"],
        "You completed the task but checks fail on its pull request #1361 (https://github.com/octocat/Hello-World/pull/1361): test. Fix them and push to the same branch.\n\n[sent by mesher workflow task-completion-guard]"
    );
    assert_eq!(last(&ran)["done"]["problem"], json!({"failing": ["test"]}));
}

#[test]
fn no_pull_request_or_a_closed_one_goes_back_to_the_agent() {
    let mut fake = Fake {
        search: NONE,
        ..Fake::default()
    };
    let ran = fake.run(&parse(EX_COMPLETED), &settings());
    assert_eq!(
        last(&ran)["summary"],
        "0exampleTk1: no pull request in octocat/Hello-World; followed up with the agent"
    );
    let text = fake.input_of("task.followUp")["payload"]["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(text.starts_with(
        "You completed the task but no pull request in octocat/Hello-World has the task ID 0exampleTk1 in its title."
    ));
    let mut fake = Fake {
        search: CLOSED,
        ..Fake::default()
    };
    let ran = fake.run(&parse(EX_COMPLETED), &settings());
    assert_eq!(
        last(&ran)["summary"],
        "0exampleTk1: octocat/Hello-World#1361 closed without merging; followed up with the agent"
    );
    assert!(
        fake.input_of("task.followUp")["payload"]["text"]
            .as_str()
            .unwrap()
            .contains("#1361 (https://github.com/octocat/Hello-World/pull/1361) was closed without being merged")
    );
    assert_eq!(fake.tools().len(), 2);
}

#[test]
fn a_merged_pull_request_is_announced() {
    let mut fake = Fake {
        search: MERGED,
        ..Fake::default()
    };
    let ran = fake.run(&parse(EX_COMPLETED), &settings());
    assert_eq!(
        last(&ran)["summary"],
        "0exampleTk1: octocat/Hello-World#1361 merged; posted to Discord; docs task 0tAsKdOcs01"
    );
    let message = fake.input_of("sendMessage");
    assert_eq!(message["channelId"], "<Discord channel id>");
    assert_eq!(
        message["content"],
        "Merged **octocat/Hello-World#1361**: Add the agentrq hook (0exampleTk1). It completes the AgentRQ task \"Add the agentrq hook\" (0exampleTk1). https://github.com/octocat/Hello-World/pull/1361"
    );
    assert!(
        fake.input_of("task.create")["payload"]["body"]
            .as_str()
            .unwrap()
            .contains("(merged)")
    );
    // Without a channel or a docs workspace, only the checks are read; a
    // manual run has no title.
    let mut fake = Fake {
        search: MERGED,
        ..Fake::default()
    };
    let s = json!({"workspaces": {"0exampleWs1": {"repo": "octocat/Hello-World"}}});
    let ran = fake.run(&parse(EX_MANUAL), &s);
    assert_eq!(
        last(&ran)["summary"],
        "0exampleTk1: octocat/Hello-World#1361 merged"
    );
    assert_eq!(fake.tools(), ["search_pull_requests", "pull_request_read"]);
}

#[test]
fn failures_are_noted_and_the_rest_goes_on() {
    let mut fake = Fake {
        search: MERGED,
        fail: vec!["pull_request_read", "sendMessage", "check"],
        ..Fake::default()
    };
    let ran = fake.run(&parse(EX_COMPLETED), &settings());
    let out = last(&ran);
    assert_eq!(
        out["summary"],
        "0exampleTk1: octocat/Hello-World#1361 merged; 3 steps failed"
    );
    assert_eq!(
        out["done"]["failed"],
        json!([
            "Reading the checks: pull_request_read failed",
            "Posting to Discord: sendMessage failed",
            "Checking for a docs impact: check failed"
        ])
    );
    let mut fake = Fake {
        search: NONE,
        fail: vec!["task.followUp"],
        ..Fake::default()
    };
    let ran = fake.run(&parse(EX_COMPLETED), &settings());
    assert_eq!(
        last(&ran)["summary"],
        "0exampleTk1: no pull request in octocat/Hello-World; 1 steps failed"
    );
}

#[test]
fn skips_and_refuses() {
    let start_with = |input: Value, s: Value| testing::run(start, testing::step("start", input, s));
    let out = start_with(parse(EX_COMPLETED), json!({"workspaces": {}}));
    assert_eq!(
        out["summary"],
        "Skipped: the workspace of 0exampleTk1 is not in /workspaces"
    );
    let mut human = parse(EX_COMPLETED);
    human["payload"]["data"]["assignee"] = json!("human");
    assert_eq!(
        start_with(human, settings())["summary"],
        "Skipped: 0exampleTk1 is a person's task"
    );
    assert_eq!(
        start_with(json!({"event": "task.created", "payload": {}}), settings())["summary"],
        "Stopped: \"task.created\" is not an event this workflow reads"
    );
    for input in [
        json!({"event": "task.completed", "payload": {}}),
        json!({"taskId": "short", "workspaceId": "w"}),
        json!({"taskId": "0exampleTk1"}),
    ] {
        assert_eq!(
            start_with(input, settings())["summary"],
            "Stopped: the input names no task ID and workspace"
        );
    }
    let s = json!({"workspaces": {"0exampleWs1": {"repo": "nope"}}});
    assert_eq!(
        start_with(parse(EX_MANUAL), s)["summary"],
        "Stopped: the repo \"nope\" is not owner/name"
    );
    let s = json!({"workspaces": {"0exampleWs1": {"repo": 1}}});
    assert_eq!(start_with(parse(EX_MANUAL), s)["status"], "err");
}

#[test]
fn bad_settings_or_answers_stop_a_step() {
    let later = |f: StepFn, settings: Value, result: Value, state: Value| {
        testing::run(f, testing::later("x", json!({}), settings, result, state))
    };
    let state = State {
        repo: "octocat/Hello-World".into(),
        ..State::default()
    };
    let error = json!({"isError": true});
    for f in [found as StepFn, checked, act, act_failed] {
        assert_eq!(later(f, settings(), json!({}), json!(1))["status"], "err");
    }
    assert_eq!(
        later(found, settings(), error.clone(), json!(state))["status"],
        "err"
    );
    assert_eq!(
        later(checked, settings(), error.clone(), json!(state))["status"],
        "err"
    );
    let bad_repo = State {
        repo: "nope".into(),
        ..State::default()
    };
    let mut open = parse(OPEN);
    open = parse(open.as_str().unwrap());
    open["items"][0]["title"] = json!("x");
    open["items"][1]["title"] = json!("(0exampleTk1)");
    let mut task_state = bad_repo.clone();
    task_state.task.id = "0exampleTk1".into();
    assert_eq!(
        later(found, settings(), open, json!(task_state))["summary"],
        "Stopped: the repo \"nope\" is not owner/name"
    );
    for bad in [
        json!({"notify": {"discord": {"channelId": 1}}}),
        json!({"docs": {"workspaceId": 1}}),
        json!({"docs": {"threshold": "x"}}),
    ] {
        assert_eq!(
            later(checked, bad, parse(PASSING), json!(state))["status"],
            "err"
        );
    }
    // The docs check with a bad decision model; a bad check answer.
    let fine = State {
        repo: "octocat/Hello-World".into(),
        pull: Some(Pull::default()),
        ..State::default()
    };
    let s = json!({"docs": {"workspaceId": "<d>"}, "decide": {"provider": "x"}});
    assert_eq!(
        later(checked, s, parse(PASSING), json!(fine))["status"],
        "err"
    );
    let mut asked = fine.clone();
    asked.cursor = 2;
    assert_eq!(
        later(act, settings(), json!({}), json!(asked))["status"],
        "err"
    );
    let mut created = fine.clone();
    created.cursor = 3;
    assert_eq!(
        later(act, settings(), error, json!(created))["status"],
        "err"
    );
    // A task answer with no id; a failure with no reason.
    let out = later(act, json!({}), json!("created"), json!(created));
    assert_eq!(out["done"]["docsTask"], "created");
    let out = later(act_failed, json!({}), Value::Null, json!(fine));
    assert_eq!(out["done"]["failed"][0], "Following up with the agent: ");
}

#[test]
fn reads_titles_and_says_what_it_did() {
    assert!(guard::names_task("Fix it (0kGogHmaqvZ)", "0kGogHmaqvZ"));
    assert!(guard::names_task("0kGogHmaqvZ: fix", "0kGogHmaqvZ"));
    assert!(!guard::names_task("x0kGogHmaqvZ", "0kGogHmaqvZ"));
    assert!(!guard::names_task(
        "0kGogHmaqvZx and x0kGogHmaqvZ",
        "0kGogHmaqvZ"
    ));
    assert!(guard::names_task(
        "x0kGogHmaqvZ then 0kGogHmaqvZ",
        "0kGogHmaqvZ"
    ));
    // Open first, then merged, then closed.
    let item = |n: u64, state: &str, merged: bool| json!({"number": n, "title": "T (0kGogHmaqvZ)", "state": state, "merged": merged});
    let pick = |items: Vec<Value>| guard::pick(&items, "0kGogHmaqvZ").unwrap().number;
    assert_eq!(
        pick(vec![item(1, "closed", false), item(2, "open", false)]),
        2
    );
    assert_eq!(
        pick(vec![item(1, "closed", false), item(3, "closed", true)]),
        3
    );
    assert_eq!(pick(vec![item(4, "closed", false)]), 4);
    assert_eq!(guard::pick(&[json!({"title": 1})], "0kGogHmaqvZ"), None);
    // What a state with no pull request read says.
    let state = State::default();
    assert_eq!(state.summary(), ": no pull request read");
    assert_eq!(state.follow_up(), None);
    assert_eq!(state.announcement(), None);
    assert_eq!(Action::DocsTask.label(), "Asking the docs workspace");
    let closed_merged = State {
        pull: Some(Pull {
            merged: true,
            ..Pull::default()
        }),
        problem: Problem::Closed,
        ..State::default()
    };
    assert_eq!(closed_merged.announcement(), None);
}

#[test]
fn routes_through_the_component() {
    let request = ToolRequest {
        tool: "start".into(),
        body: json!({"run": {"id": "r", "input": {}, "settings": {}}, "step": "start", "result": {}, "state": null}).to_string(),
        ..ToolRequest::default()
    };
    let response = TaskCompletionGuard::call_tool(request).unwrap();
    let out: Value = serde_json::from_str(&response.structured.unwrap()).unwrap();
    assert_eq!(out["status"], "err");
    assert!(MANIFEST.contains("\"name\": \"task-completion-guard\""));
    assert_eq!(parse(EX_COMPLETED)["payload"], parse(COMPLETED));
}

/// Try it, after an import with the package's settings example: every
/// example gets past the settings and on to its first call.
#[test]
fn every_example_runs_with_the_settings_example() {
    let package: Value = serde_json::from_str(include_str!("../workflow.json")).unwrap();
    for example in [EX_COMPLETED, EX_MANUAL] {
        let input: Value = serde_json::from_str(example).unwrap();
        let step = testing::step("start", input, package["settingsExample"].clone());
        let out = testing::run(start, step);
        assert!(!out["calls"][0].is_null());
    }
}
