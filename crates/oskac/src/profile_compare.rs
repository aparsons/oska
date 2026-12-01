// SPDX-License-Identifier: Apache-2.0
//! `oskac profile --compare <before> <after>`: what changed between two
//! saved profiles (spec #986).
//!
//! The report lists the functions whose steps or values made differ,
//! the biggest change in steps first, then in bytes, in absolute numbers
//! and in percent. Profiles of two schema versions are refused: their
//! numbers may mean different things. A profile is never a gate, so a
//! comparison exits 0 whatever the difference.

use crate::json::{quote, Json};
use crate::profile::SCHEMA_VERSION;
use std::collections::BTreeMap;
use std::process::ExitCode;

/// How many changes the report lists.
const LISTED: usize = 20;

/// One function's numbers in a profile.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Numbers {
    steps: u64,
    values: u64,
    bytes: u64,
}

/// A saved profile, read: its version and the numbers by function name.
struct Saved {
    version: u64,
    functions: BTreeMap<String, Numbers>,
}

fn number(value: Option<&Json>) -> Option<u64> {
    let n = value?.as_f64()?;
    (n >= 0.0 && n.fract() == 0.0 && n < 9.0e15).then_some(n as u64)
}

fn read(path: &str) -> Result<Saved, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let json = Json::parse(&text).map_err(|e| format!("{path} is not a profile: {e}"))?;
    let version = number(json.get("version"))
        .ok_or_else(|| format!("{path} is not a profile: it has no `version`"))?;
    let mut functions = BTreeMap::new();
    if version == u64::from(SCHEMA_VERSION) {
        let Some(Json::Arr(list)) = json.get("functions") else {
            return Err(format!("{path} is not a profile: it has no `functions`"));
        };
        for item in list {
            let name = item
                .get("name")
                .and_then(Json::as_str)
                .ok_or_else(|| format!("{path} has a function with no name"))?;
            let steps = number(item.get("steps"))
                .ok_or_else(|| format!("{path}: `{name}` has no `steps`"))?;
            let (mut values, mut bytes) = (0, 0);
            if let Some(Json::Obj(kinds)) = item.get("allocations") {
                for (_, kind) in kinds {
                    values += number(kind.get("count")).unwrap_or(0);
                    bytes += number(kind.get("bytes")).unwrap_or(0);
                }
            }
            functions.insert(
                name.to_string(),
                Numbers {
                    steps,
                    values,
                    bytes,
                },
            );
        }
    }
    Ok(Saved { version, functions })
}

/// `after` against `before` as a percent with one decimal, truncated
/// toward zero, or `new` when `before` is 0 and `after` is not.
fn percent(before: u64, after: u64) -> String {
    if before == after {
        return "0.0%".to_string();
    }
    if before == 0 {
        return "new".to_string();
    }
    let tenths = (i128::from(after) - i128::from(before)) * 1000 / i128::from(before);
    let sign = if tenths < 0 { "-" } else { "+" };
    format!("{sign}{}.{}%", tenths.abs() / 10, tenths.abs() % 10)
}

fn delta(before: u64, after: u64) -> i128 {
    i128::from(after) - i128::from(before)
}

/// `oskac profile --compare`.
pub(crate) fn command(before: &str, after: &str, json: bool) -> ExitCode {
    let (a, b) = match (read(before), read(after)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(error), _) | (_, Err(error)) => return refuse(&error, json),
    };
    if a.version != b.version || a.version != u64::from(SCHEMA_VERSION) {
        return refuse(
            &format!(
                "the profiles have schema versions {} ({before}) and {} ({after}); this oskac \
                 compares version {SCHEMA_VERSION} only",
                a.version, b.version
            ),
            json,
        );
    }
    let names: std::collections::BTreeSet<&String> =
        a.functions.keys().chain(b.functions.keys()).collect();
    let mut changes: Vec<(&String, Numbers, Numbers)> = names
        .into_iter()
        .map(|name| {
            (
                name,
                a.functions.get(name).copied().unwrap_or_default(),
                b.functions.get(name).copied().unwrap_or_default(),
            )
        })
        .filter(|(_, x, y)| x != y)
        .collect();
    changes.sort_by(|(na, xa, ya), (nb, xb, yb)| {
        delta(xb.steps, yb.steps)
            .abs()
            .cmp(&delta(xa.steps, ya.steps).abs())
            .then_with(|| {
                delta(xb.bytes, yb.bytes)
                    .abs()
                    .cmp(&delta(xa.bytes, ya.bytes).abs())
            })
            .then_with(|| na.cmp(nb))
    });
    let total = changes.len();
    changes.truncate(LISTED);
    if json {
        let items: Vec<String> = changes
            .iter()
            .map(|(name, x, y)| {
                format!(
                    "{{\"name\":{},\"steps_before\":{},\"steps_after\":{},\"steps_change\":{},\"steps_percent\":{},\"values_before\":{},\"values_after\":{},\"bytes_before\":{},\"bytes_after\":{},\"bytes_change\":{},\"bytes_percent\":{}}}",
                    quote(name),
                    x.steps,
                    y.steps,
                    delta(x.steps, y.steps),
                    quote(&percent(x.steps, y.steps)),
                    x.values,
                    y.values,
                    x.bytes,
                    y.bytes,
                    delta(x.bytes, y.bytes),
                    quote(&percent(x.bytes, y.bytes)),
                )
            })
            .collect();
        outln!(
            "{{\"version\":{SCHEMA_VERSION},\"changed\":{total},\"changes\":[{}]}}",
            items.join(",")
        );
        return ExitCode::SUCCESS;
    }
    if total == 0 {
        outln!("No function changed.");
        return ExitCode::SUCCESS;
    }
    outln!(
        "{total} functions changed{}",
        if total > LISTED {
            format!(" (the {LISTED} with the biggest change in steps)")
        } else {
            String::new()
        }
    );
    outln!("");
    outln!("  STEPS  CHANGE  PERCENT  BYTES  CHANGE  PERCENT  FUNCTION");
    for (name, x, y) in &changes {
        outln!(
            "{:>7} {:>+7} {:>8} {:>6} {:>+7} {:>8}  {}",
            y.steps,
            delta(x.steps, y.steps),
            percent(x.steps, y.steps),
            y.bytes,
            delta(x.bytes, y.bytes),
            percent(x.bytes, y.bytes),
            oska_run::escape_control(name)
        );
    }
    ExitCode::SUCCESS
}

/// Refuse the comparison with `message`: an error, not a difference.
fn refuse(message: &str, json: bool) -> ExitCode {
    if json {
        outln!(
            "{{\"ok\":false,\"error\":\"compare\",\"message\":{}}}",
            quote(message)
        );
    } else {
        eprintln!("error: {message}");
    }
    ExitCode::FAILURE
}
