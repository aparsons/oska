// SPDX-License-Identifier: Apache-2.0
//! The lockfile `oska.lock` and the hash of a package's canonical listing
//! (ADR 0042), the pure parts. This crate does no file I/O and has no
//! SHA-256: the caller reads the cache ([`PackageFiles`]), passes the
//! hash function ([`Sha256`]), and writes or reads the file's text.
//!
//! - `E0426`: the lockfile text is not a lockfile: not JSON, a missing,
//!   unknown or mistyped key, an edition that is not known (ADR 0052), a hash or commit that is not hex, or packages
//!   that are not sorted bytewise by URL.
//! - `E0427`: the lockfile's `format` is not 1.
//! - `E0428`: a cached package is not what the lockfile says: its hash (or
//!   its commit) differs.
//! - `E0429`: a package's files have no canonical listing: a path that is
//!   not a plain relative path, or one path twice.
//! - `E0435`: under `--locked` the lockfile would change.
//! - `E0436`: the lockfile cannot be written.

use oska_syntax::{Diagnostic, Span};

use crate::codes;
use crate::manifest::EDITIONS;
use crate::package_cache::{is_plain, CachedFile, PackageFiles};

/// A SHA-256 function: the digest of the bytes. `oskac` passes its own.
pub type Sha256 = fn(&[u8]) -> [u8; 32];

/// The lockfile's format version.
pub const FORMAT: u64 = 2;

/// The mode every listed file has (ADR 0042): format 2 has no other.
pub const MODE: &str = "100644";

/// The file name of the lockfile, beside `oska.toml`.
pub const LOCKFILE_PATH: &str = "oska.lock";

fn error(code: &'static str, message: String) -> Diagnostic {
    Diagnostic::new(code, message, Span { start: 0, end: 0 }).locate(LOCKFILE_PATH, "")
}

/// `E0426`: `oska.lock` is there and cannot be read.
pub fn lockfile_unreadable(why: &str) -> Diagnostic {
    error(
        codes::LOCKFILE_MALFORMED,
        format!(
            "`{LOCKFILE_PATH}` cannot be read: {why}; it is a regular file written by `oskac`, \
             so delete it to write it again"
        ),
    )
}

/// `E0435`: the lockfile would change, `changes` says how, and `--locked`
/// (the default when `CI` is set) refuses any change.
pub fn lock_would_change(changes: &str) -> Diagnostic {
    error(
        codes::LOCK_WOULD_CHANGE,
        format!(
            "`{LOCKFILE_PATH}` would change ({changes}), and `--locked` refuses any change, as \
             it does whenever `CI` is set; run the command without `--locked` and with `CI` \
             unset to write it, review the change, and commit `{LOCKFILE_PATH}`"
        ),
    )
}

/// `E0436`: the lockfile cannot be written.
pub fn lock_unwritable(why: &str) -> Diagnostic {
    error(
        codes::LOCK_UNWRITABLE,
        format!(
            "`{LOCKFILE_PATH}` cannot be written: {why}; make the package directory writable, \
             or give `--locked` to leave the file as it is"
        ),
    )
}

/// The bytes that are hashed for `files` (ADR 0042): the files sorted
/// bytewise by path, and for each the path, a NUL, the mode, a NUL, the
/// length of the contents in decimal, a NUL and the contents as stored.
/// `E0429` for a path that is not a plain relative path or is listed twice.
pub fn canonical_listing(files: &[CachedFile]) -> Result<Vec<u8>, Diagnostic> {
    let mut sorted: Vec<&CachedFile> = files.iter().collect();
    sorted.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    let mut out = Vec::new();
    let mut previous: Option<&str> = None;
    for file in sorted {
        if !file.path.split('/').all(is_plain) {
            return Err(error(
                codes::LISTING_REFUSED,
                format!(
                    "`{}` cannot be listed: a path is relative, with `/`, and has no NUL, `..`, \
                     empty or `.` segment, backslash or colon; refill the package cache with \
                     the package as it is at its tag",
                    file.path.escape_debug()
                ),
            ));
        }
        if previous == Some(file.path.as_str()) {
            return Err(error(
                codes::LISTING_REFUSED,
                format!(
                    "`{}` is listed twice; refill the package cache with the package as it is \
                     at its tag",
                    file.path
                ),
            ));
        }
        previous = Some(&file.path);
        out.extend_from_slice(file.path.as_bytes());
        out.push(0);
        out.extend_from_slice(MODE.as_bytes());
        out.push(0);
        out.extend_from_slice(file.contents.len().to_string().as_bytes());
        out.push(0);
        out.extend_from_slice(&file.contents);
    }
    Ok(out)
}

