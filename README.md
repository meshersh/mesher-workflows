# mesher workflows

Ready-made workflows for [mesher](https://mesher.sh). Each is a
`wasm32-wasip2` component built with the mesher-sdk workflow API, packaged
with what an import needs: the connectors it uses and why, the hooks that
start it, a settings schema with an example, a README and example inputs.
Import one and mesher installs the workflow, the connectors and the hooks,
then lists the sign-ins left to do.

## Catalogue

| Workflow | What it does | Starts on | Connectors |
|----------|--------------|-----------|------------|
| [**Spec → AgentRQ project**](workflows/spec-to-agentrq) (`spec-to-agentrq`) | Plans a spec (inline or a Pano doc) into an AgentRQ project: milestones, issues, blockers. Then hands the unblocked issues to an agent workspace, after your review if you want one. | manual | agentrq, an LLM |
| [**GitHub issue triage → AgentRQ**](workflows/github-issue-triage) (`github-issue-triage`) | Classifies and scores every new GitHub issue and checks for duplicates. Files it in AgentRQ and sends serious bugs straight to an agent. Comments on and labels the issue. | github `issue.opened`, `issue.reopened` | github, agentrq, a decision model, an LLM |
| [**CI failure → back to the agent**](workflows/pr-ci-loop) (`pr-ci-loop`) | Reads the failed jobs' logs and re-runs flaky ones. A real failure goes back to the AgentRQ agent that opened the pull request as a diagnosis, plus a comment on the pull request. | github `ci.failed`; buildkite `build.failed`, circleci `workflow.failed` (optional) | github-actions, github, agentrq, a decision model, an LLM |

The LLM is your pick of `anthropic`, `openai`, `google-vertex-key` or
`google-vertex`. The decision model is `typesafe-jev` or `openai-decisions`.
The index of the packages is [`mesher-workflows.json`](mesher-workflows.json).

## Import a workflow

> Needs mesher with workflow import. Until then, the packages here can be
> checked and built but not imported.

Every import does the same thing: it plans first, saying what it will
install, reuse and ask for, and changes nothing. Then it applies the plan.
That covers the workflow component, its connectors, their exposure in the
profile, the settings, the hooks with their routes, and the schedules. A
second import resumes or upgrades and never duplicates.

- **Web UI:** Discover › **Workflows**, open a workflow, then **Import**.
  The wizard has five steps:
  1. Overview: the workflow's README.
  2. Choices and settings: the model to use, and the settings, prefilled from the example.
  3. Triggers and schedules: reuse a hook registration or make a new one.
  4. Review the plan, then import.
  5. Finish: sign-in buttons, each new hook URL with its vendor's setup steps, and **Try it**, which starts a run with one of the package's examples.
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
| No tool edits a release's body. | A release-notes workflow cannot write its notes. | mesher-connectors |
| `issue create`'s `description`, `priority` and `milestoneId` are not in AgentRQ's `help`. | `spec-to-agentrq` and `github-issue-triage` send them as the web app does. | agentrq |
| A workflow's `uses` lists every option of a choice. | mesher must not refuse a run because an option that was not chosen is not installed. | mesher |
| mesher-sdk 0.7.0 (workflow settings and the package rules) is not on crates.io yet. | The workspace pins a git commit of mesher-sdks. | mesher-sdks (release) |

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for the checks, and
[docs/authoring.md](docs/authoring.md) for how to write a workflow.

## Licence

Apache-2.0. See [LICENSE](LICENSE).
