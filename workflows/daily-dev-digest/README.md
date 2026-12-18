# Daily dev digest

`daily-dev-digest` writes your morning digest each weekday. It reads what
happened since the last one: what your AgentRQ agents finished, which
tasks wait on your answer, which issues are ongoing or blocked, which pull
requests are open, which GitHub Actions workflows are failing, and
(optionally) which Sentry errors are new. The model writes it up. It is
saved as a Pano doc that lives 14 days. When something needs you, you also
get an AgentRQ task, "N things need you", that lists those things and
links the doc. A copy can go to Discord, by email, or both.

"Needs you" counts the tasks awaiting your reply, the blocked issues and
the failing workflows. A workflow is failing when its newest finished run
on a branch ended in `failure`, `timed_out` or `startup_failure`.

## Triggers

| Schedule | Input | |
|----------|-------|-|
| `0 9 * * mon-fri` | `{}` | Weekdays at 09:00, in the time zone chosen at import. |

It reads the last 24 hours, or 72 on a Monday so the weekend is covered.
`/digest/lookbackHours`, or `lookbackHours` in a run's input, sets another
window. A manual run (`startRun`) takes the same input.

## Steps

```mermaid
flowchart TD
  start[Read the time] -->|time now| clock[Plan]
  clock -->|task changes| gathered[Gather]
  gathered -->|task listAll, issue search ×2, list_pull_requests, actions_list, search_issues| gathered
  gathered -.->|failed| gather_failed[A read failed]
  gather_failed --> gathered
  gathered -->|llm| written[Digest written]
  gather_failed -->|llm| written
  written -->|pano save, task create, discord sendMessage, gmail sendEmail| act[Act]
  act --> act
  act -.->|failed| act_failed[An action failed]
  act_failed --> act
```

A run has no fan-in: calls made together each go to their own step, and no
step sees them all. So the sources are read one after the other (about 15
steps for 5 repositories), and a source that fails is noted in the digest
("Could not read …"), not fatal.

## Connectors

| Connector | Why |
|-----------|-----|
| `time` (built in) | The time and weekday in the digest's time zone (`now`). |
| `agentrq` (agentrq/agentrq) | Reads `task changes`, the tasks awaiting a reply (`task listAll`) and the ongoing and blocked issues (`issue search`). Saves the digest (`pano save`) and creates your task (`task create`, assignee `human`). |
| `github` (meshersh/mesher-connectors, optional) | Lists each repository's open pull requests (`list_pull_requests`). |
| `github-actions` (meshersh/mesher-connectors, optional) | Lists each repository's newest finished runs (`actions_list list_workflow_runs`). |
| `sentry` (meshersh/mesher-connectors, optional) | Lists the new unresolved issues (`search_issues`), without assignees' or reporters' emails. |
| `discord` (meshersh/mesher-connectors, optional) | Posts a copy (`sendMessage`, cut to 2000 characters). |
| `google-gmail` (meshersh/mesher-connectors, optional) | Emails a copy (`sendEmail`). |
| One of `anthropic`, `openai`, `google-vertex-key`, `google-vertex` (meshersh/mesher-connectors) | Writes the digest. The import's `llm` choice sets `/llm/provider`. |

## Settings

| Setting | Default | |
|---------|---------|-|
| `/agentrq/workspaceId` | | The workspace your task goes to. With none, there is no task. |
| `/agentrq/projectId` | every project | The project whose ongoing and blocked issues are read. |
| `/repos/<owner/repo>` | | Repositories whose pull requests and CI are read, at most 10. |
| `/sentry/organizationSlug` | | The Sentry organization to read. With none, Sentry is not read. |
| `/digest/timeZone` | `UTC` | The time zone of the digest's date. Set it to the schedule's. |
| `/digest/lookbackHours` | 24, 72 on Mondays | How many hours back to read. |
| `/digest/ttlDays` | `14` | How many days the Pano doc lives. |
| `/digest/humanTask` | `true` | Create your task when something needs you. |
| `/notify/discord/channelId` | | A Discord channel for a copy. |
| `/notify/email/to` | | Who gets a copy by email. |
| `/llm/provider` | `anthropic` | `anthropic`, `openai`, `google-vertex-key` or `google-vertex`. |
| `/llm/model` | the connector's | |
| `/limits/maxBytes` | `200000` | The most bytes of gathered data the model reads. |

```json
{
  "llm": { "provider": "anthropic" },
  "agentrq": { "workspaceId": "<AgentRQ workspace id>" },
  "repos": { "acme/api": {} },
  "digest": { "timeZone": "UTC" }
}
```

## Import it

> Needs mesher with workflow import.

- **Web UI:** Discover › **Workflows** › *Daily dev digest* › **Import**.
  Pick the model, set your workspace and repositories, and on the
  schedules step set your time zone (and `/digest/timeZone` to match).
  Sign in to AgentRQ, and to GitHub, Sentry, Discord or Gmail if you use
  them.
- **From an assistant (`callTool`):** the `manage` connector's
  `planWorkflowImport`, then `importWorkflow`:

  ```json
  { "repo": "meshersh/mesher-workflows", "name": "daily-dev-digest", "profile": "default",
    "choices": { "llm": "anthropic" },
    "settings": { "agentrq": { "workspaceId": "<AgentRQ workspace id>" }, "repos": { "acme/api": {} },
                  "digest": { "timeZone": "Europe/Istanbul" } },
    "schedules": [ { "index": 0, "enabled": true, "timeZone": "Europe/Istanbul" } ] }
  ```

- **CLI:**

  ```sh
  mesher workflows import meshersh/mesher-workflows/daily-dev-digest \
    --profile default --settings @settings.json --choice llm=anthropic
  ```

## Try it

**Try it** runs [`examples/morning.json`](examples/morning.json) (`{}`):
today's digest, as the schedule would make it.
[`examples/last-week.json`](examples/last-week.json) reads the last 168
hours.

## Limits and failure modes

- The schedule's time zone and `/digest/timeZone` are set separately. The
  import sets the first. Keep the second the same, or the digest's date
  can be a day off around midnight.
- `task changes` reads at most 100 changed tasks and `task listAll` at
  most 50 awaiting ones. Each repository's newest 30 pull requests and 30
  runs are read, and Sentry's 10 newest issues.
- "Failing" CI means a workflow whose newest finished run on a branch
  failed. A run still in progress is not counted.
- What is gathered is cut to `/limits/maxBytes` before the model reads it.
- A read, a save or a copy that fails is listed in the run's `failed`, and
  the rest go on. Without a saved doc, your task has no link.
