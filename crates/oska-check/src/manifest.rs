// SPDX-License-Identifier: Apache-2.0
//! `oska.toml`: the package manifest, read by our own parser for a strict
//! subset of TOML (ADR 0010).
//!
//! The interface is [`parse_manifest`]: the manifest's path and text in,
//! a [`Manifest`] or every diagnostic out. Each diagnostic names the
//! manifest's path, line and column. Nothing here reads the file system,
//! and nothing knows about modules, so milestone 5 can extend the table
//! of accepted keys and tables without touching the rest.
//!
//! The subset: `[table]` headers, `key = value` pairs with bare keys,
//! basic (`"..."`) and literal (`'...'`) single-line strings, arrays of
//! strings (which may span lines), `true` and `false` in `[crypto]` only, `#` comments, and `[[embed]]` as the
//! one array-of-tables form (below). Anything else in TOML is `E0401`,
//! naming the feature. Milestone 1 accepts only
//! `[package]`, with a required `name` and `version`, and an optional
//! `oska`: the oldest `oskac` the package works with. It is manifest and
//! tooling, never language (ADR 0014): it changes which `oskac` may check
//! a package, not what a checked program means. It is a minimum, never an
//! exact pin, so a newer `oskac` always accepts it.
//!
//! - `E0400`: malformed text.
//! - `E0401`: valid TOML outside the subset.
//! - `E0402`: an unknown key or table, with a "did you mean" fix.
//! - `E0408`: a dependency alias that is not snake_case, is `pkg` or
//!   `std`, or is the name of a module of the package.
//! - `E0409`: a dependency that is not `"<url>@<minimum version>"`: a bad
//!   URL or version, or a `/vN` suffix that does not match the version.
//! - `E0415`: a dependency with no `[approved]` entry, an `[approved]`
//!   entry with no dependency, or an approved kind that is not one.
//! - `E0404`: a missing `[package]`, `name` or `version`.
//! - `E0405`: a value of the wrong type, a name that is not snake_case,
//!   or a version that is not semver.
//! - `E0406`: a repeated key or table.
//! - `E0407`: `oska` names a newer toolchain than the running `oskac`.
//! - `E0439`: `edition` is not a four-digit year, or not an edition this
//!   `oskac` knows (ADR 0052).
//!
//! `[dependencies]` and `[approved]` are ADR 0042's: a dependency is one
//! string, `alias = "url@version"`, and its approval is one array of
//! capability kinds under the same alias. `E0403`, which refused the
//! table, is retired.
//!
//! `[[embed]]` is the one array of tables this parser accepts (ADR 0060,
//! ticket #1172): each entry is a `path` and an optional `name`, naming
//! an embedded asset. Any other `[[...]]` is still `E0401`. `oskac build`
//! merges these with its `--embed` flags into one validated list; naming
//! an asset, applying `--embed-compress`, `--embed-encrypt` and
//! `--embed-obscure` to it, and reading it at run time, are later
//! tickets.

use std::cmp::Ordering;

use oska_syntax::{Applicability, Diagnostic, Edit, LineIndex, Span};

use crate::{codes, suggest};

/// The editions this `oskac` knows, oldest first (ADR 0052). An edition
/// versions the prelude: a change that can alter what existing code
/// means ships in a new edition.
pub const EDITIONS: [&str; 1] = ["2026"];

/// The current edition: what a manifest without `edition` means.
pub const CURRENT_EDITION: &str = EDITIONS[EDITIONS.len() - 1];

/// One entry of `[dependencies]`: `alias = "url@version"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    /// The alias: snake_case, the first segment of `use alias.x`.
    pub alias: String,
    /// The package URL: a host and a path, no scheme, no `@`.
    pub url: String,
    /// The minimum version: bare semver.
    pub version: String,
    /// The alias as written in `oska.toml`.
    pub span: Span,
}

/// One entry of `[approved]`: `alias = [kinds]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    /// The dependency's alias.
    pub alias: String,
    /// The capability kinds approved, as written: `[]` is a pure package.
    pub kinds: Vec<String>,
    /// The alias as written in `oska.toml`.
    pub span: Span,
}

/// One entry of `[[embed]]`: `path`, and an optional `name` (ticket
/// #1172). `oskac build` merges these with the `--embed` flags into one
/// validated list of embedded assets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbedEntry {
    /// The file to embed, as written: relative to the package directory.
    pub path: String,
    /// The asset's name, as written. Absent, it defaults to `path`'s file
    /// name, decided where the manifest's and the flags' assets are
    /// merged, not here.
    pub name: Option<String>,
    /// Where this `[[embed]]` entry was written.
    pub span: Span,
}

/// A valid manifest: the `[package]` table, the dependencies and what is
/// approved for each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    /// The package's name: snake_case.
    pub name: String,
    /// The package's version: semver, as written.
    pub version: String,
    /// The oldest `oskac` the package works with: semver, as written.
    pub oska: Option<String>,
    /// The edition: the year as written, or [`CURRENT_EDITION`] when the
    /// manifest has no `edition`.
    pub edition: String,
    /// `[dependencies]`, in the order written. Each has an approval.
    pub dependencies: Vec<Dependency>,
    /// `[approved]`, in the order written. Each has a dependency.
    pub approved: Vec<Approval>,
    /// `[[embed]]`, in the order written.
    pub embeds: Vec<EmbedEntry>,
    /// `[crypto]`: the algorithm policy (ADR 0061).
    pub crypto: CryptoSettings,
}

/// `[crypto]` (ADR 0061): which algorithm policy `oskac check` holds the
/// program to, and whether TLS offers the post-quantum hybrid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CryptoSettings {
    /// `policy`: `default`, `cnsa-2.0` or `compat`.
    pub profile: crate::crypto_policy::Profile,
    /// `tls_hybrid`: whether `TlsConfig.default()` offers X25519MLKEM768.
    /// `true` unless the manifest says `false`.
    pub tls_hybrid: bool,
    /// `fips`: FIPS mode, which refuses X25519 used alone (ticket #1374).
    /// `false` unless the manifest says `true` or `oskac check --fips`.
    pub fips: bool,
}

impl Default for CryptoSettings {
    fn default() -> CryptoSettings {
        CryptoSettings {
            profile: crate::crypto_policy::Profile::Default,
            tls_hybrid: true,
            fips: false,
        }
    }
}

/// Parse `text`, the manifest at `path`. A manifest with any error gives
/// every error found, in the order they are found, followed by what is
/// missing.
pub fn parse_manifest(path: &str, text: &str) -> Result<Manifest, Vec<Diagnostic>> {
    parse_manifest_for(path, text, env!("CARGO_PKG_VERSION"))
}

