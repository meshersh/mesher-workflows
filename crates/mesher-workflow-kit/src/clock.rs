// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! The time, for a workflow that has no clock: the built-in `time`
//! connector's `now`, read into a [`Now`], and RFC 3339 times computed from
//! it ("since 24 hours ago" for AgentRQ `task changes` or a GitHub search).

use mesher_sdk::workflow::Failure;
use serde_json::{Value, json};

use crate::{Call, remote};

/// `time now` in `time_zone` (an IANA name; UTC when `None`).
#[must_use]
pub fn now(time_zone: Option<&str>) -> Call {
    let input = match time_zone {
        Some(zone) => json!({"timeZone": zone}),
        None => json!({}),
    };
    Call::new("time", "now", input)
}

/// What `time now` answered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Now {
    /// Unix seconds.
    pub unix: i64,
    /// The date in the time zone asked for, `YYYY-MM-DD`.
    pub date: String,
    /// The weekday there, such as `Monday`.
    pub weekday: String,
}

impl Now {
    /// The time `hours` before this one, as RFC 3339 in UTC.
    #[must_use]
    pub fn hours_ago(&self, hours: i64) -> String {
        rfc3339(self.unix - hours * 3600)
    }
}

/// The answer of [`now`].
///
/// # Errors
///
/// A [`Failure`] when the tool failed or the answer has no `unix`.
pub fn parse_now(result: &Value) -> Result<Now, Failure> {
    let answer = remote::payload(result)?;
    let unix = answer
        .get("unix")
        .and_then(Value::as_i64)
        .ok_or_else(|| Failure::new("the time has no unix seconds"))?;
    let text = |key: &str| {
        answer
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    Ok(Now {
        unix,
        date: text("date"),
        weekday: text("weekday"),
    })
}

/// `unix` seconds as RFC 3339 in UTC, `YYYY-MM-DDTHH:MM:SSZ`.
#[must_use]
pub fn rfc3339(unix: i64) -> String {
    let days = unix.div_euclid(86_400);
    let secs = unix.rem_euclid(86_400);
    let (year, month, day) = civil(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        secs / 3600,
        secs % 3600 / 60,
        secs % 60
    )
}

/// The proleptic Gregorian date `days` after 1970-01-01 (Howard Hinnant's
/// `civil_from_days`).
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_for_the_time() {
        assert_eq!(now(None).input, json!({}));
        let c = now(Some("Europe/Istanbul"));
        assert_eq!((c.connector.as_str(), c.tool.as_str()), ("time", "now"));
        assert_eq!(c.input["timeZone"], "Europe/Istanbul");
    }

    #[test]
    fn reads_the_time() {
        let answer = json!({"unix": 1_797_584_400, "date": "2026-12-18", "weekday": "Friday"});
        let now = parse_now(&answer).unwrap();
        assert_eq!(now.weekday, "Friday");
        assert_eq!(now.date, "2026-12-18");
        assert_eq!(now.hours_ago(24), "2026-12-17T09:00:00Z");
        let text = json!("{\"unix\": 0}");
        assert_eq!(parse_now(&text).unwrap().date, "");
        assert!(parse_now(&json!({})).is_err());
        assert!(parse_now(&json!({"isError": true})).is_err());
    }

    #[test]
    fn writes_rfc3339() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(rfc3339(1_767_225_599), "2025-12-31T23:59:59Z");
        assert_eq!(rfc3339(-1), "1969-12-31T23:59:59Z");
    }
}
