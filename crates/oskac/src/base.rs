// SPDX-License-Identifier: Apache-2.0
//! Reading a base commit of the workspace's repository for the weakening
//! guard and the Stop gate (ADR 0078). The repository is untrusted: every
//! commit, tree and blob is hashed again, and git is run so that nothing
//! the repository's configuration names is executed. This module prints
//! nothing.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::workspace;

/// Whether `base`, a full commit id, is that commit in the repository of
/// `path`, and git's work tree is the one `path` is in: a `core.worktree`
/// setting would choose which directory of the base is compared.
pub(crate) fn pinned(path: &str, base: &str) -> Result<(), String> {
    let why = |why: String| format!("cannot guard against {base}: {why}");
    let top = work_tree(path).map_err(why)?;
    let found = commit_of(&top.to_string_lossy(), base).map_err(why)?;
    if found == base {
        Ok(())
    } else {
        Err(why(format!("it names the commit {found}, not itself")))
    }
}

/// The work tree of the repository that `dir` is in.
fn work_tree(dir: &str) -> Result<PathBuf, String> {
    let canonical = |path: &Path| {
        std::fs::canonicalize(path).map_err(|e| format!("cannot resolve {}: {e}", path.display()))
    };
    let dir = canonical(Path::new(dir))?;
    let top = git(&dir.to_string_lossy(), &["rev-parse", "--show-toplevel"])?;
    let top = String::from_utf8(top).map_err(|_| "the work tree's path is not UTF-8")?;
    let top = canonical(Path::new(top.trim_end_matches(['\n', '\r'])))?;
    if workspace::repositories(&dir).next() != Some(top.as_path()) {
        return Err(format!(
            "git takes {} as the work tree, not the directory that holds `.git`",
            top.display()
        ));
    }
    Ok(top)
}

/// The packages beneath `root` in the commit `base` of the repository of
/// `package` that are gone from the working tree (hidden directories left
/// out, as the Stop gate's search leaves them out), as paths from `root`.
pub(crate) fn missing_packages(
    package: &str,
    root: &Path,
    base: &str,
) -> Result<Vec<String>, String> {
    let why = |why: String| format!("cannot guard against {base}: {why}");
    let top = work_tree(package).map_err(why)?;
    let root = std::fs::canonicalize(root).map_err(|e| why(e.to_string()))?;
    let repository = top.to_string_lossy();
    let mut listing = Vec::new();
    root_tree(&repository, base)
        .and_then(|root| walk(&repository, &root, "", &mut listing))
        .map_err(why)?;
    let mut missing = Vec::new();
    for (entry, _) in &listing {
        let file = top.join(entry);
        if file.file_name() != Some(oska_check::MANIFEST_PATH.as_ref()) {
            continue;
        }
        let Some(dir) = file.parent().and_then(|dir| dir.strip_prefix(&root).ok()) else {
            continue;
        };
        let hidden = dir
            .components()
            .any(|c| c.as_os_str().to_string_lossy().starts_with('.'));
        // Every directory on the way is a real one, and the manifest a
        // regular file, as the search for targets requires.
        let mut at = root.clone();
        let present = dir.components().all(|c| {
            at.push(c);
            std::fs::symlink_metadata(&at).is_ok_and(|m| m.is_dir())
        }) && std::fs::symlink_metadata(at.join(oska_check::MANIFEST_PATH))
            .is_ok_and(|m| m.is_file());
        if !hidden && !present {
            let shown = dir.to_string_lossy().replace('\\', "/");
            missing.push(if shown.is_empty() {
                ".".to_string()
            } else {
                shown
            });
        }
    }
    Ok(missing)
}

