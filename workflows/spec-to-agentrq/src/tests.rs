// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use mesher_workflow_kit::testing::{self, Ran};
use serde_json::Value;

use plan::{Dropped, Issue};

const PLAN: &str = include_str!("../fixtures/anthropic-plan.json");
const PANO: &str = include_str!("../fixtures/agentrq-pano-read.json");
const PROJECT: &str = include_str!("../fixtures/agentrq-project-create.json");
const ISSUE: &str = include_str!("../fixtures/agentrq-issue-create.json");
const EXAMPLE_SPEC: &str = include_str!("../examples/spec.json");
const EXAMPLE_PANO: &str = include_str!("../examples/pano-doc.json");

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn settings() -> Value {
    json!({
        "llm": {"provider": "anthropic"},
        "dispatch": {"workspaceId": "<AgentRQ workspace id>"},
    })
}

/// An AgentRQ that answers every call, numbering what it makes, and an
/// anthropic that answers with the plan fixture.
#[derive(Default)]
struct Fake {
    calls: Vec<(String, String, Value)>,
    fail: Vec<&'static str>,
}

impl Fake {
    fn answer(&mut self, connector: &str, tool: &str, input: &Value) -> Result<Value, String> {
        self.calls
            .push((connector.to_owned(), tool.to_owned(), input.clone()));
        let action = input["action"].as_str().unwrap_or_default();
        let what = format!("{tool}.{action}");
        if self.fail.contains(&what.as_str()) {
            self.fail.retain(|f| *f != what);
            return Err(format!("{what} refused"));
        }
        let n = self.calls.len();
        // As mesher hands a remote's answer to a step: its text, unparsed.
        let text = |v: Value| Ok(Value::String(v.to_string()));
        match (connector, what.as_str()) {
            ("anthropic", _) => Ok(parse(PLAN)),
            (_, "pano.read") => Ok(parse(PANO)),
            (_, "project.create") => Ok(parse(PROJECT)),
            (_, "project.addMilestone") => text(json!({"milestone": {"id": format!("m{n}")}})),
            (_, "issue.create") => {
                text(json!({"id": format!("i{n}"), "identifier": format!("ENG-{n}")}))
            }
            _ => text(json!({"ok": true})),
        }
    }

    fn run(&mut self, input: &Value, settings: &Value, approve: Option<Value>) -> Vec<Ran> {
        let mut approve = approve;
        testing::simulate(
            STEPS,
            "start",
            input,
            settings,
            &mut |c, t, i| self.answer(c, t, i),
            &mut |_| approve.take(),
        )
    }

    fn count(&self, tool: &str, action: &str) -> usize {
        self.calls
            .iter()
            .filter(|(_, t, i)| t == tool && i["action"] == action)
            .count()
    }
}

fn last(ran: &[Ran]) -> &Value {
    &ran.last().unwrap().answer
}

#[test]
fn files_and_dispatches_a_spec() {
    let mut fake = Fake::default();
    let ran = fake.run(&parse(EXAMPLE_SPEC), &settings(), None);
    let out = last(&ran);
    assert_eq!(out["status"], "ok");
    assert_eq!(
        out["summary"],
        "Filed 4 of 4 issues in a new AgentRQ project (2 milestones, 2 blockers); dispatched 2"
    );
    assert_eq!(out["done"]["projectId"], "0pRojEcT001");
    assert_eq!(out["done"]["dispatched"], json!(["A1", "D1"]));
    assert_eq!(fake.count("project", "create"), 1);
    assert_eq!(fake.count("project", "addMilestone"), 2);
    assert_eq!(fake.count("issue", "create"), 4);
    assert_eq!(fake.count("issue", "addBlocker"), 2);
    assert_eq!(fake.count("issue", "workOn"), 2);
    // The model got the spec and the title, and the schema.
    let (_, tool, prompt) = &fake.calls[0];
    assert_eq!(tool, "createMessage");
    assert!(
        prompt["prompt"]
            .as_str()
            .unwrap()
            .starts_with("Project title: Team invites")
    );
    assert_eq!(
        prompt["jsonSchema"]["required"],
        json!(["project", "milestones", "issues"])
    );
    // Issues carry their milestone, priority and the signature.
    let first_issue = fake
        .calls
        .iter()
        .find(|(_, t, i)| t == "issue" && i["action"] == "create")
        .unwrap();
    let payload = &first_issue.2["payload"];
    assert_eq!(payload["projectId"], "0pRojEcT001");
    assert_eq!(payload["priority"], "high");
    assert!(payload["milestoneId"].as_str().unwrap().starts_with('m'));
    assert!(
        payload["description"]
            .as_str()
            .unwrap()
            .ends_with("[sent by mesher workflow spec-to-agentrq]")
    );
    let work_on = fake
        .calls
        .iter()
        .find(|(_, t, i)| t == "issue" && i["action"] == "workOn")
        .unwrap();
    assert_eq!(
        work_on.2["payload"]["workspaceId"],
        "<AgentRQ workspace id>"
    );
    assert!(ran.len() < testing::MAX_STEPS);
}

