// SPDX-License-Identifier: Apache-2.0
//! Packages on disk: what a path given to `oskac check`, `run` or `test`
//! names, the discovery of a package's modules, and the reading and
//! replacing of its files that `oskac fix` and `--update-baseline` do.
//!
//! A package is a directory with an `oska.toml` and a `src/` directory.
//! Every `.osk` file under `src/` is a module whose path is the file's
//! path under `src/` with `/` written as `.` and no `.osk` extension.
//! Only regular files and directories count: a symlinked `oska.toml`, and
//! a symlink under `src/`, are refused, and nothing is followed. Entries
//! are told apart with `symlink_metadata`, never `metadata`, and every
//! file is then read beneath the package directory one component at a
//! time, never following a symlink, or on Windows a junction or another
//! reparse point (`oska_sys::Dir`), so one swapped in after the check
//! makes the open fail instead of reading through it: a package's source
//! is what is in its tree (ADR 0008). `oskac fix` replaces files the same
//! way on Unix; on Windows `oska_sys::Dir` cannot rename, so a file is
//! replaced by path, every component looked at before and after
//! (`by_path`). The rules about names and `main` are the checker's
//! (`oska_check::check_package`); finding a symlink needs the file
//! system, so it is found here.

use std::path::{Component, Path, PathBuf};

#[cfg_attr(
    unix,
    allow(dead_code, reason = "only the non-Unix build uses the by_path module")
)]
mod by_path;

use oska_check::{CheckOptions, CheckReport, ModuleSource, Package, MANIFEST_PATH};
use oska_syntax::Diagnostic;

/// What a path argument names.
#[derive(Debug, PartialEq, Eq)]
pub enum Target {
    /// A source file, checked alone as before.
    File(String),
    /// A package directory: the argument, or `.` when there is none.
    Dir(String),
}

/// What `arg` names: nothing means the current directory, a directory is
/// a package, and anything else is a file (which may not exist: the
/// command reports that as it always did).
pub fn target(arg: Option<&str>) -> Target {
    match arg {
        None => Target::Dir(".".to_string()),
        Some(path) if Path::new(path).is_dir() => Target::Dir(path.to_string()),
        Some(path) => Target::File(path.to_string()),
    }
}

/// A directory read as a package.
pub enum Loaded {
    /// A package, with the symlinks found under `src/`, refused.
    Package {
        package: Package,
        refused: Vec<Diagnostic>,
        /// The cached files of its dependencies, for `oska.lock`.
        locking: crate::lock::Locking,
    },
    /// Not a package that can be checked: the directory has no manifest
    /// or no modules, or its manifest is a symlink or not UTF-8. The
    /// diagnostics say which.
    Refused(Vec<Diagnostic>),
    /// A file could not be read.
    Unreadable(String),
}

/// Read the package in `dir`: its manifest's text and every module.
/// `command` names the command in a hint.
pub fn load(dir: &str, command: &str) -> Loaded {
    let root = Path::new(dir);
    let files = match Files::open(root) {
        Ok(files) => files,
        Err(err) => return Loaded::Unreadable(format!("cannot read {dir}: {err}")),
    };
    match std::fs::symlink_metadata(root.join(MANIFEST_PATH)) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let above = package_above(dir);
            return Loaded::Refused(vec![oska_check::not_a_package(
                dir,
                &format!("it has no `{MANIFEST_PATH}`"),
                above.as_deref().map(|above| (command, above)),
            )]);
        }
        Ok(meta) if meta.file_type().is_symlink() => {
            return Loaded::Refused(vec![oska_check::symlink_refused(MANIFEST_PATH)]);
        }
        _ => {}
    }
    let manifest = match files.read(&[MANIFEST_PATH]) {
        Ok(bytes) => match oska_check::decode_manifest(MANIFEST_PATH, &bytes) {
            Ok(text) => text,
            Err(refusal) => return Loaded::Refused(vec![refusal]),
        },
        Err(err) => {
            return Loaded::Unreadable(format!("cannot read {dir}/{MANIFEST_PATH}: {err}"));
        }
    };
    let src = root.join("src");
    let mut refused = Vec::new();
    let mut modules = Vec::new();
    match std::fs::symlink_metadata(&src) {
        Err(_) => {
            return Loaded::Refused(vec![oska_check::not_a_package(
                dir,
                "it has no `src/` directory",
                None,
            )]);
        }
        Ok(meta) if meta.file_type().is_symlink() => {
            refused.push(oska_check::symlink_refused("src"));
        }
        Ok(meta) if !meta.is_dir() => {
            return Loaded::Refused(vec![oska_check::not_a_package(
                dir,
                "`src` is not a directory",
                None,
            )]);
        }
        Ok(_) => {
            let mut walk = Walk {
                files: &files,
                modules: &mut modules,
                refused: &mut refused,
            };
            if let Err(message) = walk.dir(&src, &["src".to_string()]) {
                return Loaded::Unreadable(message);
            }
        }
    }
    if modules.is_empty() && refused.is_empty() {
        return Loaded::Refused(vec![oska_check::not_a_package(
            dir,
            "its `src/` holds no `.osk` file, so it has no modules",
            None,
        )]);
    }
    modules.sort_by(|a, b| a.path.cmp(&b.path));
    let read = match crate::dependencies::read(&manifest, &modules) {
        Ok(read) => read,
        Err(refusal) => return Loaded::Refused(vec![refusal]),
    };
    let package = Package {
        manifest: Some(manifest),
        modules,
        dependencies: read.dependencies,
    };
    let locking = crate::lock::Locking { files: read.files };
    let locked = crate::lock::verify(&files, &package, &locking);
    if !locked.is_empty() {
        return Loaded::Refused(locked);
    }
    Loaded::Package {
        package,
        refused,
        locking,
    }
}