/// [`parse_manifest`] as the `oskac` of version `running` (semver): a
/// package whose `oska` is newer than `running` is refused with `E0407`,
/// and with nothing else, because the rest of its manifest, and its
/// sources, may be written for the newer toolchain.
pub fn parse_manifest_for(
    path: &str,
    text: &str,
    running: &str,
) -> Result<Manifest, Vec<Diagnostic>> {
    let malformed = text_errors(text);
    if !malformed.is_empty() {
        let lines = LineIndex::new(text);
        return Err(malformed
            .into_iter()
            .map(|mut d| {
                d.location = Some(Box::new(lines.location(path, d.span.start)));
                d
            })
            .collect());
    }
    let mut parser = Parser {
        path,
        text,
        pos: 0,
        errors: Vec::new(),
        table: Table::None,
        package: None,
        name: None,
        version: None,
        oska: None,
        edition: None,
        running,
        too_old: None,
        keys_seen: Vec::new(),
        dependencies: Vec::new(),
        approved: Vec::new(),
        dep_table: None,
        approved_table: None,
        crypto_table: None,
        crypto: CryptoSettings::default(),
        crypto_keys: Vec::new(),
        dep_keys: Vec::new(),
        approved_keys: Vec::new(),
        embeds: Vec::new(),
        current_embed: None,
    };
    parser.run();
    parser.finish()
}

/// The manifest at `path` as text: `bytes` decoded as UTF-8, or an
/// `E0400` at the first byte that is not.
pub fn decode_manifest(path: &str, bytes: &[u8]) -> Result<String, Diagnostic> {
    match std::str::from_utf8(bytes) {
        Ok(text) => Ok(text.to_string()),
        Err(err) => {
            let valid = err.valid_up_to();
            let before = String::from_utf8_lossy(&bytes[..valid]);
            Err(Diagnostic::new(
                codes::MANIFEST_SYNTAX,
                "`oska.toml` is not UTF-8 text; save it as UTF-8",
                Span {
                    start: valid,
                    end: valid + err.error_len().unwrap_or(1),
                },
            )
            .locate(path, &before))
        }
    }
}

/// What is wrong with `text` as a whole, before it is read line by line:
/// a byte-order mark, which TOML allows and Oska does not, so that a
/// manifest is the same bytes however it was saved; and a carriage return
/// that is not followed by a line feed, which would otherwise end a line
/// that no reader of the file sees end.
fn text_errors(text: &str) -> Vec<Diagnostic> {
    if text.starts_with(BOM) {
        let span = Span {
            start: 0,
            end: BOM.len_utf8(),
        };
        return vec![Diagnostic::new(
            codes::MANIFEST_SYNTAX,
            "`oska.toml` starts with a byte-order mark; save it as UTF-8 without one",
            span,
        )
        .with_fix("remove the byte-order mark", vec![Edit::delete(span)])];
    }
    text.match_indices('\r')
        .filter(|(at, _)| !text[at + 1..].starts_with('\n'))
        .map(|(at, _)| {
            Diagnostic::new(
                codes::MANIFEST_SYNTAX,
                "a carriage return must be followed by a line feed: lines end with `\\n` or `\\r\\n`",
                Span {
                    start: at,
                    end: at + 1,
                },
            )
        })
        .collect()
}

/// The byte-order mark.
const BOM: char = '\u{feff}';

/// Whether `name` is a snake_case name: lowercase letters and digits in
/// words joined by single underscores, starting with a letter.
pub(crate) fn is_snake_case(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && name.split('_').all(|w| {
            !w.is_empty()
                && w.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
}

/// Whether `version` is a semantic version: `MAJOR.MINOR.PATCH`, with an
/// optional `-prerelease` and `+build`.
fn is_semver(version: &str) -> bool {
    let (rest, build) = match version.split_once('+') {
        Some((rest, build)) => (rest, Some(build)),
        None => (version, None),
    };
    let (core, pre) = match rest.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (rest, None),
    };
    let numeric = |s: &str| {
        !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()) && (s == "0" || !s.starts_with('0'))
    };
    let identifier =
        |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let core_ok = {
        let parts: Vec<&str> = core.split('.').collect();
        parts.len() == 3 && parts.iter().all(|p| numeric(p))
    };
    let pre_ok = pre.is_none_or(|p| {
        p.split('.')
            .all(|id| identifier(id) && (!id.chars().all(|c| c.is_ascii_digit()) || numeric(id)))
    });
    let build_ok = build.is_none_or(|b| b.split('.').all(identifier));
    core_ok && pre_ok && build_ok
}

/// Compare two semantic versions by precedence (semver 2.0.0, section 11):
/// the core numerically, then a pre-release below its release, its
/// identifiers one by one (numbers below words, and a shorter list below a
/// longer one that starts with it). Build metadata is ignored. Both must
/// be semver; the installers and `oskac self` compare the same way.
pub fn compare_semver(a: &str, b: &str) -> Ordering {
    let (core_a, pre_a) = split_precedence(a);
    let (core_b, pre_b) = split_precedence(b);
    let numbers =
        |core: &str| -> Vec<u128> { core.split('.').map(|n| n.parse().unwrap_or(0)).collect() };
    numbers(core_a)
        .cmp(&numbers(core_b))
        .then_with(|| match (pre_a, pre_b) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(a), Some(b)) => compare_pre_release(a, b),
        })
}

/// A version without its build metadata, as its core and its pre-release.
fn split_precedence(version: &str) -> (&str, Option<&str>) {
    let version = version.split('+').next().unwrap_or(version);
    match version.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (version, None),
    }
}

fn compare_pre_release(a: &str, b: &str) -> Ordering {
    let mut b_ids = b.split('.');
    for id in a.split('.') {
        let Some(other) = b_ids.next() else {
            return Ordering::Greater;
        };
        let order = match (id.parse::<u128>(), other.parse::<u128>()) {
            (Ok(x), Ok(y)) => x.cmp(&y),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => id.cmp(other),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    if b_ids.next().is_some() {
        Ordering::Less
    } else {
        Ordering::Equal
    }
}

/// The table the parser is in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Table {
    /// Before any header.
    None,
    /// `[package]`.
    Package,
    /// `[dependencies]`.
    Dependencies,
    /// `[crypto]`.
    Crypto,
    /// `[approved]`.
    Approved,
    /// The current entry of `[[embed]]`.
    Embed,
    /// A table already reported: its keys are skipped.
    Skipped,
}

/// The `[[embed]]` entry being read: its header's span, and the `path`
/// and `name` seen so far, each with where it was written.
struct EmbedBuilder {
    header: Span,
    path: Option<(String, Span)>,
    name: Option<(String, Span)>,
    /// Every key seen in this entry, so a repeated one is `E0406`.
    seen: Vec<(String, Span)>,
}

/// A parsed value.
enum Value {
    Str(String),
    /// `true` or `false`, which only `[crypto]` takes.
    Bool(bool),
    /// The strings of an array, each with where it was written.
    Strings(Vec<(String, Span)>),
}

/// A key of `[dependencies]` or `[approved]` and the entry it starts: the
/// key and the whole entry as written.
struct EntryKey {
    alias: String,
    key: Span,
    entry: Span,
}

struct Parser<'a> {
    path: &'a str,
    text: &'a str,
    pos: usize,
    errors: Vec<Diagnostic>,
    table: Table,
    /// Where `[package]` was written.
    package: Option<Span>,
    name: Option<String>,
    version: Option<String>,
    oska: Option<String>,
    edition: Option<String>,
    /// The version of the `oskac` reading the manifest.
    running: &'a str,
    /// The `E0407`, when `oska` is newer than `running`.
    too_old: Option<Diagnostic>,
    /// The keys of `[package]` seen so far, and where each was written.
    keys_seen: Vec<(String, Span)>,
    dependencies: Vec<Dependency>,
    approved: Vec<Approval>,
    /// Where `[dependencies]` and `[approved]` were written.
    dep_table: Option<Span>,
    approved_table: Option<Span>,
    /// Where `[crypto]` was written, its settings, and the keys seen.
    crypto_table: Option<Span>,
    crypto: CryptoSettings,
    crypto_keys: Vec<(String, Span)>,
    /// Every key of each table, valid or not, so that a bad entry is not
    /// also reported unpaired.
    dep_keys: Vec<EntryKey>,
    approved_keys: Vec<EntryKey>,
    /// `[[embed]]` entries, finished (ticket #1172).
    embeds: Vec<EmbedEntry>,
    /// The `[[embed]]` entry being read, if any.
    current_embed: Option<EmbedBuilder>,
}

