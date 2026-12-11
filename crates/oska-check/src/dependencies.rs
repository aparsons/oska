// SPDX-License-Identifier: Apache-2.0
//! The dependencies of a package, read and ready to check (ADR 0010, ADR
//! 0042, #930). Pure: `oskac` resolves the graph (`resolution.rs`) and
//! reads the package cache, and [`Dependencies::build`] turns the result
//! into modules of the one program that is checked.
//!
//! Every package of the graph is one set of modules in the program. A
//! module of a dependency has a **program path**: the package's namespace,
//! then the module's own path, as in `json.parse` for `src/parse.osk` of
//! the dependency the root calls `json`. The namespace of a dependency
//! the root names is its alias; any other is the alias its first requirer
//! gives it, made different from every other namespace and from the first
//! segment of every module of the root. So no two modules of the program
//! have one path, whatever the packages call their own modules.
//!
//! A dependency's file is named in every report by its package, its
//! version and its path in the package, as in
//! `github.com/acme/json@1.2.0/src/parse.osk` ([`is_dependency_path`]).
//! A dependency's tests are not part of the program, and its `pub` items
//! are the only ones another package can name (`link.rs`).

use std::collections::{BTreeMap, BTreeSet};

use oska_syntax::{Diagnostic, Span};

use crate::package::{ModuleSource, ENTRY_MODULE};
use crate::{codes, PackageFiles, Resolution, ResolvedDependency};

/// One package of the resolved graph, as modules of the program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyPackage {
    /// The package's URL.
    pub url: String,
    /// The version selected for it.
    pub version: String,
    /// Its edition (ADR 0052).
    pub edition: String,
    /// The first segment of every module's program path.
    pub namespace: String,
    /// Every `.osk` file under its `src/`, in path order. Its modules'
    /// paths are program paths, and its files are named by package and
    /// path ([`is_dependency_path`]).
    pub modules: Vec<ModuleSource>,
    /// The packages it depends on, by the alias it calls each: an index
    /// into [`Dependencies::packages`].
    pub aliases: Vec<(String, usize)>,
}

/// The packages the root package depends on, directly and through other
/// packages.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Dependencies {
    /// The root's dependencies by alias: an index into
    /// [`Dependencies::packages`].
    pub root: Vec<(String, usize)>,
    /// Every package of the graph, sorted by URL.
    pub packages: Vec<DependencyPackage>,
}

impl Dependencies {
    /// Whether the root has no dependencies.
    pub fn is_empty(&self) -> bool {
        self.packages.is_empty()
    }

    /// Every module of every dependency, in package order.
    pub fn modules(&self) -> impl Iterator<Item = &ModuleSource> {
        self.packages.iter().flat_map(|p| &p.modules)
    }

    /// The dependency, as `<url>@<version>`, that the function `name` of
    /// the authority report is in: the report names a function by `pkg.`,
    /// its module's program path and its name, and a method of a type or
    /// trait by that one (`<pkg.json.Box as pkg.json.Area>.area`).
    pub fn package_of_function(&self, name: &str) -> Option<String> {
        let key = name.strip_prefix('<').unwrap_or(name);
        let rest = key.strip_prefix(crate::link::PKG)?.strip_prefix('.')?;
        self.packages
            .iter()
            .find(|p| {
                rest.strip_prefix(p.namespace.as_str())
                    .is_some_and(|after| after.starts_with('.'))
            })
            .map(|p| format!("{}@{}", p.url, p.version))
    }

