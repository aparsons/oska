// SPDX-License-Identifier: Apache-2.0
//! What `hmac.sha256` costs (#1105), measured natively. A tag is four
//! compressions of the constant-time SHA-256 (the inner and outer key
//! pad, then the message and the inner digest), so it cannot cost less
//! than four `sha256_secret` of one block. The cause of "about 7 times a
//! plain SHA-256" is that count (4) times the constant-time compression
//! being about 6 times the public one; the wrapper's own work (`padded`,
//! `copied`) is a few percent. This test holds the wrapper to that: a
//! tag costs at most twice four one-block secret hashes, so an avoidable
//! copy per block would fail it. The timings print with `--nocapture`.

#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]
#![cfg(any(
    all(
        any(target_os = "linux", target_os = "macos"),
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(windows, target_arch = "x86_64")
))]

mod common;
mod differential;

use differential::{run_native, Case};

/// RFC 4231 style check value: HMAC-SHA-256 of "The quick brown fox
/// jumps over the lazy dog" under "key".
const FOX: &str = "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8";

const BENCH: &str = r#"use std.hmac
use std.sha2
use std.time

fn main(io: Stdout, clock: Clock, env: Env) -> Result<(), IoError> {
    let key = env.secret("HMAC_KEY").to_bytes()
    let fox = "The quick brown fox jumps over the lazy dog".to_bytes()
    io.println(hmac.sha256(key, fox).expose().to_hex())?
    var msg = Bytes.new()
    for i in 0..32 { msg.push((i % 256).to_u8()) }
    var acc = 0
    let t0 = time.now(clock)
    for i in 0..1500 { acc = acc + sha2.sha256(msg).len() }
    let t1 = time.now(clock)
    for i in 0..1500 { acc = acc + sha2.sha256_secret(Secret.new(msg)).len() }
    let t2 = time.now(clock)
    for i in 0..1500 { acc = acc + hmac.sha256(key, msg).len() }
    let t3 = time.now(clock)
    let plain = t1.since(t0).to_millis()
    let secret = t2.since(t1).to_millis()
    let tag = t3.since(t2).to_millis()
    io.println("{plain} {secret} {tag} {acc}")
}
"#;

#[test]
fn a_tag_costs_no_more_than_its_four_constant_time_compressions_allow() {
    let case = Case::file("hmac_cost", BENCH).with_env("HMAC_KEY", "key");
    let outcome = run_native(&case);
    assert_eq!(outcome.exit_code, Some(0), "{outcome:#?}");
    let mut lines = outcome.stdout.lines();
    assert_eq!(lines.next(), Some(FOX), "{outcome:#?}");
    let times: Vec<i64> = lines
        .next()
        .expect("the timings")
        .split(' ')
        .map(|n| n.parse().expect("a number"))
        .collect();
    let (plain, secret, tag) = (times[0], times[1], times[2]);
    println!("x1500 ms: sha256 {plain}, sha256_secret {secret}, hmac.sha256 {tag}");
    // `secret` is one compression per hash, a tag is four; allow the
    // wrapper up to 100% over that, and a floor so a fast host's 0 ms
    // does not make the bound zero.
    let allowed = (4 * secret * 2).max(50);
    assert!(
        tag <= allowed,
        "hmac.sha256 took {tag} ms for 1500 tags; four one-block secret hashes take {} ms",
        4 * secret
    );
}
