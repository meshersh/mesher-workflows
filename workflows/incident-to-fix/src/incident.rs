// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! An alert from the sentry, datadog, alertmanager or pagerduty hook, as
//! one shape, and what the run has learned of it.

use std::fmt::Write as _;

use mesher_sdk::workflow::Failure;
use mesher_workflow_kit::agentrq::IssueRow;
use mesher_workflow_kit::text;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The levels an incident is scored on, lowest first.
pub(crate) const LEVELS: [&str; 4] = ["low", "medium", "high", "urgent"];

/// The question it is scored with.
pub(crate) const QUESTION: &str = "How urgent is this production alert for the engineers who \
    own the service: low (cosmetic, no users hurt), medium (some users, a workaround), high \
    (many users or a key path degraded), urgent (an outage, data loss or money lost now)?";

/// What the model is told.
pub(crate) const SYSTEM: &str = "You are the on-call engineer's first responder. From an alert \
    (and the Sentry event, when there is one), write a root-cause hypothesis an AI coding agent \
    can start from: headline, one line; hypothesis, what most likely broke and why, citing the \
    evidence; suspects, the files, services or deploys most likely involved; nextSteps, what to \
    check or change first. Say when the evidence is thin. Do not invent stack frames, files or \
    numbers the alert does not have.";

/// The most bytes of the Sentry event the model reads.
pub(crate) const EVENT_MAX_BYTES: usize = 30_000;

/// Where the alert came from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Source {
    #[default]
    Sentry,
    Datadog,
    Alertmanager,
    Pagerduty,
}

/// An alert, normalised.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Incident {
    pub(crate) source: Source,
    /// The hook's event, such as `issue.regressed`.
    pub(crate) event: String,
    /// What tells this alert from others, and the same alert again: a
    /// Sentry short ID, `dd-<monitor>`, `am-<fingerprint>`, `pd-<incident>`.
    pub(crate) key: String,
    pub(crate) title: String,
    /// The service it is about, the key of `/services`.
    pub(crate) service: String,
    /// What the vendor says of its severity.
    pub(crate) severity: String,
    pub(crate) url: String,
    /// The rest of what the alert says, one fact a line.
    pub(crate) details: Vec<String>,
}

impl Incident {
    /// The incident an event describes.
    pub(crate) fn from_event(event: &str, payload: &Value) -> Result<Self, Failure> {
        let mut incident = match event {
            "issue.created" | "issue.regressed" | "issue.escalating" => {
                Self::sentry(payload.pointer("/data/issue").unwrap_or(&Value::Null))
            }
            "monitor.triggered" => Self::datadog(payload),
            "alert.firing" => {
                Self::alertmanager(payload.pointer("/alerts/0").unwrap_or(&Value::Null))
            }
            "incident.triggered" => {
                Self::pagerduty(payload.pointer("/event/data").unwrap_or(&Value::Null))
            }
            other => {
                return Err(
                    Failure::new(format!("no alert in the event {other:?}")).summary(format!(
                        "Stopped: {other:?} is not an alert this workflow reads"
                    )),
                );
            }
        };
        if incident.title.is_empty() || incident.key.is_empty() || incident.key.ends_with('-') {
            return Err(Failure::new("the payload has no alert title or id")
                .summary("Stopped: the alert has no title or id"));
        }
        event.clone_into(&mut incident.event);
        Ok(incident)
    }

    /// A Sentry issue (`data.issue`).
    fn sentry(issue: &Value) -> Self {
        Self {
            source: Source::Sentry,
            key: at(issue, "/shortId"),
            title: at(issue, "/title"),
            service: at(issue, "/project/slug"),
            severity: format!(
                "{} ({} priority)",
                at(issue, "/level"),
                at(issue, "/priority")
            ),
            url: at(issue, "/web_url"),
            details: facts(
                issue,
                &[
                    "culprit",
                    "platform",
                    "substatus",
                    "count",
                    "userCount",
                    "firstSeen",
                    "lastSeen",
                ],
            ),
            ..Self::default()
        }
    }