#[test]
fn reads_a_pano_doc_and_waits_for_approval() {
    let mut fake = Fake::default();
    let ran = fake.run(
        &parse(EXAMPLE_PANO),
        &settings(),
        Some(json!({"approved": true})),
    );
    assert_eq!(ran[0].answer["calls"][0]["tool"], "pano");
    assert_eq!(ran[0].answer["summary"], "Reading the spec from Pano");
    let prompt = &fake.calls[1].2["prompt"];
    assert!(prompt.as_str().unwrap().starts_with("# Team invites"));
    let waiting = &ran[2].answer;
    assert_eq!(waiting["wait"]["event"], "approve");
    assert_eq!(waiting["wait"]["timeoutSecs"], 45 * 60);
    assert_eq!(
        waiting["summary"],
        "Planned 4 issues; waiting for the event approve"
    );
    assert_eq!(last(&ran)["done"]["issues"].as_array().unwrap().len(), 4);
}

#[test]
fn an_approval_with_no_body_approves() {
    let mut fake = Fake::default();
    let input = json!({"spec": "x", "review": true});
    let ran = fake.run(&input, &settings(), Some(Value::Null));
    assert_eq!(last(&ran)["done"]["issues"].as_array().unwrap().len(), 4);
}

#[test]
fn a_turned_down_plan_creates_nothing() {
    let mut fake = Fake::default();
    let mut s = settings();
    s["review"] = json!({"required": true, "timeoutMinutes": 10});
    let ran = fake.run(&json!({"spec": "x"}), &s, Some(json!({"approved": false})));
    assert_eq!(
        last(&ran)["summary"],
        "The plan was turned down; nothing was created"
    );
    assert_eq!(fake.count("project", "create"), 0);
    let ran = fake.run(
        &json!({"spec": "x"}),
        &s,
        Some(json!({"approved": "maybe"})),
    );
    assert_eq!(last(&ran)["status"], "err");
}

#[test]
fn no_approval_in_time_creates_nothing() {
    let mut fake = Fake::default();
    let ran = fake.run(&json!({"spec": "x", "review": true}), &settings(), None);
    assert_eq!(ran.last().unwrap().step, "rejected");
    assert_eq!(
        last(&ran)["summary"],
        "No approval came in time; nothing was created"
    );
    assert_eq!(last(&ran)["done"]["reason"], "the wait timed out");
}

#[test]
fn the_input_overrides_the_review_setting() {
    let mut fake = Fake::default();
    let mut s = settings();
    s["review"] = json!({"required": true});
    let ran = fake.run(&json!({"spec": "x", "review": false}), &s, None);
    assert_eq!(last(&ran)["done"]["issues"].as_array().unwrap().len(), 4);
}

#[test]
fn a_refused_project_stops_the_run() {
    let mut fake = Fake {
        fail: vec!["project.create"],
        ..Fake::default()
    };
    let ran = fake.run(&json!({"spec": "x"}), &settings(), None);
    let out = last(&ran);
    assert_eq!(out["status"], "err");
    assert_eq!(
        out["summary"],
        "AgentRQ refused the project; nothing was created"
    );
    assert_eq!(fake.count("issue", "create"), 0);
}

#[test]
fn a_project_without_an_id_stops_the_run() {
    let mut progress = Progress {
        plan: serde_json::from_value(parse(PLAN)["json"].clone()).unwrap(),
        ..Progress::default()
    };
    progress.cursor = 0;
    let step = testing::later(
        "apply",
        json!({}),
        settings(),
        json!({"ok": true}),
        json!(progress),
    );
    let out = testing::run(apply, step);
    assert_eq!(
        out["summary"],
        "AgentRQ made no project; nothing else was created"
    );
}

#[test]
fn a_failed_issue_skips_what_depends_on_it() {
    let mut fake = Fake {
        fail: vec!["issue.create"],
        ..Fake::default()
    };
    let ran = fake.run(&json!({"spec": "x"}), &settings(), None);
    let out = last(&ran);
    // A1 failed: A2 waits on nothing filed, so its blocker is skipped, and
    // A1 is not dispatched.
    assert_eq!(
        out["summary"],
        "Filed 3 of 4 issues in a new AgentRQ project (2 milestones, 1 blockers); dispatched 1; 1 calls failed"
    );
    assert_eq!(out["done"]["failed"][0], "call 3: issue.create refused");
}

