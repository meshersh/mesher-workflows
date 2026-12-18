// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use digest::Digest;
use mesher_workflow_kit::testing::{self, Ran};

const TIME: &str = include_str!("../fixtures/time-now.json");
const CHANGES: &str = include_str!("../fixtures/agentrq-task-changes.json");
const LIST_ALL: &str = include_str!("../fixtures/agentrq-task-listall.json");
const ONGOING: &str = include_str!("../fixtures/agentrq-issue-search-ongoing.json");
const BLOCKED: &str = include_str!("../fixtures/agentrq-issue-search-blocked.json");
const PULLS: &str = include_str!("../fixtures/github-list-pull-requests.json");
const RUNS: &str = include_str!("../fixtures/github-actions-list-workflow-runs.json");
const SENTRY: &str = include_str!("../fixtures/sentry-search-issues.json");
const DIGEST: &str = include_str!("../fixtures/anthropic-digest.json");
const PANO: &str = include_str!("../fixtures/agentrq-pano-save.json");
const TASK: &str = include_str!("../fixtures/agentrq-task-create.json");
const DISCORD: &str = include_str!("../fixtures/discord-send-message.json");
const GMAIL: &str = include_str!("../fixtures/google-gmail-send-email.json");
const EXAMPLE_MORNING: &str = include_str!("../examples/morning.json");
const EXAMPLE_WEEK: &str = include_str!("../examples/last-week.json");

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn settings() -> Value {
    json!({
        "agentrq": {"workspaceId": "<AgentRQ workspace id>", "projectId": "<AgentRQ project id>"},
        "repos": {"octocat/Hello-World": {}},
        "sentry": {"organizationSlug": "example-org"},
        "digest": {"timeZone": "Europe/Istanbul"},
        "notify": {
            "discord": {"channelId": "<Discord channel id>"},
            "email": {"to": ["<email address>"]}
        }
    })
}

