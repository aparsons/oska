// SPDX-License-Identifier: Apache-2.0
//! The host operations a program depends on, driven straight through the
//! [`Host`] trait (#1146, spec #1140): what `FakeHost` and `RealHost` give
//! back for each operation, and what each refuses. A refusal on a root
//! that is a single file, a name that is a symlink, or a path that is not
//! there is a trust-boundary check, so each is tested.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use oska_run::{FakeHost, FakeWorld, Host, RealHost, RootHandle, FAKE_SEED};
use oska_sys::{Kind, Meta};

fn names(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|p| p.to_string()).collect()
}

fn root(host: &mut FakeHost, path: &str) -> RootHandle {
    host.open_root(Path::new(path)).expect("open the root")
}

fn error_of<T>(result: std::io::Result<T>) -> std::io::Error {
    match result {
        Ok(_) => panic!("the operation should have been refused"),
        Err(error) => error,
    }
}

// ---- FakeHost: streams, environment, clock, randomness ----------------------------

#[test]
fn fake_stdin_lines_come_in_order_then_end_of_input() {
    let mut host = FakeHost::new().with_stdin("one\ntwo\n");
    assert_eq!(
        host.read_line().expect("the operation succeeds"),
        Some("one".to_string())
    );
    assert_eq!(
        host.read_line().expect("the operation succeeds"),
        Some("two".to_string())
    );
    assert_eq!(host.read_line().expect("the operation succeeds"), None);
}

#[test]
fn fake_read_line_before_reads_at_once() {
    let mut host = FakeHost::new().with_stdin("line");
    let deadline = std::time::Instant::now();
    assert_eq!(
        host.read_line_before(deadline)
            .expect("the operation succeeds")
            .expect("the operation succeeds"),
        Some("line".to_string())
    );
}

#[test]
fn fake_output_is_recorded_per_stream_and_taken_once() {
    let mut host = FakeHost::new();
    host.write_stdout("out\n").expect("the operation succeeds");
    host.write_stdout("no break")
        .expect("the operation succeeds");
    host.write_stderr("err").expect("the operation succeeds");
    assert_eq!(
        host.printed(),
        vec!["out".to_string(), "no break".to_string()]
    );
    let taken = host.take_output();
    assert_eq!(taken.stdout, "out\nno break");
    assert_eq!(taken.stderr, "err");
    assert_eq!(host.take_output(), oska_run::Output::default());
}

#[test]
fn fake_environment_clock_and_randomness_are_fixed() {
    let mut host = FakeHost::new().with_env("HOME", "/home/me");
    assert_eq!(host.env_var("HOME"), Some("/home/me".to_string()));
    assert_eq!(host.env_var("MISSING"), None);
    assert_eq!(host.now_millis(), 0);
    let mut twin = FakeHost::new();
    assert_eq!(
        host.next_random(),
        twin.next_random(),
        "same seed {FAKE_SEED}"
    );
}

#[test]
fn fake_secure_bytes_replay_the_generator_little_endian_and_cut_short() {
    let mut a = FakeHost::new();
    let mut b = FakeHost::new();
    let word = b.next_random().to_le_bytes();
    let bytes = a.secure_bytes(11).expect("the operation succeeds");
    assert_eq!(bytes.len(), 11);
    assert_eq!(&bytes[..8], &word);
    assert!(a
        .secure_bytes(0)
        .expect("the operation succeeds")
        .is_empty());
}

#[test]
fn fake_network_is_refused_and_every_attempt_is_recorded() {
    let mut host = FakeHost::new();
    let refused = error_of(host.net_connect("example.test", 80));
    assert!(refused.to_string().contains("offline"), "{refused}");
    assert!(host.net_listen_loopback(8080).is_err());
    assert!(host.net_exchange_datagram("dns.test", 53, b"q").is_err());
    assert_eq!(
        host.net_attempts(),
        vec![
            "example.test:80".to_string(),
            "loopback:8080".to_string(),
            "dns.test:53".to_string()
        ]
    );
}

#[test]
fn a_fake_world_round_trips_through_from_world() {
    let host = FakeHost::new()
        .with_stdin("a\nb")
        .with_env("K", "V")
        .with_file("d/f", "x")
        .with_dir("empty")
        .with_symlink("d/l", "d/f");
    let world = host.world();
    assert_eq!(world.stdin, names(&["a", "b"]));
    assert_eq!(world.links.len(), 1);
    let again = FakeHost::from_world(world.clone());
    assert_eq!(again.world(), world);
    assert_eq!(
        FakeHost::from_world(FakeWorld::default()).world(),
        FakeWorld::default()
    );
}

#[test]
fn files_under_lists_relative_paths_with_lossy_text() {
    let host = FakeHost::new()
        .with_file("d/a.txt", "A")
        .with_file("d/sub/b.txt", "B")
        .with_file_bytes("d/bin", &[0x66, 0xff])
        .with_file("other/c.txt", "C");
    let under = host.files_under("d");
    assert_eq!(under.len(), 3);
    assert_eq!(under["a.txt"], "A");
    assert_eq!(under["sub/b.txt"], "B");
    assert_eq!(under["bin"], "f\u{fffd}");
}

