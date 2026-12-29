// SPDX-License-Identifier: Apache-2.0
//! `oskac policy`: sign and verify an **authority policy** (spec #1307,
//! ticket #1310, ADR 0078).
//!
//! - `policy sign [file] --key <ssh-key>` signs the policy's canonical
//!   form with the person's SSH Ed25519 key, by running their `ssh-keygen`
//!   as `oskac release` does, and writes `<file>.sig`. It is the only
//!   command that reads a private key, and only to check that the file is
//!   one before it hands the path to `ssh-keygen`; `verify` never does.
//! - `policy verify [file] [--policy-key <pub>]` checks `<file>.sig` with
//!   `std.sshsig` (an Oska program, `policy_verify.osk`, run on a fake
//!   host) against a public key from `--policy-key` (any path given) or,
//!   by default, `policy.pub` in the Oska home, outside the workspace. It
//!   then refuses a version lower than the last one accepted for that key
//!   and project, which the Oska home remembers.
//! - `policy canonical [file]` prints the bytes that are signed.
//!
//! The canonical form is compact JSON in UTF-8 with object keys in byte
//! order and one final LF, so it does not depend on the platform, the
//! editor, line ends or key order (ADR 0014). A policy is a JSON object
//! with a `project` (the package name it covers), a `version` and numbers that are whole and not negative. The file
//! is untrusted input until it verifies. `oska-check` is not involved.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};

use crate::json::{quote, Json};
use crate::{release, self_cmd, sha256};

mod fields;
pub(crate) use fields::{protected_names, Policy, Protected};

/// The default policy file, in the current directory.
pub(crate) const DEFAULT_POLICY: &str = "oska-policy.json";

/// The namespace of a policy signature. `policy_verify.osk` fixes the same.
const NAMESPACE: &str = "oska-policy";

const VERIFIER: &str = include_str!("policy_verify.osk");

/// What the command line gave `oskac policy`.
pub(crate) struct Request<'a> {
    pub(crate) args: &'a [&'a str],
    pub(crate) key: Option<&'a str>,
    pub(crate) policy_key: Option<&'a str>,
    pub(crate) json: bool,
}

/// A refusal: a short kind for the JSON report, and the message.
pub(crate) struct Refusal {
    pub(crate) kind: &'static str,
    pub(crate) message: String,
}

fn refuse(kind: &'static str, message: impl Into<String>) -> Refusal {
    Refusal {
        kind,
        message: message.into(),
    }
}

pub(crate) fn command(request: &Request<'_>) -> ExitCode {
    let (action, file) = match request.args {
        [action] => (*action, DEFAULT_POLICY),
        [action, file] => (*action, *file),
        _ => return usage(request.json),
    };
    let result = match action {
        "sign" if request.policy_key.is_none() => match request.key {
            Some(key) => sign(file, key, request.json),
            None => return usage(request.json),
        },
        "verify" if request.key.is_none() => verify(file, request.policy_key, request.json),
        "canonical" if request.key.is_none() && request.policy_key.is_none() => canonical(file),
        _ => return usage(request.json),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(refusal) => {
            if request.json {
                outln!(
                    "{{\"ok\":false,\"error\":{},\"message\":{}}}",
                    quote(refusal.kind),
                    quote(&refusal.message)
                );
            } else {
                eprintln!("error: {}", refusal.message);
            }
            ExitCode::from(1)
        }
    }
}

pub(crate) fn usage(json: bool) -> ExitCode {
    let message = "usage: oskac policy sign [file] --key <ssh-key>, oskac policy verify [file] \
                   [--policy-key <public-key>], or oskac policy canonical [file]";
    if json {
        outln!(
            "{{\"ok\":false,\"error\":\"usage\",\"message\":{}}}",
            quote(message)
        );
    } else {
        eprintln!("error: {message}");
    }
    ExitCode::from(2)
}

/// The canonical bytes of a policy, and the policy read from them.
#[derive(Debug)]
struct Canonical {
    bytes: String,
    policy: Policy,
}

