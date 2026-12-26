// SPDX-License-Identifier: Apache-2.0
//! What the client has open, and the checks of it. A document is held as
//! the client sent it. Everything else is read from disk each time a check
//! runs, so the server never answers from a copy that went stale under a
//! `git checkout`: the package's files are read as `oskac check` reads
//! them (without following a symlink), with each open buffer in place of
//! its file.
//!
//! A check is of a whole package, as `oskac check` makes it, so the editor
//! and the command cannot disagree. A file that is in no package is checked
//! alone. The server reads files only under the workspace the client named
//! (and the package cache): a URI outside them is refused.

use super::position::{position_of, Encoding};
use super::uri;
use crate::json::quote;
use oska_check::position::PositionIndex;
use oska_check::{
    Attenuation, CheckOptions, CheckReport, FunctionAuthority, ModuleSource, Package,
};
use oska_syntax::{Diagnostic, Severity, Span, CODE_PAGES};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// One open document.
pub(crate) struct Document {
    pub(crate) uri: String,
    pub(crate) text: String,
}

#[derive(Default)]
pub(crate) struct Workspace {
    /// The folders the client opened. None means it named none, and the
    /// documents it opens are all it has.
    roots: Vec<PathBuf>,
    /// The open documents, by the path their URI names.
    pub(super) documents: BTreeMap<PathBuf, Document>,
    /// The URIs diagnostics were published for, so that a file that is
    /// clean now gets an empty list rather than keeping an old one.
    published: BTreeSet<String>,
    /// What the last check of each package found out, by the package's
    /// directory (a file in no package is its own key): the answers to
    /// definition, references and hover come from it.
    pub(super) snapshots: BTreeMap<String, Snapshot>,
    pub(crate) encoding: Encoding,
}

/// What a check of one package left behind for the navigation requests.
pub(super) struct Snapshot {
    /// The package's directory; `None` for a file in no package.
    pub(super) dir: Option<PathBuf>,
    pub(super) index: PositionIndex,
    pub(super) functions: Vec<FunctionAuthority>,
    pub(super) attenuations: Vec<Attenuation>,
    /// The text of each file as it was checked.
    pub(super) texts: BTreeMap<PathBuf, String>,
    /// Whether the last check of the package made an index. After a
    /// syntax error it did not, and this one is from before it: stale.
    pub(super) current: bool,
}

/// Why a document is not taken.
pub(crate) type Refusal = String;

impl Workspace {
    pub(crate) fn set_roots(&mut self, roots: Vec<PathBuf>) {
        self.roots = roots;
    }

    /// The path of `uri` when the server may read it: a `file:` URI inside
    /// the workspace.
    pub(crate) fn path_of(&self, uri_text: &str) -> Result<PathBuf, Refusal> {
        let path = uri::to_path(uri_text).map_err(|e| e.message().to_string())?;
        if path
            .components()
            .any(|c| c == std::path::Component::ParentDir)
        {
            return Err("a path with `..` is refused".to_string());
        }
        let cache = crate::dependencies::cache_dir();
        if self.roots.is_empty()
            || self.roots.iter().any(|root| path.starts_with(root))
            || path.starts_with(&cache)
        {
            Ok(path)
        } else {
            Err("the file is outside the workspace".to_string())
        }
    }

    pub(crate) fn open(&mut self, uri_text: &str, text: String) -> Result<(), Refusal> {
        let path = self.path_of(uri_text)?;
        self.documents.insert(
            path,
            Document {
                uri: uri_text.to_string(),
                text,
            },
        );
        Ok(())
    }

    pub(crate) fn change(&mut self, uri_text: &str, text: String) -> Result<(), Refusal> {
        let path = self.path_of(uri_text)?;
        match self.documents.get_mut(&path) {
            Some(document) => {
                document.text = text;
                Ok(())
            }
            None => Err("the document is not open".to_string()),
        }
    }

    /// Close a document. The notification that clears its diagnostics.
    pub(crate) fn close(&mut self, uri_text: &str) -> Vec<String> {
        let Ok(path) = self.path_of(uri_text) else {
            return Vec::new();
        };
        match self.documents.remove(&path) {
            Some(document) if self.published.remove(&document.uri) => {
                vec![publish(&document.uri, "[]")]
            }
            _ => Vec::new(),
        }
    }

    pub(crate) fn has_open(&self) -> bool {
        !self.documents.is_empty()
    }

