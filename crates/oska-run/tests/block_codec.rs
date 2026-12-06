// SPDX-License-Identifier: Apache-2.0
//! `std.block` (#1106, spec #1072): an LZ4-style block codec written in
//! Oska. Each program runs through `run_on`, so it also runs natively on
//! Linux and must print the same (ADR 0014). The reference decoder below is
//! a plain Rust decoder of the LZ4 block format, with the same bound and the
//! same refusals; the Oska decoder must agree with it on every block.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{run_on, PROGRAM_PATH};
use oska_run::FakeHost;

// ---- The reference decoder ------------------------------------------------------------

/// Why the reference decoder refused a block: the codes of `block.Error`.
fn reference_decode(block: &[u8], bound: i64) -> Result<Vec<u8>, &'static str> {
    let room = bound.max(0) as usize;
    let mut out: Vec<u8> = Vec::new();
    let mut i = 0usize;
    loop {
        let Some(&token) = block.get(i) else {
            return Err("truncated");
        };
        i += 1;
        let mut literals = (token >> 4) as usize;
        if literals == 15 {
            loop {
                let Some(&b) = block.get(i) else {
                    return Err("truncated");
                };
                i += 1;
                literals += b as usize;
                if b != 255 {
                    break;
                }
            }
        }
        if literals > block.len() - i {
            return Err("truncated");
        }
        if literals > room - out.len() {
            return Err("too_large");
        }
        out.extend_from_slice(&block[i..i + literals]);
        i += literals;
        if i == block.len() {
            return Ok(out);
        }
        if block.len() - i < 2 {
            return Err("truncated");
        }
        let offset = block[i] as usize + block[i + 1] as usize * 256;
        i += 2;
        let mut length = (token & 15) as usize;
        if length == 15 {
            loop {
                let Some(&b) = block.get(i) else {
                    return Err("truncated");
                };
                i += 1;
                length += b as usize;
                if b != 255 {
                    break;
                }
            }
        }
        length += 4;
        if offset == 0 || offset > out.len() {
            return Err("bad_offset");
        }
        if length > room - out.len() {
            return Err("too_large");
        }
        for _ in 0..length {
            out.push(out[out.len() - offset]);
        }
    }
}

// ---- Inputs --------------------------------------------------------------------------

/// A small deterministic generator (xorshift64*), so a failure repeats.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn bytes_upto(&mut self, n: usize) -> Vec<u8> {
        let len = self.below(n);
        self.bytes(len)
    }

    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).expect("hex"))
        .collect()
}

/// A valid block with random sequences, and what it decodes to.
fn random_block(rng: &mut Rng) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let mut block: Vec<u8> = Vec::new();
    let sequences = 1 + rng.below(6);
    for s in 0..sequences {
        let last = s + 1 == sequences;
        let literals = match rng.below(4) {
            0 => rng.below(4),
            1 => rng.below(20),
            2 => 15 + rng.below(300),
            _ => rng.below(40),
        };
        let literals = if out.is_empty() {
            literals.max(1)
        } else {
            literals
        };
        let matched = if last {
            0
        } else {
            {
                let span = if rng.below(3) == 0 { 600 } else { 20 };
                4 + rng.below(span)
            }
        };
        let lit = rng.bytes(literals);
        let token_l = literals.min(15) as u8;
        let token_m = if last { 0 } else { (matched - 4).min(15) as u8 };
        block.push(token_l << 4 | token_m);
        if literals >= 15 {
            extension(&mut block, literals - 15);
        }
        block.extend_from_slice(&lit);
        out.extend_from_slice(&lit);
        if last {
            break;
        }
        let offset = 1 + rng.below(out.len().min(65535));
        block.extend_from_slice(&(offset as u16).to_le_bytes());
        if matched - 4 >= 15 {
            extension(&mut block, matched - 4 - 15);
        }
        for _ in 0..matched {
            out.push(out[out.len() - offset]);
        }
    }
    block
}

fn extension(block: &mut Vec<u8>, mut rest: usize) {
    while rest >= 255 {
        block.push(255);
        rest -= 255;
    }
    block.push(rest as u8);
}

// ---- Programs ------------------------------------------------------------------------

/// A program that compresses each input (its arguments), decompresses it
/// with the bound set to its length, and prints `true true <packed hex>`
/// when the round trip holds and a bound one short is refused. The cases
/// are arguments, not source: a function with one line a case is too large
/// for the native backend.
const COMPRESS_PROGRAM: &str = r#"use std.block

fn check(text: String) -> Untrusted<String> {
    let data = Bytes.from_hex(text).unwrap_or(Bytes.new())
    match block.compress(data) {
        Some(packed) => {
            let shown = packed.to_hex()
            match block.decompress(packed, data.len()) {
                Ok(back) => {
                    let same = back.to_hex() == text
                    let refused = match block.decompress(packed, data.len() - 1) {
                        Ok(_) => data.len() == 0
                        Err(e) => e.code() == "too_large"
                    }
                    let a = if same { "true" } else { "false" }
                    let b = if refused { "true" } else { "false" }
                    "{a} {b} {shown}"
                }
                Err(e) => {
                    let code = e.code()
                    "error {code}"
                }
            }
        }
        None => "refused"
    }
}

