// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! One connector call, built before the step decides where its answer goes.

use mesher_sdk::workflow::{Failure, Next};
use serde_json::Value;

/// A call of `tool` on `connector` with `input`, for the host to make.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    /// The connector's name, such as `anthropic` or `agentrq`.
    pub connector: String,
    /// The tool's name.
    pub tool: String,
    /// The tool's arguments.
    pub input: Value,
}

impl Call {
    /// A call of `tool` on `connector` with `input`.
    #[must_use]
    pub fn new(connector: &str, tool: &str, input: Value) -> Self {
        Self {
            connector: connector.to_owned(),
            tool: tool.to_owned(),
            input,
        }
    }
}

/// Adds a [`Call`] to a step's plan.
pub trait CallExt: Sized {
    /// Makes `call`; its answer goes to the step `then`.
    #[must_use]
    fn call_to(self, call: Call, then: &str) -> Self;
}

impl CallExt for Next {
    fn call_to(self, call: Call, then: &str) -> Self {
        self.call(&call.connector, &call.tool, call.input, then)
    }
}

impl CallExt for Failure {
    fn call_to(self, call: Call, then: &str) -> Self {
        self.call(&call.connector, &call.tool, call.input, then)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mesher_sdk::workflow::answer;
    use serde_json::json;

    #[test]
    fn a_call_goes_on_either_path() {
        let call = Call::new("time", "now", json!({"timeZone": "UTC"}));
        let ok = answer(Ok(Next::new().call_to(call.clone(), "greet")));
        assert_eq!(ok["calls"][0]["connector"], "time");
        assert_eq!(ok["calls"][0]["tool"], "now");
        assert_eq!(ok["calls"][0]["input"]["timeZone"], "UTC");
        assert_eq!(ok["calls"][0]["then"], "greet");
        let err = answer(Err(Failure::new("no").call_to(call, "fallback")));
        assert_eq!(err["status"], "err");
        assert_eq!(err["calls"][0]["then"], "fallback");
    }
}
