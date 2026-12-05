// SPDX-License-Identifier: Apache-2.0
//! `CrashHost` driven directly (#1146, spec #1140): which operations it
//! records as steps, which it passes through unrecorded, how a refused
//! operation leaves no step, and the crashes each recorded step allows.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::path::{Path, PathBuf};

use oska_run::{explore, CrashEvent, CrashHost, FakeHost, Host, Tears};

fn names(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|p| p.to_string()).collect()
}

fn host() -> CrashHost {
    CrashHost::new(FakeHost::new().with_dir("d").with_env("K", "V"))
}

#[test]
fn reads_and_queries_pass_through_and_leave_no_step() {
    let mut crash = CrashHost::new(
        FakeHost::new()
            .with_dir("d")
            .with_file("d/f", "text")
            .with_env("K", "V")
            .with_stdin("line"),
    );
    let dir = crash
        .open_root(Path::new("/d"))
        .expect("the operation succeeds");
    assert_eq!(
        crash.read_line().expect("the operation succeeds"),
        Some("line".to_string())
    );
    assert_eq!(crash.env_var("K"), Some("V".to_string()));
    assert_eq!(crash.now_millis(), 0);
    assert_eq!(crash.next_random(), FakeHost::new().next_random());
    assert_eq!(
        crash.secure_bytes(3).expect("the operation succeeds").len(),
        3
    );
    assert_eq!(
        crash
            .read_file_beneath(&dir, &names(&["f"]))
            .expect("the operation succeeds"),
        b"text"
    );
    assert_eq!(
        crash
            .list_dir_beneath(&dir, &[])
            .expect("the operation succeeds"),
        names(&["f"])
    );
    assert!(crash
        .exists_beneath(&dir, &names(&["f"]))
        .expect("the operation succeeds"));
    assert_eq!(
        crash
            .metadata_beneath(&dir, &names(&["f"]))
            .expect("the operation succeeds")
            .size,
        4
    );
    let file = crash
        .open_file_beneath(&dir, &names(&["f"]))
        .expect("the operation succeeds");
    assert!(file.is_file());
    assert!(crash
        .open_file_root(Path::new("/d/f"))
        .expect("the operation succeeds")
        .is_file());
    assert_eq!(
        crash
            .open_beneath(&dir, &[])
            .expect("the operation succeeds"),
        dir
    );
    crash
        .write_stderr("warning")
        .expect("the operation succeeds");
    assert_eq!(crash.take_output().stderr, "warning");
    assert!(crash.events().is_empty(), "{:?}", crash.events());
}

#[test]
fn the_network_is_refused_and_the_attempts_are_counted() {
    let mut crash = host();
    assert!(crash.net_connect("a.test", 1).is_err());
    assert!(crash.net_listen_loopback(2).is_err());
    assert!(crash.net_exchange_datagram("b.test", 3, b"q").is_err());
    assert_eq!(
        crash.net_attempts(),
        vec![
            "a.test:1".to_string(),
            "loopback:2".to_string(),
            "b.test:3".to_string()
        ]
    );
    assert!(crash.events().is_empty());
}

#[test]
fn every_changing_operation_is_one_step_in_the_order_it_happened() {
    let mut crash = host();
    let dir = crash
        .open_root(Path::new("/d"))
        .expect("the operation succeeds");
    crash
        .write_stdout("hello\n")
        .expect("the operation succeeds");
    crash
        .create_dir_beneath(&dir, &names(&["sub"]))
        .expect("the operation succeeds");
    crash
        .write_file_beneath(&dir, &names(&["a"]), b"A")
        .expect("the operation succeeds");
    crash
        .append_file_beneath(&dir, &names(&["a"]), b"B")
        .expect("the operation succeeds");
    crash
        .sync_file_beneath(&dir, &names(&["a"]))
        .expect("the operation succeeds");
    crash
        .rename_beneath(&dir, &names(&["a"]), &names(&["b"]))
        .expect("the operation succeeds");
    crash
        .sync_dir_beneath(&dir)
        .expect("the operation succeeds");
    crash
        .remove_file_beneath(&dir, &names(&["b"]))
        .expect("the operation succeeds");
    crash
        .remove_dir_beneath(&dir, &names(&["sub"]))
        .expect("the operation succeeds");
    let lock = crash.lock_beneath(&dir).expect("the operation succeeds");
    drop(lock);
    let root = PathBuf::from("/d");
    assert_eq!(
        crash.events(),
        &[
            CrashEvent::Print("hello\n".to_string()),
            CrashEvent::CreateDir(root.join("sub")),
            CrashEvent::Write {
                path: root.join("a"),
                bytes: b"A".to_vec()
            },
            CrashEvent::Append {
                path: root.join("a"),
                bytes: b"B".to_vec()
            },
            CrashEvent::SyncFile(root.join("a")),
            CrashEvent::Rename {
                from: root.join("a"),
                to: root.join("b")
            },
            CrashEvent::SyncDir(root.clone()),
            CrashEvent::Remove(root.join("b")),
            CrashEvent::RemoveDir(root.join("sub")),
            CrashEvent::Lock(root.join(oska_sys::LOCK_NAME)),
        ]
    );
    assert_eq!(crash.fs().syncs().len(), 2, "the inner host saw both syncs");
    assert_eq!(crash.printed(), vec!["hello".to_string()]);
}

