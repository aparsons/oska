// SPDX-License-Identifier: Apache-2.0
//! The search for the repositories and packages at and above a directory
//! that decides what is in the workspace, and which repository the guard
//! and the Stop gate take. (`package` finds the package of a file by its
//! own rules.) An entry marks its directory whatever it is: a link is
//! looked at and never followed, so one that leads nowhere still counts.
//! Each caller chooses among what is found: the weakening guard takes the
//! nearest repository (`base`), the Stop gate the nearest and the
//! outermost (`hook::stop`), and the policy key check every repository
//! and package (`policy_gate`).

use std::path::Path;

/// The entry that marks a repository.
const REPOSITORY: &str = ".git";

/// The directories at or above `dir` that hold a repository, nearest
/// first.
pub(crate) fn repositories(dir: &Path) -> impl Iterator<Item = &Path> {
    marked(dir, &[REPOSITORY])
}

/// The directories at or above `dir` that hold a repository or a package,
/// nearest first.
pub(crate) fn repositories_and_packages(dir: &Path) -> impl Iterator<Item = &Path> {
    marked(dir, &[REPOSITORY, oska_check::MANIFEST_PATH])
}

fn marked<'a>(dir: &'a Path, markers: &'static [&str]) -> impl Iterator<Item = &'a Path> {
    dir.ancestors().filter(move |up| {
        markers
            .iter()
            .any(|marker| std::fs::symlink_metadata(up.join(marker)).is_ok())
    })
}

/// Whether a directory is the user's home or the file system's root, which
/// are never a workspace, even when one is a repository.
pub(crate) fn home_or_root() -> impl Fn(&Path) -> bool {
    let home = crate::self_cmd::user_home().and_then(|home| std::fs::canonicalize(home).ok());
    move |dir| dir.parent().is_none() || (home.is_some() && std::fs::canonicalize(dir).ok() == home)
}