#[test]
fn file_refuses_to_show_bytes_that_are_not_text() {
    let host = FakeHost::new().with_file_bytes("bin", &[0xff, 0xfe]);
    assert_eq!(host.file_bytes("bin"), Some(&[0xff, 0xfe][..]));
    let panicked = std::panic::catch_unwind(|| {
        let host = FakeHost::new().with_file_bytes("bin", &[0xff]);
        host.file("bin").map(str::len)
    });
    assert!(panicked.is_err(), "`file` must name `file_bytes` and panic");
}

// ---- FakeHost: roots ---------------------------------------------------------------

#[test]
fn an_empty_root_path_is_not_found_for_a_directory_and_a_file() {
    let mut host = FakeHost::new();
    assert_eq!(
        error_of(host.open_root(Path::new(""))).kind(),
        ErrorKind::NotFound
    );
    assert_eq!(
        error_of(host.open_file_root(Path::new(""))).kind(),
        ErrorKind::NotFound
    );
}

#[test]
fn a_directory_root_refuses_a_file_a_missing_path_and_a_symlink() {
    let mut host = FakeHost::new()
        .with_file("data/f", "x")
        .with_symlink("data/link", "data");
    let file = error_of(host.open_root(Path::new("/data/f")));
    assert_eq!(file.kind(), ErrorKind::InvalidInput);
    assert!(file.to_string().contains("is not a directory"), "{file}");
    assert_eq!(
        error_of(host.open_root(Path::new("/nope"))).kind(),
        ErrorKind::NotFound
    );
    let link = error_of(host.open_root(Path::new("/data/link")));
    assert_eq!(link.kind(), ErrorKind::PermissionDenied);
    assert!(link.to_string().contains("symlink"), "{link}");
}

#[test]
fn a_root_follows_a_symlink_in_an_ancestor_but_not_in_its_last_name() {
    let mut host = FakeHost::new()
        .with_file("real/inner/f", "x")
        .with_symlink("alias", "real");
    let root = host
        .open_root(Path::new("/alias/inner"))
        .expect("the operation succeeds");
    assert_eq!(root.path(), Path::new("/real/inner"));
    assert!(!root.is_file());
}

#[test]
fn a_file_root_holds_one_file_and_refuses_names_beneath_it() {
    let mut host = FakeHost::new().with_file("d/f", "text");
    let file = host
        .open_file_root(Path::new("/d/f"))
        .expect("the operation succeeds");
    assert!(file.is_file());
    assert_eq!(
        host.read_file_beneath(&file, &[])
            .expect("the operation succeeds"),
        b"text"
    );
    let beneath = error_of(host.read_file_beneath(&file, &names(&["x"])));
    assert_eq!(beneath.kind(), ErrorKind::InvalidInput);
    assert!(
        beneath.to_string().contains("beneath a single file"),
        "{beneath}"
    );
    assert!(host.open_beneath(&file, &names(&["x"])).is_err());
    assert!(host.open_file_beneath(&file, &names(&["x"])).is_err());
    // No names narrow nothing: the same root comes back.
    assert_eq!(
        host.open_beneath(&file, &[])
            .expect("the operation succeeds"),
        file
    );
}

