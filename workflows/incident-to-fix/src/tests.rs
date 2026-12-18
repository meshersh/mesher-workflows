// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use incident::{Incident, RootCause};
use mesher_workflow_kit::agentrq::IssueRow;
use mesher_workflow_kit::testing::{self, Ran};
use serde_json::Value;

const SENTRY_CREATED: &str = include_str!("../fixtures/sentry-issue-created.json");
const SENTRY_REGRESSED: &str = include_str!("../fixtures/sentry-issue-regressed.json");
const SENTRY_ESCALATING: &str = include_str!("../fixtures/sentry-issue-escalating.json");
const DATADOG: &str = include_str!("../fixtures/datadog-monitor-triggered.json");
const ALERTMANAGER: &str = include_str!("../fixtures/alertmanager-alert-firing.json");
const PAGERDUTY: &str = include_str!("../fixtures/pagerduty-incident-triggered.json");
const SEARCH_NONE: &str = include_str!("../fixtures/agentrq-issue-search-none.json");
const SEARCH_OPEN: &str = include_str!("../fixtures/agentrq-issue-search-open.json");
const SCORE: &str = include_str!("../fixtures/typesafe-jev-score.json");
const SENTRY_EVENT: &str = include_str!("../fixtures/sentry-get-issue-details.json");
const HYPOTHESIS: &str = include_str!("../fixtures/anthropic-hypothesis.json");
const CREATE: &str = include_str!("../fixtures/agentrq-issue-create.json");
const WORK_ON: &str = include_str!("../fixtures/agentrq-issue-workon.json");
const DISCORD: &str = include_str!("../fixtures/discord-send-message.json");
const EX_SENTRY_CREATED: &str = include_str!("../examples/sentry-issue-created.json");
const EX_SENTRY_REGRESSED: &str = include_str!("../examples/sentry-issue-regressed.json");
const EX_SENTRY_ESCALATING: &str = include_str!("../examples/sentry-issue-escalating.json");
const EX_DATADOG: &str = include_str!("../examples/datadog-monitor-triggered.json");
const EX_ALERTMANAGER: &str = include_str!("../examples/alertmanager-alert-firing.json");
const EX_PAGERDUTY: &str = include_str!("../examples/pagerduty-incident-triggered.json");

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn settings() -> Value {
    json!({
        "agentrq": {"projectId": "<AgentRQ project id>"},
        "services": {"python": {"workspaceId": "<AgentRQ workspace id>"}},
        "notify": {"discord": {"channelId": "<Discord channel id>"}}
    })
}