#[test]
fn answers_without_ids_are_noted() {
    let plan: Plan = serde_json::from_value(parse(PLAN)["json"].clone()).unwrap();
    let progress = Progress {
        plan,
        project_id: Some("p".into()),
        cursor: 1,
        ..Progress::default()
    };
    let out = testing::run(
        apply,
        testing::later("apply", json!({}), settings(), json!({}), json!(progress)),
    );
    let state: Progress = serde_json::from_value(out["state"].clone()).unwrap();
    assert_eq!(state.failed, ["milestone 0: no id"]);
    let progress = Progress { cursor: 3, ..state };
    let out = testing::run(
        apply,
        testing::later("apply", json!({}), settings(), json!({}), json!(progress)),
    );
    let state: Progress = serde_json::from_value(out["state"].clone()).unwrap();
    assert_eq!(state.failed[1], "issue A1: no id");
    let progress = Progress { cursor: 3, ..state };
    let out = testing::run(
        apply,
        testing::later(
            "apply",
            json!({}),
            settings(),
            parse(ISSUE),
            json!(progress),
        ),
    );
    let state: Progress = serde_json::from_value(out["state"].clone()).unwrap();
    assert_eq!(state.issues["A1"].identifier, "ENG-1");
    let progress = Progress { cursor: 3, ..state };
    let out = testing::run(
        apply,
        testing::later(
            "apply",
            json!({}),
            settings(),
            json!({"id": "i9"}),
            json!(progress),
        ),
    );
    let state: Progress = serde_json::from_value(out["state"].clone()).unwrap();
    assert_eq!(state.issues["A1"].identifier, "i9");
}

#[test]
fn files_without_dispatching() {
    let mut fake = Fake::default();
    let mut s = settings();
    s["dispatch"]["enabled"] = json!(false);
    let ran = fake.run(&json!({"spec": "x"}), &s, None);
    assert_eq!(fake.count("issue", "workOn"), 0);
    assert!(
        last(&ran)["summary"]
            .as_str()
            .unwrap()
            .ends_with("dispatched 0")
    );
    let mut fake = Fake::default();
    let no_workspace = json!({"agentrq": {"teamId": "<team id>"}, "limits": {"maxIssues": 2}});
    let ran = fake.run(&json!({"spec": "x"}), &no_workspace, None);
    assert_eq!(fake.count("issue", "workOn"), 0);
    assert_eq!(fake.calls[1].2["payload"]["teamId"], "<team id>");
    assert_eq!(
        last(&ran)["summary"],
        "Filed 2 of 2 issues in a new AgentRQ project (2 milestones, 1 blockers); dispatched 0; 2 issues over the limit left out"
    );
}

#[test]
fn needs_a_spec() {
    let out = testing::run(start, testing::step("start", json!({}), settings()));
    assert_eq!(out["summary"], "Stopped: give a spec or a panoDocId");
    let out = testing::run(
        start,
        testing::step("start", json!({"spec": "  "}), settings()),
    );
    assert_eq!(out["status"], "err");
    let out = testing::run(
        start,
        testing::step("start", json!({"specs": "x"}), settings()),
    );
    assert!(
        out["message"]
            .as_str()
            .unwrap()
            .starts_with("the input: unknown field")
    );
    let out = testing::run(
        start,
        testing::step(
            "start",
            json!({"spec": "x"}),
            json!({"llm": {"provider": "x"}}),
        ),
    );
    assert_eq!(out["status"], "err");
    let bad_limit = json!({"limits": {"maxIssues": "many"}});
    let out = testing::run(
        start,
        testing::step("start", json!({"spec": "x"}), bad_limit.clone()),
    );
    assert_eq!(out["status"], "err");
    let out = testing::run(
        start,
        testing::step(
            "start",
            json!({"spec": "x"}),
            json!({"limits": {"maxBytes": "x"}}),
        ),
    );
    assert_eq!(out["status"], "err");
    let drafting = json!({"title": null});
    let out = testing::run(
        draft,
        testing::later(
            "draft",
            json!({}),
            json!({"llm": {"provider": "x"}}),
            parse(PANO),
            drafting,
        ),
    );
    assert_eq!(out["status"], "err");
    let out = testing::run(
        draft,
        testing::later("draft", json!({}), settings(), parse(PANO), json!(7)),
    );
    assert_eq!(out["status"], "err");
    let out = testing::run(
        draft,
        testing::later(
            "draft",
            json!({}),
            settings(),
            json!({"isError": true}),
            json!({}),
        ),
    );
    assert_eq!(out["status"], "err");
}

