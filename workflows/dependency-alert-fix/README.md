# Security alert → upgrade task

`dependency-alert-fix` turns a security alert into an upgrade an agent can
make. It reads an alert from Dependabot, GitHub code scanning or secret
scanning, or Snyk, and normalises it to one shape: the repository, the
package (or rule, or kind of secret), the versions in use and the first
fixed version when the alert gives them, the severity, whether the
dependency is used at runtime, and a **key** that identifies the alert. If
an open AgentRQ issue already carries that key, the run ends. Otherwise a
decision model scores how exploitable and relevant the alert is, from 0
(ignorable) to 3 (critical), weighing the severity, the dependency's scope
and whether a fix exists. The model then writes a short advisory and an
upgrade plan.

- **At or above `/threshold`** the alert is filed as a `high` AgentRQ issue
  (`urgent` when its severity is critical) and dispatched with
  `issue workOn` to the repository's workspace: "bump X to Y, run the
  tests, open a pull request".
- **Below it** the alert is filed at `low` priority and not dispatched.

| Source | Key | What the agent is asked |
|--------|-----|-------------------------|
| Dependabot | `dependabot:<owner/repo>#<n>` | Bump the package to the first patched version (or mitigate when there is none). |
| Code scanning | `code-scanning:<owner/repo>#<n>` | Fix the code the alert points at. |
| Secret scanning | `secret-scanning:<owner/repo>#<n>` | Revoke and rotate the secret and move it out of the code. |
| Snyk | `snyk:<issue id>@<project>` | Bump the package to the nearest fixed version. |

The issue's title ends with the key in brackets
(`Bump lodash to 4.17.21 in acme/web [dependabot:acme/web#4]`), which is
what the next alert searches for.

## Triggers

| Intake (meshersh/mesher-hooks) | Events | |
|--------------------------------|--------|-|
| `github` | `dependabot.alert` | A Dependabot alert was opened, reopened or reintroduced. |
| `github` | `security.alert` | A code scanning or secret scanning alert was opened or reopened, or a secret was found public. |
| `snyk` (optional) | `issues.found` | A project's test found new issues at or above the intake's severity. The run takes the issue with the highest priority score and counts the others. |

The run's input is the intake's `{"event", "payload"}`.

## Steps

```mermaid
flowchart TD
  start[Read the alert] -->|issue search| searched[Deduplicate]
  start -.->|search failed| searched
  searched -->|open issue with the key| done([Skipped])
  searched -->|decide score| scored[Score]
  scored -->|llm| advised[Advisory]
  advised -->|issue create, then issue workOn at or above /threshold| act[Act]
  act --> act
  act -.->|failed| act_failed[An action failed]
  act_failed --> act
```

## Connectors

| Connector | Why |
|-----------|-----|
| `agentrq` (agentrq/agentrq) | Finds an open issue for the alert (`issue search`), files it (`issue create`, with `priority`) and dispatches it (`issue workOn`). |
| `typesafe-jev` or `openai-decisions` (meshersh/mesher-connectors) | Scores how exploitable and relevant the alert is (`score`, four levels). The import's `decide` choice sets `/decide/provider`. |
| One of `anthropic`, `openai`, `google-vertex-key`, `google-vertex` (meshersh/mesher-connectors) | Writes the advisory and the upgrade plan. The import's `llm` choice sets `/llm/provider`. |

## Settings

| Setting | Default | |
|---------|---------|-|
| `/agentrq/projectId` | | The AgentRQ project alerts are filed in. Required. |
| `/repos/<owner/repo>/workspaceId` | | The workspace whose agent gets the repository's upgrades. |
| `/repos/<owner/repo>/projectId` | `/agentrq/projectId` | A project of the repository's own. |
| `/defaultWorkspaceId` | | The workspace for a repository `/repos` does not list (and for a Snyk project with no GitHub repository). Without it, such an alert is filed but not dispatched. |
| `/threshold` | `2` | The score (0 ignorable, 1 low, 2 relevant, 3 critical) from which an alert is filed `high` (or `urgent`) and dispatched; below it, it is filed `low`. |
| `/decide/provider` | `typesafe-jev` | `typesafe-jev` or `openai-decisions`. |
| `/decide/model` | the connector's | |
| `/llm/provider` | `anthropic` | `anthropic`, `openai`, `google-vertex-key` or `google-vertex`. |
| `/llm/model` | the connector's | |

