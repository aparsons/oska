// SPDX-License-Identifier: Apache-2.0
//! The typed authority policy (spec #1471, ticket #1472, ADR 0078): each
//! field of a policy is read once, here (`version` in `policy.rs`, before
//! the canonical form is made), and a field of the wrong shape refuses the
//! whole policy, naming the field. `policy sign`, `policy verify` and every
//! gated command read a policy through [`Policy::read`], so they refuse the
//! same ones.

use oska_check::authority_diff::{diff_against, Against, AuthorityRecord};
use oska_check::{carries_ceiling, Class};

use crate::json::Json;

/// The top-level fields of a policy. Any other is refused, so a
/// misspelled one (`protect`) does not silently sign nothing.
const FIELDS: [&str; 9] = [
    "project",
    "version",
    "baseline",
    "approved",
    "grant",
    "ceilings",
    "protected",
    "permit_weakening",
    "guard_base",
];

/// A policy's fields. `policy_scope` says what `approved`, `grant`,
/// `ceilings` and `protected` sign.
#[derive(Debug, Clone)]
pub(crate) struct Policy {
    /// The package name the policy covers.
    pub(crate) project: String,
    pub(crate) version: u64,
    /// What is approved; nothing when the policy has no `baseline`.
    pub(crate) baseline: AuthorityRecord,
    /// The signed kinds of each dependency alias.
    pub(crate) approved: Vec<(String, Vec<String>)>,
    pub(crate) grant: Option<AuthorityRecord>,
    /// The highest classification a capability kind may name.
    pub(crate) ceilings: Vec<(String, Class)>,
    pub(crate) protected: Vec<Protected>,
    /// The `weakening` entries a person permits, keys in byte order.
    pub(crate) permit_weakening: Vec<Json>,
    /// The full id of the commit the Stop gate compares with.
    pub(crate) guard_base: Option<String>,
}

/// One file that must be byte for byte what was signed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Protected {
    pub(crate) path: String,
    pub(crate) sha256: String,
}

impl Policy {
    /// Read the fields of `value`, a JSON object with its keys in byte
    /// order, whose `version` was read before.
    pub(super) fn read(value: &Json, version: u64) -> Result<Policy, String> {
        let project = match value.get("project") {
            Some(Json::Str(name)) if !name.is_empty() => name.clone(),
            _ => {
                return Err(
                    "a policy needs a `project`, the package name in the oska.toml it covers"
                        .to_string(),
                )
            }
        };
        known_fields(value)?;
        Ok(Policy {
            project,
            version,
            baseline: match value.get("baseline") {
                Some(baseline) => record("baseline", baseline)?,
                None => AuthorityRecord::default(),
            },
            approved: value
                .get("approved")
                .map_or_else(|| Ok(Vec::new()), approved)?,
            grant: value
                .get("grant")
                .map(|grant| record("grant", grant))
                .transpose()?,
            ceilings: value
                .get("ceilings")
                .map_or_else(|| Ok(Vec::new()), ceilings)?,
            protected: value
                .get("protected")
                .map_or_else(|| Ok(Vec::new()), protected)?,
            permit_weakening: value
                .get("permit_weakening")
                .map_or_else(|| Ok(Vec::new()), permit_weakening)?,
            guard_base: value.get("guard_base").map(guard_base).transpose()?,
        })
    }
}

fn known_fields(value: &Json) -> Result<(), String> {
    let Json::Obj(fields) = value else {
        return Err("a policy is a JSON object".to_string());
    };
    match fields.iter().find(|(k, _)| !FIELDS.contains(&k.as_str())) {
        Some((field, _)) => Err(format!(
            "unknown field `{field}`; a policy holds {}",
            FIELDS.map(|f| format!("`{f}`")).join(", ")
        )),
        None => Ok(()),
    }
}

/// An authority record, in the baseline's format.
fn record(field: &str, value: &Json) -> Result<AuthorityRecord, String> {
    let mut text = String::new();
    value.write(&mut text);
    AuthorityRecord::read(&text)
        .and_then(|record| {
            // A record that cannot be compared, such as one with two
            // functions of one name, is malformed too.
            diff_against(Against::Baseline, &record, &AuthorityRecord::default())?;
            Ok(record)
        })
        .map_err(|why| format!("`{field}`: {why}"))
}

