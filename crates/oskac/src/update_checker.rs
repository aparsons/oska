// SPDX-License-Identifier: Apache-2.0
//! The update checker (spec #230): an Oska program, `update/checker.osk`,
//! that `build.rs` compiles with the in-repo checker and native backend
//! when `oskac` is built, so nothing is compiled when `oskac` runs. Its
//! executable is embedded here, for the platform `oskac` is built for.
//!
//! [`check`] runs it for `oskac self check`: it writes the executable to a
//! private directory (mode 0700, under the temporary directory, or in the
//! cache when that cannot run programs), starts it with a cleared
//! environment and its working directory beside the running `oskac`, and
//! reads the one JSON object it prints. Every trust decision is made by
//! the program; this side supplies inputs and parses the verdict strictly:
//! anything it does not understand is [`Failure`], reported as `internal`.
//!
//! [`update`] runs it for `oskac self update`, with one more grant: write
//! authority narrowed to one staging file beside the running `oskac`, where
//! it puts the new binary once it has verified it. It never writes the live
//! binary, and `oskac` verifies nothing itself: it runs the staged file for
//! its version and moves it into place (`self_update`).
//!
//! Only `self_check` and `self_update` start it (a test keeps it so): the
//! network is used when the user asks.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::json::Json;
use crate::native::Executable;

/// The platform whose executable is embedded, named as `--target` names
/// it (`linux-x86_64`).
#[cfg(test)]
pub const PLATFORM: &str = env!("OSKA_UPDATE_CHECKER_PLATFORM");

/// The update checker's executable for [`PLATFORM`]: the bytes
/// `oskac build --target <platform>` makes of `update/checker.osk` (with
/// `update/test_site.osk` swapped in when the `test-site` feature is on).
pub const EXECUTABLE: &[u8] = include_bytes!(env!("OSKA_UPDATE_CHECKER_BIN"));

/// The longest the program may run, in all. Its own network limits (a
/// connect 10 seconds, a read 60 seconds of silence, a few requests) end
/// it sooner.
const DEADLINE: Duration = Duration::from_secs(240);

/// The most output taken from the program, in bytes.
const MAX_OUTPUT: u64 = 65536;

/// What `self check` asks the update checker.
pub struct Ask<'a> {
    /// This `oskac`'s version.
    pub version: &'a str,
    /// The host clock, in seconds since 1970.
    pub now: u64,
    /// The highest index serial remembered; 0 for none.
    pub remembered: u64,
    /// Whether to identify the running binary.
    pub identify: bool,
    /// The running executable.
    pub exe: &'a Path,
    /// The release file names this build may be, best first.
    pub assets: &'a [String],
}

/// The identity of the running binary, as the program reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    /// `genuine`, `modified`, `unknown_release` or `skipped`.
    pub state: String,
    pub sha256: Option<String>,
    pub expected_sha256: Option<String>,
    /// Where the expected digest came from.
    pub source: Option<String>,
}

/// A verified index and what was learned from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub latest: String,
    pub tag: String,
    pub serial: u64,
    pub issued: String,
    pub expires: String,
    pub warnings: Vec<String>,
    pub identity: Identity,
}

/// What the program decided.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Checked(Box<Checked>),
    /// A refusal, with the program's stable code.
    Refused {
        code: String,
        message: String,
    },
}

/// The program could not be run or understood: reported as `internal`.
#[derive(Debug)]
pub struct Failure(pub String);

/// The codes the program may refuse with.
const CODES: [&str; 9] = [
    "bad_index",
    "stale_index",
    "rollback_refused",
    "network_error",
    "tls_error",
    "bad_checksums",
    "checksum_mismatch",
    "downgrade_refused",
    "internal",
];

fn failure(why: impl Into<String>) -> Failure {
    Failure(why.into())
}

/// The arguments after the program's own name: the command, the inputs
/// both commands share (the version, the clock, the serial, whether to
/// identify, the running file's name, the asset names), then `update`'s
/// (the release asked for or `-`, the downgrade permission, the staging
/// file's name or `-`, the kept copy as `name:sha256` or `-`), then a test
/// build's.
fn arguments(
    command: &str,
    ask: &Ask,
    file: &str,
    extra: [String; 4],
) -> Result<Vec<String>, Failure> {
    let mut args = vec![
        command.to_string(),
        ask.version.to_string(),
        ask.now.to_string(),
        ask.remembered.to_string(),
        if ask.identify { "1" } else { "0" }.to_string(),
        file.to_string(),
        ask.assets.join(","),
    ];
    args.extend(extra);
    args.extend(test_site()?);
    Ok(args)
}