impl Parser<'_> {
    fn error(&mut self, code: &'static str, message: impl Into<String>, span: Span) {
        self.errors.push(Diagnostic::new(code, message, span));
    }

    /// Record `diagnostic`; [`Parser::finish`] locates every one at once.
    fn push(&mut self, diagnostic: Diagnostic) {
        self.errors.push(diagnostic);
    }

    fn rest(&self) -> &str {
        &self.text[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) {
        if let Some(c) = self.peek() {
            self.pos += c.len_utf8();
        }
    }

    fn skip_blanks(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.bump();
        }
    }

    /// Skip a comment, if one starts here, up to the line's end.
    fn skip_comment(&mut self) {
        if self.peek() == Some('#') {
            while !matches!(self.peek(), None | Some('\n')) {
                self.bump();
            }
        }
    }

    fn at_line_end(&self) -> bool {
        matches!(self.peek(), None | Some('\n' | '\r' | '#'))
    }

    /// Move to the start of the next line.
    fn skip_line(&mut self) {
        while let Some(c) = self.peek() {
            self.bump();
            if c == '\n' {
                break;
            }
        }
    }

    /// The span of the rest of the line, without a comment or trailing
    /// blanks, from `start`.
    fn line_span_from(&self, start: usize) -> Span {
        let line = self.text[start..].split('\n').next().unwrap_or("");
        let line = line.split('#').next().unwrap_or(line).trim_end();
        Span {
            start,
            end: start + line.len(),
        }
    }

    fn run(&mut self) {
        loop {
            self.skip_blanks();
            match self.peek() {
                None => break,
                Some('\n' | '\r') => self.bump(),
                Some('#') => self.skip_comment(),
                Some('[') => self.header(),
                Some(_) => self.pair(),
            }
        }
    }

    // ---- Headers ------------------------------------------------------

    fn header(&mut self) {
        // Any table header ends the `[[embed]]` entry being read, if any.
        self.finish_embed_entry();
        let start = self.pos;
        if self.rest().starts_with("[[") {
            self.array_table_header(start);
            return;
        }
        self.bump();
        let name_start = self.pos;
        let line_end = self.text[name_start..]
            .find('\n')
            .map_or(self.text.len(), |at| name_start + at);
        let Some(close) = self.text[name_start..line_end].find(']') else {
            let span = self.line_span_from(start);
            self.error(
                codes::MANIFEST_SYNTAX,
                "a table header is missing its closing `]`",
                span,
            );
            self.table = Table::Skipped;
            self.skip_line();
            return;
        };
        let inner = &self.text[name_start..name_start + close];
        let lead = inner.len() - inner.trim_start().len();
        let name = inner.trim();
        let span = Span {
            start: name_start + lead,
            end: name_start + lead + name.len(),
        };
        self.pos = name_start + close + 1;
        self.table = Table::Skipped;
        if name.contains('.') {
            self.error(
                codes::MANIFEST_UNSUPPORTED,
                "`oska.toml` does not support dotted keys, such as `a.b` in a table header",
                span,
            );
        } else if name.starts_with(['"', '\'']) {
            self.error(
                codes::MANIFEST_UNSUPPORTED,
                "`oska.toml` does not support quoted keys",
                span,
            );
        } else if name.is_empty() || !name.chars().all(is_bare_key_char) {
            self.error(
                codes::MANIFEST_SYNTAX,
                "a table header needs a name made of letters, digits, `_` and `-`",
                span,
            );
        } else {
            self.table_named(name, span);
        }
        self.skip_blanks();
        if !self.at_line_end() {
            let extra = self.token_span();
            self.error(
                codes::MANIFEST_SYNTAX,
                "unexpected text after a table header",
                extra,
            );
        }
        self.skip_line();
    }

    /// `[[...]]`: only `[[embed]]` is supported (ticket #1172); any other
    /// name is `E0401`, as every array of tables was before.
    fn array_table_header(&mut self, start: usize) {
        self.pos += 2;
        let name_start = self.pos;
        let line_end = self.text[name_start..]
            .find('\n')
            .map_or(self.text.len(), |at| name_start + at);
        let Some(close) = self.text[name_start..line_end].find("]]") else {
            let span = self.line_span_from(start);
            self.error(
                codes::MANIFEST_SYNTAX,
                "an array-of-tables header is missing its closing `]]`",
                span,
            );
            self.table = Table::Skipped;
            self.skip_line();
            return;
        };
        let inner = &self.text[name_start..name_start + close];
        let lead = inner.len() - inner.trim_start().len();
        let name = inner.trim();
        let span = Span {
            start: name_start + lead,
            end: name_start + lead + name.len(),
        };
        self.pos = name_start + close + 2;
        if name == "embed" {
            self.table = Table::Embed;
            self.current_embed = Some(EmbedBuilder {
                header: span,
                path: None,
                name: None,
                seen: Vec::new(),
            });
        } else {
            self.error(
                codes::MANIFEST_UNSUPPORTED,
                "`oska.toml` does not support arrays of tables (`[[...]]`) other than `[[embed]]`",
                self.line_span_from(start),
            );
            self.table = Table::Skipped;
        }
        self.skip_blanks();
        if !self.at_line_end() {
            let extra = self.token_span();
            self.error(
                codes::MANIFEST_SYNTAX,
                "unexpected text after a table header",
                extra,
            );
        }
        self.skip_line();
    }

    /// Finish the `[[embed]]` entry being read, if any: `path` is
    /// required (`E0404`); `name` is kept as written.
    fn finish_embed_entry(&mut self) {
        let Some(builder) = self.current_embed.take() else {
            return;
        };
        match builder.path {
            Some((path, _)) => self.embeds.push(EmbedEntry {
                path,
                name: builder.name.map(|(name, _)| name),
                span: builder.header,
            }),
            None => self.error(
                codes::MANIFEST_MISSING,
                "`[[embed]]` needs a `path`",
                builder.header,
            ),
        }
    }

    fn table_named(&mut self, name: &str, span: Span) {
        match (name, self.package) {
            ("package", Some(first)) => self.push(
                Diagnostic::new(
                    codes::MANIFEST_DUPLICATE,
                    "`[package]` is written twice",
                    span,
                )
                .with_related("first written here", first),
            ),
            ("package", None) => {
                self.package = Some(span);
                self.table = Table::Package;
            }
            ("dependencies", _) if self.dep_table.is_some() => {
                let first = self.dep_table.unwrap_or(span);
                self.push(
                    Diagnostic::new(
                        codes::MANIFEST_DUPLICATE,
                        "`[dependencies]` is written twice",
                        span,
                    )
                    .with_related("first written here", first),
                );
            }
            ("dependencies", _) => {
                self.dep_table = Some(span);
                self.table = Table::Dependencies;
            }
            ("approved", _) if self.approved_table.is_some() => {
                let first = self.approved_table.unwrap_or(span);
                self.push(
                    Diagnostic::new(
                        codes::MANIFEST_DUPLICATE,
                        "`[approved]` is written twice",
                        span,
                    )
                    .with_related("first written here", first),
                );
            }
            ("approved", _) => {
                self.approved_table = Some(span);
                self.table = Table::Approved;
            }
            ("crypto", _) if self.crypto_table.is_some() => {
                let first = self.crypto_table.unwrap_or(span);
                self.push(
                    Diagnostic::new(
                        codes::MANIFEST_DUPLICATE,
                        "`[crypto]` is written twice",
                        span,
                    )
                    .with_related("first written here", first),
                );
            }
            ("crypto", _) => {
                self.crypto_table = Some(span);
                self.table = Table::Crypto;
            }
            _ => {
                let d = suggest::unknown(
                    codes::MANIFEST_UNKNOWN,
                    format!(
                        "unknown table `{name}`; `oska.toml` has `[package]`, `[dependencies]`, `[approved]` and `[crypto]`"
                    ),
                    name,
                    span,
                    &["package", "dependencies", "approved", "crypto"],
                );
                self.push(d);
            }
        }
    }

    /// The span of the text up to the next blank, comma or bracket.
    fn token_span(&self) -> Span {
        let rest = self.rest();
        let len = rest
            .find(|c: char| c.is_whitespace() || matches!(c, ',' | ']' | '#'))
            .unwrap_or(rest.len());
        Span {
            start: self.pos,
            end: self.pos + len.max(rest.chars().next().map_or(0, char::len_utf8)),
        }
    }

    // ---- Pairs --------------------------------------------------------

    fn pair(&mut self) {
        let key_start = self.pos;
        if self.rest().starts_with(['"', '\'']) {
            let span = self.token_span_quoted();
            self.error(
                codes::MANIFEST_UNSUPPORTED,
                "`oska.toml` does not support quoted keys",
                span,
            );
            self.skip_line();
            return;
        }
        while self.peek().is_some_and(is_bare_key_char) {
            self.bump();
        }
        let key_span = Span {
            start: key_start,
            end: self.pos,
        };
        if key_span.start == key_span.end {
            let span = self.token_span();
            self.error(
                codes::MANIFEST_SYNTAX,
                "expected a key or a `[table]` header",
                span,
            );
            self.skip_line();
            return;
        }
        if self.peek() == Some('.') {
            while self.peek().is_some_and(|c| is_bare_key_char(c) || c == '.') {
                self.bump();
            }
            let span = Span {
                start: key_start,
                end: self.pos,
            };
            self.error(
                codes::MANIFEST_UNSUPPORTED,
                "`oska.toml` does not support dotted keys",
                span,
            );
            // The key was written, so it is not also reported missing.
            let key = &self.text[key_span.start..key_span.end];
            if self.table == Table::Package && ["name", "version"].contains(&key) {
                self.keys_seen.push((key.to_string(), key_span));
            }
            self.skip_line();
            return;
        }
        self.skip_blanks();
        if self.peek() != Some('=') {
            self.error(codes::MANIFEST_SYNTAX, "expected `=` after a key", key_span);
            self.skip_line();
            return;
        }
        self.bump();
        self.skip_blanks();
        let value_start = self.pos;
        let Some(value) = self.value(false) else {
            // The key was written, so it is not also reported missing.
            let key = &self.text[key_span.start..key_span.end];
            if self.table == Table::Package && ["name", "version"].contains(&key) {
                self.keys_seen.push((key.to_string(), key_span));
            }
            // An entry whose value was refused still has its key.
            let entry = EntryKey {
                alias: key.to_string(),
                key: key_span,
                entry: key_span,
            };
            match self.table {
                Table::Dependencies => self.dep_keys.push(entry),
                Table::Approved => self.approved_keys.push(entry),
                _ => {}
            }
            self.skip_line();
            return;
        };
        let value_span = Span {
            start: value_start,
            end: self.pos,
        };
        self.skip_blanks();
        if !self.at_line_end() {
            let extra = self.token_span();
            self.error(
                codes::MANIFEST_SYNTAX,
                "unexpected text after a value",
                extra,
            );
        }
        self.skip_line();
        let key = self.text[key_span.start..key_span.end].to_string();
        self.assign(&key, key_span, value, value_span);
    }

    /// The span of a quoted token, quotes included, or the rest of the
    /// line when it is not closed.
    fn token_span_quoted(&self) -> Span {
        let quote = self.rest().chars().next().unwrap_or('"');
        let body = &self.rest()[1..];
        let line_end = body.find('\n').unwrap_or(body.len());
        let len = body[..line_end]
            .find(quote)
            .map_or_else(|| self.line_span_from(self.pos).end - self.pos, |at| at + 2);
        Span {
            start: self.pos,
            end: self.pos + len,
        }
    }

    fn assign(&mut self, key: &str, key_span: Span, value: Value, value_span: Span) {
        match self.table {
            Table::Skipped => {}
            Table::Dependencies => self.dependency(key, key_span, value, value_span),
            Table::Approved => self.approval(key, key_span, value, value_span),
            Table::Crypto => self.crypto_key(key, key_span, value, value_span),
            Table::None => self.error(
                codes::MANIFEST_UNKNOWN,
                format!("`{key}` is outside any table; keys go under `[package]`, `[dependencies]`, `[approved]` or `[crypto]`"),
                key_span,
            ),
            Table::Package => {
                if !["name", "version", "oska", "edition"].contains(&key) {
                    let d = suggest::unknown(
                        codes::MANIFEST_UNKNOWN,
                        format!(
                            "unknown key `{key}` in `[package]`; the keys are `name`, `version`, `oska` and `edition`"
                        ),
                        key,
                        key_span,
                        &["name", "version", "oska", "edition"],
                    );
                    self.push(d);
                    return;
                }
                if let Some(&(_, first)) = self.keys_seen.iter().find(|(k, _)| k == key) {
                    self.push(
                        Diagnostic::new(
                            codes::MANIFEST_DUPLICATE,
                            format!("`{key}` is written twice in `[package]`"),
                            key_span,
                        )
                        .with_related("first written here", first),
                    );
                    return;
                }
                self.keys_seen.push((key.to_string(), key_span));
                let Value::Str(text) = value else {
                    self.error(
                        codes::MANIFEST_VALUE,
                        format!("`{key}` must be a string, not an array"),
                        value_span,
                    );
                    return;
                };
                if key == "name" {
                    if is_snake_case(&text) {
                        self.name = Some(text);
                    } else {
                        self.error(
                            codes::MANIFEST_VALUE,
                            format!(
                                "`name` must be snake_case, such as `my_package`, not `{text}`"
                            ),
                            value_span,
                        );
                    }
                } else if key == "edition" {
                    if EDITIONS.contains(&text.as_str()) {
                        self.edition = Some(text);
                    } else {
                        self.error(
                            codes::MANIFEST_EDITION,
                            format!(
                                "`edition` must be one of {}, not `{text}`; an edition is a four-digit year, \
                                 and this `oskac` knows only those (leave `edition` out for the current one, `{CURRENT_EDITION}`)",
                                EDITIONS.map(|e| format!("`{e}`")).join(", ")
                            ),
                            value_span,
                        );
                    }
                } else if !is_semver(&text) {
                    self.error(
                        codes::MANIFEST_VALUE,
                        format!("`{key}` must be a semver version, such as `0.1.0`, not `{text}`"),
                        value_span,
                    );
                } else if key == "version" {
                    self.version = Some(text);
                } else {
                    if compare_semver(self.running, &text) == Ordering::Less {
                        self.too_old = Some(Diagnostic::new(
                            codes::MANIFEST_TOOLCHAIN,
                            format!(
                                "this package needs `oskac` {text} or newer, and this is `oskac` {}; \
                                 install a newer `oskac` with `curl -fsSL https://oskalang.dev/install.sh | sh` \
                                 (on Windows, see https://oskalang.dev)",
                                self.running
                            ),
                            value_span,
                        ));
                    }
                    self.oska = Some(text);
                }
            }
            Table::Embed => self.embed_field(key, key_span, value, value_span),
        }
    }

    /// A key of the `[[embed]]` entry being read: `path` or `name`, both
    /// strings (ticket #1172). Nothing is read here when `table_named`
    /// found no `[[embed]]` header at all (`current_embed` is `None`):
    /// that case is a table already reported elsewhere (`Table::Skipped`)
    /// and `assign` is never called for it.
    fn embed_field(&mut self, key: &str, key_span: Span, value: Value, value_span: Span) {
        if !["path", "name"].contains(&key) {
            let d = suggest::unknown(
                codes::MANIFEST_UNKNOWN,
                format!("unknown key `{key}` in `[[embed]]`; the keys are `path` and `name`"),
                key,
                key_span,
                &["path", "name"],
            );
            self.push(d);
            return;
        }
        if let Some(&(_, first)) = self
            .current_embed
            .as_ref()
            .and_then(|b| b.seen.iter().find(|(k, _)| k == key))
        {
            self.push(
                Diagnostic::new(
                    codes::MANIFEST_DUPLICATE,
                    format!("`{key}` is written twice in this `[[embed]]` entry"),
                    key_span,
                )
                .with_related("first written here", first),
            );
            return;
        }
        let Value::Str(text) = value else {
            self.error(
                codes::MANIFEST_VALUE,
                format!("`{key}` must be a string, not an array"),
                value_span,
            );
            return;
        };
        let Some(builder) = self.current_embed.as_mut() else {
            return;
        };
        builder.seen.push((key.to_string(), key_span));
        if key == "path" {
            builder.path = Some((text, value_span));
        } else {
            builder.name = Some((text, value_span));
        }
    }

    // ---- Dependencies and approvals -----------------------------------

    /// An entry of `[dependencies]`: `alias = "url@version"`.
    fn dependency(&mut self, alias: &str, key: Span, value: Value, value_span: Span) {
        let entry = Span {
            start: key.start,
            end: value_span.end,
        };
        if let Some(first) = self.dep_keys.iter().find(|k| k.alias == alias) {
            let first = first.key;
            self.push(
                Diagnostic::new(
                    codes::MANIFEST_DUPLICATE,
                    format!("`{alias}` is written twice in `[dependencies]`"),
                    key,
                )
                .with_related("first written here", first),
            );
            return;
        }
        self.dep_keys.push(EntryKey {
            alias: alias.to_string(),
            key,
            entry,
        });
        let valid = self.alias_problem(alias, key);
        let Value::Str(text) = value else {
            self.error(
                codes::MANIFEST_VALUE,
                format!("`{alias}` must be a string, `\"<url>@<minimum version>\"`, not an array"),
                value_span,
            );
            return;
        };
        match dependency_problem(&text) {
            Some(problem) => {
                // An edit inside the string is only exact when the string
                // is written without escapes.
                let plain = self.text[value_span.start..value_span.end]
                    .strip_prefix(['"', '\''])
                    .and_then(|t| t.strip_suffix(['"', '\'']))
                    == Some(text.as_str());
                let inside = |at: usize| value_span.start + 1 + at;
                let mut d = Diagnostic::new(
                    codes::MANIFEST_DEPENDENCY,
                    format!("`{alias}`: {}", problem.message),
                    value_span,
                );
                if let (true, Some((range, replacement, note))) = (plain, problem.fix) {
                    d = d.with_fix(
                        note,
                        vec![Edit {
                            span: Span {
                                start: inside(range.0),
                                end: inside(range.1),
                            },
                            replacement,
                        }],
                    );
                }
                self.push(d);
            }
            None if valid => {
                if let Some((url, version)) = text.split_once('@') {
                    self.dependencies.push(Dependency {
                        alias: alias.to_string(),
                        url: url.to_string(),
                        version: version.to_string(),
                        span: key,
                    });
                }
            }
            None => {}
        }
    }

    /// Report `alias` when it is not a usable alias. Whether it is the
    /// name of a module of the package is [`check_alias_clashes`]'s.
    fn alias_problem(&mut self, alias: &str, key: Span) -> bool {
        if matches!(alias, "pkg" | "std") {
            self.error(
                codes::MANIFEST_ALIAS,
                format!("`{alias}` is not a usable alias: `pkg` and `std` name the package and the standard library in `use`; pick another name"),
                key,
            );
            return false;
        }
        if is_snake_case(alias) {
            return true;
        }
        let snake = alias.to_ascii_lowercase().replace('-', "_");
        let mut d = Diagnostic::new(
            codes::MANIFEST_ALIAS,
            format!("the alias `{alias}` must be snake_case, such as `my_package`"),
            key,
        );
        if is_snake_case(&snake) {
            d = d
                .with_fix(
                    format!("rename the alias to `{snake}`"),
                    vec![Edit {
                        span: key,
                        replacement: snake,
                    }],
                )
                .applicable(Applicability::Maybe);
        }
        self.push(d);
        false
    }

    /// An entry of `[approved]`: `alias = [kinds]`.
    fn approval(&mut self, alias: &str, key: Span, value: Value, value_span: Span) {
        let entry = Span {
            start: key.start,
            end: value_span.end,
        };
        if let Some(first) = self.approved_keys.iter().find(|k| k.alias == alias) {
            let first = first.key;
            self.push(
                Diagnostic::new(
                    codes::MANIFEST_DUPLICATE,
                    format!("`{alias}` is written twice in `[approved]`"),
                    key,
                )
                .with_related("first written here", first),
            );
            return;
        }
        self.approved_keys.push(EntryKey {
            alias: alias.to_string(),
            key,
            entry,
        });
        let Value::Strings(items) = value else {
            self.error(
                codes::MANIFEST_VALUE,
                format!(
                    "`{alias}` must be an array of capability kinds, such as `[\"Fs\"]`, or `[]` for a package with no authority"
                ),
                value_span,
            );
            return;
        };
        let mut kinds = Vec::new();
        for (kind, span) in items {
            if is_capability_kind(&kind) {
                kinds.push(kind);
                continue;
            }
            let mut d = Diagnostic::new(
                codes::MANIFEST_APPROVAL,
                format!("`{kind}` is not a capability kind; write one such as `Fs`, `Net`, `Stdout`, `cap fn` or `generic T`"),
                span,
            );
            let plain = self.text[span.start..span.end].len() == kind.len() + 2;
            if plain && is_capability_kind(kind.trim()) {
                d = d.with_fix(
                    format!("write `{}`", kind.trim()),
                    vec![Edit {
                        span: Span {
                            start: span.start + 1,
                            end: span.end - 1,
                        },
                        replacement: kind.trim().to_string(),
                    }],
                );
            }
            self.push(d);
        }
        self.approved.push(Approval {
            alias: alias.to_string(),
            kinds,
            span: key,
        });
    }

    /// Every dependency needs an approval and every approval a dependency
    /// (ADR 0042). A key that already had an error is not reported again.
    fn unpaired(&mut self) {
        let mut found = Vec::new();
        for dep in &self.dep_keys {
            if self.approved_keys.iter().any(|a| a.alias == dep.alias) {
                continue;
            }
            // Written where `[approved]` is, or at the end of the file.
            let (at, text) = match self.approved_table {
                Some(table) => {
                    let line_end = self.text[table.end..]
                        .find('\n')
                        .map_or(self.text.len(), |n| table.end + n + 1);
                    let lead = if line_end > 0 && !self.text[..line_end].ends_with('\n') {
                        "\n"
                    } else {
                        ""
                    };
                    (line_end, format!("{lead}{} = []\n", dep.alias))
                }
                None => {
                    let lead = if self.text.is_empty() || self.text.ends_with('\n') {
                        "\n"
                    } else {
                        "\n\n"
                    };
                    (
                        self.text.len(),
                        format!("{lead}[approved]\n{} = []\n", dep.alias),
                    )
                }
            };
            found.push(
                Diagnostic::new(
                    codes::MANIFEST_APPROVAL,
                    format!(
                        "the dependency `{0}` has no entry in `[approved]`; approve the authority it may use, such as `{0} = [\"Net\"]`, or `{0} = []` for a package with none",
                        dep.alias
                    ),
                    dep.key,
                )
                .with_fix(
                    format!("approve `{}` for no authority (`[]`); widen it if the package needs more", dep.alias),
                    vec![Edit::insert(at, text)],
                )
                .applicable(Applicability::Maybe),
            );
        }
        for approved in &self.approved_keys {
            if self.dep_keys.iter().any(|d| d.alias == approved.alias) {
                continue;
            }
            let start = self.text[..approved.entry.start]
                .rfind('\n')
                .map_or(0, |n| n + 1);
            let end = self.text[approved.entry.end..]
                .find('\n')
                .map_or(self.text.len(), |n| approved.entry.end + n + 1);
            found.push(
                Diagnostic::new(
                    codes::MANIFEST_APPROVAL,
                    format!(
                        "`[approved]` has `{}`, which is not in `[dependencies]`; add the dependency or remove the approval",
                        approved.alias
                    ),
                    approved.key,
                )
                .with_fix(
                    format!("remove the approval of `{}`", approved.alias),
                    vec![Edit::delete(Span { start, end })],
                )
                .applicable(Applicability::Maybe),
            );
        }
        self.errors.extend(found);
    }

    // ---- Values -------------------------------------------------------

    /// Parse a value at the cursor. `None` after reporting why not. In
    /// `in_array`, only a string is a value.
    fn value(&mut self, in_array: bool) -> Option<Value> {
        let start = self.pos;
        match self.peek() {
            None | Some('\n' | '\r' | '#') => {
                self.error(
                    codes::MANIFEST_SYNTAX,
                    "expected a value after `=`",
                    Span { start, end: start },
                );
                None
            }
            Some(quote @ ('"' | '\'')) => self.string(quote).map(Value::Str),
            Some('t' | 'f')
                if !in_array && self.table == Table::Crypto && self.bool_ahead().is_some() =>
            {
                let (value, len) = self.bool_ahead()?;
                self.pos += len;
                Some(Value::Bool(value))
            }
            Some('[') if in_array => {
                self.error(
                    codes::MANIFEST_UNSUPPORTED,
                    "`oska.toml` does not support nested arrays",
                    Span {
                        start,
                        end: start + 1,
                    },
                );
                None
            }
            Some('[') => self.array(),
            Some('{') => {
                self.error(
                    codes::MANIFEST_UNSUPPORTED,
                    "`oska.toml` does not support inline tables",
                    Span {
                        start,
                        end: start + 1,
                    },
                );
                None
            }
            Some(_) => {
                let span = self.token_span();
                let token = &self.text[span.start..span.end];
                let (code, message) = match classify(token) {
                    Some(feature) => (
                        codes::MANIFEST_UNSUPPORTED,
                        format!("`oska.toml` does not support {feature}: values are strings or arrays of strings"),
                    ),
                    None => (
                        codes::MANIFEST_SYNTAX,
                        format!("expected a quoted string, found `{token}`"),
                    ),
                };
                self.error(code, message, span);
                None
            }
        }
    }

    /// `true` or `false` at the cursor, as a whole word, and its length.
    fn bool_ahead(&self) -> Option<(bool, usize)> {
        let rest = self.rest();
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, ',' | ']' | '#'))
            .unwrap_or(rest.len());
        match &rest[..end] {
            "true" => Some((true, 4)),
            "false" => Some((false, 5)),
            _ => None,
        }
    }

    /// A key of `[crypto]`: `policy` is a profile name, `tls_hybrid` a
    /// boolean (ADR 0061).
    fn crypto_key(&mut self, key: &str, key_span: Span, value: Value, value_span: Span) {
        const KEYS: &[&str] = &["policy", "tls_hybrid", "fips"];
        if !KEYS.contains(&key) {
            let d = suggest::unknown(
                codes::MANIFEST_UNKNOWN,
                format!(
                    "unknown key `{key}` in `[crypto]`; the keys are `policy`, `tls_hybrid` and `fips`"
                ),
                key,
                key_span,
                KEYS,
            );
            self.push(d);
            return;
        }
        if let Some(&(_, first)) = self.crypto_keys.iter().find(|(k, _)| k == key) {
            self.push(
                Diagnostic::new(
                    codes::MANIFEST_DUPLICATE,
                    format!("`{key}` is written twice in `[crypto]`"),
                    key_span,
                )
                .with_related("first written here", first),
            );
            return;
        }
        self.crypto_keys.push((key.to_string(), key_span));
        match (key, value) {
            ("policy", Value::Str(text)) => match crate::crypto_policy::Profile::named(&text) {
                Some(profile) => self.crypto.profile = profile,
                None => self.error(
                    codes::MANIFEST_VALUE,
                    format!("`policy` must be `default`, `cnsa-2.0` or `compat`, not `{text}`"),
                    value_span,
                ),
            },
            ("policy", _) => self.error(
                codes::MANIFEST_VALUE,
                "`policy` must be a string: `default`, `cnsa-2.0` or `compat`",
                value_span,
            ),
            ("tls_hybrid", Value::Bool(on)) => self.crypto.tls_hybrid = on,
            ("fips", Value::Bool(on)) => self.crypto.fips = on,
            _ => self.error(
                codes::MANIFEST_VALUE,
                format!("`{key}` must be `true` or `false`"),
                value_span,
            ),
        }
    }

    fn string(&mut self, quote: char) -> Option<String> {
        let start = self.pos;
        let triple: String = quote.to_string().repeat(3);
        if self.rest().starts_with(&triple) {
            self.error(
                codes::MANIFEST_UNSUPPORTED,
                "`oska.toml` does not support multiline strings",
                Span {
                    start,
                    end: start + 3,
                },
            );
            return None;
        }
        self.bump();
        let mut out = String::new();
        loop {
            match self.peek() {
                None | Some('\n' | '\r') => {
                    let span = self.line_span_from(start);
                    self.error(codes::MANIFEST_SYNTAX, "a string is not closed", span);
                    return None;
                }
                Some(c) if c == quote => {
                    self.bump();
                    return Some(out);
                }
                Some('\\') if quote == '"' => {
                    let escape_start = self.pos;
                    self.bump();
                    match self.escape() {
                        Some(c) => out.push(c),
                        None => {
                            let end = self.pos.max(escape_start + 2).min(self.text.len());
                            self.error(
                                codes::MANIFEST_SYNTAX,
                                "unknown escape in a string",
                                Span {
                                    start: escape_start,
                                    end,
                                },
                            );
                            return None;
                        }
                    }
                }
                Some(c) => {
                    out.push(c);
                    self.bump();
                }
            }
        }
    }

    /// The character an escape stands for, after its backslash.
    fn escape(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.bump();
        let digits = match c {
            '"' => return Some('"'),
            '\\' => return Some('\\'),
            'n' => return Some('\n'),
            't' => return Some('\t'),
            'r' => return Some('\r'),
            'b' => return Some('\u{8}'),
            'f' => return Some('\u{c}'),
            'u' => 4,
            'U' => 8,
            _ => return None,
        };
        let hex = self.rest().get(..digits)?;
        if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let code = u32::from_str_radix(hex, 16).ok()?;
        self.pos += digits;
        char::from_u32(code)
    }

    /// An array of strings, which may span lines and hold comments.
    fn array(&mut self) -> Option<Value> {
        self.bump();
        let mut ok = true;
        let mut items = Vec::new();
        loop {
            while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
                self.bump();
            }
            match self.peek() {
                Some('#') => self.skip_comment(),
                Some(']') => {
                    self.bump();
                    return ok.then_some(Value::Strings(items));
                }
                Some(',') => self.bump(),
                None => {
                    let end = self.text.len();
                    self.error(
                        codes::MANIFEST_SYNTAX,
                        "an array is not closed",
                        Span { start: end, end },
                    );
                    return None;
                }
                Some(_) => {
                    let start = self.pos;
                    if let Some(Value::Str(item)) = self.value(true) {
                        items.push((
                            item,
                            Span {
                                start,
                                end: self.pos,
                            },
                        ));
                    } else {
                        ok = false;
                        // Skip the rest of the element to find the next.
                        let span = self.token_span();
                        self.pos = span.end.max(self.pos);
                        if self
                            .errors
                            .last()
                            .is_some_and(|e| e.code == codes::MANIFEST_SYNTAX)
                        {
                            return None;
                        }
                    }
                }
            }
        }
    }

    // ---- The end ------------------------------------------------------

    fn finish(mut self) -> Result<Manifest, Vec<Diagnostic>> {
        // The last `[[embed]]` entry has no following header to end it.
        self.finish_embed_entry();
        if let Some(too_old) = self.too_old.take() {
            self.errors = vec![too_old];
        }
        let start = Span { start: 0, end: 0 };
        match self.package {
            None => self.error(
                codes::MANIFEST_MISSING,
                "`oska.toml` needs a `[package]` table with a `name` and a `version`",
                start,
            ),
            Some(at) => {
                self.unpaired();
                for key in ["name", "version"] {
                    if !self.keys_seen.iter().any(|(k, _)| k == key) {
                        self.error(
                            codes::MANIFEST_MISSING,
                            format!("`[package]` needs a `{key}`"),
                            at,
                        );
                    }
                }
            }
        }
        let lines = LineIndex::new(self.text);
        let path = self.path;
        match (self.name, self.version) {
            (Some(name), Some(version)) if self.errors.is_empty() => Ok(Manifest {
                name,
                version,
                oska: self.oska,
                edition: self.edition.unwrap_or_else(|| CURRENT_EDITION.to_string()),
                dependencies: self.dependencies,
                approved: self.approved,
                embeds: self.embeds,
                crypto: self.crypto,
            }),
            _ => Err(self
                .errors
                .into_iter()
                .map(|d| d.locate_in(&lines, path))
                .collect()),
        }
    }
}

