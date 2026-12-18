# Model eval

`model-eval` runs a prompt suite against the models you use and tells you
when one gets worse. Each case of the suite is a prompt and what a right
answer gives (`expect`). Every case goes to every model in `/providers`
(Claude through `anthropic`, an OpenAI model through `openai`, Gemini
through `google-vertex-key`). A decision model then judges each answer
against the case's expectation, with `check`. The results are saved to
AgentRQ's Pano as one doc: a table of pass rates, then each model's
answers and verdicts.

A model **regresses** when its pass rate is below `/threshold`, or has
fallen by more than `/maxDrop` since the last run. A regression files a
`high` AgentRQ issue that links the results doc.

The last run's rates live in the results doc itself, in a fenced
`json model-eval` block. Set `/results/panoDocId` to a doc of your own, and
each run reads that doc's rates, then replaces the doc with its own
results. Without it, each run saves a new doc and only the threshold
applies.

## Triggers

| Starts on | Input |
|-----------|-------|
| Manual (Try it, `startRun`) | `{"cases": [{"id", "prompt", "expect"}, …]}`, or `{"panoDocId": "<id>"}` for a suite in a Pano doc. |
| Schedule `0 2 * * *` (nightly, time zone set at import) | `{}`: the suite in `/suite/panoDocId`. |

A suite in a Pano doc is the doc's first fenced `json` block that holds
`cases`:

````markdown
# Smoke suite

```json
{ "cases": [
  { "id": "capital", "prompt": "What is the capital of France?", "expect": "Paris" },
  { "id": "sum", "prompt": "What is 17 + 25? Answer with the number.", "expect": "42" }
] }
```
````

## Steps

```mermaid
flowchart TD
  start[Read the suite] -->|pano read| suite_read[Suite]
  start -->|inline| begin{{/results/panoDocId?}}
  suite_read --> begin
  begin -->|pano read| previous_read[Earlier results]
  begin -->|none| ask{{next case × model}}
  previous_read --> ask
  ask -->|llm| answered[Answer]
  ask -.->|failed| answer_failed[No answer]
  answered -->|decide check| judged[Verdict]
  answered -.->|failed| judge_failed[Not judged]
  judged --> ask
  judge_failed --> ask
  answer_failed --> ask
  ask -->|all done: pano save| saved[Results saved]
  ask -.->|failed| save_failed[Results not saved]
  saved -->|a regression: issue create| filed[Issue filed]
  save_failed -->|a regression: issue create| filed
  filed -.->|failed| file_failed[Issue not filed]
```

`begin` and `ask` are not steps of their own: the step before does them.

## Connectors

| Connector | Why |
|-----------|-----|
| `anthropic` (meshersh/mesher-connectors) | Answers the prompts with Claude (`createMessage`). |
| `openai` (meshersh/mesher-connectors, optional) | Answers the prompts with an OpenAI model (`createResponse`), when `/providers` lists it. |
| `google-vertex-key` (meshersh/mesher-connectors, optional) | Answers the prompts with Gemini (`generateContent`), when `/providers` lists it. |
| `typesafe-jev` or `openai-decisions` (meshersh/mesher-connectors) | Judges each answer against its expectation (`check`). The import's `decide` choice sets `/decide/provider`. |
| `agentrq` (agentrq/agentrq) | Reads the suite and the earlier results (`pano read`), saves the results (`pano save`), and files a regression (`issue create`). |

## Settings

| Setting | Default | |
|---------|---------|-|
| `/agentrq/projectId` | | The AgentRQ project regressions are filed in. Required. |
| `/providers` | `[{"provider": "anthropic"}]` | The models to run, each `{"provider", "model"}`: `anthropic`, `openai` or `google-vertex-key`, and a model id (the connector's default when left out). Up to 3; the same provider twice with two models works. |
| `/suite/panoDocId` | | The Pano doc with the suite, for a run whose input names none (the schedule's). |
| `/results/panoDocId` | | The Pano doc each run replaces with its results, and whose rates it compares against. A new doc each run when left out. |
| `/results/title` | `Model eval` | The results doc's title, and the start of the issue's. |
| `/results/ttlDays` | AgentRQ's | How long the results doc lives after each save. |
| `/threshold` | `0.8` | The pass rate below which a model has regressed. |
| `/maxDrop` | `0.1` | How far a pass rate may fall from the last run's before the model has regressed. |
| `/eval/passAt` | `0.5` | The judge's probability from which an answer passes. |
| `/eval/system` | "Answer the question. Be correct and concise." | The system prompt every model gets. |
| `/eval/maxOutput` | `1000` | The most output tokens of an answer. |
| `/decide/provider` | `typesafe-jev` | `typesafe-jev` or `openai-decisions`. |
| `/decide/model` | the connector's | |

```json
{
  "providers": [
    { "provider": "anthropic" },
    { "provider": "openai" },
    { "provider": "google-vertex-key" }
  ],
  "suite": { "panoDocId": "<Pano doc id>" },
  "results": { "panoDocId": "<Pano doc id>", "ttlDays": 30 },
  "threshold": 0.8,
  "maxDrop": 0.1,
  "decide": { "provider": "typesafe-jev" },
  "agentrq": { "projectId": "<AgentRQ project id>" }
}
```

## Import it

> Needs mesher with workflow import.

- **Web UI:** Discover › **Workflows** › *Model eval* › **Import**. Pick the
  decision model, set the providers, the suite's doc and the project, and
  keep or change the nightly schedule and its time zone. Sign in to
  AgentRQ and add the model connectors' API keys on the last page.
- **From an assistant (`callTool`):** the `manage` connector's
  `planWorkflowImport`, then `importWorkflow`:

  ```json
  { "repo": "meshersh/mesher-workflows", "name": "model-eval", "profile": "default",
    "choices": { "decide": "typesafe-jev" },
    "settings": { "providers": [ { "provider": "anthropic" }, { "provider": "openai" } ],
                  "suite": { "panoDocId": "<Pano doc id>" },
                  "agentrq": { "projectId": "<AgentRQ project id>" } },
    "schedules": [ { "index": 0, "enabled": true, "timeZone": "Europe/Amsterdam" } ] }
  ```

- **CLI:**

  ```sh
  mesher workflows import meshersh/mesher-workflows/model-eval \
    --profile default --settings @settings.json --choice decide=typesafe-jev
  ```

## Try it

The wizard's **Try it** starts a run with one of the
[`examples`](examples): a two-case suite inline, or a suite in a Pano doc
(put its id in place of `<Pano doc id>`). Then open the results doc the
run's output names (`docId`).

## Limits and failure modes

- **One pair at a time.** A run has no fan-in (no step sees the answers of
  calls made together), so the case × model pairs run one after the other,
  two steps each. A run takes at most 100 steps, so it judges at most 45
  pairs: 45 cases for one model, 22 for two, 15 for three. Cases past that
  are left out; the doc and the summary say how many.
- A model that fails or declines counts as a failed case for that model,
  and the doc says why. A judge that fails counts the answer as failed
  ("not judged").
- The judge decides meaning, not wording. Give `expect` as what a right
  answer must say, not the exact text.
- If the results doc cannot be read, the run saves a new doc and compares
  with the threshold only. If the doc changed between the read and the
  save, AgentRQ refuses the save: the run notes it and still files a
  regression, without a link.
- Pano links are relative (`/pano/<id>`): they open inside AgentRQ.
- Answers are cut to 1,500 characters in the run and 160 in the doc's
  tables.