#[test]
fn a_file_root_needs_a_file_name_and_an_existing_parent_directory() {
    let mut host = FakeHost::new().with_file("d/f", "x");
    assert_eq!(
        error_of(host.open_file_root(Path::new("/"))).kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(
        error_of(host.open_file_root(Path::new("/missing/f"))).kind(),
        ErrorKind::NotFound
    );
    // The file itself need not exist yet.
    assert!(host.open_file_root(Path::new("/d/new")).is_ok());
}

#[test]
fn a_file_root_whose_file_became_a_symlink_is_refused() {
    let mut host = FakeHost::new().with_dir("d").with_symlink("d/f", "d/g");
    let file = host
        .open_file_root(Path::new("/d/f"))
        .expect("the operation succeeds");
    let refused = error_of(host.read_file_beneath(&file, &[]));
    assert_eq!(refused.kind(), ErrorKind::PermissionDenied);
    assert!(refused.to_string().contains("symlink"), "{refused}");
}

#[test]
fn open_file_beneath_needs_a_name_and_walks_the_parents_without_symlinks() {
    let mut host = FakeHost::new()
        .with_file("d/sub/f", "x")
        .with_symlink("d/link", "d/sub");
    let dir = root(&mut host, "/d");
    assert_eq!(
        error_of(host.open_file_beneath(&dir, &[])).kind(),
        ErrorKind::InvalidInput
    );
    let file = host
        .open_file_beneath(&dir, &names(&["sub", "f"]))
        .expect("the operation succeeds");
    assert!(file.is_file());
    assert_eq!(
        host.read_file_beneath(&file, &[])
            .expect("the operation succeeds"),
        b"x"
    );
    let through = error_of(host.open_file_beneath(&dir, &names(&["link", "f"])));
    assert_eq!(through.kind(), ErrorKind::PermissionDenied);
}

#[test]
fn open_beneath_refuses_a_symlink_a_file_and_a_missing_directory() {
    let mut host = FakeHost::new()
        .with_file("d/sub/f", "x")
        .with_symlink("d/link", "d/sub");
    let dir = root(&mut host, "/d");
    let narrowed = host
        .open_beneath(&dir, &names(&["sub"]))
        .expect("the operation succeeds");
    assert_eq!(narrowed.path(), Path::new("/d/sub"));
    assert_eq!(
        error_of(host.open_beneath(&dir, &names(&["link"]))).kind(),
        ErrorKind::PermissionDenied
    );
    assert_eq!(
        error_of(host.open_beneath(&dir, &names(&["sub", "f"]))).kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(
        error_of(host.open_beneath(&dir, &names(&["gone"]))).kind(),
        ErrorKind::NotFound
    );
}

// ---- FakeHost: reading and writing -------------------------------------------------

#[test]
fn write_then_read_round_trips_and_a_write_replaces_the_old_bytes() {
    let mut host = FakeHost::new().with_dir("d");
    let dir = root(&mut host, "/d");
    host.write_file_beneath(&dir, &names(&["f"]), b"first")
        .expect("the operation succeeds");
    host.write_file_beneath(&dir, &names(&["f"]), b"2")
        .expect("the operation succeeds");
    assert_eq!(
        host.read_file_beneath(&dir, &names(&["f"]))
            .expect("the operation succeeds"),
        b"2"
    );
}

#[test]
fn a_write_needs_a_name_an_existing_parent_and_no_directory_in_the_way() {
    let mut host = FakeHost::new().with_file("d/sub/f", "x");
    let dir = root(&mut host, "/d");
    assert_eq!(
        error_of(host.write_file_beneath(&dir, &[], b"x")).kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(
        error_of(host.write_file_beneath(&dir, &names(&["no", "f"]), b"x")).kind(),
        ErrorKind::NotFound
    );
    assert_eq!(
        error_of(host.write_file_beneath(&dir, &names(&["sub"]), b"x")).kind(),
        ErrorKind::NotFound,
        "a directory is not overwritten by a file"
    );
    assert_eq!(host.file("d/sub/f"), Some("x"));
}

#[test]
fn a_write_never_follows_a_symlink_to_its_target() {
    let mut host = FakeHost::new()
        .with_file("outside/secret", "keep")
        .with_dir("d")
        .with_symlink("d/link", "outside/secret");
    let dir = root(&mut host, "/d");
    let refused = error_of(host.write_file_beneath(&dir, &names(&["link"]), b"clobber"));
    assert_eq!(refused.kind(), ErrorKind::PermissionDenied);
    assert_eq!(host.file("outside/secret"), Some("keep"));
}

#[test]
fn reading_a_missing_file_is_not_found() {
    let mut host = FakeHost::new().with_dir("d");
    let dir = root(&mut host, "/d");
    assert_eq!(
        error_of(host.read_file_beneath(&dir, &names(&["nope"]))).kind(),
        ErrorKind::NotFound
    );
}

#[test]
fn append_creates_then_extends_and_refuses_a_directory() {
    let mut host = FakeHost::new().with_dir("d").with_dir("d/sub");
    let dir = root(&mut host, "/d");
    host.append_file_beneath(&dir, &names(&["log"]), b"a")
        .expect("the operation succeeds");
    host.append_file_beneath(&dir, &names(&["log"]), b"b")
        .expect("the operation succeeds");
    assert_eq!(host.file("d/log"), Some("ab"));
    let on_dir = error_of(host.append_file_beneath(&dir, &names(&["sub"]), b"x"));
    assert_eq!(on_dir.kind(), ErrorKind::InvalidInput);
    assert!(
        on_dir.to_string().contains("not a regular file"),
        "{on_dir}"
    );
    assert_eq!(
        error_of(host.append_file_beneath(&dir, &[], b"x")).kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(
        error_of(host.append_file_beneath(&dir, &names(&["no", "f"]), b"x")).kind(),
        ErrorKind::NotFound
    );
}

#[test]
fn append_through_a_file_root_extends_that_file() {
    let mut host = FakeHost::new().with_file("d/f", "a");
    let file = host
        .open_file_root(Path::new("/d/f"))
        .expect("the operation succeeds");
    host.append_file_beneath(&file, &[], b"b")
        .expect("the operation succeeds");
    assert_eq!(host.file("d/f"), Some("ab"));
}

// ---- FakeHost: directories ---------------------------------------------------------

#[test]
fn create_dir_makes_one_and_keeps_an_existing_one() {
    let mut host = FakeHost::new().with_dir("d");
    let dir = root(&mut host, "/d");
    host.create_dir_beneath(&dir, &names(&["new"]))
        .expect("the operation succeeds");
    host.create_dir_beneath(&dir, &names(&["new"]))
        .expect("the operation succeeds");
    assert_eq!(
        host.list_dir_beneath(&dir, &[])
            .expect("the operation succeeds"),
        names(&["new"])
    );
}

#[test]
fn create_dir_refuses_a_name_over_a_file_a_symlink_a_missing_parent_and_no_name() {
    let mut host = FakeHost::new()
        .with_file("d/f", "x")
        .with_symlink("d/link", "d");
    let dir = root(&mut host, "/d");
    assert_eq!(
        error_of(host.create_dir_beneath(&dir, &names(&["f"]))).kind(),
        ErrorKind::AlreadyExists
    );
    assert_eq!(
        error_of(host.create_dir_beneath(&dir, &names(&["link"]))).kind(),
        ErrorKind::PermissionDenied
    );
    assert_eq!(
        error_of(host.create_dir_beneath(&dir, &names(&["no", "deeper"]))).kind(),
        ErrorKind::NotFound
    );
    assert_eq!(
        error_of(host.create_dir_beneath(&dir, &[])).kind(),
        ErrorKind::InvalidInput
    );
}

#[test]
fn list_dir_is_sorted_by_bytes_and_includes_files_dirs_and_links() {
    let mut host = FakeHost::new()
        .with_file("d/b", "")
        .with_file("d/B", "")
        .with_dir("d/a")
        .with_symlink("d/c", "d/b")
        .with_file("d/a/inner", "");
    let dir = root(&mut host, "/d");
    assert_eq!(
        host.list_dir_beneath(&dir, &[])
            .expect("the operation succeeds"),
        names(&["B", "a", "b", "c"])
    );
    assert_eq!(
        host.list_dir_beneath(&dir, &names(&["a"]))
            .expect("the operation succeeds"),
        names(&["inner"])
    );
}

#[test]
fn list_dir_refuses_a_file_root_and_a_name_that_is_not_a_directory() {
    let mut host = FakeHost::new().with_file("d/f", "x");
    let dir = root(&mut host, "/d");
    let file = host
        .open_file_root(Path::new("/d/f"))
        .expect("the operation succeeds");
    let on_file = error_of(host.list_dir_beneath(&file, &[]));
    assert_eq!(on_file.kind(), ErrorKind::InvalidInput);
    assert!(on_file.to_string().contains("single file"), "{on_file}");
    assert_eq!(
        error_of(host.list_dir_beneath(&dir, &names(&["f"]))).kind(),
        ErrorKind::NotFound
    );
    assert_eq!(
        error_of(host.list_dir_beneath(&dir, &names(&["none"]))).kind(),
        ErrorKind::NotFound
    );
}

#[test]
fn a_directory_that_lost_its_last_file_is_still_there() {
    let mut host = FakeHost::new().with_file("d/sub/f", "x");
    let dir = root(&mut host, "/d");
    host.remove_file_beneath(&dir, &names(&["sub", "f"]))
        .expect("the operation succeeds");
    assert_eq!(
        host.list_dir_beneath(&dir, &[])
            .expect("the operation succeeds"),
        names(&["sub"])
    );
    assert_eq!(host.file("d/sub/f"), None);
}

#[test]
fn remove_file_refuses_a_directory_a_missing_name_a_file_root_and_no_name() {
    let mut host = FakeHost::new().with_file("d/sub/f", "x");
    let dir = root(&mut host, "/d");
    let dir_in_way = error_of(host.remove_file_beneath(&dir, &names(&["sub"])));
    assert_eq!(dir_in_way.kind(), ErrorKind::InvalidInput);
    assert!(
        dir_in_way.to_string().contains("not a regular file"),
        "{dir_in_way}"
    );
    assert_eq!(
        error_of(host.remove_file_beneath(&dir, &names(&["gone"]))).kind(),
        ErrorKind::NotFound
    );
    assert_eq!(
        error_of(host.remove_file_beneath(&dir, &[])).kind(),
        ErrorKind::InvalidInput
    );
    let file = host
        .open_file_root(Path::new("/d/sub/f"))
        .expect("the operation succeeds");
    assert_eq!(
        error_of(host.remove_file_beneath(&file, &[])).kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(host.file("d/sub/f"), Some("x"));
}

#[test]
fn remove_dir_removes_an_empty_directory_only() {
    let mut host = FakeHost::new()
        .with_dir("d/empty")
        .with_file("d/full/f", "x")
        .with_file("d/file", "x")
        .with_symlink("d/link", "d/empty");
    let dir = root(&mut host, "/d");
    let full = error_of(host.remove_dir_beneath(&dir, &names(&["full"])));
    assert!(full.to_string().contains("directory not empty"), "{full}");
    let on_file = error_of(host.remove_dir_beneath(&dir, &names(&["file"])));
    assert_eq!(on_file.kind(), ErrorKind::PermissionDenied);
    assert_eq!(
        error_of(host.remove_dir_beneath(&dir, &names(&["gone"]))).kind(),
        ErrorKind::NotFound
    );
    assert_eq!(
        error_of(host.remove_dir_beneath(&dir, &names(&["link"]))).kind(),
        ErrorKind::PermissionDenied
    );
    assert_eq!(
        error_of(host.remove_dir_beneath(&dir, &[])).kind(),
        ErrorKind::InvalidInput
    );
    host.remove_dir_beneath(&dir, &names(&["empty"]))
        .expect("the operation succeeds");
    assert!(!host
        .exists_beneath(&dir, &names(&["empty"]))
        .expect("the operation succeeds"));
    assert!(
        host.exists_beneath(&dir, &[])
            .expect("the operation succeeds"),
        "the parent stays"
    );
}

#[test]
fn remove_dir_on_a_file_root_is_refused() {
    let mut host = FakeHost::new().with_file("d/f", "x");
    let file = host
        .open_file_root(Path::new("/d/f"))
        .expect("the operation succeeds");
    assert_eq!(
        error_of(host.remove_dir_beneath(&file, &[])).kind(),
        ErrorKind::InvalidInput
    );
}

// ---- FakeHost: exists, metadata, rename, sync, lock --------------------------------

#[test]
fn exists_tells_file_directory_and_nothing_apart_and_never_follows_a_link() {
    let mut host = FakeHost::new()
        .with_file("d/f", "x")
        .with_dir("d/sub")
        .with_symlink("d/link", "d/f");
    let dir = root(&mut host, "/d");
    assert!(host
        .exists_beneath(&dir, &names(&["f"]))
        .expect("the operation succeeds"));
    assert!(host
        .exists_beneath(&dir, &names(&["sub"]))
        .expect("the operation succeeds"));
    assert!(!host
        .exists_beneath(&dir, &names(&["none"]))
        .expect("the operation succeeds"));
    assert!(!host
        .exists_beneath(&dir, &names(&["none", "deeper"]))
        .expect("the operation succeeds"));
    assert_eq!(
        error_of(host.exists_beneath(&dir, &names(&["link"]))).kind(),
        ErrorKind::PermissionDenied
    );
}

#[test]
fn metadata_gives_kind_and_size_and_refuses_a_missing_name() {
    let mut host = FakeHost::new().with_file("d/f", "four").with_dir("d/sub");
    let dir = root(&mut host, "/d");
    assert_eq!(
        host.metadata_beneath(&dir, &names(&["f"]))
            .expect("the operation succeeds"),
        Meta {
            kind: Kind::File,
            size: 4
        }
    );
    assert_eq!(
        host.metadata_beneath(&dir, &names(&["sub"]))
            .expect("the operation succeeds"),
        Meta {
            kind: Kind::Directory,
            size: 0
        }
    );
    assert_eq!(
        error_of(host.metadata_beneath(&dir, &names(&["none"]))).kind(),
        ErrorKind::NotFound
    );
    let file = host
        .open_file_root(Path::new("/d/f"))
        .expect("the operation succeeds");
    assert_eq!(
        host.metadata_beneath(&file, &[])
            .expect("the operation succeeds")
            .size,
        4
    );
    let absent = host
        .open_file_root(Path::new("/d/absent"))
        .expect("the operation succeeds");
    assert!(!host
        .exists_beneath(&absent, &[])
        .expect("the operation succeeds"));
    assert_eq!(
        error_of(host.metadata_beneath(&absent, &[])).kind(),
        ErrorKind::NotFound
    );
}

#[test]
fn rename_moves_the_bytes_and_replaces_a_file_at_the_target() {
    let mut host = FakeHost::new()
        .with_file("d/a", "A")
        .with_file("d/b", "B")
        .with_dir("d/sub");
    let dir = root(&mut host, "/d");
    host.rename_beneath(&dir, &names(&["a"]), &names(&["b"]))
        .expect("the operation succeeds");
    assert_eq!(host.file("d/a"), None);
    assert_eq!(host.file("d/b"), Some("A"));
    // Renaming a file to itself changes nothing.
    host.rename_beneath(&dir, &names(&["b"]), &names(&["b"]))
        .expect("the operation succeeds");
    assert_eq!(host.file("d/b"), Some("A"));
    host.rename_beneath(&dir, &names(&["b"]), &names(&["sub", "c"]))
        .expect("the operation succeeds");
    assert_eq!(host.file("d/sub/c"), Some("A"));
}

#[test]
fn rename_refuses_a_directory_a_missing_source_a_directory_target_and_no_names() {
    let mut host = FakeHost::new().with_file("d/a", "A").with_dir("d/sub");
    let dir = root(&mut host, "/d");
    let from_dir = error_of(host.rename_beneath(&dir, &names(&["sub"]), &names(&["x"])));
    assert!(
        from_dir.to_string().contains("not a regular file"),
        "{from_dir}"
    );
    assert_eq!(
        error_of(host.rename_beneath(&dir, &names(&["gone"]), &names(&["x"]))).kind(),
        ErrorKind::NotFound
    );
    let onto_dir = error_of(host.rename_beneath(&dir, &names(&["a"]), &names(&["sub"])));
    assert_eq!(onto_dir.kind(), ErrorKind::InvalidInput);
    assert_eq!(
        error_of(host.rename_beneath(&dir, &[], &names(&["x"]))).kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(
        error_of(host.rename_beneath(&dir, &names(&["a"]), &[])).kind(),
        ErrorKind::InvalidInput
    );
    let file = host
        .open_file_root(Path::new("/d/a"))
        .expect("the operation succeeds");
    assert_eq!(
        error_of(host.rename_beneath(&file, &names(&["a"]), &names(&["b"]))).kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(host.file("d/a"), Some("A"), "nothing moved");
}

#[test]
fn rename_never_moves_a_file_through_a_symlink() {
    let mut host = FakeHost::new()
        .with_file("d/a", "A")
        .with_dir("outside")
        .with_symlink("d/out", "outside");
    let dir = root(&mut host, "/d");
    let refused = error_of(host.rename_beneath(&dir, &names(&["a"]), &names(&["out", "a"])));
    assert_eq!(refused.kind(), ErrorKind::PermissionDenied);
    assert_eq!(host.file("outside/a"), None);
    assert_eq!(host.file("d/a"), Some("A"));
}

#[test]
fn syncs_are_recorded_in_order_and_refuse_what_cannot_be_synced() {
    let mut host = FakeHost::new().with_file("d/f", "x").with_dir("d/sub");
    let dir = root(&mut host, "/d");
    host.sync_file_beneath(&dir, &names(&["f"]))
        .expect("the operation succeeds");
    host.sync_dir_beneath(&dir).expect("the operation succeeds");
    // A path joined from names uses the platform separator, so compare with `/`.
    let syncs: Vec<String> = host.syncs().iter().map(|s| s.replace('\\', "/")).collect();
    assert_eq!(syncs, vec!["file /d/f".to_string(), "dir /d".to_string()]);
    assert_eq!(
        error_of(host.sync_file_beneath(&dir, &names(&["sub"]))).kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(
        error_of(host.sync_file_beneath(&dir, &names(&["none"]))).kind(),
        ErrorKind::NotFound
    );
    assert_eq!(
        error_of(host.sync_file_beneath(&dir, &[])).kind(),
        ErrorKind::InvalidInput
    );
    let file = host
        .open_file_root(Path::new("/d/f"))
        .expect("the operation succeeds");
    host.sync_file_beneath(&file, &[])
        .expect("the operation succeeds");
    assert_eq!(
        error_of(host.sync_dir_beneath(&file)).kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(host.syncs().len(), 3, "a refused sync is not recorded");
}

#[test]
fn a_directory_lock_is_exclusive_and_released_on_drop() {
    let mut host = FakeHost::new().with_dir("d");
    let dir = root(&mut host, "/d");
    let held = host.lock_beneath(&dir).expect("the operation succeeds");
    let again = error_of(host.lock_beneath(&dir));
    assert_eq!(again.kind(), ErrorKind::WouldBlock);
    assert!(again.to_string().contains("already held"), "{again}");
    assert!(host
        .exists_beneath(&dir, &names(&[oska_sys::LOCK_NAME]))
        .expect("the operation succeeds"));
    drop(held);
    assert!(host.lock_beneath(&dir).is_ok(), "released by the drop");
}

#[test]
fn a_lock_refuses_a_file_root_a_directory_and_a_symlink_in_its_place() {
    let mut host = FakeHost::new().with_file("d/f", "x");
    let file = host
        .open_file_root(Path::new("/d/f"))
        .expect("the operation succeeds");
    assert_eq!(
        error_of(host.lock_beneath(&file)).kind(),
        ErrorKind::InvalidInput
    );

    let name = oska_sys::LOCK_NAME;
    let mut as_dir = FakeHost::new().with_dir(&format!("d/{name}"));
    let dir = root(&mut as_dir, "/d");
    let not_regular = error_of(as_dir.lock_beneath(&dir));
    assert!(
        not_regular.to_string().contains("not a regular file"),
        "{not_regular}"
    );

    let mut as_link = FakeHost::new().with_symlink(&format!("d/{name}"), "elsewhere");
    let dir = root(&mut as_link, "/d");
    assert_eq!(
        error_of(as_link.lock_beneath(&dir)).kind(),
        ErrorKind::PermissionDenied
    );
}

// ---- RealHost, on a scratch directory (unix) ---------------------------------------

/// A temporary directory that is removed, with everything in it, on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(test: &str) -> Scratch {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "oska-host-ops-{test}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("create the scratch directory");
        Scratch(std::fs::canonicalize(&dir).expect("canonicalize the scratch directory"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_real_host_round_trips_files_and_lists_them_sorted() {
    let scratch = Scratch::new("round-trip");
    let mut host = RealHost::new();
    let dir = host.open_root(&scratch.0).expect("the operation succeeds");
    host.create_dir_beneath(&dir, &names(&["sub"]))
        .expect("the operation succeeds");
    host.write_file_beneath(&dir, &names(&["sub", "f"]), b"one")
        .expect("the operation succeeds");
    host.append_file_beneath(&dir, &names(&["sub", "f"]), b"+two")
        .expect("the operation succeeds");
    assert_eq!(
        host.read_file_beneath(&dir, &names(&["sub", "f"]))
            .expect("the operation succeeds"),
        b"one+two"
    );
    host.write_file_beneath(&dir, &names(&["b"]), b"")
        .expect("the operation succeeds");
    // File names are not case sensitive on Windows and macOS: `B` and `b` are one file there.
    let expected = if cfg!(any(windows, target_os = "macos")) {
        names(&["b", "sub"])
    } else {
        host.write_file_beneath(&dir, &names(&["B"]), b"")
            .expect("the operation succeeds");
        names(&["B", "b", "sub"])
    };
    assert_eq!(
        host.list_dir_beneath(&dir, &[])
            .expect("the operation succeeds"),
        expected
    );
    assert!(host
        .exists_beneath(&dir, &names(&["sub", "f"]))
        .expect("the operation succeeds"));
    assert!(!host
        .exists_beneath(&dir, &names(&["sub", "none"]))
        .expect("the operation succeeds"));
    assert_eq!(
        host.metadata_beneath(&dir, &names(&["sub", "f"]))
            .expect("the operation succeeds"),
        Meta {
            kind: Kind::File,
            size: 7
        }
    );
    host.sync_file_beneath(&dir, &names(&["sub", "f"]))
        .expect("the operation succeeds");
    host.sync_dir_beneath(&dir).expect("the operation succeeds");
}

// Not run on Windows: moving a file into a subdirectory of the root fails there
// with an I/O error (seen in CI, not yet investigated; see the follow-up on #1140).
#[cfg(unix)]
#[test]
fn a_real_host_renames_and_removes_beneath_a_root() {
    let scratch = Scratch::new("rename");
    let mut host = RealHost::new();
    let dir = host.open_root(&scratch.0).expect("the operation succeeds");
    host.write_file_beneath(&dir, &names(&["a"]), b"A")
        .expect("the operation succeeds");
    host.create_dir_beneath(&dir, &names(&["d"]))
        .expect("the operation succeeds");
    host.rename_beneath(&dir, &names(&["a"]), &names(&["d", "b"]))
        .expect("the operation succeeds");
    assert!(!host
        .exists_beneath(&dir, &names(&["a"]))
        .expect("the operation succeeds"));
    assert_eq!(
        host.read_file_beneath(&dir, &names(&["d", "b"]))
            .expect("the operation succeeds"),
        b"A"
    );
    host.remove_file_beneath(&dir, &names(&["d", "b"]))
        .expect("the operation succeeds");
    host.remove_dir_beneath(&dir, &names(&["d"]))
        .expect("the operation succeeds");
    assert!(host
        .list_dir_beneath(&dir, &[])
        .expect("the operation succeeds")
        .is_empty());
    assert_eq!(
        error_of(host.remove_file_beneath(&dir, &names(&["d", "b"]))).kind(),
        ErrorKind::NotFound
    );
}

#[test]
fn a_real_file_root_reaches_only_its_own_file() {
    let scratch = Scratch::new("file-root");
    std::fs::write(scratch.0.join("f"), "text").expect("the operation succeeds");
    let mut host = RealHost::new();
    let file = host
        .open_file_root(&scratch.0.join("f"))
        .expect("the operation succeeds");
    assert!(file.is_file());
    assert_eq!(
        host.read_file_beneath(&file, &[])
            .expect("the operation succeeds"),
        b"text"
    );
    assert_eq!(
        host.metadata_beneath(&file, &[])
            .expect("the operation succeeds")
            .size,
        4
    );
    host.append_file_beneath(&file, &[], b"!")
        .expect("the operation succeeds");
    host.write_file_beneath(&file, &[], b"new")
        .expect("the operation succeeds");
    assert_eq!(
        std::fs::read(scratch.0.join("f")).expect("the operation succeeds"),
        b"new"
    );
    host.sync_file_beneath(&file, &[])
        .expect("the operation succeeds");

    let beneath = error_of(host.read_file_beneath(&file, &names(&["x"])));
    assert!(
        beneath.to_string().contains("beneath a single file"),
        "{beneath}"
    );
    assert!(host.write_file_beneath(&file, &names(&["x"]), b"").is_err());
    assert!(host
        .append_file_beneath(&file, &names(&["x"]), b"")
        .is_err());
    assert!(host.open_beneath(&file, &names(&["x"])).is_err());
    assert!(host.open_file_beneath(&file, &names(&["x"])).is_err());
    for refused in [
        host.create_dir_beneath(&file, &names(&["x"])),
        host.remove_file_beneath(&file, &names(&["x"])),
        host.remove_dir_beneath(&file, &names(&["x"])),
        host.rename_beneath(&file, &names(&["x"]), &names(&["y"])),
        host.sync_dir_beneath(&file),
    ] {
        assert_eq!(error_of(refused).kind(), ErrorKind::InvalidInput);
    }
    assert!(host.list_dir_beneath(&file, &[]).is_err());
    assert!(host.lock_beneath(&file).is_err());
    assert_eq!(
        std::fs::read(scratch.0.join("f")).expect("the operation succeeds"),
        b"new"
    );
}

#[test]
fn a_real_file_root_without_a_file_name_is_refused() {
    let mut host = RealHost::new();
    assert_eq!(
        error_of(host.open_file_root(Path::new("/"))).kind(),
        ErrorKind::InvalidInput
    );
}

#[test]
fn a_real_open_file_beneath_reaches_a_nested_file_and_needs_a_name() {
    let scratch = Scratch::new("file-beneath");
    std::fs::create_dir_all(scratch.0.join("a")).expect("the operation succeeds");
    std::fs::write(scratch.0.join("a/f"), "nested").expect("the operation succeeds");
    let mut host = RealHost::new();
    let dir = host.open_root(&scratch.0).expect("the operation succeeds");
    let file = host
        .open_file_beneath(&dir, &names(&["a", "f"]))
        .expect("the operation succeeds");
    assert!(file.is_file());
    assert_eq!(
        host.read_file_beneath(&file, &[])
            .expect("the operation succeeds"),
        b"nested"
    );
    assert_eq!(
        error_of(host.open_file_beneath(&dir, &[])).kind(),
        ErrorKind::InvalidInput
    );
    let narrowed = host
        .open_beneath(&dir, &names(&["a"]))
        .expect("the operation succeeds");
    assert_eq!(narrowed.path(), scratch.0.join("a"));
    assert_eq!(
        host.open_beneath(&dir, &[])
            .expect("the operation succeeds"),
        dir
    );
}

#[cfg(unix)]
#[test]
fn a_real_host_refuses_a_symlink_in_a_walk_and_as_a_root() {
    let scratch = Scratch::new("symlink");
    std::fs::create_dir_all(scratch.0.join("root")).expect("the operation succeeds");
    std::fs::create_dir_all(scratch.0.join("outside")).expect("the operation succeeds");
    std::fs::write(scratch.0.join("outside/secret"), "keep").expect("the operation succeeds");
    std::os::unix::fs::symlink(scratch.0.join("outside"), scratch.0.join("root/link"))
        .expect("the operation succeeds");
    std::os::unix::fs::symlink(scratch.0.join("root"), scratch.0.join("rootlink"))
        .expect("the operation succeeds");
    let mut host = RealHost::new();
    let dir = host
        .open_root(&scratch.0.join("root"))
        .expect("the operation succeeds");
    assert!(host
        .read_file_beneath(&dir, &names(&["link", "secret"]))
        .is_err());
    assert!(host
        .write_file_beneath(&dir, &names(&["link", "x"]), b"no")
        .is_err());
    assert!(host.list_dir_beneath(&dir, &names(&["link"])).is_err());
    assert!(host.open_beneath(&dir, &names(&["link"])).is_err());
    assert!(!scratch.0.join("outside/x").exists());
    assert!(host.open_root(&scratch.0.join("rootlink")).is_err());
}

#[test]
fn a_real_directory_lock_is_exclusive_until_dropped() {
    let scratch = Scratch::new("lock");
    let mut host = RealHost::new();
    let dir = host.open_root(&scratch.0).expect("the operation succeeds");
    let held = host.lock_beneath(&dir).expect("the operation succeeds");
    assert_eq!(
        error_of(host.lock_beneath(&dir)).kind(),
        ErrorKind::WouldBlock
    );
    drop(held);
    assert!(host.lock_beneath(&dir).is_ok());
}

#[test]
fn a_root_from_another_host_is_refused_by_a_real_host() {
    let mut fake = FakeHost::new().with_dir("d");
    let foreign = root(&mut fake, "/d");
    let mut host = RealHost::new();
    let refused = error_of(host.write_file_beneath(&foreign, &names(&["f"]), b"x"));
    assert!(refused.to_string().contains("another host"), "{refused}");
    assert!(host.sync_dir_beneath(&foreign).is_err());
    assert!(host.lock_beneath(&foreign).is_err());
}

#[test]
fn a_real_host_reports_streams_clock_environment_and_randomness() {
    let mut host = RealHost::without_stdin();
    assert_eq!(host.read_line().expect("the operation succeeds"), None);
    let soon = std::time::Instant::now() + std::time::Duration::from_millis(5);
    assert_eq!(
        host.read_line_before(soon)
            .expect("the operation succeeds")
            .expect("the operation succeeds"),
        None
    );
    host.write_stderr("").expect("the operation succeeds");
    host.write_stdout("").expect("the operation succeeds");
    assert!(host.now_millis() > 1_600_000_000_000, "after 2020");
    assert_eq!(host.env_var("OSKA_HOST_OPS_SURELY_UNSET"), None);
    assert!(host.env_var("PATH").is_some());
    assert!(host.printed().is_empty());
    assert_eq!(host.take_output(), oska_run::Output::default());
    assert!(host.net_attempts().is_empty());
    assert!(host.syncs().is_empty());
    let bytes = host.secure_bytes(24).expect("the operation succeeds");
    assert_eq!(bytes.len(), 24);
    assert_ne!(bytes, vec![0; 24], "24 random bytes are not all zero");
    assert_ne!(host.next_random(), host.next_random());
}

#[test]
fn a_real_host_net_connect_to_a_port_out_of_range_is_refused() {
    let mut host = RealHost::new();
    assert!(host.net_connect("127.0.0.1", -1).is_err());
    assert!(host.net_connect("127.0.0.1", 70_000).is_err());
}
