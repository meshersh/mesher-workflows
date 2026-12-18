// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use mesher_workflow_kit::testing::{self, Ran};
use serde_json::Value;

const OPENED: &str = include_str!("../fixtures/github-issues-opened.json");
const REOPENED: &str = include_str!("../fixtures/github-issues-reopened.json");
const CLASSIFY: &str = include_str!("../fixtures/typesafe-jev-classify.json");
const SCORE: &str = include_str!("../fixtures/typesafe-jev-score.json");
const SEARCH: &str = include_str!("../fixtures/agentrq-issue-search.json");
const DRAFT: &str = include_str!("../fixtures/anthropic-triage.json");
const CREATE: &str = include_str!("../fixtures/agentrq-issue-create.json");
const WORK_ON: &str = include_str!("../fixtures/agentrq-issue-workon.json");
const COMMENT: &str = include_str!("../fixtures/github-add-issue-comment.json");
const EXAMPLE_OPENED: &str = include_str!("../examples/issue-opened.json");
const EXAMPLE_REOPENED: &str = include_str!("../examples/issue-reopened.json");

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn settings() -> Value {
    json!({
        "repos": {"octocat/Hello-World": {
            "projectId": "<AgentRQ project id>",
            "workspaceId": "<AgentRQ workspace id>"
        }},
    })
}

/// Connectors that answer with the fixtures; `fail` names tools that fail
/// once, `draft` replaces the model's answer.
struct Fake {
    calls: Vec<(String, String, Value)>,
    fail: Vec<&'static str>,
    draft: Value,
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            calls: Vec::new(),
            fail: Vec::new(),
            draft: parse(DRAFT),
        }
    }
}

