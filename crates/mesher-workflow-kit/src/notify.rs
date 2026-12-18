// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! Telling people: a Discord message or an email.
//!
//! Discord is the `discord` connector's `sendMessage`. Email is the
//! `google-gmail` connector's `sendEmail`: Google's own Gmail remote
//! (`gmail`) has no tool that sends.

use serde_json::json;

use crate::Call;

/// The most characters Discord takes in one message.
pub const DISCORD_MAX_CHARS: usize = 2000;

/// `discord sendMessage` to the channel `channel_id`, cut to
/// [`DISCORD_MAX_CHARS`] (Discord refuses a longer one rather than split it).
#[must_use]
pub fn discord(channel_id: &str, content: &str) -> Call {
    let content = if content.chars().count() > DISCORD_MAX_CHARS {
        let mut kept: String = content.chars().take(DISCORD_MAX_CHARS - 1).collect();
        kept.push('…');
        kept
    } else {
        content.to_owned()
    };
    Call::new(
        "discord",
        "sendMessage",
        json!({"channelId": channel_id, "content": content}),
    )
}

/// `google-gmail sendEmail`: a plain-text email to `to`.
#[must_use]
pub fn email(to: &[String], subject: &str, body: &str) -> Call {
    Call::new(
        "google-gmail",
        "sendEmail",
        json!({"to": to, "subject": subject, "body": body}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sends_to_discord() {
        let c = discord("1100000000000000001", "Shipped");
        assert_eq!(
            (c.connector.as_str(), c.tool.as_str()),
            ("discord", "sendMessage")
        );
        assert_eq!(
            c.input,
            json!({"channelId": "1100000000000000001", "content": "Shipped"})
        );
        let long = "é".repeat(2500);
        let cut = discord("1", &long).input["content"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(cut.chars().count(), DISCORD_MAX_CHARS);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn sends_an_email() {
        let c = email(&["<recipient>".into()], "Digest", "Body");
        assert_eq!(
            (c.connector.as_str(), c.tool.as_str()),
            ("google-gmail", "sendEmail")
        );
        assert_eq!(
            c.input,
            json!({"to": ["<recipient>"], "subject": "Digest", "body": "Body"})
        );
    }
}
