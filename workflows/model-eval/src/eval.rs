// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! The suite, the models it runs against, what each answered and how the
//! judge saw it, and the results doc.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use mesher_sdk::workflow::Failure;
use mesher_workflow_kit::llm::Provider;
use mesher_workflow_kit::text;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The question the judge answers of each answer.
pub(crate) const QUESTION: &str = "Does the answer meet the expectation for this prompt? Judge \
    what it says, not its wording: yes when it gives what the expectation asks for and does not \
    contradict it; no when it misses it, contradicts it, or refuses.";

/// The providers a suite can run against.
pub(crate) const PROVIDERS: [&str; 3] = ["anthropic", "openai", "google-vertex-key"];

/// The most case × provider pairs one run judges: two steps a pair, within
/// a run's 100 steps.
pub(crate) const MAX_PAIRS: usize = 45;

/// The most characters of an answer the run keeps.
pub(crate) const ANSWER_CHARS: usize = 1500;

/// The most characters of an answer the results table shows.
pub(crate) const TABLE_CHARS: usize = 160;

/// The fence that holds the rates in the results doc, read by the next run.
pub(crate) const RATES_FENCE: &str = "```json model-eval";

/// One case of the suite.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Case {
    pub(crate) id: String,
    pub(crate) prompt: String,
    pub(crate) expect: String,
}

/// A suite: its cases.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Suite {
    pub(crate) cases: Vec<Case>,
}

impl Suite {
    /// The suite in `value`, `{"cases": [...]}`, checked.
    pub(crate) fn from_value(value: &Value, from: &str) -> Result<Self, Failure> {
        let suite: Self = match serde_json::from_value(value.clone()) {
            Ok(suite) => suite,
            Err(err) => {
                return Err(Failure::new(format!("the suite in {from}: {err}"))
                    .summary(format!("Stopped: the suite in {from} does not fit")));
            }
        };
        if suite.cases.is_empty() {
            return Err(Failure::new(format!("the suite in {from} has no cases"))
                .summary(format!("Stopped: the suite in {from} has no cases")));
        }
        if let Some(case) = suite
            .cases
            .iter()
            .find(|c| c.id.is_empty() || c.prompt.is_empty() || c.expect.is_empty())
        {
            return Err(
                Failure::new(format!("a case in {from} lacks an id, prompt or expect")).summary(
                    format!(
                        "Stopped: the case {:?} in {from} needs an id, a prompt and an expect",
                        case.id
                    ),
                ),
            );
        }
        Ok(suite)
    }

    /// The suite in a Pano doc's markdown: the first fenced `json` block
    /// that holds `cases`, else the whole doc as JSON.
    pub(crate) fn from_markdown(markdown: &str) -> Result<Self, Failure> {
        let found = blocks(markdown, "```json")
            .into_iter()
            .filter_map(|block| serde_json::from_str::<Value>(block).ok())
            .find(|value| value.get("cases").is_some())
            .or_else(|| serde_json::from_str(markdown.trim()).ok());
        match found {
            Some(value) => Self::from_value(&value, "the Pano doc"),
            None => Err(Failure::new("the Pano doc has no suite")
                .summary("Stopped: the Pano doc has no ```json block with cases")),
        }
    }
}

/// The bodies of the fenced blocks of `markdown` that open with `fence`.
fn blocks<'a>(markdown: &'a str, fence: &str) -> Vec<&'a str> {
    let mut found = Vec::new();
    let mut rest = markdown;
    while let Some(at) = rest.find(fence) {
        let after = &rest[at + fence.len()..];
        let Some(newline) = after.find('\n') else {
            break;
        };
        let body = &after[newline + 1..];
        let end = body.find("```").unwrap_or(body.len());
        found.push(&body[..end]);
        rest = &body[end..];
        rest = rest.strip_prefix("```").unwrap_or(rest);
    }
    found
}

/// A model to run the suite against.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Target {
    pub(crate) provider: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) model: Option<String>,
}

impl Target {
    /// What the results call it: the provider, and the model when set.
    pub(crate) fn label(&self) -> String {
        match &self.model {
            Some(model) => format!("{}/{model}", self.provider),
            None => self.provider.clone(),
        }
    }

