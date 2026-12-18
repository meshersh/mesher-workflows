// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! `spec-to-agentrq`: a spec becomes an AgentRQ project with milestones and
//! issues (with their blockers), and the issues nothing blocks go to agents.
//!
//! A run starts by hand with `{"spec": "…"}` or `{"panoDocId": "…"}`. The
//! model turns the spec into a plan; with `/review/required` (or the input's
//! `review`) the run waits for the event `approve` before it changes
//! anything. Then it files the plan one AgentRQ call per step: the project,
//! each milestone, each issue, each blocker, and an `issue workOn` in
//! `/dispatch/workspaceId` for every issue nothing blocks. A call that fails
//! is noted and the run goes on; only a project it cannot create stops it.

// A step function takes its Step by value: that is the SDK's StepFn.
#![allow(clippy::needless_pass_by_value)]

mod plan;

use mesher_sdk::workflow::{self, Failure, Next, Step, StepFn, StepResult};
use mesher_sdk::{Connector, ConnectorError, ToolRequest, ToolResponse};
use mesher_workflow_kit::agentrq::{self, NewIssue};
use mesher_workflow_kit::{CallExt, Settings, llm, text};
use serde::Deserialize;
use serde_json::{Value, json};

use plan::{Filed, Op, Plan, Progress};

mesher_sdk::manifest!("manifest.json");

/// The workflow's name, as its messages are signed.
const NAME: &str = "spec-to-agentrq";

/// AgentRQ makes at most 10 tasks a minute per account, and each
/// `issue workOn` makes one: the run pauses a minute after this many.
const TASKS_PER_MINUTE: usize = 10;

/// How long a pause for the rate limit lasts.
const PAUSE_SECS: u64 = 61;

/// The workflow.
#[derive(Debug)]
pub struct SpecToAgentrq;

/// The step functions the manifest names.
const STEPS: &[(&str, StepFn)] = &[
    ("start", start),
    ("draft", draft),
    ("planned", planned),
    ("approved", approved),
    ("rejected", rejected),
    ("apply", apply),
    ("op_failed", op_failed),
    ("resume", resume),
];

impl Connector for SpecToAgentrq {
    fn call_tool(request: ToolRequest) -> Result<ToolResponse, ConnectorError> {
        workflow::route(&request, STEPS)
    }
}

mesher_sdk::export_connector!(SpecToAgentrq);

/// What a run is started with.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Input {
    #[serde(default)]
    spec: Option<String>,
    #[serde(default)]
    pano_doc_id: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    review: Option<bool>,
}

/// The state while the plan is being made.
#[derive(Debug, Default, serde::Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Drafting {
    title: Option<String>,
    review: Option<bool>,
}

/// Reads the input, then has the model plan the spec, or reads the Pano doc
/// first.
fn start(step: Step) -> StepResult {
    let input: Input = serde_json::from_value(step.run.input.clone())
        .map_err(|err| Failure::new(format!("the input: {err}")))?;
    let settings = Settings::of(&step);
    let state = json!(Drafting {
        title: input.title.clone(),
        review: input.review,
    });
    match (
        input.spec.filter(|s| !s.trim().is_empty()),
        input.pano_doc_id,
    ) {
        (Some(spec), _) => {
            let (call, note) = plan_call(&settings, &spec, input.title.as_deref())?;
            Ok(Next::new()
                .call_to(call, "planned")
                .state(state)
                .summary(format!("Planning a spec of {} bytes{note}", spec.len())))
        }
        (None, Some(id)) => Ok(Next::new()
            .call_to(agentrq::pano_read(&id), "draft")
            .state(state)
            .summary("Reading the spec from Pano")),
        (None, None) => Err(Failure::new("the input needs a spec or a panoDocId")
            .summary("Stopped: give a spec or a panoDocId")),
    }
}

/// Has the model plan the spec the Pano doc holds.
fn draft(step: Step) -> StepResult {
    let doc = agentrq::markdown_of(&agentrq::parse(&step.result)?);
    let drafting: Drafting = step.state_as()?;
    let settings = Settings::of(&step);
    let (call, note) = plan_call(&settings, &doc, drafting.title.as_deref())?;
    Ok(Next::new()
        .call_to(call, "planned")
        .state(step.state)
        .summary(format!(
            "Planning a spec of {} bytes from Pano{note}",
            doc.len()
        )))
}

