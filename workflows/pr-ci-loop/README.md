# CI failure → back to the agent

`pr-ci-loop` closes the loop between CI and the AgentRQ agent that opened a
pull request. When CI fails, it reads the end of the failed jobs' logs and a
decision model classifies the failure: `flaky`, `infra` or `real`. A flaky
or infra failure of a GitHub Actions run is re-run, up to `/maxReruns`
times. Anything else gets a diagnosis from the model (what failed, why, how
to fix it, which files), which goes to the agent's AgentRQ task as a
`task followUp`, so the agent picks the work up again, and to the pull
request as a comment.

The task is the one the pull request names: its title carries the task ID
in parentheses (`Add team invites (0kGogHmaqvZ)`), or its branch starts
with it (`0kGogHmaqvZ/team-invites`). With no task named (or one the
repository's workspace refuses a follow-up on), the diagnosis becomes a new
task in the repository's workspace.

## Triggers

| Intake (meshersh/mesher-hooks) | Event | |
|--------------------------------|-------|-|
| `github` | `ci.failed` | GitHub's `workflow_run` webhook: logs and re-runs through `github-actions`. |
| `buildkite` (optional) | `build.failed` | What the webhook says; no logs, no re-runs. |
| `circleci` (optional) | `workflow.failed` | What the webhook says; no logs, no re-runs. |

The run's input is the intake's `{"event", "payload"}`. A failure of a
repository that is not in `/repos` is left alone.

## Steps

```mermaid
flowchart TD
  start[Read the failure] -->|GitHub: get_job_logs| logs[Read the logs]
  start -->|Buildkite, CircleCI: decide classify| classified
  logs -->|decide classify| classified[Classify]
  classified -->|flaky or infra, re-runs left: rerun_failed_jobs| rerun[Re-run]
  classified -.->|re-run refused| rerun_failed[Re-run refused]
  classified -->|llm| diagnosed[Hand it back]
  rerun_failed -->|llm| diagnosed
  diagnosed -->|pull_request_read, task followUp, task create, comment| act[Act]
  act --> act
  act -.->|failed| act_failed[An action failed]
  act_failed --> act
```

## Connectors

| Connector | Why |
|-----------|-----|
| `github-actions` (meshersh/mesher-connectors) | Reads the failed jobs' logs (`get_job_logs`) and re-runs them (`actions_run_trigger rerun_failed_jobs`). |
| `github` (meshersh/mesher-connectors) | Reads the pull request's title (`pull_request_read`) and comments on it (`add_issue_comment`). |
| `agentrq` (agentrq/agentrq) | Follows up on the agent's task (`task followUp`), or creates one (`task create`). |
| `typesafe-jev` or `openai-decisions` (meshersh/mesher-connectors) | Classifies the failure. The import's `decide` choice sets `/decide/provider`. |
| One of `anthropic`, `openai`, `google-vertex-key`, `google-vertex` (meshersh/mesher-connectors) | Explains the failure. The import's `llm` choice sets `/llm/provider`. |

## Settings

| Setting | Default | |
|---------|---------|-|
| `/repos/<owner/repo>/workspaceId` | | The AgentRQ workspace of the repository's agents: follow-ups go to its tasks, and a new task goes there when no task is named. An entry with no workspace only diagnoses and comments. |
| `/maxReruns` | `1` | How many times a flaky or infra failure is re-run before it is diagnosed (0–5). |
| `/decide/provider` | `typesafe-jev` | `typesafe-jev` or `openai-decisions`. |
| `/decide/model` | the connector's | |
| `/llm/provider` | `anthropic` | `anthropic`, `openai`, `google-vertex-key` or `google-vertex`. |
| `/llm/model` | the connector's | |
| `/github/comment` | `true` | Comment on the pull request with the diagnosis. |
| `/logs/tailLines` | `300` | How many lines of each failed job's log to read, from the end. |
| `/limits/maxBytes` | `200000` | The most bytes of logs the model reads; the summary says when they were cut. |

```json
{
  "llm": { "provider": "anthropic" },
  "decide": { "provider": "typesafe-jev" },
  "repos": { "acme/api": { "workspaceId": "<AgentRQ workspace id>" } },
  "maxReruns": 1
}
```

## Import it

> Needs mesher with workflow import.

- **Web UI:** Discover › **Workflows** › *CI failure → back to the agent* ›
  **Import**. Pick the decision model and the model, add your repositories,
  reuse a github intake registration or make a new one (tick **Workflow
  runs**), and add Buildkite or CircleCI if you use them. Sign in to
  GitHub, GitHub Actions and AgentRQ on the last page.
- **From an assistant (`callTool`):** the `manage` connector's
  `planWorkflowImport`, then `importWorkflow`:

  ```json
  { "repo": "meshersh/mesher-workflows", "name": "pr-ci-loop", "profile": "default",
    "choices": { "decide": "typesafe-jev", "llm": "anthropic" },
    "settings": { "repos": { "acme/api": { "workspaceId": "<AgentRQ workspace id>" } } },
    "triggers": [ { "hook": "github", "registration": "new", "enabled": true,
                    "inputs": { "webhookSecret": "<a secret you choose>" } } ] }
  ```

- **CLI:**

  ```sh
  mesher workflows import meshersh/mesher-workflows/pr-ci-loop \
    --profile default --settings @settings.json --choice decide=typesafe-jev --choice llm=anthropic \
    -b '{"triggers": [{"hook": "github", "inputs": {"webhookSecret": "<a secret you choose>"}}]}'
  ```

## Try it

The wizard's **Try it** starts a run with
[`examples/ci-failed.json`](examples/ci-failed.json), a failed Actions run
on pull request 1347 of `octocat/Hello-World`. Point it at a real failed
run of yours (`repository.full_name`, `workflow_run.id`,
`workflow_run.pull_requests`) to see logs read and the task followed up;
[`examples/buildkite-build-failed.json`](examples/buildkite-build-failed.json)
and [`examples/circleci-workflow-failed.json`](examples/circleci-workflow-failed.json)
show the other CIs.

## Limits and failure modes

- GitHub re-runs a run's failed jobs together (`rerun_failed_jobs`); there
  is no tool to re-run one job alone.
- `workflow_run.pull_requests` is empty for a pull request from a fork:
  then there is no comment, and the task can come only from the branch.
- Buildkite and CircleCI runs are classified and diagnosed from their
  webhooks alone: there is no connector for their logs yet, and no re-run.
- Logs that cannot be read (expired, too large) are noted, and the model
  diagnoses from the run alone; the diagnosis says so.
- A follow-up, a new task, or a comment that fails is listed in the run's
  `failed`, and the rest go on.
