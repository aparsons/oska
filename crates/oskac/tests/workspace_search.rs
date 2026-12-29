// SPDX-License-Identifier: Apache-2.0
//! The one search for the repositories and packages above a path, and what
//! the Stop gate reads (spec #1471, ticket #1475).
//!
//! A `.git` or `oska.toml` link that leads nowhere still marks a workspace,
//! so a policy key in it is refused. The Stop gate reads the package once,
//! so an edit made between its two comparisons changes neither answer.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::hook::{scratch, symlink_file, write_all, MANIFEST};
use common::portable::{keygen, set_home, Scratch};

const PROGRAM: &str = "\
fn main() {
    let _ = 1
}

test \"one\" {
    t.assert_eq(1, 1)
}
";

/// A scratch directory with the person's Oska home `home` and key
/// `keys/key`, and `ws`, where the package is.
struct Keyed {
    dir: Scratch,
}

impl Keyed {
    /// `None` without `ssh-keygen`.
    fn new(case: &str) -> Option<Keyed> {
        let dir = scratch(case);
        for sub in ["ws", "home", "keys"] {
            std::fs::create_dir_all(dir.join(sub)).expect("a directory");
        }
        if !keygen(&dir.join("keys"), "key") {
            return None;
        }
        std::fs::copy(dir.join("keys/key.pub"), dir.join("home/policy.pub")).expect("the key");
        Some(Keyed { dir })
    }

    fn ws(&self) -> PathBuf {
        self.dir.join("ws")
    }

    fn command(&self, args: &[&str], cwd: &Path) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_oskac"));
        command
            .args(args)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .env("OSKA_CACHE_DIR", self.dir.join("cache"))
            .env_remove("OSKA_CACHE")
            .env_remove("OSKA_CACHE_LIMIT")
            .env_remove("CLAUDE_PROJECT_DIR");
        set_home(&mut command, &self.dir.join("home"));
        command.env("OSKA_HOME", self.dir.join("home"));
        command
    }

    fn oskac(&self, args: &[&str], cwd: &Path) -> Output {
        self.command(args, cwd).output().expect("oskac should run")
    }

    /// The person signs a policy for the package in `package`, a path from
    /// `ws`, with the fields `fields`.
    fn sign(&self, package: &str, fields: &str) {
        let made = self.dir.join("made.json");
        let update = format!("--update-baseline={}", made.to_string_lossy());
        let out = self.oskac(&["check", package, &update], &self.ws());
        assert!(matches!(out.status.code(), Some(0 | 3)), "{out:?}");
        let baseline = std::fs::read_to_string(&made).expect("a baseline");
        let file = format!("{package}/oska-policy.json");
        let policy = format!(
            "{{\"project\": \"app\", \"version\": 1, \"baseline\": {}{fields}}}\n",
            baseline.trim_end()
        );
        write_all(&self.ws(), &[(&file, &policy)]);
        let key = self.dir.join("keys/key");
        let key = key.to_str().expect("UTF-8");
        let out = self.oskac(&["policy", "sign", &file, "--key", key], &self.ws());
        assert_eq!(out.status.code(), Some(0), "sign: {out:?}");
    }
}

macro_rules! keyed {
    ($case:expr) => {
        match Keyed::new($case) {
            Some(keyed) => keyed,
            None => return,
        }
    };
}

/// The package `ws/p/sub` with the person's key in `ws/p/keys`, checked
/// from the package: accepted while nothing marks `ws/p` as a workspace,
/// and refused once `ws/p/<marker>` is a link that leads nowhere.
fn a_dangling_marker_keeps_a_key_out(case: &str, marker: &str) {
    let p = keyed!(case);
    write_all(
        &p.ws(),
        &[
            ("p/sub/oska.toml", MANIFEST),
            ("p/sub/src/main.osk", PROGRAM),
        ],
    );
    p.sign("p/sub", "");
    let above = p.ws().join("p");
    std::fs::create_dir_all(above.join("keys")).expect("a directory");
    std::fs::copy(p.dir.join("keys/key.pub"), above.join("keys/key.pub")).expect("copy");
    let flag = format!(
        "--policy-key={}",
        above.join("keys/key.pub").to_string_lossy()
    );
    let check = || p.oskac(&["check", ".", &flag, "--format=json"], &above.join("sub"));
    let out = check();
    assert_eq!(out.status.code(), Some(0), "with no marker: {out:?}");
    if !symlink_file(&above.join("nowhere"), &above.join(marker)) {
        return;
    }
    let out = check();
    let said = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(3), "{out:?}");
    assert!(said.contains("inside the workspace"), "{said}");
}

#[test]
fn a_key_in_a_workspace_marked_by_a_dangling_git_link_is_refused() {
    a_dangling_marker_keeps_a_key_out("workspace-git-link", ".git");
}

#[test]
fn a_key_in_a_workspace_marked_by_a_dangling_manifest_link_is_refused() {
    a_dangling_marker_keeps_a_key_out("workspace-manifest-link", "oska.toml");
}