/// The canonical form of the policy text `text`, and its fields.
fn canonicalize(text: &str) -> Result<Canonical, String> {
    let parsed = Json::parse(text)?;
    let Json::Obj(_) = parsed else {
        return Err("a policy is a JSON object".to_string());
    };
    let version = match parsed.get("version") {
        Some(Json::Num(digits)) if whole(digits) => digits
            .parse::<u64>()
            .map_err(|_| "`version` is too large".to_string())?,
        _ => return Err("a policy needs a `version`, a whole number from 0 up".to_string()),
    };
    // `sorted` refuses a number that is not whole: say which field holds it.
    if let Json::Obj(fields) = &parsed {
        for (field, item) in fields {
            sorted(item).map_err(|why| format!("`{field}`: {why}"))?;
        }
    }
    let value = sorted(&parsed)?;
    let policy = Policy::read(&value, version)?;
    let mut bytes = String::new();
    value.write(&mut bytes);
    bytes.push('\n');
    Ok(Canonical { bytes, policy })
}

/// Whether `digits` is a whole number from 0 up, written plainly.
fn whole(digits: &str) -> bool {
    !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
        && (digits == "0" || !digits.starts_with('0'))
}

/// `value` with every object's keys in byte order; a number that is not
/// whole is refused, so no two spellings of one number exist.
pub(crate) fn sorted(value: &Json) -> Result<Json, String> {
    Ok(match value {
        Json::Num(digits) if !whole(digits) => {
            return Err(format!(
                "the number {digits} is not a whole number from 0 up"
            ))
        }
        Json::Arr(items) => Json::Arr(items.iter().map(sorted).collect::<Result<_, _>>()?),
        Json::Obj(fields) => {
            let mut fields = fields
                .iter()
                .map(|(key, item)| Ok((key.clone(), sorted(item)?)))
                .collect::<Result<Vec<_>, String>>()?;
            fields.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
            Json::Obj(fields)
        }
        other => other.clone(),
    })
}

/// The policy file's canonical form.
fn read_policy(file: &str) -> Result<Canonical, Refusal> {
    let bytes = std::fs::read(file)
        .map_err(|err| refuse("unreadable", format!("cannot read {file}: {err}")))?;
    let text = String::from_utf8(bytes)
        .map_err(|_| refuse("invalid_policy", format!("{file} is not UTF-8 text")))?;
    canonicalize(&text).map_err(|why| {
        refuse(
            "invalid_policy",
            format!("{file} is not a valid policy: {why}"),
        )
    })
}

fn canonical(file: &str) -> Result<(), Refusal> {
    let Canonical { bytes, .. } = read_policy(file)?;
    out!("{bytes}");
    Ok(())
}

fn signature_path(file: &str) -> String {
    format!("{file}.sig")
}