/// What the test-only build feature adds: the loopback site, the root the
/// connection trusts and the test key (`update/test_site.osk`). A release
/// build has no such code, and the variables are never read.
#[cfg(feature = "test-site")]
fn test_site() -> Result<Vec<String>, Failure> {
    let var = |name: &str| {
        std::env::var(name).map_err(|_| failure(format!("this test build needs {name}")))
    };
    Ok(vec![
        "127.0.0.1".to_string(),
        var("OSKAC_TEST_SITE_PORT")?,
        var("OSKAC_TEST_SITE_ROOT")?,
        var("OSKAC_TEST_SITE_KEY")?,
        // The ML-DSA-65 test key line, empty when a test serves none.
        std::env::var("OSKAC_TEST_SITE_MLDSA_KEY").unwrap_or_default(),
    ])
}

#[cfg(not(feature = "test-site"))]
fn test_site() -> Result<Vec<String>, Failure> {
    Ok(Vec::new())
}

/// The current time in seconds since 1970; a test build may fix it
/// (`OSKAC_TEST_NOW`), so that expiry cases do not depend on the day.
pub fn now() -> u64 {
    #[cfg(feature = "test-site")]
    if let Some(fixed) = std::env::var("OSKAC_TEST_NOW")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        return fixed;
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Where the executable may be put, in order: the temporary directory,
/// then the user's cache, which a `noexec` temporary directory does not
/// reach.
fn bases() -> Vec<std::path::PathBuf> {
    let mut bases = vec![std::env::temp_dir()];
    if let Some(cache) = crate::cache::location() {
        bases.push(cache);
    }
    bases
}

/// Write the executable to a private directory (mode 0700) under the first
/// of `bases` where it can be written and started, and start it. A base
/// that cannot be written to, or that forbids running programs (a spawn
/// refused with a permission error), is passed over for the next.
fn launch(
    bases: &[std::path::PathBuf],
    args: &[String],
    dir: &Path,
) -> Result<(Executable, std::process::Child), Failure> {
    let mut last = String::from("there is no directory to put it in");
    for base in bases {
        if base != &std::env::temp_dir() {
            let _ = std::fs::create_dir_all(base);
        }
        let exe = match Executable::create_in(base, EXECUTABLE) {
            Ok(exe) => exe,
            Err(e) => {
                last = format!("{}: {e}", base.display());
                continue;
            }
        };
        let mut command = Command::new(exe.path());
        command
            .args(args)
            .env_clear()
            .current_dir(dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // Windows cannot start Winsock without `SystemRoot`: with an empty
        // environment every socket call fails (WSAEPROVIDERFAILEDINIT),
        // which the program reports as an unknown I/O error. It is the one
        // variable passed on; it names where Windows is, and nothing the
        // user or an attacker chose for the program.
        #[cfg(windows)]
        for name in ["SystemRoot", "windir"] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        match command.spawn() {
            Ok(child) => return Ok((exe, child)),
            Err(e) => last = format!("{}: {e}", base.display()),
        }
    }
    Err(failure(format!(
        "cannot write and start the update checker in a private directory ({last}); set `{}` to a directory you can run programs from",
        if cfg!(windows) { "TMP" } else { "TMPDIR" }
    )))
}

/// Read up to [`MAX_OUTPUT`] bytes of `source` in a thread.
fn drain<R: Read + Send + 'static>(source: R) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = source.take(MAX_OUTPUT).read_to_end(&mut out);
        out
    })
}

/// Run the program with `args` from the directory `dir` and return what it
/// printed.
fn run(args: &[String], dir: &Path) -> Result<Vec<u8>, Failure> {
    let (exe, mut child) = launch(&bases(), args, dir)?;
    // It runs from its file now; on Unix the file can go at once, so that
    // an interrupt leaves nothing behind (Windows removes it on drop).
    #[cfg(unix)]
    exe.unlink();
    // Windows keeps the file until `exe` is dropped, after the child ends.
    #[cfg(not(unix))]
    let _ = &exe;
    let stdout = child.stdout.take().map(drain);
    let stderr = child.stderr.take().map(drain);
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() > DEADLINE => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(failure("the update checker ran out of time"));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => return Err(failure(format!("cannot wait for the update checker: {e}"))),
        }
    };
    let out = stdout.and_then(|t| t.join().ok()).unwrap_or_default();
    let err = stderr.and_then(|t| t.join().ok()).unwrap_or_default();
    drop(exe);
    if !status.success() {
        let said = String::from_utf8_lossy(&err);
        let said = said.trim();
        return Err(failure(if said.is_empty() {
            format!("the update checker ended with {status}")
        } else {
            format!("the update checker ended with {status}: {said}")
        }));
    }
    Ok(out)
}

