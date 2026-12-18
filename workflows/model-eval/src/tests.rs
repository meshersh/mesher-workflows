// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use eval::{Case, Outcome};
use mesher_workflow_kit::testing::{self, Ran};

const ANTHROPIC: &str = include_str!("../fixtures/anthropic-answer.json");
const OPENAI: &str = include_str!("../fixtures/openai-answer.json");
const VERTEX: &str = include_str!("../fixtures/google-vertex-key-answer.json");
const PASS: &str = include_str!("../fixtures/typesafe-jev-check-pass.json");
const FAIL: &str = include_str!("../fixtures/typesafe-jev-check-fail.json");
const SUITE_DOC: &str = include_str!("../fixtures/agentrq-pano-read-suite.json");
const RESULTS_DOC: &str = include_str!("../fixtures/agentrq-pano-read-results.json");
const SAVE: &str = include_str!("../fixtures/agentrq-pano-save.json");
const CREATE: &str = include_str!("../fixtures/agentrq-issue-create.json");
const EX_INLINE: &str = include_str!("../examples/inline-suite.json");
const EX_PANO: &str = include_str!("../examples/pano-suite.json");

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn three() -> Value {
    json!([{"provider": "anthropic"}, {"provider": "openai", "model": "gpt-5.5"}, {"provider": "google-vertex-key"}])
}

fn settings() -> Value {
    json!({
        "providers": three(),
        "agentrq": {"projectId": "<AgentRQ project id>"}
    })
}

/// Connectors that answer with the fixtures. Vertex says "Lyon", which the
/// judge fails; `fail` names tools that fail once.
#[derive(Default)]
struct Fake {
    calls: Vec<(String, String, Value)>,
    fail: Vec<&'static str>,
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
            "createMessage" => ANTHROPIC,
            "createResponse" => OPENAI,
            "generateContent" => VERTEX,
            "check" if input["state"]["answer"] == "Lyon." => FAIL,
            "check" => PASS,
            "pano.read" if input["payload"]["id"] == "<results doc>" => RESULTS_DOC,
            "pano.read" => SUITE_DOC,
            "pano.save" => SAVE,
            _ => CREATE,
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

    fn inputs_of(&self, what: &str) -> Vec<&Value> {
        self.calls
            .iter()
            .filter(|(_, t, i)| Self::name(t, i) == what)
            .map(|(_, _, i)| i)
            .collect()
    }
}

fn last(ran: &[Ran]) -> &Value {
    &ran.last().unwrap().answer
}

#[test]
fn runs_an_inline_suite_against_three_models_and_files_the_regression() {
    let mut fake = Fake::default();
    let ran = fake.run(&parse(EX_INLINE), &settings());
    let out = last(&ran);
    assert_eq!(
        out["summary"],
        "2 cases: anthropic 100%, openai/gpt-5.5 100%, google-vertex-key 0%; 1 regressed, filed EVAL-7"
    );
    assert_eq!(
        fake.tools(),
        [
            "createMessage",
            "check",
            "createResponse",
            "check",
            "generateContent",
            "check",
            "createMessage",
            "check",
            "createResponse",
            "check",
            "generateContent",
            "check",
            "pano.save",
            "issue.create"
        ]
    );
    let asked = &fake.inputs_of("createResponse")[0];
    assert_eq!(asked["model"], "gpt-5.5");
    assert_eq!(asked["prompt"], "What is the capital of France?");
    assert_eq!(asked["maxOutputTokens"], 1000);
    let judged = &fake.inputs_of("check")[0];
    assert_eq!(
        judged["state"],
        json!({"prompt": "What is the capital of France?", "expect": "Paris", "answer": "Paris is the capital of France."})
    );
    let save = &fake.inputs_of("pano.save")[0]["payload"];
    assert_eq!(save["title"], "Model eval");
    assert!(save.get("id").is_none());
    let doc = save["markdown"].as_str().unwrap();
    assert!(doc.contains("2 cases × 3 models"));
    assert!(doc.contains("| google-vertex-key | 0/2 | 0% | — | 0% is below the threshold 80% |"));
    assert!(doc.contains("| openai/gpt-5.5 | 2/2 | 100% | — | ok |"));
    assert!(doc.contains("## google-vertex-key\n\n| Case | Verdict | Judge | Answer |"));
    assert!(doc.contains("| capital | fail | 0.06 | Lyon. |"));
    assert!(doc.contains(
        "```json model-eval\n{\"rates\":{\"anthropic\":1.0,\"google-vertex-key\":0.0,\"openai/gpt-5.5\":1.0}}\n```"
    ));
    let issue = &fake.inputs_of("issue.create")[0]["payload"];
    assert_eq!(issue["title"], "Model eval: google-vertex-key regressed");
    assert_eq!(issue["priority"], "high");
    assert_eq!(issue["projectId"], "<AgentRQ project id>");
    let body = issue["description"].as_str().unwrap();
    assert!(body.contains("- **google-vertex-key**: 0% is below the threshold 80% (0/2 passed)"));
    assert!(body.ends_with("The results: /pano/0pAnOrEsLt1"));
    assert_eq!(out["done"]["docId"], "0pAnOrEsLt1");
    assert_eq!(out["done"]["rates"][0]["passed"], 2);
}