/// Sign `file`'s canonical form with the private key `key`.
fn sign(file: &str, key: &str, json: bool) -> Result<(), Refusal> {
    let Canonical { bytes, policy } = read_policy(file)?;
    let version = policy.version;
    let key_bytes = std::fs::read(key).map_err(|err| {
        refuse(
            "key_missing",
            format!("cannot read the signing key {key}: {err}"),
        )
    })?;
    if !release::is_private_key(&key_bytes) {
        return Err(refuse(
            "not_a_private_key",
            format!(
                "{key} is not a private key; give the SSH private key that signs, made with \
                 `ssh-keygen -t ed25519 -f <file>`"
            ),
        ));
    }
    let sig_file = signature_path(file);
    // Windows `ssh-keygen` does not open a `\\?\C:\...` path.
    let key_argument = self_cmd::display(Path::new(key));
    let mut child = std::process::Command::new("ssh-keygen")
        .args(["-q", "-Y", "sign", "-f", &key_argument, "-n", NAMESPACE])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| {
            refuse(
                "ssh_keygen",
                if err.kind() == std::io::ErrorKind::NotFound {
                    "cannot sign: `ssh-keygen` is not installed; install OpenSSH's client tools"
                        .to_string()
                } else {
                    format!("cannot sign: cannot run `ssh-keygen`: {err}")
                },
            )
        })?;
    let mut stdin = child.stdin.take();
    let output = std::thread::scope(|scope| {
        let feed = scope.spawn(move || {
            if let Some(stdin) = stdin.as_mut() {
                let _ = stdin.write_all(bytes.as_bytes());
            }
            drop(stdin);
        });
        let output = child.wait_with_output();
        let _ = feed.join();
        output
    })
    .map_err(|err| refuse("ssh_keygen", format!("cannot sign: {err}")))?;
    if !output.status.success() || output.stdout.is_empty() {
        let said = String::from_utf8_lossy(&output.stderr);
        return Err(refuse(
            "ssh_keygen",
            format!("`ssh-keygen` could not sign with {key}: {}", said.trim()),
        ));
    }
    let temporary = format!("{sig_file}.{}.tmp", unique_suffix());
    std::fs::write(&temporary, &output.stdout)
        .and_then(|()| std::fs::rename(&temporary, &sig_file))
        .map_err(|err| {
            let _ = std::fs::remove_file(&temporary);
            refuse("unwritable", format!("cannot write {sig_file}: {err}"))
        })?;
    if json {
        outln!(
            "{{\"ok\":true,\"policy\":{},\"signature\":{},\"version\":{version}}}",
            quote(file),
            quote(&sig_file)
        );
    } else {
        outln!("signed {file} (version {version}); signature in {sig_file}");
    }
    Ok(())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// The public key file: the one `--policy-key` names, else `policy.pub` in
/// the Oska home. `None` with neither.
pub(crate) fn key_path(flag: Option<&str>, home: Option<&Path>) -> Option<PathBuf> {
    match flag {
        Some(path) => Some(PathBuf::from(path)),
        None => home.map(|home| home.join("policy.pub")),
    }
}

/// The public key line of [`key_path`], and that path as shown.
fn public_key(flag: Option<&str>, home: Option<&Path>) -> Result<(String, String), Refusal> {
    let path = key_path(flag, home).ok_or_else(|| {
        refuse(
            "key_missing",
            "no policy key: neither OSKA_HOME nor a home directory is set; set OSKA_HOME \
             or give --policy-key <public-key>",
        )
    })?;
    let shown = path.to_string_lossy().into_owned();
    let bytes = std::fs::read(&path).map_err(|err| {
        refuse(
            "key_missing",
            format!(
                "cannot read the policy key {shown}: {err}; put the public key in the Oska \
                 home as policy.pub, or give --policy-key <public-key>"
            ),
        )
    })?;
    if release::is_private_key(&bytes) {
        return Err(refuse(
            "not_a_public_key",
            format!("{shown} is a private key; the verifier takes the public key (`.pub`) only"),
        ));
    }
    let text = String::from_utf8_lossy(&bytes);
    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    Ok((line.trim().to_string(), shown))
}

/// Ask `std.sshsig` whether `signature` is `key`'s over `canonical`.
/// Returns the key's fingerprint, or why it is refused.
fn check_signature(key: &str, signature: &str, canonical: &str) -> Result<String, Refusal> {
    let armored = signature
        .replace("\r\n", "\n")
        .trim_end()
        .replace('\n', "|");
    let input = format!("{key}\n{armored}\n{}\n", hex(canonical.as_bytes()));
    let mut host = oska_run::FakeHost::default().with_stdin(&input);
    let outcome = oska_run::run(VERIFIER, &mut host, &["policy_verify".to_string()]);
    let said = outcome.stdout.trim();
    if outcome.exit_code != 0 || outcome.panic.is_some() || !outcome.diagnostics.is_empty() {
        return Err(refuse(
            "internal",
            format!(
                "the policy verifier failed to run: {}",
                outcome.stderr.trim()
            ),
        ));
    }
    let (verdict, fingerprint) = said.split_once(' ').unwrap_or((said, ""));
    match verdict {
        "ok" => Ok(fingerprint.to_string()),
        "BadSignature" => Err(refuse(
            "bad_signature",
            "the policy does not verify: the signature does not match the policy file \
             and the key; the file or its signature changed after signing",
        )),
        "WrongKey" => Err(refuse(
            "wrong_key",
            format!(
                "the policy was signed with a different key than the policy key \
                 ({fingerprint}); check the key in --policy-key or the Oska home"
            ),
        )),
        "WrongNamespace" => Err(refuse(
            "bad_signature",
            format!("the signature is not a policy signature (its namespace is not {NAMESPACE})"),
        )),
        "key" => Err(refuse(
            "not_a_public_key",
            format!(
                "the policy key is not an `ssh-ed25519` public key line ({fingerprint}); \
                 give the `.pub` file of the signing key"
            ),
        )),
        other => Err(refuse(
            "bad_signature",
            format!("the signature file is not a valid policy signature ({other})"),
        )),
    }
}