/// The modules found so far, and the symlinks refused.
struct Walk<'w> {
    files: &'w Files,
    modules: &'w mut Vec<ModuleSource>,
    refused: &'w mut Vec<Diagnostic>,
}

impl Walk<'_> {
    /// Collect the modules under `dir`, whose package-relative path is
    /// the names `relative`, in name order, and refuse every symlink.
    fn dir(&mut self, dir: &Path, relative: &[String]) -> Result<(), String> {
        let mut names: Vec<_> = std::fs::read_dir(dir)
            .map_err(|e| format!("cannot read {}: {e}", dir.display()))?
            .map(|entry| entry.map(|e| e.file_name()))
            .collect::<Result<_, _>>()
            .map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
        names.sort();
        for name in names {
            let path = dir.join(&name);
            let mut names = relative.to_vec();
            names.push(name.to_string_lossy().into_owned());
            let child = names.join("/");
            let kind = std::fs::symlink_metadata(&path)
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?
                .file_type();
            if kind.is_symlink() {
                self.refused.push(oska_check::symlink_refused(&child));
            } else if kind.is_dir() {
                self.dir(&path, &names)?;
            } else if kind.is_file() {
                let Some(stem) = child.strip_suffix(".osk") else {
                    continue;
                };
                let names: Vec<&str> = names.iter().map(String::as_str).collect();
                let source = self
                    .files
                    .read(&names)
                    .and_then(|bytes| {
                        String::from_utf8(bytes)
                            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
                    })
                    .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
                // `src/src/util.osk` is the module `src.util`: only the
                // first `src/` is the source directory.
                let module = stem.strip_prefix("src/").unwrap_or(stem).replace('/', ".");
                self.modules.push(ModuleSource {
                    module,
                    path: child,
                    source,
                });
            }
        }
        Ok(())
    }
}

/// The files of a package, or the directory of a single file, read and
/// replaced without following a symlink. Read beneath a handle for the
/// directory, one component at a time, never following a symlink or
/// another reparse point (`oska_sys::Dir`). Replaced the same way on Unix;
/// on Windows `oska_sys::Dir` cannot rename, so each component from the
/// directory down is looked at before and after, and refused when it is
/// a symlink or a reparse point or when it changed (`by_path`).
pub struct Files {
    root: oska_sys::Dir,
    #[cfg(not(unix))]
    by_path: by_path::ByPath,
}

/// The name of the new file written beside `name` before it replaces it:
/// not `.osk`, so one left behind by a crash is no module.
fn temp_name(name: &str) -> String {
    format!(".{name}.oskac-fix")
}

impl Files {
    /// The directory at `root`, a path the user chose: its own
    /// components are followed, as any path given on the command line is.
    pub fn open(root: &Path) -> std::io::Result<Files> {
        Ok(Files {
            #[cfg(not(unix))]
            by_path: by_path::ByPath::open(root)?,
            root: oska_sys::Dir::open(root)?,
        })
    }

