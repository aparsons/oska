// SPDX-License-Identifier: Apache-2.0
//! Go to definition, find references, hover and the symbol requests, for
//! the documents the client has open. The answers to the first three come
//! from the checker's position index (`oska_check::position`), kept by the
//! last check of the package: the server has no resolver of its own, so it
//! and `oskac check` cannot disagree about what a name means.
//!
//! The text the client sees may have moved on from the text the index was
//! made from (an edit the next check has not run on yet, or a syntax error
//! that stopped one). A position is moved between the two texts only when
//! the edit did not touch what is asked about ([`map_offset`]); an answer
//! built on text that has changed is marked stale.

use super::position::{offset_of, Position};
use super::symbols::{self, Symbol};
use super::uri;
use super::workspace::{Snapshot, Workspace};
use crate::json::quote;
use oska_check::position::{Entry, Kind, Place};
use oska_syntax::Span;
use std::path::{Path, PathBuf};

/// The start offset of each line of `text`, and its length.
fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(text.match_indices('\n').map(|(at, _)| at + 1));
    if starts.last() == Some(&text.len()) && starts.len() > 1 {
        starts.pop();
    }
    starts
}

/// For each line of `from`, the line of `to` it is the same as, when the
/// two texts agree on it: the lines the edits did not touch, found with
/// the longest common subsequence of lines. A very large change is not
/// mapped past its common start and end.
fn matching_lines(from: &[&str], to: &[&str]) -> Vec<Option<usize>> {
    let mut map = vec![None; from.len()];
    let prefix = from.iter().zip(to).take_while(|(a, b)| a == b).count();
    for (i, slot) in map.iter_mut().enumerate().take(prefix) {
        *slot = Some(i);
    }
    let max_suffix = from.len().min(to.len()) - prefix;
    let suffix = from
        .iter()
        .rev()
        .zip(to.iter().rev())
        .take(max_suffix)
        .take_while(|(a, b)| a == b)
        .count();
    for k in 0..suffix {
        map[from.len() - 1 - k] = Some(to.len() - 1 - k);
    }
    let a = &from[prefix..from.len() - suffix];
    let b = &to[prefix..to.len() - suffix];
    // The table of the middle, unless it is too large to be worth it.
    if a.is_empty() || b.is_empty() || a.len().saturating_mul(b.len()) > 4_000_000 {
        return map;
    }
    let width = b.len() + 1;
    let mut table = vec![0u32; (a.len() + 1) * width];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            table[i * width + j] = if a[i] == b[j] {
                table[(i + 1) * width + j + 1] + 1
            } else {
                table[(i + 1) * width + j].max(table[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            map[prefix + i] = Some(prefix + j);
            i += 1;
            j += 1;
        } else if table[(i + 1) * width + j] >= table[i * width + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    map
}

/// The offset in `to` that the offset `at` in `from` stands for, when the
/// line it is on is the same in both: an edit elsewhere moves the line,
/// and the offset with it, while an edit on the line itself leaves no
/// answer.
pub(super) fn map_offset(from: &str, to: &str, at: usize) -> Option<usize> {
    OffsetMap::new(from, to).map(at)
}

/// [`map_offset`] between two texts, with the work done once, for a request
/// that maps many offsets (semantic tokens).
pub(super) struct OffsetMap {
    same: bool,
    from_len: usize,
    from_starts: Vec<usize>,
    to_starts: Vec<usize>,
    matched: Vec<Option<usize>>,
}

impl OffsetMap {
    pub(super) fn new(from: &str, to: &str) -> OffsetMap {
        if from == to {
            return OffsetMap {
                same: true,
                from_len: 0,
                from_starts: Vec::new(),
                to_starts: Vec::new(),
                matched: Vec::new(),
            };
        }
        let from_lines: Vec<&str> = from.split_inclusive('\n').collect();
        let to_lines: Vec<&str> = to.split_inclusive('\n').collect();
        OffsetMap {
            same: false,
            from_len: from_lines.len(),
            from_starts: line_starts(from),
            to_starts: line_starts(to),
            matched: matching_lines(&from_lines, &to_lines),
        }
    }

    pub(super) fn map(&self, at: usize) -> Option<usize> {
        if self.same {
            return Some(at);
        }
        let line = self
            .from_starts
            .partition_point(|start| *start <= at)
            .checked_sub(1)?;
        // The end of a text without a final line break is on its last line.
        let line = line.min(self.from_len.saturating_sub(1));
        let matched = self.matched.get(line).copied()??;
        let column = at.checked_sub(*self.from_starts.get(line)?)?;
        Some(self.to_starts.get(matched)? + column)
    }
}

/// What the index says about the name under the client's cursor.
struct Hit<'a> {
    snapshot: &'a Snapshot,
    entry: &'a Entry,
    /// The answer rests on text that is not the text now.
    stale: bool,
}

impl Workspace {
    /// The key of the snapshot of the package that holds `path`.
    pub(super) fn key_of(&self, path: &Path) -> String {
        crate::package::package_containing(&path.to_string_lossy())
            .unwrap_or_else(|| path.to_string_lossy().into_owned())
    }

    /// Make sure a check of the package that holds `uri` has run, for a
    /// request that arrives before the first one: the notifications that
    /// check publishes.
    pub(crate) fn ensure_checked(&mut self, uri_text: &str) -> Vec<String> {
        let Ok(path) = self.path_of(uri_text) else {
            return Vec::new();
        };
        if self.documents.contains_key(&path) && !self.snapshots.contains_key(&self.key_of(&path)) {
            return self.diagnostics();
        }
        Vec::new()
    }

    fn hit(&self, uri_text: &str, position: Position) -> Option<Hit<'_>> {
        let path = self.path_of(uri_text).ok()?;
        let document = self.documents.get(&path)?;
        let snapshot = self.snapshots.get(&self.key_of(&path))?;
        let old = snapshot.texts.get(&path)?;
        let at = offset_of(&document.text, position, self.encoding);
        let old_at = map_offset(&document.text, old, at)?;
        let name = snapshot.index_name(&path)?;
        let entry = snapshot.index.at(&name, old_at)?;
        Some(Hit {
            snapshot,
            entry,
            stale: !snapshot.current || *old != document.text,
        })
    }

    /// The text of the file at `path` now, and when the index was made.
    fn texts_of(&self, snapshot: &Snapshot, path: &Path) -> Option<(String, String)> {
        let now = match self.documents.get(path) {
            Some(document) => document.text.clone(),
            None => super::workspace::read_file(path)?,
        };
        let then = snapshot
            .texts
            .get(path)
            .cloned()
            .unwrap_or_else(|| now.clone());
        Some((then, now))
    }

    /// The file of `place` and its LSP `Range`, in the text as it is now.
    fn placed(&self, snapshot: &Snapshot, place: Place) -> Option<(PathBuf, String)> {
        let name = snapshot.index.path(place.file)?;
        let path = snapshot.file_path(name)?;
        let (then, now) = self.texts_of(snapshot, &path)?;
        let span = Span {
            start: map_offset(&then, &now, place.span.start)?,
            end: map_offset(&then, &now, place.span.end)?,
        };
        let range = self.range(&now, span);
        Some((path, range))
    }

    /// The LSP `Location` of `place`.
    fn location(&self, snapshot: &Snapshot, place: Place) -> Option<String> {
        let (path, range) = self.placed(snapshot, place)?;
        Some(format!(
            "{{\"uri\":{},\"range\":{range}}}",
            quote(&uri::from_path(&path))
        ))
    }

    pub(crate) fn definition(&self, uri_text: &str, position: Position) -> String {
        let found = self.hit(uri_text, position).and_then(|hit| {
            let place = hit.entry.definition?;
            self.location(hit.snapshot, place)
        });
        found.map_or_else(|| "null".to_string(), |location| format!("[{location}]"))
    }

    pub(crate) fn references(
        &self,
        uri_text: &str,
        position: Position,
        include_declaration: bool,
    ) -> String {
        let locations: Vec<String> = self
            .hit(uri_text, position)
            .and_then(|hit| {
                let definition = hit.entry.definition?;
                let mut places = Vec::new();
                if include_declaration {
                    places.push(definition);
                }
                places.extend(
                    hit.snapshot
                        .index
                        .references(definition)
                        .into_iter()
                        .map(|e| Place {
                            file: e.file,
                            span: e.span,
                        }),
                );
                Some(
                    places
                        .into_iter()
                        .filter_map(|place| self.location(hit.snapshot, place))
                        .collect(),
                )
            })
            .unwrap_or_default();
        format!("[{}]", locations.join(","))
    }

    pub(crate) fn hover(&self, uri_text: &str, position: Position) -> String {
        let Some(hit) = self.hit(uri_text, position) else {
            return "null".to_string();
        };
        let entry = hit.entry;
        let mut sections: Vec<String> = Vec::new();
        let shown = match (&entry.ty, entry.kind) {
            (Some(ty), Kind::Function | Kind::Method | Kind::Const | Kind::Field) => ty.clone(),
            (Some(ty), Kind::Local | Kind::Param) => {
                format!("{}: {ty}", short(&entry.name))
            }
            (Some(ty), _) => ty.clone(),
            (None, kind) => format!("{} {}", kind_word(kind), short(&entry.name)),
        };
        sections.push(format!("```oska\n{shown}\n```"));
        if matches!(entry.kind, Kind::Function | Kind::Method) {
            // The entry module's `main` keeps its bare name in the program;
            // the report names it with its module.
            let bare = format!("pkg.main.{}", entry.name);
            let named = hit
                .snapshot
                .functions
                .iter()
                .find(|f| f.name == entry.name || f.name == bare);
            if let Some(function) = named {
                sections.push(format!("```\n{}\n```", function.to_human()));
            }
        }
        if let Some(initializer) = entry.initializer {
            let file = hit.snapshot.index.path(entry.file).unwrap_or_default();
            let narrowed = hit.snapshot.attenuations.iter().find(|a| {
                a.span == initializer && a.location.as_ref().is_some_and(|l| l.path == file)
            });
            if let Some(attenuation) = narrowed {
                let root = attenuation
                    .root_text()
                    .map_or(String::new(), |r| format!(" {r:?}"));
                sections.push(format!(
                    "Narrowed from `{}` to `{}` by `{}{root}`",
                    attenuation.source, attenuation.result, attenuation.method
                ));
            }
        }
        if hit.stale {
            sections.push("_Out of date: the file changed since the last check._".to_string());
        }
        let range = self
            .placed(
                hit.snapshot,
                Place {
                    file: entry.file,
                    span: entry.span,
                },
            )
            .map_or_else(|| "null".to_string(), |(_, range)| range);
        format!(
            "{{\"contents\":{{\"kind\":\"markdown\",\"value\":{}}},\"range\":{range}}}",
            quote(&sections.join("\n\n"))
        )
    }

    /// The outline of the open document at `uri`.
    pub(crate) fn document_symbols(&self, uri_text: &str) -> String {
        let Some(document) = self
            .path_of(uri_text)
            .ok()
            .and_then(|path| self.documents.get(&path))
        else {
            return "null".to_string();
        };
        let list: Vec<String> = symbols::of_text(&document.text)
            .iter()
            .map(|s| self.document_symbol(&document.text, s))
            .collect();
        format!("[{}]", list.join(","))
    }

    fn document_symbol(&self, text: &str, symbol: &Symbol) -> String {
        let children: Vec<String> = symbol
            .children
            .iter()
            .map(|c| self.document_symbol(text, c))
            .collect();
        format!(
            "{{\"name\":{},\"kind\":{},\"range\":{},\"selectionRange\":{},\"children\":[{}]}}",
            quote(&symbol.name),
            symbol.kind as u8,
            self.range(text, symbol.span),
            self.range(text, symbol.name_span),
            children.join(",")
        )
    }

    /// The symbols of the packages the client has open that match `query`,
    /// found by name in any case.
    pub(crate) fn workspace_symbols(&self, query: &str) -> String {
        const LIMIT: usize = 200;
        let query = query.to_lowercase();
        let mut found: Vec<String> = Vec::new();
        for (dir, package) in self.open_packages() {
            for module in &package.modules {
                let path = Path::new(&dir).join(&module.path);
                let mut flat = Vec::new();
                for symbol in symbols::of_text(&module.source) {
                    flatten(&symbol, None, &mut flat);
                }
                for (symbol, container) in flat {
                    if !symbol.name.to_lowercase().contains(&query) {
                        continue;
                    }
                    let container = container.map_or(String::new(), |c| {
                        format!(",\"containerName\":{}", quote(&c))
                    });
                    found.push(format!(
                        "{{\"name\":{},\"kind\":{},\"location\":{{\"uri\":{},\"range\":{}}}{container}}}",
                        quote(&symbol.name),
                        symbol.kind as u8,
                        quote(&uri::from_path(&path)),
                        self.range(&module.source, symbol.span)
                    ));
                    if found.len() >= LIMIT {
                        return format!("[{}]", found.join(","));
                    }
                }
            }
        }
        format!("[{}]", found.join(","))
    }
}

/// `symbol` and what is inside it, each with the name of what holds it.
fn flatten(symbol: &Symbol, container: Option<&str>, out: &mut Vec<(Symbol, Option<String>)>) {
    out.push((symbol.clone(), container.map(str::to_string)));
    for child in &symbol.children {
        flatten(child, Some(&symbol.name), out);
    }
}

/// What the author wrote of an item's name: the last segment of its key.
fn short(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

fn kind_word(kind: Kind) -> &'static str {
    match kind {
        Kind::Local => "let",
        Kind::Param => "param",
        Kind::Function => "fn",
        Kind::Method => "fn",
        Kind::Const => "const",
        Kind::Type => "type",
        Kind::Trait => "trait",
        Kind::TypeParam => "generic",
        Kind::Variant => "variant",
        Kind::Field => "field",
    }
}

impl Snapshot {
    /// The name the index gives the file at `path`.
    pub(super) fn index_name(&self, path: &Path) -> Option<String> {
        match &self.dir {
            Some(dir) => {
                let rest = path.strip_prefix(dir).ok()?;
                let parts: Vec<String> = rest
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect();
                Some(parts.join("/"))
            }
            None => Some(path.to_string_lossy().into_owned()),
        }
    }

    /// The file the index calls `name`: a file of the package, or of a
    /// dependency in the package cache.
    pub(super) fn file_path(&self, name: &str) -> Option<PathBuf> {
        if oska_check::is_dependency_path(name) {
            let (url, rest) = name.split_once('@')?;
            let (version, file) = rest.split_once('/')?;
            let cache = oska_check::PackageCache::new(crate::dependencies::cache_dir());
            let mut path = cache.package_dir(url, version).join("files");
            path.extend(file.split('/'));
            return Some(path);
        }
        match &self.dir {
            Some(dir) => {
                let mut path = dir.clone();
                path.extend(name.split('/'));
                Some(path)
            }
            None => Some(PathBuf::from(name)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::map_offset;

    #[test]
    fn offsets_before_and_after_an_edit_move_and_those_inside_do_not() {
        let old = "fn main() {}\nfn f() {}\n";
        let new = "fn main() {}\nfn extra() {}\nfn f() {}\n";
        let at = |s: &str, p: &str| s.find(p).unwrap_or(0);
        // Before the edit: the same. After it: shifted by its length.
        assert_eq!(map_offset(new, old, at(new, "main")), Some(at(old, "main")));
        assert_eq!(
            map_offset(new, old, at(new, "f() {}\n")),
            Some(at(old, "f() {}\n"))
        );
        // Inside the inserted text: no answer.
        assert_eq!(map_offset(new, old, at(new, "extra") + 1), None);
        // The same text maps to itself.
        assert_eq!(map_offset(old, old, 5), Some(5));
    }
}