/// Where the last accepted version of the policies of `project` signed
/// with the key `fingerprint` is kept: in the Oska home, which the
/// workspace's tools do not write, named by a hash of the fingerprint of the
/// public key that verified the policy and the signed project name. The path
/// of the policy file plays no part, so a copy of an old signed policy at
/// another path meets the same state.
fn state_file(fingerprint: &str, project: &str, home: Option<&Path>) -> Result<PathBuf, Refusal> {
    let home = home.ok_or_else(|| {
        refuse(
            "no_home",
            "cannot remember the last accepted version: neither OSKA_HOME nor a home \
             directory is set; set OSKA_HOME",
        )
    })?;
    // A fingerprint has no line feed, so the pair has one spelling.
    let digest = sha256::digest(format!("{fingerprint}\n{project}").as_bytes());
    Ok(home
        .join("policy")
        .join(format!("{}.version", hex(&digest))))
}

fn last_accepted(state: &Path) -> Result<Option<u64>, Refusal> {
    match std::fs::read_to_string(state) {
        Ok(text) => text.trim().parse().map(Some).map_err(|_| {
            refuse(
                "state",
                format!(
                    "{} does not hold a version number; remove it to forget the last accepted \
                     version",
                    state.display()
                ),
            )
        }),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(refuse(
            "state",
            format!("cannot read {}: {err}", state.display()),
        )),
    }
}

/// Write `version` to `state` through a temporary file with a name of its
/// own, then rename it into place.
fn record(state: &Path, version: u64) -> std::io::Result<()> {
    let dir = state.parent().unwrap_or(Path::new("."));
    let temporary = dir.join(format!(".version.{}.tmp", unique_suffix()));
    let written = std::fs::write(&temporary, format!("{version}\n"))
        .and_then(|()| std::fs::rename(&temporary, state));
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}

/// A name part no other process or call shares: the process id, a counter
/// and the clock.
fn unique_suffix() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        "{}-{}-{nanos}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

/// Accept `version` against the stored last accepted version: refuse a
/// lower one, and never lower the stored one. The read and the write are
/// under a lock file, so two verifies cannot interleave.
fn accept(state: &Path, version: u64) -> Result<(), Refusal> {
    let fail = |err: std::io::Error| {
        refuse(
            "state",
            format!(
                "cannot record version {version} in {}: {err}",
                state.display()
            ),
        )
    };
    // Nothing to record: no write, so an Oska home that the running tools
    // cannot write still verifies the version it already accepted.
    if last_accepted(state)? == Some(version) {
        return Ok(());
    }
    let dir = state.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(fail)?;
    let lock = state.with_extension("version.lock");
    let mut tries = 0u32;
    loop {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock)
        {
            Ok(_) => break,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists && tries < 500 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(err) => {
                return Err(refuse(
                    "state",
                    format!(
                        "cannot lock {}: {err}; remove it if no `oskac policy verify` is running",
                        lock.display()
                    ),
                ))
            }
        }
    }
    let result = (|| {
        let previous = last_accepted(state)?;
        if let Some(last) = previous.filter(|last| version < *last) {
            return Err(refuse(
                "rollback",
                format!(
                    "the policy is refused: it is signed, but its version {version} is lower \
                     than the last accepted version {last}"
                ),
            ));
        }
        if previous != Some(version) {
            record(state, version).map_err(fail)?;
        }
        Ok(())
    })();
    let _ = std::fs::remove_file(&lock);
    result
}

