# Pull request review

`pr-review` reviews every new pull request, and every one a review is
requested on. One or two models read the diff and list findings (file,
line, severity, why and how to fix it). Their findings are merged, and a
decision model checks each one against the diff of its file: a finding the
diff does not support is left out. What is left is posted as **one**
review on the pull request. Blocking findings also go to the AgentRQ task
the pull request names, as a `task followUp`, so the agent that opened it
fixes them before anyone merges.

The task is the one the pull request names: its title carries the task ID
in parentheses (`Add team invites (0kGogHmaqvZ)`), or its branch starts
with it (`0kGogHmaqvZ/team-invites`).

## Triggers

| Intake (meshersh/mesher-hooks) | Event | |
|--------------------------------|-------|-|
| `github` | `pr.opened` | A pull request was opened. |
| `github` | `pr.review_requested` | Someone asked for a review: ask for one again to review the new commits. |

The run's input is the intake's `{"event", "payload"}`. A pull request of a
repository that is not in `/repos` is left alone, and so is a draft unless
`/review/skipDrafts` is `false`.

## Steps

```mermaid
flowchart TD
  start[Read the pull request] -->|pull_request_read get_diff| diff[Read the diff]
  diff -->|llm: first reviewer| reviewed[Reviewed]
  reviewed -->|llm: second reviewer| reviewed
  diff -.->|failed| review_failed[A reviewer failed]
  reviewed -.->|failed| review_failed
  review_failed -->|next reviewer| reviewed
  reviewed -->|merge, then decide check| checked[Check a finding]
  review_failed -->|decide check| checked
  checked -->|decide check| checked
  checked -.->|failed| check_failed[A check failed]
  check_failed --> checked
  checked -->|pull_request_review_write, task followUp| act[Act]
  act --> act
  act -.->|failed| act_failed[An action failed]
  act_failed --> act
```

A run has no fan-in: calls made together each go to their own step, and no
step sees them all. So the two reviewers are asked one after the other, on
the same diff and prompt, neither seeing the other's answer, and the
findings are merged once both have answered. Two findings are one when they
are on the same file and at most two lines apart, or have the same title;
the merged finding keeps the more serious severity and names both
reviewers.

## Connectors

| Connector | Why |
|-----------|-----|
| `github` (meshersh/mesher-connectors) | Reads the diff (`pull_request_read get_diff`) and posts the review (`pull_request_review_write create`, with `event`). |
| `agentrq` (agentrq/agentrq) | Sends the blocking findings to the agent's task (`task followUp`). |
| `typesafe-jev` or `openai-decisions` (meshersh/mesher-connectors) | Checks each finding against its file's diff (`check`). The import's `decide` choice sets `/decide/provider`. |
| One or two of `anthropic`, `openai`, `google-vertex-key`, `google-vertex` (meshersh/mesher-connectors) | Review the diff. The import's `llm` choice sets `/llm/provider`, the reviewer when `/review/providers` is not set. |

## Settings

| Setting | Default | |
|---------|---------|-|
| `/repos/<owner/repo>` | | The repositories to review. |
| `/repos/<owner/repo>/workspaceId` | | The AgentRQ workspace of the repository's agents: blocking findings go to its tasks. Without one, the review is still posted. |
| `/review/providers` | `[/llm/provider]` | One or two of `anthropic`, `openai`, `google-vertex-key`, `google-vertex`. Install the second one yourself: the import installs the `llm` choice only. |
| `/review/models/<provider>` | | A model per reviewer; `/llm/model` for `/llm/provider`, else the connector's default. |
| `/review/maxFindings` | `10` | The most findings checked and posted, the most serious first (1–20). |
| `/review/minSupport` | `0.5` | How sure the decision model must be that the diff supports a finding to keep it. |
| `/review/requestChanges` | `false` | Request changes, rather than comment, when a blocking finding is kept. GitHub refuses that on your own pull request: the review fails and the follow-up still goes. |
| `/review/skipDrafts` | `true` | Leave draft pull requests alone. |
| `/llm/provider` | `anthropic` | The reviewer when `/review/providers` is not set. |
| `/llm/model` | the connector's | |
| `/decide/provider` | `typesafe-jev` | `typesafe-jev` or `openai-decisions`. |
| `/decide/model` | the connector's | |
| `/limits/maxBytes` | `200000` | The most bytes of the diff the reviewers read; the review and the summary say when it was cut. |

```json
{
  "llm": { "provider": "anthropic" },
  "decide": { "provider": "typesafe-jev" },
  "review": { "providers": ["anthropic", "openai"] },
  "repos": { "acme/api": { "workspaceId": "<AgentRQ workspace id>" } }
}
```

## Import it

> Needs mesher with workflow import.

- **Web UI:** Discover › **Workflows** › *Pull request review* › **Import**.
  Pick the decision model and the reviewer, add your repositories, and
  reuse a github intake registration or make a new one (tick **Pull
  requests**). Sign in to GitHub and AgentRQ on the last page. For a second
  reviewer, install its connector and add it to `/review/providers`.
- **From an assistant (`callTool`):** the `manage` connector's
  `planWorkflowImport`, then `importWorkflow`:

  ```json
  { "repo": "meshersh/mesher-workflows", "name": "pr-review", "profile": "default",
    "choices": { "decide": "typesafe-jev", "llm": "anthropic" },
    "settings": { "repos": { "acme/api": { "workspaceId": "<AgentRQ workspace id>" } } },
    "triggers": [ { "hook": "github", "registration": "new", "enabled": true,
                    "inputs": { "webhookSecret": "<a secret you choose>" } } ] }
  ```

- **CLI:**

  ```sh
  mesher workflows import meshersh/mesher-workflows/pr-review \
    --profile default --settings @settings.json --choice decide=typesafe-jev --choice llm=anthropic \
    -b '{"triggers": [{"hook": "github", "inputs": {"webhookSecret": "<a secret you choose>"}}]}'
  ```

## Try it

The wizard's **Try it** starts a run with
[`examples/pr-opened.json`](examples/pr-opened.json), pull request 1347 of
`octocat/Hello-World`, opened from the branch `0kGogHmaqvZ/team-invites`.
Point `repository.full_name` and `pull_request.number` at a pull request of
yours to see a real review posted;
[`examples/pr-review-requested.json`](examples/pr-review-requested.json) is
the same pull request with a review requested.

## Limits and failure modes

- The reviewers read the diff only, cut to `/limits/maxBytes` from its
  start: files past the cut are not reviewed, and the review says so.
- The review is one comment-style review with the findings in its body,
  not inline comments on lines.
- A reviewer that fails is noted and the other's findings go on; when every
  reviewer fails, the run stops with "Stopped: no reviewer answered".
- A check that fails keeps its finding, counted as "not checked" in the
  summary.
- The import chooses one reviewer; a second must be installed by hand (the
  package format has no choice of several options).
- A failed review or follow-up is listed in the run's `failed`, and the
  other still goes.
