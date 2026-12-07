// SPDX-License-Identifier: Apache-2.0
//! The `Map` flood test (#1065, ADR 0052, ADR 0028): a person who picks
//! the keys of a `Map` cannot make it hang or grow without bound. 100,000
//! keys over `std.json` object keys (untrusted text) and over keys that
//! share one 64-bit hash end in a clean result or a clean `P0045`, within
//! a step budget, and the keys keep their trust flag.
//!
//! The big runs go through the interpreter under a step limit; a smaller
//! run of each goes through `run_on`, which also runs native code and
//! compares (ADR 0014). `map_limits.rs` holds the flood over `String`
//! keys and the entry limit.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{run_on, PROGRAM_PATH};
use oska_run::{run_with_limits, FakeHost, Limits, RunOutcome};

/// The number of keys an attacker sends.
const FLOOD: usize = 100_000;

/// The steps a flood may take: about 100 a key with the probe limit, and
/// billions without it (the budget stops that with `P0038`).
const BUDGET: u64 = 400_000_000;

/// FNV-1a's prime and offset basis, as the prelude's `Hash for String`
/// uses them (ADR 0028).
const PRIME: u64 = 1_099_511_628_211;
const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;

/// The keys' first hash agrees on this many low bits.
const COLLIDING_BITS: u32 = 20;

fn fnv(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(OFFSET, |h, &b| (h ^ u64::from(b)).wrapping_mul(PRIME))
}

/// The inverse of the odd `n` modulo 2^64.
fn inverse(n: u64) -> u64 {
    let mut x = n;
    for _ in 0..6 {
        x = x.wrapping_mul(2u64.wrapping_sub(n.wrapping_mul(x)));
    }
    x
}

/// `count` distinct printable-ASCII keys whose first hash is 0 in its low
/// [`COLLIDING_BITS`] bits, as an attacker who knows the hash picks them.
/// A 3-character head and a 4-character tail: FNV-1a's step is a
/// bijection on the low bits, so each tail has one head state that ends
/// at 0, found by lookup.
fn colliding_keys(count: usize) -> Vec<String> {
    let mask = (1u64 << COLLIDING_BITS) - 1;
    let alphabet: Vec<u8> = (b' '..=b'~').collect();
    let n = alphabet.len();
    let mut heads: std::collections::HashMap<u64, Vec<[u8; 3]>> = std::collections::HashMap::new();
    for &a in &alphabet {
        for &b in &alphabet {
            for &c in &alphabet {
                heads
                    .entry(fnv(&[a, b, c]) & mask)
                    .or_default()
                    .push([a, b, c]);
            }
        }
    }
    let back = inverse(PRIME);
    let mut keys = Vec::with_capacity(count);
    for i in 0..n.pow(4) {
        let tail = [
            alphabet[i % n],
            alphabet[i / n % n],
            alphabet[i / (n * n) % n],
            alphabet[i / (n * n * n)],
        ];
        let mut need = 0u64;
        for &byte in tail.iter().rev() {
            need = (need.wrapping_mul(back) & mask) ^ (u64::from(byte) & mask);
        }
        if let Some(found) = heads.get(&need) {
            for head in found {
                let mut key = head.to_vec();
                key.extend_from_slice(&tail);
                assert_eq!(fnv(&key) & mask, 0, "{key:?} should collide");
                keys.push(String::from_utf8(key).expect("printable ASCII"));
                if keys.len() == count {
                    return keys;
                }
            }
        }
    }
    panic!("fewer than {count} colliding keys");
}

/// A JSON object with one member per key, member `i` holding the number `i`.
fn json_object(keys: &[String]) -> String {
    let members: Vec<String> = keys
        .iter()
        .enumerate()
        .map(|(i, k)| {
            let k = k.replace('\\', "\\\\").replace('"', "\\\"");
            format!("\"{k}\":{i}")
        })
        .collect();
    format!("{{{}}}", members.join(","))
}

/// Reads untrusted JSON from `body.json`, makes the map of its members and
/// looks every member up again. The keys are `Untrusted<String>`: the
/// annotation on `key` fails to compile if the map dropped the flag.
const FROM_JSON: &str = r#"use std.json