    /// The dependencies of `resolution`, whose files are `files` by URL
    /// (every package of the resolution must be there). `root_modules`
    /// are the module paths of the root package, which no namespace may
    /// start.
    pub fn build(
        root_modules: &[&str],
        resolution: &Resolution,
        files: &BTreeMap<String, PackageFiles>,
    ) -> Result<Dependencies, Diagnostic> {
        let index_of = |url: &str| resolution.packages.iter().position(|p| p.url == url);
        let spaces = namespaces(root_modules, resolution);
        let mut packages = Vec::new();
        for (package, namespace) in resolution.packages.iter().zip(spaces) {
            let source = files.get(&package.url).ok_or_else(|| {
                refused(
                    &package.url,
                    &package.version,
                    "its files were not read from the package cache",
                )
            })?;
            packages.push(DependencyPackage {
                url: package.url.clone(),
                version: package.version.clone(),
                edition: package.edition.clone(),
                modules: modules_of(&package.url, &package.version, &namespace, source)?,
                namespace,
                aliases: aliases(&package.dependencies, index_of),
            });
        }
        Ok(Dependencies {
            root: aliases(&resolution.root, index_of),
            packages,
        })
    }
}

fn aliases(
    edges: &[ResolvedDependency],
    index_of: impl Fn(&str) -> Option<usize>,
) -> Vec<(String, usize)> {
    edges
        .iter()
        .filter_map(|e| Some((e.alias.clone(), index_of(&e.url)?)))
        .collect()
}

/// The namespace of each package of `resolution`, in its order: a name the
/// root gives it, else a name a package that needs it gives it, made
/// different from every namespace chosen before and from every first
/// segment of a module of the root.
fn namespaces(root_modules: &[&str], resolution: &Resolution) -> Vec<String> {
    let mut taken: BTreeSet<String> = root_modules
        .iter()
        .map(|m| m.split('.').next().unwrap_or(m).to_string())
        .collect();
    taken.extend([
        crate::link::PKG.to_string(),
        "std".to_string(),
        ENTRY_MODULE.to_string(),
    ]);
    let mut chosen: BTreeMap<&str, String> = BTreeMap::new();
    // The names the root gave come first, so a package it names is
    // always called by that name.
    let requirers = std::iter::once(&resolution.root[..])
        .chain(resolution.packages.iter().map(|p| &p.dependencies[..]));
    for edges in requirers {
        for edge in edges {
            if chosen.contains_key(edge.url.as_str()) {
                continue;
            }
            let mut name = edge.alias.clone();
            let mut n = 1;
            while taken.contains(&name) {
                n += 1;
                name = format!("{}_{n}", edge.alias);
            }
            taken.insert(name.clone());
            chosen.insert(&edge.url, name);
        }
    }
    resolution
        .packages
        .iter()
        .map(|p| {
            chosen
                .get(p.url.as_str())
                .cloned()
                .unwrap_or_else(|| p.url.clone())
        })
        .collect()
}

/// The modules of the package `url` at `version`: each `.osk` file under
/// `src/`, as a module of the program.
fn modules_of(
    url: &str,
    version: &str,
    namespace: &str,
    package: &PackageFiles,
) -> Result<Vec<ModuleSource>, Diagnostic> {
    let mut modules = Vec::new();
    for file in &package.files {
        let Some(stem) = file
            .path
            .strip_prefix("src/")
            .and_then(|rest| rest.strip_suffix(".osk"))
        else {
            continue;
        };
        let source = String::from_utf8(file.contents.clone())
            .map_err(|_| refused(url, version, &format!("`{}` is not UTF-8", file.path)))?;
        modules.push(ModuleSource {
            module: format!("{namespace}.{}", stem.replace('/', ".")),
            path: format!("{url}@{version}/{}", file.path),
            source,
        });
    }
    Ok(modules)
}

fn refused(url: &str, version: &str, why: &str) -> Diagnostic {
    Diagnostic::new(
        codes::PACKAGE_CACHE_REFUSED,
        format!("the cached package `{url}` at `{version}` is refused: {why}"),
        Span { start: 0, end: 0 },
    )
}

/// Whether `path`, the file of a report entry, is a file of a dependency:
/// `<url>@<version>/<path in the package>`. A URL starts with a host, so
/// its first segment has a `.`; the root package's paths start with `src`
/// or are `oska.toml`, and have none.
pub fn is_dependency_path(path: &str) -> bool {
    path.split_once('/')
        .is_some_and(|(first, _)| first.contains('.'))
}