fn approved(value: &Json) -> Result<Vec<(String, Vec<String>)>, String> {
    let shape = "`approved` is an object of capability kind arrays, one per dependency";
    let Json::Obj(fields) = value else {
        return Err(shape.to_string());
    };
    fields
        .iter()
        .map(|(alias, kinds)| {
            let Json::Arr(kinds) = kinds else {
                return Err(shape.to_string());
            };
            let kinds = kinds
                .iter()
                .map(|kind| kind.as_str().map(str::to_string))
                .collect::<Option<_>>()
                .ok_or(shape)?;
            Ok((alias.clone(), kinds))
        })
        .collect()
}

fn ceilings(value: &Json) -> Result<Vec<(String, Class)>, String> {
    let shape = "`ceilings` is an object naming a classification for `HostConnect` or \
                 `Connection`";
    let Json::Obj(fields) = value else {
        return Err(shape.to_string());
    };
    fields
        .iter()
        .map(
            |(kind, level)| match level.as_str().and_then(Class::named) {
                Some(class) if class.level().is_some() && carries_ceiling(kind) => {
                    Ok((kind.clone(), class))
                }
                _ => Err(shape.to_string()),
            },
        )
        .collect()
}

fn protected(value: &Json) -> Result<Vec<Protected>, String> {
    let shape = "`protected` is an array of objects with a `path` and its `sha256`";
    let Json::Arr(entries) = value else {
        return Err(shape.to_string());
    };
    entries
        .iter()
        .map(|entry| {
            let (Json::Obj(fields), Some(path), Some(sha256)) = (
                entry,
                entry.get("path").and_then(Json::as_str),
                entry.get("sha256").and_then(Json::as_str),
            ) else {
                return Err(shape.to_string());
            };
            if fields.len() != 2 {
                return Err(shape.to_string());
            }
            if protected_names(path).is_none() {
                return Err(format!(
                    "`protected`: `{path}` is not a relative path inside the package, written \
                     with `/`"
                ));
            }
            if !lower_hex(sha256, &[64]) {
                return Err(format!(
                    "`protected`: the `sha256` of `{path}` is not 64 lowercase hex digits"
                ));
            }
            Ok(Protected {
                path: path.to_string(),
                sha256: sha256.to_string(),
            })
        })
        .collect()
}

/// The names of the protected path `path`, if it is relative, written with
/// `/`, and stays inside the package.
pub(crate) fn protected_names(path: &str) -> Option<Vec<&str>> {
    let names: Vec<&str> = path.split('/').collect();
    let bad = |n: &&str| matches!(*n, "" | "." | "..") || n.contains(['\\', ':']);
    (!names.iter().any(bad)).then_some(names)
}