#[cfg(unix)]
fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git should run");
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A `git` on `PATH` removes the test from the source when the gate first
/// reads the base, which is after it has read the package. Both comparisons
/// must judge the files the gate checked, so neither reports a removed
/// test.
#[cfg(unix)]
#[test]
fn the_stop_gate_compares_one_copy_of_the_package_with_both_bases() {
    use common::portable::output_with_input;
    use std::os::unix::fs::PermissionsExt;

    let p = keyed!("workspace-one-read");
    write_all(
        &p.ws(),
        &[("oska.toml", MANIFEST), ("src/main.osk", PROGRAM)],
    );
    git(&p.ws(), &["init", "--quiet"]);
    git(&p.ws(), &["add", "--all"]);
    git(&p.ws(), &["commit", "--quiet", "-m", "c"]);
    let base = git(&p.ws(), &["rev-parse", "HEAD"]);
    p.sign(".", &format!(", \"guard_base\": \"{base}\""));

    let path = std::env::var_os("PATH").expect("a PATH");
    let real = std::env::split_paths(&path)
        .map(|dir| dir.join("git"))
        .find(|git| git.is_file())
        .expect("git on PATH");
    let edited = p.dir.join("edited.osk");
    std::fs::write(&edited, "fn main() {\n    let _ = 1\n}\n").expect("write");
    let armed = p.dir.join("armed");
    std::fs::write(&armed, "").expect("write");
    let shim = p.dir.join("bin/git");
    write_all(
        &p.dir,
        &[(
            "bin/git",
            &format!(
                "#!/bin/sh\n\
                 for arg in \"$@\"; do\n\
                 if [ \"$arg\" = cat-file ] && [ -f '{armed}' ]; then\n\
                 rm '{armed}'\n\
                 cp '{edited}' '{target}'\n\
                 fi\n\
                 done\n\
                 exec '{real}' \"$@\"\n",
                armed = armed.display(),
                edited = edited.display(),
                target = p.ws().join("src/main.osk").display(),
                real = real.display(),
            ),
        )],
    );
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let bin = std::iter::once(p.dir.join("bin"));
    let path = std::env::join_paths(bin.chain(std::env::split_paths(&path))).expect("a PATH");

    let mut command = p.command(&["hook", "claude", "--event=stop"], &p.ws());
    command.env("PATH", path);
    let input = format!(
        "{{\"session_id\":\"s\",\"cwd\":{},\"hook_event_name\":\"Stop\",\
         \"stop_hook_active\":false}}",
        common::portable::json_path(&p.ws())
    );
    let out = output_with_input(&mut command, input.as_bytes());
    assert!(!armed.exists(), "the edit was made");
    assert_eq!(
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stderr).as_ref()
        ),
        (Some(0), ""),
        "{out:?}"
    );
}

/// The policy file is a FIFO, so it is read when a thread writes it: after
/// the gate has read and checked the package. That thread first replaces
/// `oska.toml` with `edited`. The project name and `[approved]` must come
/// from the manifest that was checked.
#[cfg(unix)]
fn the_stop_gate_keeps_the_checked_manifest(case: &str, edited: &'static str) {
    use common::portable::output_with_input;

    let p = keyed!(case);
    write_all(
        &p.ws(),
        &[("oska.toml", MANIFEST), ("src/main.osk", PROGRAM)],
    );
    git(&p.ws(), &["init", "--quiet"]);
    git(&p.ws(), &["add", "--all"]);
    git(&p.ws(), &["commit", "--quiet", "-m", "c"]);
    let base = git(&p.ws(), &["rev-parse", "HEAD"]);
    p.sign(".", &format!(", \"guard_base\": \"{base}\""));

    let policy = p.ws().join("oska-policy.json");
    let signed = std::fs::read(&policy).expect("the policy");
    std::fs::remove_file(&policy).expect("remove");
    let made = Command::new("mkfifo")
        .arg(&policy)
        .status()
        .expect("mkfifo");
    assert!(made.success(), "mkfifo");
    let manifest = p.ws().join("oska.toml");
    let writer = {
        let manifest = manifest.clone();
        // Not joined: it waits for ever if the gate never reads the policy.
        std::thread::spawn(move || {
            let mut pipe = std::fs::File::options()
                .write(true)
                .open(&policy)
                .expect("open");
            std::fs::write(&manifest, edited).expect("edit");
            std::io::Write::write_all(&mut pipe, &signed).expect("the policy");
        })
    };

    let mut command = p.command(&["hook", "claude", "--event=stop"], &p.ws());
    let input = format!(
        "{{\"session_id\":\"s\",\"cwd\":{},\"hook_event_name\":\"Stop\",\
         \"stop_hook_active\":false}}",
        common::portable::json_path(&p.ws())
    );
    let out = output_with_input(&mut command, input.as_bytes());
    drop(writer);
    let now = std::fs::read_to_string(&manifest).expect("the manifest");
    assert_eq!(now, edited, "the edit was made: {out:?}");
    assert_eq!(
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stderr).as_ref()
        ),
        (Some(0), ""),
        "{out:?}"
    );
}

#[cfg(unix)]
#[test]
fn the_stop_gate_takes_the_project_name_from_the_checked_manifest() {
    the_stop_gate_keeps_the_checked_manifest(
        "workspace-checked-name",
        "[package]\nname = \"other\"\nversion = \"0.1.0\"\n",
    );
}

#[cfg(unix)]
#[test]
fn the_stop_gate_takes_the_approvals_from_the_checked_manifest() {
    the_stop_gate_keeps_the_checked_manifest("workspace-checked-approvals", "not a manifest\n");
}