    /// Check every package that has an open document, and give the
    /// `publishDiagnostics` notifications: one for each open document.
    pub(crate) fn diagnostics(&mut self) -> Vec<String> {
        // Open documents by the package that holds them.
        let mut groups: BTreeMap<Option<String>, Vec<PathBuf>> = BTreeMap::new();
        for path in self.documents.keys() {
            let dir = crate::package::package_containing(&path.to_string_lossy());
            groups.entry(dir).or_default().push(path.clone());
        }
        let mut found: BTreeMap<PathBuf, Vec<Diagnostic>> = BTreeMap::new();
        let mut related_base: BTreeMap<PathBuf, PathBuf> = BTreeMap::new();
        for (dir, paths) in &groups {
            match dir {
                Some(dir) => {
                    let Some((report, package)) = self.check_package(dir) else {
                        continue;
                    };
                    let texts = package
                        .modules
                        .iter()
                        .map(|m| (Path::new(dir).join(&m.path), m.source.clone()))
                        .collect();
                    self.remember(dir.clone(), Some(PathBuf::from(dir)), &report, texts);
                    for diagnostic in report.diagnostics {
                        let Some(location) = &diagnostic.location else {
                            continue;
                        };
                        let file = Path::new(dir).join(&location.path);
                        related_base.insert(file.clone(), PathBuf::from(dir));
                        found.entry(file).or_default().push(diagnostic);
                    }
                }
                None => {
                    for path in paths {
                        let Some(document) = self.documents.get(path) else {
                            continue;
                        };
                        let name = path.to_string_lossy().into_owned();
                        let report =
                            oska_check::check_file(&name, &document.text, CheckOptions::default());
                        related_base.insert(path.clone(), PathBuf::new());
                        let texts = BTreeMap::from([(path.clone(), document.text.clone())]);
                        self.remember(name.clone(), None, &report, texts);
                        found
                            .entry(path.clone())
                            .or_default()
                            .extend(report.diagnostics);
                    }
                }
            }
        }
        let mut out = Vec::new();
        let mut now = BTreeSet::new();
        for (path, document) in &self.documents {
            let list = found.remove(path).unwrap_or_default();
            let base = related_base.get(path).cloned().unwrap_or_default();
            let mut json: Vec<String> = list
                .iter()
                .map(|d| self.diagnostic_json(d, &document.text, &base))
                .collect();
            // The protocol ends a line at a lone carriage return and Oska
            // does not, so a position after one would mean two things.
            if let Some(at) = lone_carriage_return(&document.text) {
                json.push(format!(
                    "{{\"range\":{},\"severity\":1,\"source\":\"oskac\",\"message\":{}}}",
                    self.range(&document.text, Span { start: at, end: at + 1 }),
                    quote("a lone carriage return is not supported: Oska ends a line at a line feed, so positions after it would not match the editor's")
                ));
            }
            out.push(publish(&document.uri, &format!("[{}]", json.join(","))));
            now.insert(document.uri.clone());
        }
        // A document closed, or gone from the open set, was cleared by
        // `close`; what is left unpublished is only in `published`.
        self.published = now;
        out
    }

    /// The report of the package in `dir`, its files read from disk with
    /// each open buffer in place of its file. `None` when the directory
    /// cannot be read as a package (logged).
    fn check_package(&self, dir: &str) -> Option<(CheckReport, Package)> {
        let (package, refused) = self.load_package(dir)?;
        let report = crate::package::check(&package, &refused, CheckOptions::default());
        Some((report, package))
    }

    /// The packages that have an open document, by directory, each read
    /// from disk with the open buffers in place of their files.
    pub(super) fn open_packages(&self) -> Vec<(String, Package)> {
        let dirs: BTreeSet<String> = self
            .documents
            .keys()
            .filter_map(|path| crate::package::package_containing(&path.to_string_lossy()))
            .collect();
        dirs.into_iter()
            .filter_map(|dir| Some((dir.clone(), self.load_package(&dir)?.0)))
            .collect()
    }

