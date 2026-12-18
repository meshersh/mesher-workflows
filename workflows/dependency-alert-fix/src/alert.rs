// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! A security alert from the github (`dependabot.alert`, `security.alert`)
//! or snyk (`issues.found`) hook, as one shape, and what the run has
//! learned of it.

use std::fmt::Write as _;

use mesher_sdk::workflow::Failure;
use mesher_workflow_kit::agentrq::IssueRow;
use mesher_workflow_kit::text;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The levels an alert is scored on, lowest first.
pub(crate) const LEVELS: [&str; 4] = ["ignorable", "low", "relevant", "critical"];

/// The question it is scored with.
pub(crate) const QUESTION: &str = "How much does this security alert matter to the repository's \
    owners? ignorable: not exploitable here (a development-only dependency, test code, no \
    realistic path). low: exploitable only in unlikely setups, or a low severity. relevant: a \
    runtime dependency or reachable code with a real risk. critical: remotely exploitable in \
    production, a secret that is still valid, or a known exploit in the wild. Weigh the \
    severity, whether the dependency is used at runtime, and whether a fixed version exists.";

/// What the model is told.
pub(crate) const SYSTEM: &str = "You are an application security engineer. From a security \
    alert, write a short advisory and a plan an AI coding agent can follow: headline, one line; \
    advisory, what is vulnerable, how it could be exploited here, and how likely that is, in at \
    most five sentences; upgradePlan, the steps to fix it, ending with running the tests and \
    opening a pull request; breakingRisk, what the change could break. Use only the versions \
    and facts the alert gives: never invent a version, a CVE or a file.";

/// What the alert is about.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Kind {
    /// A vulnerable dependency (Dependabot, Snyk).
    #[default]
    Dependency,
    /// A code scanning finding.
    Code,
    /// A secret found in the repository.
    Secret,
}

/// An alert, normalised.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Alert {
    pub(crate) kind: Kind,
    /// The hook's event, such as `dependabot.alert`.
    pub(crate) event: String,
    /// What tells this alert from others, and the same alert again:
    /// `dependabot:<repo>#<n>`, `code-scanning:<repo>#<n>`,
    /// `secret-scanning:<repo>#<n>`, `snyk:<issue>@<project>`.
    pub(crate) key: String,
    /// The repository, `owner/name`, when the alert names one.
    pub(crate) repo: String,
    /// Where it is, for people: the repository, else the Snyk project.
    pub(crate) place: String,
    pub(crate) title: String,
    /// The package (a dependency), the rule (code) or the kind of secret.
    pub(crate) subject: String,
    pub(crate) ecosystem: String,
    pub(crate) manifest: String,
    /// The versions in use, when the alert says.
    pub(crate) versions: String,
    pub(crate) vulnerable: String,
    /// The first version that fixes it; empty when there is none.
    pub(crate) fix_version: String,
    pub(crate) severity: String,
    /// `runtime`, `development` or `unknown`.
    pub(crate) scope: String,
    pub(crate) url: String,
    /// The rest of what the alert says, one fact a line.
    pub(crate) details: Vec<String>,
}

impl Alert {
    /// The alert an event describes.
    pub(crate) fn from_event(event: &str, payload: &Value) -> Result<Self, Failure> {
        let mut alert = match event {
            "dependabot.alert" => Self::dependabot(payload),
            "security.alert" if payload.pointer("/alert/rule").is_some() => {
                Self::code_scanning(payload)
            }
            "security.alert" => Self::secret_scanning(payload),
            "issues.found" => Self::snyk(payload),
            other => {
                return Err(
                    Failure::new(format!("no alert in the event {other:?}")).summary(format!(
                        "Stopped: {other:?} is not an alert this workflow reads"
                    )),
                );
            }
        };
        if alert.title.is_empty() || alert.key.ends_with(['#', '@', ':']) {
            return Err(Failure::new("the payload has no alert title or id")
                .summary("Stopped: the alert has no title or id"));
        }
        event.clone_into(&mut alert.event);
        Ok(alert)
    }

