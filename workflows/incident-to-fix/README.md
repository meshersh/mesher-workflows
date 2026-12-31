# Incident → AgentRQ fix

`incident-to-fix` turns a production alert into work an agent can start on.
It reads an alert from Sentry, Datadog, Alertmanager or PagerDuty and
normalises it to one shape: a title, the service, the vendor's severity, a
link, and a **key** that identifies the alert. If an open AgentRQ issue
already carries that key, the alert is already being handled and the run
ends. Otherwise a decision model scores how urgent it is, and the model
writes a root-cause hypothesis. For a Sentry issue, it first reads the
issue's latest event and stack trace. The alert is then filed as an
`urgent` or `high` AgentRQ issue, dispatched with `issue workOn` to the
service's workspace, and posted to Discord.

| Source | Key |
|--------|-----|
| Sentry | the issue's short ID, such as `API-1A` |
| Datadog | `dd-<monitor id>` |
| Alertmanager | `am-<fingerprint>` |
| PagerDuty | `pd-<incident id>` |

The issue's title ends with the key in brackets (`… [API-1A]`), which is
what the next alert searches for.

## Triggers

| Intake (meshersh/mesher-hooks) | Events | |
|--------------------------------|--------|-|
| `sentry` | `issue.created`, `issue.regressed`, `issue.escalating` | Service: the Sentry project's slug. |
| `datadog` (optional) | `monitor.triggered` | Service: the `service:` tag, from `$TAGS` or `$ALERT_SCOPE`. |
| `alertmanager` (optional) | `alert.firing` | Service: the alert's `service` label, else its `job`. |
| `pagerduty` (optional) | `incident.triggered` | Service: the PagerDuty service's name. |

The run's input is the intake's `{"event", "payload"}`.

## Steps

```mermaid
flowchart TD
  start[Read the alert] -->|issue search| searched[Deduplicate]
  start -.->|search failed| searched
  searched -->|open issue with the key| done([Skipped])
  searched -->|decide score| scored[Score]
  scored -->|Sentry: get_issue_details| sentry_read[Read the Sentry event]
  scored -->|llm| hypothesised[Hypothesis]
  sentry_read -->|llm| hypothesised
  hypothesised -->|issue create, issue workOn, discord sendMessage| act[Act]
  act --> act
  act -.->|failed| act_failed[An action failed]
  act_failed --> act
```

## Connectors

| Connector | Why |
|-----------|-----|
| `agentrq` (agentrq/agentrq) | Finds an open issue for the alert (`issue search`), files it (`issue create`, with `priority`) and dispatches it (`issue workOn`). |
| `sentry` (meshersh/mesher-connectors, optional) | Reads a Sentry issue's latest event and stack trace (`get_issue_details`). |
| `discord` (meshersh/mesher-connectors, optional) | Posts the incident (`sendMessage`). |
| `typesafe-jev` or `openai-decisions` (meshersh/mesher-connectors) | Scores how urgent it is, from low to urgent (`score`). The import's `decide` choice sets `/decide/provider`. |
| One of `anthropic`, `openai`, `google-vertex-key`, `google-vertex` (meshersh/mesher-connectors) | Writes the root-cause hypothesis. The import's `llm` choice sets `/llm/provider`. |

## Settings

| Setting | Default | |
|---------|---------|-|
| `/agentrq/projectId` | | The AgentRQ project incidents are filed in. Required. |
| `/services/<service>/workspaceId` | | The workspace whose agent gets the service's incidents. |
| `/services/<service>/projectId` | `/agentrq/projectId` | A project of the service's own. |
| `/defaultWorkspaceId` | | The workspace for a service `/services` does not list. Without it, such an incident is filed but not dispatched. |
| `/incident/urgentAt` | `2.5` | The score (0 low, 1 medium, 2 high, 3 urgent) from which an incident is filed as `urgent`; below it, `high`. |
| `/sentry/read` | `true` | Read a Sentry issue's latest event before the hypothesis. |
| `/notify/discord/channelId` | | The Discord channel to post to; no post when left out. |
| `/decide/provider` | `typesafe-jev` | `typesafe-jev` or `openai-decisions`. |
| `/decide/model` | the connector's | |
| `/llm/provider` | `anthropic` | `anthropic`, `openai`, `google-vertex-key` or `google-vertex`. |
| `/llm/model` | the connector's | |

```json
{
  "llm": { "provider": "anthropic" },
  "decide": { "provider": "typesafe-jev" },
  "agentrq": { "projectId": "<AgentRQ project id>" },
  "services": { "checkout": { "workspaceId": "<AgentRQ workspace id>" } },
  "notify": { "discord": { "channelId": "<Discord channel id>" } }
}
```

## Import it

> Needs mesher with workflow import.

- **Web UI:** Discover › **Workflows** › *Incident → AgentRQ fix* ›
  **Import**. Pick the decision model and the model, set the project and
  your services' workspaces, and add a registration for each alert source
  you use (Sentry is required; Datadog, Alertmanager and PagerDuty are
  optional). Each new intake URL comes with its vendor's setup steps. Sign in
  to AgentRQ, Sentry and Discord on the last page.
- **From an assistant (`callTool`):** the `manage` connector's
  `planWorkflowImport`, then `importWorkflow`:

  ```json
  { "repo": "meshersh/mesher-workflows", "name": "incident-to-fix", "profile": "default",
    "choices": { "decide": "typesafe-jev", "llm": "anthropic" },
    "settings": { "agentrq": { "projectId": "<AgentRQ project id>" },
                  "services": { "checkout": { "workspaceId": "<AgentRQ workspace id>" } } },
    "triggers": [ { "hook": "sentry", "registration": "new", "enabled": true,
                    "inputs": { "clientSecret": "<the integration client secret>" } },
                  { "hook": "pagerduty", "registration": "new", "enabled": true,
                    "inputs": { "secret": "<the webhook signing secret>" } } ] }
  ```

- **CLI:**

  ```sh
  mesher workflows import meshersh/mesher-workflows/incident-to-fix \
    --profile default --settings @settings.json --choice decide=typesafe-jev --choice llm=anthropic \
    -b '{"triggers": [{"hook": "sentry", "inputs": {"clientSecret": "<the integration client secret>"}}]}'
  ```

## Try it

The wizard's **Try it** starts a run with one of the
[`examples`](examples): a new, regressed or escalating Sentry issue, a
Datadog monitor, an Alertmanager alert or a PagerDuty incident. Each is
the vendor's sample payload. Set `/services` for the example's service
(`python`, `checkout`, `api` or `API Service`) to see it dispatched.

## Limits and failure modes

- The dedupe looks for the key in the titles of open issues in the
  project. An issue filed by hand, or with its title changed, is not
  found, and a second one is filed.
- If the search fails, the run goes on without the dedupe and notes that.
- The Sentry event is read through Sentry's MCP server, so the hypothesis
  has a stack trace. The other sources have only what their webhook says.
  A failed read is noted, and the model works from the alert alone.
- Datadog does not escape the values it fills into its payload template, so
  an alert title containing `"` is refused by the intake before this runs.
- When the issue cannot be filed, nothing is dispatched. The Discord post
  says the issue was not filed, and the run's `failed` says why.
- Each new issue makes an AgentRQ task when it is dispatched. AgentRQ
  allows at most 10 new tasks a minute, so a burst of alerts can be
  refused.
