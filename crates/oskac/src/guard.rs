// SPDX-License-Identifier: Apache-2.0
//! `oskac check --guard <base>` (ADR 0078): read the sources of the target
//! at the git revision `<base>` and in the working tree, and report what
//! `oska_check::guard` finds. Every failure to read the base is an
//! `error:` and exit code 1: the guard never passes what it could not
//! compare.

use std::path::Path;
use std::process::{Command, ExitCode};

use oska_check::guard::{weakening, Tests, Weakening};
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
    if json {
        out!("{}", guard_json(report, &found, None, verdict));
    } else {
        let _ = crate::check::print_report(report, json, path);
        print_section(base, &found);
    }
    explain(base, &found);
    ExitCode::from(verdict.exit_code())
}

/// The human report's `weakening` section.
pub(crate) fn print_section(base: &str, found: &[Weakening]) {
    if found.is_empty() {
        outln!("weakening against {base}: none");
    } else {
        outln!("weakening against {base}:");
        for entry in found {
            outln!("  {}", entry.to_human());
        }
    }
}

/// The `error:` line for findings, on standard error.
pub(crate) fn explain(base: &str, found: &[Weakening]) {
    if !found.is_empty() {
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
    let old = base_sources(dir, spec, base)?;
    let read = |sources: Vec<(String, String)>| {
        sources
            .iter()
            .map(|(path, source)| Tests::read(path, source))
            .collect::<Result<Vec<_>, _>>()
    };
    let old = read(old).map_err(|e| format!("in the base, {e}"))?;
    Ok(weakening(&old, &read(head)?))
}

/// The `.osk` files under `spec` of `dir` in the commit `base`, as
/// `(path from dir, text)`. Only regular files count, as in a package.
fn base_sources(dir: &str, spec: &str, base: &str) -> Result<Vec<(String, String)>, String> {
    let revision = format!("{base}^{{commit}}");
    let commit = git(
        dir,
        &["rev-parse", "--verify", "--end-of-options", &revision],
    )?;
    let commit = String::from_utf8_lossy(&commit).trim().to_string();
    let listing = git(dir, &["ls-tree", "-r", "-z", &commit, "--", spec])?;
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
        let Some(object) = object.filter(|_| regular && path.ends_with(".osk")) else {
            continue;
        };
        let text = git(dir, &["cat-file", "blob", object])?;
        let text = String::from_utf8(text).map_err(|_| format!("{path} is not UTF-8 in it"))?;
        sources.push((path.to_string(), text));
    }
    if sources.is_empty() {
        return Err(format!("it has no `.osk` file at `{spec}` of {dir}"));
    }
    Ok(sources)
}

/// Run `git args` in `dir` and return its standard output. Replacement
/// refs are ignored, so none can stand in for the base.
fn git(dir: &str, args: &[&str]) -> Result<Vec<u8>, String> {
    let output = Command::new("git")
        .args(["--no-replace-objects", "--literal-pathspecs"])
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
