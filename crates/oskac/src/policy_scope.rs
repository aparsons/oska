// SPDX-License-Identifier: Apache-2.0
//! What a signed authority policy holds besides its `baseline` (spec
//! #1307, ticket #1312, ADR 0078). All four are optional:
//!
//! - `approved`: `{"<alias>": ["<kind>", ...]}`. Each kind in the checked
//!   package's `oska.toml [approved]` must be covered by the signed kinds
//!   of that alias. Without the field nothing is signed, so any approved
//!   kind is refused.
//! - `grant`: an authority record in the baseline's format. The program,
//!   and a `--grant` file given to the same run, must stay within it.
//! - `ceilings`: `{"HostConnect": "Internal", "Connection": "Public"}`, the
//!   highest classification (ADR 0029) a function or `[approved]` may name
//!   for that capability, whatever the `baseline` says. A `Connection` with
//!   no entry takes the one of `HostConnect`.
//! - `protected`: `[{"path": "<file>", "sha256": "<hex>"}]`, files of the
//!   package that must be byte for byte what was signed. A path is
//!   relative, written with `/`, and names a regular file; a symlink at any
//!   part of it is refused.
//!
//! It fails closed: a field of the wrong shape, or a file that cannot be
//! read, refuses the program.

use std::path::Path;

use oska_check::authority_diff::{covers, diff_against, Against, AuthorityRecord};
use oska_check::{carries_ceiling, Class};

use crate::json::Json;
use crate::{package, policy, sha256};

/// One field of the policy that a person must edit, and the edit.
pub(crate) struct Edit {
    /// Such as `approved.wire` or `protected[0].sha256`.
    pub(crate) field: String,
    /// The edit, such as "adding `Clock` to `approved.wire`".
    pub(crate) change: String,
}

/// What goes past the signed fields, and the edits that would sign it.
#[derive(Default)]
pub(crate) struct Past {
    pub(crate) said: Vec<String>,
    pub(crate) edits: Vec<Edit>,
}

impl Past {
    fn add(&mut self, said: String, field: impl Into<String>, change: String) {
        self.said.push(said);
        self.edits.push(Edit {
            field: field.into(),
            change,
        });
    }
}

/// Why the package in `dir`, with the `oska.toml` text `manifest` and the
/// authority `current`, goes past what the
/// verified policy `canonical` signs (empty: it does not). An error
/// says why that cannot be told.
pub(crate) fn violations(
    canonical: &str,
    dir: &str,
    manifest: &str,
    current: &AuthorityRecord,
    grant_file: Option<&str>,
) -> Result<Past, String> {
    let policy = Json::parse(canonical)?;
    let dir = Path::new(dir);
    let approvals = approvals(dir, manifest)?;
    let mut out = Past::default();
    approved(policy.get("approved"), &approvals, &mut out)?;
    if let Some(grant) = policy.get("grant") {
        granted(grant, current, grant_file, &mut out)?;
    }
    if let Some(ceilings) = policy.get("ceilings") {
        ceiling(ceilings, current, &approvals, &mut out)?;
    }
    if let Some(protected) = policy.get("protected") {
        protected_files(protected, dir, &mut out)?;
    }
    Ok(out)
}

/// `[approved]` of `manifest`, that of the package in `dir`: each alias and
/// its kinds.
fn approvals(dir: &Path, manifest: &str) -> Result<Vec<(String, Vec<String>)>, String> {
    let manifest =
        oska_check::parse_manifest(oska_check::MANIFEST_PATH, manifest).map_err(|_| {
            let file = dir.join(oska_check::MANIFEST_PATH);
            format!("{} is not a valid manifest", file.display())
        })?;
    Ok(manifest
        .approved
        .into_iter()
        .map(|a| (a.alias, a.kinds))
        .collect())
}

fn texts(value: &Json) -> Option<Vec<&str>> {
    match value {
        Json::Arr(items) => items.iter().map(Json::as_str).collect(),
        _ => None,
    }
}

fn approved(
    signed: Option<&Json>,
    approvals: &[(String, Vec<String>)],
    out: &mut Past,
) -> Result<(), String> {
    let shape = "`approved` is an object of capability kind arrays, one per dependency";
    let signed: Vec<(&str, Vec<&str>)> = match signed {
        None => Vec::new(),
        Some(Json::Obj(fields)) => fields
            .iter()
            .map(|(alias, kinds)| Some((alias.as_str(), texts(kinds)?)))
            .collect::<Option<_>>()
            .ok_or(shape)?,
        Some(_) => return Err(shape.to_string()),
    };
    for (alias, kinds) in approvals {
        let allowed = signed
            .iter()
            .find(|(name, _)| name == alias)
            .map_or(&[][..], |(_, kinds)| kinds.as_slice());
        for kind in kinds {
            if !allowed.iter().any(|a| covers(a, kind)) {
                out.add(
                    format!(
                        "`oska.toml [approved]` of `{alias}` adds `{kind}`, which the signed \
                         `approved` does not hold"
                    ),
                    format!("approved.{alias}"),
                    format!("adding `{kind}` to `approved.{alias}`"),
                );
            }
        }
    }
    Ok(())
}