/// A policy whose signature and version were accepted.
pub(crate) struct Verified {
    /// The fields of the text that was verified: read the policy from
    /// these, never from the file again.
    pub(crate) policy: Policy,
    pub(crate) fingerprint: String,
    pub(crate) key_file: String,
}

/// Verify `file` as `policy verify` does, against the public key from
/// `policy_key` or the Oska home `home`, where the last accepted version is
/// kept too.
pub(crate) fn verified(
    file: &str,
    policy_key: Option<&str>,
    home: Option<&Path>,
) -> Result<Verified, Refusal> {
    let Canonical { bytes, policy } = read_policy(file)?;
    let (key, key_path) = public_key(policy_key, home)?;
    let sig_file = signature_path(file);
    let signature = std::fs::read_to_string(&sig_file).map_err(|err| {
        refuse(
            "unsigned",
            format!("the policy is not signed: cannot read {sig_file}: {err}"),
        )
    })?;
    let fingerprint = check_signature(&key, &signature, &bytes)?;
    let state = state_file(&fingerprint, &policy.project, home)?;
    accept(&state, policy.version)?;
    Ok(Verified {
        policy,
        fingerprint,
        key_file: key_path,
    })
}

fn verify(file: &str, policy_key: Option<&str>, json: bool) -> Result<(), Refusal> {
    let Verified {
        policy,
        fingerprint,
        key_file: key_path,
    } = verified(file, policy_key, self_cmd::oska_home().as_deref())?;
    let version = policy.version;
    if json {
        outln!(
            "{{\"ok\":true,\"policy\":{},\"version\":{version},\"key\":{},\"key_file\":{}}}",
            quote(file),
            quote(&fingerprint),
            quote(&key_path)
        );
    } else {
        outln!("policy verified: {file} version {version}, signed with key {fingerprint}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_canonical_form_sorts_keys_and_drops_layout() {
        let made = canonicalize(
            "{ \"version\": 7, \"project\": \"p\",\r\n \"approved\": {\"z\": [\"Net\"], \"a\": []} }",
        );
        assert_eq!(
            made.map(|made| made.bytes),
            Ok(
                "{\"approved\":{\"a\":[],\"z\":[\"Net\"]},\"project\":\"p\",\"version\":7}\n"
                    .to_string()
            )
        );
    }

    #[test]
    fn a_number_has_one_spelling() {
        assert!(canonicalize("{\"version\": 01}").is_err());
        assert!(canonicalize("{\"version\": 1e0}").is_err());
        assert!(canonicalize("{\"version\": 1, \"x\": -2}").is_err());
    }

    fn refusal(text: &str) -> String {
        canonicalize(text).err().unwrap_or_default()
    }

    #[test]
    fn a_version_of_the_wrong_type_is_refused_by_name() {
        for version in ["\"1\"", "null", "[1]", "-1", "1.5"] {
            let why = refusal(&format!("{{\"project\":\"p\",\"version\":{version}}}"));
            assert!(why.contains("`version`"), "{version}: {why}");
        }
    }

    #[test]
    fn a_number_that_is_not_whole_is_refused_by_field_name() {
        for (field, value) in [
            ("guard_base", "-1"),
            ("ceilings", "{\"HostConnect\":1.5}"),
            ("approved", "{\"wire\":[-1]}"),
            ("protected", "1e3"),
        ] {
            let why = refusal(&format!(
                "{{\"project\":\"p\",\"version\":1,\"{field}\":{value}}}"
            ));
            assert!(why.contains(&format!("`{field}`")), "{field}: {why}");
            assert!(why.contains("whole number"), "{field}: {why}");
        }
    }
}