/// The model call that plans `spec`, and a note when the spec was cut.
fn plan_call(
    settings: &Settings<'_>,
    spec: &str,
    title: Option<&str>,
) -> Result<(mesher_workflow_kit::Call, String), Failure> {
    let max_issues = max_issues(settings)?;
    let cut = text::head(spec, settings.max_bytes()?);
    let system = format!(
        "You turn a software spec into an AgentRQ project plan. Name the project, list its \
         milestones in order, and split the work into at most {max_issues} issues. Each issue \
         is a self-contained piece an AI coding agent can finish in one pull request: a short \
         title, a description with what to do and how to tell it is done, a milestone from \
         your list (or \"\"), a priority (urgent, high, medium or low), and the keys of the \
         issues it must wait for in blockedBy. Give each issue a short key such as A1."
    );
    let prompt = match title {
        Some(title) => format!("Project title: {title}\n\n{}", cut.text),
        None => cut.text.clone(),
    };
    let call = llm::request(
        settings,
        &llm::Prompt::new(system, prompt).json("plan", plan::schema()),
    )?;
    Ok((call, cut.note("spec")))
}

fn max_issues(settings: &Settings<'_>) -> Result<usize, Failure> {
    settings.or("/limits/maxIssues", plan::MAX_ISSUES)
}

/// Reads the plan; waits for approval, or starts filing it.
fn planned(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let mut plan: Plan = serde_json::from_value(llm::parse_json(&step.result)?).map_err(|err| {
        Failure::new(format!("the plan: {err}")).summary("The model's plan did not fit")
    })?;
    if plan.project.name.trim().is_empty() || plan.issues.is_empty() {
        return Err(Failure::new("the plan has no project name or no issues")
            .summary("The model's plan was empty; nothing was created"));
    }
    let dropped = plan.tidy(max_issues(&settings)?);
    let progress = Progress {
        plan,
        dropped_issues: dropped.issues,
        dropped_blockers: dropped.blockers,
        ..Progress::default()
    };
    let drafting: Drafting = step.state_as()?;
    let review = match drafting.review {
        Some(review) => review,
        None => settings.or("/review/required", false)?,
    };
    if review {
        let minutes: u64 = settings.or("/review/timeoutMinutes", 45)?;
        let planned = progress.plan.issues.len();
        return Ok(Next::new()
            .wait("approve", "approved")
            .timeout(minutes * 60)
            .catch("rejected")
            .state(json!(progress))
            .summary(format!(
                "Planned {planned} issues; waiting for the event approve"
            )));
    }
    first_op(&settings, progress)
}

/// What the event `approve` carries.
#[derive(Debug, Deserialize)]
struct Approval {
    #[serde(default = "yes")]
    approved: bool,
}

fn yes() -> bool {
    true
}

/// The person answered: file the plan, or stop.
fn approved(step: Step) -> StepResult {
    let approval: Approval = match &step.result {
        Value::Null => Approval { approved: true },
        other => serde_json::from_value(other.clone())
            .map_err(|err| Failure::new(format!("the approve event: {err}")))?,
    };
    let progress: Progress = step.state_as()?;
    if !approval.approved {
        return Ok(Next::done(json!({"approved": false}))
            .summary("The plan was turned down; nothing was created"));
    }
    first_op(&Settings::of(&step), progress)
}

/// No answer in time.
#[allow(clippy::unnecessary_wraps)]
fn rejected(step: Step) -> StepResult {
    Ok(Next::done(json!({"approved": false, "reason": step.error}))
        .summary("No approval came in time; nothing was created"))
}

fn first_op(settings: &Settings<'_>, progress: Progress) -> StepResult {
    next_op(settings, progress, 0)
}

/// An AgentRQ call answered: notes what it made, then makes the next.
fn apply(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let mut progress: Progress = step.state_as()?;
    let ops = progress.plan.ops(dispatch(&settings)?.is_some());
    let op = ops[progress.cursor].clone();
    let answer = agentrq::parse(&step.result)?;
    match op {
        Op::Project => {
            let id = agentrq::id_of(&answer).ok_or_else(|| {
                Failure::new("project create answered no id")
                    .summary("AgentRQ made no project; nothing else was created")
            })?;
            progress.project_id = Some(id);
        }
        Op::Milestone(index) => match agentrq::id_of(&answer) {
            Some(id) => {
                let name = progress.plan.milestones[index].clone();
                progress.milestones.insert(name, id);
            }
            None => progress.failed.push(format!("milestone {index}: no id")),
        },
        Op::Issue(index) => {
            let key = progress.plan.issues[index].key.clone();
            match agentrq::id_of(&answer) {
                Some(id) => {
                    let identifier = agentrq::identifier_of(&answer).unwrap_or_else(|| id.clone());
                    progress.issues.insert(key, Filed { id, identifier });
                }
                None => progress.failed.push(format!("issue {key}: no id")),
            }
        }
        Op::Blocker(..) => progress.blockers += 1,
        Op::Dispatch(key) => progress.dispatched.push(key),
    }
    let cursor = progress.cursor + 1;
    next_op(&settings, progress, cursor)
}

