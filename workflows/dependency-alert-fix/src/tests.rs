// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use alert::{Advice, Kind};
use mesher_workflow_kit::agentrq::IssueRow;
use mesher_workflow_kit::testing::{self, Ran};
use serde_json::Value;

const DEPENDABOT: &str = include_str!("../fixtures/github-dependabot-alert-created.json");
const CODE: &str = include_str!("../fixtures/github-code-scanning-alert.json");
const SECRET: &str = include_str!("../fixtures/github-secret-scanning-alert.json");
const SNYK: &str = include_str!("../fixtures/snyk-project-snapshot.json");
const SEARCH_NONE: &str = include_str!("../fixtures/agentrq-issue-search-none.json");
const SEARCH_OPEN: &str = include_str!("../fixtures/agentrq-issue-search-open.json");
const SCORE: &str = include_str!("../fixtures/typesafe-jev-score.json");
const ADVISORY: &str = include_str!("../fixtures/anthropic-advisory.json");
const CREATE: &str = include_str!("../fixtures/agentrq-issue-create.json");
const WORK_ON: &str = include_str!("../fixtures/agentrq-issue-workon.json");
const EX_DEPENDABOT: &str = include_str!("../examples/dependabot-alert.json");
const EX_CODE: &str = include_str!("../examples/code-scanning-alert.json");
const EX_SECRET: &str = include_str!("../examples/secret-scanning-alert.json");
const EX_SNYK: &str = include_str!("../examples/snyk-issues-found.json");

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn settings() -> Value {
    json!({
        "agentrq": {"projectId": "<AgentRQ project id>"},
        "repos": {"octocat/Hello-World": {"workspaceId": "<AgentRQ workspace id>"}}
    })
}

