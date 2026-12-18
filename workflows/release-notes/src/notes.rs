// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! A release, the pull requests merged for it, its notes, and what the run
//! has done with them.

use std::fmt::Write as _;

use mesher_sdk::workflow::Failure;
use mesher_workflow_kit::text;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// What the model is told.
pub(crate) const SYSTEM: &str = "You write release notes for developers who use the project. \
    From the pull requests merged for a release, write a one-line headline and group the changes \
    into sections (such as New, Improved, Fixes, Breaking changes, Maintenance), most important \
    first. Each item is one plain sentence on what changed for the user, citing the numbers of \
    its pull requests; merge small related ones, and put dependency bumps together. Leave out \
    nothing that changes behaviour. Do not invent changes the pull requests do not show.";

/// A release.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Release {
    pub(crate) tag: String,
    pub(crate) name: String,
    pub(crate) url: String,
    /// When it was published (or created, for one not published yet).
    pub(crate) at: String,
    pub(crate) prerelease: bool,
}

impl Release {
    /// A release as `list_releases` or the webhook has it.
    pub(crate) fn of(release: &Value) -> Self {
        let text = |key: &str| {
            release
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let published = text("published_at");
        Self {
            tag: text("tag_name"),
            name: text("name"),
            url: text("html_url"),
            at: if published.is_empty() {
                text("created_at")
            } else {
                published
            },
            prerelease: release.get("prerelease").and_then(Value::as_bool) == Some(true),
        }
    }
}

/// The repository and tag a run is about: a github `release.published`, or
/// a manual `{repo, tag}`.
pub(crate) fn target(input: &Value) -> Result<(String, String), Failure> {
    let text = |pointer: &str| {
        input
            .pointer(pointer)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let (repo, tag) = match input.get("event").and_then(Value::as_str) {
        Some("release.published") => (
            text("/payload/repository/full_name"),
            text("/payload/release/tag_name"),
        ),
        Some(other) => {
            return Err(
                Failure::new(format!("no release in the event {other:?}")).summary(format!(
                    "Stopped: {other:?} is not an event this workflow reads"
                )),
            );
        }
        None => (text("/repo"), text("/tag")),
    };
    if repo.is_empty() || tag.is_empty() {
        return Err(Failure::new("the input names no repository and tag")
            .summary("Stopped: give a repo and a tag, or a release.published event"));
    }
    Ok((repo, tag))
}

/// The release `tag` and the one before it among `releases` (newest
/// first): the next older one that is not a draft, and not a prerelease
/// unless `tag` is one.
pub(crate) fn this_and_previous(
    releases: &[Value],
    tag: &str,
) -> Option<(Release, Option<Release>)> {
    let at = releases
        .iter()
        .position(|r| r.get("tag_name").and_then(Value::as_str) == Some(tag))?;
    let this = Release::of(&releases[at]);
    let previous = releases[at + 1..]
        .iter()
        .filter(|r| r.get("draft").and_then(Value::as_bool) != Some(true))
        .map(Release::of)
        .find(|r| this.prerelease || !r.prerelease);
    Some((this, previous))
}

/// A merged pull request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Pull {
    pub(crate) number: u64,
    pub(crate) title: String,
    pub(crate) author: String,
    pub(crate) labels: Vec<String>,
}

impl Pull {
    /// A pull request as `search_pull_requests` has it.
    pub(crate) fn of(item: &Value) -> Self {
        Self {
            number: item.get("number").and_then(Value::as_u64).unwrap_or(0),
            title: item
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            author: item
                .pointer("/user/login")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            labels: item
                .get("labels")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|l| l.get("name").and_then(Value::as_str).map(str::to_owned))
                .collect(),
        }
    }

    /// One line for the model.
    pub(crate) fn line(&self) -> String {
        format!(
            "#{} {} (by {}; labels: {})",
            self.number,
            text::line(&self.title, 200),
            self.author,
            self.labels.join(", ")
        )
    }
}

/// One item of the notes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Item {
    pub(crate) text: String,
    pub(crate) prs: Vec<u64>,
}

/// A section of the notes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Section {
    pub(crate) title: String,
    pub(crate) items: Vec<Item>,
}

/// The notes, as the model wrote them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Notes {
    pub(crate) headline: String,
    pub(crate) sections: Vec<Section>,
}

