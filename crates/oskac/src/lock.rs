// SPDX-License-Identifier: Apache-2.0
//! `oska.lock`, written and verified by the commands (ADR 0042, #934).
//!
//! - On load, a package of the graph that the lockfile locks must be the
//!   cached one: its hash and commit are checked (`E0428`).
//! - After a check with no diagnostics, the lockfile the graph gives is
//!   compared with the file. A command that finds none, or a stale one,
//!   writes it. With `--locked`, which `CI` makes the default, it refuses
//!   instead (`E0435`), and a file that cannot be written is `E0436`.
//!
//! A package with no dependencies has no lockfile, and gets none.

use std::collections::BTreeMap;

use oska_check::{CheckReport, Lockfile, Package, PackageFiles, LOCKFILE_PATH};
use oska_syntax::Diagnostic;

use crate::package::Files;
use crate::sha256;

/// The files of the graph's packages, read from the cache.
#[derive(Debug, Default)]
pub struct Locking {
    pub files: BTreeMap<String, PackageFiles>,
}

/// The text of `oska.lock` in the package `files` reads, `None` when it
/// is not there.
fn existing(files: &Files) -> Result<Option<String>, Diagnostic> {
    match files.read(&[LOCKFILE_PATH]) {
        Ok(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| oska_check::lockfile_unreadable("it is not valid UTF-8")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(oska_check::lockfile_unreadable(&e.to_string())),
    }
}

/// The diagnostics for a lockfile that exists and does not match the
/// cached packages of `locking`: its own errors, and `E0428` for each
/// locked package that is not the cached one.
pub fn verify(files: &Files, package: &Package, locking: &Locking) -> Vec<Diagnostic> {
    let text = match existing(files) {
        Ok(Some(text)) => text,
        Ok(None) => return Vec::new(),
        Err(d) => return vec![d],
    };
    let lock = match Lockfile::parse(&text) {
        Ok(lock) => lock,
        Err(d) => return vec![d],
    };
    let mut found = Vec::new();
    for p in &package.dependencies.packages {
        let (Some(entry), Some(cached)) =
            (lock.entry(&p.url, &p.version), locking.files.get(&p.url))
        else {
            continue;
        };
        if let Err(d) = entry.verify(cached, sha256::digest) {
            found.push(d);
        }
    }
    found
}

/// Bring `oska.lock` in `dir` in line with the graph of `package`, whose
/// check is `report`. Nothing happens for a report with diagnostics.
pub fn settle(
    dir: &str,
    package: &Package,
    locking: &Locking,
    report: &CheckReport,
) -> Result<(), Diagnostic> {
    if !report.diagnostics.is_empty() {
        return Ok(());
    }
    let entries = oska_check::lock_entries(
        report,
        &package.dependencies,
        &locking.files,
        sha256::digest,
    )?;
    let wanted = Lockfile::new(entries);
    let text = wanted.write();
    let files = Files::open(std::path::Path::new(dir))
        .map_err(|e| oska_check::lock_unwritable(&format!("cannot read {dir}: {e}")))?;
    let have = existing(&files)?;
    if have.as_deref() == Some(text.as_str()) || (have.is_none() && package.dependencies.is_empty())
    {
        return Ok(());
    }
    if crate::dependencies::locked() {
        let old = have.as_deref().and_then(|t| Lockfile::parse(t).ok());
        return Err(oska_check::lock_would_change(&describe(
            have.is_some(),
            old.as_ref(),
            &wanted,
        )));
    }
    files
        .replace(&[LOCKFILE_PATH], text.as_bytes())
        .map_err(|e| oska_check::lock_unwritable(&e.to_string()))
}

/// What differs between the lockfile on disk (`old`, `None` when it is
/// not a lockfile) and the one the graph gives.
fn describe(exists: bool, old: Option<&Lockfile>, wanted: &Lockfile) -> String {
    if !exists {
        return "it is missing".to_string();
    }
    let Some(old) = old else {
        return "it is not a lockfile".to_string();
    };
    let mut parts = Vec::new();
    for e in &wanted.packages {
        match old
            .packages
            .iter()
            .find(|o| o.url == e.url && o.version == e.version)
        {
            None => parts.push(format!("`{}@{}` is added", e.url, e.version)),
            Some(o) if o != e => parts.push(format!("`{}@{}` changes", e.url, e.version)),
            Some(_) => {}
        }
    }
    for o in &old.packages {
        if !wanted
            .packages
            .iter()
            .any(|e| e.url == o.url && e.version == o.version)
        {
            parts.push(format!("`{}@{}` is removed", o.url, o.version));
        }
    }
    if parts.is_empty() {
        "it is not in its canonical form".to_string()
    } else {
        parts.join(", ")
    }
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]
mod tests {
    use super::*;

    #[test]
    fn a_lockfile_that_is_not_utf8_is_malformed_not_rewritten() {
        let dir = std::env::temp_dir().join(format!("oska-lock-utf8-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(dir.join(LOCKFILE_PATH), [b'{', 0xff, 0xfe]).expect("write");
        let files = Files::open(&dir).expect("open");
        let d = existing(&files).expect_err("refused");
        assert_eq!(d.code, "E0426");
        assert!(d.message.contains("UTF-8"), "{}", d.message);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
