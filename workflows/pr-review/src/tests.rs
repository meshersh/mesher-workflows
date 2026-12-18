// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use mesher_workflow_kit::testing::{self, Ran};
use review::Finding;
use serde_json::Value;

const OPENED: &str = include_str!("../fixtures/github-pull-request-opened.json");
const REQUESTED: &str = include_str!("../fixtures/github-pull-request-review-requested.json");
const DIFF: &str = include_str!("../fixtures/github-pull-request-diff.json");
const ANTHROPIC: &str = include_str!("../fixtures/anthropic-review.json");
const OPENAI: &str = include_str!("../fixtures/openai-review.json");
const SUPPORTED: &str = include_str!("../fixtures/typesafe-jev-check-supported.json");
const UNSUPPORTED: &str = include_str!("../fixtures/typesafe-jev-check-unsupported.json");
const REVIEW: &str = include_str!("../fixtures/github-pull-request-review-write.json");
const FOLLOW_UP: &str = include_str!("../fixtures/agentrq-task-followup.json");
const EXAMPLE_OPENED: &str = include_str!("../examples/pr-opened.json");
const EXAMPLE_REQUESTED: &str = include_str!("../examples/pr-review-requested.json");

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn settings() -> Value {
    json!({
        "repos": {"octocat/Hello-World": {"workspaceId": "<AgentRQ workspace id>"}},
        "review": {"providers": ["anthropic", "openai"]}
    })
}

