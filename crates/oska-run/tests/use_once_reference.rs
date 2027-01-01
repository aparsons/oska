// SPDX-License-Identifier: Apache-2.0
//! A program with a use-once type and a `ref` parameter runs on the
//! interpreter, and, being in Oska Core since core IR version 8, on the
//! Lean reference too (`lean_reference.rs` runs every whole program of
//! this crate's tests on both and compares them). ADR 0082, #1386.

mod common;

use common::assert_runs;

#[test]
fn an_affine_value_is_read_by_ref_then_moved() {
    assert_runs(
        "affine struct Token { n: Int }\n\
         fn peek(ref t: Token) -> Int { t.n }\n\
         fn spend(t: Token) -> Int { t.n + 1 }\n\
         fn main(io: Stdout) {\n\
         \x20   let t = Token(n: 41)\n\
         \x20   let a = peek(t)\n\
         \x20   let b = spend(t)\n\
         \x20   if a == 41 {\n\
         \x20       if b == 42 {\n\
         \x20           let _ = io.println(\"41 42\")\n\
         \x20       }\n\
         \x20   }\n\
         }\n",
        &[],
        "41 42\n",
    );
}
