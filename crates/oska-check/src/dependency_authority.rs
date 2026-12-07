// SPDX-License-Identifier: Apache-2.0
//! The authority of the packages a package depends on, and the approval
//! that covers it (ADR 0041, ADR 0042, #933). Pure: no file I/O and no
//! `oska-sys`.
//!
//! - A package's **own authority** is the union of the authority of its
//!   `pub` functions, counted as an authority baseline counts a function
//!   (the report's `authority`, plus `cap fn` and `generic T` for a
//!   parameter that names no built-in kind). A private or `pub(pkg)`
//!   function is not part of a package's API, so it adds nothing.
//!   [`package_authorities`] computes it from a [`CheckReport`], and
//!   [`lock_entries`] puts it in the lockfile's `authority`.
//! - The `[approved]` array of a direct dependency covers the union of
//!   the authority of every package reachable from it, itself included
//!   ([`check_approvals`]). A kind is covered when a kind in the array
//!   covers it ([`crate::authority_diff::covers`]), so a narrowing passes
//!   and a widening anywhere below fails.
//!
//! - `E0430`: a package below an approved dependency has authority its
//!   dependency's approval does not cover. The message names the package,
//!   the kinds and the path of aliases from the direct dependency to it.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use oska_syntax::{Diagnostic, Span};

use crate::authority_diff::{covers, via_entries};
use crate::package::MANIFEST_PATH;
use crate::{codes, CheckReport, Dependencies, LockEntry, Manifest, PackageFiles, Sha256};

/// The own authority of each package of `dependencies`, in the order of
/// [`Dependencies::packages`]: the union of the authority of its `pub`
/// functions in `report`, as the kinds of an authority baseline.
pub fn package_authorities(
    report: &CheckReport,
    dependencies: &Dependencies,
) -> Vec<BTreeSet<String>> {
    let mut own: Vec<BTreeSet<String>> = vec![BTreeSet::new(); dependencies.packages.len()];
    let index: BTreeMap<String, usize> = dependencies
        .packages
        .iter()
        .enumerate()
        .map(|(i, p)| (format!("{}@{}", p.url, p.version), i))
        .collect();
    for function in &report.functions {
        let Some(i) = function.package.as_ref().and_then(|p| index.get(p)) else {
            continue;
        };
        if !function.public {
            continue;
        }
        own[*i].extend(function.authority.iter().cloned());
        for via in &function.via {
            own[*i].extend(via_entries(&via.capabilities, &via.generics));
        }
    }
    own
}

/// The lockfile entries of the packages of `dependencies`, with their own
/// authority from `report` and their hashes from `files` (by URL).
/// `Err` when a package has no files, or its files cannot be listed.
pub fn lock_entries(
    report: &CheckReport,
    dependencies: &Dependencies,
    files: &BTreeMap<String, PackageFiles>,
    sha256: Sha256,
) -> Result<Vec<LockEntry>, Diagnostic> {
    let own = package_authorities(report, dependencies);
    let mut entries = Vec::new();
    for (package, authority) in dependencies.packages.iter().zip(own) {
        let Some(found) = files.get(&package.url) else {
            return Err(Diagnostic::new(
                codes::PACKAGE_CACHE_REFUSED,
                format!(
                    "the cached package `{}` at `{}` is refused: its files were not read from \
                     the package cache",
                    package.url, package.version
                ),
                Span { start: 0, end: 0 },
            ));
        };
        let authority: Vec<String> = authority.into_iter().collect();
        entries.push(LockEntry::of(
            &package.url,
            &package.version,
            &package.edition,
            found,
            &authority,
            sha256,
        )?);
    }
    Ok(entries)
}

/// One approval that reaches a dependency package, for `oskac audit`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditApproval {
    /// The direct dependency whose subgraph holds the package.
    pub alias: String,
    /// Its `[approved]` array.
    pub approved: Vec<String>,
    /// Whether the array covers every kind of the package's authority.
    pub covers: bool,
}