#[test]
fn reads_the_suite_and_the_earlier_rates_from_pano() {
    let mut fake = Fake::default();
    let mut s = settings();
    s["providers"] = json!([{"provider": "anthropic"}, {"provider": "openai", "model": "gpt-5.5"}]);
    s["results"] = json!({"panoDocId": "<results doc>", "title": "Nightly eval", "ttlDays": 30});
    s["threshold"] = json!(0.5);
    let ran = fake.run(&parse(EX_PANO), &s);
    assert_eq!(
        last(&ran)["summary"],
        "2 cases: anthropic 100%, openai/gpt-5.5 100%; no regression"
    );
    assert_eq!(
        fake.inputs_of("pano.read")[0]["payload"]["id"],
        "<Pano doc id>"
    );
    assert_eq!(
        fake.inputs_of("pano.read")[1]["payload"]["id"],
        "<results doc>"
    );
    let save = &fake.inputs_of("pano.save")[0]["payload"];
    assert_eq!(
        (
            &save["id"],
            &save["version"],
            &save["title"],
            &save["ttlDays"]
        ),
        (
            &json!("<results doc>"),
            &json!(7),
            &json!("Nightly eval"),
            &json!(30)
        )
    );
    // The earlier rate is shown; openai/gpt-5.5 had none.
    let doc = save["markdown"].as_str().unwrap();
    assert!(doc.contains("| anthropic | 2/2 | 100% | 100% | ok |"));
    assert!(doc.contains("| openai/gpt-5.5 | 2/2 | 100% | — | ok |"));
    assert!(!fake.tools().contains(&"issue.create".to_owned()));
    // A scheduled run, no input, reads /suite/panoDocId; a drop from the
    // earlier rate is a regression even above the threshold.
    let mut fake = Fake::default();
    let s = json!({
        "providers": [{"provider": "google-vertex-key"}],
        "suite": {"panoDocId": "<suite doc>"},
        "results": {"panoDocId": "<results doc>"},
        "threshold": 0,
        "agentrq": {"projectId": "<p>"}
    });
    let ran = fake.run(&json!({}), &s);
    assert_eq!(
        last(&ran)["summary"],
        "2 cases: google-vertex-key 0%; 1 regressed, filed EVAL-7"
    );
    let issue = &fake.inputs_of("issue.create")[0]["payload"];
    assert!(
        issue["description"]
            .as_str()
            .unwrap()
            .contains("0% dropped from 100%")
    );
}