/// Connectors that answer with the fixtures; `fail` names tools that fail
/// once. The checker finds no support for a finding on a file the diff
/// does not touch.
#[derive(Default)]
struct Fake {
    calls: Vec<(String, String, Value)>,
    fail: Vec<&'static str>,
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
        let file = input["state"]["finding"]["file"]
            .as_str()
            .unwrap_or_default();
        Ok(parse(match what.as_str() {
            "pull_request_read.get_diff" => DIFF,
            "createMessage" => ANTHROPIC,
            "createResponse" => OPENAI,
            "check" if file == "src/billing.rs" => UNSUPPORTED,
            "check" => SUPPORTED,
            "pull_request_review_write.create" => REVIEW,
            _ => FOLLOW_UP,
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
fn two_reviewers_one_review() {
    let mut fake = Fake::default();
    let ran = fake.run(&parse(EXAMPLE_OPENED), &settings());
    let out = last(&ran);
    assert_eq!(
        out["summary"],
        "Reviewed octocat/Hello-World#1347 with anthropic and openai: 3 findings (1 blocking), 1 unsupported and 1 duplicates dropped; review posted; blocking findings sent to task 0kGogHmaqvZ"
    );
    assert_eq!(
        fake.tools(),
        [
            "pull_request_read.get_diff",
            "createMessage",
            "createResponse",
            "check",
            "check",
            "check",
            "check",
            "pull_request_review_write.create",
            "task.followUp"
        ]
    );
    let diff = fake.input_of("pull_request_read.get_diff");
    assert_eq!(
        (&diff["owner"], &diff["pullNumber"]),
        (&json!("octocat"), &json!(1347))
    );
    let prompt = fake.input_of("createMessage")["prompt"].as_str().unwrap();
    assert!(
        prompt
            .contains("Pull request: octocat/Hello-World#1347 \"Add team invites (0kGogHmaqvZ)\"")
    );
    assert!(prompt.contains("+    db.add_member(&team, &invite.email)?;"));
    let check = fake.input_of("check");
    assert_eq!(check["state"]["finding"]["line"], 44);
    assert!(
        check["state"]["diff"]
            .as_str()
            .unwrap()
            .starts_with("diff --git a/src/invites.rs")
    );
    assert!(!check["state"]["diff"].as_str().unwrap().contains("README"));
    let review = fake.input_of("pull_request_review_write.create");
    assert_eq!(review["event"], "COMMENT");
    let body = review["body"].as_str().unwrap();
    assert!(
        body.starts_with("**Automated review** by anthropic and openai: 3 findings (1 blocking).")
    );
    assert!(body.contains("- **blocking** `src/invites.rs:44`: Expired invites are marked used before the expiry check"));
    assert!(!body.contains("billing"));
    assert!(body.ends_with("by typesafe-jev; 1 not supported by the diff, left out</sub>"));
    let follow_up = &fake.input_of("task.followUp")["payload"];
    assert_eq!(follow_up["taskId"], "0kGogHmaqvZ");
    let text = follow_up["text"].as_str().unwrap();
    assert!(text.starts_with(
        "**Review of https://github.com/octocat/Hello-World/pull/1347**: 1 blocking finding to fix"
    ));
    assert!(!text.contains("unwrap"));
    assert!(text.ends_with("[sent by mesher workflow pr-review]"));
    let findings = &out["done"]["findings"];
    assert_eq!(findings[0]["providers"], json!(["anthropic", "openai"]));
    assert_eq!(findings[2]["severity"], "nit");
}

#[test]
fn one_reviewer_can_request_changes() {
    let mut fake = Fake::default();
    let s = json!({
        "repos": {"octocat/Hello-World": {}},
        "llm": {"provider": "openai", "model": "gpt-5.5"},
        "review": {"requestChanges": true}
    });
    let ran = fake.run(&parse(EXAMPLE_REQUESTED), &s);
    assert_eq!(
        last(&ran)["summary"],
        "Reviewed octocat/Hello-World#1347 with openai: 2 findings (1 blocking); review posted"
    );
    assert_eq!(fake.input_of("createResponse")["model"], "gpt-5.5");
    let review = fake.input_of("pull_request_review_write.create");
    assert_eq!(review["event"], "REQUEST_CHANGES");
    assert!(
        review["body"]
            .as_str()
            .unwrap()
            .contains("2 findings (1 blocking).")
    );
}

#[test]
fn a_clean_review_is_a_comment_and_no_follow_up() {
    let mut fake = Fake::default();
    let s = json!({"repos": {"octocat/Hello-World": {"workspaceId": "<w>"}}, "review": {"requestChanges": true}});
    let ran = testing::simulate(
        STEPS,
        "start",
        &parse(EXAMPLE_OPENED),
        &s,
        &mut |c, t, i| {
            if t == "createMessage" {
                fake.calls.push((c.into(), t.into(), i.clone()));
                return Ok(json!({"json": {"summary": "", "findings": []}}));
            }
            fake.answer(c, t, i)
        },
        &mut |_| None,
    );
    assert_eq!(
        last(&ran)["summary"],
        "Reviewed octocat/Hello-World#1347 with anthropic: 0 findings (0 blocking); review posted"
    );
    let review = fake.input_of("pull_request_review_write.create");
    assert_eq!(review["event"], "COMMENT");
    assert!(
        review["body"]
            .as_str()
            .unwrap()
            .starts_with("**Automated review** by anthropic: 0 findings (0 blocking).")
    );
}

#[test]
fn reviewers_and_checks_that_fail() {
    // One reviewer fails: the other's findings go on.
    let mut fake = Fake {
        fail: vec!["createResponse", "check"],
        ..Fake::default()
    };
    let ran = fake.run(&parse(EXAMPLE_OPENED), &settings());
    let out = last(&ran);
    assert_eq!(
        out["summary"],
        "Reviewed octocat/Hello-World#1347 with anthropic: 2 findings (1 blocking), 1 unsupported and 0 duplicates dropped; review posted; blocking findings sent to task 0kGogHmaqvZ; 1 not checked; 1 steps failed"
    );
    assert_eq!(
        out["done"]["failed"][0],
        "Review by openai: createResponse failed"
    );
    // Both fail: there is nothing to post.
    let mut fake = Fake {
        fail: vec!["createResponse", "createMessage"],
        ..Fake::default()
    };
    let ran = fake.run(&parse(EXAMPLE_OPENED), &settings());
    let out = last(&ran);
    assert_eq!(out["status"], "err");
    assert_eq!(
        out["summary"],
        "Stopped: no reviewer answered for octocat/Hello-World#1347"
    );
    // The review fails: the follow-up still goes.
    let mut fake = Fake {
        fail: vec!["pull_request_review_write.create"],
        ..Fake::default()
    };
    let ran = fake.run(&parse(EXAMPLE_OPENED), &settings());
    let out = last(&ran);
    assert_eq!(
        out["done"]["failed"][0],
        "Posting the review: pull_request_review_write.create failed"
    );
    assert_eq!(out["done"]["followedUp"], true);
    assert!(
        out["summary"]
            .as_str()
            .unwrap()
            .contains("; no review posted;")
    );
}

#[test]
fn cuts_a_long_diff() {
    let mut fake = Fake::default();
    let mut s = settings();
    s["limits"] = json!({"maxBytes": 300});
    let ran = fake.run(&parse(EXAMPLE_OPENED), &s);
    assert!(
        last(&ran)["summary"]
            .as_str()
            .unwrap()
            .ends_with("; diff cut to /limits/maxBytes")
    );
    assert!(
        fake.input_of("createMessage")["prompt"]
            .as_str()
            .unwrap()
            .contains("Diff, cut:")
    );
    assert!(
        fake.input_of("pull_request_review_write.create")["body"]
            .as_str()
            .unwrap()
            .ends_with("; the diff was cut to /limits/maxBytes</sub>")
    );
}

#[test]
fn picks_each_reviewer_s_model() {
    let s = json!({
        "llm": {"provider": "anthropic", "model": "claude-sonnet-5-5"},
        "review": {"models": {"openai": "gpt-5.5"}}
    });
    let s = Settings::new(&s);
    assert_eq!(model_for(&s, "openai").unwrap().as_deref(), Some("gpt-5.5"));
    assert_eq!(
        model_for(&s, "anthropic").unwrap().as_deref(),
        Some("claude-sonnet-5-5")
    );
    assert_eq!(model_for(&s, "google-vertex").unwrap(), None);
    let bad = json!({"review": {"models": {"openai": 1}}});
    assert!(model_for(&Settings::new(&bad), "openai").is_err());
    let bad = json!({"llm": {"provider": 1}});
    assert!(model_for(&Settings::new(&bad), "openai").is_err());
}

#[test]
fn checks_the_providers() {
    let names = |v: Value| providers(&Settings::new(&v)).map_err(|e| e.message().to_owned());
    assert_eq!(names(json!({})).unwrap(), ["anthropic"]);
    assert_eq!(
        names(json!({"review": {"providers": ["openai", "openai"]}})).unwrap(),
        ["openai"]
    );
    assert_eq!(
        names(json!({"review": {"providers": ["mistral"]}})).unwrap_err(),
        "setting /review/providers: \"mistral\" is not one of anthropic, openai, google-vertex-key, google-vertex"
    );
    assert_eq!(
        names(json!({"review": {"providers": []}})).unwrap_err(),
        "setting /review/providers: name one or two providers"
    );
    assert!(
        names(json!({"review": {"providers": ["anthropic", "openai", "google-vertex"]}})).is_err()
    );
    assert!(names(json!({"review": {"providers": "anthropic"}})).is_err());
    assert!(names(json!({"llm": {"provider": 1}})).is_err());
}

#[test]
fn skips_and_refuses() {
    let opened = parse(EXAMPLE_OPENED);
    let start_with = |input: Value, s: Value| testing::run(start, testing::step("start", input, s));
    let out = start_with(opened.clone(), json!({"repos": {}}));
    assert_eq!(
        out["summary"],
        "Skipped: octocat/Hello-World is not in /repos"
    );
    let mut draft = opened.clone();
    draft["payload"]["pull_request"]["draft"] = json!(true);
    let out = start_with(draft.clone(), settings());
    assert_eq!(
        out["summary"],
        "Skipped: octocat/Hello-World#1347 is a draft"
    );
    let mut s = settings();
    s["review"]["skipDrafts"] = json!(false);
    assert_eq!(
        start_with(draft, s)["calls"][0]["input"]["method"],
        "get_diff"
    );
    let out = start_with(json!({"event": "push", "payload": {}}), settings());
    assert_eq!(
        out["summary"],
        "Stopped: \"push\" is not an event this workflow reads"
    );
    let out = start_with(json!({"event": "pr.opened", "payload": {}}), settings());
    assert_eq!(out["summary"], "Stopped: the event names no pull request");
    let mut odd = opened.clone();
    odd["payload"]["repository"]["full_name"] = json!("odd");
    let out = start_with(odd, json!({"repos": {"odd": {}}}));
    assert_eq!(out["summary"], "Stopped: the event names no repository");
    let out = testing::run(
        diff,
        testing::later(
            "diff",
            opened.clone(),
            settings(),
            json!("  \n"),
            json!(State::default()),
        ),
    );
    assert_eq!(out["summary"], "Skipped: #0 has an empty diff");
}

#[test]
#[allow(clippy::too_many_lines)] // one table of bad settings and answers, step by step
fn bad_settings_or_answers_stop_a_step() {
    let opened = parse(EXAMPLE_OPENED);
    let start_with =
        |s: Value| testing::run(start, testing::step("start", opened.clone(), s))["status"].clone();
    let repo = |v: Value| json!({"repos": {"octocat/Hello-World": v}});
    assert_eq!(start_with(repo(json!({"workspaceId": 1}))), "err");
    let mut s = settings();
    s["review"]["skipDrafts"] = json!("x");
    assert_eq!(start_with(s), "err");
    let mut s = settings();
    s["review"]["providers"] = json!(["x"]);
    assert_eq!(start_with(s), "err");

    let state = State {
        providers: vec!["anthropic".into()],
        ..State::default()
    };
    let later = |f: StepFn, settings: Value, result: Value, state: Value| {
        testing::run(f, testing::later("x", json!({}), settings, result, state))
    };
    let failed = |f: StepFn, state: Value| {
        testing::run(
            f,
            testing::failed("x", json!({}), settings(), "boom", state),
        )
    };
    assert_eq!(
        later(diff, settings(), parse(DIFF), json!(1))["status"],
        "err"
    );
    assert_eq!(
        later(diff, settings(), json!({"isError": true}), json!(state))["status"],
        "err"
    );
    let s = json!({"limits": {"maxBytes": "x"}});
    assert_eq!(later(diff, s, parse(DIFF), json!(state))["status"], "err");
    let s = json!({"review": {"models": {"anthropic": 1}}});
    assert_eq!(later(diff, s, parse(DIFF), json!(state))["status"], "err");
    // A reviewer the state names that is no provider.
    let odd = State {
        providers: vec!["mistral".into()],
        ..State::default()
    };
    assert_eq!(
        later(diff, settings(), parse(DIFF), json!(odd))["status"],
        "err"
    );

    assert_eq!(
        later(reviewed, settings(), parse(ANTHROPIC), json!(1))["status"],
        "err"
    );
    assert_eq!(
        later(reviewed, settings(), json!({"text": "no"}), json!(state))["status"],
        "err"
    );
    let out = later(
        reviewed,
        settings(),
        json!({"json": {"findings": "x"}}),
        json!(state),
    );
    assert_eq!(out["summary"], "The model's review did not fit");
    let s = json!({"review": {"maxFindings": "x"}});
    assert_eq!(
        later(reviewed, s, parse(ANTHROPIC), json!(state))["status"],
        "err"
    );
    let s = json!({"decide": {"provider": "x"}});
    assert_eq!(
        later(reviewed, s, parse(ANTHROPIC), json!(state))["status"],
        "err"
    );
    // An unknown severity counts as minor; an answer past the reviewers has no name.
    let odd = json!({"json": {"summary": "s", "findings": [{"file": "a", "severity": "huge"}]}});
    let out = later(
        reviewed,
        json!({"review": {"maxFindings": 1}}),
        odd.clone(),
        json!(state),
    );
    assert_eq!(out["state"]["findings"][0]["severity"], "minor");
    let past = State {
        reviewer: 5,
        ..State::default()
    };
    let out = later(reviewed, settings(), odd, json!(past));
    assert_eq!(out["state"]["answered"], json!([""]));

    assert_eq!(failed(review_failed, json!(1))["status"], "err");
    let answered = State {
        reviewer: 5,
        answered: vec!["x".into()],
        ..State::default()
    };
    let out = failed(review_failed, json!(answered));
    assert_eq!(out["done"]["failed"][0], "Review by : boom");
    assert_eq!(
        later(checked, settings(), parse(SUPPORTED), json!(1))["status"],
        "err"
    );
    assert_eq!(
        later(checked, settings(), json!({}), json!(state))["status"],
        "err"
    );
    let s = json!({"review": {"minSupport": "x"}});
    assert_eq!(
        later(checked, s, parse(SUPPORTED), json!(state))["status"],
        "err"
    );
    assert_eq!(failed(check_failed, json!(1))["status"], "err");
    assert_eq!(later(act, settings(), json!({}), json!(1))["status"], "err");
    assert_eq!(failed(act_failed, json!(1))["status"], "err");
    let s = json!({"decide": {"provider": 1}});
    assert_eq!(later(act, s, json!({}), json!(state))["status"], "err");
    let s = json!({"review": {"requestChanges": "x"}});
    assert_eq!(later(act, s, json!({}), json!(state))["status"], "err");
    let out = testing::run(
        act_failed,
        testing::later("x", json!({}), settings(), Value::Null, json!(state)),
    );
    assert_eq!(out["done"]["failed"][0], "Posting the review: ");
}

#[test]
fn merges_findings_and_reads_a_file_s_diff() {
    let finding = |file: &str, line: u64, severity: &str, title: &str| Finding {
        file: file.into(),
        line,
        severity: severity.into(),
        title: title.into(),
        providers: vec![format!("{file}{line}")],
        ..Finding::default()
    };
    let (kept, duplicates) = review::dedupe(
        vec![
            finding("a", 10, "minor", "x"),
            finding("a", 40, "nit", "Same"),
            finding("a", 12, "blocking", "y"),
            finding("a", 90, "major", "same "),
            finding("a", 10, "nit", "x"),
            finding("b", 10, "major", "x"),
        ],
        3,
    );
    assert_eq!(duplicates, 3);
    assert_eq!(kept.len(), 3);
    assert_eq!((kept[0].line, kept[0].severity.as_str()), (10, "blocking"));
    assert_eq!(kept[0].providers, ["a10", "a12"]);
    assert_eq!((kept[1].line, kept[1].severity.as_str()), (40, "major"));
    assert_eq!(kept[2].file, "b");
    assert_eq!(finding("a", 0, "nit", "t").place(), "a");
    assert_eq!(review::rank("odd"), 2);
    let diff = "diff --git a/x b/x\n+1\ndiff --git a/y b/y\n+2\n";
    assert_eq!(review::file_diff(diff, "x"), "diff --git a/x b/x\n+1\n");
    assert_eq!(review::file_diff(diff, "y"), "diff --git a/y b/y\n+2\n");
    assert_eq!(review::file_diff(diff, "z"), diff);
    assert_eq!(Action::FollowUp.label(), "Following up on the agent's task");
    let one = State {
        kept: vec![finding("a", 1, "nit", "t")],
        ..State::default()
    };
    assert!(
        one.review_body("w", "d")
            .contains(": 1 finding (0 blocking).")
    );
    let two = State {
        kept: vec![
            finding("a", 1, "blocking", "t"),
            finding("b", 1, "blocking", "u"),
        ],
        ..State::default()
    };
    assert!(two.follow_up().contains(": 2 blocking findings to fix"));
}

#[test]
fn routes_through_the_component() {
    let request = ToolRequest {
        tool: "start".into(),
        body: json!({"run": {"id": "r", "input": {"event": "push"}, "settings": {}}, "step": "start", "result": {}, "state": null}).to_string(),
        ..ToolRequest::default()
    };
    let response = PrReview::call_tool(request).unwrap();
    let out: Value = serde_json::from_str(&response.structured.unwrap()).unwrap();
    assert_eq!(out["status"], "err");
    assert!(MANIFEST.contains("\"name\": \"pr-review\""));
    assert_eq!(parse(EXAMPLE_OPENED)["payload"], parse(OPENED));
    assert_eq!(parse(EXAMPLE_REQUESTED)["payload"], parse(REQUESTED));
}

/// Try it, after an import with the package's settings example: every
/// example gets past the settings and on to its first call.
#[test]
fn every_example_runs_with_the_settings_example() {
    let package: Value = serde_json::from_str(include_str!("../workflow.json")).unwrap();
    for example in [EXAMPLE_OPENED, EXAMPLE_REQUESTED] {
        let input: Value = serde_json::from_str(example).unwrap();
        let step = testing::step("start", input, package["settingsExample"].clone());
        let out = testing::run(start, step);
        assert!(!out["calls"][0].is_null());
    }
}
