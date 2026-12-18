// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use mesher_workflow_kit::testing::{self, Ran};
use notes::Release;

const PUBLISHED: &str = include_str!("../fixtures/github-release-published.json");
const LIST: &str = include_str!("../fixtures/github-list-releases.json");
const SEARCH: &str = include_str!("../fixtures/github-search-pull-requests.json");
const NOTES: &str = include_str!("../fixtures/anthropic-notes.json");
const PANO: &str = include_str!("../fixtures/agentrq-pano-save.json");
const TASK: &str = include_str!("../fixtures/agentrq-task-create.json");
const DISCORD: &str = include_str!("../fixtures/discord-send-message.json");
const EXAMPLE_PUBLISHED: &str = include_str!("../examples/release-published.json");
const EXAMPLE_MANUAL: &str = include_str!("../examples/manual.json");

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn settings() -> Value {
    json!({
        "repos": {"octocat/Hello-World": {}},
        "docs": {"workspaceId": "<AgentRQ docs workspace id>"},
        "notify": {"discord": {"channelId": "<Discord channel id>"}},
        "pano": {"ttlDays": 30}
    })
}

/// Connectors that answer with the fixtures; `fail` names tools that fail
/// once; `search` is what the pull request search answers.
struct Fake {
    calls: Vec<(String, String, Value)>,
    fail: Vec<&'static str>,
    search: Value,
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            calls: Vec::new(),
            fail: Vec::new(),
            search: parse(SEARCH),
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
            "list_releases" => parse(LIST),
            "search_pull_requests" => self.search.clone(),
            "createMessage" => parse(NOTES),
            "pano.save" => parse(PANO),
            "task.create" => parse(TASK),
            _ => parse(DISCORD),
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
fn writes_saves_hands_off_and_announces() {
    let mut fake = Fake::default();
    let ran = fake.run(&parse(EXAMPLE_PUBLISHED), &settings());
    let out = last(&ran);
    assert_eq!(
        out["summary"],
        "Release notes for octocat/Hello-World v1.1.0 from 4 pull requests; saved to Pano; docs task created; announced on Discord; release body not updated (no GitHub tool)"
    );
    assert_eq!(
        fake.tools(),
        [
            "list_releases",
            "search_pull_requests",
            "createMessage",
            "pano.save",
            "task.create",
            "sendMessage"
        ]
    );
    assert_eq!(
        fake.input_of("search_pull_requests")["query"],
        "repo:octocat/Hello-World is:pr is:merged merged:2026-12-01T10:00:00Z..2026-12-17T16:00:00Z"
    );
    let prompt = fake.input_of("createMessage")["prompt"].as_str().unwrap();
    assert!(prompt.starts_with("Release v1.1.0 of octocat/Hello-World, since v1.0.0."));
    assert!(
        prompt.contains("#1348 Bump serde to 1.0.230 (by dependabot[bot]; labels: dependencies)")
    );
    let pano = &fake.input_of("pano.save")["payload"];
    assert_eq!(pano["title"], "octocat/Hello-World v1.1.0 release notes");
    assert_eq!(pano["ttlDays"], 30);
    let markdown = pano["markdown"].as_str().unwrap();
    assert!(markdown.starts_with(
        "# octocat/Hello-World v1.1.0 (since v1.0.0)\n\nTeam invites: invite people to a team by email.\n\n## New\n\n- Invite people to a team, by link or by email. (#1347, #1349)"
    ));
    assert!(
        markdown.ends_with("Release: https://github.com/octocat/Hello-World/releases/tag/v1.1.0")
    );
    let task = &fake.input_of("task.create")["payload"];
    assert_eq!(task["workspaceId"], "<AgentRQ docs workspace id>");
    assert_eq!(
        task["title"],
        "Publish the changelog for octocat/Hello-World v1.1.0"
    );
    let body = task["body"].as_str().unwrap();
    assert!(body.contains("They are also in the Pano doc /pano/0pAnOdOc001."));
    assert!(body.ends_with("[sent by mesher workflow release-notes]"));
    assert_eq!(
        fake.input_of("sendMessage")["content"],
        "**octocat/Hello-World v1.1.0** is out: Team invites: invite people to a team by email. (4 pull requests) https://github.com/octocat/Hello-World/releases/tag/v1.1.0"
    );
    assert_eq!(out["done"]["docId"], "0pAnOdOc001");
    assert_eq!(out["done"]["previous"], "v1.0.0");
    assert_eq!(out["done"]["releaseBody"], notes::NO_RELEASE_BODY);
}

#[test]
fn a_manual_run_and_a_prerelease() {
    let mut fake = Fake::default();
    let ran = fake.run(
        &parse(EXAMPLE_MANUAL),
        &json!({"repos": {"octocat/Hello-World": {}}}),
    );
    assert_eq!(
        last(&ran)["summary"],
        "Release notes for octocat/Hello-World v1.1.0 from 4 pull requests; saved to Pano; release body not updated (no GitHub tool)"
    );
    assert!(
        fake.input_of("pano.save")["payload"]
            .get("ttlDays")
            .is_none()
    );
    // A prerelease counts from the release before it, prerelease or not.
    let mut fake = Fake::default();
    let s = json!({"repos": {"octocat/Hello-World": {"docsWorkspaceId": "<repo docs>"}}});
    let ran = fake.run(
        &json!({"repo": "octocat/Hello-World", "tag": "v1.2.0-rc.1"}),
        &s,
    );
    assert_eq!(last(&ran)["done"]["previous"], "v1.1.0");
    assert_eq!(
        fake.input_of("task.create")["payload"]["workspaceId"],
        "<repo docs>"
    );
}

#[test]
fn the_first_release_and_an_empty_one() {
    let mut fake = Fake::default();
    let ran = fake.run(
        &json!({"repo": "octocat/Hello-World", "tag": "v1.0.0"}),
        &settings(),
    );
    assert_eq!(
        fake.input_of("search_pull_requests")["query"],
        "repo:octocat/Hello-World is:pr is:merged merged:<=2026-12-01T10:00:00Z"
    );
    assert!(
        fake.input_of("createMessage")["prompt"]
            .as_str()
            .unwrap()
            .contains(", since the start.")
    );
    assert!(
        fake.input_of("pano.save")["payload"]["markdown"]
            .as_str()
            .unwrap()
            .starts_with("# octocat/Hello-World v1.0.0\n\n")
    );
    assert_eq!(last(&ran)["done"]["previous"], Value::Null);
    // Nothing merged: no model, short notes.
    let mut fake = Fake {
        search: json!({"total_count": 0, "items": []}),
        ..Fake::default()
    };
    let ran = fake.run(&parse(EXAMPLE_PUBLISHED), &settings());
    assert!(!fake.tools().contains(&"createMessage".to_owned()));
    assert_eq!(
        last(&ran)["done"]["notes"]["headline"],
        "No pull requests were merged for this release."
    );
}

#[test]
fn says_when_the_notes_cover_only_some() {
    let mut fake = Fake {
        search: json!([{"number": 1, "title": "a"}, {"number": 2, "title": "b"}, {"number": 3}]),
        ..Fake::default()
    };
    let mut s = settings();
    s["notes"] = json!({"maxPullRequests": 2});
    fake.run(&parse(EXAMPLE_PUBLISHED), &s);
    let markdown = fake.input_of("pano.save")["payload"]["markdown"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(markdown.contains("_Written from the newest 2 of 3 merged pull requests._"));
    assert_eq!(fake.input_of("search_pull_requests")["perPage"], 2);
}

#[test]
fn failed_actions_are_noted() {
    let mut fake = Fake {
        fail: vec!["pano.save", "sendMessage"],
        ..Fake::default()
    };
    let ran = fake.run(&parse(EXAMPLE_PUBLISHED), &settings());
    let out = last(&ran);
    assert_eq!(
        out["summary"],
        "Release notes for octocat/Hello-World v1.1.0 from 4 pull requests; docs task created; 2 steps failed; release body not updated (no GitHub tool)"
    );
    assert_eq!(
        out["done"]["failed"][0],
        "Saving the notes to Pano: pano.save failed"
    );
    assert!(
        !fake.input_of("task.create")["payload"]["body"]
            .as_str()
            .unwrap()
            .contains("Pano doc")
    );
    // A save answered in prose: no doc ID to link.
    let state = State {
        repo: "octocat/Hello-World".into(),
        ..State::default()
    };
    let out = testing::run(
        act,
        testing::later("act", json!({}), settings(), json!("Saved."), json!(state)),
    );
    assert_eq!(out["state"]["docId"], "");
    assert!(
        !out["calls"][0]["input"]["payload"]["body"]
            .as_str()
            .unwrap()
            .contains("Pano doc")
    );
}

#[test]
fn skips_and_refuses() {
    let start_with = |input: Value, s: Value| testing::run(start, testing::step("start", input, s));
    let out = start_with(parse(EXAMPLE_MANUAL), json!({"repos": {}}));
    assert_eq!(
        out["summary"],
        "Skipped: octocat/Hello-World is not in /repos"
    );
    let out = start_with(json!({"event": "push", "payload": {}}), settings());
    assert_eq!(
        out["summary"],
        "Stopped: \"push\" is not an event this workflow reads"
    );
    let out = start_with(
        json!({"event": "release.published", "payload": {}}),
        settings(),
    );
    assert_eq!(
        out["summary"],
        "Stopped: give a repo and a tag, or a release.published event"
    );
    let out = start_with(
        json!({"repo": "odd", "tag": "v1"}),
        json!({"repos": {"odd": {}}}),
    );
    assert_eq!(out["summary"], "Stopped: the repository is not owner/name");
    let mut fake = Fake::default();
    let ran = fake.run(
        &json!({"repo": "octocat/Hello-World", "tag": "v9"}),
        &settings(),
    );
    assert_eq!(
        last(&ran)["summary"],
        "Stopped: octocat/Hello-World v9 is not among the newest 30 releases"
    );
}

#[test]
#[allow(clippy::too_many_lines)] // one table of bad settings and answers, step by step
fn bad_settings_or_answers_stop_a_step() {
    let state = json!(State {
        repo: "octocat/Hello-World".into(),
        release: Release {
            tag: "v1.1.0".into(),
            ..Release::default()
        },
        ..State::default()
    });
    let later = |f: StepFn, settings: Value, result: Value, state: Value| {
        testing::run(f, testing::later("x", json!({}), settings, result, state))
    };
    let error = json!({"isError": true});
    assert_eq!(
        later(releases, settings(), parse(LIST), json!(1))["status"],
        "err"
    );
    assert_eq!(
        later(releases, settings(), error.clone(), state.clone())["status"],
        "err"
    );
    let s = json!({"notes": {"maxPullRequests": "x"}});
    assert_eq!(
        later(releases, s.clone(), parse(LIST), state.clone())["status"],
        "err"
    );
    let odd = json!(State {
        repo: "odd".into(),
        release: Release {
            tag: "v1.1.0".into(),
            ..Release::default()
        },
        ..State::default()
    });
    assert_eq!(
        later(releases, settings(), parse(LIST), odd)["status"],
        "err"
    );
    assert_eq!(
        later(pulls, settings(), parse(SEARCH), json!(1))["status"],
        "err"
    );
    assert_eq!(
        later(pulls, settings(), error.clone(), state.clone())["status"],
        "err"
    );
    assert_eq!(
        later(pulls, s, parse(SEARCH), state.clone())["status"],
        "err"
    );
    let s = json!({"limits": {"maxBytes": "x"}});
    assert_eq!(
        later(pulls, s, parse(SEARCH), state.clone())["status"],
        "err"
    );
    let s = json!({"llm": {"provider": "x"}});
    assert_eq!(
        later(pulls, s, parse(SEARCH), state.clone())["status"],
        "err"
    );
    let s = json!({"pano": {"ttlDays": "x"}});
    let empty = json!({"items": []});
    assert_eq!(
        later(pulls, s, empty.clone(), state.clone())["status"],
        "err"
    );
    let s = json!({"repos": {"octocat/Hello-World": {"docsWorkspaceId": 1}}});
    assert_eq!(
        later(pulls, s, empty.clone(), state.clone())["status"],
        "err"
    );
    let s = json!({"docs": {"workspaceId": 1}});
    assert_eq!(
        later(pulls, s, empty.clone(), state.clone())["status"],
        "err"
    );
    let s = json!({"notify": {"discord": {"channelId": 1}}});
    assert_eq!(later(pulls, s, empty, state.clone())["status"], "err");
    assert_eq!(
        later(written, settings(), parse(NOTES), json!(1))["status"],
        "err"
    );
    assert_eq!(
        later(written, settings(), json!({"text": "no"}), state.clone())["status"],
        "err"
    );
    let out = later(
        written,
        settings(),
        json!({"json": {"sections": "x"}}),
        state.clone(),
    );
    assert_eq!(out["summary"], "The model's notes did not fit");
    assert_eq!(later(act, settings(), json!({}), json!(1))["status"], "err");
    assert_eq!(
        later(act, settings(), error.clone(), state.clone())["status"],
        "err"
    );
    let docs = json!({"cursor": 1, "repo": "octocat/Hello-World"});
    assert_eq!(later(act, settings(), error, docs.clone())["status"], "err");
    let out = later(act, json!({}), json!("Created."), docs);
    assert_eq!(out["done"]["docsTask"], "");
    assert_eq!(
        later(act_failed, settings(), json!({}), json!(1))["status"],
        "err"
    );
    let out = later(act_failed, json!({}), Value::Null, state);
    assert_eq!(out["done"]["failed"][0], "Saving the notes to Pano: ");
}

#[test]
fn reads_releases() {
    let draft = json!({"tag_name": "d", "published_at": null, "created_at": "c"});
    assert_eq!(Release::of(&draft).at, "c");
    let list = [json!({"tag_name": "v2"}), json!({"tag_name": "v1"})];
    let (this, previous) = notes::this_and_previous(&list, "v2").unwrap();
    assert_eq!(this.tag, "v2");
    assert_eq!(previous.unwrap().at, "");
    assert_eq!(notes::this_and_previous(&list, "v3"), None);
    assert_eq!(Action::Announce.label(), "Announcing on Discord");
    let state = State {
        notes: Notes {
            headline: "h".into(),
            sections: vec![notes::Section {
                title: "Docs".into(),
                items: vec![notes::Item {
                    text: "Typos.".into(),
                    prs: vec![],
                }],
            }],
        },
        ..State::default()
    };
    assert_eq!(state.markdown(), "#  \n\nh\n\n## Docs\n\n- Typos.");
    // A previous release with no date: the search takes everything up to this one.
    let mut fake = Fake::default();
    let ran = testing::simulate(
        STEPS,
        "start",
        &parse(EXAMPLE_MANUAL),
        &json!({"repos": {"octocat/Hello-World": {}}}),
        &mut |c, t, i| {
            if t == "list_releases" {
                return Ok(
                    json!([{"tag_name": "v1.1.0", "published_at": "p"}, {"tag_name": "v1"}]),
                );
            }
            fake.answer(c, t, i)
        },
        &mut |_| None,
    );
    assert_eq!(last(&ran)["done"]["previous"], "v1");
    assert_eq!(
        fake.input_of("search_pull_requests")["query"],
        "repo:octocat/Hello-World is:pr is:merged merged:<=p"
    );
}

#[test]
fn routes_through_the_component() {
    let request = ToolRequest {
        tool: "start".into(),
        body: json!({"run": {"id": "r", "input": {"event": "push"}, "settings": {}}, "step": "start", "result": {}, "state": null}).to_string(),
        ..ToolRequest::default()
    };
    let response = ReleaseNotes::call_tool(request).unwrap();
    let out: Value = serde_json::from_str(&response.structured.unwrap()).unwrap();
    assert_eq!(out["status"], "err");
    assert!(MANIFEST.contains("\"name\": \"release-notes\""));
    assert_eq!(parse(EXAMPLE_PUBLISHED)["payload"], parse(PUBLISHED));
}

/// Try it, after an import with the package's settings example: every
/// example gets past the settings and on to its first call.
#[test]
fn every_example_runs_with_the_settings_example() {
    let package: Value = serde_json::from_str(include_str!("../workflow.json")).unwrap();
    for example in [EXAMPLE_PUBLISHED, EXAMPLE_MANUAL] {
        let input: Value = serde_json::from_str(example).unwrap();
        let step = testing::step("start", input, package["settingsExample"].clone());
        let out = testing::run(start, step);
        assert!(!out["calls"][0].is_null());
    }
}
