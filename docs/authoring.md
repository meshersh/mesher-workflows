# Writing a workflow

A workflow here is a Rust crate under `workflows/<name>/` that builds as a
`wasm32-wasip2` component. mesher runs it as a state machine:

1. It calls a step with the run's input, its settings, the previous call's result (or error), and the state the step before it passed on.
2. The step answers with the tool calls to make next and the step to go to after each. It can also wait for an event, sleep, or end the run.

## Layout

```
crates/mesher-workflow-kit/   shared helpers, used by every workflow
workflows/<name>/
  Cargo.toml                  version = the manifest's version
  manifest.json               the connector manifest with its `workflow` block,
                              `instructions` and `icons` (icon.svg, embedded)
  workflow.json               the package: what an import needs
  README.md                   the template below
  icon.svg                    a safe SVG (or a PNG)
  examples/*.json             run inputs that fit `workflow.input` (Try it)
  fixtures/*.json             vendor payloads and connector answers, for the tests
  src/lib.rs                  the steps
  src/tests.rs                the tests
mesher-workflows.json         the index of packages
scripts/check-packages.mjs    the package rules and the catalog builder, run by CI
```

Add the crate to `members` in the root `Cargo.toml`, with
`crate-type = ["cdylib", "rlib"]` and `[lints] workspace = true`. Add it to
`mesher-workflows.json` too.

## The manifest

`manifest.json` is a connector manifest (`mesher_sdk::manifest!` checks it
at build time) with a `workflow` block:

- `start`: the first step.
- `input`: a JSON Schema for the run's input. An intake-started workflow takes
  `{"event", "payload"}`, the intake's event and the vendor's payload as it
  was sent.
- `settings`: a JSON Schema for the settings. Use defaults where you can,
  and never put a secret in a setting: connectors hold the credentials.
- `steps`: each with a `title` and `description` for the run view. Also
  `ok` (the steps it may go to), `err` (the catch steps it may name) and
  `retries` (at most 3).
- `uses`: every connector a step may call, including each option of a
  choice.

## The kit

`mesher-workflow-kit` holds what every workflow needs. A step calls it
rather than building tool inputs or reading results by hand.

| Module | What |
|--------|------|
| `settings` | `Settings::of(&step)`: `get`, `require`, `or(ptr, default)`, `repo(full_name, key)` for `/repos/<owner/repo>/<key>`, `has_repo`, and `max_bytes()` for `/limits/maxBytes`. **Read settings only through this module.** |
| `remote` | `payload(result)`: the JSON in a tool's result, whatever form it came in. |
| `llm` | `Provider::from_settings` for `/llm/provider`. `Prompt::new(system, user).json(name, schema).max_tokens(n)`, `request(&settings, &prompt)`, `parse_json`, `parse_text`. One prompt, four connectors. |
| `decide` | `check`, `classify` and `score` for `/decide/provider` (typesafe-jev or openai-decisions), plus `parse_check`, `parse_classify` and `parse_score`. |
| `agentrq` | Calls for `task create` (`task_create_for` with `assignee: human`)/`followUp`/`listAll`/`changes`, `issue create`/`search`/`search_where` (filters)/`workOn`/`addBlocker`, `project create`/`addMilestone`, and `pano read`/`save`/`replace` (a doc's new version, `id` and `version`). Readers `id_of`, `identifier_of`, `version_of`, `issues_of`, `tasks_of`, `markdown_of`. `signed(text, workflow)`, `pano_link(id)`. |
| `github` | `Repo::parse("owner/name")`, then `issue`, `comment`, `set_labels`, `pull_request`, `diff`, `review` (one submitted review), `releases`, `merged_pull_requests` (a search between two times), `open_pull_requests`, `pull_requests_titled` (a search by title words, such as a task ID), `check_runs`, `finished_runs`, `failed_job_logs`, `rerun_failed_jobs`. Readers `parse`, `items_of`, `logs_text`, `check_runs_of` (`CheckRun::failed`/`pending`) and `was_merged`. |
| `notify` | `discord(channel, text)` (cut to 2000 characters) and `email(to, subject, body)` (google-gmail). |
| `sentry` | `issue_details(url)` (`get_issue_details`) and `new_unresolved_issues(org, period, limit)` (`search_issues`); `issues_of` keeps no names or emails. |
| `clock` | `now(time_zone)` (the built-in `time` connector), `parse_now` (unix, date, weekday), `Now::hours_ago` and `rfc3339`: "since" times for a workflow that has no clock. |
| `taskref` | The AgentRQ task ID in a pull request's title (`(0kGogHmaqvZ)`) or branch (`0kGogHmaqvZ/…`). |
| `text` | `head`, `tail` and `line`: cut text on a character boundary, and say what was cut. |
| `testing` | `step`, `later`, `failed`, `run`, and `simulate`, which drives a whole run against fake connectors. |

What a tool call returns: `step.result` is the tool's `structuredContent`
when it has one. Otherwise it is the tool's text blocks joined into one
JSON string, not parsed. A tool error, or a connector that still needs a
sign-in, fails the call: the run goes to the call's `catch` step with
`step.error`. The kit's readers take every form.

## Patterns

- **No fan-in.** Calls made together each go to their own step, and no
  step sees them all. To make several calls and then go on, keep a list of
  actions and a cursor in the state. Make one call per step, and give each
  a catch step that notes the failure and moves on (see `act`/`act_failed`
  in pr-ci-loop and github-issue-triage).
- **Say what happened.** Give every answer a `summary`. A run's last
  summary says what it did in one line, including what it left out or cut.
- **Stop with a reason.** A `Failure` summary starts with "Stopped:"; a
  skip ends the run with `done` and starts with "Skipped:".
- **Stay in budget.** A run has at most 100 steps and lasts at most an
  hour. Cut what goes to a model to `/limits/maxBytes`, cap the lists a
  model returns, and keep waits under the hour.
- **Sign what you send.** Messages to people or agents say which workflow
  sent them (`agentrq::signed`, a `<sub>` line on GitHub).

## The manifest

An installed workflow is a connector, so its manifest follows the connector
catalog's rules too (mesher-connectors' `catalog-rules.mjs`):