/// The directory and the file name of the running executable.
fn location(exe: &Path) -> Result<(&Path, &str), Failure> {
    let dir = exe
        .parent()
        .ok_or_else(|| failure("the running executable has no directory"))?;
    let file = exe
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| failure("the running executable's name is not text"))?;
    Ok((dir, file))
}

/// Run the update checker for `self check` and read its verdict.
pub fn check(ask: &Ask) -> Result<Verdict, Failure> {
    let (dir, file) = location(ask.exe)?;
    let none = [
        "-".to_string(),
        "0".to_string(),
        "-".to_string(),
        "-".to_string(),
    ];
    let args = arguments("check", ask, file, none)?;
    parse(&run(&args, dir)?)
}

/// What `self update` asks the update checker.
pub struct UpdateAsk<'a> {
    pub ask: Ask<'a>,
    /// The release asked for, `X.Y.Z`, or `None` for the latest.
    pub requested: Option<&'a str>,
    /// `--allow-downgrade` was given (it needs a release).
    pub allow_downgrade: bool,
    /// The name, in the running executable's directory, of the one file
    /// the program may write.
    pub staging: &'a str,
    /// A kept copy of the release asked for, in the running executable's
    /// directory: its file name and the SHA-256 recorded for it. The
    /// program re-hashes it and uses it only if the digest is that one.
    pub kept: Option<(&'a str, &'a str)>,
}

/// What the program decided for `self update`.
#[derive(Debug, PartialEq, Eq)]
pub enum UpdateVerdict {
    Done(Box<Updated>),
    /// A refusal, with the program's stable code.
    Refused {
        code: String,
        message: String,
    },
}

/// A verified index and release: and, unless `action` is `current`, the
/// verified binary in the staging file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Updated {
    /// `updated`, `downgraded` or `current`.
    pub action: String,
    pub from: String,
    pub to: String,
    pub tag: String,
    pub serial: u64,
    pub expires: String,
    pub warnings: Vec<String>,
    /// The SHA-256 of the staged binary, which the program checked against
    /// the signed `SHA256SUMS`; `None` for `current`.
    pub sha256: Option<String>,
    /// The release file it came from, or the kept copy's name.
    pub asset: Option<String>,
    /// Where the binary came from: `downloaded` or `kept`; `None` for
    /// `current`.
    pub source: Option<String>,
    /// The running binary against the signed `SHA256SUMS` of its own
    /// release, asked for with `identify` (`--keep-previous`); `skipped`
    /// otherwise.
    pub previous: Identity,
}

/// Run the update checker for `self update` and read its verdict.
pub fn update(ask: &UpdateAsk) -> Result<UpdateVerdict, Failure> {
    let (dir, file) = location(ask.ask.exe)?;
    let extra = [
        ask.requested.unwrap_or("-").to_string(),
        if ask.allow_downgrade { "1" } else { "0" }.to_string(),
        ask.staging.to_string(),
        ask.kept
            .map_or_else(|| "-".to_string(), |(name, sha)| format!("{name}:{sha}")),
    ];
    let args = arguments("update", &ask.ask, file, extra)?;
    parse_update(&run(&args, dir)?)
}

/// A string, if `value` is one.
fn string(value: Option<&Json>) -> Result<String, Failure> {
    value
        .and_then(Json::as_str)
        .map(str::to_string)
        .ok_or_else(|| failure("the update checker's answer is not what was asked"))
}

fn option_string(value: Option<&Json>) -> Result<Option<String>, Failure> {
    match value {
        Some(Json::Null) => Ok(None),
        other => string(other).map(Some),
    }
}

/// The keys of an object, which must be exactly `keys`, in any order.
fn exactly(value: &Json, keys: &[&str]) -> Result<(), Failure> {
    match value {
        Json::Obj(fields)
            if fields.len() == keys.len() && keys.iter().all(|k| value.get(k).is_some()) =>
        {
            Ok(())
        }
        _ => Err(failure("the update checker's answer is not what was asked")),
    }
}