fn main(io: Stdout, args: Args) -> Result<(), IoError> {
    var k = 1
    var more = true
    while more {
        match args.get(k) {
            Some(text) => {
                io.println(check(text.assume_trusted()))?
                k = k + 1
            }
            None => {
                more = false
            }
        }
    }
    Ok(())
}
"#;

/// A program that decompresses each block under its bound (arguments in
/// pairs: hex, bound) and prints `ok <hex>` or the code of the refusal.
const DECOMPRESS_PROGRAM: &str = r#"use std.block

fn check(text: String, bound: Int) -> Untrusted<String> {
    let packed = Bytes.from_hex(text).unwrap_or(Bytes.new())
    match block.decompress(packed, bound) {
        Ok(out) => {
            let shown = out.to_hex()
            "ok {shown}"
        }
        Err(e) => e.code()
    }
}

fn main(io: Stdout, args: Args) -> Result<(), IoError> {
    var k = 1
    var more = true
    while more {
        match args.get(k) {
            Some(text) => {
                let bound = args.get(k + 1).unwrap_or(text).parse_int().unwrap_or(0)
                io.println(check(text.assume_trusted(), bound))?
                k = k + 2
            }
            None => {
                more = false
            }
        }
    }
    Ok(())
}
"#;

fn run(src: &str, args: &[String]) -> Vec<String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let outcome = run_on(FakeHost::new(), src, &args);
    assert!(
        outcome.diagnostics.is_empty() && outcome.panic.is_none() && outcome.exit_code == 0,
        "the program should run cleanly ({PROGRAM_PATH}): diagnostics {:#?}, panic {:?}, exit {}",
        outcome.diagnostics,
        outcome.panic,
        outcome.exit_code
    );
    outcome.stdout.lines().map(str::to_string).collect()
}

/// The lines of the decompress program for `cases`, checked against the
/// reference decoder.
fn assert_decodes_like_the_reference(cases: &[(Vec<u8>, i64)]) -> Vec<String> {
    let args: Vec<String> = cases
        .iter()
        .flat_map(|(block, bound)| [hex(block), bound.to_string()])
        .collect();
    let lines = run(DECOMPRESS_PROGRAM, &args);
    assert_eq!(lines.len(), cases.len());
    for ((block, bound), line) in cases.iter().zip(&lines) {
        let expected = match reference_decode(block, *bound) {
            Ok(out) => format!("ok {}", hex(&out)),
            Err(code) => code.to_string(),
        };
        assert_eq!(line, &expected, "block {} under bound {bound}", hex(block));
    }
    lines
}

// ---- Round trips ---------------------------------------------------------------------

/// Run the compress program on `cases` and check each line: the round trip
/// held, the bound is tight, and the reference decoder reads the block back
/// to the input.
fn assert_round_trips(cases: &[Vec<u8>]) -> Vec<Vec<u8>> {
    let args: Vec<String> = cases.iter().map(|case| hex(case)).collect();
    let lines = run(COMPRESS_PROGRAM, &args);
    assert_eq!(lines.len(), cases.len());
    let mut packed = Vec::new();
    for (case, line) in cases.iter().zip(&lines) {
        let mut parts = line.splitn(3, ' ');
        assert_eq!(
            parts.next(),
            Some("true"),
            "round trip of {} bytes: {line}",
            case.len()
        );
        assert_eq!(
            parts.next(),
            Some("true"),
            "bound of {} bytes: {line}",
            case.len()
        );
        let block = unhex(parts.next().expect("a block"));
        assert_eq!(
            reference_decode(&block, case.len() as i64).as_deref(),
            Ok(case.as_slice()),
            "the reference decoder should read the block of {} bytes",
            case.len()
        );
        packed.push(block);
    }
    packed
}

#[test]
fn empty_and_tiny_inputs_round_trip() {
    let mut cases: Vec<Vec<u8>> = vec![vec![]];
    for n in 1..=20u8 {
        cases.push((0..n).collect());
        cases.push(vec![7; n as usize]);
    }
    let packed = assert_round_trips(&cases);
    assert_eq!(packed[0], vec![0], "empty input is one zero token");
}

#[test]
fn repeating_input_round_trips_and_shrinks() {
    let abc: Vec<u8> = b"abc".iter().copied().cycle().take(5000).collect();
    let zeros = vec![0u8; 20000];
    let line: Vec<u8> = b"the quick brown fox jumps over the lazy dog. "
        .iter()
        .copied()
        .cycle()
        .take(3000)
        .collect();
    let cases = vec![abc, zeros, line];
    let packed = assert_round_trips(&cases);
    for (case, block) in cases.iter().zip(&packed) {
        assert!(
            block.len() * 10 < case.len(),
            "{} bytes of repeats should shrink tenfold, not to {}",
            case.len(),
            block.len()
        );
    }
}