    /// A Dependabot alert.
    fn dependabot(payload: &Value) -> Self {
        let repo = at(payload, "/repository/full_name");
        let alert = payload.get("alert").unwrap_or(&Value::Null);
        let mut details = vec![
            format!("advisory: {}", at(alert, "/security_advisory/ghsa_id")),
            format!("cve: {}", at(alert, "/security_advisory/cve_id")),
            format!("cvss: {}", at(alert, "/security_advisory/cvss/score")),
        ];
        let epss = at(alert, "/security_advisory/epss/percentage");
        if !epss.is_empty() {
            details.push(format!(
                "epss: {epss} (the chance of exploitation in 30 days)"
            ));
        }
        details.push(format!(
            "description: {}",
            text::line(&at(alert, "/security_advisory/description"), 600)
        ));
        Self {
            kind: Kind::Dependency,
            key: format!("dependabot:{repo}#{}", at(alert, "/number")),
            place: repo.clone(),
            title: at(alert, "/security_advisory/summary"),
            subject: at(alert, "/dependency/package/name"),
            ecosystem: at(alert, "/dependency/package/ecosystem"),
            manifest: at(alert, "/dependency/manifest_path"),
            vulnerable: at(alert, "/security_vulnerability/vulnerable_version_range"),
            fix_version: at(
                alert,
                "/security_vulnerability/first_patched_version/identifier",
            ),
            severity: at(alert, "/security_advisory/severity"),
            scope: or_unknown(at(alert, "/dependency/scope")),
            url: at(alert, "/html_url"),
            details,
            repo,
            ..Self::default()
        }
    }

    /// A code scanning alert.
    fn code_scanning(payload: &Value) -> Self {
        let repo = at(payload, "/repository/full_name");
        let alert = payload.get("alert").unwrap_or(&Value::Null);
        let level = at(alert, "/rule/security_severity_level");
        Self {
            kind: Kind::Code,
            key: format!("code-scanning:{repo}#{}", at(alert, "/number")),
            place: repo.clone(),
            title: at(alert, "/rule/description"),
            subject: at(alert, "/rule/id"),
            severity: if level.is_empty() {
                at(alert, "/rule/severity")
            } else {
                level
            },
            scope: "unknown".to_owned(),
            url: at(alert, "/html_url"),
            details: vec![
                format!("tool: {}", at(alert, "/tool/name")),
                format!("ref: {}", at(alert, "/most_recent_instance/ref")),
                format!(
                    "location: {}",
                    at(alert, "/most_recent_instance/location/path")
                ),
            ],
            repo,
            ..Self::default()
        }
    }

    /// A secret scanning alert: it names the kind of secret, never the
    /// secret.
    fn secret_scanning(payload: &Value) -> Self {
        let repo = at(payload, "/repository/full_name");
        let alert = payload.get("alert").unwrap_or(&Value::Null);
        let kind = at(alert, "/secret_type_display_name");
        let validity = at(alert, "/validity");
        let public = at(payload, "/action") == "publicly_leaked";
        Self {
            kind: Kind::Secret,
            key: format!("secret-scanning:{repo}#{}", at(alert, "/number")),
            place: repo.clone(),
            title: if kind.is_empty() {
                String::new()
            } else {
                format!("A {kind} was found in the repository")
            },
            subject: kind,
            severity: if validity == "active" || public {
                "critical".to_owned()
            } else {
                "high".to_owned()
            },
            scope: "unknown".to_owned(),
            url: at(alert, "/html_url"),
            details: vec![
                format!("validity: {validity}"),
                format!("publicly leaked: {public}"),
            ],
            repo,
            ..Self::default()
        }
    }

    /// The new issue of a Snyk project's test that matters most; the others
    /// are counted.
    fn snyk(payload: &Value) -> Self {
        let project = payload.get("project").unwrap_or(&Value::Null);
        let name = at(project, "/name");
        let repo = snyk_repo(&at(project, "/remoteRepoUrl"), &name);
        let issues = payload
            .get("newIssues")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let issue = issues
            .iter()
            .max_by_key(|issue| priority(issue))
            .unwrap_or(&Value::Null);
        let data = issue.get("issueData").unwrap_or(&Value::Null);
        let fix = at(issue, "/fixInfo/nearestFixedInVersion");
        let mut details = vec![
            format!("snyk issue: {}", at(data, "/id")),
            format!("exploit maturity: {}", at(data, "/exploitMaturity")),
            format!("cvss: {}", at(data, "/cvssScore")),
            format!("priority score: {}", at(issue, "/priority/score")),
            format!("project: {}", at(project, "/browseUrl")),
        ];
        if issues.len() > 1 {
            details.push(format!(
                "the same test found {} other new issues",
                issues.len() - 1
            ));
        }
        Self {
            kind: Kind::Dependency,
            key: format!("snyk:{}@{name}", at(data, "/id")),
            place: if repo.is_empty() { name } else { repo.clone() },
            title: at(data, "/title"),
            subject: at(issue, "/pkgName"),
            ecosystem: at(project, "/type"),
            versions: strings(issue.get("pkgVersions")).join(", "),
            vulnerable: strings(data.pointer("/semver/vulnerable")).join(" || "),
            fix_version: if fix.is_empty() {
                at(data, "/nearestFixedInVersion")
            } else {
                fix
            },
            severity: at(data, "/severity"),
            scope: "unknown".to_owned(),
            url: at(data, "/url"),
            details,
            repo,
            ..Self::default()
        }
    }