fn granted(
    grant: &Json,
    current: &AuthorityRecord,
    grant_file: Option<&str>,
    out: &mut Past,
) -> Result<(), String> {
    let mut text = String::new();
    grant.write(&mut text);
    let grant = AuthorityRecord::read(&text).map_err(|why| format!("the signed `grant`: {why}"))?;
    let mut past = |what: &str, record: &AuthorityRecord| -> Result<(), String> {
        let widenings = diff_against(Against::Grant, &grant, record)?.widenings();
        if !widenings.is_empty() {
            let widenings = widenings.join("; ");
            out.add(
                format!("{what} goes past the signed `grant`: {widenings}"),
                "grant",
                format!("changing `grant` to also allow what {what} does: {widenings}"),
            );
        }
        Ok(())
    };
    past("the program", current)?;
    if let Some(file) = grant_file {
        let record = std::fs::read_to_string(file)
            .map_err(|err| format!("cannot read the grant {file}: {err}"))
            .and_then(|text| AuthorityRecord::read(&text))?;
        past(&format!("the grant file {file}"), &record)?;
    }
    Ok(())
}

fn ceiling(
    signed: &Json,
    current: &AuthorityRecord,
    approvals: &[(String, Vec<String>)],
    out: &mut Past,
) -> Result<(), String> {
    let shape = "`ceilings` is an object naming a classification for `HostConnect` or \
                 `Connection`";
    let Json::Obj(fields) = signed else {
        return Err(shape.to_string());
    };
    let mut caps = Vec::new();
    for (kind, level) in fields {
        let level = level.as_str().and_then(Class::named).and_then(Class::level);
        match level {
            Some(level) if carries_ceiling(kind) => {
                caps.push((kind.as_str(), level));
            }
            _ => return Err(shape.to_string()),
        }
    }
    let cap = |kind: &str| {
        let of = |wanted: &str| caps.iter().find(|(k, _)| *k == wanted).map(|(_, l)| *l);
        of(kind).or_else(|| of("HostConnect").filter(|_| kind == "Connection"))
    };
    let used = current
        .functions
        .iter()
        .flat_map(|f| f.authority.iter().map(move |e| (f.name.as_str(), e)))
        .chain(
            approvals
                .iter()
                .flat_map(|(alias, kinds)| kinds.iter().map(move |e| (alias.as_str(), e))),
        );
    // The highest level each kind needs.
    let mut needed: Vec<(&str, usize)> = Vec::new();
    for (owner, entry) in used {
        let Some((kind, level)) = entry.strip_suffix('>').and_then(|e| e.split_once('<')) else {
            continue;
        };
        let Some(max) = cap(kind) else {
            continue;
        };
        // A level with no known name is above every cap.
        let level = Class::named(level)
            .and_then(Class::level)
            .unwrap_or(usize::MAX);
        if level > max {
            out.said.push(format!(
                "`{owner}` names `{entry}`, above the signed ceiling `{}` of `{kind}`",
                Class::at(max).name()
            ));
            match needed.iter_mut().find(|(k, _)| *k == kind) {
                Some((_, l)) => *l = (*l).max(level),
                None => needed.push((kind, level)),
            }
        }
    }
    for (kind, level) in needed {
        let level = Class::at(level).name();
        out.edits.push(Edit {
            field: format!("ceilings.{kind}"),
            change: format!("setting `ceilings.{kind}` to `{level}`"),
        });
    }
    Ok(())
}

fn protected_files(signed: &Json, dir: &Path, out: &mut Past) -> Result<(), String> {
    let shape = "`protected` is an array of objects with a `path` and its `sha256`";
    let Json::Arr(entries) = signed else {
        return Err(shape.to_string());
    };
    for (at, entry) in entries.iter().enumerate() {
        let (Json::Obj(fields), Some(path), Some(digest)) = (
            entry,
            entry.get("path").and_then(Json::as_str),
            entry.get("sha256").and_then(Json::as_str),
        ) else {
            return Err(shape.to_string());
        };
        if fields.len() != 2 {
            return Err(shape.to_string());
        }
        match digest_of(dir, path) {
            Ok(found) if found == digest => {}
            Ok(found) => out.add(
                format!(
                    "the protected path `{path}` changed: the signed sha256 is `{digest}`, the \
                     file's is `{found}`"
                ),
                format!("protected[{at}].sha256"),
                format!("setting `protected[{at}].sha256` to `{found}` (`{path}`)"),
            ),
            Err(why) => out.add(
                format!("the protected path `{path}` {why}"),
                format!("protected[{at}]"),
                format!("restoring `{path}`, or removing `protected[{at}]`"),
            ),
        }
    }
    Ok(())
}

/// The SHA-256 of the regular file `path` under `dir`, with no symlink on
/// the way.
fn digest_of(dir: &Path, path: &str) -> Result<String, String> {
    let names: Vec<&str> = path.split('/').collect();
    if names
        .iter()
        .any(|n| matches!(*n, "" | "." | "..") || n.contains(['\\', ':']))
    {
        return Err("is not a relative path inside the package, written with `/`".to_string());
    }
    let mut at = dir.to_path_buf();
    for name in &names {
        at.push(name);
        let meta =
            std::fs::symlink_metadata(&at).map_err(|err| format!("cannot be read: {err}"))?;
        if meta.file_type().is_symlink() {
            return Err("is refused: it is, or goes through, a symlink".to_string());
        }
    }
    if !at.is_file() {
        return Err("is not a regular file".to_string());
    }
    // Opened part by part without following a link, so one swapped in
    // after the look above is not followed either.
    let bytes = package::Files::open(dir)
        .and_then(|files| files.read(&names))
        .map_err(|err| format!("cannot be read: {err}"))?;
    Ok(policy::hex(&sha256::digest(&bytes)))
}