/// 64 lowercase hex digits of `digest`.
pub fn hex(digest: &[u8; 32]) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// The SHA-256 of the canonical listing of `files`, as 64 lowercase hex
/// digits.
pub fn listing_hash(files: &[CachedFile], sha256: Sha256) -> Result<String, Diagnostic> {
    Ok(hex(&sha256(&canonical_listing(files)?)))
}

/// One package in the lockfile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockEntry {
    pub url: String,
    pub version: String,
    /// The package's edition (ADR 0052): the `edition` of its manifest,
    /// or the current one when it has none.
    pub edition: String,
    /// 40 hex digits.
    pub commit: String,
    /// 64 hex digits: the hash of the canonical listing.
    pub sha256: String,
    /// The package's own authority, sorted.
    pub authority: Vec<String>,
}

impl LockEntry {
    /// The entry for the cached `package` at `url` and `version`, with its
    /// `edition` and own `authority` (sorted here) and its listing hashed with `sha256`.
    pub fn of(
        url: &str,
        version: &str,
        edition: &str,
        package: &PackageFiles,
        authority: &[String],
        sha256: Sha256,
    ) -> Result<LockEntry, Diagnostic> {
        let mut authority = authority.to_vec();
        authority.sort();
        authority.dedup();
        Ok(LockEntry {
            url: url.to_string(),
            version: version.to_string(),
            edition: edition.to_string(),
            commit: package.commit.clone(),
            sha256: listing_hash(&package.files, sha256)?,
            authority,
        })
    }

    /// Whether the cached `package` is the one this entry locks. `E0428`
    /// names the package and both hashes when its contents changed, and
    /// both commits when it was fetched at another commit.
    pub fn verify(&self, package: &PackageFiles, sha256: Sha256) -> Result<(), Diagnostic> {
        let actual = listing_hash(&package.files, sha256)?;
        if actual != self.sha256 {
            return Err(error(
                codes::LOCK_MISMATCH,
                format!(
                    "package `{}` at `{}` does not match `{LOCKFILE_PATH}`: the lock says \
                     sha256 {}, the cached files hash to {actual}; the package changed after \
                     it was locked, so refill the cache with the locked package, or delete \
                     `{LOCKFILE_PATH}` and review the new contents before locking them",
                    self.url, self.version, self.sha256
                ),
            ));
        }
        if package.commit != self.commit {
            return Err(error(
                codes::LOCK_MISMATCH,
                format!(
                    "package `{}` at `{}` does not match `{LOCKFILE_PATH}`: the lock says \
                     commit {}, the cache has commit {}; refill the cache with the locked \
                     package, or delete `{LOCKFILE_PATH}` to lock the new one",
                    self.url, self.version, self.commit, package.commit
                ),
            ));
        }
        Ok(())
    }
}

/// The lockfile: its packages, sorted bytewise by URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lockfile {
    pub packages: Vec<LockEntry>,
}

impl Lockfile {
    /// A lockfile of `packages`, sorted bytewise by URL (then version).
    pub fn new(mut packages: Vec<LockEntry>) -> Lockfile {
        packages.sort_by(|a, b| {
            (a.url.as_bytes(), a.version.as_bytes()).cmp(&(b.url.as_bytes(), b.version.as_bytes()))
        });
        Lockfile { packages }
    }

    /// The entry for `url` at `version`.
    pub fn entry(&self, url: &str, version: &str) -> Option<&LockEntry> {
        self.packages
            .iter()
            .find(|e| e.url == url && e.version == version)
    }

    /// The file's text (ADR 0042): JSON, one key per line, two-space
    /// indent, LF line ends and a final newline, the same on every platform.
    pub fn write(&self) -> String {
        let mut out = format!("{{\n  \"format\": {FORMAT},\n  \"packages\": [");
        for (i, e) in self.packages.iter().enumerate() {
            out.push_str(if i == 0 { "\n    {\n" } else { ",\n    {\n" });
            for (key, value) in [
                ("url", &e.url),
                ("version", &e.version),
                ("edition", &e.edition),
                ("commit", &e.commit),
                ("sha256", &e.sha256),
            ] {
                out.push_str(&format!("      \"{key}\": {},\n", quote(value)));
            }
            out.push_str("      \"authority\": [");
            for (j, kind) in e.authority.iter().enumerate() {
                out.push_str(if j == 0 { "\n" } else { ",\n" });
                out.push_str(&format!("        {}", quote(kind)));
            }
            out.push_str(if e.authority.is_empty() {
                "]\n    }"
            } else {
                "\n      ]\n    }"
            });
        }
        out.push_str(if self.packages.is_empty() {
            "]\n}\n"
        } else {
            "\n  ]\n}\n"
        });
        out
    }

