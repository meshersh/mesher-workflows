# Release notes

`release-notes` writes the notes for a release once it is published. It
finds the release before this one, searches the pull requests merged
between the two, and has the model group them into sections such as New,
Fixes and Maintenance. Each item names its pull requests. Then it:

1. saves the notes as an AgentRQ **Pano doc**;
2. creates a task in the **docs workspace** to publish the changelog, with
   the notes and a link to the doc;
3. announces the release on **Discord**.

These are three independent actions. A run has no fan-in, so they go one
after the other, and one that fails does not stop the others.

The previous release is the next older one in `list_releases` that is not
a draft. It must also not be a prerelease, unless this release is one: a
`v1.2.0` counts from `v1.1.0` and skips `v1.2.0-rc.1`, while
`v1.2.0-rc.2` counts from `v1.2.0-rc.1`. The first release counts every
pull request merged before it.

**The release body is not updated.** GitHub's MCP server has no tool that
edits a release, so the notes go to Pano, the docs workspace and Discord
instead. The run's outcome says so (`releaseBody`), and the gap is
recorded in the repository's README.

## Triggers

| Trigger | |
|---------|-|
| github `release.published` (meshersh/mesher-hooks) | A release was published. |
| Manual: `startRun` with `{"repo": "owner/name", "tag": "v1.1.0"}` | Notes for any release, again or late. |

A release of a repository that is not in `/repos` is left alone.

## Steps

```mermaid
flowchart TD
  start[Read the release] -->|list_releases| releases[Find the previous release]
  releases -->|search_pull_requests| pulls[Collect the pull requests]
  pulls -->|llm| written[Notes written]
  pulls -->|none merged| act
  written -->|pano save, task create, discord sendMessage| act[Act]
  act --> act
  act -.->|failed| act_failed[An action failed]
  act_failed --> act
```

## Connectors

| Connector | Why |
|-----------|-----|
| `github` (meshersh/mesher-connectors) | Lists the releases (`list_releases`) and searches the merged pull requests (`search_pull_requests`, `is:merged merged:<previous>..<this>`). |
| `agentrq` (agentrq/agentrq) | Saves the notes (`pano save`) and asks the docs workspace to publish them (`task create`). |
| `discord` (meshersh/mesher-connectors, optional) | Announces the release (`sendMessage`). |
| One of `anthropic`, `openai`, `google-vertex-key`, `google-vertex` (meshersh/mesher-connectors) | Groups the pull requests into notes. The import's `llm` choice sets `/llm/provider`. |

## Settings

| Setting | Default | |
|---------|---------|-|
| `/repos/<owner/repo>` | | The repositories whose releases get notes. |
| `/repos/<owner/repo>/docsWorkspaceId` | `/docs/workspaceId` | The docs workspace for this repository. |
| `/docs/workspaceId` | | The AgentRQ workspace that publishes the changelog. With none, there is no docs task. |
| `/pano/ttlDays` | AgentRQ's | How many days the Pano doc lives. |
| `/notes/maxPullRequests` | `100` | The most merged pull requests the notes are written from, newest first (1–100). The notes say when there were more. |
| `/notify/discord/channelId` | | The Discord channel to announce in. With none, there is no announcement. |
| `/llm/provider` | `anthropic` | `anthropic`, `openai`, `google-vertex-key` or `google-vertex`. |
| `/llm/model` | the connector's | |
| `/limits/maxBytes` | `200000` | The most bytes of pull request titles the model reads. |

```json
{
  "llm": { "provider": "anthropic" },
  "repos": { "acme/api": {} },
  "docs": { "workspaceId": "<AgentRQ docs workspace id>" },
  "notify": { "discord": { "channelId": "<Discord channel id>" } }
}
```

## Import it

> Needs mesher with workflow import.

- **Web UI:** Discover › **Workflows** › *Release notes* › **Import**.
  Pick the model, add your repositories and the docs workspace, and reuse a
  github intake registration or make a new one (tick **Releases**). Sign in
  to GitHub, AgentRQ and Discord on the last page.
- **From an assistant (`callTool`):** the `manage` connector's
  `planWorkflowImport`, then `importWorkflow`:

  ```json
  { "repo": "meshersh/mesher-workflows", "name": "release-notes", "profile": "default",
    "choices": { "llm": "anthropic" },
    "settings": { "repos": { "acme/api": {} }, "docs": { "workspaceId": "<AgentRQ docs workspace id>" } },
    "triggers": [ { "hook": "github", "registration": "new", "enabled": true,
                    "inputs": { "webhookSecret": "<a secret you choose>" } } ] }
  ```

- **CLI:**

  ```sh
  mesher workflows import meshersh/mesher-workflows/release-notes \
    --profile default --settings @settings.json --choice llm=anthropic \
    -b '{"triggers": [{"hook": "github", "inputs": {"webhookSecret": "<a secret you choose>"}}]}'
  ```

## Try it

**Try it** offers two examples. [`examples/manual.json`](examples/manual.json)
is `{"repo": "octocat/Hello-World", "tag": "v1.1.0"}`: put one of your
repositories and a tag there. [`examples/release-published.json`](examples/release-published.json)
is a `release.published` webhook for the same release.

## Limits and failure modes

- Only the newest 30 releases are read. A tag older than that stops the
  run ("is not among the newest 30 releases").
- The search finds pull requests merged between the two releases'
  publication times, on any branch. A backport merged to another branch in
  that window is included.
- At most 100 pull requests (`/notes/maxPullRequests`) are read. The notes
  say when there were more.
- With nothing merged, there is no model call. The notes say no pull
  requests were merged, and they are still saved and sent.
- A save, task or announcement that fails is listed in the run's
  `failed`, and the others still go. Without a saved doc, the docs task
  carries the notes but no link.