- `icons`: the package's `icon.svg` as a base64 `data:` URI. mesher shows a
  connector's icon from its manifest and never fetches an `https:` one, and
  the workflows catalog leaves out a workflow with none. Don't write it by
  hand: `MESHER_WRITE_ICONS=1 cargo test -p mesher-workflow-kit --test
  packages` writes every manifest's from its icon (`icon::icons`), and the
  same test fails while one differs. The component embeds manifest.json as
  it is, so rebuild after changing an icon, and bump the version.
- `instructions`: what the model calling the workflow should know: what
  starts it, the input `startRun` takes, and what `getRun` gives back.

## The package

`workflow.json` is what an import reads:

- `name`, equal to the manifest's;
- `manifest`, `readme` and `icon`, as paths in the package;
- `title` (≤128 characters), `summary` (≤512), `group` and `category`, both
  the manifest's;
- `connectors`: each with its repo and a `why` (≤256). A choice lists 2 to
  8 options and names the setting it sets;
- `triggers`: the intakes of meshersh/mesher-intakes and their events. Name
  the intake in the `hook` key, and the repository by its former name:
  `{"hook": "github", "repo": "meshersh/mesher-hooks", "events": ["ci.failed"]}`.
  Released mesher servers compare that name exactly. An `intake` key is coming
  in place of `hook`, but the check refuses it for now: released servers refuse
  a package with a key they do not know;
- `schedules`;
- `settingsExample`: it must fit the settings schema;
- `examples` (≤8): inputs that fit `workflow.input`.

Use placeholders for IDs in examples and settings (`<AgentRQ workspace id>`).
This repository is public: never commit a real ID, token or email.

`scripts/ci.sh packages` checks them all, as an import would. It runs
`scripts/check-packages.mjs` against a mesher-intakes checkout
(`MESHER_INTAKES_DIR`, default `../mesher-intakes` if it exists, else
`../mesher-hooks`) for the intakes' events. That repository was mesher-hooks:
the check reads the manifests its `mesher-intakes.json` lists, else those its
`mesher-hooks.json` does, and the older `MESHER_HOOKS_DIR` still works.
Then it runs the workflows catalog builder itself on every package, from a
mesher-connectors checkout (`MESHER_CONNECTORS_DIR`, default
`../mesher-connectors`): its `readWorkflow`, with the catalog's
`catalog-rules.mjs` and `workflow-rules.mjs`, against its catalog.json and
hooks-catalog.json, reading this tree where it would read the release tag.
What fails there would keep the workflow out of `workflows-catalog.json`.
The kit's `tests/packages.rs` also runs mesher-manifest's own
`validate_package` on every package.

## The README

1. What it does: a paragraph.
2. Triggers.
3. A mermaid graph of the steps.
4. Connectors, and why each is needed.
5. A settings table, and an example.
6. How to import it: web UI, `callTool` and CLI.
7. How to try it.
8. Limits and failure modes.

## Tests

Coverage must be 100% (`scripts/ci.sh coverage`). Put vendor payloads in
`fixtures/`, copied from the intake's own `fixtures` in mesher-intakes where
they exist. Put connector answers there too, in the form mesher hands them over:
a JSON string for a text-only tool. Drive whole runs with
`testing::simulate` and a fake that answers by tool. Then test each step's
bad input and bad answers with `testing::later` and `testing::failed`. To
keep coverage at 100%:

- avoid closures inside generic functions;
- avoid generic helpers instantiated only in tests;
- avoid `assert!` with message arguments.

Each of these adds a region that only some instantiations reach.

## Releasing

Bump the version in `manifest.json` and `Cargo.toml` (the check keeps them
equal), merge, then push the tag:

```sh
git tag pr-ci-loop-v0.2.0 && git push origin pr-ci-loop-v0.2.0
```

`.github/workflows/release.yml` then runs these steps:

1. Checks the tag against the manifest.
2. Runs the checks.
3. Builds `dist/<name>.wasm` (`scripts/ci.sh build`).
4. Releases it with its `.sha256`.