    /// Read the lockfile in `text`. `E0427` for another `format`, `E0426`
    /// for anything else that is not a lockfile.
    pub fn parse(text: &str) -> Result<Lockfile, Diagnostic> {
        let bad = |why: String| {
            error(codes::LOCKFILE_MALFORMED, format!("`{LOCKFILE_PATH}` is not a lockfile: {why}; it is written by `oskac`, so delete it to write it again"))
        };
        let value = Parser::new(text).document().map_err(&bad)?;
        let Json::Object(top) = value else {
            return Err(bad("it is not a JSON object".into()));
        };
        match top.iter().find(|(k, _)| k == "format") {
            Some((_, Json::Number(n))) if *n == FORMAT => {}
            Some((_, Json::Number(n))) => {
                return Err(error(
                    codes::LOCKFILE_FORMAT,
                    format!(
                        "`{LOCKFILE_PATH}` has format {n}, and this `oskac` reads format \
                         {FORMAT} only; delete `{LOCKFILE_PATH}` and run `oskac check` (or `run`, \
                         `test` or `build`) to write it again, or use the `oskac` that wrote it"
                    ),
                ))
            }
            _ => return Err(bad("`format` is missing or not a number".into())),
        }
        exact_keys(&top, &["format", "packages"]).map_err(&bad)?;
        let Some((_, Json::Array(items))) = top.iter().find(|(k, _)| k == "packages") else {
            return Err(bad("`packages` is not a list".into()));
        };
        let mut packages: Vec<LockEntry> = Vec::new();
        for item in items {
            let Json::Object(fields) = item else {
                return Err(bad("a package is not an object".into()));
            };
            exact_keys(
                fields,
                &["url", "version", "edition", "commit", "sha256", "authority"],
            )
            .map_err(&bad)?;
            let text_of = |key: &str| match fields.iter().find(|(k, _)| k == key) {
                Some((_, Json::String(s))) if !s.is_empty() => Ok(s.clone()),
                _ => Err(format!("`{key}` is missing or not a text")),
            };
            let hex_of = |key: &str, len: usize| {
                let s = text_of(key)?;
                if s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
                    Ok(s)
                } else {
                    Err(format!("`{key}` is not {len} lowercase hex digits"))
                }
            };
            let mut authority = Vec::new();
            match fields.iter().find(|(k, _)| k == "authority") {
                Some((_, Json::Array(kinds))) => {
                    for kind in kinds {
                        let Json::String(kind) = kind else {
                            return Err(bad("an `authority` entry is not a text".into()));
                        };
                        authority.push(kind.clone());
                    }
                }
                _ => return Err(bad("`authority` is not a list".into())),
            }
            if authority.windows(2).any(|w| w[0] >= w[1]) {
                return Err(bad("`authority` is not sorted without repeats".into()));
            }
            let url = text_of("url").map_err(&bad)?;
            let edition = text_of("edition").map_err(&bad)?;
            if !EDITIONS.contains(&edition.as_str()) {
                return Err(bad(format!(
                    "`{url}` has edition `{edition}`, which this `oskac` does not know (it \
                     knows {})",
                    EDITIONS.map(|e| format!("`{e}`")).join(", ")
                )));
            }
            let entry = LockEntry {
                url,
                version: text_of("version").map_err(&bad)?,
                edition,
                commit: hex_of("commit", 40).map_err(&bad)?,
                sha256: hex_of("sha256", 64).map_err(&bad)?,
                authority,
            };
            if let Some(last) = packages.last() {
                let order = (last.url.as_bytes(), last.version.as_bytes())
                    .cmp(&(entry.url.as_bytes(), entry.version.as_bytes()));
                if order != std::cmp::Ordering::Less {
                    return Err(bad(format!(
                        "`{}` is out of order or listed twice; packages are sorted bytewise \
                         by URL",
                        entry.url
                    )));
                }
            }
            packages.push(entry);
        }
        Ok(Lockfile { packages })
    }
}

fn exact_keys(fields: &[(String, Json)], allowed: &[&str]) -> Result<(), String> {
    for (i, (key, _)) in fields.iter().enumerate() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("`{key}` is not a key of a lockfile"));
        }
        if fields[..i].iter().any(|(k, _)| k == key) {
            return Err(format!("`{key}` is given twice"));
        }
    }
    match allowed
        .iter()
        .find(|k| !fields.iter().any(|(f, _)| f == *k))
    {
        Some(missing) => Err(format!("`{missing}` is missing")),
        None => Ok(()),
    }
}

