// SPDX-License-Identifier: Apache-2.0
//! The date `oskac check` holds the algorithm policy to (ADR 0061): the
//! system clock's, unless `--today DATE` or `OSKA_TODAY` gives one, which
//! pins a check for a reproducible run and is the tests' fake clock.

use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use oska_check::crypto_policy::Date;

/// The date `--today` gave, as written, before it is read.
static GIVEN: OnceLock<String> = OnceLock::new();

/// Remember the `--today` argument.
pub(crate) fn given(text: String) {
    let _ = GIVEN.set(text);
}

/// Whether `--today` was given.
pub(crate) fn was_given() -> bool {
    GIVEN.get().is_some()
}

/// Today's date: `--today`, else `OSKA_TODAY`, else the system clock's
/// (UTC). An unreadable date is the message to print.
pub(crate) fn today() -> Result<Date, String> {
    let text = GIVEN
        .get()
        .cloned()
        .or_else(|| std::env::var("OSKA_TODAY").ok().filter(|v| !v.is_empty()));
    match text {
        Some(text) => Date::parse(&text).ok_or_else(|| {
            format!("`--today` and `OSKA_TODAY` take a date such as 2031-01-01, not `{text}`")
        }),
        None => {
            let seconds = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let days = i64::try_from(seconds / 86_400).unwrap_or(0);
            Ok(Date::from_days(days))
        }
    }
}
