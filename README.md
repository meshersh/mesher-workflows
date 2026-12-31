# mesher workflows

Ready-made workflows for [mesher](https://mesher.sh). Each is a
`wasm32-wasip2` component built with the mesher-sdk workflow API, packaged
with what an import needs: the connectors it uses and why, the intakes that
start it, a settings schema with an example, a README and example inputs.
Import one and mesher installs the workflow, the connectors and the intakes,
then lists the sign-ins left to do.

## Catalogue

| Workflow | What it does | Starts on | Connectors |
|----------|--------------|-----------|------------|
| [**Spec → AgentRQ project**](workflows/spec-to-agentrq) (`spec-to-agentrq`) | Plans a spec (inline or a Pano doc) into an AgentRQ project: milestones, issues, blockers. Then hands the unblocked issues to an agent workspace, after your review if you want one. | manual | agentrq, an LLM |
| [**GitHub issue triage → AgentRQ**](workflows/github-issue-triage) (`github-issue-triage`) | Classifies and scores every new GitHub issue and checks for duplicates. Files it in AgentRQ and sends serious bugs straight to an agent. Comments on and labels the issue. | github `issue.opened`, `issue.reopened` | github, agentrq, a decision model, an LLM |
| [**CI failure → back to the agent**](workflows/pr-ci-loop) (`pr-ci-loop`) | Reads the failed jobs' logs and re-runs flaky ones. A real failure goes back to the AgentRQ agent that opened the pull request as a diagnosis, plus a comment on the pull request. | github `ci.failed`; buildkite `build.failed`, circleci `workflow.failed` (optional) | github-actions, github, agentrq, a decision model, an LLM |
| [**Pull request review**](workflows/pr-review) (`pr-review`) | One or two models review the diff. A decision model drops each finding the diff does not support, and the rest are posted as one review. Blocking findings go back to the AgentRQ task named in the pull request. | github `pr.opened`, `pr.review_requested` | github, agentrq, a decision model, one or two LLMs |
| [**Incident → AgentRQ fix**](workflows/incident-to-fix) (`incident-to-fix`) | Normalises an alert and skips it if it is already open in AgentRQ. Otherwise it scores the alert and writes a root-cause hypothesis, using the Sentry event when there is one. It files the alert as an urgent or high issue, dispatches it to the service's workspace and posts it to Discord. | sentry `issue.created`, `issue.regressed`, `issue.escalating`; datadog `monitor.triggered`, alertmanager `alert.firing`, pagerduty `incident.triggered` (optional) | agentrq, sentry, discord, a decision model, an LLM |
| [**Release notes**](workflows/release-notes) (`release-notes`) | Groups the pull requests merged since the previous release into notes. Saves them to Pano, asks the docs workspace to publish the changelog, and announces the release on Discord. | github `release.published`; manual `{repo, tag}` | github, agentrq, discord, an LLM |
| [**Daily dev digest**](workflows/daily-dev-digest) (`daily-dev-digest`) | Each weekday morning: what shipped, what is blocked, what waits on you, pull requests to review, failing CI and new errors. Saved as a Pano doc, with a task for you ("N things need you") and an optional Discord or Gmail copy. | schedule `0 9 * * mon-fri` (time zone set at import) | agentrq, github, github-actions, sentry, discord, google-gmail, an LLM |
| [**Security alert → upgrade task**](workflows/dependency-alert-fix) (`dependency-alert-fix`) | Scores each security alert for exploitability and relevance (severity, runtime or development dependency, a fix or none) and writes an advisory and an upgrade plan. At or above the threshold it is filed in AgentRQ and dispatched to the repository's agents ("bump X to Y, run the tests, open a PR"); below it, it is filed at low priority. | github `dependabot.alert`, `security.alert`; snyk `issues.found` (optional) | agentrq, a decision model, an LLM |
| [**Model eval**](workflows/model-eval) (`model-eval`) | Runs a prompt suite (inline or in a Pano doc) against Anthropic, OpenAI and Google Vertex models and has a decision model judge every answer. The results table goes to Pano; a pass rate below the threshold, or a drop since the last run, files an AgentRQ issue. | manual; schedule `0 2 * * *` (time zone set at import) | anthropic, openai, google-vertex-key, agentrq, a decision model |
| [**Task completion guard**](workflows/task-completion-guard) (`task-completion-guard`) | When an agent completes an AgentRQ task, finds its pull request by the task ID. No pull request, one closed unmerged, or failing checks go back to the agent as a follow-up. A merged one can be posted to Discord, and a likely docs change becomes a task for the docs workspace. | agentrq `task.completed` (optional); manual `{taskId, workspaceId}` | agentrq, github, discord, a decision model |

The LLM is your pick of `anthropic`, `openai`, `google-vertex-key` or
`google-vertex`. The decision model is `typesafe-jev` or `openai-decisions`.
The index of the packages is [`mesher-workflows.json`](mesher-workflows.json).

## Import a workflow

> Needs mesher with workflow import. Until then, the packages here can be
> checked and built but not imported.

Every import does the same thing: it plans first, saying what it will
install, reuse and ask for, and changes nothing. Then it applies the plan.
That covers the workflow component, its connectors, their exposure in the
profile, the settings, the intakes with their routes, and the schedules. A
second import resumes or upgrades and never duplicates.

- **Web UI:** Discover › **Workflows**, open a workflow, then **Import**.
  The wizard has five steps:
  1. Overview: the workflow's README.
  2. Choices and settings: the model to use, and the settings, prefilled from the example.
  3. Triggers and schedules: reuse an intake registration or make a new one.
  4. Review the plan, then import.
  5. Finish: sign-in buttons, each new intake URL with its vendor's setup steps, and **Try it**, which starts a run with one of the package's examples.
- **From an assistant (`callTool`):** the `manage` connector has
  `searchWorkflows`, `planWorkflowImport` and `importWorkflow`, so you can
  ask Claude, Cursor or Gemini to "import the CI loop workflow":

  ```json
  {
    "repo": "meshersh/mesher-workflows",
    "name": "pr-ci-loop",
    "profile": "default",
    "choices": { "llm": "anthropic", "decide": "typesafe-jev" },
    "settings": { "repos": { "acme/api": { "workspaceId": "<AgentRQ workspace id>" } } },
    "triggers": [ { "hook": "github", "registration": "new", "enabled": true } ]
  }
  ```

  A trigger names its intake in the `hook` key.

- **CLI:**

  ```sh
  mesher workflows import meshersh/mesher-workflows/pr-ci-loop \
    --profile default --settings @settings.json --choice llm=anthropic
  ```

Each workflow's README covers its settings, its triggers, and how to try
it.

## Releases

Each workflow is released on its own with the tag `<name>-v<version>`, its
manifest's version. The release has the assets `<name>.wasm` and
`<name>.wasm.sha256`. An import reads the package, README and manifest at
that tag, and the component's embedded manifest must equal the package's
manifest.

## Known gaps

What these workflows need and cannot have yet, and where it should be
fixed:

| Gap | Effect here | Fix in |
|-----|-------------|--------|
| No connector reads Buildkite or CircleCI logs or re-runs their builds. | `pr-ci-loop` diagnoses those failures from the webhook alone. | mesher-connectors |
| The GitHub MCP server re-runs a run's failed jobs, not one job. | `pr-ci-loop` re-runs every failed job of the run. | github-mcp-server (upstream) |
| No tool edits a release's body (checked against github-mcp-server, December 2026). | `release-notes` leaves the release body as it is. The notes go to Pano, the docs workspace and Discord. | mesher-connectors (or github-mcp-server upstream) |
| `issue create`'s `description`, `priority` and `milestoneId`, and `issue search`'s `status` and `blocked` filters, are in AgentRQ's closed code and not in its `help`. | `spec-to-agentrq`, `github-issue-triage`, `incident-to-fix` and `daily-dev-digest` send them as the web app does. | agentrq |
| A workflow's `uses` lists every option of a choice. | mesher must not refuse a run because an option that was not chosen is not installed. | mesher |
| A package's choice installs one option. | `pr-review`'s second reviewer (`/review/providers`) has to be installed by hand. | mesher-sdks (package format) and mesher (import) |
| A run has no fan-in: no step sees the answers of calls made together. | Reads and actions that could run in parallel run one after the other. `model-eval` asks and judges its case × model pairs one at a time, two steps each, so a run judges at most 45 pairs. | mesher-sdk and mesher (a join step) |
| A scheduled run does not know its schedule's time zone. | `daily-dev-digest` takes its date's time zone from `/digest/timeZone`, which has to be kept the same as the schedule's. | mesher (the schedule's time zone in the run) |
| mesher-intakes has no fixtures for github `pr.opened`, `pr.review_requested`, `release.published` or `dependabot.alert`, sentry `issue.created`, datadog `monitor.triggered`, or a whole PagerDuty V3 webhook. | The fixtures here are derived from the intakes' own samples and docs. | mesher-intakes |
| `pano save` answers no absolute URL. | Links to a Pano doc are relative (`/pano/<id>`): they work inside AgentRQ, not in Discord or email. | agentrq |
| The agentrq intake's catalog entry is still being fixed. | `task-completion-guard` marks its `agentrq` trigger optional, and an import may warn about it until the entry is fixed. | mesher-connectors (the catalog) |

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for the checks, and
[docs/authoring.md](docs/authoring.md) for how to write a workflow.

## Licence

Apache-2.0. See [LICENSE](LICENSE).
