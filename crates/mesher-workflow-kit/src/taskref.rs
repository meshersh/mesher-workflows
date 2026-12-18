// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! The AgentRQ task a pull request belongs to.
//!
//! An agent working an AgentRQ task names it in its pull request: the title
//! carries the task's ID in parentheses (`Fix login (0kGogHmaqvZ)`), or the
//! branch starts with it (`0kGogHmaqvZ/fix-login`). A task ID is 11 base62
//! characters; to tell it from an English word of that length, it must mix
//! digits, capitals and small letters.

/// The task ID in a pull request title, inside `(…)`.
#[must_use]
pub fn in_title(title: &str) -> Option<&str> {
    let mut rest = title;
    while let Some(open) = rest.find('(') {
        let after = &rest[open + 1..];
        let Some(close) = after.find(')') else {
            break;
        };
        if let Some(id) = after[..close]
            .split(|c: char| !c.is_ascii_alphanumeric())
            .find(|word| is_task_id(word))
        {
            return Some(id);
        }
        rest = &after[close + 1..];
    }
    None
}

/// The task ID a branch starts with, `<id>/…`.
#[must_use]
pub fn in_branch(branch: &str) -> Option<&str> {
    let first = branch.split('/').next().unwrap_or_default();
    (branch.contains('/') && is_task_id(first)).then_some(first)
}

/// The task ID in a pull request's title, else in its branch.
#[must_use]
pub fn find<'a>(title: Option<&'a str>, branch: Option<&'a str>) -> Option<&'a str> {
    title
        .and_then(in_title)
        .or_else(|| branch.and_then(in_branch))
}

/// Whether `word` looks like an AgentRQ task ID.
#[must_use]
pub fn is_task_id(word: &str) -> bool {
    word.len() == 11
        && word.chars().all(|c| c.is_ascii_alphanumeric())
        && word.chars().any(|c| c.is_ascii_digit())
        && word.chars().any(|c| c.is_ascii_uppercase())
        && word.chars().any(|c| c.is_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_an_id_from_a_word() {
        assert!(is_task_id("0kGogHmaqvZ"));
        assert!(!is_task_id("refactoring"));
        assert!(!is_task_id("0KGOGHMAQVZ"));
        assert!(!is_task_id("0kgoghmaqvz"));
        assert!(!is_task_id("kGogHmaqvZx"));
        assert!(!is_task_id("0kGogHmaqv"));
        assert!(!is_task_id("0kGogHmaq-Z"));
    }

    #[test]
    fn finds_an_id_in_a_title() {
        assert_eq!(in_title("Fix login (0kGogHmaqvZ)"), Some("0kGogHmaqvZ"));
        assert_eq!(
            in_title("Fix (refactoring) login (task 0kGogHmaqvZ)"),
            Some("0kGogHmaqvZ")
        );
        assert_eq!(in_title("Fix login (refactoring)"), None);
        assert_eq!(in_title("Fix login (0kGogHmaqvZ"), None);
        assert_eq!(in_title("Fix login 0kGogHmaqvZ"), None);
    }

    #[test]
    fn finds_an_id_in_a_branch() {
        assert_eq!(in_branch("0kGogHmaqvZ/fix-login"), Some("0kGogHmaqvZ"));
        assert_eq!(in_branch("0kGogHmaqvZ"), None);
        assert_eq!(in_branch("feature/0kGogHmaqvZ"), None);
    }

    #[test]
    fn prefers_the_title() {
        assert_eq!(
            find(Some("x (0kGogHmaqvZ)"), Some("0nDT2iTEWWq/y")),
            Some("0kGogHmaqvZ")
        );
        assert_eq!(find(Some("x"), Some("0nDT2iTEWWq/y")), Some("0nDT2iTEWWq"));
        assert_eq!(find(None, None), None);
    }
}