#[test]
fn random_and_mixed_input_round_trips() {
    let mut rng = Rng(0x1106);
    let mut cases = vec![
        rng.bytes(1),
        rng.bytes(11),
        rng.bytes(12),
        rng.bytes(13),
        rng.bytes(3000),
    ];
    // Random bytes with long copies of earlier parts, so matches mix with
    // literals of every length class.
    for _ in 0..6 {
        let mut data = rng.bytes_upto(40);
        for _ in 0..8 {
            let from = rng.below(data.len().max(1));
            let take = rng.below(400).min(data.len() - from);
            let piece = data[from..from + take].to_vec();
            data.extend_from_slice(&piece);
            data.extend_from_slice(&rng.bytes_upto(30));
        }
        cases.push(data);
    }
    assert_round_trips(&cases);
}

// ---- Corrupt blocks ------------------------------------------------------------------

#[test]
fn a_corrupt_block_returns_a_typed_error() {
    let big = 1 << 20;
    let cases: Vec<(Vec<u8>, i64)> = vec![
        // Empty: no token.
        (vec![], big),
        // Five literals promised, two present.
        (vec![0x50, 1, 2], big),
        // The literal length extension runs off the end.
        (vec![0xf0], big),
        (vec![0xf0, 255], big),
        // A match with no offset, and with half of one.
        (vec![0x10, 9], big),
        (vec![0x10, 9, 1], big),
        // Offset 0, and an offset before the start of the output.
        (vec![0x10, 9, 0, 0, 0], big),
        (vec![0x10, 9, 2, 0, 0], big),
        (vec![0x10, 9, 255, 255, 0], big),
        // The match length extension runs off the end.
        (vec![0x1f, 9, 1, 0], big),
        // The block ends after a match, with no literals-only sequence.
        (vec![0x10, 9, 1, 0], big),
        // A valid block, to show the cases above are not all refusals.
        (vec![0x10, 9, 1, 0, 0], big),
    ];
    let lines = assert_decodes_like_the_reference(&cases);
    assert_eq!(
        lines,
        [
            "truncated",
            "truncated",
            "truncated",
            "truncated",
            "ok 09",
            "truncated",
            "bad_offset",
            "bad_offset",
            "bad_offset",
            "truncated",
            "truncated",
            "ok 0909090909",
        ]
    );
}

// ---- The bound -----------------------------------------------------------------------

#[test]
fn a_block_past_the_bound_is_refused() {
    let mut bomb = vec![0x1f, 0x41, 0x01, 0x00];
    // A match of 19 + 255 * 4000 bytes from one byte of input.
    bomb.extend(std::iter::repeat_n(255, 4000));
    bomb.extend([0, 0x00]);
    // 100 literals that are all there, under a bound of 50.
    let mut literal_run = vec![0xf0, 85];
    literal_run.extend(std::iter::repeat_n(7, 100));
    let exact = vec![0x1f, 0x41, 0x01, 0x00, 0x00, 0x00];
    let cases: Vec<(Vec<u8>, i64)> = vec![
        (bomb.clone(), 1_000_000),
        (bomb.clone(), 1_020_019),
        (bomb.clone(), 1_020_020),
        (bomb, 1_000_000_000_000),
        (literal_run, 50),
        // The bound is exact: 1 literal and a match of 19 is 20 bytes.
        (exact.clone(), 20),
        (exact.clone(), 19),
        (exact.clone(), 0),
        (exact, -5),
        (vec![0], 0),
        (vec![0], -1),
    ];
    let lines = assert_decodes_like_the_reference(&cases);
    assert_eq!(
        lines[0], "too_large",
        "a block that claims 1 MB past a 1 MB bound"
    );
    assert_eq!(
        lines[2],
        "ok ".to_string() + &hex(&reference_decode(&cases[2].0, i64::MAX).expect("a valid block"))
    );
    assert_eq!(lines[4], "too_large", "100 literals under a bound of 50");
    assert_eq!(lines[5], format!("ok {}", hex(&[0x41; 20])));
    assert_eq!(&lines[6..9], ["too_large"; 3]);
    assert_eq!(lines[9], "ok ");
}

// ---- The reference decoder -----------------------------------------------------------

#[test]
fn the_decoder_agrees_with_the_reference_on_valid_and_damaged_blocks() {
    let mut rng = Rng(0x0516);
    let mut cases: Vec<(Vec<u8>, i64)> = Vec::new();
    for _ in 0..40 {
        let block = random_block(&mut rng);
        let size = reference_decode(&block, i64::MAX)
            .expect("a valid block")
            .len() as i64;
        cases.push((block.clone(), size));
        cases.push((block.clone(), size - 1));
        // A truncation, a flipped byte and a dropped byte.
        let cut = rng.below(block.len() + 1);
        cases.push((block[..cut].to_vec(), 1 << 16));
        let mut flipped = block.clone();
        let at = rng.below(flipped.len());
        flipped[at] ^= 1 << rng.below(8);
        cases.push((flipped, 1 << 16));
        let mut dropped = block;
        let at = rng.below(dropped.len());
        dropped.remove(at);
        cases.push((dropped, 1 << 16));
    }
    assert_decodes_like_the_reference(&cases);
}
