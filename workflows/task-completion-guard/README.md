# Task completion guard

`task-completion-guard` checks that an agent's completed AgentRQ task
actually shipped. When a task is completed in one of the workspaces you
guard, it searches that workspace's repository for a pull request with the
task ID in its title (`… (0kGogHmaqvZ)`, the convention agents follow). It
picks an open pull request first, then a merged one, then a closed one. It
reads the pull request's checks, then:

- **No pull request**, one **closed without merging**, or **failing
  checks**: the task's agent gets a `task followUp`, which reopens the task:
  "You completed the task but … [sent by mesher workflow
  task-completion-guard]".
- **Merged**: the pull request is posted to Discord, when a channel is set.
- **No problem** (open or merged, no check failing): a decision model checks
  whether the change likely needs a docs update. If it does, the docs
  workspace gets a task that links the pull request.

Only the workspaces in `/workspaces` are guarded, each with its repository.
A task of any other workspace (one with no repository work, such as docs or
research) is skipped, and so is a task assigned to a person.

## Triggers

| Starts on | Events | |
|-----------|--------|-|
| `agentrq` intake (meshersh/mesher-hooks) | `task.completed` | AgentRQ's signed webhook. The intake answers AgentRQ's verification handshake when you add the endpoint. |
| Manual | | `{"taskId", "workspaceId"}`, to check a task by hand. |

The import adds an agentrq registration (agentrq intake 1.0.1 or later) with
the webhook's signing secret. Add its URL in AgentRQ's webhook settings, for
the `task.completed` event.

## Steps

```mermaid
flowchart TD
  start[Read the task] -->|not guarded, or a person's| skipped([Skipped])
  start -->|search_pull_requests| found[Find the pull request]
  found -->|open or merged: get_check_runs| checked[Checks]
  found -.->|checks unreadable| checked
  found -->|none, or closed: task followUp| act[Act]
  checked -->|failing: task followUp| act
  checked -->|merged: discord sendMessage| act
  checked -->|fine: decide check, then task create| act
  act --> act
  act -.->|failed| act_failed[An action failed]
  act_failed --> act
```

## Connectors

| Connector | Why |
|-----------|-----|
| `agentrq` (agentrq/agentrq) | Follows up with the task's agent (`task followUp`) and asks the docs workspace for a docs update (`task create`). |
| `github` (meshersh/mesher-connectors) | Finds the pull request by the task ID (`search_pull_requests`, `repo:<owner/name> is:pr <task id> in:title`) and reads its checks (`pull_request_read get_check_runs`). |
| `discord` (meshersh/mesher-connectors, optional) | Posts a merged pull request (`sendMessage`). |
| `typesafe-jev` or `openai-decisions` (meshersh/mesher-connectors) | Checks whether the change likely needs a docs update (`check`). The import's `decide` choice sets `/decide/provider`. |

## Settings

| Setting | Default | |
|---------|---------|-|
| `/workspaces/<workspace id>/repo` | | The repository, `owner/name`, of each workspace to guard. Required; a workspace not listed is skipped. |
| `/docs/workspaceId` | | The workspace that gets a task when a change likely needs docs. No docs check when left out. |
| `/docs/threshold` | `0.6` | The docs check's probability from which that task is made. |
| `/notify/discord/channelId` | | The Discord channel merged pull requests are posted to; no post when left out. |
| `/decide/provider` | `typesafe-jev` | `typesafe-jev` or `openai-decisions`. |
| `/decide/model` | the connector's | |

```json
{
  "workspaces": { "<AgentRQ workspace id>": { "repo": "octocat/Hello-World" } },
  "docs": { "workspaceId": "<AgentRQ docs workspace id>", "threshold": 0.6 },
  "notify": { "discord": { "channelId": "<Discord channel id>" } },
  "decide": { "provider": "typesafe-jev" }
}
```

## Import it

> Needs mesher with workflow import.

- **Web UI:** Discover › **Workflows** › *Task completion guard* ›
  **Import**. Pick the decision model, list the workspaces to guard with
  their repositories, and add an agentrq registration. Its intake URL goes in
  AgentRQ's webhook settings, with the `task.completed` event. Sign in to
  AgentRQ, GitHub and Discord on the last page.
- **From an assistant (`callTool`):** the `manage` connector's
  `planWorkflowImport`, then `importWorkflow`:

  ```json
  { "repo": "meshersh/mesher-workflows", "name": "task-completion-guard", "profile": "default",
    "choices": { "decide": "typesafe-jev" },
    "settings": { "workspaces": { "<AgentRQ workspace id>": { "repo": "acme/api" } },
                  "docs": { "workspaceId": "<AgentRQ docs workspace id>" } },
    "triggers": [ { "hook": "agentrq", "registration": "new", "enabled": true,
                    "inputs": { "secret": "<the webhook signing secret, whsec_…>" } } ] }
  ```

- **CLI:**

  ```sh
  mesher workflows import meshersh/mesher-workflows/task-completion-guard \
    --profile default --settings @settings.json --choice decide=typesafe-jev \
    -b '{"triggers": [{"hook": "agentrq", "inputs": {"secret": "<the webhook signing secret, whsec_…>"}}]}'
  ```

## Try it

The wizard's **Try it** starts a run with one of the
[`examples`](examples): the agentrq intake's `task.completed` fixture, or a
manual `{taskId, workspaceId}`. Both name the made-up workspace
`0exampleWs1`, which the package's settings example guards: with those
settings the run goes on to look for the pull request. Change the IDs to a
task of yours, and its workspace in `/workspaces`, to see a real one
guarded.

## Limits and failure modes

- The pull request is found by the task ID in its title, as a word of its
  own. A pull request that names the task only in its branch or body is not
  found, and the agent is asked to open one.
- The search reads the 10 most recently updated matches.
- Checks still running when the task is completed do not count as failing;
  the summary says how many were still running. A failure after that is
  `pr-ci-loop`'s to report.
- If the checks cannot be read, the run notes it and treats the pull
  request as fine.
- A follow-up reopens the task. When the agent completes it again, the
  guard runs again, so each follow-up answers the agent's last completion.
- The docs check reads the task's title and body and the pull request's
  title, not its diff.
- The docs task is a new task in the docs workspace. If that workspace is
  also in `/workspaces`, its tasks are guarded too: keep it out unless its
  changes go through pull requests.
- Each follow-up and docs task counts towards AgentRQ's limits: 60
  messages and 10 new tasks a minute.
