// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s snapshot policy (#1087, spec #1045, ADR 0040): a commit
//! takes a snapshot by itself once N records or M bytes of log lines were
//! written since the last one, in the order of an explicit `snapshot()`
//! (`formal/tla/store-log.md`). The ordinary tests are programs that also run
//! natively on Linux and must print the same (`common/mod.rs`); the crash
//! tests run on the interpreter over `oska_run::CrashHost`, crash the
//! sequence at every boundary of an automatic snapshot, and open what is left.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::run_differential;
use oska_run::{run, CrashHost, FakeHost, Tears};

/// `main` with `io`, `read` and `dir` on `/data` and a codec; `body` runs
/// inside it.
fn program(body: &str) -> String {
    format!(
        r#"use std.json
use std.store

struct Item {{ name: Untrusted<String>, qty: Int }}

fn to_value(item: Item) -> json.Value {{
    json.Value.Object([
        json.Member(key: "name", value: json.Value.Text(item.name)),
        json.Member(key: "qty", value: json.Value.Number(json.Number.from_int(item.qty))),
    ])
}}

fn from_value(v: json.Value) -> Option<Item> {{
    let name = v.text("name")?
    let qty = v.int("qty")?
    Some(Item(name: name, qty: qty))
}}

fn show(io: Stdout, rd: store.Reader<Item>, key: String) -> Result<(), IoError> {{
    match rd.get(key) {{
        Some(item) => {{
            let n = item.qty
            io.println("{{key}}={{n}}")?
        }}
        None => io.println("{{key}}=-")?
    }}
    Ok(())
}}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("policy key".to_bytes())
    let codec = store.Codec.new(to_value, from_value)
{body}
    Ok(())
}}
"#
    )
}

/// Print how the store opened, then `k1` to `k5`, or the error.
const SHOW_ALL: &str = r#"    match store.read(read, key, codec) {
        Ok(rd) => {
            let how = rd.opened()
            io.println("opened: {how}")?
            show(io, rd, "k1")?
            show(io, rd, "k2")?
            show(io, rd, "k3")?
            show(io, rd, "k4")?
            show(io, rd, "k5")?
        }
        Err(e) => io.println(e.message())?
    }"#;

/// Open for writing, set the policy to `records` and `bytes` (`None`: the
/// default), and run `ops`; print "done" or the error.
fn writing(policy: Option<(i64, i64)>, ops: &str) -> String {
    let set = match policy {
        Some((records, bytes)) => format!("        st.snapshot_after({records}, {bytes})\n"),
        None => String::new(),
    };
    format!(
        r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {{
        var st = s
{set}{ops}
        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }}"#
    )
}

fn put(key: &str, qty: i64) -> String {
    format!("        let _ = st.put(\"{key}\", Item(name: \"{key}\", qty: {qty}))\n")
}

fn puts(count: i64) -> String {
    (1..=count).map(|i| put(&format!("k{i}"), i)).collect()
}

