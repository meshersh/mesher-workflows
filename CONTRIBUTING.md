# Contributing

## Checks

Every pull request must pass these checks, and a push to `main` runs them
again. Run any of them locally with the same command CI uses:

```sh
scripts/ci.sh                 # notice fmt clippy test doc coverage node packages
scripts/ci.sh clippy coverage # only those jobs
scripts/ci.sh deny            # licence review
```

| Job      | What it enforces |
|----------|------------------|
| notice   | Every `.rs`, `.sh` and `.mjs` file has `SPDX-License-Identifier: Apache-2.0` in its first five lines. |
| fmt      | `cargo fmt --check` (`rustfmt.toml`). |
| clippy   | Every target and feature with `-D warnings`. The workspace lints in `Cargo.toml` turn on `clippy::all` and `clippy::pedantic`, plus `missing_docs`, `unreachable_pub` and `unsafe_code`. |
| test     | `cargo test` on the whole workspace. |
| doc      | `cargo doc` with warnings as errors, so a broken intra-doc link fails. |
| coverage | 100% of lines, functions and regions under `cargo llvm-cov` (`scripts/check-coverage.mjs`). |
| node     | The tests of the coverage gate and the package check (`test/`). |
| packages | Every workflow package passes the package rules, and its intakes send the events it triggers on (`scripts/check-packages.mjs`; then the workflows catalog builder's own rules; needs a checkout of the intakes repository, today mesher-hooks, at `MESHER_INTAKES_DIR`, `../mesher-intakes` or `../mesher-hooks`, and a mesher-connectors checkout at `MESHER_CONNECTORS_DIR` or `../mesher-connectors`). |
| build    | Every workflow builds as a `wasm32-wasip2` component, into `dist/<name>.wasm` (`BUILD_WORKFLOWS` picks some). |
| deny     | `cargo deny check` (`deny.toml`): advisories, licences, bans and sources. It also runs weekly. |

You need `rustup` (the toolchain comes from `rust-toolchain.toml`), node 22,
`cargo install --locked cargo-llvm-cov` and `cargo install --locked cargo-deny`.

## New workflows

See [docs/authoring.md](docs/authoring.md).

## New crates

List the new crate in `members` in the root `Cargo.toml`, and give it the
shared lints:

```toml
[lints]
workspace = true
```

While the workspace has no crates, the cargo jobs pass with a notice.

## Coverage exclusions

If a region really cannot be reached from a test, put a note on the same
line that says why:

```rust
let input: Input = request.json()?; // coverage: exclude — the harness only sends valid JSON
```

The gate rejects a note with no reason, and a note on a line that is now
covered.