/// Connectors that answer with the fixtures; `fail` names tools that fail
/// once; `search` is what `issue search` answers.
struct Fake {
    calls: Vec<(String, String, Value)>,
    fail: Vec<&'static str>,
    search: &'static str,
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            calls: Vec::new(),
            fail: Vec::new(),
            search: SEARCH_NONE,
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
        Ok(parse(match what.as_str() {
            "issue.search" => self.search,
            "score" => SCORE,
            "get_issue_details" => SENTRY_EVENT,
            "createMessage" => HYPOTHESIS,
            "issue.create" => CREATE,
            "issue.workOn" => WORK_ON,
            _ => DISCORD,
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
fn files_a_sentry_issue_and_dispatches_it() {
    let mut fake = Fake::default();
    let ran = fake.run(&parse(EX_SENTRY_CREATED), &settings());
    let out = last(&ran);
    assert_eq!(
        out["summary"],
        "urgent incident PYTHON-Y: filed OPS-42, dispatched to the service's workspace; posted to Discord"
    );
    assert_eq!(
        fake.tools(),
        [
            "issue.search",
            "score",
            "get_issue_details",
            "createMessage",
            "issue.create",
            "issue.workOn",
            "sendMessage"
        ]
    );
    assert_eq!(
        fake.input_of("issue.search")["payload"],
        json!({"projectId": "<AgentRQ project id>", "q": "PYTHON-Y"})
    );
    assert_eq!(fake.input_of("score")["state"]["service"], "python");
    assert_eq!(
        fake.input_of("get_issue_details")["issueUrl"],
        "https://example-org.sentry.io/issues/1234567890/"
    );
    let prompt = fake.input_of("createMessage")["prompt"].as_str().unwrap();
    assert!(prompt.contains("Scored: urgent (2.7 of 3)"));
    assert!(prompt.contains("Sentry event:"));
    assert!(prompt.contains("app/checkout.py"));
    let create = &fake.input_of("issue.create")["payload"];
    assert_eq!(create["priority"], "urgent");
    assert_eq!(create["projectId"], "<AgentRQ project id>");
    assert!(create["title"].as_str().unwrap().ends_with(" [PYTHON-Y]"));
    let description = create["description"].as_str().unwrap();
    assert!(description.starts_with("**urgent alert** from Sentry on `python`"));
    assert!(description.contains("**Suspects:** app/checkout.py, app/views.py"));
    assert!(description.contains("**Next steps:**\n1. Guard charge()"));
    assert!(description.contains("\n2. Add a test"));
    assert!(description.contains("- userCount: 1"));
    assert_eq!(
        fake.input_of("issue.workOn")["payload"],
        json!({"issueId": "0iSsUe00042", "workspaceId": "<AgentRQ workspace id>"})
    );
    let message = fake.input_of("sendMessage");
    assert_eq!(message["channelId"], "<Discord channel id>");
    assert!(message["content"].as_str().unwrap().contains(
        "— filed as OPS-42, an agent is on it. https://example-org.sentry.io/issues/1234567890/"
    ));
    assert_eq!(out["done"]["hypothesis"]["suspects"][0], "app/checkout.py");
}

#[test]
fn an_open_issue_ends_the_run() {
    let mut fake = Fake {
        search: SEARCH_OPEN,
        ..Fake::default()
    };
    let ran = fake.run(&parse(EX_SENTRY_REGRESSED), &settings());
    assert_eq!(
        last(&ran)["summary"],
        "Skipped: PYTHON-Y is already open as OPS-11"
    );
    assert_eq!(fake.tools(), ["issue.search"]);
    // An escalating one goes through when nothing is open.
    let mut fake = Fake::default();
    let ran = fake.run(&parse(EX_SENTRY_ESCALATING), &settings());
    assert!(
        last(&ran)["summary"]
            .as_str()
            .unwrap()
            .starts_with("urgent incident ")
    );
}

#[test]
fn reads_datadog_alertmanager_and_pagerduty() {
    // Datadog: a service with no workspace is filed, not dispatched; high
    // below /incident/urgentAt.
    let mut fake = Fake::default();
    let mut s = settings();
    s["incident"] = json!({"urgentAt": 3});
    let ran = fake.run(&parse(EX_DATADOG), &s);
    assert_eq!(
        last(&ran)["summary"],
        "high incident dd-123456789: filed OPS-42; posted to Discord"
    );
    assert_eq!(
        fake.tools(),
        [
            "issue.search",
            "score",
            "createMessage",
            "issue.create",
            "sendMessage"
        ]
    );
    let facts = &fake.input_of("score")["state"];
    assert_eq!(facts["service"], "checkout");
    assert_eq!(facts["severity"], "P1");
    // Alertmanager: the job is the service, with its own project; the
    // default workspace takes it.
    let mut fake = Fake::default();
    let s = json!({
        "agentrq": {"projectId": "<p>"},
        "services": {"api": {"projectId": "<api project>"}},
        "defaultWorkspaceId": "<default workspace>"
    });
    let ran = fake.run(&parse(EX_ALERTMANAGER), &s);
    assert_eq!(
        last(&ran)["summary"],
        "urgent incident am-3d2e41f0a5f1c3b7: filed OPS-42, dispatched to the service's workspace"
    );
    assert_eq!(
        fake.input_of("issue.create")["payload"]["projectId"],
        "<api project>"
    );
    assert!(
        fake.input_of("issue.create")["payload"]["title"]
            .as_str()
            .unwrap()
            .starts_with("High request latency on api-1:8080")
    );
    assert_eq!(
        fake.input_of("issue.workOn")["payload"]["workspaceId"],
        "<default workspace>"
    );
    // PagerDuty.
    let mut fake = Fake::default();
    let ran = fake.run(
        &parse(EX_PAGERDUTY),
        &json!({"agentrq": {"projectId": "<p>"}}),
    );
    assert_eq!(
        last(&ran)["summary"],
        "urgent incident pd-PGR0VU2: filed OPS-42"
    );
    let facts = &fake.input_of("score")["state"];
    assert_eq!(facts["service"], "API Service");
    assert_eq!(facts["severity"], "high urgency, P1");
    assert_eq!(facts["details"][0], "incident: #2");
}

#[test]
fn failures_are_noted_and_the_rest_goes_on() {
    let mut fake = Fake {
        fail: vec!["issue.search", "get_issue_details", "issue.create"],
        ..Fake::default()
    };
    let ran = fake.run(&parse(EX_SENTRY_CREATED), &settings());
    let out = last(&ran);
    assert_eq!(
        out["summary"],
        "urgent incident PYTHON-Y: not filed; posted to Discord; 3 steps failed"
    );
    assert_eq!(
        out["done"]["failed"],
        json!([
            "Looking for duplicates: issue.search failed",
            "Reading the Sentry event: get_issue_details failed",
            "Filing the issue: issue.create failed"
        ])
    );
    assert!(
        fake.input_of("sendMessage")["content"]
            .as_str()
            .unwrap()
            .contains("— not filed in AgentRQ. https://")
    );
    // Without /sentry/read, no event is read.
    let mut fake = Fake::default();
    let mut s = settings();
    s["sentry"] = json!({"read": false});
    fake.run(&parse(EX_SENTRY_CREATED), &s);
    assert!(!fake.tools().contains(&"get_issue_details".to_owned()));
}

#[test]
fn refuses_what_it_cannot_read() {
    let start_with = |input: Value, s: Value| testing::run(start, testing::step("start", input, s));
    let out = start_with(json!({"event": "push", "payload": {}}), settings());
    assert_eq!(
        out["summary"],
        "Stopped: \"push\" is not an alert this workflow reads"
    );
    for event in [
        "issue.created",
        "monitor.triggered",
        "alert.firing",
        "incident.triggered",
    ] {
        let out = start_with(json!({"event": event, "payload": {}}), settings());
        assert_eq!(out["summary"], "Stopped: the alert has no title or id");
    }
    let out = start_with(parse(EX_SENTRY_CREATED), json!({}));
    assert_eq!(
        out["summary"],
        "Stopped: the setting /agentrq/projectId is not set"
    );
    let bad = json!({"agentrq": {"projectId": "<p>"}, "services": {"python": {"projectId": 1}}});
    assert_eq!(start_with(parse(EX_SENTRY_CREATED), bad)["status"], "err");
    let bad = json!({"agentrq": {"projectId": "<p>"}, "services": {"python": {"workspaceId": 1}}});
    assert_eq!(start_with(parse(EX_SENTRY_CREATED), bad)["status"], "err");
    let bad = json!({"agentrq": {"projectId": "<p>"}, "defaultWorkspaceId": 1});
    assert_eq!(start_with(parse(EX_SENTRY_CREATED), bad)["status"], "err");
}

#[test]
fn bad_settings_or_answers_stop_a_step() {
    let state = json!(State::default());
    let later = |f: StepFn, settings: Value, result: Value, state: Value| {
        testing::run(f, testing::later("x", json!({}), settings, result, state))
    };
    assert_eq!(
        later(searched, settings(), parse(SEARCH_NONE), json!(1))["status"],
        "err"
    );
    let error = json!({"isError": true});
    assert_eq!(
        later(searched, settings(), error.clone(), state.clone())["status"],
        "err"
    );
    let bad_decide = json!({"decide": {"provider": "x"}});
    assert_eq!(
        later(searched, bad_decide, parse(SEARCH_NONE), state.clone())["status"],
        "err"
    );
    assert_eq!(
        later(scored, settings(), parse(SCORE), json!(1))["status"],
        "err"
    );
    assert_eq!(
        later(scored, settings(), json!({}), state.clone())["status"],
        "err"
    );
    let s = json!({"incident": {"urgentAt": "x"}});
    assert_eq!(
        later(scored, s, parse(SCORE), state.clone())["status"],
        "err"
    );
    let s = json!({"sentry": {"read": "x"}});
    assert_eq!(
        later(scored, s, parse(SCORE), state.clone())["status"],
        "err"
    );
    // A Sentry issue with no URL is not read; a bad /llm/provider stops it.
    let s = json!({"llm": {"provider": "x"}});
    assert_eq!(
        later(scored, s, parse(SCORE), state.clone())["status"],
        "err"
    );
    assert_eq!(
        later(sentry_read, settings(), parse(SENTRY_EVENT), json!(1))["status"],
        "err"
    );
    assert_eq!(
        later(sentry_read, settings(), error.clone(), state.clone())["status"],
        "err"
    );
    assert_eq!(
        later(hypothesised, settings(), parse(HYPOTHESIS), json!(1))["status"],
        "err"
    );
    assert_eq!(
        later(
            hypothesised,
            settings(),
            json!({"text": "no"}),
            state.clone()
        )["status"],
        "err"
    );
    let out = later(
        hypothesised,
        settings(),
        json!({"json": {"suspects": "x"}}),
        state.clone(),
    );
    assert_eq!(out["summary"], "The model's hypothesis did not fit");
    let s = json!({"notify": {"discord": {"channelId": 1}}});
    assert_eq!(
        later(hypothesised, s, parse(HYPOTHESIS), state.clone())["status"],
        "err"
    );
    assert_eq!(later(act, settings(), json!({}), json!(1))["status"], "err");
    assert_eq!(
        later(act, settings(), error, state.clone())["status"],
        "err"
    );
    assert_eq!(
        later(act_failed, settings(), json!({}), json!(1))["status"],
        "err"
    );
    // An issue answer with no id; a failure with no reason.
    let out = later(act, json!({}), json!("created"), state.clone());
    assert_eq!(out["done"]["identifier"], Value::Null);
    let out = later(act_failed, json!({}), Value::Null, state);
    assert_eq!(out["done"]["failed"][0], "Filing the issue: ");
}

#[test]
fn normalises_and_dedupes() {
    let mut alert = parse(ALERTMANAGER);
    alert["alerts"][0]["labels"]["service"] = json!("latency");
    alert["alerts"][0]["annotations"] = json!({});
    let incident = Incident::from_event("alert.firing", &alert).unwrap();
    assert_eq!(
        (incident.service.as_str(), incident.title.as_str()),
        ("latency", "HighRequestLatency")
    );
    let mut dd = parse(DATADOG);
    dd["tags"] = json!("env:prod");
    let incident = Incident::from_event("monitor.triggered", &dd).unwrap();
    assert_eq!(incident.service, "checkout");
    dd["scope"] = json!("env:prod");
    let incident = Incident::from_event("monitor.triggered", &dd).unwrap();
    assert_eq!(incident.service, "");
    assert_eq!(incident::tag("a:1, b:2", "b").as_deref(), Some("2"));
    assert_eq!(incident::tag("nothing", "b"), None);
    let row = |title: &str, status: &str| IssueRow {
        id: "i".into(),
        identifier: "OPS-1".into(),
        title: title.into(),
        status: status.into(),
    };
    let rows = [
        row("x [K]", "completed"),
        row("y [K2]", "ongoing"),
        row("z [K]", "blocked"),
    ];
    assert_eq!(incident::open_duplicate(&rows, "K").unwrap().title, "z [K]");
    assert_eq!(incident::open_duplicate(&rows[..2], "K"), None);
    let state = State {
        hypothesis: RootCause::default(),
        priority: "high".into(),
        ..State::default()
    };
    assert_eq!(
        state.description(),
        "**high alert** from Sentry on `` (): \n\n\n\n**Hypothesis:** \n\n**Alert:**\n- "
    );
    assert_eq!(incident::event_text("abc"), "abc");
    assert_eq!(Action::Announce.label(), "Posting to Discord");
}

#[test]
fn routes_through_the_component() {
    let request = ToolRequest {
        tool: "start".into(),
        body: json!({"run": {"id": "r", "input": {"event": "push"}, "settings": {}}, "step": "start", "result": {}, "state": null}).to_string(),
        ..ToolRequest::default()
    };
    let response = IncidentToFix::call_tool(request).unwrap();
    let out: Value = serde_json::from_str(&response.structured.unwrap()).unwrap();
    assert_eq!(out["status"], "err");
    assert!(MANIFEST.contains("\"name\": \"incident-to-fix\""));
    for (example, fixture) in [
        (EX_SENTRY_CREATED, SENTRY_CREATED),
        (EX_SENTRY_REGRESSED, SENTRY_REGRESSED),
        (EX_SENTRY_ESCALATING, SENTRY_ESCALATING),
        (EX_DATADOG, DATADOG),
        (EX_ALERTMANAGER, ALERTMANAGER),
        (EX_PAGERDUTY, PAGERDUTY),
    ] {
        assert_eq!(parse(example)["payload"], parse(fixture));
    }
}