/// `text` as a JSON string.
fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[derive(Debug)]
enum Json {
    Object(Vec<(String, Json)>),
    Array(Vec<Json>),
    String(String),
    Number(u64),
}

/// A strict reader of the JSON a lockfile uses: objects, arrays, strings
/// and whole numbers, with any white space between tokens.
struct Parser<'a> {
    bytes: &'a [u8],
    at: usize,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Parser<'a> {
        Parser {
            bytes: text.as_bytes(),
            at: 0,
            depth: 0,
        }
    }

    fn document(mut self) -> Result<Json, String> {
        let value = self.value()?;
        self.skip();
        if self.at != self.bytes.len() {
            return Err("there is text after the JSON".into());
        }
        Ok(value)
    }

    fn skip(&mut self) {
        while matches!(self.bytes.get(self.at), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.at += 1;
        }
    }

    fn eat(&mut self, byte: u8) -> Result<(), String> {
        self.skip();
        if self.bytes.get(self.at) == Some(&byte) {
            self.at += 1;
            Ok(())
        } else {
            Err(format!("expected `{}` at byte {}", byte as char, self.at))
        }
    }

    fn value(&mut self) -> Result<Json, String> {
        self.skip();
        match self.bytes.get(self.at) {
            Some(b'{') => self.nested(|p| p.object()),
            Some(b'[') => self.nested(|p| p.array()),
            Some(b'"') => Ok(Json::String(self.string()?)),
            Some(b'0'..=b'9') => {
                let start = self.at;
                while matches!(self.bytes.get(self.at), Some(b'0'..=b'9')) {
                    self.at += 1;
                }
                let digits = &self.bytes[start..self.at];
                if digits.len() > 1 && digits[0] == b'0' {
                    return Err("a number has a leading zero".into());
                }
                std::str::from_utf8(digits)
                    .ok()
                    .and_then(|d| d.parse().ok())
                    .map(Json::Number)
                    .ok_or_else(|| "a number is too large".to_string())
            }
            _ => Err(format!("unexpected text at byte {}", self.at)),
        }
    }

    fn nested(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<Json, String>,
    ) -> Result<Json, String> {
        self.depth += 1;
        if self.depth > 16 {
            return Err("it is nested too deeply".into());
        }
        let value = f(self);
        self.depth -= 1;
        value
    }

    fn object(&mut self) -> Result<Json, String> {
        self.eat(b'{')?;
        let mut fields = Vec::new();
        self.skip();
        if self.bytes.get(self.at) == Some(&b'}') {
            self.at += 1;
            return Ok(Json::Object(fields));
        }
        loop {
            self.skip();
            let key = self.string()?;
            self.eat(b':')?;
            fields.push((key, self.value()?));
            self.skip();
            match self.bytes.get(self.at) {
                Some(b',') => self.at += 1,
                Some(b'}') => {
                    self.at += 1;
                    return Ok(Json::Object(fields));
                }
                _ => return Err(format!("expected `,` or `}}` at byte {}", self.at)),
            }
        }
    }

    fn array(&mut self) -> Result<Json, String> {
        self.eat(b'[')?;
        let mut items = Vec::new();
        self.skip();
        if self.bytes.get(self.at) == Some(&b']') {
            self.at += 1;
            return Ok(Json::Array(items));
        }
        loop {
            items.push(self.value()?);
            self.skip();
            match self.bytes.get(self.at) {
                Some(b',') => self.at += 1,
                Some(b']') => {
                    self.at += 1;
                    return Ok(Json::Array(items));
                }
                _ => return Err(format!("expected `,` or `]` at byte {}", self.at)),
            }
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.eat(b'"')?;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let Some(&b) = self.bytes.get(self.at) else {
                return Err("a text is not closed".into());
            };
            self.at += 1;
            match b {
                b'"' => {
                    return String::from_utf8(out).map_err(|_| "a text is not UTF-8".to_string())
                }
                b'\\' => {
                    let Some(&e) = self.bytes.get(self.at) else {
                        return Err("a text is not closed".into());
                    };
                    self.at += 1;
                    let c = match e {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'u' => {
                            let hex = self
                                .bytes
                                .get(self.at..self.at + 4)
                                .and_then(|h| std::str::from_utf8(h).ok())
                                .and_then(|h| u32::from_str_radix(h, 16).ok())
                                .and_then(char::from_u32)
                                .ok_or_else(|| "a text has a bad `\\u` escape".to_string())?;
                            self.at += 4;
                            hex
                        }
                        _ => return Err("a text has an unknown escape".into()),
                    };
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                }
                0..=0x1f => return Err("a text holds a control character".into()),
                b => out.push(b),
            }
        }
    }
}
