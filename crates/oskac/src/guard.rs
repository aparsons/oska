// SPDX-License-Identifier: Apache-2.0
//! `oskac check --guard <base>` (ADR 0078): compare the target in the
//! working tree with its sources at the git revision `<base>`, which
//! `base` reads, and report what `oska_check::guard` finds. Every failure
//! to read the base is an `error:` and exit code 1: the guard never passes
//! what it could not compare.

use std::path::Path;
use std::process::ExitCode;

use oska_check::guard::{approved_growth, weakening, Checks, Weakening};
use oska_check::{CheckReport, Package};

use crate::base;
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
    WorkingCopy::read(path)
        .map_err(|why| cannot(base, why))?
        .findings(base)
}

/// Why `base` cannot be compared with, as the guard and the Stop gate say
/// it.
pub(crate) fn cannot(base: &str, why: String) -> String {
    format!("cannot guard against {base}: {why}")
}

/// The working tree's side of the comparison: a package directory or a
/// single file, as read once, so that every base is compared with the same
/// text.
pub(crate) struct WorkingCopy {
    /// The directory git runs in.
    dir: String,
    /// What is compared, as a path from `dir`.
    spec: String,
    /// The `.osk` files, as `(path from dir, text)`.
    sources: Vec<(String, String)>,
    /// The text of `oska.toml`; a single file uses no manifest.
    manifest: Option<String>,
}

impl WorkingCopy {
    /// Read the package directory or single file `path`.
    fn read(path: &str) -> Result<WorkingCopy, String> {
        if Path::new(path).is_dir() {
            let package::Loaded::Package { package, .. } = package::load(path, "check") else {
                return Err("the package cannot be read".to_string());
            };
            Ok(WorkingCopy::package(path, &package))
        } else {
            // Never through a symlink, as the base has only regular files.
            let (_, source) =
                package::read_alone(path).map_err(|e| format!("cannot read {path}: {e}"))?;
            WorkingCopy::file(path, source)
        }
    }

    /// The package of the directory `path`, already read.
    pub(crate) fn package(path: &str, package: &Package) -> WorkingCopy {
        WorkingCopy {
            dir: path.to_string(),
            spec: "src".to_string(),
            sources: package
                .modules
                .iter()
                .map(|module| (module.path.clone(), module.source.clone()))
                .collect(),
            manifest: package.manifest.clone(),
        }
    }

    /// The single file `path`, whose text `source` is already read.
    pub(crate) fn file(path: &str, source: String) -> Result<WorkingCopy, String> {
        let (parent, name) = package::parent_and_name(path).map_err(|e| e.to_string())?;
        let parent = parent.to_str().ok_or("the path is not UTF-8")?;
        Ok(WorkingCopy {
            dir: if parent.is_empty() { "." } else { parent }.to_string(),
            spec: name.to_string(),
            sources: vec![(name.to_string(), source)],
            manifest: None,
        })
    }

    /// What the guard reports for this copy against `base`, or why it
    /// could not compare them.
    pub(crate) fn findings(&self, base: &str) -> Result<Vec<Weakening>, String> {
        self.compare(base).map_err(|why| cannot(base, why))
    }

    fn compare(&self, base: &str) -> Result<Vec<Weakening>, String> {
        let commit = base::commit_of(&self.dir, base)?;
        let old = base::sources(&self.dir, &self.spec, &commit)?;
        let read = |sources: &[(String, String)]| {
            sources
                .iter()
                .map(|(path, source)| Checks::read(path, source))
                .collect::<Result<Vec<_>, _>>()
        };
        let old = read(&old).map_err(|e| format!("in the base, {e}"))?;
        let mut found = weakening(&old, &read(&self.sources)?);
        if let Some(now) = &self.manifest {
            let before = base::file(&self.dir, oska_check::MANIFEST_PATH, &commit)?;
            found.extend(approved_growth(before.as_deref(), now)?);
        }
        Ok(found)
    }
}