#[test]
fn failures_are_noted_and_the_run_goes_on() {
    let mut fake = Fake {
        fail: vec!["createMessage", "check", "pano.save", "issue.create"],
        ..Fake::default()
    };
    let mut s = settings();
    s["providers"] = json!([{"provider": "anthropic"}]);
    let ran = fake.run(&parse(EX_INLINE), &s);
    let out = last(&ran);
    assert_eq!(
        out["summary"],
        "2 cases: anthropic 0%; 1 regressed, not filed; 2 steps failed"
    );
    assert_eq!(
        out["done"]["failed"],
        json!([
            "Saving the results: pano.save failed",
            "Filing the issue: issue.create failed"
        ])
    );
    // The issue says the doc was not saved.
    let body = fake.inputs_of("issue.create")[0]["payload"]["description"].clone();
    assert!(
        body.as_str()
            .unwrap()
            .ends_with("The results doc could not be saved.")
    );
    // A failed read of the results doc makes a new one.
    let mut fake = Fake {
        fail: vec!["pano.read"],
        ..Fake::default()
    };
    let mut s = settings();
    s["providers"] = json!([{"provider": "anthropic"}]);
    s["results"] = json!({"panoDocId": "<results doc>"});
    let ran = fake.run(&parse(EX_INLINE), &s);
    assert_eq!(
        last(&ran)["done"]["failed"][0],
        "Reading the results doc: pano.read failed"
    );
    assert!(
        fake.inputs_of("pano.save")[0]["payload"]
            .get("id")
            .is_none()
    );
}

#[test]
fn a_refusal_fails_the_case_and_a_long_suite_is_cut() {
    // A refused answer is a failed case, not judged.
    let refused = json!({"stopReason": "refusal", "text": ""});
    let state = State {
        cases: vec![Case {
            id: "c".into(),
            prompt: "p".into(),
            expect: "e".into(),
        }],
        targets: vec![Target {
            provider: "anthropic".into(),
            model: None,
        }],
        ..State::default()
    };
    let out = testing::run(
        answered,
        testing::later("answered", json!({}), settings(), refused, json!(state)),
    );
    assert_eq!(out["calls"][0]["input"]["action"], "save");
    assert_eq!(
        out["state"]["outcomes"][0]["note"],
        "no answer: the model declined to answer"
    );
    // 50 cases × 3 models: 15 cases fit.
    let cases: Vec<Value> = (0..50)
        .map(|i| json!({"id": format!("c{i}"), "prompt": "What is the capital of France?", "expect": "Paris"}))
        .collect();
    let mut fake = Fake::default();
    let ran = fake.run(&json!({"cases": cases}), &settings());
    assert!(
        last(&ran)["summary"]
            .as_str()
            .unwrap()
            .ends_with("; 1 regressed, filed EVAL-7; 35 cases left out")
    );
    let doc = fake.inputs_of("pano.save")[0]["payload"]["markdown"].clone();
    assert!(doc.as_str().unwrap().contains("15 cases × 3 models"));
    assert!(
        doc.as_str()
            .unwrap()
            .contains("35 more cases were left out")
    );
    assert!(ran.len() <= testing::MAX_STEPS);
}