#[test]
fn a_refused_operation_records_no_step() {
    let mut crash = host();
    let dir = crash
        .open_root(Path::new("/d"))
        .expect("the operation succeeds");
    assert!(crash.write_file_beneath(&dir, &[], b"x").is_err());
    assert!(crash
        .append_file_beneath(&dir, &names(&["no", "f"]), b"x")
        .is_err());
    assert!(crash
        .create_dir_beneath(&dir, &names(&["no", "deeper"]))
        .is_err());
    assert!(crash.sync_file_beneath(&dir, &names(&["gone"])).is_err());
    assert!(crash.remove_file_beneath(&dir, &names(&["gone"])).is_err());
    assert!(crash.remove_dir_beneath(&dir, &names(&["gone"])).is_err());
    assert!(crash
        .rename_beneath(&dir, &names(&["gone"]), &names(&["x"]))
        .is_err());
    let file = crash
        .open_file_root(Path::new("/d/f"))
        .expect("the operation succeeds");
    assert!(crash.sync_dir_beneath(&file).is_err());
    assert!(crash.lock_beneath(&file).is_err());
    assert!(crash.events().is_empty(), "{:?}", crash.events());
}

#[test]
fn a_second_lock_is_refused_and_a_rename_to_itself_is_no_step() {
    let mut crash = CrashHost::new(FakeHost::new().with_file("d/f", "x"));
    let dir = crash
        .open_root(Path::new("/d"))
        .expect("the operation succeeds");
    let held = crash.lock_beneath(&dir).expect("the operation succeeds");
    assert!(crash.lock_beneath(&dir).is_err());
    drop(held);
    let before = crash.events().len();
    crash
        .rename_beneath(&dir, &names(&["f"]), &names(&["f"]))
        .expect("the operation succeeds");
    assert_eq!(
        crash.events().len(),
        before,
        "a rename to itself changes nothing"
    );
}

#[test]
fn each_step_describes_itself_in_a_line() {
    let p = |s: &str| PathBuf::from(s);
    let cases = [
        (CrashEvent::Print("hi\n\n".to_string()), "print \"hi\""),
        (
            CrashEvent::Write {
                path: p("/d/a"),
                bytes: vec![1, 2, 3],
            },
            "write /d/a (3 bytes)",
        ),
        (
            CrashEvent::Append {
                path: p("/d/a"),
                bytes: vec![1],
            },
            "append /d/a (1 bytes)",
        ),
        (CrashEvent::CreateDir(p("/d/s")), "create_dir /d/s"),
        (CrashEvent::Remove(p("/d/a")), "remove_file /d/a"),
        (CrashEvent::RemoveDir(p("/d/s")), "remove_dir /d/s"),
        (
            CrashEvent::Rename {
                from: p("/d/a"),
                to: p("/d/b"),
            },
            "rename /d/a to /d/b",
        ),
        (CrashEvent::SyncFile(p("/d/a")), "sync file /d/a"),
        (CrashEvent::SyncDir(p("/d")), "sync dir /d"),
        (CrashEvent::Lock(p("/d/.lock")), "lock /d/.lock"),
    ];
    for (event, line) in cases {
        assert_eq!(event.describe(), line);
    }
}