/// Connectors that answer with the fixtures; `fail` names tools that fail
/// once; `time` is what `time now` answers.
struct Fake {
    calls: Vec<(String, String, Value)>,
    fail: Vec<&'static str>,
    time: Value,
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            calls: Vec::new(),
            fail: Vec::new(),
            time: parse(TIME),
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
            "now" => self.time.clone(),
            "task.changes" => parse(CHANGES),
            "task.listAll" => parse(LIST_ALL),
            "issue.search" if input["payload"]["blocked"] == true => parse(BLOCKED),
            "issue.search" => parse(ONGOING),
            "list_pull_requests" => parse(PULLS),
            "actions_list" => parse(RUNS),
            "search_issues" => parse(SENTRY),
            "createMessage" => parse(DIGEST),
            "pano.save" => parse(PANO),
            "task.create" => parse(TASK),
            "sendMessage" => parse(DISCORD),
            _ => parse(GMAIL),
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
fn a_monday_digest_reads_the_weekend() {
    let mut fake = Fake::default();
    let ran = fake.run(&parse(EXAMPLE_MORNING), &settings());
    let out = last(&ran);
    assert_eq!(
        out["summary"],
        "Digest 2026-12-21: 5 things need you, 2 task changes, 2 open pull requests, 1 new errors; saved to Pano; your task created; posted to Discord; emailed"
    );
    assert_eq!(
        fake.tools(),
        [
            "now",
            "task.changes",
            "task.listAll",
            "issue.search",
            "issue.search",
            "list_pull_requests",
            "actions_list",
            "search_issues",
            "createMessage",
            "pano.save",
            "task.create",
            "sendMessage",
            "sendEmail"
        ]
    );
    assert_eq!(fake.input_of("now")["timeZone"], "Europe/Istanbul");
    assert_eq!(
        fake.input_of("task.changes")["payload"]["since"],
        "2026-12-18T06:00:00Z"
    );
    assert_eq!(
        fake.input_of("task.listAll")["payload"]["awaitingReply"],
        true
    );
    assert_eq!(
        fake.input_of("issue.search")["payload"],
        json!({"status": "ongoing", "projectId": "<AgentRQ project id>"})
    );
    assert_eq!(fake.input_of("search_issues")["period"], "7d");
    let prompt = fake.input_of("createMessage")["prompt"].as_str().unwrap();
    assert!(prompt.starts_with("Digest for 2026-12-21. What happened:\n"));
    assert!(prompt.contains("\"workflow\": \"CI\""));
    assert!(!prompt.contains("assigneeEmail"));
    let pano = &fake.input_of("pano.save")["payload"];
    assert_eq!(pano["title"], "Dev digest 2026-12-21");
    assert_eq!(pano["ttlDays"], 14);
    let markdown = pano["markdown"].as_str().unwrap();
    assert!(markdown.starts_with(
        "# Dev digest 2026-12-21\n\n**5 things need you.** Invites shipped; the login fix waits on you, and CI on main is red.\n\n## Needs you"
    ));
    assert!(markdown.ends_with(
        "<sub>Since 2026-12-18T06:00:00Z: 2 task changes, 2 ongoing issues, 2 open pull requests, 1 new errors.</sub>"
    ));
    let task = &fake.input_of("task.create")["payload"];
    assert_eq!(task["assignee"], "human");
    assert_eq!(task["title"], "5 things need you");
    let body = task["body"].as_str().unwrap();
    assert!(body.contains("\n- Task **Fix the login redirect loop** waits on your answer."));
    assert!(body.contains("\n- Issue ENG-50 Billing seats per team is blocked."));
    assert!(body.contains("\n- CI on `main` of octocat/Hello-World: failure (https://github.com/octocat/Hello-World/actions/runs/9876543301)"));
    assert!(body.contains("\n- CI on `seats` of octocat/Hello-World: timed_out"));
    assert!(body.contains("The digest: [2026-12-21](/pano/0pAnOdIg001)"));
    assert!(body.ends_with("[sent by mesher workflow daily-dev-digest]"));
    assert!(
        fake.input_of("sendMessage")["content"]
            .as_str()
            .unwrap()
            .starts_with("**Dev digest 2026-12-21**: 5 things need you. Invites shipped")
    );
    let email = fake.input_of("sendEmail");
    assert_eq!(email["to"], json!(["<email address>"]));
    assert_eq!(email["subject"], "Dev digest 2026-12-21: 5 things need you");
    assert_eq!(out["done"]["needsYou"], 5);
}

#[test]
fn a_bare_digest_on_another_day() {
    let mut fake = Fake {
        time: json!({"unix": 1_797_584_400, "date": "2026-12-18", "weekday": "Friday"}),
        ..Fake::default()
    };
    let ran = fake.run(&parse(EXAMPLE_MORNING), &json!({}));
    assert_eq!(
        fake.tools(),
        [
            "now",
            "task.changes",
            "task.listAll",
            "issue.search",
            "issue.search",
            "createMessage",
            "pano.save"
        ]
    );
    assert_eq!(fake.input_of("now")["timeZone"], "UTC");
    assert_eq!(
        fake.input_of("task.changes")["payload"]["since"],
        "2026-12-17T09:00:00Z"
    );
    assert_eq!(
        fake.input_of("issue.search")["payload"],
        json!({"status": "ongoing"})
    );
    assert_eq!(
        last(&ran)["summary"],
        "Digest 2026-12-18: 3 things need you, 2 task changes, 0 open pull requests, 0 new errors; saved to Pano"
    );
    // The look-back of the input, and of the settings; Sentry's period follows it.
    let mut fake = Fake::default();
    fake.run(&parse(EXAMPLE_WEEK), &settings());
    assert_eq!(
        fake.input_of("task.changes")["payload"]["since"],
        "2026-12-14T06:00:00Z"
    );
    let mut fake = Fake::default();
    let mut s = settings();
    s["digest"]["lookbackHours"] = json!(12);
    fake.run(&parse(EXAMPLE_MORNING), &s);
    assert_eq!(fake.input_of("search_issues")["period"], "24h");
}

#[test]
fn nothing_needs_you_means_no_task() {
    let mut fake = Fake::default();
    let s = json!({"agentrq": {"workspaceId": "<w>"}});
    let ran = testing::simulate(
        STEPS,
        "start",
        &parse(EXAMPLE_MORNING),
        &s,
        &mut |c, t, i| match Fake::name(t, i).as_str() {
            "task.listAll" | "issue.search" => Ok(json!({"tasks": [], "issues": []})),
            _ => fake.answer(c, t, i),
        },
        &mut |_| None,
    );
    assert!(
        last(&ran)["summary"]
            .as_str()
            .unwrap()
            .starts_with("Digest 2026-12-21: 0 things need you")
    );
    assert!(!fake.tools().contains(&"task.create".to_owned()));
    let mut fake = Fake::default();
    let s = json!({"agentrq": {"workspaceId": "<w>"}, "digest": {"humanTask": false}});
    fake.run(&parse(EXAMPLE_MORNING), &s);
    assert!(!fake.tools().contains(&"task.create".to_owned()));
    let one = State {
        failing: vec![digest::Failing::default()],
        ..State::default()
    };
    assert_eq!(one.needs_you_line(), "1 thing needs you");
}

#[test]
fn failed_reads_and_actions_are_noted() {
    let mut fake = Fake {
        fail: vec![
            "task.changes",
            "list_pull_requests",
            "pano.save",
            "sendEmail",
        ],
        ..Fake::default()
    };
    let mut s = settings();
    s["repos"]["odd"] = json!({});
    let ran = fake.run(&parse(EXAMPLE_MORNING), &s);
    let out = last(&ran);
    assert_eq!(
        out["done"]["failed"],
        json!([
            "the task changes: task.changes failed",
            "the open pull requests of octocat/Hello-World: list_pull_requests failed",
            "the open pull requests of odd: not owner/name",
            "the CI runs of odd: not owner/name",
            "Saving the digest to Pano: pano.save failed",
            "Emailing the digest: sendEmail failed"
        ])
    );
    assert!(
        out["summary"]
            .as_str()
            .unwrap()
            .ends_with("; your task created; posted to Discord; 6 steps failed")
    );
    let prompt = fake.input_of("createMessage")["prompt"].as_str().unwrap();
    assert!(prompt.contains("the CI runs of odd: not owner/name"));
    let body = fake.input_of("task.create")["payload"]["body"]
        .as_str()
        .unwrap();
    assert!(!body.contains("The digest:"));
    let markdown = fake.input_of("sendEmail")["body"].as_str().unwrap();
    assert!(markdown.contains(" Could not read the task changes: task.changes failed;"));
}

#[test]
fn bad_settings_stop_a_step() {
    let mut fake = Fake::default();
    let mut status = |s: Value| {
        let ran = fake.run(&parse(EXAMPLE_MORNING), &s);
        last(&ran)["status"].clone()
    };
    for s in [
        json!({"digest": {"timeZone": 1}}),
        json!({"digest": {"lookbackHours": "x"}}),
        json!({"repos": []}),
        json!({"sentry": {"organizationSlug": 1}}),
        json!({"agentrq": {"projectId": 1}}),
        json!({"limits": {"maxBytes": "x"}}),
        json!({"llm": {"provider": "x"}}),
        json!({"digest": {"ttlDays": "x"}}),
        json!({"digest": {"humanTask": "x"}}),
        json!({"agentrq": {"workspaceId": 1}}),
        json!({"notify": {"discord": {"channelId": 1}}}),
        json!({"notify": {"email": {"to": "x"}}}),
    ] {
        assert_eq!(status(s), "err");
    }
}

#[test]
fn bad_answers_stop_a_step() {
    let later = |f: StepFn, settings: Value, result: Value, state: Value| {
        testing::run(f, testing::later("x", json!({}), settings, result, state))
    };
    let error = json!({"isError": true});
    assert_eq!(
        later(clock_read, json!({}), json!({}), Value::Null)["status"],
        "err"
    );
    assert_eq!(
        later(gathered, json!({}), parse(CHANGES), json!(1))["status"],
        "err"
    );
    let state = State {
        plan: vec![Gather::Changes, Gather::Errors],
        ..State::default()
    };
    assert_eq!(
        later(gathered, json!({}), error.clone(), json!(state))["status"],
        "err"
    );
    // Sentry in the plan with no organization set.
    assert_eq!(
        later(gathered, json!({}), parse(CHANGES), json!(state))["status"],
        "err"
    );
    // An answer past the plan is dropped; a failure past it has no label.
    let past = State {
        gathering: 5,
        ..State::default()
    };
    let out = later(gathered, json!({}), parse(CHANGES), json!(past));
    assert_eq!(out["calls"][0]["tool"], "createMessage");
    let out = testing::run(
        gather_failed,
        testing::failed("x", json!({}), json!({}), "boom", json!(past)),
    );
    assert_eq!(out["state"]["failed"][0], ": boom");
    assert_eq!(
        testing::run(
            gather_failed,
            testing::failed("x", json!({}), json!({}), "boom", json!(1))
        )["status"],
        "err"
    );
    let state = json!(State::default());
    assert_eq!(
        later(written, json!({}), parse(DIGEST), json!(1))["status"],
        "err"
    );
    assert_eq!(
        later(written, json!({}), json!({"text": "no"}), state.clone())["status"],
        "err"
    );
    let out = later(
        written,
        json!({}),
        json!({"json": {"markdown": 1}}),
        state.clone(),
    );
    assert_eq!(out["summary"], "The model's digest did not fit");
    assert_eq!(later(act, json!({}), json!({}), json!(1))["status"], "err");
    assert_eq!(
        later(act, json!({}), error.clone(), state.clone())["status"],
        "err"
    );
    let task = json!({"cursor": 1});
    assert_eq!(later(act, json!({}), error, task.clone())["status"], "err");
    let out = later(act, json!({}), json!("Created."), task);
    assert_eq!(out["done"]["taskId"], "");
    let out = later(act, json!({}), json!("Saved."), state.clone());
    assert_eq!(out["done"]["docId"], "");
    assert_eq!(
        later(act_failed, json!({}), json!({}), json!(1))["status"],
        "err"
    );
    let out = later(act_failed, json!({}), Value::Null, state);
    assert_eq!(out["done"]["failed"][0], "Saving the digest to Pano: ");
}

#[test]
fn finds_failing_workflows() {
    let runs = [
        json!({"name": "CI", "head_branch": "main", "conclusion": "success"}),
        json!({"name": "CI", "head_branch": "main", "conclusion": "failure"}),
        json!({"name": "Lint", "head_branch": "main", "conclusion": "startup_failure", "html_url": "u"}),
        json!({}),
    ];
    let found = digest::failing("a/b", &runs);
    assert_eq!(found.len(), 1);
    assert_eq!(
        (found[0].workflow.as_str(), found[0].url.as_str()),
        ("Lint", "u")
    );
    let state = State {
        digest: Digest::default(),
        ..State::default()
    };
    assert!(state.task_body().starts_with("0 things need you."));
    assert_eq!(Action::Discord.label(), "Posting to Discord");
    assert_eq!(Gather::Awaiting.label(), "the tasks awaiting a reply");
}

#[test]
fn routes_through_the_component() {
    let request = ToolRequest {
        tool: "start".into(),
        body: json!({"run": {"id": "r", "input": {}, "settings": {"digest": {"timeZone": 1}}}, "step": "start", "result": {}, "state": null}).to_string(),
        ..ToolRequest::default()
    };
    let response = DailyDevDigest::call_tool(request).unwrap();
    let out: Value = serde_json::from_str(&response.structured.unwrap()).unwrap();
    assert_eq!(out["status"], "err");
    assert!(MANIFEST.contains("\"name\": \"daily-dev-digest\""));
    assert_eq!(parse(EXAMPLE_MORNING), json!({}));
    assert_eq!(parse(EXAMPLE_WEEK)["lookbackHours"], 168);
}
