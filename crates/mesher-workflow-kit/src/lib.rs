// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! What every workflow in this repository shares.
//!
//! A workflow step has no network: it asks the host to call a connector and
//! reads the answer in the next step. This crate builds those calls, as
//! [`Call`]s, and reads their answers:
//!
//! - [`settings`]: the run's settings (`run.settings`), the only place a
//!   workflow reads IDs, repos, channels and providers from.
//! - [`llm`]: one prompt, sent to `anthropic`, `openai`, `google-vertex-key`
//!   or `google-vertex` as `/llm/provider` says, and its JSON answer.
//! - [`decide`]: `check`, `classify` and `score` on `typesafe-jev` or
//!   `openai-decisions`, as `/decide/provider` says.
//! - [`agentrq`]: the AgentRQ MCP tools `task`, `issue`, `project`, `pano` and
//!   `workspace`, each `{"action", "payload"}`.
//! - [`github`]: GitHub's remote MCP tools (`github` and `github-actions`).
//! - [`notify`]: Discord `sendMessage` and Gmail `sendEmail`.
//! - [`sentry`]: Sentry's remote MCP tools, an issue's details and new issues.
//! - [`clock`]: the time, from the built-in `time` connector, and RFC 3339.
//! - [`taskref`]: an AgentRQ task ID in a pull request title or a branch.
//! - [`remote`]: the answer of a remote MCP tool, as text or structured
//!   content.
//! - [`text`]: cutting logs and diffs to `/limits/maxBytes`.
//! - [`icon`]: a manifest's `icons`, from the package's `icon.svg`.
//! - [`testing`]: a [`Step`](mesher_sdk::workflow::Step) for a unit test.
//!
//! ```
//! use mesher_sdk::workflow::Next;
//! use mesher_workflow_kit::{CallExt, agentrq};
//!
//! let next = Next::new().call_to(agentrq::pano_read("0kGogHmaqvZ"), "draft");
//! # let _ = next;
//! ```

pub mod agentrq;
mod call;
pub mod clock;
pub mod decide;
pub mod github;
pub mod icon;
pub mod llm;
pub mod notify;
pub mod remote;
pub mod sentry;
pub mod settings;
pub mod taskref;
pub mod testing;
pub mod text;

pub use call::{Call, CallExt};
pub use settings::Settings;