/// The distinct files `d/f` may hold across every crash of `run`.
fn outcomes(
    start: FakeHost,
    tears: Tears,
    run: impl FnOnce(&mut CrashHost),
) -> (usize, Vec<Option<String>>) {
    let mut seen = Vec::new();
    let count = explore(start, tears, run, |crash| {
        let held = crash.fs.file("d/f").map(str::to_string);
        if !seen.contains(&held) {
            seen.push(held);
        }
    });
    seen.sort();
    (count, seen)
}

fn write_f(crash: &mut CrashHost, contents: &[u8]) {
    let dir = crash
        .open_root(Path::new("/d"))
        .expect("the operation succeeds");
    crash
        .write_file_beneath(&dir, &names(&["f"]), contents)
        .expect("the operation succeeds");
}

#[test]
fn tears_none_keeps_a_write_whole_or_drops_it() {
    let (_, seen) = outcomes(FakeHost::new().with_dir("d"), Tears::None, |c| {
        write_f(c, b"abcd")
    });
    assert_eq!(
        seen,
        vec![None, Some("".to_string()), Some("abcd".to_string())]
    );
}

#[test]
fn tears_half_adds_the_first_half_and_a_one_byte_write_has_none() {
    let (_, seen) = outcomes(FakeHost::new().with_dir("d"), Tears::Half, |c| {
        write_f(c, b"abcd")
    });
    assert_eq!(
        seen,
        vec![
            None,
            Some("".to_string()),
            Some("ab".to_string()),
            Some("abcd".to_string())
        ]
    );
    let (_, one) = outcomes(FakeHost::new().with_dir("d"), Tears::Half, |c| {
        write_f(c, b"a")
    });
    assert_eq!(one, vec![None, Some("".to_string()), Some("a".to_string())]);
}

#[test]
fn tears_every_adds_each_proper_prefix() {
    let (_, seen) = outcomes(FakeHost::new().with_dir("d"), Tears::Every, |c| {
        write_f(c, b"abc")
    });
    assert_eq!(
        seen,
        vec![
            None,
            Some("".to_string()),
            Some("a".to_string()),
            Some("ab".to_string()),
            Some("abc".to_string())
        ]
    );
}

#[test]
fn a_synced_write_is_never_torn_and_a_sync_discards_the_pending_data() {
    let (_, seen) = outcomes(FakeHost::new().with_dir("d"), Tears::Every, |c| {
        let dir = c
            .open_root(Path::new("/d"))
            .expect("the operation succeeds");
        write_f(c, b"abc");
        c.sync_file_beneath(&dir, &names(&["f"]))
            .expect("the operation succeeds");
    });
    // The name appears at once but with no bytes before the sync, and
    // the whole write after it.
    assert!(seen.contains(&Some("abc".to_string())));
    assert!(seen.contains(&Some("".to_string())));
    let mut after = Vec::new();
    let mut host = host();
    let dir = host
        .open_root(Path::new("/d"))
        .expect("the operation succeeds");
    host.write_file_beneath(&dir, &names(&["f"]), b"abc")
        .expect("the operation succeeds");
    host.sync_file_beneath(&dir, &names(&["f"]))
        .expect("the operation succeeds");
    let recording = host.into_recording();
    let last = recording.events().len();
    recording.for_each_crash(Tears::Every, |crash| {
        if crash.after == last {
            after.push(crash.fs.file("d/f").map(str::to_string));
        }
    });
    assert_eq!(after, vec![Some("abc".to_string())]);
}

#[test]
fn a_crash_describes_its_step_and_what_it_kept_and_tore() {
    let mut host = host();
    let dir = host
        .open_root(Path::new("/d"))
        .expect("the operation succeeds");
    host.write_file_beneath(&dir, &names(&["f"]), b"abcd")
        .expect("the operation succeeds");
    let recording = host.into_recording();
    let mut lines = Vec::new();
    let count = recording.for_each_crash(Tears::Half, |crash| lines.push(crash.describe()));
    assert_eq!(count, lines.len());
    assert!(lines[0].starts_with("crash after step 0 (none): kept 0 of 0 unsynced writes"));
    // A path joined from names uses the platform separator, so compare with `/`.
    assert!(
        lines.iter().any(|l| {
            let l = l.replace('\\', "/");
            l.contains("write /d/f (4 bytes)") && l.contains("the next torn to 2 bytes")
        }),
        "{lines:#?}"
    );
    assert!(lines.iter().all(|l| l.contains("unsynced name changes")));
}

