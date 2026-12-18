// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! Text a workflow passes on: logs and diffs cut to `/limits/maxBytes`.

/// A text, cut to a size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cut {
    /// The text kept.
    pub text: String,
    /// How many bytes were dropped: 0 when it all fit.
    pub dropped: usize,
}

impl Cut {
    /// Whether anything was dropped.
    #[must_use]
    pub fn was_cut(&self) -> bool {
        self.dropped > 0
    }

    /// A note for a summary when the text was cut, such as ` (log cut to
    /// 200000 bytes)`, else nothing.
    #[must_use]
    pub fn note(&self, what: &str) -> String {
        if self.was_cut() {
            format!(" ({what} cut to {} bytes)", self.text.len())
        } else {
            String::new()
        }
    }
}

/// The first `max_bytes` bytes of `text`, cut on a character boundary.
#[must_use]
pub fn head(text: &str, max_bytes: usize) -> Cut {
    let end = boundary(text, max_bytes.min(text.len()), false);
    Cut {
        text: text[..end].to_owned(),
        dropped: text.len() - end,
    }
}

/// The last `max_bytes` bytes of `text`, cut on a character boundary: the
/// end of a log is where it failed.
#[must_use]
pub fn tail(text: &str, max_bytes: usize) -> Cut {
    let start = boundary(text, text.len().saturating_sub(max_bytes), true);
    Cut {
        text: text[start..].to_owned(),
        dropped: start,
    }
}

/// The nearest character boundary to `at`, looking down, or up with `up`.
fn boundary(text: &str, mut at: usize, up: bool) -> usize {
    while !text.is_char_boundary(at) {
        if up {
            at += 1;
        } else {
            at -= 1;
        }
    }
    at
}

/// `text` as one line of at most `max_chars` characters, with `…` when cut.
#[must_use]
pub fn line(text: &str, max_chars: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max_chars {
        return flat;
    }
    let mut kept: String = flat.chars().take(max_chars.saturating_sub(1)).collect();
    kept.push('…');
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_what_fits() {
        let cut = head("hello", 10);
        assert_eq!(cut.text, "hello");
        assert!(!cut.was_cut());
        assert_eq!(cut.note("log"), "");
        assert_eq!(tail("hello", 10).text, "hello");
    }

    #[test]
    fn cuts_on_character_boundaries() {
        let cut = head("aé b", 2);
        assert_eq!(cut.text, "a");
        assert_eq!(cut.dropped, 4);
        assert_eq!(cut.note("diff"), " (diff cut to 1 bytes)");
        let cut = tail("a bé", 2);
        assert_eq!(cut.text, "é");
        assert_eq!(cut.dropped, 3);
        assert!(cut.was_cut());
        assert_eq!(tail("aé", 1).text, "");
    }

    #[test]
    fn flattens_a_line() {
        assert_eq!(line("a\n  b", 10), "a b");
        assert_eq!(line("abcdef", 4), "abc…");
        assert_eq!(line("abc", 0), "…");
    }
}