/// Whether any commit that a ref or a reflog of the repository around
/// `root` reaches holds Oska source beneath `root`. `false` when `root` is
/// in no repository.
pub(crate) fn had_sources(root: &Path) -> Result<bool, String> {
    let root = std::fs::canonicalize(root)
        .map_err(|e| format!("cannot resolve {}: {e}", root.display()))?;
    if workspace::repositories(&root).next().is_none() {
        return Ok(false);
    }
    let mut args = vec!["log", "--all", "--reflog", "--no-show-signature"];
    args.extend(["--max-count=1", "--format=%H", "--", "*.osk", "*oska.toml"]);
    let found = run_git(
        &root.to_string_lossy(),
        &["--no-replace-objects"],
        &args,
        None,
    )?;
    Ok(!found.is_empty())
}

/// The commit `base` names.
pub(crate) fn commit_of(dir: &str, base: &str) -> Result<String, String> {
    let revision = format!("{base}^{{commit}}");
    let commit = git(
        dir,
        &["rev-parse", "--verify", "--end-of-options", &revision],
    )?;
    Ok(String::from_utf8_lossy(&commit).trim().to_string())
}

/// The `.osk` files under `spec` of `dir` in `commit`.
pub(crate) fn sources(
    dir: &str,
    spec: &str,
    commit: &str,
) -> Result<Vec<(String, String)>, String> {
    let mut found = blobs(dir, spec, commit)?;
    found.retain(|(path, _)| path.ends_with(".osk"));
    if found.is_empty() {
        return Err(format!("it has no `.osk` file at `{spec}` of {dir}"));
    }
    Ok(found)
}

/// The text of the file `spec` of `dir` in `commit`, if it is there.
pub(crate) fn file(dir: &str, spec: &str, commit: &str) -> Result<Option<String>, String> {
    Ok(blobs(dir, spec, commit)?.pop().map(|(_, text)| text))
}

/// The object `id` of the repository of `dir`, read and hashed again: git
/// does not check an object's id when it reads one, so whoever can write
/// `.git/objects` could put other bytes under a signed id.
fn object(dir: &str, kind: &str, id: &str) -> Result<Vec<u8>, String> {
    let bytes = git(dir, &["cat-file", kind, id])?;
    // Git hashes, so it is the repository's own algorithm.
    let args = ["hash-object", "-t", kind, "--no-filters", "--stdin"];
    let found = run_git(dir, &["--no-replace-objects"], &args, Some(&bytes))?;
    if String::from_utf8_lossy(&found).trim() == id {
        Ok(bytes)
    } else {
        Err(format!(
            "the {kind} object {id} does not hash to its id: the repository was changed"
        ))
    }
}

/// The entry of a git tree.
struct Entry {
    mode: String,
    name: Vec<u8>,
    id: String,
}

impl Entry {
    fn is_dir(&self) -> bool {
        self.mode == "40000"
    }

    fn is_file(&self) -> bool {
        matches!(self.mode.as_str(), "100644" | "100755")
    }
}

/// The entries of the tree `id`: each is `<mode> <name>\0` and a raw id.
fn tree(dir: &str, id: &str) -> Result<Vec<Entry>, String> {
    let bytes = object(dir, "tree", id)?;
    let malformed = || format!("the tree {id} is malformed");
    let mut rest = bytes.as_slice();
    let mut entries = Vec::new();
    while !rest.is_empty() {
        let space = rest.iter().position(|b| *b == b' ').ok_or_else(malformed)?;
        let nul = rest.iter().position(|b| *b == 0).ok_or_else(malformed)?;
        let name = rest.get(space + 1..nul).ok_or_else(malformed)?.to_vec();
        let mode = String::from_utf8_lossy(&rest[..space]).into_owned();
        let end = nul + 1 + id.len() / 2;
        let raw = rest.get(nul + 1..end).ok_or_else(malformed)?;
        entries.push(Entry {
            mode,
            name,
            id: raw.iter().map(|b| format!("{b:02x}")).collect(),
        });
        rest = &rest[end..];
    }
    Ok(entries)
}

/// The id of the root tree of `commit`.
fn root_tree(dir: &str, commit: &str) -> Result<String, String> {
    let bytes = object(dir, "commit", commit)?;
    String::from_utf8_lossy(&bytes)
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("tree "))
        .map(str::to_string)
        .ok_or_else(|| format!("the commit {commit} names no tree"))
}