#[test]
fn a_removed_file_comes_back_until_the_directory_is_synced() {
    let start = FakeHost::new().with_file("d/f", "x");
    let (_, seen) = outcomes(start.clone_world(), Tears::None, |c| {
        let dir = c
            .open_root(Path::new("/d"))
            .expect("the operation succeeds");
        c.remove_file_beneath(&dir, &names(&["f"]))
            .expect("the operation succeeds");
    });
    assert_eq!(seen, vec![None, Some("x".to_string())]);
    let (_, synced) = outcomes(start, Tears::None, |c| {
        let dir = c
            .open_root(Path::new("/d"))
            .expect("the operation succeeds");
        c.remove_file_beneath(&dir, &names(&["f"]))
            .expect("the operation succeeds");
        c.sync_dir_beneath(&dir).expect("the operation succeeds");
        c.write_stdout("done\n").expect("the operation succeeds");
    });
    assert!(synced.contains(&None) && synced.contains(&Some("x".to_string())));
}

trait CloneWorld {
    fn clone_world(&self) -> FakeHost;
}

impl CloneWorld for FakeHost {
    fn clone_world(&self) -> FakeHost {
        FakeHost::from_world(self.world())
    }
}

#[test]
fn a_removed_directory_comes_back_until_its_parent_is_synced() {
    let mut host = CrashHost::new(FakeHost::new().with_dir("d/sub"));
    let dir = host
        .open_root(Path::new("/d"))
        .expect("the operation succeeds");
    host.remove_dir_beneath(&dir, &names(&["sub"]))
        .expect("the operation succeeds");
    let recording = host.into_recording();
    let (mut gone, mut back) = (false, false);
    recording.for_each_crash(Tears::None, |crash| {
        if crash.after == 1 {
            let listing = crash.fs.world().dirs.contains(Path::new("/d/sub"));
            gone |= !listing;
            back |= listing;
        }
    });
    assert!(gone && back, "both outcomes after an unsynced remove_dir");
}

#[test]
fn a_crash_after_a_rename_over_a_synced_name_keeps_one_of_the_two_files() {
    let start = FakeHost::new()
        .with_file("d/old", "OLD")
        .with_file("d/new", "NEW");
    let mut host = CrashHost::new(start);
    let dir = host
        .open_root(Path::new("/d"))
        .expect("the operation succeeds");
    host.rename_beneath(&dir, &names(&["new"]), &names(&["old"]))
        .expect("the operation succeeds");
    let recording = host.into_recording();
    let mut states = Vec::new();
    recording.for_each_crash(Tears::None, |crash| {
        if crash.after == 1 {
            states.push((
                crash.fs.file("d/old").map(str::to_string),
                crash.fs.file("d/new").map(str::to_string),
            ));
        }
    });
    states.sort();
    assert_eq!(
        states,
        vec![
            (Some("NEW".to_string()), None),
            (Some("OLD".to_string()), Some("NEW".to_string())),
        ]
    );
}

#[test]
fn a_lock_file_survives_as_an_empty_file_and_is_the_only_step() {
    let mut host = host();
    let dir = host
        .open_root(Path::new("/d"))
        .expect("the operation succeeds");
    drop(host.lock_beneath(&dir).expect("the operation succeeds"));
    let recording = host.into_recording();
    assert_eq!(recording.events().len(), 1);
    let mut kept = Vec::new();
    recording.for_each_crash(Tears::Every, |crash| {
        if crash.after == 1 {
            kept.push(
                crash
                    .fs
                    .file(&format!("d/{}", oska_sys::LOCK_NAME))
                    .map(str::to_string),
            );
        }
    });
    assert_eq!(kept, vec![Some(String::new())]);
}

#[test]
fn unsynced_appends_keep_a_prefix_of_the_log_in_order() {
    let mut host = host();
    let dir = host
        .open_root(Path::new("/d"))
        .expect("the operation succeeds");
    host.append_file_beneath(&dir, &names(&["log"]), b"one")
        .expect("the operation succeeds");
    host.append_file_beneath(&dir, &names(&["log"]), b"two")
        .expect("the operation succeeds");
    let recording = host.into_recording();
    let mut logs = Vec::new();
    recording.for_each_crash(Tears::None, |crash| {
        if crash.after == 2 {
            logs.push(crash.fs.file("d/log").map(str::to_string));
        }
    });
    logs.sort();
    assert_eq!(
        logs,
        vec![
            Some("".to_string()),
            Some("one".to_string()),
            Some("onetwo".to_string())
        ]
    );
}
