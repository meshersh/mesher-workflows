// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! The run's settings: the only place a workflow reads IDs from.
//!
//! mesher keeps one settings object per profile and workflow, checked
//! against the manifest's `workflow.settings` schema, and gives every step
//! the snapshot its run took when it started, defaults applied, as
//! `run.settings` (`{}` when there are none). Workspace and project IDs,
//! repos, channels and providers all come from here, never from code.
//!
//! The common keys are `/llm/provider`, `/llm/model`, `/decide/provider`,
//! `/repos/<owner/repo>/{workspaceId, projectId}`, `/agentrq/teamId`,
//! `/notify/discord/channelId` and `/limits/maxBytes`.

use mesher_sdk::workflow::{Failure, Step};
use serde::de::DeserializeOwned;
use serde_json::Value;

/// How many bytes of a log or a diff a workflow keeps when
/// `/limits/maxBytes` does not say: 200 KB.
pub const DEFAULT_MAX_BYTES: usize = 200_000;

/// A run's settings.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings<'a> {
    root: &'a Value,
}

impl<'a> Settings<'a> {
    /// The settings of the run `step` belongs to.
    #[must_use]
    pub fn of(step: &'a Step) -> Self {
        Self::new(&step.run.settings)
    }

    /// Settings read from `root`.
    #[must_use]
    pub fn new(root: &'a Value) -> Self {
        Self { root }
    }

    /// The value at the JSON pointer `pointer`, or `None` when nothing (or
    /// null) is there.
    ///
    /// # Errors
    ///
    /// A [`Failure`] when the value is there but is not a `T`.
    pub fn get<T: DeserializeOwned>(&self, pointer: &str) -> Result<Option<T>, Failure> {
        match self.root.pointer(pointer) {
            None | Some(Value::Null) => Ok(None),
            // A match, not map_err: a closure here would be one more
            // function for each T, uncovered for the Ts that always fit.
            Some(value) => match serde_json::from_value(value.clone()) {
                Ok(value) => Ok(Some(value)),
                Err(err) => Err(Failure::new(format!("setting {pointer}: {err}"))),
            },
        }
    }

    /// The value at `pointer`, which must be there.
    ///
    /// # Errors
    ///
    /// A [`Failure`] naming the setting when it is missing or not a `T`.
    pub fn require<T: DeserializeOwned>(&self, pointer: &str) -> Result<T, Failure> {
        match self.get(pointer)? {
            Some(value) => Ok(value),
            None => Err(Failure::new(format!("setting {pointer} is required"))
                .summary(format!("Stopped: the setting {pointer} is not set"))),
        }
    }

    /// The value at `pointer`, or `default` when nothing is there.
    ///
    /// # Errors
    ///
    /// As [`get`](Self::get).
    pub fn or<T: DeserializeOwned>(&self, pointer: &str, default: T) -> Result<T, Failure> {
        Ok(self.get(pointer)?.unwrap_or(default))
    }

    /// The setting `key` of the repository `full_name` (`owner/repo`), at
    /// `/repos/<owner/repo>/<key>`.
    ///
    /// # Errors
    ///
    /// As [`get`](Self::get).
    pub fn repo<T: DeserializeOwned>(
        &self,
        full_name: &str,
        key: &str,
    ) -> Result<Option<T>, Failure> {
        self.get(&repo_pointer(full_name, key))
    }

    /// Whether `/repos` has an entry for `full_name`.
    #[must_use]
    pub fn has_repo(&self, full_name: &str) -> bool {
        self.root
            .pointer(&format!("/repos/{}", token(full_name)))
            .is_some_and(Value::is_object)
    }

    /// `/limits/maxBytes`, else [`DEFAULT_MAX_BYTES`].
    ///
    /// # Errors
    ///
    /// As [`get`](Self::get).
    pub fn max_bytes(&self) -> Result<usize, Failure> {
        self.or("/limits/maxBytes", DEFAULT_MAX_BYTES)
    }
}

/// The JSON pointer of the setting `key` of the repository `full_name`.
#[must_use]
pub fn repo_pointer(full_name: &str, key: &str) -> String {
    format!("/repos/{}/{}", token(full_name), token(key))
}

/// `name` as one JSON pointer token: `~` and `/` escaped.
#[must_use]
pub fn token(name: &str) -> String {
    name.replace('~', "~0").replace('/', "~1")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;
    use mesher_sdk::workflow::answer;
    use serde_json::json;

    fn settings() -> Value {
        json!({
            "llm": {"provider": "openai"},
            "maxReruns": 2,
            "nothing": null,
            "repos": {"acme/api": {"workspaceId": "<ws>"}, "acme/odd": "not an object"},
            "limits": {"maxBytes": 1000}
        })
    }

    #[test]
    fn reads_values_by_pointer() {
        let root = settings();
        let s = Settings::new(&root);
        assert_eq!(
            s.get::<String>("/llm/provider").unwrap().as_deref(),
            Some("openai")
        );
        assert_eq!(s.get::<String>("/llm/model").unwrap(), None);
        assert_eq!(s.get::<String>("/nothing").unwrap(), None);
        assert_eq!(s.require::<u32>("/maxReruns").unwrap(), 2);
        assert_eq!(s.or("/llm/model", "m".to_owned()).unwrap(), "m");
        assert_eq!(s.max_bytes().unwrap(), 1000);
        let empty = json!({});
        assert_eq!(
            Settings::new(&empty).max_bytes().unwrap(),
            DEFAULT_MAX_BYTES
        );
    }

    #[test]
    fn says_which_setting_is_wrong() {
        let root = settings();
        let s = Settings::new(&root);
        assert_eq!(
            s.get::<u32>("/llm/provider").unwrap_err().message(),
            "setting /llm/provider: invalid type: string \"openai\", expected u32"
        );
        assert!(s.require::<u32>("/llm/provider").is_err());
        assert!(s.or("/llm/provider", 0_u32).is_err());
        let missing = s.require::<String>("/agentrq/teamId").unwrap_err();
        assert_eq!(missing.message(), "setting /agentrq/teamId is required");
        assert_eq!(
            answer(Err(missing))["summary"],
            "Stopped: the setting /agentrq/teamId is not set"
        );
    }

    #[test]
    fn reads_a_repository_s_settings() {
        let root = settings();
        let s = Settings::new(&root);
        assert_eq!(
            repo_pointer("acme/api", "workspaceId"),
            "/repos/acme~1api/workspaceId"
        );
        assert_eq!(token("a~b/c"), "a~0b~1c");
        assert_eq!(
            s.repo::<String>("acme/api", "workspaceId")
                .unwrap()
                .as_deref(),
            Some("<ws>")
        );
        assert_eq!(s.repo::<String>("acme/web", "workspaceId").unwrap(), None);
        assert!(s.has_repo("acme/api"));
        assert!(!s.has_repo("acme/odd"));
        assert!(!s.has_repo("acme/web"));
    }

    #[test]
    fn reads_the_settings_of_a_step() {
        let step = testing::step(
            "start",
            json!({}),
            json!({"llm": {"provider": "anthropic"}}),
        );
        let s = Settings::of(&step);
        assert_eq!(s.require::<String>("/llm/provider").unwrap(), "anthropic");
    }
}