    /// The bytes of the regular file reached by `names` beneath the
    /// directory, none of them a symlink.
    pub fn read(&self, names: &[&str]) -> std::io::Result<Vec<u8>> {
        use std::io::Read;
        let mut bytes = Vec::new();
        self.root.open_file(names)?.read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    /// Get ready to replace the regular file reached by `names`, none of
    /// them a symlink, with `bytes`, or to create it when it is not there:
    /// write them to a new file beside it, with its permissions.
    /// [`Staged::commit`] then renames the new file over the old one, in
    /// one step; dropping it uncommitted removes the new file.
    #[cfg(unix)]
    pub fn stage(&self, names: &[&str], bytes: &[u8]) -> std::io::Result<Staged> {
        use std::io::Write;
        let Some((last, parents)) = names.split_last() else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "no file name to write",
            ));
        };
        let temp = temp_name(last);
        let dir = self.root.open_dir(parents)?;
        let permissions = match dir.open_file(&[last]) {
            Ok(file) => Some(file.metadata()?.permissions()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => return Err(err),
        };
        let mut file = dir.create_file(&[&temp])?;
        let staged = Staged {
            dir,
            temp,
            name: (*last).to_string(),
            committed: false,
        };
        file.write_all(bytes)?;
        if let Some(permissions) = permissions {
            file.set_permissions(permissions)?;
        }
        file.sync_all()?;
        Ok(staged)
    }

    /// As on Unix, by path: each component is looked at before and after
    /// the new file is written, and again before it replaces the old one.
    #[cfg(not(unix))]
    pub fn stage(&self, names: &[&str], bytes: &[u8]) -> std::io::Result<Staged> {
        self.by_path.stage(names, bytes).map(Staged)
    }

    /// Replace, or create, the regular file reached by `names` with
    /// `bytes`, in one step.
    pub fn replace(&self, names: &[&str], bytes: &[u8]) -> std::io::Result<()> {
        self.stage(names, bytes)?.commit()
    }
}

/// A file's new bytes, written beside it, waiting to replace it.
#[cfg(unix)]
pub struct Staged {
    dir: oska_sys::Dir,
    /// The new file's name, in `dir`.
    temp: String,
    /// The name of the file it replaces, in `dir`.
    name: String,
    committed: bool,
}

#[cfg(unix)]
impl Staged {
    /// Replace the file with the new one, in one step.
    pub fn commit(mut self) -> std::io::Result<()> {
        self.dir.rename(self.temp.as_ref(), self.name.as_ref())?;
        self.committed = true;
        Ok(())
    }
}

#[cfg(unix)]
impl Drop for Staged {
    fn drop(&mut self) {
        if !self.committed {
            let _ = self.dir.remove_file(self.temp.as_ref());
        }
    }
}

/// A file's new bytes, written beside it, waiting to replace it.
#[cfg(not(unix))]
pub struct Staged(by_path::Staged);

#[cfg(not(unix))]
impl Staged {
    /// Look at every component once more, then replace the file with the
    /// new one, in one step.
    pub fn commit(self) -> std::io::Result<()> {
        self.0.commit()
    }
}

/// The check of `package`, loaded with the symlinks `refused` found in
/// it, which every check reports first: a package with one is not all
/// there, so the check gives it no program to run.
pub fn check(package: &Package, refused: &[Diagnostic], options: CheckOptions) -> CheckReport {
    check_with(package, refused, None, options)
}

/// The check of `package`, as [`check`] gives it, for `oskac run` or
/// `oskac build` of the package in `dir`: a library, which has no
/// `src/main.osk`, is refused for that alone, with no program.
pub fn check_to_run(
    package: &Package,
    refused: &[Diagnostic],
    dir: &str,
    options: CheckOptions,
) -> CheckReport {
    check_with(package, refused, Some(dir), options)
}

/// The one place a package's refusals are ordered. `run_of` is the
/// package's directory when the check is for a run.
fn check_with(
    package: &Package,
    refused: &[Diagnostic],
    run_of: Option<&str>,
    options: CheckOptions,
) -> CheckReport {
    let mut report = oska_check::check_package(package, options);
    // A package that needs a newer `oskac` (`E0407`) is refused for that
    // alone, by every command: before a run of a library, and before the
    // files the load refused.
    if oska_check::needs_newer_oskac(&report) {
        return report;
    }
    if let Some(dir) = run_of.filter(|_| package.is_library()) {
        report.diagnostics = vec![oska_check::run_of_library(dir)];
        report.program = None;
    } else if !refused.is_empty() {
        report.diagnostics.splice(0..0, refused.iter().cloned());
        report.program = None;
    }
    report
}