```json
{
  "llm": { "provider": "anthropic" },
  "decide": { "provider": "typesafe-jev" },
  "agentrq": { "projectId": "<AgentRQ project id>" },
  "repos": { "octocat/Hello-World": { "workspaceId": "<AgentRQ workspace id>" } },
  "threshold": 2
}
```

## Import it

> Needs mesher with workflow import.

- **Web UI:** Discover › **Workflows** › *Security alert → upgrade task* ›
  **Import**. Pick the decision model and the model, set the project and
  your repositories' workspaces, and add a github registration (with the
  Dependabot, code scanning and secret scanning alert events) and, if you
  use Snyk, a snyk one. Sign in to AgentRQ on the last page.
- **From an assistant (`callTool`):** the `manage` connector's
  `planWorkflowImport`, then `importWorkflow`:

  ```json
  { "repo": "meshersh/mesher-workflows", "name": "dependency-alert-fix", "profile": "default",
    "choices": { "decide": "typesafe-jev", "llm": "anthropic" },
    "settings": { "agentrq": { "projectId": "<AgentRQ project id>" },
                  "repos": { "acme/web": { "workspaceId": "<AgentRQ workspace id>" } } },
    "triggers": [ { "hook": "github", "registration": "new", "enabled": true,
                    "inputs": { "webhookSecret": "<a secret you choose>" } },
                  { "hook": "snyk", "registration": "new", "enabled": true,
                    "inputs": { "secret": "<a secret you choose>" } } ] }
  ```

- **CLI:**

  ```sh
  mesher workflows import meshersh/mesher-workflows/dependency-alert-fix \
    --profile default --settings @settings.json --choice decide=typesafe-jev --choice llm=anthropic \
    -b '{"triggers": [{"hook": "github", "inputs": {"webhookSecret": "<a secret you choose>"}}]}'
  ```

## Try it

The wizard's **Try it** starts a run with one of the
[`examples`](examples): a Dependabot alert, a code scanning alert, a secret
scanning alert or a Snyk test that found new issues. The code scanning,
secret scanning and Snyk examples are the intakes' own fixtures; the
Dependabot one follows GitHub's documented `dependabot_alert` payload (see
Limits). Add `octocat/Hello-World` (or, for Snyk, `snyk/goof`) to
`/repos` with a workspace, or set `/defaultWorkspaceId`, to see one
dispatched.

## Limits and failure modes

- The dedupe looks for the key in the titles of open issues in the
  project. An issue filed by hand, or with its title changed, is not
  found, and a second one is filed.
- If the search fails, the run goes on without the dedupe and notes that.
- Dependabot does not say which version is installed, only the vulnerable
  range and the first patched version. Snyk does not say whether a
  dependency is used at runtime, so its scope is `unknown`; neither do code
  or secret scanning alerts, which have no package.
- A Snyk test that found several new issues files one: the one with the
  highest priority score (else the highest severity). The issue says how
  many others there were; the next test files the next one.
- The model is told to use only the versions the alert gives. The title and
  the ask use the alert's fixed version, never the model's.
- A secret scanning alert names the kind of secret, never the secret, and
  so does everything this workflow writes.
- When the issue cannot be filed, nothing is dispatched, and the run's
  `failed` says why.
- Each dispatched issue makes an AgentRQ task. AgentRQ allows at most 10 new
  tasks a minute, so a burst of alerts (a new advisory across many
  repositories) can be refused.
- mesher-hooks has no `dependabot_alert` fixture yet, so this one follows
  GitHub's documentation and the intake's own test.