/// One package of the graph, with its own authority and the approvals of
/// the direct dependencies it is reached through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEntry {
    pub url: String,
    pub version: String,
    /// The package's own authority, sorted.
    pub authority: Vec<String>,
    /// In alias order.
    pub approvals: Vec<AuditApproval>,
}

/// The audit of every package of `dependencies`, in package order: its own
/// authority (`own` is [`package_authorities`]) and each approval of a
/// direct dependency that reaches it, and whether that approval covers it.
pub fn audit_dependencies(
    manifest: &Manifest,
    dependencies: &Dependencies,
    own: &[BTreeSet<String>],
) -> Vec<AuditEntry> {
    let mut entries: Vec<AuditEntry> = dependencies
        .packages
        .iter()
        .zip(own)
        .map(|(p, authority)| AuditEntry {
            url: p.url.clone(),
            version: p.version.clone(),
            authority: authority.iter().cloned().collect(),
            approvals: Vec::new(),
        })
        .collect();
    let mut roots: Vec<&(String, usize)> = dependencies.root.iter().collect();
    roots.sort();
    for (alias, start) in roots {
        let approved: Vec<String> = manifest
            .approved
            .iter()
            .find(|a| &a.alias == alias)
            .map(|a| a.kinds.clone())
            .unwrap_or_default();
        for (package, _) in subgraph(dependencies, alias, *start) {
            let covers = own[package]
                .iter()
                .all(|kind| approved.iter().any(|a| covers(a, kind)));
            entries[package].approvals.push(AuditApproval {
                alias: alias.clone(),
                approved: approved.clone(),
                covers,
            });
        }
    }
    entries
}

/// The packages below each direct dependency whose own authority its
/// `[approved]` array does not cover: `E0430` for each, located at the
/// approval in `manifest_text`. `own` is [`package_authorities`].
pub fn check_approvals(
    manifest: &Manifest,
    manifest_text: &str,
    dependencies: &Dependencies,
    own: &[BTreeSet<String>],
) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for (alias, start) in &dependencies.root {
        let Some(approval) = manifest.approved.iter().find(|a| &a.alias == alias) else {
            continue;
        };
        for (package, path) in subgraph(dependencies, alias, *start) {
            let past: Vec<&String> = own[package]
                .iter()
                .filter(|kind| !approval.kinds.iter().any(|a| covers(a, kind)))
                .collect();
            if past.is_empty() {
                continue;
            }
            let p = &dependencies.packages[package];
            let kinds: Vec<String> = past.iter().map(|k| format!("`{k}`")).collect();
            let approved = if approval.kinds.is_empty() {
                "nothing".to_string()
            } else {
                approval
                    .kinds
                    .iter()
                    .map(|k| format!("`{k}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            found.push(
                Diagnostic::new(
                    codes::DEPENDENCY_AUTHORITY,
                    format!(
                        "`{}@{}` has authority {} that the approval of `{alias}` does not \
                         cover (reached through {}); `[approved]` lists {approved} for \
                         `{alias}`: review the package, then add the kinds to `{alias}` in \
                         `oska.toml`, or pin a version that does not need them",
                        p.url,
                        p.version,
                        kinds.join(", "),
                        path.join(" -> "),
                    ),
                    approval.span,
                )
                .locate(MANIFEST_PATH, manifest_text),
            );
        }
    }
    found
}

/// Every package reachable from the direct dependency `alias` (at index
/// `start`), itself first, each with the shortest path of aliases to it.
fn subgraph(dependencies: &Dependencies, alias: &str, start: usize) -> Vec<(usize, Vec<String>)> {
    let mut seen = BTreeSet::from([start]);
    let mut queue = VecDeque::from([(start, vec![alias.to_string()])]);
    let mut order = Vec::new();
    while let Some((package, path)) = queue.pop_front() {
        for (edge, next) in &dependencies.packages[package].aliases {
            if seen.insert(*next) {
                let mut longer = path.clone();
                longer.push(edge.clone());
                queue.push_back((*next, longer));
            }
        }
        order.push((package, path));
    }
    order
}
