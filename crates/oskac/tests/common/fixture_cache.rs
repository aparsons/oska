// SPDX-License-Identifier: Apache-2.0
//! Fixture package caches for tests (ADR 0042): a scratch directory laid
//! out as `<cache>/v1/<url>/<version>/{commit,files/}`, removed on drop.
//! Nothing here touches the network.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::path::{Path, PathBuf};

use super::portable::Scratch;

/// A commit that `FixtureCache::package` writes.
pub const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

/// A scratch package cache.
pub struct FixtureCache(Scratch);

impl FixtureCache {
    /// An empty cache. Give each test its own `name`.
    pub fn new(name: &str) -> FixtureCache {
        FixtureCache(Scratch::new("oskac-cache", name))
    }

    /// The cache's directory.
    pub fn root(&self) -> &Path {
        self.0.path()
    }

    /// The directory of the package `url` at `version`, made if it is not
    /// there.
    pub fn package_dir(&self, url: &str, version: &str) -> PathBuf {
        let mut dir = self.0.path().join("v1");
        dir.extend(url.split('/'));
        let dir = dir.join(version);
        std::fs::create_dir_all(&dir).expect("package dir");
        dir
    }

    /// Add the package `url` at `version`, fetched at [`COMMIT`], with
    /// `files`: each a path below `files/` (with `/`) and its contents.
    /// A package with no files still has its `files/` directory.
    pub fn package(&self, url: &str, version: &str, files: &[(&str, &[u8])]) -> PathBuf {
        self.package_at(url, version, COMMIT, files)
    }

    /// [`FixtureCache::package`], with the text of `commit` as given.
    pub fn package_at(
        &self,
        url: &str,
        version: &str,
        commit: &str,
        files: &[(&str, &[u8])],
    ) -> PathBuf {
        let dir = self.package_dir(url, version);
        std::fs::write(dir.join("commit"), commit).expect("commit");
        std::fs::create_dir_all(dir.join("files")).expect("files dir");
        for (path, contents) in files {
            let file = dir.join("files").join(path);
            std::fs::create_dir_all(file.parent().expect("parent")).expect("file dir");
            std::fs::write(file, contents).expect("file");
        }
        dir
    }
}