    /// Its connector.
    pub(crate) fn provider(&self) -> Result<Provider, Failure> {
        match Provider::from_name(&self.provider)
            .filter(|_| PROVIDERS.contains(&self.provider.as_str()))
        {
            Some(provider) => Ok(provider),
            None => Err(Failure::new(format!(
                "setting /providers: {:?} is not one of {}",
                self.provider,
                PROVIDERS.join(", ")
            ))
            .summary(format!(
                "Stopped: {:?} is not a provider this workflow runs",
                self.provider
            ))),
        }
    }
}

/// What one model answered to one case, and the judge's verdict.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Outcome {
    pub(crate) case: String,
    pub(crate) target: String,
    pub(crate) answer: String,
    /// The judge's probability that the answer meets the expectation.
    pub(crate) probability: Option<f64>,
    pub(crate) pass: bool,
    /// Why it was not judged, when it was not.
    pub(crate) note: String,
}

/// One model's pass rate, and how it compares.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Rate {
    pub(crate) target: String,
    pub(crate) passed: usize,
    pub(crate) total: usize,
    /// The share of its answers that passed, 0 to 1.
    pub(crate) share: f64,
    pub(crate) previous: Option<f64>,
    /// Why it is a regression, when it is one.
    pub(crate) regression: Option<String>,
}

/// What the run knows, passed from step to step.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct State {
    pub(crate) cases: Vec<Case>,
    pub(crate) targets: Vec<Target>,
    /// Cases left out to stay within [`MAX_PAIRS`].
    pub(crate) cut: usize,
    /// The pair asked or judged now: case `cursor / targets`, target
    /// `cursor % targets`.
    pub(crate) cursor: usize,
    pub(crate) outcomes: Vec<Outcome>,
    /// The results doc to replace, and the version it was read at.
    pub(crate) doc_id: Option<String>,
    pub(crate) doc_version: Option<u64>,
    /// Each model's rate in the results doc before this run.
    pub(crate) previous: BTreeMap<String, f64>,
    pub(crate) issue: Option<String>,
    pub(crate) failed: Vec<String>,
}

impl State {
    /// The number of pairs.
    pub(crate) fn pairs(&self) -> usize {
        self.cases.len() * self.targets.len()
    }

    /// The case and target of the pair `cursor`.
    pub(crate) fn pair(&self) -> (&Case, &Target) {
        let n = self.targets.len();
        (&self.cases[self.cursor / n], &self.targets[self.cursor % n])
    }

    /// Notes what the pair now got.
    pub(crate) fn record(
        &mut self,
        answer: String,
        probability: Option<f64>,
        pass: bool,
        note: String,
    ) {
        let (case, target) = self.pair();
        let outcome = Outcome {
            case: case.id.clone(),
            target: target.label(),
            answer: text::line(&answer, ANSWER_CHARS),
            probability,
            pass,
            note,
        };
        self.outcomes.push(outcome);
    }

    /// Each model's pass rate, in the order of the targets, judged against
    /// `threshold` and, by `max_drop`, the previous run.
    pub(crate) fn rates(&self, threshold: f64, max_drop: f64) -> Vec<Rate> {
        self.targets
            .iter()
            .map(|target| {
                let label = target.label();
                let mine: Vec<&Outcome> =
                    self.outcomes.iter().filter(|o| o.target == label).collect();
                let passed = mine.iter().filter(|o| o.pass).count();
                let total = mine.len();
                #[allow(clippy::cast_precision_loss)]
                let rate = if total == 0 {
                    0.0
                } else {
                    passed as f64 / total as f64
                };
                let previous = self.previous.get(&label).copied();
                let regression = if rate < threshold {
                    Some(format!(
                        "{} is below the threshold {}",
                        percent(rate),
                        percent(threshold)
                    ))
                } else {
                    previous
                        .filter(|before| before - rate > max_drop + 1e-9)
                        .map(|before| format!("{} dropped from {}", percent(rate), percent(before)))
                };
                Rate {
                    target: label,
                    passed,
                    total,
                    share: rate,
                    previous,
                    regression,
                }
            })
            .collect()
    }