/// Whether `text` is lowercase hex digits, of one of the `lengths`.
fn lower_hex(text: &str, lengths: &[usize]) -> bool {
    lengths.contains(&text.len()) && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn permit_weakening(value: &Json) -> Result<Vec<Json>, String> {
    match value {
        Json::Arr(entries) if entries.iter().all(is_weakening) => Ok(entries.clone()),
        _ => Err(
            "`permit_weakening` is an array of `weakening` entries, each an object \
                  copied whole from `oskac check --guard <base> --format=json` (without \
                  `permitted`)"
                .to_string(),
        ),
    }
}

/// Whether `entry` has the fields, and no others, that the guard's report
/// gives an entry of its `kind` (`Weakening::to_json` and the `id`). Any
/// other could never equal a finding, so would silently permit nothing.
fn is_weakening(entry: &Json) -> bool {
    let text = |name: &str| matches!(entry.get(name), Some(Json::Str(_)));
    let number = |name: &str| matches!(entry.get(name), Some(Json::Num(_)));
    let texts = |name: &str| {
        matches!(entry.get(name), Some(Json::Arr(items))
            if items.iter().all(|item| item.as_str().is_some()))
    };
    let (Json::Obj(fields), Some(kind)) = (entry, entry.get("kind").and_then(Json::as_str)) else {
        return false;
    };
    // How many fields the kind adds, and whether they are all there.
    let (more, there) = match kind {
        "test_removed" | "test_marked_integration" => (0, true),
        "test_renamed" => (1, text("new_name")),
        "assertions_lost" | "contract_count_lower" => (2, number("before") && number("after")),
        "contract_removed" | "contract_trivial" => (2, text("clause") && text("text")),
        "contract_disjunct" => (3, text("clause") && text("text") && text("now")),
        "new_audit_site" => (3, text("call") && number("before") && number("after")),
        "approved_grown" => (1, texts("gained")),
        _ => return false,
    };
    let id = entry
        .get("id")
        .and_then(Json::as_str)
        .and_then(|id| id.strip_prefix("sha256:"));
    // `kind`, `name`, `path` and `id`, and the kind's own.
    fields.len() == 4 + more
        && there
        && text("name")
        && text("path")
        && id.is_some_and(|id| lower_hex(id, &[64]))
}

fn guard_base(value: &Json) -> Result<String, String> {
    value
        .as_str()
        .filter(|id| lower_hex(id, &[40, 64]))
        .map(str::to_string)
        .ok_or_else(|| {
            "`guard_base` is the full id (40 or 64 lowercase hex digits) of a reviewed commit"
                .to_string()
        })
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]
mod tests {
    use super::*;
    use oska_check::guard::{Weakening, WeakeningKind};

    fn read(fields: &str) -> Result<Policy, String> {
        let text = format!("{{\"project\":\"demo\"{fields}}}");
        Policy::read(&Json::parse(&text).expect("JSON"), 1)
    }

    const EMPTY_RECORD: &str = "{\"format\":1,\"functions\":[],\"audit\":[],\"attenuations\":[]}";

    /// A `permit_weakening` entry: `fields` and an `id`.
    fn entry(fields: &str) -> String {
        format!("{{{fields},\"id\":\"sha256:{}\"}}", "c".repeat(64))
    }

    #[test]
    fn every_entry_the_guard_reports_can_be_permitted() {
        let text = || "x".to_string();
        let kinds = [
            WeakeningKind::TestRemoved,
            WeakeningKind::TestRenamed { new_name: text() },
            WeakeningKind::AssertionsLost {
                before: 2,
                after: 1,
            },
            WeakeningKind::TestMarkedIntegration,
            WeakeningKind::ContractRemoved {
                clause: "requires",
                text: text(),
            },
            WeakeningKind::ContractTrivial {
                clause: "requires",
                text: text(),
            },
            WeakeningKind::ContractDisjunct {
                clause: "ensures",
                text: text(),
                now: text(),
            },
            WeakeningKind::ContractCountLower {
                before: 2,
                after: 1,
            },
            WeakeningKind::NewAuditSite {
                call: text(),
                before: 0,
                after: 1,
            },
            WeakeningKind::ApprovedGrown {
                gained: vec![text()],
            },
        ];
        for kind in kinds {
            let json = Weakening {
                kind,
                name: String::new(),
                path: text(),
                subject: text(),
            }
            .to_json();
            let entry = entry(&json[1..json.len() - 1]);
            let said = read(&format!(",\"permit_weakening\":[{entry}]"));
            assert!(said.is_ok(), "{entry}: {:?}", said.err());
        }
    }

    #[test]
    fn an_entry_the_guard_cannot_have_written_is_refused() {
        let removed = "\"kind\":\"test_removed\",\"name\":\"t\",\"path\":\"a\"";
        let lost = "\"kind\":\"assertions_lost\",\"name\":\"t\",\"path\":\"a\"";
        let grown = "\"kind\":\"approved_grown\",\"name\":\"t\",\"path\":\"a\"";
        let cases = [
            "{}".to_string(),
            format!("{{{removed}}}"),
            format!("{{{removed},\"id\":\"x\"}}"),
            entry("\"kind\":\"test_removd\",\"name\":\"t\",\"path\":\"a\""),
            entry("\"kind\":\"test_removed\",\"nme\":\"t\",\"path\":\"a\""),
            entry("\"kind\":\"test_removed\",\"name\":1,\"path\":\"a\""),
            entry(&format!("{removed},\"permitted\":true")),
            entry(&format!("{lost},\"before\":2")),
            entry(&format!("{lost},\"before\":\"2\",\"after\":1")),
            entry(&format!("{grown},\"gained\":[1]")),
        ];
        for value in cases {
            let why = read(&format!(",\"permit_weakening\":[{value}]"))
                .err()
                .unwrap_or_default();
            assert!(why.contains("`permit_weakening`"), "{value}: {why}");
        }
    }

    #[test]
    fn a_protected_entry_no_gate_could_match_is_refused() {
        let digest = "a".repeat(64);
        let cases = [
            ("../x", digest.clone()),
            ("/etc/hostname", digest.clone()),
            ("a//b", digest.clone()),
            ("", digest.clone()),
            ("./a", digest.clone()),
            ("a\\\\b", digest.clone()),
            ("a:b", digest.clone()),
            ("a", "00".to_string()),
            ("a", "A".repeat(64)),
            ("a", "g".repeat(64)),
        ];
        for (path, sha256) in cases {
            let why = read(&format!(
                ",\"protected\":[{{\"path\":\"{path}\",\"sha256\":\"{sha256}\"}}]"
            ))
            .err()
            .unwrap_or_default();
            assert!(why.contains("`protected`"), "{path} {sha256}: {why}");
        }
    }

    #[test]
    fn a_policy_that_is_no_object_is_refused() {
        for text in ["[]", "1", "null"] {
            assert!(Policy::read(&Json::parse(text).expect("JSON"), 1).is_err());
        }
    }

    #[test]
    fn every_field_is_read() {
        let id = "a".repeat(40);
        let digest = "b".repeat(64);
        let entry = entry("\"kind\":\"test_removed\",\"name\":\"t\",\"path\":\"a\"");
        let policy = read(&format!(
            ",\"baseline\":{EMPTY_RECORD},\"grant\":{EMPTY_RECORD},\
             \"approved\":{{\"wire\":[\"Net\"]}},\"ceilings\":{{\"HostConnect\":\"Internal\"}},\
             \"protected\":[{{\"path\":\"a\",\"sha256\":\"{digest}\"}}],\
             \"permit_weakening\":[{entry}],\"guard_base\":\"{id}\""
        ))
        .expect("a policy");
        assert_eq!(policy.project, "demo");
        assert_eq!(
            policy.approved,
            [("wire".to_string(), vec!["Net".to_string()])]
        );
        assert!(policy.grant.is_some());
        assert_eq!(
            policy.ceilings,
            [("HostConnect".to_string(), Class::Internal)]
        );
        assert_eq!(policy.protected[0].path, "a");
        assert_eq!(policy.permit_weakening.len(), 1);
        assert_eq!(policy.guard_base, Some(id));
    }

    #[test]
    fn a_field_that_is_absent_signs_nothing() {
        let policy = read("").expect("a policy");
        assert_eq!(policy.baseline, AuthorityRecord::default());
        assert!(policy.grant.is_none() && policy.guard_base.is_none());
        assert!(policy.approved.is_empty() && policy.permit_weakening.is_empty());
    }

    #[test]
    fn each_field_with_a_wrong_shape_is_refused_by_name() {
        let twice = "{\"name\":\"f\",\"authority\":[],\"pure\":true}";
        let twice = format!(
            "{{\"format\":1,\"functions\":[{twice},{twice}],\"audit\":[],\"attenuations\":[]}}"
        );
        let upper = format!("\"{}\"", "A".repeat(40));
        let short = format!("\"{}\"", "a".repeat(39));
        let cases: &[(&str, &[&str])] = &[
            ("baseline", &["null", "[]", "{}", "{\"format\":2}", &twice]),
            ("grant", &["null", "[]", "{}", &twice]),
            (
                "approved",
                &["null", "[\"Net\"]", "{\"a\":\"Net\"}", "{\"a\":[1]}"],
            ),
            (
                "ceilings",
                &[
                    "null",
                    "[]",
                    "{\"HostConect\":\"Public\"}",
                    "{\"HostConnect\":\"public\"}",
                    "{\"HostConnect\":1}",
                ],
            ),
            (
                "protected",
                &[
                    "null",
                    "{}",
                    "[\"a\"]",
                    "[{\"path\":\"a\"}]",
                    "[{\"path\":1,\"sha256\":\"b\"}]",
                    "[{\"path\":\"a\",\"sha256\":\"b\",\"more\":1}]",
                ],
            ),
            (
                "permit_weakening",
                &["null", "{}", "true", "[\"x\"]", "[[]]"],
            ),
            (
                "guard_base",
                &["null", "1", "\"HEAD\"", "\"\"", &upper, &short],
            ),
        ];
        for (field, values) in cases {
            for value in *values {
                let said = read(&format!(",\"{field}\":{value}"));
                let why = said.err().unwrap_or_default();
                assert!(
                    why.contains(&format!("`{field}`")),
                    "{field} {value}: {why}"
                );
            }
        }
        for project in ["", ",\"project\":1", ",\"project\":\"\""] {
            let text = format!("{{\"x\":1{project}}}");
            let why = Policy::read(&Json::parse(&text).expect("JSON"), 1)
                .err()
                .unwrap_or_default();
            assert!(why.contains("`project`"), "{text}: {why}");
        }
    }
}
