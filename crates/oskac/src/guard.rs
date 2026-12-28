// SPDX-License-Identifier: Apache-2.0
//! `oskac check --guard <base>` (ADR 0078): read the sources of the target
//! at the git revision `<base>` and in the working tree, and report what
//! `oska_check::guard` finds. Every failure to read the base is an
//! `error:` and exit code 1: the guard never passes what it could not
//! compare.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use oska_check::guard::{approved_growth, weakening, Checks, Weakening};
use oska_check::CheckReport;

use crate::package;
use crate::verdict::{guard_json, Verdict};

/// Print `report`, which has no diagnostics, with its `weakening` section
/// against `base`; exit code 3 when the guard reports anything. `path` is
/// the file or package directory that was checked. With a policy key
/// configured, `policy_gate` prints the check instead, with these findings.
pub(crate) fn check(report: &CheckReport, json: bool, path: &str, base: &str) -> ExitCode {
    let found = match findings(path, base) {
        Ok(found) => found,
        Err(message) => {
            if !json {
                let _ = crate::check::print_report(report, json, path);
            }
            eprintln!("error: {message}");
            return ExitCode::FAILURE;
        }
    };
    let verdict = Verdict::guarded(&found);
    let entries: Vec<String> = found.iter().map(Weakening::to_json).collect();
    let lines: Vec<String> = found.iter().map(Weakening::to_human).collect();
    if json {
        out!("{}", guard_json(report, &entries, None, verdict));
    } else {
        let _ = crate::check::print_report(report, json, path);
        print_section(base, &lines);
    }
    explain(base, !found.is_empty());
    ExitCode::from(verdict.exit_code())
}

/// The human report's `weakening` section.
pub(crate) fn print_section(base: &str, lines: &[String]) {
    if lines.is_empty() {
        outln!("weakening against {base}: none");
    } else {
        outln!("weakening against {base}:");
        for line in lines {
            outln!("  {line}");
        }
    }
}

/// The `error:` line for findings, on standard error.
pub(crate) fn explain(base: &str, refused: bool) {
    if refused {
        eprintln!(
            "error: the tree is less checked than {base}; restore what was removed, or ask a \
             person to review the change"
        );
    }
}

/// What the guard reports for `path` against `base`, or why it could not
/// compare them.
pub(crate) fn findings(path: &str, base: &str) -> Result<Vec<Weakening>, String> {
    compare(path, base).map_err(|why| format!("cannot guard against {base}: {why}"))
}

/// The findings for `path`, a package directory or a single file.
fn compare(path: &str, base: &str) -> Result<Vec<Weakening>, String> {
    let (dir, spec, head) = if Path::new(path).is_dir() {
        let package::Loaded::Package { package, .. } = package::load(path, "check") else {
            return Err("the package cannot be read".to_string());
        };
        let head = package
            .modules
            .into_iter()
            .map(|module| (module.path, module.source))
            .collect();
        (path, "src", head)
    } else {
        let (parent, name) = package::parent_and_name(path).map_err(|e| e.to_string())?;
        let parent = parent.to_str().ok_or("the path is not UTF-8")?;
        // Never through a symlink, as the base has only regular files.
        let (_, source) =
            package::read_alone(path).map_err(|e| format!("cannot read {path}: {e}"))?;
        let dir = if parent.is_empty() { "." } else { parent };
        (dir, name, vec![(name.to_string(), source)])
    };
    let commit = commit_of(dir, base)?;
    let old = base_sources(dir, spec, &commit)?;
    let read = |sources: Vec<(String, String)>| {
        sources
            .iter()
            .map(|(path, source)| Checks::read(path, source))
            .collect::<Result<Vec<_>, _>>()
    };
    let old = read(old).map_err(|e| format!("in the base, {e}"))?;
    let mut found = weakening(&old, &read(head)?);
    // A single file uses no manifest.
    if Path::new(path).is_dir() {
        let manifest = oska_check::MANIFEST_PATH;
        // Joined as a path: in a Windows `\\?\` path, as the Stop gate
        // gives, `/` separates nothing.
        let file = Path::new(path).join(manifest);
        let (_, now) = package::read_alone(&file.to_string_lossy())
            .map_err(|e| format!("cannot read {manifest}: {e}"))?;
        let before = blobs(dir, manifest, &commit)?.pop();
        let before = before.as_ref().map(|(_, text)| text.as_str());
        found.extend(approved_growth(before, &now)?);
    }
    Ok(found)
}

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

/// The nearest directory at or above `dir` that holds `.git`.
fn marked(dir: &Path) -> Option<&Path> {
    dir.ancestors()
        .find(|up| std::fs::symlink_metadata(up.join(".git")).is_ok())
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
    if marked(&dir) != Some(top.as_path()) {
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
    if marked(&root).is_none() {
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
fn commit_of(dir: &str, base: &str) -> Result<String, String> {
    let revision = format!("{base}^{{commit}}");
    let commit = git(
        dir,
        &["rev-parse", "--verify", "--end-of-options", &revision],
    )?;
    Ok(String::from_utf8_lossy(&commit).trim().to_string())
}

/// The `.osk` files under `spec` of `dir` in `commit`.
fn base_sources(dir: &str, spec: &str, commit: &str) -> Result<Vec<(String, String)>, String> {
    let mut sources = blobs(dir, spec, commit)?;
    sources.retain(|(path, _)| path.ends_with(".osk"));
    if sources.is_empty() {
        return Err(format!("it has no `.osk` file at `{spec}` of {dir}"));
    }
    Ok(sources)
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
