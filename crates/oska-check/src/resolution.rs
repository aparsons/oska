// SPDX-License-Identifier: Apache-2.0
//! Dependency resolution by minimal version selection (ADR 0010, ADR
//! 0042). Pure: no file I/O and no `oska-sys`. The manifests of the
//! packages come from a [`PackageManifests`], which `oskac` backs with the
//! package cache and a test backs with values in memory.
//!
//! - One copy of a package path. A major version 2 or higher ends its URL
//!   with `/v<major>`, so a new major version is a new path and two majors
//!   are two packages.
//! - The version of a package is the highest of the minimum versions that
//!   anything requires: the root manifest, and the manifest of every
//!   package version reachable from it. Nothing newer is ever chosen, so
//!   the same inputs give the same graph, whatever order they are read in.
//! - The packages come out sorted bytewise by URL, and each package's
//!   dependencies by URL then alias.
//!
//! The errors:
//!
//! - `E0419`: a cycle between packages. The message lists the cycle.
//! - `E0420`: a required version that is not in the cache. The message
//!   names the package, the version, who requires it and where it should
//!   be.
//! - `E0421`: a cached package whose own manifest names another version
//!   than the directory it is in, which means the cache is wrong.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use oska_syntax::{Diagnostic, Span};

use crate::{codes, compare_semver, Manifest};

/// Where the resolver gets a package's manifest from.
pub trait PackageManifests {
    /// The manifest of the package `url` at exactly `version`. `Ok(None)`
    /// when that version is not in the cache; `Err` when the package is
    /// there but refused (the cache's own error, passed on unchanged).
    fn manifest(&self, url: &str, version: &str) -> Result<Option<Manifest>, Diagnostic>;

    /// Where the package `url` at `version` should be, for the message of
    /// a package that is not there.
    fn location(&self, url: &str, version: &str) -> String;
}

/// One dependency edge of the resolved graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedDependency {
    /// The name the requirer calls it.
    pub alias: String,
    /// The package's URL.
    pub url: String,
    /// The version selected for that URL, which may be higher than the
    /// minimum the requirer asked for.
    pub version: String,
}

/// A package in the resolved graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPackage {
    pub url: String,
    pub version: String,
    /// Its manifest's `edition` (ADR 0052), or the current edition.
    pub edition: String,
    /// Its dependencies at their selected versions, sorted by URL, then
    /// alias.
    pub dependencies: Vec<ResolvedDependency>,
}

/// The resolved dependency graph of a root package.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Resolution {
    /// The root's dependencies at their selected versions, sorted by URL,
    /// then alias.
    pub root: Vec<ResolvedDependency>,
    /// Every package reachable from the root, one per URL, sorted bytewise
    /// by URL. The root is not listed.
    pub packages: Vec<ResolvedPackage>,
}

impl Resolution {
    /// The package at `url`, when it is in the graph.
    pub fn package(&self, url: &str) -> Option<&ResolvedPackage> {
        self.packages
            .binary_search_by(|p| p.url.as_str().cmp(url))
            .ok()
            .map(|i| &self.packages[i])
    }
}

/// Order versions by semver precedence, then bytewise, so two versions that
/// differ only in build metadata still order the same way every run.
fn order(a: &str, b: &str) -> Ordering {
    compare_semver(a, b).then_with(|| a.cmp(b))
}

/// The packages reached, by (url, version), each with its requirements as
/// (alias, url, minimum version).
type Nodes = BTreeMap<(String, String), Vec<(String, String, String)>>;

/// A requirement: a URL and the minimum version, and who asked.
struct Requirement<'a> {
    url: &'a str,
    version: &'a str,
}