#[test]
fn cuts_a_long_spec() {
    let s = json!({"limits": {"maxBytes": 1000}});
    let out = testing::run(
        start,
        testing::step("start", json!({"spec": "x".repeat(1500)}), s),
    );
    assert_eq!(
        out["summary"],
        "Planning a spec of 1500 bytes (spec cut to 1000 bytes)"
    );
    assert_eq!(
        out["calls"][0]["input"]["prompt"].as_str().unwrap().len(),
        1000
    );
}

#[test]
fn refuses_a_bad_plan() {
    let run_planned = |result: Value, s: Value| {
        testing::run(
            planned,
            testing::later("planned", json!({}), s, result, json!({})),
        )
    };
    let out = run_planned(json!({"text": "not json"}), settings());
    assert_eq!(out["summary"], "The model did not answer with JSON");
    let out = run_planned(json!({"json": {"project": "x"}}), settings());
    assert_eq!(out["summary"], "The model's plan did not fit");
    let empty = json!({"json": {"project": {"name": "P"}, "milestones": [], "issues": []}});
    assert_eq!(
        run_planned(empty, settings())["summary"],
        "The model's plan was empty; nothing was created"
    );
    let nameless =
        json!({"json": {"project": {"name": " "}, "issues": [{"key": "a", "title": "t"}]}});
    assert_eq!(run_planned(nameless, settings())["status"], "err");
    let ok = parse(PLAN);
    assert_eq!(
        run_planned(ok.clone(), json!({"limits": {"maxIssues": "x"}}))["status"],
        "err"
    );
    assert_eq!(
        run_planned(ok.clone(), json!({"review": {"required": "x"}}))["status"],
        "err"
    );
    assert_eq!(
        run_planned(
            ok.clone(),
            json!({"review": {"required": true, "timeoutMinutes": "x"}})
        )["status"],
        "err"
    );
    assert_eq!(
        run_planned(ok.clone(), json!({"dispatch": {"enabled": "x"}}))["status"],
        "err"
    );
    let out = testing::run(
        planned,
        testing::later("planned", json!({}), settings(), ok, json!(7)),
    );
    assert_eq!(out["status"], "err");
}

#[test]
fn bad_state_or_settings_stop_a_step() {
    let bad = json!({"dispatch": {"workspaceId": 3}});
    for f in [apply as StepFn, op_failed] {
        let out = testing::run(
            f,
            testing::later("x", json!({}), settings(), json!({}), json!(1)),
        );
        assert_eq!(out["status"], "err");
        let progress = json!(Progress {
            cursor: 1,
            ..Progress::default()
        });
        let out = testing::run(
            f,
            testing::later("x", json!({}), bad.clone(), json!({}), progress),
        );
        assert_eq!(out["status"], "err");
    }
    let out = testing::run(
        apply,
        testing::later(
            "apply",
            json!({}),
            settings(),
            json!({"isError": true}),
            json!(Progress::default()),
        ),
    );
    assert_eq!(out["status"], "err");
    let out = testing::run(
        approved,
        testing::later("approved", json!({}), settings(), json!({}), json!(1)),
    );
    assert_eq!(out["status"], "err");
    let team = json!({"agentrq": {"teamId": 3}});
    let out = testing::run(
        approved,
        testing::later(
            "approved",
            json!({}),
            team,
            json!({}),
            json!(Progress::default()),
        ),
    );
    assert_eq!(out["status"], "err");
    let out = testing::run(
        op_failed,
        testing::failed(
            "op_failed",
            json!({}),
            settings(),
            "x",
            json!(Progress {
                cursor: 1,
                ..Progress::default()
            }),
        ),
    );
    assert_eq!(out["done"]["failed"][0], "call 1: x");
    let mut no_error = testing::later(
        "op_failed",
        json!({}),
        settings(),
        json!(null),
        json!(Progress::default()),
    );
    no_error.error = None;
    assert_eq!(
        testing::run(op_failed, no_error)["message"],
        "project create failed: "
    );
}