/// An AgentRQ call failed: stops when it was the project, else notes it
/// and makes the next.
fn op_failed(step: Step) -> StepResult {
    let settings = Settings::of(&step);
    let mut progress: Progress = step.state_as()?;
    let why = step.error.clone().unwrap_or_default();
    if progress.cursor == 0 {
        return Err(Failure::new(format!("project create failed: {why}"))
            .summary("AgentRQ refused the project; nothing was created"));
    }
    progress
        .failed
        .push(format!("call {}: {why}", progress.cursor));
    let cursor = progress.cursor + 1;
    next_op(&settings, progress, cursor)
}

/// After a pause: makes the op the run paused before.
fn resume(step: Step) -> StepResult {
    let progress: Progress = step.state_as()?;
    let cursor = progress.cursor;
    next_op(&Settings::of(&step), progress, cursor)
}

/// The workspace to dispatch to: `/dispatch/workspaceId`, unless
/// `/dispatch/enabled` (on by default) is off.
fn dispatch(settings: &Settings<'_>) -> Result<Option<String>, Failure> {
    let workspace: Option<String> = settings.get("/dispatch/workspaceId")?;
    let enabled: bool = settings.or("/dispatch/enabled", true)?;
    Ok(workspace.filter(|_| enabled))
}

/// Makes the first op from `from` on that can be made (a blocker or a
/// dispatch of an issue that was not filed cannot), or ends the run.
fn next_op(settings: &Settings<'_>, mut progress: Progress, from: usize) -> StepResult {
    let workspace = dispatch(settings)?;
    let ops = progress.plan.ops(workspace.is_some());
    let team: Option<String> = settings.get("/agentrq/teamId")?;
    let project = progress.project_id.clone().unwrap_or_default();
    for (index, op) in ops.iter().enumerate().skip(from) {
        let id = |key: &str| progress.issues.get(key).map(|filed| filed.id.clone());
        let call = match op {
            Op::Project => Some(agentrq::project_create(
                &progress.plan.project.name,
                &progress.plan.project.summary,
                team.as_deref(),
            )),
            Op::Milestone(i) => Some(agentrq::project_add_milestone(
                &project,
                &progress.plan.milestones[*i],
            )),
            Op::Issue(i) => {
                let issue = &progress.plan.issues[*i];
                let description = agentrq::signed(&issue.description, NAME);
                Some(agentrq::issue_create(&NewIssue {
                    project_id: &project,
                    title: &issue.title,
                    description: &description,
                    priority: Some(&issue.priority),
                    milestone_id: progress
                        .milestones
                        .get(&issue.milestone)
                        .map(String::as_str),
                }))
            }
            Op::Blocker(issue, blocker) => id(issue)
                .zip(id(blocker))
                .map(|(issue, blocker)| agentrq::issue_add_blocker(&issue, &blocker)),
            Op::Dispatch(key) => id(key)
                .zip(workspace.clone())
                .map(|(issue, ws)| agentrq::issue_work_on(&issue, &ws)),
        };
        if let Some(call) = call {
            progress.cursor = index;
            if matches!(op, Op::Dispatch(_)) {
                if progress.since_pause == TASKS_PER_MINUTE {
                    progress.since_pause = 0;
                    return Ok(Next::new()
                        .sleep(PAUSE_SECS, "resume")
                        .state(json!(progress))
                        .summary("Pausing a minute: AgentRQ makes 10 tasks a minute"));
                }
                progress.since_pause += 1;
            }
            let line = format!("Step {} of {}: {}", index + 1, ops.len(), label(op));
            return Ok(Next::new()
                .call_to(call, "apply")
                .catch("op_failed")
                .state(json!(progress))
                .summary(line));
        }
    }
    Ok(Next::done(progress.outcome()).summary(progress.summary()))
}

/// What an op does, for a summary.
fn label(op: &Op) -> &'static str {
    match op {
        Op::Project => "creating the project",
        Op::Milestone(_) => "adding a milestone",
        Op::Issue(_) => "filing an issue",
        Op::Blocker(..) => "linking a blocker",
        Op::Dispatch(_) => "dispatching an issue to an agent",
    }
}

#[cfg(test)]
mod tests;