    /// The AgentRQ issue's title, ending in the key the dedupe searches
    /// for.
    pub(crate) fn issue_title(&self) -> String {
        let what = match (self.kind, self.fix_version.is_empty()) {
            (Kind::Dependency, false) => format!(
                "Bump {} to {} in {}",
                self.subject, self.fix_version, self.place
            ),
            (Kind::Dependency, true) => format!(
                "Mitigate {} in {}: {}",
                self.subject,
                self.place,
                text::line(&self.title, 80)
            ),
            (Kind::Code, _) => format!("Fix {} in {}", text::line(&self.title, 80), self.place),
            (Kind::Secret, _) => {
                format!("Rotate the leaked {} in {}", self.subject, self.place)
            }
        };
        format!("{what} [{}]", self.key)
    }

    /// What the agent is asked to do.
    pub(crate) fn ask(&self) -> String {
        match (self.kind, self.fix_version.is_empty()) {
            (Kind::Dependency, false) => format!(
                "Bump `{}` to {}{}, run the tests, and open a pull request.",
                self.subject,
                self.fix_version,
                in_manifest(&self.manifest)
            ),
            (Kind::Dependency, true) => format!(
                "No fixed version of `{}` exists yet: apply the plan's mitigation (pin, replace \
                 or guard it){}, run the tests, and open a pull request.",
                self.subject,
                in_manifest(&self.manifest)
            ),
            (Kind::Code, _) => "Fix the code the alert points at, run the tests, and open a \
                pull request."
                .to_owned(),
            (Kind::Secret, _) => "Revoke and rotate the secret, move it out of the code, run \
                the tests, and open a pull request. The alert does not hold the secret: never \
                paste it anywhere."
                .to_owned(),
        }
    }

    /// What the decision and the model read of it.
    pub(crate) fn facts(&self) -> Value {
        json!({
            "kind": self.kind,
            "event": self.event,
            "repository": self.place,
            "title": self.title,
            "subject": self.subject,
            "ecosystem": self.ecosystem,
            "manifest": self.manifest,
            "versionsInUse": self.versions,
            "vulnerableVersions": self.vulnerable,
            "fixedVersion": if self.fix_version.is_empty() { "none" } else { &self.fix_version },
            "severity": self.severity,
            "scope": self.scope,
            "url": self.url,
            "details": self.details,
        })
    }
}

/// ` in <manifest>` when there is one.
fn in_manifest(manifest: &str) -> String {
    if manifest.is_empty() {
        String::new()
    } else {
        format!(" in `{manifest}`")
    }
}

/// `scope`, or `unknown` when it is empty.
fn or_unknown(scope: String) -> String {
    if scope.is_empty() {
        "unknown".to_owned()
    } else {
        scope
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

/// The strings in a list.
fn strings(list: Option<&Value>) -> Vec<String> {
    list.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

/// How much a Snyk issue matters: its priority score, else its severity.
fn priority(issue: &Value) -> u64 {
    issue
        .pointer("/priority/score")
        .and_then(Value::as_u64)
        .unwrap_or_else(|| {
            let severity = issue
                .pointer("/issueData/severity")
                .and_then(Value::as_str)
                .unwrap_or_default();
            ["low", "medium", "high", "critical"]
                .iter()
                .position(|level| *level == severity)
                .map_or(0, |at| at as u64 + 1)
        })
}

/// The GitHub repository of a Snyk project: from its remote URL, else its
/// name when that is `owner/name` (with or without `:<manifest>`).
pub(crate) fn snyk_repo(remote: &str, name: &str) -> String {
    if let Some(path) = remote.strip_prefix("https://github.com/") {
        return path
            .trim_end_matches(".git")
            .trim_end_matches('/')
            .to_owned();
    }
    let name = name.split(':').next().unwrap_or_default();
    if name.split('/').count() == 2 && !name.starts_with('/') && !name.ends_with('/') {
        name.to_owned()
    } else {
        String::new()
    }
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

/// The model's advisory.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Advice {
    pub(crate) headline: String,
    pub(crate) advisory: String,
    pub(crate) upgrade_plan: Vec<String>,
    pub(crate) breaking_risk: String,
}

/// The JSON schema the model answers in.
pub(crate) fn schema() -> Value {
    let text = json!({"type": "string"});
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["headline", "advisory", "upgradePlan", "breakingRisk"],
        "properties": {
            "headline": text,
            "advisory": text,
            "upgradePlan": {"type": "array", "items": {"type": "string"}},
            "breakingRisk": text
        }
    })
}

/// The most steps of the plan the issue keeps.
pub(crate) const MAX_PLAN_STEPS: usize = 10;

/// One thing the run does once it has the advisory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    /// `issue create`.
    File,
    /// `issue workOn` in the repository's workspace.
    Dispatch,
}