#[test]
fn tidies_a_plan() {
    let issue = |key: &str, blocked: &[&str]| Issue {
        key: key.into(),
        title: format!("Issue {key}"),
        milestone: "M".into(),
        priority: "high".into(),
        blocked_by: blocked.iter().map(|b| (*b).to_owned()).collect(),
        ..Issue::default()
    };
    let mut plan = Plan {
        milestones: vec!["M".into(), "M".into(), " ".into()],
        issues: vec![
            issue("a", &["a", "b", "b", "zz"]),
            issue("b", &[]),
            Issue {
                priority: "p0".into(),
                milestone: "N".into(),
                ..issue("c", &["a"])
            },
            issue("b", &[]),
            Issue {
                title: String::new(),
                ..issue("d", &[])
            },
            issue("e", &[]),
        ],
        ..Plan::default()
    };
    let dropped = plan.tidy(3);
    assert_eq!(
        dropped,
        Dropped {
            issues: 3,
            blockers: 3
        }
    );
    assert_eq!(plan.milestones, ["M"]);
    assert_eq!(plan.issues[0].blocked_by, ["b"]);
    assert_eq!(plan.issues[2].priority, "medium");
    assert_eq!(plan.issues[2].milestone, "");
    // At most MAX_BLOCKERS, and at most MAX_MILESTONES.
    let keys: Vec<String> = (0..21).map(|n| format!("k{n}")).collect();
    let refs: Vec<&str> = keys.iter().map(String::as_str).collect();
    let mut plan = Plan {
        milestones: (0..10).map(|n| format!("m{n}")).collect(),
        issues: vec![
            issue("k0", &refs[1..]),
            issue("k1", &[]),
            issue("k2", &refs[3..]),
        ],
        ..Plan::default()
    };
    let mut all: Vec<Issue> = (3..21).map(|n| issue(&keys[n], &[])).collect();
    plan.issues.append(&mut all);
    let dropped = plan.tidy(100);
    assert_eq!(plan.milestones.len(), plan::MAX_MILESTONES);
    assert_eq!(plan.issues.len(), plan::MAX_ISSUES);
    let blockers: usize = plan.issues.iter().map(|i| i.blocked_by.len()).sum();
    assert_eq!(blockers, plan::MAX_BLOCKERS);
    assert_eq!(dropped.issues, 1);
}

#[test]
fn labels_every_op() {
    assert_eq!(label(&Op::Project), "creating the project");
    assert_eq!(label(&Op::Milestone(0)), "adding a milestone");
    assert_eq!(label(&Op::Issue(0)), "filing an issue");
    assert_eq!(
        label(&Op::Blocker("a".into(), "b".into())),
        "linking a blocker"
    );
    assert_eq!(
        label(&Op::Dispatch("a".into())),
        "dispatching an issue to an agent"
    );
}

#[test]
fn routes_through_the_component() {
    let request = ToolRequest {
        tool: "start".into(),
        body: json!({"run": {"id": "r", "input": {}, "settings": {}}, "step": "start", "result": {}, "state": null}).to_string(),
        ..ToolRequest::default()
    };
    let response = SpecToAgentrq::call_tool(request).unwrap();
    let out: Value = serde_json::from_str(&response.structured.unwrap()).unwrap();
    assert_eq!(out["status"], "err");
    assert!(MANIFEST.contains("\"name\": \"spec-to-agentrq\""));
}

#[test]
fn pauses_for_agentrq_s_rate_limit() {
    let issues: Vec<Value> = (0..12)
        .map(|n| {
            json!({"key": format!("K{n}"), "title": format!("Issue {n}"), "description": "d",
                        "milestone": "", "priority": "low", "blockedBy": []})
        })
        .collect();
    let plan = json!({"json": {"project": {"name": "P", "summary": "S"}, "milestones": [], "issues": issues}});
    let mut fake = Fake::default();
    let ran = testing::simulate(
        STEPS,
        "start",
        &json!({"spec": "x"}),
        &settings(),
        &mut |c, t, i| {
            if c == "anthropic" {
                Ok(plan.clone())
            } else {
                fake.answer(c, t, i)
            }
        },
        &mut |_| None,
    );
    let paused: Vec<&Ran> = ran
        .iter()
        .filter(|r| r.answer["wait"]["timeoutSecs"] == 61)
        .collect();
    assert_eq!(paused.len(), 1);
    assert_eq!(
        paused[0].answer["summary"],
        "Pausing a minute: AgentRQ makes 10 tasks a minute"
    );
    assert!(ran.iter().any(|r| r.step == "resume"));
    assert_eq!(last(&ran)["done"]["issues"].as_array().unwrap().len(), 12);
    assert_eq!(
        last(&ran)["done"]["dispatched"].as_array().unwrap().len(),
        12
    );
    let out = testing::run(
        resume,
        testing::later("resume", json!({}), settings(), Value::Null, json!(1)),
    );
    assert_eq!(out["status"], "err");
}
