#!/usr/bin/env bash
# Copyright 2026 Contextual, Inc. https://mesher.sh
# This notice may not be modified or removed.
# SPDX-License-Identifier: Apache-2.0

# The checks a change must pass. .github/workflows/ci.yml and
# license-review.yml run these same jobs.
#
#   scripts/ci.sh              every job except deny
#   scripts/ci.sh fmt clippy   only those (notice fmt clippy test doc coverage node deny)
#
# notice: the licence notice on every source file. fmt: cargo fmt --check.
# clippy: every target and feature; warnings, pedantic ones included, are
# errors. test: cargo test. doc: rustdoc with warnings as errors.
# coverage: the tests again under cargo llvm-cov. It fails below 100% of
# lines, functions and regions (see scripts/check-coverage.mjs; needs
# `cargo install --locked cargo-llvm-cov` and node). node: the tests under
# test/. deny: advisories, licences, bans and sources, as deny.toml sets
# them (needs `cargo install --locked cargo-deny`).
#
# While the workspace has no crates, the cargo jobs pass with a notice.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

# Whether the workspace has a crate yet. An empty workspace makes cargo fmt
# and clippy fail with "no members", which is not a lint failure.
has_crates() {
  [ "$(cargo metadata --format-version 1 --no-deps --offline | grep -o '"workspace_members":\[[^]]' || true)" != "" ]
}

skip_if_empty() {
  if ! has_crates; then
    echo "::notice::$1: the workspace has no crates yet, so there is nothing to check."
    return 0
  fi
  return 1
}

job_notice() {
  local mark='SPDX-License-Identifier: Apache-2.0' missing
  missing=$(git ls-files -co --exclude-standard -- '*.rs' '*.sh' '*.mjs' |
    while read -r file; do grep -q "$mark" < <(head -n 5 "$file") || echo "$file"; done)
  if [ -n "$missing" ]; then
    printf 'missing the licence notice:\n%s\n' "$missing" >&2
    return 1
  fi
}

job_fmt() {
  skip_if_empty fmt || cargo fmt --all --check
}

job_clippy() {
  skip_if_empty clippy || cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
}

job_test() {
  skip_if_empty test || cargo test --locked --workspace --all-features
}

job_doc() {
  skip_if_empty doc || RUSTDOCFLAGS='-D warnings' cargo doc --locked --workspace --all-features --no-deps
}

job_coverage() {
  skip_if_empty coverage || node scripts/check-coverage.mjs
}

job_node() {
  node --test test/*.test.mjs
}

job_deny() {
  skip_if_empty deny || cargo deny --locked check
}

all=(notice fmt clippy test doc coverage node deny)
jobs=("$@")
[ ${#jobs[@]} -gt 0 ] || jobs=(notice fmt clippy test doc coverage node)
for job in "${jobs[@]}"; do
  case " ${all[*]} " in
  *" $job "*)
    echo "== $job"
    "job_$job"
    ;;
  *)
    echo "unknown job: $job (${all[*]})" >&2
    exit 2
    ;;
  esac
done