fn is_bare_key_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// The TOML feature a bare token is a value of, when it is one.
fn classify(token: &str) -> Option<&'static str> {
    let digits =
        |s: &str, n: usize| s.len() >= n && s.as_bytes()[..n].iter().all(u8::is_ascii_digit);
    if matches!(token, "true" | "false") {
        Some("booleans")
    } else if digits(token, 4) && token[4..].starts_with('-')
        || token.as_bytes().get(2) == Some(&b':')
    {
        Some("dates")
    } else if matches!(token.trim_start_matches(['+', '-']), "inf" | "nan")
        || token.parse::<f64>().is_ok() && token.contains(['.', 'e', 'E'])
    {
        Some("floats")
    } else if token.starts_with(|c: char| c.is_ascii_digit() || c == '+' || c == '-') {
        Some("integers")
    } else {
        None
    }
}

/// What is wrong with the value of a dependency: the message, and a fix as
/// the byte range of the value's text to replace, its replacement and what
/// the fix does.
struct DependencyProblem {
    message: String,
    fix: Option<((usize, usize), String, String)>,
}

/// Why `text` is not `<url>@<minimum version>` (ADR 0042), when it is not.
fn dependency_problem(text: &str) -> Option<DependencyProblem> {
    let problem = |message: &str| DependencyProblem {
        message: message.to_string(),
        fix: None,
    };
    let Some((url, version)) = text.split_once('@') else {
        return Some(problem(
            "a dependency is `\"<url>@<minimum version>\"`, such as `\"github.com/acme/json@1.2.0\"`; this has no `@`",
        ));
    };
    if version.contains('@') {
        return Some(problem(
            "the URL has no `@` and a dependency has one `@`, before the minimum version",
        ));
    }
    if let Some(at) = url.find("://") {
        return Some(DependencyProblem {
            message: "the URL has no scheme: write a host and a path, such as `github.com/acme/json`; the fetch decides which scheme to use".to_string(),
            fix: Some(((0, at + 3), String::new(), "remove the scheme".to_string())),
        });
    }
    let segments: Vec<&str> = url.split('/').collect();
    let url_char = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '~');
    if segments.len() < 2
        || segments
            .iter()
            .any(|s| s.is_empty() || matches!(*s, "." | "..") || !s.chars().all(url_char))
    {
        return Some(problem(
            "the URL is a host and a path, such as `github.com/acme/json`: letters, digits, `.`, `_`, `-` and `~` in segments joined by `/`",
        ));
    }
    if !is_semver(version) {
        let bare = version.strip_prefix('v').filter(|v| is_semver(v));
        return Some(DependencyProblem {
            message: format!(
                "the minimum version must be bare semver, such as `1.2.0`, not `{version}`"
            ),
            fix: bare.map(|_| {
                (
                    (url.len() + 1, url.len() + 2),
                    String::new(),
                    "remove the `v`".to_string(),
                )
            }),
        });
    }
    let major: u64 = version
        .split(['.', '-', '+'])
        .next()
        .and_then(|m| m.parse().ok())
        .unwrap_or(0);
    let last = segments[segments.len() - 1];
    let suffix: Option<u64> = last
        .strip_prefix('v')
        .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        .and_then(|n| n.parse().ok());
    match (major >= 2, suffix) {
        (true, Some(n)) if n == major => None,
        (true, Some(n)) => Some(DependencyProblem {
            message: format!(
                "the version {version} is major {major}, but the URL ends `/v{n}`: a package at major version {major} ends its URL with `/v{major}`"
            ),
            fix: Some((
                (url.len() - last.len(), url.len()),
                format!("v{major}"),
                format!("end the URL with `/v{major}`"),
            )),
        }),
        (true, None) => Some(DependencyProblem {
            message: format!(
                "the version {version} is major {major}, so the URL must end with `/v{major}`: a new major version is a new package path"
            ),
            fix: Some((
                (url.len(), url.len()),
                format!("/v{major}"),
                format!("end the URL with `/v{major}`"),
            )),
        }),
        (false, Some(n)) => Some(DependencyProblem {
            message: format!(
                "the URL ends `/v{n}`, but the version {version} is below major 2: only a package at major version 2 or higher has a `/vN` suffix"
            ),
            fix: Some((
                (url.len() - last.len() - 1, url.len()),
                String::new(),
                format!("remove `/v{n}`"),
            )),
        }),
        (false, None) => None,
    }
}