fn stdout(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

fn world() -> FakeHost {
    FakeHost::new().with_dir("data").with_file("data/log", "")
}

fn copy(host: &FakeHost) -> FakeHost {
    FakeHost::from_world(host.world())
}

fn log_lines(host: &FakeHost) -> usize {
    host.file("data/log").map_or(0, |t| t.lines().count())
}

const FIVE: &str = "k1=1\nk2=2\nk3=3\nk4=4\nk5=5\n";

#[test]
fn the_nth_record_takes_a_snapshot_and_drops_the_logs_front() {
    let mut host = world();
    // Two puts: below the limit of three, no snapshot yet.
    assert_eq!(
        stdout(&mut host, &writing(Some((3, 0)), &puts(2))),
        "done\n"
    );
    assert!(host.file("data/snapshot").is_none());
    assert_eq!(log_lines(&host), 2);
    // Three: the third commit takes it. The log keeps only its last record.
    let mut host = world();
    assert_eq!(
        stdout(&mut host, &writing(Some((3, 0)), &puts(3))),
        "done\n"
    );
    assert!(host.file("data/snapshot").is_some());
    assert!(host.file("data/snapshot.tmp").is_none());
    assert_eq!(log_lines(&host), 1);
    // Five: a second snapshot is not due until the sixth.
    let mut host = world();
    assert_eq!(
        stdout(&mut host, &writing(Some((3, 0)), &puts(5))),
        "done\n"
    );
    assert_eq!(log_lines(&host), 3);
    let shown = stdout(&mut host, SHOW_ALL);
    assert_eq!(shown, format!("opened: snapshot\n{FIVE}"));
}

#[test]
fn the_bytes_limit_takes_a_snapshot_with_no_record_limit() {
    let mut host = world();
    // A record's log line is far over 10 bytes, so every put is due.
    assert_eq!(
        stdout(&mut host, &writing(Some((0, 10)), &puts(2))),
        "done\n"
    );
    assert!(host.file("data/snapshot").is_some());
    assert_eq!(log_lines(&host), 1);
    // A limit far over what five puts write takes none.
    let mut host = world();
    assert_eq!(
        stdout(&mut host, &writing(Some((0, 1_000_000)), &puts(5))),
        "done\n"
    );
    assert!(host.file("data/snapshot").is_none());
}

#[test]
fn a_delete_counts_and_a_zero_limit_turns_the_policy_off() {
    let mut host = world();
    let ops = format!("{}        let _ = st.delete(\"k1\")\n", puts(2));
    assert_eq!(stdout(&mut host, &writing(Some((3, 0)), &ops)), "done\n");
    assert!(host.file("data/snapshot").is_some(), "a delete is a record");
    let mut host = world();
    assert_eq!(
        stdout(&mut host, &writing(Some((0, 0)), &puts(5))),
        "done\n"
    );
    assert!(host.file("data/snapshot").is_none());
    assert_eq!(log_lines(&host), 5);
}

#[test]
fn the_count_starts_from_the_records_the_open_replayed() {
    let mut host = world();
    assert_eq!(
        stdout(&mut host, &writing(Some((0, 0)), &puts(2))),
        "done\n"
    );
    assert!(host.file("data/snapshot").is_none());
    // The next run opens a log of two records, so one more put reaches three.
    assert_eq!(
        stdout(&mut host, &writing(Some((3, 0)), &put("k3", 3))),
        "done\n"
    );
    assert!(host.file("data/snapshot").is_some());
    assert_eq!(log_lines(&host), 1);
}

#[test]
fn the_default_policy_takes_a_snapshot_at_a_thousand_records() {
    // 999 puts of 3 keys leave a log of 999 lines; the thousandth snapshots.
    let ops = "        for i in 0..999 {\n            let k = i % 3 + 1\n            let _ = st.put(\"k{k}\", Item(name: \"x\", qty: i))\n        }\n";
    let mut host = world();
    let out = run(
        &program(&writing(None, ops)),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(out.stdout, "done\n", "{out:#?}");
    assert!(host.file("data/snapshot").is_none());
    assert_eq!(log_lines(&host), 999);
    let more = "        let _ = st.put(\"k1\", Item(name: \"x\", qty: 0))\n";
    let out = run(
        &program(&writing(None, more)),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(out.stdout, "done\n", "{out:#?}");
    assert!(host.file("data/snapshot").is_some());
    assert_eq!(log_lines(&host), 1);
}

// ---- crash -----------------------------------------------------------------------------

/// What the store holds after the first `n` puts of the crash program.
fn state_after(n: usize) -> String {
    (1..=5)
        .map(|i| {
            if i <= n {
                format!("k{i}={i}\n")
            } else {
                format!("k{i}=-\n")
            }
        })
        .collect()
}

fn acked(printed: &[String]) -> usize {
    printed.iter().filter(|l| l.starts_with("ack ")).count()
}

/// Five puts, a snapshot after every two records (so after the second and
/// the fourth put), each put acknowledged by a printed line.
fn crash_program() -> String {
    let ops: String = (1..=5)
        .map(|i| {
            format!(
                "{}        let _ = io.println(\"ack {i}\")\n",
                put(&format!("k{i}"), i)
            )
        })
        .collect();
    program(&writing(Some((2, 0)), &ops))
}

/// Recover from `fs`: open for writing, then read. What the read printed,
/// without the `opened` line, and that line.
fn recovered(fs: FakeHost) -> (String, String) {
    let mut host = fs;
    let open = run(
        &program(&writing(Some((2, 0)), "")),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(open.stdout, "done\n", "recovery open: {open:#?}");
    let shown = run(&program(SHOW_ALL), &mut host, &["prog.osk".to_string()]);
    assert_eq!(shown.exit_code, 0, "{shown:#?}");
    let (opened, rest) = shown.stdout.split_once('\n').expect("opened line");
    (rest.to_string(), opened.to_string())
}

#[test]
fn a_crash_at_every_step_of_an_automatic_snapshot_leaves_a_store_that_opens() {
    let mut host = CrashHost::new(world());
    let out = run(&crash_program(), &mut host, &["prog.osk".to_string()]);
    assert_eq!(out.stdout.lines().count(), 6, "{out:#?}");
    let recording = host.into_recording();
    let mut crashes = 0;
    let mut after_tmp = 0;
    let mut after_rename = 0;
    let mut trimmed = 0;
    recording.for_each_crash(Tears::Half, |crash| {
        crashes += 1;
        let n = acked(&crash.printed);
        let (state, opened) = recovered(copy(&crash.fs));
        let allowed: Vec<String> = (n..=5).map(state_after).collect();
        assert!(
            allowed.contains(&state),
            "after {}: acknowledged {n}, recovered\n{state}",
            crash.describe()
        );
        assert!(
            !opened.contains("damaged"),
            "after {}: {opened}",
            crash.describe()
        );
        // Every step of the order was reached: the temporary file, the
        // renamed snapshot with the log not yet trimmed, and the trim.
        if crash.fs.file("data/snapshot.tmp").is_some() {
            after_tmp += 1;
        }
        let log = crash.fs.file("data/log").unwrap_or("");
        let first = log.split_once('\n').map(|(line, _)| line);
        let front_dropped = first.is_some_and(|line| !line.contains("\"seq\":1,"));
        if crash.fs.file("data/snapshot").is_some() && !front_dropped {
            after_rename += 1;
        }
        if front_dropped {
            trimmed += 1;
            assert!(
                crash.fs.file("data/snapshot").is_some(),
                "after {}: the log's front is gone and no snapshot is",
                crash.describe()
            );
        }
    });
    assert!(crashes > 40, "every step has crashes: {crashes}");
    assert!(after_tmp > 0, "some crash leaves the temporary snapshot");
    assert!(after_rename > 0, "some crash falls before the trim");
    assert!(trimmed > 0, "some crash falls after the trim");
}

#[test]
fn a_crash_while_recovering_a_store_that_the_policy_snapshotted_still_recovers() {
    let mut host = CrashHost::new(world());
    let out = run(&crash_program(), &mut host, &["prog.osk".to_string()]);
    assert_eq!(out.exit_code, 0, "{out:#?}");
    let recording = host.into_recording();
    let mut second_crashes = 0;
    let mut seen = 0;
    recording.for_each_crash(Tears::None, |crash| {
        // Every fifth first crash: each recovery is walked at every boundary,
        // and the whole walk takes minutes.
        seen += 1;
        if seen % 5 != 0 {
            return;
        }
        let n = acked(&crash.printed);
        // Recover on a crash host that puts one more record, which may
        // be the one that makes the policy snapshot, and crash that too.
        let mut again = CrashHost::new(copy(&crash.fs));
        let out = run(
            &program(&writing(Some((2, 0)), &put("k5", 5))),
            &mut again,
            &["prog.osk".to_string()],
        );
        assert_eq!(out.stdout, "done\n", "{out:#?}");
        again
            .into_recording()
            .for_each_crash(Tears::None, |second| {
                second_crashes += 1;
                let (state, opened) = recovered(copy(&second.fs));
                let allowed: Vec<String> = (n..=5).map(state_after).collect();
                // The extra put is `k5`, whether or not the first run got that far.
                let with_k5 = |s: &String| s.replace("k5=-\n", "k5=5\n");
                assert!(
                    (allowed.contains(&state) || allowed.iter().map(with_k5).any(|s| s == state))
                        && !opened.contains("damaged"),
                    "after {} then {}: acknowledged {n}, recovered\n{opened}\n{state}",
                    crash.describe(),
                    second.describe()
                );
            });
    });
    assert!(second_crashes > 20, "{second_crashes}");
}

/// Two puts with a snapshot after every two records; each put prints `ack`
/// when it returns `Ok`, and `err` with the error code when it does not.
fn failing_program() -> String {
    let ops: String = (1..=2)
        .map(|i| {
            format!(
                "        match st.put(\"k{i}\", Item(name: \"k{i}\", qty: {i})) {{\n            Ok(_) => {{ let _ = io.println(\"ack {i}\") }}\n            Err(e) => {{ let c = e.code()\n                let _ = io.println(\"err {i} {{c}}\") }}\n        }}\n"
            )
        })
        .collect();
    program(&writing(Some((2, 0)), &ops))
}

#[test]
fn a_failed_automatic_snapshot_leaves_the_acknowledged_write_and_a_valid_store() {
    let mut clean = CrashHost::new(world());
    let out = run(&failing_program(), &mut clean, &["prog.osk".to_string()]);
    assert_eq!(out.stdout, "ack 1\nack 2\ndone\n", "{out:#?}");
    let total = clean.operations();
    let mut failed_snapshots = 0;
    for n in 0..total {
        let mut host = CrashHost::new(world()).failing_at(n);
        let out = run(&failing_program(), &mut host, &["prog.osk".to_string()]);
        assert!(
            out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
            "failing operation {n}: {out:#?}"
        );
        let acked = |i: usize| out.stdout.contains(&format!("ack {i}\n"));
        // A failure before the first put is acknowledged is the I/O-error
        // test's (store_hardening.rs), which stops at the first error.
        if !acked(1) {
            continue;
        }
        let (state, opened) = recovered(copy(host.fs()));
        assert!(
            !opened.contains("damaged"),
            "operation {n}: {opened}\n{}",
            out.stdout
        );
        // Every acknowledged put is there; a put that failed may or may
        // not be; nothing else is.
        for (line, i) in state.lines().zip(1..) {
            let here = format!("k{i}={i}");
            let ok = if i > 2 {
                line == format!("k{i}=-")
            } else if acked(i) {
                line == here
            } else {
                line == here || line == format!("k{i}=-")
            };
            assert!(
                ok,
                "operation {n}: recovered\n{state}\nprinted:\n{}",
                out.stdout
            );
        }
        // The failure that the policy swallows: the second put is
        // acknowledged, and no snapshot exists.
        if acked(1) && acked(2) && host.fs().file("data/snapshot").is_none() {
            failed_snapshots += 1;
            assert_eq!(state, state_after(2), "operation {n}");
        }
    }
    assert!(
        failed_snapshots > 0,
        "some failing operation is in the snapshot, after the acknowledged put"
    );
}