/// The JSON schema the model answers in.
pub(crate) fn schema() -> Value {
    let text = json!({"type": "string"});
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["headline", "sections"],
        "properties": {
            "headline": text,
            "sections": {"type": "array", "items": {
                "type": "object",
                "additionalProperties": false,
                "required": ["title", "items"],
                "properties": {
                    "title": text,
                    "items": {"type": "array", "items": {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["text", "prs"],
                        "properties": {"text": text, "prs": {"type": "array", "items": {"type": "integer"}}}
                    }}
                }
            }}
        }
    })
}

/// One thing the run does with the notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    /// `pano save`.
    Save,
    /// `task create` in the docs workspace.
    Docs,
    /// A Discord message.
    Announce,
}

/// The actions, in order: each is skipped when it cannot be done.
pub(crate) const ACTIONS: [Action; 3] = [Action::Save, Action::Docs, Action::Announce];

impl Action {
    /// What it does, for a summary.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Save => "Saving the notes to Pano",
            Self::Docs => "Asking the docs workspace to publish the changelog",
            Self::Announce => "Announcing on Discord",
        }
    }
}

/// Why the release body is left as it is.
pub(crate) const NO_RELEASE_BODY: &str =
    "not updated: the GitHub MCP server has no tool that edits a release";

/// What the run knows, passed from step to step.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct State {
    pub(crate) repo: String,
    pub(crate) release: Release,
    pub(crate) previous: Option<Release>,
    pub(crate) pulls: Vec<Pull>,
    /// How many merged pull requests the search found, all told.
    pub(crate) total: u64,
    pub(crate) notes: Notes,
    pub(crate) cursor: usize,
    pub(crate) doc_id: Option<String>,
    pub(crate) docs_task: Option<String>,
    pub(crate) announced: bool,
    pub(crate) failed: Vec<String>,
}

impl State {
    /// `owner/name tag`.
    pub(crate) fn place(&self) -> String {
        format!("{} {}", self.repo, self.release.tag)
    }

    /// The model's prompt, cut to `max_bytes`.
    pub(crate) fn prompt(&self, max_bytes: usize) -> String {
        let since = self
            .previous
            .as_ref()
            .map_or_else(|| "the start".to_owned(), |p| p.tag.clone());
        let lines: Vec<String> = self.pulls.iter().map(Pull::line).collect();
        let text = format!(
            "Release {} of {}, since {since}. Pull requests merged:\n{}",
            self.release.tag,
            self.repo,
            lines.join("\n")
        );
        text::head(&text, max_bytes).text
    }

    /// The notes as markdown.
    pub(crate) fn markdown(&self) -> String {
        let since = self
            .previous
            .as_ref()
            .map_or_else(String::new, |p| format!(" (since {})", p.tag));
        let mut md = format!("# {}{since}\n\n{}", self.place(), self.notes.headline);
        for section in &self.notes.sections {
            let _ = write!(md, "\n\n## {}\n", section.title);
            for item in &section.items {
                let refs: Vec<String> = item.prs.iter().map(|n| format!("#{n}")).collect();
                let _ = write!(md, "\n- {}", item.text);
                if !refs.is_empty() {
                    let _ = write!(md, " ({})", refs.join(", "));
                }
            }
        }
        if self.total > self.pulls.len() as u64 {
            let _ = write!(
                md,
                "\n\n_Written from the newest {} of {} merged pull requests._",
                self.pulls.len(),
                self.total
            );
        }
        if !self.release.url.is_empty() {
            let _ = write!(md, "\n\nRelease: {}", self.release.url);
        }
        md
    }

    /// What the run did, in a line.
    pub(crate) fn summary(&self) -> String {
        let mut line = format!(
            "Release notes for {} from {} pull requests",
            self.place(),
            self.pulls.len()
        );
        if self.doc_id.is_some() {
            line.push_str("; saved to Pano");
        }
        if self.docs_task.is_some() {
            line.push_str("; docs task created");
        }
        if self.announced {
            line.push_str("; announced on Discord");
        }
        if !self.failed.is_empty() {
            let _ = write!(line, "; {} steps failed", self.failed.len());
        }
        line.push_str("; release body not updated (no GitHub tool)");
        line
    }

    /// What the run leaves behind.
    pub(crate) fn outcome(&self) -> Value {
        json!({
            "repo": self.repo,
            "tag": self.release.tag,
            "previous": self.previous.as_ref().map(|p| &p.tag),
            "pullRequests": self.pulls.len(),
            "docId": self.doc_id,
            "docsTask": self.docs_task,
            "announced": self.announced,
            "failed": self.failed,
            "releaseBody": NO_RELEASE_BODY,
            "notes": self.notes,
        })
    }
}