    /// A Datadog monitor alert (the body of the hook's payload template).
    fn datadog(payload: &Value) -> Self {
        Self {
            source: Source::Datadog,
            key: format!("dd-{}", at(payload, "/alert_id")),
            title: at(payload, "/title"),
            service: tag(&at(payload, "/tags"), "service")
                .or_else(|| tag(&at(payload, "/scope"), "service"))
                .unwrap_or_default(),
            severity: at(payload, "/priority"),
            url: at(payload, "/link"),
            details: facts(
                payload,
                &["transition", "query", "scope", "tags", "hostname"],
            ),
            ..Self::default()
        }
    }

    /// An Alertmanager alert (the hook passes one per notification).
    fn alertmanager(alert: &Value) -> Self {
        let summary = at(alert, "/annotations/summary");
        let service = at(alert, "/labels/service");
        Self {
            source: Source::Alertmanager,
            key: format!("am-{}", at(alert, "/fingerprint")),
            title: if summary.is_empty() {
                at(alert, "/labels/alertname")
            } else {
                summary
            },
            service: if service.is_empty() {
                at(alert, "/labels/job")
            } else {
                service
            },
            severity: at(alert, "/labels/severity"),
            url: at(alert, "/generatorURL"),
            details: vec![
                format!("description: {}", at(alert, "/annotations/description")),
                format!("labels: {}", alert.get("labels").unwrap_or(&Value::Null)),
                format!("startsAt: {}", at(alert, "/startsAt")),
            ],
            ..Self::default()
        }
    }

    /// A `PagerDuty` incident (`event.data` of a V3 webhook).
    fn pagerduty(data: &Value) -> Self {
        Self {
            source: Source::Pagerduty,
            key: format!("pd-{}", at(data, "/id")),
            title: at(data, "/title"),
            service: at(data, "/service/summary"),
            severity: format!(
                "{} urgency, {}",
                at(data, "/urgency"),
                at(data, "/priority/summary")
            ),
            url: at(data, "/html_url"),
            details: vec![
                format!("incident: #{}", at(data, "/number")),
                format!("type: {}", at(data, "/incident_type/name")),
                format!("created: {}", at(data, "/created_at")),
            ],
            ..Self::default()
        }
    }

    /// The AgentRQ issue's title: the alert's, then its key, which the
    /// dedupe searches for.
    pub(crate) fn issue_title(&self) -> String {
        format!("{} [{}]", text::line(&self.title, 100), self.key)
    }

    /// What the decision and the model read of it.
    pub(crate) fn facts(&self) -> Value {
        json!({
            "source": self.source,
            "event": self.event,
            "title": self.title,
            "service": self.service,
            "severity": self.severity,
            "url": self.url,
            "details": self.details,
        })
    }
}

/// The text or number at `pointer` in `root`, else nothing.
fn at(root: &Value, pointer: &str) -> String {
    match root.pointer(pointer) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// `key: value` for each of `keys` that `root` has.
fn facts(root: &Value, keys: &[&str]) -> Vec<String> {
    keys.iter()
        .filter_map(|key| match root.get(*key) {
            Some(Value::String(text)) if !text.is_empty() => Some(format!("{key}: {text}")),
            Some(Value::Number(n)) => Some(format!("{key}: {n}")),
            _ => None,
        })
        .collect()
}

/// The value of the tag `name` in Datadog's `a:b,c:d`.
pub(crate) fn tag(tags: &str, name: &str) -> Option<String> {
    tags.split(',')
        .filter_map(|tag| tag.trim().split_once(':'))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value.to_owned())
}

/// The open issue among `rows` filed for the alert `key`, if any.
pub(crate) fn open_duplicate<'a>(rows: &'a [IssueRow], key: &str) -> Option<&'a IssueRow> {
    let marker = format!("[{key}]");
    rows.iter().find(|row| {
        row.title.contains(&marker)
            && !["completed", "cancelled", "canceled", "done", "archived"]
                .contains(&row.status.as_str())
    })
}

/// The model's hypothesis.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct RootCause {
    pub(crate) headline: String,
    pub(crate) hypothesis: String,
    pub(crate) suspects: Vec<String>,
    pub(crate) next_steps: Vec<String>,
}

/// The JSON schema the model answers in.
pub(crate) fn schema() -> Value {
    let text = json!({"type": "string"});
    let list = json!({"type": "array", "items": {"type": "string"}});
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["headline", "hypothesis", "suspects", "nextSteps"],
        "properties": {"headline": text, "hypothesis": text, "suspects": list, "nextSteps": list}
    })
}

