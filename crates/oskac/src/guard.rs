// SPDX-License-Identifier: Apache-2.0
//! `oskac check --guard <base>` (ADR 0078): read the sources of the target
//! at the git revision `<base>` and in the working tree, and report what
//! `oska_check::guard` finds. Every failure to read the base is an
//! `error:` and exit code 1: the guard never passes what it could not
//! compare.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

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
        let (_, now) = package::read_alone(&format!("{path}/{manifest}"))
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
    let listing = git(
        &top.to_string_lossy(),
        &["ls-tree", "-r", "-z", "--full-tree", "--name-only", base],
    )
    .map_err(why)?;
    let mut missing = Vec::new();
    for entry in String::from_utf8_lossy(&listing).split_terminator('\0') {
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
    let found = run_git(&root.to_string_lossy(), &["--no-replace-objects"], &args)?;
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

/// The files at `spec` of `dir` in `commit`, as `(path from dir, text)`.
/// Only regular files count, as in a package; a `spec` that is something
/// else is an error, so it is never taken as absent.
fn blobs(dir: &str, spec: &str, commit: &str) -> Result<Vec<(String, String)>, String> {
    let listing = git(dir, &["ls-tree", "-r", "-z", commit, "--", spec])?;
    let listing = String::from_utf8(listing).map_err(|_| "a path in it is not UTF-8")?;
    let mut sources = Vec::new();
    // Each entry is `<mode> <type> <object>\t<path>`.
    for entry in listing.split_terminator('\0') {
        let Some((meta, path)) = entry.split_once('\t') else {
            return Err("git listed it in an unexpected format".to_string());
        };
        let mut meta = meta.split(' ');
        let (mode, object) = (meta.next(), meta.nth(1));
        let regular = matches!(mode, Some("100644" | "100755"));
        let wanted = path == spec || path.ends_with(".osk");
        let Some(object) = object.filter(|_| regular && wanted) else {
            if path == spec {
                return Err(format!("{path} is not a regular file in it"));
            }
            continue;
        };
        let text = git(dir, &["cat-file", "blob", object])?;
        let text = String::from_utf8(text).map_err(|_| format!("{path} is not UTF-8 in it"))?;
        sources.push((path.to_string(), text));
    }
    Ok(sources)
}

/// Run `git args` in `dir` and return its standard output. Replacement
/// refs are ignored, so none can stand in for the base.
fn git(dir: &str, args: &[&str]) -> Result<Vec<u8>, String> {
    run_git(dir, &["--no-replace-objects", "--literal-pathspecs"], args)
}

/// [`git`] with the global `options` given, which the error leaves out.
fn run_git(dir: &str, options: &[&str], args: &[&str]) -> Result<Vec<u8>, String> {
    // The workspace's configuration is the agent's to write, so git must run
    // nothing it names. No transport is allowed and nothing is fetched (a
    // partial clone would otherwise fetch a missing object with the
    // command its remote names), and no hook or file system monitor runs.
    let output = Command::new("git")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_NO_LAZY_FETCH", "1")
        .args(["--no-pager", "-c", "core.fsmonitor=false"])
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(options)
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        let said = String::from_utf8_lossy(&output.stderr);
        Err(format!("git {}: {}", args.join(" "), said.trim()))
    }
}