#[test]
fn refuses_what_it_cannot_read() {
    let start_with = |input: Value, s: Value| testing::run(start, testing::step("start", input, s));
    assert_eq!(
        start_with(json!({}), settings())["summary"],
        "Stopped: give cases or a panoDocId, or set /suite/panoDocId"
    );
    assert_eq!(
        start_with(json!({"cases": []}), settings())["summary"],
        "Stopped: the suite in the input has no cases"
    );
    assert_eq!(
        start_with(json!({"cases": 1}), settings())["summary"],
        "Stopped: the suite in the input does not fit"
    );
    assert_eq!(
        start_with(json!({"cases": [{"id": "x", "prompt": "p"}]}), settings())["summary"],
        "Stopped: the case \"x\" in the input needs an id, a prompt and an expect"
    );
    let s = json!({"providers": []});
    assert_eq!(
        start_with(parse(EX_INLINE), s)["summary"],
        "Stopped: /providers names no model"
    );
    let s = json!({"providers": [{"provider": "google-vertex"}]});
    assert_eq!(
        start_with(parse(EX_INLINE), s)["summary"],
        "Stopped: \"google-vertex\" is not a provider this workflow runs"
    );
    for bad in [
        json!({"providers": 1}),
        json!({"suite": {"panoDocId": 1}}),
        json!({"results": {"panoDocId": 1}}),
        json!({"eval": {"system": 1}}),
        json!({"eval": {"maxOutput": "x"}}),
    ] {
        let input = if bad.get("suite").is_some() {
            json!({})
        } else {
            parse(EX_INLINE)
        };
        assert_eq!(start_with(input, bad)["status"], "err");
    }
    // The default model is Claude.
    let out = start_with(parse(EX_INLINE), json!({}));
    assert_eq!(out["calls"][0]["connector"], "anthropic");
}

#[test]
fn reads_suites_from_markdown() {
    let suite = Suite::from_markdown(
        "# S\n\n```json\n{\"other\": 1}\n```\n\n```json\n{\"cases\": [{\"id\": \"a\", \"prompt\": \"p\", \"expect\": \"e\"}]}\n```",
    )
    .unwrap();
    assert_eq!(suite.cases[0].id, "a");
    let whole = Suite::from_markdown(
        "{\"cases\": [{\"id\": \"b\", \"prompt\": \"p\", \"expect\": \"e\"}]}",
    )
    .unwrap();
    assert_eq!(whole.cases[0].id, "b");
    assert_eq!(
        Suite::from_markdown("# Nothing\n\n```json")
            .unwrap_err()
            .message(),
        "the Pano doc has no suite"
    );
    assert!(Suite::from_markdown("```json\n{\"cases\": []}").is_err());
    assert_eq!(
        eval::stored_rates("no rates"),
        std::collections::BTreeMap::new()
    );
    assert_eq!(
        eval::stored_rates("```json model-eval\n{\"rates\": {\"a\": 0.5}}\n```")["a"],
        0.5
    );
    assert_eq!(eval::percent(0.125), "12%");
}

