// SPDX-License-Identifier: Apache-2.0
//! A native program keeps no copy of a key after it wipes it (ADR 0014,
//! ADR 0082, ticket #1361).
//!
//! On every shipped native backend, the test reads the machine code: every
//! release of a key is a call of `std.rt`'s `key_drop`, whose loop stores
//! zeros; and `key_copy_of`, which makes every key, keeps no piece of one in
//! the stack frame.
//!
//! On Linux (the host's architecture) the test also builds the program, pauses
//! it around each place a key goes out of scope, and reads all of its
//! writable memory, the stack included, from `/proc/<pid>/mem`, for every
//! 8-byte piece of the key.
//!
//! What this cannot see: the registers, which `/proc/<pid>/mem` does not
//! hold; a piece of a key shorter than 8 bytes, or one spread over two
//! words that are not adjacent; a copy overwritten before the pause; and
//! memory the program has unmapped, which the kernel zeros before anything
//! reads it again. It does not run macOS or Windows code: there it only
//! reads the machine code, which shows no register that a later call saves
//! to the stack. The other copies of a key are the program's own:
//! `expose()`, and the source that `CryptoKey.take` copies (below).

#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

#[cfg(all(
    target_os = "linux",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
mod common;
#[cfg(all(
    target_os = "linux",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
mod differential;

use oska_native::inspect::key_code;
use oska_native::Target;

const PROGRAM: &str = include_str!("fixtures/key_wipe.osk");

#[test]
fn every_backend_wipes_a_key_and_keeps_no_piece_of_it_in_the_stack_frame() {
    let checked = oska_check::check_module(PROGRAM);
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
    let program = checked.program.expect("the program should check");
    for target in Target::ALL {
        let code = key_code(&program, target).expect("the program should lower");
        assert!(code.spilled.is_empty(), "{}", code.spilled.join("\n"));
        // One wipe loop, and a copy loop for words and one for the rest,
        // each a load and a store.
        assert_eq!((code.wipes, code.copies), (1, 4), "{target:?}: {code:?}");
        // Each way the program lets a key go reaches the wipe.
        let releasing: Vec<&str> = code.releases.keys().map(String::as_str).collect();
        for name in [
            "at_scope_end",
            "at_an_early_return",
            "duplicated",
            "reassigned",
            "drop<Holder>",
            "drop<Result<CryptoKey<64>, KeyLengthError>>",
        ] {
            assert!(releasing.contains(&name), "{target:?}: {releasing:?}");
        }
    }
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
mod memory {
    #![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]

    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::FileExt;
    use std::process::{Command, Stdio};

    use crate::differential::{build_native, Case};
    use crate::PROGRAM;

    const PAGE: usize = 4096;

    /// Where the program pauses, the key pattern to look for there, and how
    /// many copies of it memory must hold.
    const PAUSES: &[(&str, u8, usize)] = &[
        ("deep take gone", 10, 0),
        ("deep duplicate gone", 11, 0),
        ("deep compare gone", 12, 0),
        ("scope held", 1, 1),
        ("scope gone", 1, 0),
        ("return held", 2, 1),
        ("return gone", 2, 0),
        ("moved held", 3, 1),
        ("moved gone", 3, 0),
        ("struct held", 4, 1),
        ("struct gone", 4, 0),
        ("result held", 5, 1),
        ("result gone", 5, 0),
        ("duplicate held", 6, 2),
        ("duplicate gone", 6, 0),
        ("first held", 7, 1),
        ("first replaced", 7, 0),
        ("second gone", 8, 0),
        // A known gap, not a property to keep: `CryptoKey.take` copies the
        // bytes of its `Secret<Bytes>` and nothing wipes the source, so
        // this copy outlives the key. A change that wipes it makes this 1
        // and the 1 below it 0.
        ("source held", 9, 2),
        ("source left", 9, 1),
    ];

    /// The 64 bytes of the key `p`, as `source` in the program builds them.
    fn pattern(p: u8) -> Vec<u8> {
        let p = u32::from(p);
        (0..64)
            .map(|at| u8::try_from((at * (2 * p + 3) + 17 * p + 101) % 251).expect("a byte"))
            .collect()
    }

    /// How often each 8-byte piece of `key` occurs in the writable memory
    /// of the process `pid`.
    fn copies(pid: u32, key: &[u8]) -> Vec<usize> {
        let maps = std::fs::read_to_string(format!("/proc/{pid}/maps")).expect("its maps");
        let mem = std::fs::File::open(format!("/proc/{pid}/mem")).expect("its memory");
        let pieces = key.as_chunks::<8>().0;
        let mut found = vec![0; pieces.len()];
        for line in maps.lines() {
            let mut fields = line.split_whitespace();
            let range = fields.next().expect("a range");
            if !fields.next().expect("permissions").starts_with("rw") {
                continue;
            }
            let (start, end) = range.split_once('-').expect("two addresses");
            let start = u64::from_str_radix(start, 16).expect("hex");
            let end = u64::from_str_radix(end, 16).expect("hex");
            let mut bytes = vec![0; usize::try_from(end - start).expect("a size")];
            mem.read_exact_at(&mut bytes, start)
                .unwrap_or_else(|why| panic!("cannot read `{line}`: {why}"));
            // Most of the memory is zeros: skip it a page at a time, as
            // no piece holds a zero byte.
            for page in (0..bytes.len()).step_by(PAGE) {
                let part = &bytes[page..bytes.len().min(page + PAGE + 7)];
                if part == &[0; PAGE + 7][..part.len()] {
                    continue;
                }
                for window in part.windows(8) {
                    for (count, piece) in found.iter_mut().zip(pieces) {
                        if window == piece {
                            *count += 1;
                        }
                    }
                }
            }
        }
        found
    }

    #[test]
    fn a_dropped_key_leaves_no_copy_in_the_programs_memory() {
        let (exe, dir) = build_native(&Case::file("key_wipe", PROGRAM));
        let mut child = Command::new(exe)
            .current_dir(dir)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the program should start");
        let mut stdin = child.stdin.take().expect("stdin");
        let mut stdout = BufReader::new(child.stdout.take().expect("stdout"));
        let mut wrong = Vec::new();
        for &(label, p, expected) in PAUSES {
            let mut line = String::new();
            stdout.read_line(&mut line).expect("a line");
            assert_eq!(line, format!("{label}\n"));
            let found = copies(child.id(), &pattern(p));
            if found.iter().any(|&n| n != expected) {
                wrong.push(format!(
                    "{label}: expected {expected} copies of each piece, found {found:?}"
                ));
            }
            stdin.write_all(b"go\n").expect("write stdin");
        }
        assert!(child.wait().expect("it should end").success());
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
