// SPDX-License-Identifier: Apache-2.0
//! The one authority decision, through the CLI (ticket #1474, ADR 0078):
//! what `check` says of a baseline and a grant with and without a policy
//! key, and what `run`, `build` and `test --integration` refuse.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::process::{Command, Output, Stdio};

use common::portable::{keygen, set_home, Scratch};

const NARROW: &str = "fn main(io: Stdout) -> Result<(), IoError> {\n    io.println(\"hi\")\n}\n";

/// [`NARROW`], which now also takes `Clock`.
const WIDE: &str =
    "fn main(io: Stdout, clock: Clock) -> Result<(), IoError> {\n    io.println(\"hi\")\n}\n";

/// The package `ws`, and beside it the Oska home `home` and the person's
/// key `keys/key`.
struct Project {
    dir: Scratch,
}

impl Project {
    /// The package running [`NARROW`], with no policy key, and its own
    /// baseline beside it in `narrow.json`.
    fn new(case: &str) -> Project {
        let dir = Scratch::new("oskac-authority-decision", case);
        for sub in ["ws/src", "home", "keys"] {
            std::fs::create_dir_all(dir.join(sub)).expect("a directory");
        }
        let project = Project { dir };
        project.write(
            "oska.toml",
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
        );
        project.write("src/main.osk", NARROW);
        let out = project.oskac(&["check", ".", "--update-baseline=narrow.json"]);
        assert_code(&out, 0);
        project
    }

    fn write(&self, file: &str, text: &str) {
        std::fs::write(self.dir.join("ws").join(file), text).expect("should write");
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.dir.join("ws").join(file)).expect("should read")
    }

    fn oskac(&self, args: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_oskac"));
        command
            .args(args)
            .current_dir(self.dir.join("ws"))
            .stdin(Stdio::null())
            .env("OSKA_CACHE_DIR", self.dir.join("cache"))
            .env_remove("OSKA_CACHE")
            .env_remove("OSKA_CACHE_LIMIT");
        set_home(&mut command, &self.dir.join("home"));
        command.env("OSKA_HOME", self.dir.join("home"));
        command.output().expect("oskac should run")
    }

    /// Put a `policy.pub` in the Oska home; `false` without `ssh-keygen`.
    fn configure_key(&self) -> bool {
        if !keygen(&self.dir.join("keys"), "key") {
            return false;
        }
        std::fs::copy(
            self.dir.join("keys").join("key.pub"),
            self.dir.join("home").join("policy.pub"),
        )
        .expect("copy the key");
        true
    }

    /// The person signs a policy that approves what `narrow.json` holds.
    fn approve(&self) {
        let policy = format!(
            "{{\"project\": \"demo\", \"version\": 1, \"baseline\": {}}}\n",
            self.read("narrow.json").trim_end()
        );
        self.write("oska-policy.json", &policy);
        let key = self.dir.join("keys").join("key");
        let key = key.to_str().expect("a UTF-8 path");
        let out = self.oskac(&["policy", "sign", "oska-policy.json", "--key", key]);
        assert_code(&out, 0);
    }
}

fn said(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn assert_code(output: &Output, code: i32) {
    assert_eq!(output.status.code(), Some(code), "{}", said(output));
}

/// Exit `code`, saying `why`.
fn assert_said(output: &Output, code: i32, why: &str) {
    assert_code(output, code);
    let said = said(output);
    assert!(said.contains(why), "expected `{why}` in {said}");
}

const BASELINE: [&str; 3] = ["check", ".", "--baseline=narrow.json"];
const GRANT: [&str; 3] = ["check", ".", "--grant=narrow.json"];

#[test]
fn with_no_key_a_baseline_and_a_grant_decide_and_are_advisory() {
    let p = Project::new("no-key");
    for args in [BASELINE, GRANT] {
        assert_said(&p.oskac(&args), 0, "advisory");
    }
    assert_code(&p.oskac(&["run", ".", "--grant=narrow.json"]), 0);
    assert_code(&p.oskac(&["test", ".", "--integration"]), 0);

    p.write("src/main.osk", WIDE);
    assert_said(&p.oskac(&BASELINE), 3, "authority widened against");
    assert_said(&p.oskac(&GRANT), 3, "authority goes past the grant");
    assert_said(
        &p.oskac(&["run", ".", "--grant=narrow.json"]),
        3,
        "the program was not run",
    );
    assert_code(&p.oskac(&["run", "."]), 0);
}

#[test]
fn with_a_key_and_no_policy_nothing_is_passed_run_or_built() {
    let p = Project::new("unsigned");
    if !p.configure_key() {
        return;
    }
    for args in [BASELINE, GRANT] {
        assert_said(&p.oskac(&args), 3, "unauthorized");
    }
    assert_said(&p.oskac(&["check", "."]), 3, "unauthorized");
    assert_said(&p.oskac(&["run", "."]), 3, "the program was not run");
    assert_said(&p.oskac(&["build", "."]), 3, "nothing was built");
    assert_said(
        &p.oskac(&["test", ".", "--integration"]),
        3,
        "no test was run",
    );
    // Plain `test` reaches only stand-ins.
    assert_code(&p.oskac(&["test", "."]), 0);
}

#[test]
fn with_a_signed_policy_neither_a_wider_baseline_nor_a_wider_grant_approves() {
    let p = Project::new("signed");
    if !p.configure_key() {
        return;
    }
    p.approve();
    for args in [BASELINE, GRANT] {
        assert_said(&p.oskac(&args), 0, "policy: verified");
    }
    assert_code(&p.oskac(&["run", ".", "--grant=narrow.json"]), 0);
    assert_said(
        &p.oskac(&["test", ".", "--integration"]),
        3,
        "no test was run",
    );

    // The program stays; only the grant is wider than the signed policy.
    let narrow = p.read("narrow.json");
    assert!(narrow.contains("\"Stdout\""), "{narrow}");
    p.write(
        "wide.json",
        &narrow.replace("\"Stdout\"", "\"Stdout\",\"Net\""),
    );
    let wider = "is wider than the signed policy";
    assert_said(&p.oskac(&["check", ".", "--grant=wide.json"]), 3, wider);
    assert_said(&p.oskac(&["run", ".", "--grant=wide.json"]), 3, wider);

    // A program past the policy, with a baseline that says it is fine.
    p.write("src/main.osk", WIDE);
    let out = p.oskac(&["check", ".", "--update-baseline=own.json"]);
    assert_code(&out, 3);
    assert_said(
        &p.oskac(&["check", ".", "--baseline=own.json"]),
        3,
        "unauthorized",
    );
    assert_said(&p.oskac(&["run", "."]), 3, "the program was not run");
    assert_said(&p.oskac(&["build", "."]), 3, "nothing was built");
}
