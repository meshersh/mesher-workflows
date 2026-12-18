// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! Steps for unit tests: what the host would hand a step function, and what
//! the host would read back. [`simulate`] plays a whole run, with the
//! connectors' answers and the events a test gives it.

use std::collections::VecDeque;

use mesher_sdk::workflow::{Step, StepFn, answer};
use serde_json::{Map, Value, json};

/// The most steps a run takes, as the host counts them.
pub const MAX_STEPS: usize = 100;

/// The most calls one step may ask for.
pub const MAX_CALLS_PER_STEP: usize = 16;

/// The start step `name` of a run with `input` and `settings`: its result
/// is the input, and there is no state yet.
///
/// # Panics
///
/// Never: the body always fits a [`Step`].
#[must_use]
pub fn step(name: &str, input: Value, settings: Value) -> Step {
    later(name, input.clone(), settings, input, Value::Null)
}

/// The step `name` of a run with `input` and `settings`, on the ok path:
/// the call before answered `result`, and the step before passed `state`.
///
/// # Panics
///
/// Never: the body always fits a [`Step`].
#[must_use]
pub fn later(name: &str, input: Value, settings: Value, result: Value, state: Value) -> Step {
    build(name, input, settings, result, None, state)
}

/// The step `name` on the error path: the call before failed with `error`.
///
/// # Panics
///
/// Never: the body always fits a [`Step`].
#[must_use]
pub fn failed(name: &str, input: Value, settings: Value, error: &str, state: Value) -> Step {
    build(name, input, settings, Value::Null, Some(error), state)
}

/// Runs `step` with `f` and answers as the host reads it: `status`,
/// `calls`, `wait`, `done`, `state`, `message` and `summary`.
#[must_use]
pub fn run(f: StepFn, step: Step) -> Value {
    answer(f(step))
}

/// One step a simulated run took.
#[derive(Debug, Clone, PartialEq)]
pub struct Ran {
    /// The step's name.
    pub step: String,
    /// What it answered, as [`run`] gives it.
    pub answer: Value,
}

/// Plays a run of the workflow `steps` from `start`, as the host would:
/// each call a step asks for is answered by `call(connector, tool, input)`,
/// and goes to its `then` step, or on `Err` to its `catch` step (a branch
/// without one ends there, failed); a wait gets `event(name)`, or its
/// `catch` step when that is `None`; a sleep goes on at once.
///
/// # Panics
///
/// When a step is not in `steps`, asks for more than
/// [`MAX_CALLS_PER_STEP`] calls, or the run takes more than [`MAX_STEPS`]
/// steps: the host would refuse each.
pub fn simulate(
    steps: &[(&str, StepFn)],
    start: &str,
    input: &Value,
    settings: &Value,
    call: &mut dyn FnMut(&str, &str, &Value) -> Result<Value, String>,
    event: &mut dyn FnMut(&str) -> Option<Value>,
) -> Vec<Ran> {
    let mut queue = VecDeque::from([(start.to_owned(), input.clone(), None, Value::Null)]);
    let mut ran = Vec::new();
    while let Some((name, result, error, state)) = queue.pop_front() {
        assert!(ran.len() < MAX_STEPS);
        let (_, f) = steps
            .iter()
            .find(|(step, _)| *step == name)
            .expect("every step the run reaches is in the list");
        let step = build(
            &name,
            input.clone(),
            settings.clone(),
            result,
            error.as_deref(),
            state,
        );
        let out = run(*f, step);
        let calls = out["calls"].as_array().cloned().unwrap_or_default();
        assert!(calls.len() <= MAX_CALLS_PER_STEP);
        let text = |value: &Value, key: &str| value[key].as_str().map(str::to_owned);
        for c in &calls {
            let then = text(c, "then").unwrap_or_default();
            let tool = (
                text(c, "connector").unwrap_or_default(),
                text(c, "tool").unwrap_or_default(),
            );
            match call(&tool.0, &tool.1, &c["input"]) {
                Ok(answer) => queue.push_back((then, answer, None, out["state"].clone())),
                Err(why) => {
                    if let Some(catch) = text(c, "catch") {
                        queue.push_back((catch, Value::Null, Some(why), out["state"].clone()));
                    }
                }
            }
        }
        let wait = &out["wait"];
        if wait.is_object() {
            let then = text(wait, "then").unwrap_or_default();
            let state = out["state"].clone();
            match text(wait, "event") {
                None => queue.push_back((then, Value::Null, None, state)),
                Some(name) => match event(&name) {
                    Some(payload) => queue.push_back((then, payload, None, state)),
                    None => {
                        if let Some(catch) = text(wait, "catch") {
                            let why = Some("the wait timed out".to_owned());
                            queue.push_back((catch, Value::Null, why, state));
                        }
                    }
                },
            }
        }
        ran.push(Ran {
            step: name,
            answer: out,
        });
    }
    ran
}