/// The files beneath the tree `id`, which is at `path`, as `(path, entry)`.
fn walk(dir: &str, id: &str, path: &str, out: &mut Vec<(String, Entry)>) -> Result<(), String> {
    for entry in tree(dir, id)? {
        let name = std::str::from_utf8(&entry.name).map_err(|_| "a path in it is not UTF-8")?;
        let at = if path.is_empty() {
            name.to_string()
        } else {
            format!("{path}/{name}")
        };
        if entry.is_dir() {
            walk(dir, &entry.id, &at, out)?;
        } else {
            out.push((at, entry));
        }
    }
    Ok(())
}

/// The files at `spec` of `dir` in `commit`, as `(path from dir, text)`.
/// Only regular files count, as in a package; a `spec` that is something
/// else is an error, so it is never taken as absent.
fn blobs(dir: &str, spec: &str, commit: &str) -> Result<Vec<(String, String)>, String> {
    let prefix = git(dir, &["rev-parse", "--show-prefix"])?;
    let prefix = String::from_utf8(prefix).map_err(|_| "the path is not UTF-8")?;
    let full = format!("{}{spec}", prefix.trim_end_matches(['\n', '\r']));
    let mut id = root_tree(dir, commit)?;
    let mut names = full.split('/').peekable();
    let mut files = Vec::new();
    while let Some(name) = names.next() {
        let found = tree(dir, &id)?
            .into_iter()
            .find(|entry| entry.name == name.as_bytes());
        let Some(entry) = found else {
            break;
        };
        if entry.is_dir() {
            if names.peek().is_none() {
                walk(dir, &entry.id, spec, &mut files)?;
            }
            id = entry.id;
        } else {
            if names.peek().is_none() {
                if !entry.is_file() {
                    return Err(format!("{spec} is not a regular file in it"));
                }
                files.push((spec.to_string(), entry));
            }
            break;
        }
    }
    let mut sources = Vec::new();
    for (path, entry) in files {
        if !entry.is_file() || !(path == spec || path.ends_with(".osk")) {
            continue;
        }
        let text = object(dir, "blob", &entry.id)?;
        let text = String::from_utf8(text).map_err(|_| format!("{path} is not UTF-8 in it"))?;
        sources.push((path, text));
    }
    Ok(sources)
}

/// Run `git args` in `dir` and return its standard output. Replacement
/// refs are ignored, so none can stand in for the base.
fn git(dir: &str, args: &[&str]) -> Result<Vec<u8>, String> {
    run_git(dir, &["--no-replace-objects"], args, None)
}

/// [`git`] with the global `options` given, which the error leaves out,
/// and `input` as its standard input.
fn run_git(
    dir: &str,
    options: &[&str],
    args: &[&str],
    input: Option<&[u8]>,
) -> Result<Vec<u8>, String> {
    // The workspace's configuration is the agent's to write, so git must run
    // nothing it names. No transport is allowed and nothing is fetched (a
    // partial clone would otherwise fetch a missing object with the
    // command its remote names), and no hook or file system monitor runs.
    let mut command = Command::new("git");
    command
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_NO_LAZY_FETCH", "1")
        .args(["--no-pager", "-c", "core.fsmonitor=false"])
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(options)
        .args(args)
        .current_dir(dir)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let cannot = |e: std::io::Error| format!("cannot run git: {e}");
    let mut child = command.spawn().map_err(cannot)?;
    // `hash-object` reads all of its input before it writes.
    if let (Some(mut pipe), Some(input)) = (child.stdin.take(), input) {
        pipe.write_all(input).map_err(cannot)?;
    }
    let output = child.wait_with_output().map_err(cannot)?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        let said = String::from_utf8_lossy(&output.stderr);
        Err(format!("git {}: {}", args.join(" "), said.trim()))
    }
}