/// The actions, in order: each is skipped when it cannot be done.
pub(crate) const ACTIONS: [Action; 2] = [Action::File, Action::Dispatch];

impl Action {
    /// What it does, for a summary.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::File => "Filing the issue",
            Self::Dispatch => "Dispatching it to an agent",
        }
    }
}

/// What the run knows, passed from step to step.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct State {
    pub(crate) alert: Alert,
    pub(crate) project_id: String,
    pub(crate) workspace_id: Option<String>,
    pub(crate) score: f64,
    pub(crate) threshold: f64,
    pub(crate) priority: String,
    pub(crate) advice: Advice,
    pub(crate) cursor: usize,
    pub(crate) issue_id: Option<String>,
    pub(crate) identifier: Option<String>,
    pub(crate) dispatched: bool,
    pub(crate) failed: Vec<String>,
}

impl State {
    /// Whether the score reached the threshold: the issue is dispatched.
    pub(crate) fn above(&self) -> bool {
        self.score >= self.threshold
    }

    /// The model's prompt.
    pub(crate) fn prompt(&self) -> String {
        format!(
            "Alert: {}\nScored: {:.1} of 3 ({})\nWhat the agent will be asked: {}",
            self.alert.facts(),
            self.score,
            self.priority,
            self.alert.ask()
        )
    }

    /// The issue's description.
    pub(crate) fn description(&self) -> String {
        let a = &self.advice;
        let mut text = format!(
            "**{} {} alert** in `{}`: {}\n\n{}\n\n{}",
            self.alert.severity,
            kind_name(self.alert.kind),
            self.alert.place,
            self.alert.url,
            a.headline,
            a.advisory
        );
        let _ = write!(text, "\n\n**Ask:** {}", self.alert.ask());
        for (i, step) in a.upgrade_plan.iter().take(MAX_PLAN_STEPS).enumerate() {
            let head = if i == 0 { "\n\n**Plan:**\n" } else { "\n" };
            let _ = write!(text, "{head}{}. {step}", i + 1);
        }
        if !a.breaking_risk.is_empty() {
            let _ = write!(text, "\n\n**Breaking risk:** {}", a.breaking_risk);
        }
        let _ = write!(
            text,
            "\n\n**Scored** {:.1} of 3 (dispatched from {:.1}).\n\n**Alert:**\n- {}",
            self.score,
            self.threshold,
            self.alert.details.join("\n- ")
        );
        text
    }

    /// What the run did, in a line.
    pub(crate) fn summary(&self) -> String {
        let mut line = format!("{} {}", self.priority, self.alert.key);
        match &self.identifier {
            Some(identifier) => {
                let _ = write!(line, ": filed {identifier}");
            }
            None => line.push_str(": not filed"),
        }
        if self.dispatched {
            line.push_str(", dispatched to the repository's workspace");
        } else if !self.above() {
            let _ = write!(
                line,
                ", not dispatched (scored {:.1}, below {:.1})",
                self.score, self.threshold
            );
        }
        if !self.failed.is_empty() {
            let _ = write!(line, "; {} steps failed", self.failed.len());
        }
        line
    }

    /// What the run leaves behind.
    pub(crate) fn outcome(&self) -> Value {
        json!({
            "key": self.alert.key,
            "repository": self.alert.place,
            "priority": self.priority,
            "score": self.score,
            "issueId": self.issue_id,
            "identifier": self.identifier,
            "dispatched": self.dispatched,
            "failed": self.failed,
            "advice": self.advice,
        })
    }
}

/// The kind of alert, for people.
fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Dependency => "dependency",
        Kind::Code => "code scanning",
        Kind::Secret => "secret scanning",
    }
}
