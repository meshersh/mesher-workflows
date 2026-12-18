# Spec → AgentRQ project

`spec-to-agentrq` turns a spec into an AgentRQ project you can hand to
agents. The model plans the spec: a project, its milestones, and up to 20
issues, each a piece an AI coding agent can finish in one pull request,
with the issues it must wait for. The workflow then creates all of it in
AgentRQ, links the blockers, and dispatches every issue nothing blocks to
your agent workspace with `issue workOn`. Turn on review and it waits for
you to approve the plan before it creates anything.

## Triggers

Manual: start a run with the spec inline or with a Pano doc.

```json
{ "spec": "# Team invites\n\nWorkspace owners invite teammates…", "title": "Team invites" }
{ "panoDocId": "<Pano doc id>", "review": true }
```

| Input | |
|-------|-|
| `spec` | The spec, as markdown or plain text. |
| `panoDocId` | Read the spec from this Pano doc instead. |
| `title` | A name for the project; the model picks one when it is left out. |
| `review` | Wait for the event `approve` before creating anything; `/review/required` when left out. |

## Steps

```mermaid
flowchart TD
  start[Read the spec] -->|spec| planned
  start -->|panoDocId: pano read| draft[Plan the Pano spec]
  draft --> planned[Check the plan]
  planned -->|review| approved[Approval]
  planned -.->|no approval in time| rejected[No approval]
  planned -->|project create| apply
  approved -->|project create| apply[File the plan]
  apply -->|next call| apply
  apply -.->|call failed| op_failed[A call failed]
  op_failed -->|next call| apply
  apply -->|10 dispatched: sleep 61 s| resume[Resume]
  resume --> apply
```

`apply` makes one AgentRQ call per step, in this order: `project create`,
`project addMilestone` for each milestone, `issue create` for each issue,
`issue addBlocker` for each blocker, then `issue workOn` for each issue
nothing blocks. A run stays well under the 100 steps a run may take.

## Connectors

| Connector | Why |
|-----------|-----|
| `agentrq` (agentrq/agentrq) | Reads the Pano spec, creates the project, milestones and issues, links blockers and dispatches issues. Sign in with OAuth. |
| One of `anthropic`, `openai`, `google-vertex-key`, `google-vertex` (meshersh/mesher-connectors) | Plans the spec, as schema-constrained JSON. The import's `llm` choice sets `/llm/provider`. |

## Settings

| Setting | Default | |
|---------|---------|-|
| `/llm/provider` | `anthropic` | The model connector: `anthropic`, `openai`, `google-vertex-key` or `google-vertex`. |
| `/llm/model` | the connector's | A model id. |
| `/agentrq/teamId` | | The AgentRQ team the project goes in, needed only when your account has more than one. |
| `/dispatch/workspaceId` | | The AgentRQ workspace whose agent gets the issues nothing blocks. Without one nothing is dispatched. |
| `/dispatch/enabled` | `true` | Off files the plan without dispatching. |
| `/review/required` | `false` | Wait for the event `approve` before creating anything. |
| `/review/timeoutMinutes` | `45` | How long to wait for approval (1–55: a run lasts at most an hour). |
| `/limits/maxBytes` | `200000` | The most bytes of the spec the model reads; the summary says when it was cut. |
| `/limits/maxIssues` | `20` | The most issues a plan files (at most 20). |

```json
{
  "llm": { "provider": "anthropic" },
  "dispatch": { "workspaceId": "<AgentRQ workspace id>" },
  "review": { "required": false }
}
```

## Import it

> Needs mesher with workflow import.

- **Web UI:** Discover › **Workflows** › *Spec → AgentRQ project* ›
  **Import**. Pick the model, fill in the settings, review the plan, then
  sign in to AgentRQ and the model connector on the last page.
- **From an assistant (`callTool`):** the `manage` connector's
  `planWorkflowImport`, then `importWorkflow`:

  ```json
  { "repo": "meshersh/mesher-workflows", "name": "spec-to-agentrq", "profile": "default",
    "choices": { "llm": "anthropic" },
    "settings": { "dispatch": { "workspaceId": "<AgentRQ workspace id>" } } }
  ```

- **CLI:**

  ```sh
  mesher workflows import meshersh/mesher-workflows/spec-to-agentrq \
    --profile default --settings @settings.json --choice llm=anthropic
  ```

## Try it

The wizard's **Try it** starts a run with
[`examples/spec.json`](examples/spec.json). Or call the workflow's
`startRun` with it, or with [`examples/pano-doc.json`](examples/pano-doc.json)
after you put a real Pano doc id in it. With review on, approve with the
workflow's `sendEvent`: event `approve`, payload `{"approved": true}` (or
`false` to turn the plan down).

## Limits and failure modes

- At most 20 issues, 8 milestones and 20 blockers a plan; what is over is
  left out, and the summary counts it.
- A call that fails (an issue AgentRQ refuses, a blocker that would close
  a loop) is noted in the run's `failed` list and the run goes on; the
  blockers and dispatches of an issue that was not filed are skipped. Only
  a project AgentRQ will not create stops the run.
- No approval within `/review/timeoutMinutes` ends the run with nothing
  created.
- AgentRQ makes at most 10 tasks a minute (and one a second) per account,
  and each `issue workOn` makes one, so the run pauses a minute (`resume`)
  after every 10 dispatches. Tasks made elsewhere in the same minute count
  too: a dispatch refused for the limit is listed as failed, to send
  again.