/// Whether `kind` is a capability kind of an approval: a capability name
/// such as `Fs`, `cap fn`, or `generic T` (ADR 0042).
fn is_capability_kind(kind: &str) -> bool {
    let name = |s: &str| {
        s.starts_with(|c: char| c.is_ascii_uppercase())
            && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    // A capability with a ceiling above `Public`: `HostConnect<Internal>`.
    let ceiling = |s: &str| {
        s.strip_suffix('>')
            .and_then(|rest| rest.split_once('<'))
            .is_some_and(|(kind, level)| {
                name(kind) && ["Internal", "Confidential", "Restricted"].contains(&level)
            })
    };
    kind == "cap fn"
        || kind.strip_prefix("generic ").is_some_and(name)
        || name(kind)
        || ceiling(kind)
}

/// The aliases of `manifest` that are also the first segment of a module
/// of the package, as `E0408` diagnostics located in the manifest `text`
/// at `path`. `modules` are the module paths of the package, such as
/// `util.text`: `use util.text` names the package's module, so an alias
/// `util` would be a second meaning for the same first word. The fix
/// renames the alias, in `[dependencies]` and `[approved]`; the `use`
/// lines that name it are for the author.
pub fn check_alias_clashes(
    path: &str,
    text: &str,
    manifest: &Manifest,
    modules: &[&str],
) -> Vec<Diagnostic> {
    let lines = LineIndex::new(text);
    manifest
        .dependencies
        .iter()
        .filter_map(|dep| {
            let module = modules
                .iter()
                .find(|m| m.split('.').next() == Some(dep.alias.as_str()))?;
            let renamed = format!("{}_dep", dep.alias);
            let mut edits = vec![Edit {
                span: dep.span,
                replacement: renamed.clone(),
            }];
            edits.extend(
                manifest
                    .approved
                    .iter()
                    .filter(|a| a.alias == dep.alias)
                    .map(|a| Edit {
                        span: a.span,
                        replacement: renamed.clone(),
                    }),
            );
            edits.sort_by_key(|e| e.span.start);
            Some(
                Diagnostic::new(
                    codes::MANIFEST_ALIAS,
                    format!(
                        "the alias `{0}` is also the name of the module `{module}` of this package, so `use {0}.x` would be ambiguous; pick another alias",
                        dep.alias
                    ),
                    dep.span,
                )
                .with_fix(format!("rename the alias to `{renamed}`"), edits)
                .applicable(Applicability::Maybe)
                .locate_in(&lines, path),
            )
        })
        .collect()
}