#[test]
#[allow(clippy::too_many_lines)]
fn bad_answers_stop_a_step() {
    let later = |f: StepFn, settings: Value, result: Value, state: Value| {
        testing::run(f, testing::later("x", json!({}), settings, result, state))
    };
    let one = State {
        cases: vec![Case {
            id: "c".into(),
            prompt: "p".into(),
            expect: "e".into(),
        }],
        targets: vec![Target {
            provider: "anthropic".into(),
            model: None,
        }],
        ..State::default()
    };
    let state = json!(one);
    let error = json!({"isError": true});
    for f in [
        suite_read as StepFn,
        previous_read,
        answered,
        answer_failed,
        judged,
        judge_failed,
        saved,
        save_failed,
        filed,
        file_failed,
    ] {
        assert_eq!(later(f, settings(), json!({}), json!(1))["status"], "err");
    }
    assert_eq!(
        later(suite_read, settings(), error.clone(), state.clone())["status"],
        "err"
    );
    assert_eq!(
        later(suite_read, settings(), json!("# No suite"), state.clone())["summary"],
        "Stopped: the Pano doc has no ```json block with cases"
    );
    assert_eq!(
        later(previous_read, settings(), error.clone(), state.clone())["status"],
        "err"
    );
    assert_eq!(
        later(saved, settings(), error.clone(), state.clone())["status"],
        "err"
    );
    assert_eq!(
        later(filed, settings(), error, state.clone())["status"],
        "err"
    );
    let bad_decide = json!({"decide": {"provider": "x"}});
    assert_eq!(
        later(answered, bad_decide, parse(ANTHROPIC), state.clone())["status"],
        "err"
    );
    assert_eq!(
        later(judged, settings(), json!({}), state.clone())["status"],
        "err"
    );
    // A verdict with no answer noted still moves on.
    let out = later(judged, settings(), parse(PASS), state.clone());
    assert_eq!(out["calls"][0]["tool"], "pano");
    let s = json!({"eval": {"passAt": "x"}});
    assert_eq!(
        later(judged, s, parse(PASS), state.clone())["status"],
        "err"
    );
    // Bad settings when saving and filing.
    let mut done = one.clone();
    done.cursor = 1;
    let done = json!(done);
    for bad in [
        json!({"threshold": "x"}),
        json!({"maxDrop": "x"}),
        json!({"results": {"title": 1}}),
        json!({"results": {"ttlDays": "x"}}),
    ] {
        assert_eq!(
            later(judge_failed, bad, Value::Null, done.clone())["status"],
            "err"
        );
    }
    for f in [saved as StepFn, save_failed, filed, file_failed] {
        let bad = json!({"threshold": "x"});
        assert_eq!(later(f, bad, parse(SAVE), done.clone())["status"], "err");
    }
    // A regression with no project, or a bad title.
    assert_eq!(
        later(save_failed, json!({}), Value::Null, done.clone())["summary"],
        "Stopped: the setting /agentrq/projectId is not set"
    );
    let s = json!({"agentrq": {"projectId": "<p>"}, "results": {"title": 1}, "threshold": 0.5});
    let mut lost = one.clone();
    lost.cursor = 1;
    lost.outcomes.push(Outcome {
        case: "c".into(),
        target: "anthropic".into(),
        ..Outcome::default()
    });
    assert_eq!(
        later(save_failed, s, Value::Null, json!(lost))["status"],
        "err"
    );
    // A save answer with no id keeps no doc; an issue answer with no
    // identifier still counts; failures with no reason.
    let out = later(saved, json!({"threshold": 0}), json!("saved"), done.clone());
    assert_eq!(out["done"]["docId"], Value::Null);
    let out = later(filed, json!({}), json!("filed"), done.clone());
    assert_eq!(out["done"]["issue"], "an issue");
    let out = later(filed, json!({}), json!({"id": "i9"}), done.clone());
    assert_eq!(out["done"]["issue"], "i9");
    let out = later(file_failed, json!({}), Value::Null, done.clone());
    assert_eq!(out["done"]["failed"][0], "Filing the issue: ");
    let out = later(answer_failed, json!({}), Value::Null, state.clone());
    assert_eq!(out["state"]["outcomes"][0]["note"], "no answer: ");
    let out = later(
        judge_failed,
        json!({}),
        Value::Null,
        json!(State::default()),
    );
    assert_eq!(out["calls"][0]["tool"], "pano");
    // A target the settings check would refuse stops the next ask.
    let mut odd = one;
    odd.cases.push(odd.cases[0].clone());
    odd.targets[0].provider = "x".into();
    assert_eq!(
        later(judge_failed, json!({}), Value::Null, json!(odd))["status"],
        "err"
    );
}

#[test]
fn routes_through_the_component() {
    let request = ToolRequest {
        tool: "start".into(),
        body: json!({"run": {"id": "r", "input": {}, "settings": {}}, "step": "start", "result": {}, "state": null}).to_string(),
        ..ToolRequest::default()
    };
    let response = ModelEval::call_tool(request).unwrap();
    let out: Value = serde_json::from_str(&response.structured.unwrap()).unwrap();
    assert_eq!(out["status"], "err");
    assert!(MANIFEST.contains("\"name\": \"model-eval\""));
    let inline = Suite::from_value(&parse(EX_INLINE), "x").unwrap();
    let doc: Value = parse(parse(SUITE_DOC).as_str().unwrap());
    let from_doc = Suite::from_markdown(doc["markdown"].as_str().unwrap()).unwrap();
    assert_eq!(inline, from_doc);
}