/// Connectors that answer with the fixtures; `fail` names tools that fail
/// once; `search` is what `issue search` answers, `score` what `score`
/// does.
struct Fake {
    calls: Vec<(String, String, Value)>,
    fail: Vec<&'static str>,
    search: &'static str,
    score: Value,
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            calls: Vec::new(),
            fail: Vec::new(),
            search: SEARCH_NONE,
            score: parse(SCORE),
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
            "issue.search" => parse(self.search),
            "score" => self.score.clone(),
            "createMessage" => parse(ADVISORY),
            "issue.create" => parse(CREATE),
            _ => parse(WORK_ON),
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
fn files_a_dependabot_alert_and_dispatches_the_upgrade() {
    let mut fake = Fake::default();
    let ran = fake.run(&parse(EX_DEPENDABOT), &settings());
    let out = last(&ran);
    assert_eq!(
        out["summary"],
        "high dependabot:octocat/Hello-World#4: filed SEC-42, dispatched to the repository's workspace"
    );
    assert_eq!(
        fake.tools(),
        [
            "issue.search",
            "score",
            "createMessage",
            "issue.create",
            "issue.workOn"
        ]
    );
    assert_eq!(
        fake.input_of("issue.search")["payload"],
        json!({"projectId": "<AgentRQ project id>", "q": "dependabot:octocat/Hello-World#4"})
    );
    let facts = &fake.input_of("score")["state"];
    assert_eq!(facts["scope"], "runtime");
    assert_eq!(facts["fixedVersion"], "4.17.21");
    assert_eq!(facts["subject"], "lodash");
    let prompt = fake.input_of("createMessage")["prompt"].as_str().unwrap();
    assert!(prompt.contains("Scored: 2.4 of 3 (high)"));
    assert!(prompt.contains(
        "Bump `lodash` to 4.17.21 in `frontend/package-lock.json`, run the tests, and open a pull request."
    ));
    let create = &fake.input_of("issue.create")["payload"];
    assert_eq!(create["priority"], "high");
    assert_eq!(
        create["title"],
        "Bump lodash to 4.17.21 in octocat/Hello-World [dependabot:octocat/Hello-World#4]"
    );
    let description = create["description"].as_str().unwrap();
    assert!(description.starts_with(
        "**high dependency alert** in `octocat/Hello-World`: https://github.com/octocat/Hello-World/security/dependabot/4"
    ));
    assert!(description.contains("**Plan:**\n1. Bump lodash"));
    assert!(description.contains("\n3. Run the frontend tests"));
    assert!(description.contains("**Breaking risk:** Low"));
    assert!(description.contains("**Scored** 2.4 of 3 (dispatched from 2.0)."));
    assert!(description.contains("- epss: 0.0118"));
    assert_eq!(
        fake.input_of("issue.workOn")["payload"],
        json!({"issueId": "0iSsUe00042", "workspaceId": "<AgentRQ workspace id>"})
    );
    assert_eq!(
        out["done"]["advice"]["upgradePlan"][2],
        "Run the frontend tests and open a pull request"
    );
}

#[test]
fn below_the_threshold_it_is_filed_low_and_not_dispatched() {
    let mut fake = Fake {
        score: json!({"score": 0.8}),
        ..Fake::default()
    };
    let ran = fake.run(&parse(EX_DEPENDABOT), &settings());
    assert_eq!(
        last(&ran)["summary"],
        "low dependabot:octocat/Hello-World#4: filed SEC-42, not dispatched (scored 0.8, below 2.0)"
    );
    assert_eq!(fake.input_of("issue.create")["payload"]["priority"], "low");
    assert!(!fake.tools().contains(&"issue.workOn".to_owned()));
}

#[test]
fn an_open_issue_ends_the_run() {
    let mut fake = Fake {
        search: SEARCH_OPEN,
        ..Fake::default()
    };
    let ran = fake.run(&parse(EX_DEPENDABOT), &settings());
    assert_eq!(
        last(&ran)["summary"],
        "Skipped: dependabot:octocat/Hello-World#4 is already open as SEC-11"
    );
    assert_eq!(fake.tools(), ["issue.search"]);
}

#[test]
fn reads_code_and_secret_scanning_and_snyk() {
    // Code scanning, critical with a lower threshold: urgent.
    let mut fake = Fake {
        score: json!({"score": 3}),
        ..Fake::default()
    };
    let mut input = parse(EX_CODE);
    input["payload"]["alert"]["rule"]["security_severity_level"] = json!("critical");
    let ran = fake.run(&input, &settings());
    assert_eq!(
        last(&ran)["summary"],
        "urgent code-scanning:octocat/Hello-World#42: filed SEC-42, dispatched to the repository's workspace"
    );
    let create = &fake.input_of("issue.create")["payload"];
    assert_eq!(
        create["title"],
        "Fix Arbitrary file write during zip extraction in octocat/Hello-World [code-scanning:octocat/Hello-World#42]"
    );
    assert!(
        create["description"]
            .as_str()
            .unwrap()
            .contains("**Ask:** Fix the code the alert points at")
    );
    // Code scanning without a security level reads the rule's severity.
    let mut fake = Fake::default();
    fake.run(&parse(EX_CODE), &settings());
    assert_eq!(fake.input_of("score")["state"]["severity"], "error");
    // An active secret is critical; its own project.
    let mut fake = Fake::default();
    let mut s = settings();
    s["repos"]["octocat/Hello-World"]["projectId"] = json!("<security project>");
    let ran = fake.run(&parse(EX_SECRET), &s);
    assert_eq!(
        last(&ran)["summary"],
        "urgent secret-scanning:octocat/Hello-World#42: filed SEC-42, dispatched to the repository's workspace"
    );
    let create = &fake.input_of("issue.create")["payload"];
    assert_eq!(create["projectId"], "<security project>");
    assert_eq!(
        create["title"],
        "Rotate the leaked GitHub Personal Access Token in octocat/Hello-World [secret-scanning:octocat/Hello-World#42]"
    );
    // Snyk: the repo comes from the remote URL; it is not in /repos, so the
    // default workspace takes it.
    let mut fake = Fake::default();
    let mut s = settings();
    s["defaultWorkspaceId"] = json!("<default workspace>");
    let ran = fake.run(&parse(EX_SNYK), &s);
    assert_eq!(
        last(&ran)["summary"],
        "high snyk:npm:ms:20170412@snyk/goof: filed SEC-42, dispatched to the repository's workspace"
    );
    let facts = &fake.input_of("score")["state"];
    assert_eq!(facts["repository"], "snyk/goof");
    assert_eq!(facts["versionsInUse"], "1.0.0");
    assert_eq!(facts["vulnerableVersions"], ">=0.7.1 <2.0.0");
    assert_eq!(
        fake.input_of("issue.create")["payload"]["title"],
        "Bump ms to 2.0.0 in snyk/goof [snyk:npm:ms:20170412@snyk/goof]"
    );
    assert_eq!(
        fake.input_of("issue.workOn")["payload"]["workspaceId"],
        "<default workspace>"
    );
}

#[test]
fn failures_are_noted_and_the_rest_goes_on() {
    let mut fake = Fake {
        fail: vec!["issue.search", "issue.workOn"],
        ..Fake::default()
    };
    let ran = fake.run(&parse(EX_DEPENDABOT), &settings());
    let out = last(&ran);
    assert_eq!(
        out["summary"],
        "high dependabot:octocat/Hello-World#4: filed SEC-42; 2 steps failed"
    );
    assert_eq!(
        out["done"]["failed"],
        json!([
            "Looking for duplicates: issue.search failed",
            "Dispatching it to an agent: issue.workOn failed"
        ])
    );
    // A failed create leaves nothing to dispatch.
    let mut fake = Fake {
        fail: vec!["issue.create"],
        ..Fake::default()
    };
    let ran = fake.run(&parse(EX_DEPENDABOT), &settings());
    assert_eq!(
        last(&ran)["summary"],
        "high dependabot:octocat/Hello-World#4: not filed; 1 steps failed"
    );
}

#[test]
fn refuses_what_it_cannot_read() {
    let start_with = |input: Value, s: Value| testing::run(start, testing::step("start", input, s));
    let out = start_with(json!({"event": "push", "payload": {}}), settings());
    assert_eq!(
        out["summary"],
        "Stopped: \"push\" is not an alert this workflow reads"
    );
    for event in ["dependabot.alert", "security.alert", "issues.found"] {
        let out = start_with(json!({"event": event, "payload": {}}), settings());
        assert_eq!(out["summary"], "Stopped: the alert has no title or id");
    }
    let mut no_number = parse(EX_DEPENDABOT);
    no_number["payload"]["alert"]["number"] = Value::Null;
    assert_eq!(
        start_with(no_number, settings())["summary"],
        "Stopped: the alert has no title or id"
    );
    let out = start_with(parse(EX_DEPENDABOT), json!({}));
    assert_eq!(
        out["summary"],
        "Stopped: the setting /agentrq/projectId is not set"
    );
    let repo = "octocat/Hello-World";
    let bad = json!({"agentrq": {"projectId": "<p>"}, "repos": {repo: {"projectId": 1}}});
    assert_eq!(start_with(parse(EX_DEPENDABOT), bad)["status"], "err");
    let bad = json!({"agentrq": {"projectId": "<p>"}, "repos": {repo: {"workspaceId": 1}}});
    assert_eq!(start_with(parse(EX_DEPENDABOT), bad)["status"], "err");
    let bad = json!({"agentrq": {"projectId": "<p>"}, "defaultWorkspaceId": 1});
    assert_eq!(start_with(parse(EX_DEPENDABOT), bad)["status"], "err");
    // A Snyk project with no GitHub repository goes to the default project.
    let mut snyk = parse(EX_SNYK);
    snyk["payload"]["project"]["remoteRepoUrl"] = Value::Null;
    snyk["payload"]["project"]["name"] = json!("goof");
    let out = start_with(snyk, settings());
    assert_eq!(out["state"]["alert"]["place"], "goof");
    assert_eq!(out["state"]["workspaceId"], Value::Null);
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
    let s = json!({"threshold": "x"});
    assert_eq!(
        later(scored, s, parse(SCORE), state.clone())["status"],
        "err"
    );
    let s = json!({"llm": {"provider": "x"}});
    assert_eq!(
        later(scored, s, parse(SCORE), state.clone())["status"],
        "err"
    );
    assert_eq!(
        later(advised, settings(), parse(ADVISORY), json!(1))["status"],
        "err"
    );
    assert_eq!(
        later(advised, settings(), json!({"text": "no"}), state.clone())["status"],
        "err"
    );
    let out = later(
        advised,
        settings(),
        json!({"json": {"upgradePlan": "x"}}),
        state.clone(),
    );
    assert_eq!(out["summary"], "The model's advisory did not fit");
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
fn normalises_alerts() {
    // A Dependabot alert with no fixed version, scope or EPSS.
    let mut payload = parse(DEPENDABOT);
    payload["alert"]["security_vulnerability"]["first_patched_version"] = Value::Null;
    payload["alert"]["dependency"]["scope"] = Value::Null;
    payload["alert"]["security_advisory"]["epss"] = Value::Null;
    let alert = Alert::from_event("dependabot.alert", &payload).unwrap();
    assert_eq!(alert.scope, "unknown");
    assert!(!alert.details.iter().any(|d| d.starts_with("epss")));
    assert_eq!(alert.facts()["fixedVersion"], "none");
    assert_eq!(
        alert.issue_title(),
        "Mitigate lodash in octocat/Hello-World: Command Injection in lodash [dependabot:octocat/Hello-World#4]"
    );
    assert!(
        alert
            .ask()
            .starts_with("No fixed version of `lodash` exists yet")
    );
    assert!(alert.ask().contains(" in `frontend/package-lock.json`"));
    // A secret that is no longer valid is high; one leaked publicly is
    // critical.
    let mut secret = parse(SECRET);
    secret["alert"]["validity"] = json!("inactive");
    let alert = Alert::from_event("security.alert", &secret).unwrap();
    assert_eq!(
        (alert.kind, alert.severity.as_str()),
        (Kind::Secret, "high")
    );
    assert!(alert.ask().contains("never paste it anywhere"));
    secret["action"] = json!("publicly_leaked");
    let alert = Alert::from_event("security.alert", &secret).unwrap();
    assert_eq!(alert.severity, "critical");
    // Snyk: the issue that matters most, by priority score, else severity;
    // the patched-only fix version.
    let mut snyk = parse(SNYK);
    let mut second = snyk["newIssues"][0].clone();
    second["issueData"]["id"] = json!("npm:other:1");
    second["priority"]["score"] = json!(700);
    second["fixInfo"]["nearestFixedInVersion"] = json!("");
    snyk["newIssues"].as_array_mut().unwrap().push(second);
    let alert = Alert::from_event("issues.found", &snyk).unwrap();
    assert_eq!(alert.key, "snyk:npm:other:1@snyk/goof");
    assert_eq!(alert.fix_version, "2.0.0");
    assert!(
        alert
            .details
            .contains(&"the same test found 1 other new issues".to_owned())
    );
    for issue in snyk["newIssues"].as_array_mut().unwrap() {
        issue["priority"] = Value::Null;
    }
    snyk["newIssues"][0]["issueData"]["severity"] = json!("critical");
    snyk["newIssues"][1]["issueData"]["severity"] = json!("unheard-of");
    let alert = Alert::from_event("issues.found", &snyk).unwrap();
    assert_eq!(alert.key, "snyk:npm:ms:20170412@snyk/goof");
    assert_eq!(alert::snyk_repo("", "acme/api:package.json"), "acme/api");
    assert_eq!(
        alert::snyk_repo("https://github.com/acme/api/", ""),
        "acme/api"
    );
    assert_eq!(alert::snyk_repo("https://gitlab.com/acme/api", "api"), "");
    assert_eq!(alert::snyk_repo("", "/api"), "");
    assert_eq!(alert::snyk_repo("", "acme/"), "");
    // A code scanning alert with no rule title, and an empty advisory.
    let code = parse(CODE);
    let alert = Alert::from_event("security.alert", &code).unwrap();
    assert_eq!(alert.kind, Kind::Code);
    let state = State {
        alert,
        advice: Advice::default(),
        priority: "low".into(),
        ..State::default()
    };
    let description = state.description();
    assert!(!description.contains("**Plan:**"));
    assert!(!description.contains("**Breaking risk:**"));
    assert_eq!(Action::Dispatch.label(), "Dispatching it to an agent");
    let row = |title: &str, status: &str| IssueRow {
        id: "i".into(),
        identifier: "SEC-1".into(),
        title: title.into(),
        status: status.into(),
    };
    let rows = [row("x [K]", "done"), row("z [K]", "backlog")];
    assert_eq!(alert::open_duplicate(&rows, "K").unwrap().title, "z [K]");
    assert_eq!(alert::open_duplicate(&rows[..1], "K"), None);
}

#[test]
fn routes_through_the_component() {
    let request = ToolRequest {
        tool: "start".into(),
        body: json!({"run": {"id": "r", "input": {"event": "push"}, "settings": {}}, "step": "start", "result": {}, "state": null}).to_string(),
        ..ToolRequest::default()
    };
    let response = DependencyAlertFix::call_tool(request).unwrap();
    let out: Value = serde_json::from_str(&response.structured.unwrap()).unwrap();
    assert_eq!(out["status"], "err");
    assert!(MANIFEST.contains("\"name\": \"dependency-alert-fix\""));
    for (example, fixture) in [
        (EX_DEPENDABOT, DEPENDABOT),
        (EX_CODE, CODE),
        (EX_SECRET, SECRET),
        (EX_SNYK, SNYK),
    ] {
        assert_eq!(parse(example)["payload"], parse(fixture));
    }
}