fn is_digest(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The program's output, strictly: one JSON object and a line break.
fn one_object(out: &[u8]) -> Result<Json, Failure> {
    let text = std::str::from_utf8(out)
        .map_err(|_| failure("the update checker printed text that is not UTF-8"))?;
    let line = text
        .strip_suffix('\n')
        .filter(|l| !l.contains('\n'))
        .ok_or_else(|| failure("the update checker's output is not one line"))?;
    Json::parse(line).map_err(|e| failure(format!("the update checker's output is not JSON: {e}")))
}

/// A refusal's code and message, strictly.
fn refusal(json: &Json) -> Result<(String, String), Failure> {
    exactly(json, &["ok", "code", "message"])?;
    let code = string(json.get("code"))?;
    if !CODES.contains(&code.as_str()) {
        return Err(failure(format!(
            "the update checker refused with a code it does not have: {code}"
        )));
    }
    Ok((code, string(json.get("message"))?))
}

/// An index serial, strictly: 1 to 999999999999999.
fn serial_of(value: Option<&Json>) -> Result<u64, Failure> {
    match value {
        Some(Json::Num(n)) => n
            .parse::<u64>()
            .ok()
            .filter(|s| (1..=999_999_999_999_999).contains(s)),
        _ => None,
    }
    .ok_or_else(|| failure("the update checker's serial is not a serial"))
}

fn warnings_of(value: Option<&Json>) -> Result<Vec<String>, Failure> {
    match value {
        Some(Json::Arr(items)) => items.iter().map(|i| string(Some(i))).collect(),
        _ => Err(failure("the update checker's warnings are not a list")),
    }
}

/// The verdict of `update`, strictly. Its own words must agree: the
/// versions are versions, the tag is the release's, a real action has a
/// digest and a file and `current` has neither.
fn parse_update(out: &[u8]) -> Result<UpdateVerdict, Failure> {
    let json = one_object(out)?;
    match json.get("ok") {
        Some(Json::Bool(false)) => {
            let (code, message) = refusal(&json)?;
            Ok(UpdateVerdict::Refused { code, message })
        }
        Some(Json::Bool(true)) => {
            exactly(
                &json,
                &[
                    "ok",
                    "action",
                    "from",
                    "to",
                    "tag",
                    "index_serial",
                    "index_expires",
                    "warnings",
                    "sha256",
                    "asset",
                    "source",
                    "previous",
                ],
            )?;
            let updated = Updated {
                action: string(json.get("action"))?,
                from: string(json.get("from"))?,
                to: string(json.get("to"))?,
                tag: string(json.get("tag"))?,
                serial: serial_of(json.get("index_serial"))?,
                expires: string(json.get("index_expires"))?,
                warnings: warnings_of(json.get("warnings"))?,
                sha256: option_string(json.get("sha256"))?,
                asset: option_string(json.get("asset"))?,
                source: option_string(json.get("source"))?,
                previous: identity_of(json.get("previous"))?,
            };
            let real = ["updated", "downgraded"].contains(&updated.action.as_str());
            let sound = (real || updated.action == "current")
                && crate::semver::parse(&updated.from).is_some()
                && crate::semver::parse(&updated.to).is_some()
                && updated.tag == format!("v{}", updated.to)
                && (real == updated.sha256.as_deref().is_some_and(is_digest))
                && (real == updated.asset.is_some())
                && (real == updated.source.is_some())
                && updated
                    .source
                    .iter()
                    .all(|s| s == "downloaded" || s == "kept")
                && (real || updated.previous.state == "skipped")
                && (real || updated.sha256.is_none());
            if !sound {
                return Err(failure("the update checker's answer is not what was asked"));
            }
            Ok(UpdateVerdict::Done(Box::new(updated)))
        }
        _ => Err(failure("the update checker's answer has no verdict")),
    }
}

/// An identity, strictly.
fn identity_of(value: Option<&Json>) -> Result<Identity, Failure> {
    let who = value.ok_or_else(|| failure("the update checker gave no identity"))?;
    exactly(who, &["state", "sha256", "expected_sha256", "source"])?;
    let identity = Identity {
        state: string(who.get("state"))?,
        sha256: option_string(who.get("sha256"))?,
        expected_sha256: option_string(who.get("expected_sha256"))?,
        source: option_string(who.get("source"))?,
    };
    if !["genuine", "modified", "unknown_release", "skipped"].contains(&identity.state.as_str())
        || identity
            .sha256
            .iter()
            .chain(&identity.expected_sha256)
            .any(|d| !is_digest(d))
    {
        return Err(failure("the update checker's identity is not an identity"));
    }
    Ok(identity)
}

/// The verdict of `check`, strictly.
fn parse(out: &[u8]) -> Result<Verdict, Failure> {
    let json = one_object(out)?;
    match json.get("ok") {
        Some(Json::Bool(false)) => {
            let (code, message) = refusal(&json)?;
            Ok(Verdict::Refused { code, message })
        }
        Some(Json::Bool(true)) => {
            exactly(
                &json,
                &[
                    "ok",
                    "latest",
                    "tag",
                    "index_serial",
                    "index_issued",
                    "index_expires",
                    "warnings",
                    "identity",
                ],
            )?;
            let serial = serial_of(json.get("index_serial"))?;
            let warnings = warnings_of(json.get("warnings"))?;
            let identity = identity_of(json.get("identity"))?;
            let checked = Checked {
                latest: string(json.get("latest"))?,
                tag: string(json.get("tag"))?,
                serial,
                issued: string(json.get("index_issued"))?,
                expires: string(json.get("index_expires"))?,
                warnings,
                identity,
            };
            if checked.tag != format!("v{}", checked.latest)
                || crate::semver::parse(&checked.latest).is_none()
            {
                return Err(failure("the update checker's release is not a release"));
            }
            Ok(Verdict::Checked(Box::new(checked)))
        }
        _ => Err(failure("the update checker's answer has no verdict")),
    }
}

/// The checker's source as this build embeds it.
#[cfg(test)]
fn source() -> String {
    #[path = "../update/assemble.rs"]
    mod assemble;
    assemble::checker_source(
        include_str!("../update/checker.osk"),
        include_str!("../update/test_site.osk"),
        cfg!(feature = "test-site"),
    )
}

#[cfg(test)]
#[expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#[expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]
mod tests {
    use super::EXECUTABLE;
    use crate::places::Places;

    /// [`EXECUTABLE`] is what `oskac`'s own pipeline (`oskac build`'s
    /// check and native build, with its places and debug hooks) makes of
    /// the source, not only what `build.rs` made of it.
    #[test]
    fn embedded_executable_equals_oskacs_own_build_of_the_source() {
        let path = "checker.osk";
        let src = &crate::update_checker::source();
        let report = oska_check::check_file(path, src, oska_check::CheckOptions::default());
        assert!(report.diagnostics.is_empty(), "the checker does not check");
        let program = report.program.expect("a program");
        let target = oska_native::Target::named(super::PLATFORM).expect("a supported target");
        let places = Places::File { path, src };
        let bytes = oska_native::build_hooked(
            &program,
            target,
            &places,
            oska_check::limits::Limits::NONE,
            crate::DNS_TEST_HOOKS,
        )
        .expect("the checker builds");
        assert!(
            bytes == EXECUTABLE,
            "EXECUTABLE differs from oskac's own build"
        );
    }

    /// A release has no way to change what it trusts: its checker source
    /// has no trust assertion, no argument that names a site, root or key,
    /// and the pinned key is the line the site publishes.
    #[cfg(not(feature = "test-site"))]
    #[test]
    fn the_release_checker_pins_the_site_the_key_and_the_roots() {
        let src = include_str!("../update/checker.osk");
        assert!(!src.contains("assume_trusted"), "a trust assertion");
        assert!(src.contains("\"oskalang.dev\""));
        assert!(src.contains("x509.TrustConfig.default()"));
        let key = include_str!("../../../site/oska-release.pub");
        assert!(
            src.contains(&format!("\"{}\"", key.trim_end())),
            "the pinned key is not site/oska-release.pub"
        );
        let mldsa = include_str!("../../../site/oska-release-mldsa.pub");
        assert!(
            src.contains(&format!("\"{}\"", mldsa.trim_end())),
            "the pinned ML-DSA key is not site/oska-release-mldsa.pub"
        );
        assert!(!super::source().contains("args.get(12)"));
    }

    fn done(identity: &str) -> String {
        format!(
            "{{\"ok\":true,\"latest\":\"0.7.0\",\"tag\":\"v0.7.0\",\"index_serial\":5,\"index_issued\":\"a\",\"index_expires\":\"b\",\"warnings\":[],\"identity\":{identity}}}\n"
        )
    }

    const SKIPPED: &str =
        "{\"state\":\"skipped\",\"sha256\":null,\"expected_sha256\":null,\"source\":null}";

    #[test]
    fn the_verdict_is_read_strictly() {
        use super::{parse, Verdict};
        assert!(matches!(
            parse(done(SKIPPED).as_bytes()),
            Ok(Verdict::Checked(_))
        ));
        let refusal = "{\"ok\":false,\"code\":\"stale_index\",\"message\":\"m\"}\n";
        assert!(matches!(
            parse(refusal.as_bytes()),
            Ok(Verdict::Refused { .. })
        ));
        let bad: Vec<String> = vec![
            String::new(),
            "up-to-date\n".to_string(),
            done(SKIPPED).trim_end().to_string(),
            format!("{}{}", done(SKIPPED), done(SKIPPED)),
            done(SKIPPED).replace("\"skipped\"", "\"fine\""),
            done(SKIPPED).replace("\"latest\"", "\"newest\""),
            done(SKIPPED).replace("v0.7.0", "v0.8.0"),
            done(SKIPPED).replace("\"index_serial\":5", "\"index_serial\":0"),
            done(SKIPPED).replace("\"source\":null", "\"source\":null,\"extra\":1"),
            done("{\"state\":\"genuine\",\"sha256\":\"zz\",\"expected_sha256\":null,\"source\":null}"),
            "{\"ok\":false,\"code\":\"made_up\",\"message\":\"m\"}\n".to_string(),
            "{\"ok\":false,\"code\":\"bad_index\"}\n".to_string(),
        ];
        for text in bad {
            assert!(parse(text.as_bytes()).is_err(), "accepted {text:?}");
        }
    }

    /// Tests that start the program one at a time: a program started while
    /// another thread holds a just-written executable open for writing can
    /// fail with `ETXTBSY`.
    static STARTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn updated(action: &str, digest: &str, asset: &str, source: &str, previous: &str) -> String {
        format!(
            "{{\"ok\":true,\"action\":\"{action}\",\"from\":\"0.6.0\",\"to\":\"0.7.0\",\"tag\":\"v0.7.0\",\"index_serial\":5,\"index_expires\":\"b\",\"warnings\":[\"w\"],\"sha256\":{digest},\"asset\":{asset},\"source\":{source},\"previous\":{previous}}}\n"
        )
    }

    fn real() -> String {
        updated(
            "updated",
            &format!("\"{DIGEST}\""),
            "\"oska-linux\"",
            "\"downloaded\"",
            SKIPPED,
        )
    }

    fn current() -> String {
        updated("current", "null", "null", "null", SKIPPED)
    }

    /// A staged binary is reported with the digest the program checked,
    /// the asset and where it came from; `current` reports none of them.
    #[test]
    fn an_update_verdict_reports_the_staged_binary_or_that_none_is_needed() {
        use super::{parse_update, UpdateVerdict};
        let Ok(UpdateVerdict::Done(done)) = parse_update(real().as_bytes()) else {
            panic!("a real update is refused");
        };
        assert_eq!(done.action, "updated");
        assert_eq!((done.from.as_str(), done.to.as_str()), ("0.6.0", "0.7.0"));
        assert_eq!(done.serial, 5);
        assert_eq!(done.warnings, vec!["w".to_string()]);
        assert_eq!(done.sha256.as_deref(), Some(DIGEST));
        assert_eq!(done.asset.as_deref(), Some("oska-linux"));
        assert_eq!(done.source.as_deref(), Some("downloaded"));
        assert_eq!(done.previous.state, "skipped");
        let down = real().replace("\"updated\"", "\"downgraded\"");
        assert!(matches!(
            parse_update(down.as_bytes()),
            Ok(UpdateVerdict::Done(_))
        ));
        let kept = real().replace("\"downloaded\"", "\"kept\"");
        assert!(matches!(
            parse_update(kept.as_bytes()),
            Ok(UpdateVerdict::Done(_))
        ));
        let Ok(UpdateVerdict::Done(same)) = parse_update(current().as_bytes()) else {
            panic!("current is refused");
        };
        assert_eq!(same.action, "current");
        assert!(same.sha256.is_none() && same.asset.is_none() && same.source.is_none());
    }

    /// A refusal of the update keeps the program's code and message.
    #[test]
    fn an_update_refusal_carries_its_code_and_message() {
        use super::{parse_update, UpdateVerdict};
        for code in super::CODES {
            let text = format!("{{\"ok\":false,\"code\":\"{code}\",\"message\":\"why\"}}\n");
            assert_eq!(
                parse_update(text.as_bytes()).ok(),
                Some(UpdateVerdict::Refused {
                    code: code.to_string(),
                    message: "why".to_string()
                })
            );
        }
    }

    /// An update answer that contradicts itself is not trusted: the
    /// staged binary is only moved into place on a sound answer.
    #[test]
    fn an_update_answer_that_disagrees_with_itself_is_a_failure() {
        use super::parse_update;
        let digest = format!("\"{DIGEST}\"");
        let bad = [
            // A real action with no digest, no asset or no source.
            real().replace(&digest, "null"),
            real().replace("\"oska-linux\"", "null"),
            real().replace("\"downloaded\"", "null"),
            // A digest that is not a SHA-256.
            real().replace(DIGEST, "ABCDEF"),
            real().replace(DIGEST, &DIGEST.to_uppercase()),
            // A source the program does not have.
            real().replace("\"downloaded\"", "\"cache\""),
            // An action it does not have.
            real().replace("\"updated\"", "\"reinstalled\""),
            // Versions that are not versions, or a tag that is not theirs.
            real().replace("\"to\":\"0.7.0\"", "\"to\":\"seven\""),
            real().replace("\"from\":\"0.6.0\"", "\"from\":\"x\""),
            real().replace("\"tag\":\"v0.7.0\"", "\"tag\":\"v0.8.0\""),
            // A serial outside 1..=999999999999999.
            real().replace("\"index_serial\":5", "\"index_serial\":0"),
            real().replace("\"index_serial\":5", "\"index_serial\":1000000000000000"),
            real().replace("\"index_serial\":5", "\"index_serial\":\"5\""),
            // Warnings that are not a list of strings.
            real().replace("[\"w\"]", "\"w\""),
            real().replace("[\"w\"]", "[1]"),
            // `current` with a digest, an asset, or a previous it did not skip.
            updated("current", &digest, "null", "null", SKIPPED),
            updated("current", "null", "\"a\"", "null", SKIPPED),
            updated(
                "current",
                "null",
                "null",
                "null",
                "{\"state\":\"genuine\",\"sha256\":null,\"expected_sha256\":null,\"source\":null}",
            ),
            // No identity, an extra key, a missing key, no verdict.
            real().replace(&format!(",\"previous\":{SKIPPED}"), ""),
            real().replace("\"ok\":true,", "\"ok\":true,\"extra\":1,"),
            real().replace("\"asset\":\"oska-linux\",", ""),
            "{\"action\":\"updated\"}\n".to_string(),
            "{\"ok\":false,\"code\":\"bad_index\"}\n".to_string(),
            "{\"ok\":false,\"code\":\"made_up\",\"message\":\"m\"}\n".to_string(),
            "{\"ok\":false,\"code\":7,\"message\":\"m\"}\n".to_string(),
        ];
        for text in bad {
            assert!(parse_update(text.as_bytes()).is_err(), "accepted {text:?}");
        }
    }

    /// The identity of the running binary is one of four states, with
    /// digests that are SHA-256 digests or null.
    #[test]
    fn an_identity_has_a_known_state_and_real_digests() {
        use super::{identity_of, Identity};
        use crate::json::Json;
        let parse = |text: &str| Json::parse(text).expect("json");
        let genuine = format!(
            "{{\"state\":\"genuine\",\"sha256\":\"{DIGEST}\",\"expected_sha256\":\"{DIGEST}\",\"source\":\"signed\"}}"
        );
        assert_eq!(
            identity_of(Some(&parse(&genuine))).ok(),
            Some(Identity {
                state: "genuine".to_string(),
                sha256: Some(DIGEST.to_string()),
                expected_sha256: Some(DIGEST.to_string()),
                source: Some("signed".to_string()),
            })
        );
        for state in ["modified", "unknown_release", "skipped"] {
            let text = genuine.replace("genuine", state);
            assert!(identity_of(Some(&parse(&text))).is_ok(), "{state}");
        }
        assert!(identity_of(None).is_err(), "no identity");
        for text in [
            genuine.replace("genuine", "trusted"),
            genuine.replacen(DIGEST, "short", 1),
            genuine.replace(
                &format!("\"expected_sha256\":\"{DIGEST}\""),
                "\"expected_sha256\":\"zz\"",
            ),
            genuine.replace(",\"source\":\"signed\"", ""),
            genuine.replace("\"source\":\"signed\"", "\"source\":3"),
            "[]".to_string(),
        ] {
            assert!(identity_of(Some(&parse(&text))).is_err(), "accepted {text}");
        }
    }

    /// The program's output is one line of JSON and nothing else.
    #[test]
    fn output_that_is_not_one_json_line_is_a_failure() {
        use super::one_object;
        assert!(one_object(b"{\"ok\":true}\n").is_ok());
        for out in [
            &b"{\"ok\":true}"[..],
            b"{\"ok\":true}\n\n",
            b"{\"ok\":\n true}\n",
            b"\xff\xfe\n",
            b"not json\n",
            b"",
        ] {
            assert!(one_object(out).is_err(), "accepted {out:?}");
        }
    }

    /// The program sees the command and the shared inputs in a fixed
    /// order, with `update`'s own four after them.
    #[test]
    fn the_program_is_given_its_inputs_in_the_documented_order() {
        let assets = vec!["a-linux".to_string(), "b-linux".to_string()];
        let ask = super::Ask {
            version: "0.6.0",
            now: 1234,
            remembered: 7,
            identify: true,
            exe: std::path::Path::new("/x/oskac"),
            assets: &assets,
        };
        let extra = ["0.7.0", "1", "stage", "kept:ab"].map(String::from);
        let args = super::arguments("update", &ask, "oskac", extra).expect("arguments");
        assert_eq!(
            args[..11],
            [
                "update",
                "0.6.0",
                "1234",
                "7",
                "1",
                "oskac",
                "a-linux,b-linux",
                "0.7.0",
                "1",
                "stage",
                "kept:ab"
            ]
        );
        let ask = super::Ask {
            identify: false,
            ..ask
        };
        let none = ["-", "0", "-", "-"].map(String::from);
        let args = super::arguments("check", &ask, "oskac", none).expect("arguments");
        assert_eq!(args[0], "check");
        assert_eq!(args[4], "0", "no identify");
    }

    /// The running executable is split into its directory and its file
    /// name; a path with neither is a failure, not a guess.
    #[test]
    fn the_running_executable_is_split_into_directory_and_name() {
        use std::path::Path;
        let (dir, file) = super::location(Path::new("/opt/oska/oskac")).expect("a location");
        assert_eq!((dir, file), (Path::new("/opt/oska"), "oskac"));
        assert!(super::location(Path::new("/")).is_err(), "no directory");
        assert!(super::location(Path::new("..")).is_err(), "no file name");
    }

    /// The embedded program checks its own inputs before it touches the
    /// network or a file: a request that `oskac` would never make (not a
    /// release, a downgrade with no release named, a kept copy that is
    /// the staging file) is refused as `internal`, and nothing is staged.
    #[cfg(not(feature = "test-site"))]
    #[test]
    fn the_program_refuses_inputs_it_does_not_accept_before_any_network() {
        use super::{check, update, Ask, UpdateAsk, UpdateVerdict, Verdict};
        let _one = STARTS.lock().unwrap_or_else(|e| e.into_inner());
        let exe = std::env::temp_dir().join("oskac");
        let assets = vec!["oska-linux".to_string()];
        let ask = |version| Ask {
            version,
            now: 1,
            remembered: 0,
            identify: false,
            exe: &exe,
            assets: &assets,
        };
        let digest = DIGEST;
        let cases = [
            ("latest", false, "stage", None),
            ("0.7", false, "stage", None),
            ("-", true, "stage", None),
            ("0.7.0", false, "../stage", None),
            ("0.7.0", false, "stage", Some(("stage", digest))),
            ("0.7.0", false, "stage", Some(("kept", "not-a-digest"))),
        ];
        for (requested, allow_downgrade, staging, kept) in cases {
            let requested = (requested != "-").then_some(requested);
            let got = update(&UpdateAsk {
                ask: ask("0.6.0"),
                requested,
                allow_downgrade,
                staging,
                kept,
            });
            let Ok(UpdateVerdict::Refused { code, .. }) = got else {
                panic!("{requested:?} {allow_downgrade} {staging} {kept:?}: {got:?}");
            };
            assert_eq!(code, "internal");
        }
        let got = update(&UpdateAsk {
            ask: ask("not-a-version"),
            requested: None,
            allow_downgrade: false,
            staging: "stage",
            kept: None,
        });
        assert!(matches!(got, Ok(UpdateVerdict::Refused { ref code, .. }) if code == "internal"));
        let got = check(&ask("not-a-version"));
        assert!(matches!(got, Ok(Verdict::Refused { ref code, .. }) if code == "internal"));
    }

    /// A command the program does not know is refused by the program as
    /// `internal`, and its one line of output is read back as that refusal.
    #[test]
    fn an_unknown_command_is_refused_as_internal() {
        let _one = STARTS.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir();
        let out = super::run(&["no-such-command".to_string()], &dir).expect("it runs");
        assert!(matches!(
            super::parse(&out),
            Ok(super::Verdict::Refused { ref code, .. }) if code == "internal"
        ));
    }

    /// The checker runs from a private directory (mode 0700, file 0700),
    /// and a base that cannot hold it, as a temporary directory that is
    /// missing or forbids running programs cannot, is passed over for the
    /// next. (A `noexec` mount cannot be made without privilege, so the
    /// pass-over is exercised with a base that cannot be written.)
    #[cfg(unix)]
    #[test]
    fn it_runs_from_a_private_0700_directory_and_falls_back_to_the_next_base() {
        use std::os::unix::fs::PermissionsExt;
        let _one = STARTS.lock().unwrap_or_else(|e| e.into_inner());
        let mode = |p: &std::path::Path| {
            std::fs::metadata(p).expect("metadata").permissions().mode() & 0o777
        };
        struct Scratch(std::path::PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let root = std::env::temp_dir().join(format!(
            "oskac-launch-private-fallback-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("a root");
        let _cleanup = Scratch(root.clone());
        // A file where the first base's directory should be: it cannot be made.
        let blocked = root.join("blocked");
        std::fs::write(&blocked, b"x").expect("a file");
        let first = blocked.join("under");
        let second = root.join("cache");
        let args = vec!["nothing".to_string()];
        let (exe, mut child) =
            super::launch(&[first, second.clone()], &args, &root).expect("it falls back");
        let dir = exe.path().parent().expect("a directory").to_path_buf();
        assert_eq!(
            dir.parent(),
            Some(second.as_path()),
            "the second base was used"
        );
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(exe.path()), 0o700);
        let _ = child.wait();
        drop(exe);
        assert!(!dir.exists(), "the directory is removed");
        assert!(super::launch(&[blocked.join("a")], &args, &root).is_err());
    }
}