fn build(
    name: &str,
    input: Value,
    settings: Value,
    result: Value,
    error: Option<&str>,
    state: Value,
) -> Step {
    let mut run = Map::new();
    run.insert("id".into(), json!("run-1"));
    run.insert("input".into(), input);
    run.insert("settings".into(), settings);
    let mut body = Map::new();
    body.insert("run".into(), Value::Object(run));
    body.insert("step".into(), json!(name));
    body.insert("result".into(), result);
    body.insert("error".into(), json!(error));
    body.insert("state".into(), state);
    serde_json::from_value(Value::Object(body)).expect("a step body")
}

#[cfg(test)]
mod tests {
    use super::*;
    use mesher_sdk::workflow::{Next, StepResult};

    #[allow(clippy::needless_pass_by_value, clippy::unnecessary_wraps)]
    fn echo(step: Step) -> StepResult {
        Ok(Next::done(json!({
            "step": step.step,
            "result": step.result,
            "error": step.error,
            "state": step.state,
            "settings": step.run.settings,
        })))
    }

    #[allow(clippy::needless_pass_by_value, clippy::unnecessary_wraps)]
    fn fan(step: Step) -> StepResult {
        Ok(Next::new()
            .call("c", "ok", json!({"n": 1}), "echo")
            .call("c", "fails", json!({}), "echo")
            .catch("echo")
            .call("c", "fails", json!({}), "echo")
            .state(json!({"from": step.step})))
    }

    #[allow(clippy::needless_pass_by_value, clippy::unnecessary_wraps)]
    fn waits(step: Step) -> StepResult {
        let next = match step.run.input["mode"].as_str() {
            Some("sleep") => Next::new().sleep(5, "echo"),
            Some("caught") => Next::new().wait("go", "echo").catch("echo"),
            _ => Next::new().wait("go", "echo"),
        };
        Ok(next)
    }

    fn never(_: &str, _: &str, _: &Value) -> Result<Value, String> {
        Err("unused".into())
    }

    fn quiet(_: &str) -> Option<Value> {
        None
    }

    #[test]
    fn simulates_calls_and_their_failures() {
        let steps: &[(&str, StepFn)] = &[("fan", fan), ("echo", echo)];
        let ran = simulate(
            steps,
            "fan",
            &json!({}),
            &json!({}),
            &mut |_, tool, _| {
                if tool == "ok" {
                    Ok(json!("fine"))
                } else {
                    Err("no".into())
                }
            },
            &mut quiet,
        );
        let names: Vec<&str> = ran.iter().map(|r| r.step.as_str()).collect();
        assert_eq!(names, ["fan", "echo", "echo"]);
        assert_eq!(ran[1].answer["done"]["result"], "fine");
        assert_eq!(ran[1].answer["done"]["state"]["from"], "fan");
        assert_eq!(ran[2].answer["done"]["error"], "no");
    }

    #[test]
    fn simulates_waits_and_sleeps() {
        let steps: &[(&str, StepFn)] = &[("waits", waits), ("echo", echo)];
        assert!(never("c", "t", &Value::Null).is_err());
        let ran = simulate(
            steps,
            "waits",
            &json!({}),
            &json!({}),
            &mut never,
            &mut |name| Some(json!({"event": name})),
        );
        assert_eq!(ran[1].answer["done"]["result"]["event"], "go");
        let ran = simulate(
            steps,
            "waits",
            &json!({"mode": "sleep"}),
            &json!({}),
            &mut never,
            &mut quiet,
        );
        assert_eq!(ran[1].answer["done"]["result"], Value::Null);
        let ran = simulate(
            steps,
            "waits",
            &json!({"mode": "caught"}),
            &json!({}),
            &mut never,
            &mut quiet,
        );
        assert_eq!(ran[1].answer["done"]["error"], "the wait timed out");
        let ran = simulate(
            steps,
            "waits",
            &json!({}),
            &json!({}),
            &mut never,
            &mut quiet,
        );
        assert_eq!(ran.len(), 1);
    }

    #[test]
    fn builds_each_kind_of_step() {
        let out = run(echo, step("start", json!({"a": 1}), json!({"s": 1})));
        assert_eq!(out["done"]["result"], json!({"a": 1}));
        assert_eq!(out["done"]["settings"], json!({"s": 1}));
        assert_eq!(out["done"]["state"], Value::Null);
        let out = run(
            echo,
            later("next", json!({}), json!({}), json!(2), json!({"k": 3})),
        );
        assert_eq!(out["done"]["step"], "next");
        assert_eq!(out["done"]["result"], 2);
        assert_eq!(out["done"]["state"]["k"], 3);
        let out = run(
            echo,
            failed("oops", json!({}), json!({}), "boom", json!(null)),
        );
        assert_eq!(out["done"]["error"], "boom");
        assert_eq!(out["done"]["result"], Value::Null);
    }
}
