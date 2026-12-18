// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use ci::Diagnosis;
use mesher_workflow_kit::testing::{self, Ran};
use serde_json::Value;

const RUN: &str = include_str!("../fixtures/github-workflow-run-failed.json");
const BUILDKITE: &str = include_str!("../fixtures/buildkite-build-failed.json");
const CIRCLECI: &str = include_str!("../fixtures/circleci-workflow-failed.json");
const LOGS: &str = include_str!("../fixtures/github-actions-get-job-logs.json");
const REAL: &str = include_str!("../fixtures/typesafe-jev-classify-real.json");
const FLAKY: &str = include_str!("../fixtures/typesafe-jev-classify-flaky.json");
const DIAGNOSIS: &str = include_str!("../fixtures/anthropic-diagnosis.json");
const RERUN: &str = include_str!("../fixtures/github-actions-rerun.json");
const PR: &str = include_str!("../fixtures/github-pull-request-read.json");
const FOLLOW_UP: &str = include_str!("../fixtures/agentrq-task-followup.json");
const TASK: &str = include_str!("../fixtures/agentrq-task-create.json");
const COMMENT: &str = include_str!("../fixtures/github-add-issue-comment.json");
const EXAMPLE_GITHUB: &str = include_str!("../examples/ci-failed.json");
const EXAMPLE_BUILDKITE: &str = include_str!("../examples/buildkite-build-failed.json");
const EXAMPLE_CIRCLECI: &str = include_str!("../examples/circleci-workflow-failed.json");

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn settings() -> Value {
    json!({"repos": {"octocat/Hello-World": {"workspaceId": "<AgentRQ workspace id>"}}})
}

/// Connectors that answer with the fixtures; `fail` names tools that fail
/// once, `kind` is the fixture the classifier answers with.
struct Fake {
    calls: Vec<(String, String, Value)>,
    fail: Vec<&'static str>,
    kind: &'static str,
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            calls: Vec::new(),
            fail: Vec::new(),
            kind: REAL,
        }
    }
}