/// The directory a file's `path` is in, `.` when it names none, and the
/// file's name.
pub fn parent_and_name(path: &str) -> std::io::Result<(&Path, &str)> {
    let as_path = Path::new(path);
    let (Some(parent), Some(name)) = (as_path.parent(), as_path.file_name()) else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "it names no file",
        ));
    };
    let name = name.to_str().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, "its name is not UTF-8")
    })?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    Ok((parent, name))
}

/// The text of the single file at `path`, read as a package's files are,
/// never through a symlink at it; and its directory, to replace the file
/// later. The directories on the way are the user's choice, and followed.
pub fn read_alone(path: &str) -> std::io::Result<(Files, String)> {
    let (parent, name) = parent_and_name(path)?;
    let files = Files::open(parent)?;
    let bytes = files.read(&[name])?;
    let text = String::from_utf8(bytes)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    Ok((files, text))
}

/// The nearest directory above `dir` with an `oska.toml`, written from
/// `dir` as `..`, `../..` and so on: the package `dir` is inside, when it
/// is in one.
fn package_above(dir: &str) -> Option<String> {
    let absolute = std::fs::canonicalize(dir).ok()?;
    let up = absolute
        .ancestors()
        .skip(1)
        .position(|ancestor| ancestor.join(MANIFEST_PATH).is_file())?
        + 1;
    let mut above = PathBuf::from(dir);
    if above == Path::new(".") {
        above = PathBuf::new();
    }
    for _ in 0..up {
        above.push("..");
    }
    Some(above.to_string_lossy().into_owned())
}

/// `path`, package-relative, as a path from the current directory when
/// the package is `dir`, as given on the command line: `forge/src/main.osk`
/// for `src/main.osk` of `forge`. The current directory itself adds
/// nothing.
pub fn from_here(dir: &str, path: &str) -> String {
    // A dependency's file is named by its package, not by where the
    // package is on disk.
    if oska_check::is_dependency_path(path) {
        return path.to_string();
    }
    let dir = Path::new(dir);
    if dir.components().all(|c| c == Component::CurDir) {
        return path.to_string();
    }
    // `/` on every platform: `path` already uses `/`, and joining with
    // the platform separator would print `forge\src/main.osk` on Windows.
    // A directory found by walking (the Stop gate's discovery) is joined
    // with `\` on Windows, so it is turned to `/` there too; on Unix `\`
    // is an ordinary file-name character and stays.
    let dir = dir.to_string_lossy();
    let dir = if cfg!(windows) {
        dir.replace('\\', "/")
    } else {
        dir.into_owned()
    };
    format!("{}/{path}", dir.trim_end_matches(['/', '\\']))
}

/// The package a path belongs to: the nearest directory above it that
/// has a regular-file `oska.toml` (never a symlink) and holds the path
/// under `src/`, or whose `oska.toml` is the path itself. It is as `path`
/// is written, so `oskac check <dir>` works from where the path does.
///
/// This is the one rule for finding the package of a file: the hint after
/// `oskac check <file>`, the check-on-edit hook, and any later tool that
/// follows an edit use it.
pub fn package_containing(path: &str) -> Option<String> {
    let path = Path::new(path);
    path.ancestors().skip(1).find_map(|ancestor| {
        let manifest = ancestor.join(MANIFEST_PATH);
        let is_manifest = std::fs::symlink_metadata(&manifest).is_ok_and(|m| m.is_file());
        let belongs = path == manifest || path.strip_prefix(ancestor.join("src")).is_ok();
        (is_manifest && belongs).then(|| {
            if ancestor.as_os_str().is_empty() {
                ".".to_string()
            } else {
                ancestor.to_string_lossy().into_owned()
            }
        })
    })
}

/// What a tool that follows an edit of `path` checks: its package, found
/// as [`package_containing`] finds it, or the file alone.
pub fn discover(path: &str) -> Target {
    match package_containing(path) {
        Some(dir) => Target::Dir(dir),
        None => Target::File(path.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::from_here;

    #[test]
    fn a_path_from_here_joins_with_a_forward_slash_on_every_platform() {
        assert_eq!(from_here("forge", "src/main.osk"), "forge/src/main.osk");
        assert_eq!(from_here("forge/", "src/main.osk"), "forge/src/main.osk");
        assert_eq!(from_here("a/b", "src/x.osk"), "a/b/src/x.osk");
        assert_eq!(from_here(".", "src/main.osk"), "src/main.osk");
    }
}