/// One thing the run does once it has a hypothesis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    /// `issue create`.
    File,
    /// `issue workOn` in the service's workspace.
    Dispatch,
    /// A Discord message.
    Announce,
}

/// The actions, in order: each is skipped when it cannot be done.
pub(crate) const ACTIONS: [Action; 3] = [Action::File, Action::Dispatch, Action::Announce];

impl Action {
    /// What it does, for a summary.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::File => "Filing the issue",
            Self::Dispatch => "Dispatching it to an agent",
            Self::Announce => "Posting to Discord",
        }
    }
}

/// What the run knows, passed from step to step.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct State {
    pub(crate) incident: Incident,
    pub(crate) project_id: String,
    pub(crate) workspace_id: Option<String>,
    pub(crate) score: f64,
    pub(crate) priority: String,
    /// The Sentry event, as the `sentry` connector told it.
    pub(crate) event_text: Option<String>,
    pub(crate) hypothesis: RootCause,
    pub(crate) cursor: usize,
    pub(crate) issue_id: Option<String>,
    pub(crate) identifier: Option<String>,
    pub(crate) dispatched: bool,
    pub(crate) announced: bool,
    pub(crate) failed: Vec<String>,
}

impl State {
    /// The model's prompt.
    pub(crate) fn prompt(&self) -> String {
        let mut prompt = format!(
            "Alert: {}\nScored: {} ({:.1} of 3)",
            self.incident.facts(),
            self.priority,
            self.score
        );
        if let Some(event) = &self.event_text {
            let _ = write!(prompt, "\n\nSentry event:\n{event}");
        }
        prompt
    }

    /// The issue's description.
    pub(crate) fn description(&self) -> String {
        let h = &self.hypothesis;
        let mut text = format!(
            "**{} alert** from {:?} on `{}` ({}): {}\n\n{}\n\n**Hypothesis:** {}",
            self.priority,
            self.incident.source,
            self.incident.service,
            self.incident.severity,
            self.incident.url,
            h.headline,
            h.hypothesis
        );
        if !h.suspects.is_empty() {
            let _ = write!(text, "\n\n**Suspects:** {}", h.suspects.join(", "));
        }
        for (i, step) in h.next_steps.iter().enumerate() {
            let _ = write!(
                text,
                "{}{}. {step}",
                if i == 0 {
                    "\n\n**Next steps:**\n"
                } else {
                    "\n"
                },
                i + 1
            );
        }
        let _ = write!(
            text,
            "\n\n**Alert:**\n- {}",
            self.incident.details.join("\n- ")
        );
        text
    }

    /// The Discord message: names and counts, no message body.
    pub(crate) fn announcement(&self) -> String {
        let filed = match &self.identifier {
            Some(identifier) => format!("filed as {identifier}"),
            None => "not filed in AgentRQ".to_owned(),
        };
        let mut line = format!(
            "**{}** incident on `{}`: {} — {filed}",
            self.priority,
            self.incident.service,
            text::line(&self.incident.title, 200),
        );
        if self.dispatched {
            line.push_str(", an agent is on it");
        }
        let _ = write!(line, ". {}", self.incident.url);
        line
    }

    /// What the run did, in a line.
    pub(crate) fn summary(&self) -> String {
        let mut line = format!("{} incident {}", self.priority, self.incident.key);
        match &self.identifier {
            Some(identifier) => {
                let _ = write!(line, ": filed {identifier}");
            }
            None => line.push_str(": not filed"),
        }
        if self.dispatched {
            line.push_str(", dispatched to the service's workspace");
        }
        if self.announced {
            line.push_str("; posted to Discord");
        }
        if !self.failed.is_empty() {
            let _ = write!(line, "; {} steps failed", self.failed.len());
        }
        line
    }

    /// What the run leaves behind.
    pub(crate) fn outcome(&self) -> Value {
        json!({
            "key": self.incident.key,
            "service": self.incident.service,
            "priority": self.priority,
            "score": self.score,
            "issueId": self.issue_id,
            "identifier": self.identifier,
            "dispatched": self.dispatched,
            "announced": self.announced,
            "failed": self.failed,
            "hypothesis": self.hypothesis,
        })
    }
}

/// `text` cut to what the model reads of a Sentry event.
pub(crate) fn event_text(text: &str) -> String {
    text::head(text, EVENT_MAX_BYTES).text
}