impl Fake {
    fn name(tool: &str, input: &Value) -> String {
        match (input["action"].as_str(), input["method"].as_str()) {
            (Some(action), _) => format!("{tool}.{action}"),
            (None, Some(method)) => format!("{tool}.{method}"),
            _ => tool.to_owned(),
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
        Ok(parse(match what.as_str() {
            "get_job_logs" => LOGS,
            "classify" => self.kind,
            "createMessage" => DIAGNOSIS,
            "actions_run_trigger.rerun_failed_jobs" => RERUN,
            "pull_request_read.get" => PR,
            "task.followUp" => FOLLOW_UP,
            "task.create" => TASK,
            _ => COMMENT,
        }))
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
fn hands_a_real_failure_back_to_the_agent() {
    let mut fake = Fake::default();
    let ran = fake.run(&parse(EXAMPLE_GITHUB), &settings());
    let out = last(&ran);
    assert_eq!(
        out["summary"],
        "CI failure on octocat/Hello-World#1347 (real): diagnosis sent to task 0kGogHmaqvZ; commented on the pull request"
    );
    assert_eq!(
        fake.tools(),
        [
            "get_job_logs",
            "classify",
            "createMessage",
            "task.followUp",
            "add_issue_comment"
        ]
    );
    let logs = fake.input_of("get_job_logs");
    assert_eq!(fake.calls[0].0, "github-actions");
    assert_eq!(logs["run_id"], 9_876_543_210_u64);
    assert_eq!(logs["tail_lines"], 300);
    let classify = fake.input_of("classify");
    assert!(
        classify["state"]["logs"]
            .as_str()
            .unwrap()
            .contains("accept_expired ... FAILED")
    );
    let prompt = fake.input_of("createMessage")["prompt"].as_str().unwrap();
    assert!(prompt.contains("## test\nrunning 42 tests"));
    let follow_up = &fake.input_of("task.followUp")["payload"];
    assert_eq!(follow_up["taskId"], "0kGogHmaqvZ");
    assert_eq!(follow_up["workspaceId"], "<AgentRQ workspace id>");
    let text = follow_up["text"].as_str().unwrap();
    assert!(text.starts_with("**CI failed** on `0kGogHmaqvZ/team-invites` (CI, attempt 1): real"));
    assert!(text.contains("**Files:** src/invites.rs"));
    assert!(text.ends_with("[sent by mesher workflow pr-ci-loop]"));
    let comment = fake.input_of("add_issue_comment");
    assert_eq!(comment["issue_number"], 1347);
    assert!(
        comment["body"]
            .as_str()
            .unwrap()
            .ends_with("<sub>mesher workflow pr-ci-loop</sub>")
    );
    assert_eq!(out["done"]["diagnosis"]["files"], json!(["src/invites.rs"]));
}

#[test]
fn re_runs_a_flaky_failure_once() {
    let mut fake = Fake {
        kind: FLAKY,
        ..Fake::default()
    };
    let ran = fake.run(&parse(EXAMPLE_GITHUB), &settings());
    assert_eq!(
        last(&ran)["summary"],
        "Re-ran the failed jobs on octocat/Hello-World#1347: the failure looked flaky"
    );
    assert_eq!(
        fake.input_of("actions_run_trigger.rerun_failed_jobs")["run_id"],
        9_876_543_210_u64
    );
    assert_eq!(
        ran[2].answer["summary"],
        "Re-running the failed jobs on octocat/Hello-World#1347 (flaky, attempt 1 of 2)"
    );
    // The second attempt failed too: now it is diagnosed.
    let mut fake = Fake {
        kind: FLAKY,
        ..Fake::default()
    };
    let mut input = parse(EXAMPLE_GITHUB);
    input["payload"]["workflow_run"]["run_attempt"] = json!(2);
    let ran = fake.run(&input, &settings());
    assert!(
        last(&ran)["summary"]
            .as_str()
            .unwrap()
            .starts_with("CI failure on octocat/Hello-World#1347 (flaky): diagnosis sent")
    );
}

#[test]
fn a_refused_re_run_is_diagnosed() {
    let mut fake = Fake {
        kind: FLAKY,
        fail: vec!["actions_run_trigger.rerun_failed_jobs"],
        ..Fake::default()
    };
    let ran = fake.run(&parse(EXAMPLE_GITHUB), &settings());
    let out = last(&ran);
    assert_eq!(
        out["done"]["failed"][0],
        "Re-running: actions_run_trigger.rerun_failed_jobs failed"
    );
    assert_eq!(out["done"]["followedUp"], true);
}

#[test]
fn diagnoses_without_logs() {
    let mut fake = Fake {
        fail: vec!["get_job_logs"],
        ..Fake::default()
    };
    fake.run(&parse(EXAMPLE_GITHUB), &settings());
    let prompt = fake.input_of("createMessage")["prompt"].as_str().unwrap();
    assert!(prompt.contains("(no logs: get_job_logs failed)"));
}

#[test]
fn cuts_long_logs() {
    let mut fake = Fake::default();
    let mut s = settings();
    s["limits"] = json!({"maxBytes": 100});
    let ran = fake.run(&parse(EXAMPLE_GITHUB), &s);
    assert!(
        last(&ran)["summary"]
            .as_str()
            .unwrap()
            .ends_with("; logs cut to /limits/maxBytes")
    );
}

#[test]
fn finds_the_task_in_the_pull_request_title() {
    let mut fake = Fake::default();
    let mut input = parse(EXAMPLE_GITHUB);
    input["payload"]["workflow_run"]["head_branch"] = json!("team-invites");
    input["payload"]["workflow_run"]["display_title"] = json!("Add team invites");
    let ran = fake.run(&input, &settings());
    assert_eq!(fake.tools()[3], "pull_request_read.get");
    assert_eq!(last(&ran)["done"]["taskId"], "0kGogHmaqvZ");
}

#[test]
fn creates_a_task_when_no_task_takes_it() {
    // No task in the branch, the title or the pull request.
    let mut fake = Fake {
        fail: vec!["pull_request_read.get"],
        ..Fake::default()
    };
    let mut input = parse(EXAMPLE_GITHUB);
    input["payload"]["workflow_run"]["head_branch"] = json!("team-invites");
    input["payload"]["workflow_run"]
        .as_object_mut()
        .unwrap()
        .remove("display_title");
    let ran = fake.run(&input, &settings());
    let out = last(&ran);
    assert_eq!(
        out["summary"],
        "CI failure on octocat/Hello-World#1347 (real): new task 0tAsKnEw001 created; commented on the pull request; 1 actions failed"
    );
    let create = &fake.input_of("task.create")["payload"];
    assert_eq!(
        create["title"],
        "Fix CI on octocat/Hello-World#1347: accept_expired returns 200 for an expired invite"
    );
    // A follow-up the task's workspace refuses becomes a new task.
    let mut fake = Fake {
        fail: vec!["task.followUp"],
        ..Fake::default()
    };
    let ran = fake.run(&parse(EXAMPLE_GITHUB), &settings());
    assert_eq!(last(&ran)["done"]["newTask"], "0tAsKnEw001");
}

#[test]
fn without_a_workspace_or_a_comment_it_only_diagnoses() {
    let mut fake = Fake::default();
    let s = json!({"repos": {"octocat/Hello-World": {}}, "github": {"comment": false}});
    let ran = fake.run(&parse(EXAMPLE_GITHUB), &s);
    assert_eq!(
        last(&ran)["summary"],
        "CI failure on octocat/Hello-World#1347 (real): diagnosed; no AgentRQ task took it"
    );
    assert_eq!(fake.tools(), ["get_job_logs", "classify", "createMessage"]);
}

#[test]
fn reads_buildkite_and_circleci_failures() {
    let mut fake = Fake {
        kind: FLAKY,
        ..Fake::default()
    };
    let ran = fake.run(&parse(EXAMPLE_BUILDKITE), &settings());
    // No logs and no re-run off GitHub: a flaky one is diagnosed too.
    assert_eq!(
        fake.tools(),
        [
            "classify",
            "createMessage",
            "task.followUp",
            "add_issue_comment"
        ]
    );
    assert!(
        fake.input_of("createMessage")["prompt"]
            .as_str()
            .unwrap()
            .contains("(no logs: the CI's webhook carries no logs)")
    );
    assert!(
        last(&ran)["summary"]
            .as_str()
            .unwrap()
            .starts_with("CI failure on octocat/Hello-World#1347 (flaky)")
    );
    let mut fake = Fake::default();
    let s = json!({"repos": {"circleci/webhook-service": {"workspaceId": "<w>"}}});
    let ran = fake.run(&parse(EXAMPLE_CIRCLECI), &s);
    assert_eq!(fake.tools(), ["classify", "createMessage", "task.create"]);
    assert!(
        last(&ran)["summary"]
            .as_str()
            .unwrap()
            .starts_with("CI failure on circleci/webhook-service@main (real)")
    );
}

#[test]
fn skips_and_refuses() {
    let out = testing::run(
        start,
        testing::step("start", parse(EXAMPLE_GITHUB), json!({"repos": {}})),
    );
    assert_eq!(
        out["summary"],
        "Skipped: octocat/Hello-World is not in /repos"
    );
    let out = testing::run(
        start,
        testing::step("start", json!({"event": "push", "payload": {}}), settings()),
    );
    assert_eq!(
        out["summary"],
        "Stopped: \"push\" is not a CI failure this workflow reads"
    );
    let out = testing::run(
        start,
        testing::step(
            "start",
            json!({"event": "ci.failed", "payload": {}}),
            settings(),
        ),
    );
    assert_eq!(
        out["summary"],
        "Stopped: the CI run names no GitHub repository"
    );
    // A GitHub run with no id is classified from the webhook.
    let mut input = parse(EXAMPLE_GITHUB);
    input["payload"]["workflow_run"]
        .as_object_mut()
        .unwrap()
        .remove("id");
    let out = testing::run(start, testing::step("start", input, settings()));
    assert_eq!(out["calls"][0]["tool"], "classify");
}

#[test]
fn reads_repository_urls() {
    assert_eq!(
        ci::repo_of_url("https://github.com/a/b").as_deref(),
        Some("a/b")
    );
    assert_eq!(
        ci::repo_of_url("https://github.com/a/b/").as_deref(),
        Some("a/b")
    );
    assert_eq!(
        ci::repo_of_url("git@github.com:a/b.git").as_deref(),
        Some("a/b")
    );
    assert_eq!(ci::repo_of_url("https://gitlab.com/a/b"), None);
    assert_eq!(ci::repo_of_url("https://github.com/a"), None);
    assert_eq!(ci::repo_of_url("https://github.com/a/b/c"), None);
    assert_eq!(ci::repo_of_url("https://github.com//b"), None);
}

#[test]
#[allow(clippy::too_many_lines)] // one table of bad settings and answers, step by step
fn bad_settings_or_answers_stop_a_step() {
    let github = parse(EXAMPLE_GITHUB);
    let start_with = |s: Value| testing::run(start, testing::step("start", github.clone(), s));
    let repo = |v: Value| json!({"repos": {"octocat/Hello-World": v}});
    assert_eq!(start_with(repo(json!({"workspaceId": 1})))["status"], "err");
    let mut s = settings();
    s["logs"] = json!({"tailLines": "x"});
    assert_eq!(start_with(s)["status"], "err");
    let buildkite = parse(EXAMPLE_BUILDKITE);
    let mut s = settings();
    s["decide"] = json!({"provider": "x"});
    assert_eq!(
        testing::run(start, testing::step("start", buildkite, s.clone()))["status"],
        "err"
    );

    let state = json!(State::default());
    let later = |f: StepFn, settings: Value, result: Value, state: Value| {
        testing::run(f, testing::later("x", json!({}), settings, result, state))
    };
    assert_eq!(
        later(logs, settings(), parse(LOGS), json!(1))["status"],
        "err"
    );
    assert_eq!(
        later(logs, settings(), json!({"isError": true}), state.clone())["status"],
        "err"
    );
    assert_eq!(
        later(
            logs,
            json!({"limits": {"maxBytes": "x"}}),
            parse(LOGS),
            state.clone()
        )["status"],
        "err"
    );
    assert_eq!(
        later(classified, settings(), parse(REAL), json!(1))["status"],
        "err"
    );
    assert_eq!(
        later(classified, settings(), json!({}), state.clone())["status"],
        "err"
    );
    assert_eq!(
        later(
            classified,
            json!({"maxReruns": "x"}),
            parse(REAL),
            state.clone()
        )["status"],
        "err"
    );
    assert_eq!(
        later(
            classified,
            json!({"llm": {"provider": "x"}}),
            parse(REAL),
            state.clone()
        )["status"],
        "err"
    );
    assert_eq!(
        later(rerun, settings(), parse(RERUN), json!(1))["status"],
        "err"
    );
    assert_eq!(
        later(rerun_failed, settings(), Value::Null, json!(1))["status"],
        "err"
    );
    assert_eq!(
        later(diagnosed, settings(), parse(DIAGNOSIS), json!(1))["status"],
        "err"
    );
    assert_eq!(
        later(diagnosed, settings(), json!({"text": "no"}), state.clone())["status"],
        "err"
    );
    let out = later(
        diagnosed,
        settings(),
        json!({"json": {"files": "x"}}),
        state.clone(),
    );
    assert_eq!(out["summary"], "The model's diagnosis did not fit");
    assert_eq!(
        later(
            diagnosed,
            json!({"github": {"comment": 1}}),
            parse(DIAGNOSIS),
            state.clone()
        )["status"],
        "err"
    );
    assert_eq!(later(act, settings(), json!({}), json!(1))["status"], "err");
    assert_eq!(
        later(act_failed, settings(), json!({}), json!(1))["status"],
        "err"
    );
    let reading = json!(State {
        cursor: 0,
        ..State::default()
    });
    assert_eq!(
        later(act, settings(), json!({"isError": true}), reading)["status"],
        "err"
    );
    let creating = json!(State {
        cursor: 2,
        ..State::default()
    });
    assert_eq!(
        later(act, settings(), json!({"isError": true}), creating.clone())["status"],
        "err"
    );
    // A new task whose answer has no id, and a failure with no reason.
    let out = later(act, settings(), json!("created"), creating.clone());
    assert_eq!(out["done"]["newTask"], "");
    let out = later(act_failed, settings(), Value::Null, creating);
    assert_eq!(out["done"]["failed"][0], "Creating a task for an agent: ");
    let out = later(rerun_failed, settings(), Value::Null, state);
    assert_eq!(out["calls"][0]["tool"], "createMessage");
}

#[test]
fn writes_a_diagnosis_without_files_or_url() {
    let d = Diagnosis {
        headline: "h".into(),
        cause: "c".into(),
        fix: "f".into(),
        files: vec![],
    };
    let run = Run {
        branch: "b".into(),
        name: "n".into(),
        attempt: 1,
        ..Run::default()
    };
    assert_eq!(
        d.markdown(&run, "real"),
        "**CI failed** on `b` (n, attempt 1): real\n\nh\n\n**Cause:** c\n\n**Fix:** f"
    );
    assert_eq!(Action::Comment.label(), "Commenting on the pull request");
}

#[test]
fn routes_through_the_component() {
    let request = ToolRequest {
        tool: "start".into(),
        body: json!({"run": {"id": "r", "input": {"event": "push"}, "settings": {}}, "step": "start", "result": {}, "state": null}).to_string(),
        ..ToolRequest::default()
    };
    let response = PrCiLoop::call_tool(request).unwrap();
    let out: Value = serde_json::from_str(&response.structured.unwrap()).unwrap();
    assert_eq!(out["status"], "err");
    assert!(MANIFEST.contains("\"name\": \"pr-ci-loop\""));
    assert_eq!(parse(EXAMPLE_GITHUB)["payload"], parse(RUN));
    assert_eq!(parse(EXAMPLE_BUILDKITE)["payload"], parse(BUILDKITE));
    assert_eq!(parse(EXAMPLE_CIRCLECI)["payload"], parse(CIRCLECI));
}

/// Try it, after an import with the package's settings example: every
/// example gets past the settings and on to its first call.
#[test]
fn every_example_runs_with_the_settings_example() {
    let package: Value = serde_json::from_str(include_str!("../workflow.json")).unwrap();
    for example in [EXAMPLE_GITHUB, EXAMPLE_BUILDKITE, EXAMPLE_CIRCLECI] {
        let input: Value = serde_json::from_str(example).unwrap();
        let step = testing::step("start", input, package["settingsExample"].clone());
        let out = testing::run(start, step);
        assert!(!out["calls"][0].is_null());
    }
}