/// Resolve the dependencies of `root` by minimal version selection.
pub fn resolve(root: &Manifest, source: &dyn PackageManifests) -> Result<Resolution, Diagnostic> {
    // Every (url, version) reachable, with its manifest's requirements.
    let mut nodes: Nodes = BTreeMap::new();
    let mut editions: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut pending: BTreeSet<(String, String)> = BTreeSet::new();
    let mut selected: BTreeMap<String, String> = BTreeMap::new();
    let mut requirer: BTreeMap<(String, String), String> = BTreeMap::new();

    let note = |selected: &mut BTreeMap<String, String>,
                pending: &mut BTreeSet<(String, String)>,
                requirer: &mut BTreeMap<(String, String), String>,
                nodes: &Nodes,
                want: Requirement,
                by: &str| {
        let key = (want.url.to_string(), want.version.to_string());
        requirer
            .entry(key.clone())
            .or_insert_with(|| by.to_string());
        match selected.get(want.url) {
            Some(have) if order(have, want.version) != Ordering::Less => {}
            _ => {
                selected.insert(want.url.to_string(), want.version.to_string());
            }
        }
        if !nodes.contains_key(&key) {
            pending.insert(key);
        }
    };

    for dep in &root.dependencies {
        note(
            &mut selected,
            &mut pending,
            &mut requirer,
            &nodes,
            Requirement {
                url: &dep.url,
                version: &dep.version,
            },
            &format!("the package `{}` (its `oska.toml`)", root.name),
        );
    }

    while let Some((url, version)) = pending.pop_first() {
        let Some(manifest) = source.manifest(&url, &version)? else {
            return Err(unsatisfied(
                &url,
                &version,
                &requirer[&(url.clone(), version.clone())],
                &source.location(&url, &version),
            ));
        };
        if manifest.version != version {
            return Err(wrong_version(
                &url,
                &version,
                &manifest.version,
                &source.location(&url, &version),
            ));
        }
        let by = format!("`{url}` at `{version}`");
        let mut edges = Vec::new();
        for dep in &manifest.dependencies {
            edges.push((dep.alias.clone(), dep.url.clone(), dep.version.clone()));
            note(
                &mut selected,
                &mut pending,
                &mut requirer,
                &nodes,
                Requirement {
                    url: &dep.url,
                    version: &dep.version,
                },
                &by,
            );
        }
        editions.insert((url.clone(), version.clone()), manifest.edition.clone());
        nodes.insert((url, version), edges);
    }

    refuse_cycle(&nodes)?;

    let edges_of = |edges: &[(String, String, String)]| -> Vec<ResolvedDependency> {
        let mut out: Vec<ResolvedDependency> = edges
            .iter()
            .map(|(alias, url, _)| ResolvedDependency {
                alias: alias.clone(),
                url: url.clone(),
                version: selected[url].clone(),
            })
            .collect();
        out.sort_by(|a, b| a.url.cmp(&b.url).then_with(|| a.alias.cmp(&b.alias)));
        out
    };
    let root_edges: Vec<(String, String, String)> = root
        .dependencies
        .iter()
        .map(|d| (d.alias.clone(), d.url.clone(), d.version.clone()))
        .collect();
    let packages = selected
        .iter()
        .map(|(url, version)| ResolvedPackage {
            url: url.clone(),
            version: version.clone(),
            edition: editions[&(url.clone(), version.clone())].clone(),
            dependencies: edges_of(&nodes[&(url.clone(), version.clone())]),
        })
        .collect();
    Ok(Resolution {
        root: edges_of(&root_edges),
        packages,
    })
}

/// `E0419` for the first cycle of the URL graph, searched in URL order.
fn refuse_cycle(nodes: &Nodes) -> Result<(), Diagnostic> {
    let mut graph: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for ((url, _), edges) in nodes {
        let out = graph.entry(url).or_default();
        out.extend(edges.iter().map(|(_, to, _)| to.as_str()));
    }
    let mut done: BTreeSet<&str> = BTreeSet::new();
    for &start in graph.keys() {
        let mut path: Vec<&str> = Vec::new();
        if let Some(cycle) = walk(start, &graph, &mut path, &mut done) {
            return Err(cycle_error(&cycle));
        }
    }
    Ok(())
}

fn walk<'a>(
    url: &'a str,
    graph: &BTreeMap<&'a str, BTreeSet<&'a str>>,
    path: &mut Vec<&'a str>,
    done: &mut BTreeSet<&'a str>,
) -> Option<Vec<&'a str>> {
    if let Some(at) = path.iter().position(|p| *p == url) {
        let mut cycle = path[at..].to_vec();
        cycle.push(url);
        return Some(cycle);
    }
    if done.contains(url) {
        return None;
    }
    path.push(url);
    for &next in graph.get(url).into_iter().flatten() {
        if let Some(cycle) = walk(next, graph, path, done) {
            return Some(cycle);
        }
    }
    path.pop();
    done.insert(url);
    None
}

fn at_start(code: &'static str, message: String) -> Diagnostic {
    Diagnostic::new(code, message, Span { start: 0, end: 0 })
}

fn cycle_error(cycle: &[&str]) -> Diagnostic {
    at_start(
        codes::DEPENDENCY_CYCLE,
        format!(
            "packages depend on each other in a cycle: {}; a package cannot depend on itself \
             through other packages, so remove one of these dependencies, or move what they \
             share into a package that neither of them depends on back",
            cycle
                .iter()
                .map(|url| format!("`{url}`"))
                .collect::<Vec<_>>()
                .join(" -> ")
        ),
    )
}

fn unsatisfied(url: &str, version: &str, by: &str, location: &str) -> Diagnostic {
    at_start(
        codes::DEPENDENCY_UNSATISFIED,
        format!(
            "{by} requires package `{url}` at version `{version}` or newer, and the package \
             cache has no version that satisfies it: it should be at `{location}`; fill the \
             cache with `{url}` at `{version}` or newer, or lower the minimum version in \
             `oska.toml` to one the cache has"
        ),
    )
    .locate(location, "")
}

fn wrong_version(url: &str, version: &str, found: &str, location: &str) -> Diagnostic {
    at_start(
        codes::DEPENDENCY_WRONG_VERSION,
        format!(
            "the cached package `{url}` at `{location}` is for version `{version}`, but its \
             `oska.toml` says version `{found}`; refill the cache with the package as it is at \
             its `{version}` tag"
        ),
    )
    .locate(location, "")
}