    /// The package in `dir` with each open buffer in place of its file,
    /// and the symlinks the load refused.
    fn load_package(&self, dir: &str) -> Option<(Package, Vec<Diagnostic>)> {
        let (mut package, refused) = match crate::package::load(dir, "check") {
            crate::package::Loaded::Package {
                package, refused, ..
            } => (package, refused),
            crate::package::Loaded::Refused(diagnostics) => {
                for d in &diagnostics {
                    eprintln!("oskac lsp: {dir}: {}", d.message);
                }
                return None;
            }
            crate::package::Loaded::Unreadable(why) => {
                eprintln!("oskac lsp: {why}");
                return None;
            }
        };
        let source = Path::new(dir).join("src");
        for (path, document) in &self.documents {
            let held = package
                .modules
                .iter_mut()
                .find(|m| Path::new(dir).join(&m.path) == *path);
            match held {
                Some(module) => module.source.clone_from(&document.text),
                None => {
                    // A new file the client has open, not yet on disk.
                    let Ok(rest) = path.strip_prefix(&source) else {
                        continue;
                    };
                    let Some(stem) = rest
                        .to_string_lossy()
                        .strip_suffix(".osk")
                        .map(str::to_string)
                    else {
                        continue;
                    };
                    let module = stem.replace(['/', '\\'], ".");
                    package.modules.push(ModuleSource {
                        path: format!("src/{}", rest.to_string_lossy().replace('\\', "/")),
                        module,
                        source: document.text.clone(),
                    });
                }
            }
        }
        Some((package, refused))
    }

    /// Keep what `report` found out, for the navigation requests. A report
    /// with no index, because a file did not parse, leaves the last one in
    /// place and marks it stale.
    fn remember(
        &mut self,
        key: String,
        dir: Option<PathBuf>,
        report: &CheckReport,
        texts: BTreeMap<PathBuf, String>,
    ) {
        // A report checked from a recovered tree has an index for the
        // intact code only; until the language server answers from it
        // (spec #1222, #275), such a file counts as one that did not parse.
        match report.index.as_ref().filter(|_| !report.recovered) {
            Some(index) => {
                self.snapshots.insert(
                    key,
                    Snapshot {
                        dir,
                        index: index.clone(),
                        functions: report.functions.clone(),
                        attenuations: report.attenuations.clone(),
                        texts,
                        current: true,
                    },
                );
            }
            None => {
                if let Some(snapshot) = self.snapshots.get_mut(&key) {
                    snapshot.current = false;
                }
            }
        }
    }

    /// `diagnostic` as an LSP `Diagnostic` of the document with `text`.
    /// `base` is the package directory its related places are under.
    fn diagnostic_json(&self, d: &Diagnostic, text: &str, base: &Path) -> String {
        let severity = match d.severity {
            Severity::Error => 1,
            Severity::Note => 3,
        };
        let mut out = format!(
            "{{\"range\":{},\"severity\":{severity},\"code\":{},\"codeDescription\":{{\"href\":{}}},\"source\":\"oskac\",\"message\":{}",
            self.range(text, d.span),
            quote(d.code),
            quote(&format!("{CODE_PAGES}/{}", d.code)),
            quote(&d.message)
        );
        let related: Vec<String> = d
            .related
            .iter()
            .filter_map(|r| {
                let location = r.location.as_ref()?;
                let file = base.join(&location.path);
                let related_text = self
                    .documents
                    .get(&file)
                    .map(|doc| doc.text.clone())
                    .or_else(|| read_file(&file))?;
                Some(format!(
                    "{{\"location\":{{\"uri\":{},\"range\":{}}},\"message\":{}}}",
                    quote(&uri::from_path(&file)),
                    self.range(&related_text, r.span),
                    quote(&r.message)
                ))
            })
            .collect();
        if !related.is_empty() {
            out.push_str(&format!(",\"relatedInformation\":[{}]", related.join(",")));
        }
        out.push('}');
        out
    }

    /// The LSP `Range` of `span` in `text`.
    pub(crate) fn range(&self, text: &str, span: Span) -> String {
        let start = position_of(text, span.start, self.encoding);
        let end = position_of(text, span.end.max(span.start), self.encoding);
        format!(
            "{{\"start\":{{\"line\":{},\"character\":{}}},\"end\":{{\"line\":{},\"character\":{}}}}}",
            start.line, start.character, end.line, end.character
        )
    }
}

/// The byte offset of the first `\r` that no `\n` follows.
fn lone_carriage_return(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    bytes
        .iter()
        .enumerate()
        .find(|(at, b)| **b == b'\r' && bytes.get(at + 1) != Some(&b'\n'))
        .map(|(at, _)| at)
}

/// The `textDocument/publishDiagnostics` notification.
fn publish(uri_text: &str, diagnostics: &str) -> String {
    format!(
        "{{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{{\"uri\":{},\"diagnostics\":{diagnostics}}}}}",
        quote(uri_text)
    )
}

/// The text of a file on disk, or `None` when it cannot be read or is a
/// symlink: a package must not lead the server to text outside it, as
/// loading a package refuses a symlink too.
pub(super) fn read_file(path: &std::path::Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() {
        return None;
    }
    std::fs::read_to_string(path).ok()
}
