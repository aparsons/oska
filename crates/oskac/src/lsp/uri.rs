// SPDX-License-Identifier: Apache-2.0
//! `file:` URIs and the paths they name, the same on every platform. A URI
//! is `file://` with an empty or `localhost` authority and an absolute
//! path; any other scheme or authority is refused. Percent escapes are
//! decoded as UTF-8. On Windows the path `/c:/dir/x.osk` (or `/c%3A/...`,
//! which VS Code writes) is `C:\dir\x.osk`: the drive letter is upper
//! case and the separators are `\`. The rule is one function in each
//! direction, tested with Windows paths on every platform.

use std::path::PathBuf;

/// Why a URI is not a file the server will read.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum UriError {
    NotFile,
    Authority,
    NotAbsolute,
    BadEscape,
}

impl UriError {
    pub(crate) fn message(&self) -> &'static str {
        match self {
            UriError::NotFile => "only file: URIs are supported",
            UriError::Authority => "a file: URI names this machine: no host but localhost",
            UriError::NotAbsolute => "a file: URI holds an absolute path",
            UriError::BadEscape => "a file: URI has a bad percent escape",
        }
    }
}

/// The path text a `file:` URI names, in the form of `windows` paths when
/// that is set: a drive letter and `\`.
pub(crate) fn path_text(uri: &str, windows: bool) -> Result<String, UriError> {
    let rest = strip_scheme(uri).ok_or(UriError::NotFile)?;
    let rest = rest.strip_prefix("//").ok_or(UriError::NotAbsolute)?;
    let slash = rest.find('/').ok_or(UriError::NotAbsolute)?;
    let (authority, path) = rest.split_at(slash);
    if !(authority.is_empty() || authority.eq_ignore_ascii_case("localhost")) {
        return Err(UriError::Authority);
    }
    // A query or fragment is no part of a path.
    let path = path.split(['?', '#']).next().unwrap_or(path);
    let decoded = percent_decode(path)?;
    if decoded.contains('\0') {
        return Err(UriError::BadEscape);
    }
    if !windows {
        return Ok(decoded);
    }
    let bytes = decoded.as_bytes();
    let drive = decoded.len() >= 3
        && bytes[0] == b'/'
        && bytes[1].is_ascii_alphabetic()
        && bytes[2] == b':';
    if !drive {
        return Err(UriError::NotAbsolute);
    }
    let letter = char::from(bytes[1]).to_ascii_uppercase();
    let tail = decoded[3..].replace('/', "\\");
    Ok(format!("{letter}:{tail}"))
}

/// The path a `file:` URI names on this platform.
pub(crate) fn to_path(uri: &str) -> Result<PathBuf, UriError> {
    path_text(uri, cfg!(windows)).map(PathBuf::from)
}

/// The URI of `path`, in the form of `windows` paths when that is set.
pub(crate) fn uri_text(path: &str, windows: bool) -> String {
    let mut out = String::from("file://");
    let normal;
    let path = if windows {
        normal = path.replace('\\', "/");
        let mut text = normal.as_str();
        // `\\?\` verbatim paths name the same file.
        text = text.strip_prefix("//?/").unwrap_or(text);
        out.push('/');
        text
    } else {
        path
    };
    let mut chars = path.chars().peekable();
    // The drive's colon stays a colon: `file:///C:/dir`.
    if windows {
        if let (Some(letter), Some(':')) = (chars.next(), chars.peek().copied()) {
            out.push(letter.to_ascii_uppercase());
            out.push(':');
            chars.next();
        } else {
            return out;
        }
    }
    for c in chars {
        if c.is_ascii_alphanumeric() || "/-._~@!$&'()*+,;=".contains(c) {
            out.push(c);
        } else {
            let mut buf = [0u8; 4];
            for byte in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    out
}

/// The URI of `path` on this platform.
pub(crate) fn from_path(path: &std::path::Path) -> String {
    uri_text(&path.to_string_lossy(), cfg!(windows))
}

fn strip_scheme(uri: &str) -> Option<&str> {
    let (scheme, rest) = uri.split_once(':')?;
    scheme.eq_ignore_ascii_case("file").then_some(rest)
}

fn percent_decode(text: &str) -> Result<String, UriError> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = bytes.get(at + 1..at + 3).ok_or(UriError::BadEscape)?;
            let hex = std::str::from_utf8(hex).map_err(|_| UriError::BadEscape)?;
            out.push(u8::from_str_radix(hex, 16).map_err(|_| UriError::BadEscape)?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).map_err(|_| UriError::BadEscape)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_paths_decode_and_encode() {
        assert_eq!(
            path_text("file:///home/me/my%20pkg/src/main.osk", false).as_deref(),
            Ok("/home/me/my pkg/src/main.osk")
        );
        assert_eq!(
            path_text("file://localhost/tmp/a.osk", false).as_deref(),
            Ok("/tmp/a.osk")
        );
        assert_eq!(
            uri_text("/home/me/my pkg/é.osk", false),
            "file:///home/me/my%20pkg/%C3%A9.osk"
        );
        assert_eq!(
            path_text(&uri_text("/a b/ü#?%.osk", false), false).as_deref(),
            Ok("/a b/ü#?%.osk")
        );
    }

    #[test]
    fn windows_paths_use_a_drive_and_backslashes() {
        for uri in [
            "file:///c:/Users/me/src/main.osk",
            "file:///C:/Users/me/src/main.osk",
            "file:///c%3A/Users/me/src/main.osk",
        ] {
            assert_eq!(
                path_text(uri, true).as_deref(),
                Ok("C:\\Users\\me\\src\\main.osk"),
                "{uri}"
            );
        }
        assert_eq!(
            uri_text("c:\\Users\\me\\a b.osk", true),
            "file:///C:/Users/me/a%20b.osk"
        );
        assert_eq!(
            path_text("file:///home/x", true),
            Err(UriError::NotAbsolute)
        );
    }

    #[test]
    fn other_uris_are_refused() {
        assert_eq!(path_text("http://x/y", false), Err(UriError::NotFile));
        assert_eq!(
            path_text("untitled:Untitled-1", false),
            Err(UriError::NotFile)
        );
        assert_eq!(
            path_text("file://server/share/x", false),
            Err(UriError::Authority)
        );
        assert_eq!(
            path_text("file:relative", false),
            Err(UriError::NotAbsolute)
        );
        assert_eq!(path_text("file:///a%zz", false), Err(UriError::BadEscape));
        assert_eq!(path_text("file:///a%00b", false), Err(UriError::BadEscape));
        assert_eq!(path_text("file:///a%ff", false), Err(UriError::BadEscape));
    }
}
