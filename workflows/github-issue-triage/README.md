# GitHub issue triage → AgentRQ

`github-issue-triage` triages every new GitHub issue into AgentRQ. A
decision model classifies it (`bug`, `feature`, `question`, `docs` or
`chore`) and scores its severity (`low` to `critical`). The workflow looks
for the same issue among the open issues of the repository's AgentRQ
project, and a model checks those candidates and writes the AgentRQ issue:
a title and a description an agent can act on. Unless it is a duplicate,
the issue is filed in AgentRQ, and a bug at or above `/triage/dispatchAt`
goes straight to the repository's agent workspace with `issue workOn`. The
GitHub issue gets a comment saying what happened, and labels for its kind
and severity.

## Triggers

The github intake (meshersh/mesher-hooks), events `issue.opened` and
`issue.reopened`. The run's input is the intake's `{"event", "payload"}`,
the payload being GitHub's `issues` webhook as GitHub sent it. An issue of
a repository that is not in `/repos` is left alone, and so is any other
event.

## Steps

```mermaid
flowchart TD
  start[Read the issue] -->|decide classify| classified[Classify]
  classified -->|decide score| scored[Score]
  scored -->|agentrq issue search| searched[Check for duplicates]
  searched -->|llm| drafted[Decide]
  drafted -->|issue create / comment| act[Act]
  act -->|issue workOn, comment, labels| act
  act -.->|failed| act_failed[An action failed]
  act_failed --> act
```

After the model's draft the run acts in order: file the issue in AgentRQ
(not for a duplicate), dispatch it (a bug at or over the threshold, with a
workspace), comment on the GitHub issue, label it. An action that fails is
noted and the next one goes on; nothing is dispatched for an issue that was
not filed.

## Connectors

| Connector | Why |
|-----------|-----|
| `github` (meshersh/mesher-connectors) | Comments on and labels the GitHub issue (`add_issue_comment`, `issue_write`). |
| `agentrq` (agentrq/agentrq) | Searches the project for duplicates, files the issue, dispatches bugs (`issue search`, `issue create`, `issue workOn`). |
| `typesafe-jev` or `openai-decisions` (meshersh/mesher-connectors) | Classifies the issue and scores its severity. The import's `decide` choice sets `/decide/provider`. |
| One of `anthropic`, `openai`, `google-vertex-key`, `google-vertex` (meshersh/mesher-connectors) | Checks the duplicates and writes the AgentRQ issue. The import's `llm` choice sets `/llm/provider`. |

## Settings

| Setting | Default | |
|---------|---------|-|
| `/repos/<owner/repo>/projectId` | required | The AgentRQ project the repository's issues are filed in. |
| `/repos/<owner/repo>/workspaceId` | | The AgentRQ workspace whose agent gets its serious bugs; without one nothing is dispatched. |
| `/decide/provider` | `typesafe-jev` | `typesafe-jev` or `openai-decisions`. |
| `/decide/model` | the connector's | |
| `/llm/provider` | `anthropic` | `anthropic`, `openai`, `google-vertex-key` or `google-vertex`. |
| `/llm/model` | the connector's | |
| `/triage/dispatchAt` | `high` | The lowest severity of a bug that goes to an agent. |
| `/github/comment` | `true` | Comment on the GitHub issue. |
| `/github/labels` | `true` | Label the GitHub issue `<kind>` and `severity: <level>` (and `duplicate`). |
| `/limits/maxBytes` | `200000` | The most bytes of the issue's body the models read. |

```json
{
  "repos": {
    "acme/api": { "projectId": "<AgentRQ project id>", "workspaceId": "<AgentRQ workspace id>" }
  },
  "decide": { "provider": "typesafe-jev" },
  "llm": { "provider": "anthropic" },
  "triage": { "dispatchAt": "high" }
}
```

## Import it

> Needs mesher with workflow import.

- **Web UI:** Discover › **Workflows** › *GitHub issue triage → AgentRQ* ›
  **Import**. Pick the decision model and the model, add your repositories,
  reuse a github intake registration or make a new one, then follow the intake
  URL's GitHub steps (tick the **Issues** event) and sign in to GitHub and
  AgentRQ on the last page.
- **From an assistant (`callTool`):** the `manage` connector's
  `planWorkflowImport`, then `importWorkflow`:

  ```json
  { "repo": "meshersh/mesher-workflows", "name": "github-issue-triage", "profile": "default",
    "choices": { "decide": "typesafe-jev", "llm": "anthropic" },
    "settings": { "repos": { "acme/api": { "projectId": "<AgentRQ project id>" } } },
    "triggers": [ { "hook": "github", "registration": "new", "enabled": true,
                    "inputs": { "webhookSecret": "<a secret you choose>" } } ] }
  ```

- **CLI:**

  ```sh
  mesher workflows import meshersh/mesher-workflows/github-issue-triage \
    --profile default --settings @settings.json --choice decide=typesafe-jev --choice llm=anthropic \
    -b '{"triggers": [{"hook": "github", "inputs": {"webhookSecret": "<a secret you choose>"}}]}'
  ```

## Try it

The wizard's **Try it** starts a run with
[`examples/issue-opened.json`](examples/issue-opened.json), a bug report on
`octocat/Hello-World`: put that repository in `/repos` first, or change the
example's `repository.full_name` to one of yours. Note that the run really
files, comments and labels.

## Limits and failure modes

- A duplicate is only one of the open issues the search finds by the
  title's words (at most 10); the model must name it exactly, or the issue
  is filed.
- A search that fails counts as no candidates. A filing, dispatch, comment
  or label that fails is listed in the run's `failed`, and the rest go on.
- The comment names the AgentRQ issue (`ENG-42`): leave `/github/comment`
  off on a public repository if that should stay private.
- Pull requests are not issues here: GitHub sends them as `pull_request`
  events, which this workflow does not read.