fn main(io: Stdout, read: FsRead) -> Result<(), IoError> {
    let text = read.restrict_to_file("body.json").read_to_string()?
    let value = match json.parse(text) {
        Ok(v) => v
        Err(e) => {
            io.println(e.to_string())?
            return Ok(())
        }
    }
    let m = match value.as_map() {
        Ok(m) => m
        Err(e) => {
            io.println(e.to_string())?
            return Ok(())
        }
    }
    let n = m.len()
    io.println("{n} members")?
    var found = 0
    for e in m.entries() {
        let key: Untrusted<String> = e.key
        match m.get(key) {
            Some(_) => { found = found + 1 }
            None => {}
        }
    }
    io.println("found {found}")?
    Ok(())
}
"#;

/// Keys of one 64-bit hash whatever they hold, put in a loop to `LIMIT`.
const SAME_HASH: &str = r#"struct Key { n: Int }

impl Eq for Key {
    fn eq(self, other: Key) -> Bool {
        self.n == other.n
    }
}

impl Hash for Key {
    fn hash(self) -> Int {
        -1
    }
}

fn main(io: Stdout) -> Result<(), IoError> {
    var m: Map<Key, Int> = Map.new()
    var i = 0
    while i < LIMIT {
        m.put(Key(n: i), i)
        i = i + 1
    }
    let n = m.len()
    io.println("{n} entries")?
    Ok(())
}
"#;

fn limited(host: &mut FakeHost, src: &str) -> RunOutcome {
    let limits = Limits {
        max_steps: Some(BUDGET),
        ..Limits::NONE
    };
    run_with_limits(src, host, &[PROGRAM_PATH.to_string()], limits)
}

fn json_host(keys: &[String]) -> FakeHost {
    FakeHost::new().with_file("body.json", &json_object(keys))
}

/// 100,000 untrusted JSON keys that agree in the low bits of their first
/// hash: the second hash spreads them, so the map takes all of them, inside
/// the step budget. Without the probe limit each insert walks the whole
/// chain and the budget stops the run with `P0038`.
#[test]
fn a_flood_of_100000_json_object_keys_is_bounded() {
    let keys = colliding_keys(FLOOD);
    let outcome = limited(&mut json_host(&keys), FROM_JSON);
    assert!(outcome.diagnostics.is_empty(), "{outcome:#?}");
    let stopped = outcome.panic.as_ref().map(|p| p.code);
    assert!(
        stopped.is_none() || stopped == Some("P0045"),
        "the flood stopped with {stopped:?}"
    );
    assert_eq!(outcome.stdout, "100000 members\nfound 100000\n");
}

/// The same attack on a size small enough to also run natively: both
/// backends print the same.
#[test]
fn a_json_flood_runs_the_same_natively() {
    let keys = colliding_keys(5_000);
    let outcome = run_on(json_host(&keys), FROM_JSON, &[]);
    assert!(
        outcome.panic.is_none() && outcome.diagnostics.is_empty(),
        "{outcome:#?}"
    );
    assert_eq!(outcome.stdout, "5000 members\nfound 5000\n");
}

/// 100,000 keys with one 64-bit hash collide under all three hashes: the
/// map panics with `P0045` after a bounded number of steps and prints
/// nothing, and does not take the keys one by one.
#[test]
fn a_flood_of_100000_keys_with_one_64_bit_hash_ends_in_p0045() {
    let src = SAME_HASH.replace("LIMIT", &FLOOD.to_string());
    let outcome = limited(&mut FakeHost::new(), &src);
    let panic = outcome.panic.as_ref().expect("the flood should panic");
    assert_eq!(panic.code, "P0045", "{outcome:#?}");
    assert_eq!(outcome.exit_code, 101);
    assert_eq!(outcome.stdout, "");
}

/// The same on both backends at a size native code can compare.
#[test]
fn a_one_hash_flood_panics_the_same_natively() {
    let src = SAME_HASH.replace("LIMIT", "1000");
    let outcome = run_on(FakeHost::new(), &src, &[]);
    let panic = outcome.panic.as_ref().expect("the flood should panic");
    assert_eq!(panic.code, "P0045", "{outcome:#?}");
    assert_eq!(outcome.stdout, "");
}