impl Fake {
    fn answer(&mut self, connector: &str, tool: &str, input: &Value) -> Result<Value, String> {
        self.calls
            .push((connector.to_owned(), tool.to_owned(), input.clone()));
        let what = match input["action"].as_str() {
            Some(action) => format!("{tool}.{action}"),
            None => tool.to_owned(),
        };
        if let Some(at) = self.fail.iter().position(|f| *f == what) {
            self.fail.remove(at);
            return Err(format!("{what} failed"));
        }
        Ok(match what.as_str() {
            "classify" => parse(CLASSIFY),
            "score" => parse(SCORE),
            "issue.search" => parse(SEARCH),
            "createMessage" | "createResponse" => self.draft.clone(),
            "issue.create" => parse(CREATE),
            "issue.workOn" => parse(WORK_ON),
            _ => parse(COMMENT),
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

    fn input_of(&self, tool: &str) -> &Value {
        &self.calls.iter().find(|(_, t, _)| t == tool).unwrap().2
    }

    fn tools(&self) -> Vec<String> {
        self.calls
            .iter()
            .map(|(_, t, i)| match i["action"].as_str() {
                Some(action) => format!("{t}.{action}"),
                None => t.clone(),
            })
            .collect()
    }
}

fn last(ran: &[Ran]) -> &Value {
    &ran.last().unwrap().answer
}

#[test]
fn triages_files_dispatches_comments_and_labels() {
    let mut fake = Fake::default();
    let ran = fake.run(&parse(EXAMPLE_OPENED), &settings());
    let out = last(&ran);
    assert_eq!(
        out["summary"],
        "Filed ENG-42 for octocat/Hello-World#1347 (bug, high); dispatched to an agent"
    );
    assert_eq!(out["done"]["filed"], "ENG-42");
    assert_eq!(
        fake.tools(),
        [
            "classify",
            "score",
            "issue.search",
            "createMessage",
            "issue.create",
            "issue.workOn",
            "add_issue_comment",
            "issue_write"
        ]
    );
    // The decisions read the title, the body and the labels.
    let classify = fake.input_of("classify");
    assert_eq!(classify["state"]["labels"], json!(["needs-triage"]));
    assert_eq!(classify["options"]["bug"], KINDS[0].1);
    // The model sees the open candidate only.
    let prompt = fake.input_of("createMessage")["prompt"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(prompt.contains("- ENG-17: Session expiry redirects to login twice (ongoing)"));
    assert!(!prompt.contains("ENG-3"));
    // The AgentRQ issue.
    let create = &fake.calls[4].2["payload"];
    assert_eq!(create["projectId"], "<AgentRQ project id>");
    assert_eq!(create["priority"], "high");
    assert_eq!(
        create["title"],
        "Fix the login redirect loop after session expiry"
    );
    let description = create["description"].as_str().unwrap();
    assert!(description.contains(
        "From GitHub: https://github.com/octocat/Hello-World/issues/1347 (octocat/Hello-World#1347)"
    ));
    assert!(description.ends_with("[sent by mesher workflow github-issue-triage]"));
    assert_eq!(
        fake.calls[5].2["payload"],
        json!({"issueId": "0iSsUe00042", "workspaceId": "<AgentRQ workspace id>"})
    );
    // The GitHub issue.
    let comment = fake.input_of("add_issue_comment");
    assert_eq!(
        (comment["owner"].as_str(), comment["repo"].as_str()),
        (Some("octocat"), Some("Hello-World"))
    );
    assert!(comment["body"].as_str().unwrap().starts_with(
        "Thanks for the report. Triaged as **bug**, severity **high**. Tracked as ENG-42. An agent is working on it."
    ));
    assert_eq!(
        fake.input_of("issue_write")["labels"],
        json!(["needs-triage", "bug", "severity: high"])
    );
}

#[test]
fn a_reopened_issue_is_triaged_too() {
    let mut fake = Fake::default();
    let ran = fake.run(&parse(EXAMPLE_REOPENED), &settings());
    assert_eq!(last(&ran)["done"]["number"], 1347);
    assert_eq!(fake.input_of("issue")["payload"]["q"], "Found");
}

#[test]
fn a_duplicate_is_not_filed() {
    let mut fake = Fake::default();
    fake.draft["json"]["duplicateOf"] = json!("ENG-17");
    let ran = fake.run(&parse(EXAMPLE_OPENED), &settings());
    assert_eq!(
        last(&ran)["summary"],
        "octocat/Hello-World#1347 looks like a duplicate of ENG-17 (bug, high)"
    );
    assert_eq!(fake.tools()[4..], ["add_issue_comment", "issue_write"]);
    assert!(
        fake.input_of("add_issue_comment")["body"]
            .as_str()
            .unwrap()
            .contains("a duplicate of ENG-17")
    );
    assert_eq!(fake.input_of("issue_write")["labels"][3], "duplicate");
}

#[test]
fn a_named_duplicate_must_be_a_candidate() {
    let mut fake = Fake::default();
    fake.draft["json"]["duplicateOf"] = json!("ENG-3");
    fake.draft["json"]["title"] = json!(" ");
    fake.run(&parse(EXAMPLE_OPENED), &settings());
    let create = &fake.calls[4].2["payload"];
    assert_eq!(create["title"], "Login redirect loops after session expiry");
}

#[test]
fn a_failed_search_counts_as_no_candidates() {
    let mut fake = Fake {
        fail: vec!["issue.search"],
        ..Fake::default()
    };
    let ran = fake.run(&parse(EXAMPLE_OPENED), &settings());
    assert!(
        fake.input_of("createMessage")["prompt"]
            .as_str()
            .unwrap()
            .contains("(none)")
    );
    assert_eq!(ran[3].answer["summary"], "0 possible duplicates in AgentRQ");
}

#[test]
fn failed_actions_are_noted_and_the_rest_go_on() {
    let mut fake = Fake {
        fail: vec!["issue.create", "add_issue_comment"],
        ..Fake::default()
    };
    let ran = fake.run(&parse(EXAMPLE_OPENED), &settings());
    let out = last(&ran);
    assert_eq!(
        out["summary"],
        "Triaged octocat/Hello-World#1347 without filing it (bug, high); 2 actions failed"
    );
    assert_eq!(out["done"]["failed"][0], "Filing: issue.create failed");
    // Nothing was filed, so nothing was dispatched.
    assert!(!fake.tools().contains(&"issue.workOn".to_owned()));
    let mut fake = Fake {
        fail: vec!["issue.workOn"],
        ..Fake::default()
    };
    let ran = fake.run(&parse(EXAMPLE_OPENED), &settings());
    assert!(
        fake.input_of("add_issue_comment")["body"]
            .as_str()
            .unwrap()
            .contains("Tracked as ENG-42.\n")
    );
    assert_eq!(last(&ran)["done"]["dispatched"], false);
}

#[test]
fn the_settings_choose_what_happens() {
    let mut fake = Fake::default();
    let mut s = settings();
    s["triage"] = json!({"dispatchAt": "critical"});
    s["github"] = json!({"comment": false, "labels": false});
    s["decide"] = json!({"provider": "openai-decisions"});
    s["llm"] = json!({"provider": "openai"});
    let ran = fake.run(&parse(EXAMPLE_OPENED), &s);
    assert_eq!(fake.tools()[4..], ["issue.create"]);
    assert_eq!(fake.calls[0].0, "openai-decisions");
    assert_eq!(fake.calls[3].1, "createResponse");
    assert_eq!(last(&ran)["done"]["dispatched"], false);
    // No workspace: no dispatch.
    let mut fake = Fake::default();
    let s = json!({"repos": {"octocat/Hello-World": {"projectId": "<p>"}}, "limits": {"maxBytes": 1000}});
    let mut input = parse(EXAMPLE_OPENED);
    input["payload"]["issue"]["body"] = json!("x".repeat(1200));
    let ran = fake.run(&input, &s);
    assert!(!fake.tools().contains(&"issue.workOn".to_owned()));
    assert!(
        last(&ran)["summary"]
            .as_str()
            .unwrap()
            .ends_with("; body cut to /limits/maxBytes")
    );
}

#[test]
fn skips_other_events_and_repositories() {
    let out = testing::run(
        start,
        testing::step(
            "start",
            json!({"event": "issue.closed", "payload": {}}),
            settings(),
        ),
    );
    assert_eq!(
        out["summary"],
        "Skipped: \"issue.closed\" is not issue.opened or issue.reopened"
    );
    let out = testing::run(
        start,
        testing::step("start", parse(EXAMPLE_OPENED), json!({"repos": {}})),
    );
    assert_eq!(
        out["summary"],
        "Skipped: octocat/Hello-World is not in /repos"
    );
}

#[test]
fn refuses_what_is_not_an_issue() {
    let input = |payload: Value| json!({"event": "issue.opened", "payload": payload});
    let out = testing::run(start, testing::step("start", input(json!({})), settings()));
    assert_eq!(out["summary"], "Stopped: the payload is not a GitHub issue");
    assert_eq!(
        out["message"],
        "the payload is not a GitHub issues webhook: no repository.full_name"
    );
    let no_number = input(json!({"repository": {"full_name": "a/b"}, "issue": {}}));
    let out = testing::run(start, testing::step("start", no_number, settings()));
    assert_eq!(
        out["message"],
        "the payload is not a GitHub issues webhook: no issue.number"
    );
    let bare = input(json!({"repository": {"full_name": "a/b"}, "issue": {"number": 1}}));
    let out = testing::run(
        start,
        testing::step("start", bare, json!({"repos": {"a/b": {"projectId": "p"}}})),
    );
    assert_eq!(out["status"], "ok");
}

#[test]
fn bad_settings_or_answers_stop_a_step() {
    let opened = parse(EXAMPLE_OPENED);
    let s = |v: Value| testing::step("start", opened.clone(), v);
    let repo = |v: Value| json!({"repos": {"octocat/Hello-World": v}});
    assert_eq!(
        testing::run(start, s(repo(json!({"projectId": 1}))))["status"],
        "err"
    );
    assert_eq!(
        testing::run(start, s(repo(json!({"projectId": "p", "workspaceId": 1}))))["status"],
        "err"
    );
    let mut bad = settings();
    bad["limits"] = json!({"maxBytes": "x"});
    assert_eq!(testing::run(start, s(bad))["status"], "err");
    let mut bad = settings();
    bad["decide"] = json!({"provider": "x"});
    assert_eq!(testing::run(start, s(bad.clone()))["status"], "err");
}

#[test]
#[allow(clippy::too_many_lines)] // one table of bad answers, step by step
fn bad_answers_stop_a_later_step() {
    let mut bad = settings();
    bad["decide"] = json!({"provider": "x"});
    let state = json!(Triage::default());
    let later = |name: &str, settings: Value, result: Value, state: Value| {
        testing::later(name, json!({}), settings, result, state)
    };
    assert_eq!(
        testing::run(
            classified,
            later("classified", settings(), json!({}), state.clone())
        )["status"],
        "err"
    );
    assert_eq!(
        testing::run(
            classified,
            later("classified", settings(), parse(CLASSIFY), json!(1))
        )["status"],
        "err"
    );
    assert_eq!(
        testing::run(
            classified,
            later("classified", bad.clone(), parse(CLASSIFY), state.clone())
        )["status"],
        "err"
    );
    assert_eq!(
        testing::run(
            scored,
            later("scored", settings(), json!({}), state.clone())
        )["status"],
        "err"
    );
    assert_eq!(
        testing::run(scored, later("scored", settings(), parse(SCORE), json!(1)))["status"],
        "err"
    );
    assert_eq!(
        testing::run(
            searched,
            later("searched", settings(), parse(SEARCH), json!(1))
        )["status"],
        "err"
    );
    let llm_bad = json!({"llm": {"provider": "x"}});
    assert_eq!(
        testing::run(
            searched,
            later("searched", llm_bad, parse(SEARCH), state.clone())
        )["status"],
        "err"
    );
    let tool_error = json!({"isError": true});
    assert_eq!(
        testing::run(
            searched,
            later("searched", settings(), tool_error, state.clone())
        )["status"],
        "err"
    );
    assert_eq!(
        testing::run(
            drafted,
            later("drafted", settings(), parse(DRAFT), json!(1))
        )["status"],
        "err"
    );
    assert_eq!(
        testing::run(
            drafted,
            later("drafted", settings(), json!({"text": "no"}), state.clone())
        )["status"],
        "err"
    );
    let wrong_draft = json!({"json": {"title": 3}});
    let out = testing::run(
        drafted,
        later("drafted", settings(), wrong_draft, state.clone()),
    );
    assert_eq!(out["summary"], "The model's draft did not fit");
    for (key, value) in [
        ("triage", json!({"dispatchAt": 1})),
        ("github", json!({"comment": 1})),
        ("github", json!({"labels": 1})),
    ] {
        let mut s = settings();
        s[key] = value;
        assert_eq!(
            testing::run(drafted, later("drafted", s, parse(DRAFT), state.clone()))["status"],
            "err"
        );
    }
    assert_eq!(
        testing::run(act, later("act", settings(), json!({}), json!(1)))["status"],
        "err"
    );
    let filing = json!(Triage {
        actions: vec![Action::File],
        ..Triage::default()
    });
    assert_eq!(
        testing::run(act, later("act", settings(), tool_error_value(), filing))["status"],
        "err"
    );
    assert_eq!(
        testing::run(
            act_failed,
            later("act_failed", settings(), json!({}), json!(1))
        )["status"],
        "err"
    );
}

fn tool_error_value() -> Value {
    json!({"isError": true})
}

#[test]
fn a_failure_without_a_reason_is_noted_too() {
    let state = Triage {
        actions: vec![Action::Label],
        ..Triage::default()
    };
    let out = testing::run(
        act_failed,
        testing::later(
            "act_failed",
            json!({}),
            json!({}),
            Value::Null,
            json!(state),
        ),
    );
    assert_eq!(out["done"]["failed"][0], "Labelling: ");
}

#[test]
fn a_repository_name_that_is_not_owner_and_name_gets_no_comment() {
    let state = Triage {
        issue: Issue {
            repo: "odd".into(),
            ..Issue::default()
        },
        actions: vec![Action::Comment, Action::Label],
        ..Triage::default()
    };
    let out = testing::run(
        act_failed,
        testing::later(
            "act_failed",
            json!({}),
            json!({}),
            Value::Null,
            json!(Triage { cursor: 0, ..state }),
        ),
    );
    assert_eq!(out["status"], "ok");
    assert_eq!(out["calls"], json!([]));
}

#[test]
fn severities_and_priorities() {
    let mut t = Triage::default();
    for (score, severity) in [
        (-1.0, "low"),
        (0.6, "medium"),
        (2.5, "critical"),
        (9.0, "critical"),
    ] {
        t.set_severity(score);
        assert_eq!(t.severity, severity);
    }
    assert_eq!(triage::priority("critical"), "urgent");
    assert_eq!(triage::priority("high"), "high");
    assert_eq!(triage::priority("medium"), "medium");
    assert_eq!(triage::priority("low"), "low");
    assert_eq!(
        triage::search_words("Login: redirect loops (after) a bit"),
        "Login redirect loops after"
    );
    t.kind = "bug".into();
    t.workspace_id = Some("w".into());
    t.plan("nonsense", false, false);
    assert_eq!(t.actions, [Action::File, Action::Dispatch]);
    t.severity = "unknown".into();
    t.plan("high", false, false);
    assert_eq!(t.actions, [Action::File]);
    assert_eq!(Action::Comment.label(), "Commenting on");
    t.issue.labels = vec!["bug".into()];
    t.severity = "low".into();
    assert_eq!(t.labels(), ["bug", "severity: low"]);
}

#[test]
fn routes_through_the_component() {
    let request = ToolRequest {
        tool: "start".into(),
        body: json!({"run": {"id": "r", "input": {"event": "x"}, "settings": {}}, "step": "start", "result": {}, "state": null}).to_string(),
        ..ToolRequest::default()
    };
    let response = GithubIssueTriage::call_tool(request).unwrap();
    let out: Value = serde_json::from_str(&response.structured.unwrap()).unwrap();
    assert_eq!(out["status"], "ok");
    assert!(MANIFEST.contains("\"name\": \"github-issue-triage\""));
    assert_eq!(parse(EXAMPLE_OPENED)["payload"], parse(OPENED));
    assert_eq!(parse(EXAMPLE_REOPENED)["payload"], parse(REOPENED));
}

/// Try it, after an import with the package's settings example: every
/// example gets past the settings and on to its first call.
#[test]
fn every_example_runs_with_the_settings_example() {
    let package: Value = serde_json::from_str(include_str!("../workflow.json")).unwrap();
    for example in [EXAMPLE_OPENED, EXAMPLE_REOPENED] {
        let input: Value = serde_json::from_str(example).unwrap();
        let step = testing::step("start", input, package["settingsExample"].clone());
        let out = testing::run(start, step);
        assert!(!out["calls"][0].is_null());
    }
}