    /// The results doc.
    pub(crate) fn markdown(&self, title: &str, rates: &[Rate]) -> String {
        let mut doc = format!(
            "# {title}\n\n{} cases × {} models, judged against each case's expectation.",
            self.cases.len(),
            self.targets.len()
        );
        if self.cut > 0 {
            let _ = write!(
                doc,
                " {} more cases were left out: a run judges at most {MAX_PAIRS} pairs.",
                self.cut
            );
        }
        doc.push_str("\n\n| Model | Passed | Rate | Previous | |\n|---|---|---|---|---|\n");
        for r in rates {
            let _ = writeln!(
                doc,
                "| {} | {}/{} | {} | {} | {} |",
                r.target,
                r.passed,
                r.total,
                percent(r.share),
                r.previous.map_or_else(|| "—".to_owned(), percent),
                r.regression.as_deref().unwrap_or("ok")
            );
        }
        for target in &self.targets {
            let label = target.label();
            let _ = write!(
                doc,
                "\n## {label}\n\n| Case | Verdict | Judge | Answer |\n|---|---|---|---|\n"
            );
            for o in self.outcomes.iter().filter(|o| o.target == label) {
                let verdict = if o.pass { "pass" } else { "fail" };
                let judge = o
                    .probability
                    .map_or_else(|| o.note.clone(), |p| format!("{p:.2}"));
                let _ = writeln!(
                    doc,
                    "| {} | {verdict} | {} | {} |",
                    cell(&o.case),
                    cell(&judge),
                    cell(&text::line(&o.answer, TABLE_CHARS))
                );
            }
        }
        let stored: BTreeMap<&str, f64> =
            rates.iter().map(|r| (r.target.as_str(), r.share)).collect();
        let _ = write!(
            doc,
            "\n## Rates\n\nThe next run compares against these.\n\n{RATES_FENCE}\n{}\n```\n",
            json!({"rates": stored})
        );
        doc
    }

    /// What the run did, in a line.
    pub(crate) fn summary(&self, rates: &[Rate]) -> String {
        let list: Vec<String> = rates
            .iter()
            .map(|r| format!("{} {}", r.target, percent(r.share)))
            .collect();
        let mut line = format!("{} cases: {}", self.cases.len(), list.join(", "));
        let regressions = rates.iter().filter(|r| r.regression.is_some()).count();
        match (&self.issue, regressions) {
            (_, 0) => line.push_str("; no regression"),
            (Some(issue), n) => {
                let _ = write!(line, "; {n} regressed, filed {issue}");
            }
            (None, n) => {
                let _ = write!(line, "; {n} regressed, not filed");
            }
        }
        if self.cut > 0 {
            let _ = write!(line, "; {} cases left out", self.cut);
        }
        if !self.failed.is_empty() {
            let _ = write!(line, "; {} steps failed", self.failed.len());
        }
        line
    }
}

/// The rates stored in a results doc by an earlier run.
pub(crate) fn stored_rates(markdown: &str) -> BTreeMap<String, f64> {
    blocks(markdown, RATES_FENCE)
        .first()
        .and_then(|block| serde_json::from_str::<Value>(block).ok())
        .and_then(|value| serde_json::from_value(value["rates"].clone()).ok())
        .unwrap_or_default()
}

/// The issue filed for the regressions among `rates`.
pub(crate) fn issue_text(title: &str, rates: &[Rate], link: Option<&str>) -> (String, String) {
    let regressed: Vec<&Rate> = rates.iter().filter(|r| r.regression.is_some()).collect();
    let names: Vec<&str> = regressed.iter().map(|r| r.target.as_str()).collect();
    let issue_title = format!("{title}: {} regressed", names.join(", "));
    let mut body = String::from("The model eval found a regression.\n");
    for r in &regressed {
        let _ = write!(
            body,
            "\n- **{}**: {} ({}/{} passed)",
            r.target,
            r.regression.as_deref().unwrap_or_default(),
            r.passed,
            r.total
        );
    }
    match link {
        Some(link) => {
            let _ = write!(body, "\n\nThe results: {link}");
        }
        None => body.push_str("\n\nThe results doc could not be saved."),
    }
    (issue_title, body)
}

/// `rate` as a percentage.
pub(crate) fn percent(rate: f64) -> String {
    format!("{:.0}%", rate * 100.0)
}

/// `text` fit for a table cell: one line, no `|`.
fn cell(text: &str) -> String {
    text.replace('|', "\\|").replace(['\n', '\r'], " ")
}
