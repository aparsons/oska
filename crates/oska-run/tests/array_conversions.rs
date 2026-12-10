// SPDX-License-Identifier: Apache-2.0
//! Array conversions (spec #1255, ticket #1294, ADR 0071): `to_bytes`,
//! checked `from_bytes` and checked `from_list`. Each program runs in the
//! interpreter and, where native executables run, natively; the two must
//! agree.

mod common;

use common::assert_runs;

#[test]
fn bytes_round_trip_through_an_array() {
    let src = r#"fn main(io: Stdout) -> Result<(), IoError> {
    let raw = Bytes.from_hex("01020304").unwrap_or(Bytes.new())
    let made: Result<Array<U8, 4>, ArrayLengthError> = Array.from_bytes(raw)
    match made {
        Ok(a) => {
            let back = a.to_bytes()
            let same = if back == raw { "true" } else { "false" }
            let n = a.len()
            let third = a.at(2).to_int()
            io.println("{n} {third} {same}")
        }
        Err(_) => io.println("error")
    }
}
"#;
    assert_runs(src, &[], "4 3 true\n");
}

#[test]
fn a_wrong_length_of_bytes_is_an_error_result() {
    let src = r#"fn main(io: Stdout) -> Result<(), IoError> {
    let raw = Bytes.from_hex("010203").unwrap_or(Bytes.new())
    let made: Result<Array<U8, 4>, ArrayLengthError> = Array.from_bytes(raw)
    match made {
        Ok(_) => io.println("ok")
        Err(e) => io.println("wanted {e.expected} found {e.found}")
    }
}
"#;
    assert_runs(src, &[], "wanted 4 found 3\n");
}

#[test]
fn a_list_converts_when_its_length_is_right() {
    let src = r#"fn main(io: Stdout) -> Result<(), IoError> {
    let good: Result<Array<Int, 3>, ArrayLengthError> = Array.from_list([7, 8, 9])
    let bad: Result<Array<Int, 3>, ArrayLengthError> = Array.from_list([7, 8])
    match good {
        Ok(a) => {
            let first = a.at(0)
            let n = a.len()
            io.println("{first} {n}")?
        }
        Err(_) => io.println("error")?
    }
    match bad {
        Ok(_) => io.println("ok")
        Err(e) => io.println("wanted {e.expected} found {e.found}")
    }
}
"#;
    assert_runs(src, &[], "7 3\nwanted 3 found 2\n");
}

#[test]
fn no_conversion_panics_on_an_empty_or_a_long_input() {
    let src = r#"fn show(io: Stdout, r: Result<Array<U8, 0>, ArrayLengthError>) -> Result<(), IoError> {
    match r {
        Ok(a) => {
            let n = a.len()
            io.println("ok {n}")
        }
        Err(e) => io.println("wanted {e.expected} found {e.found}")
    }
}

fn main(io: Stdout) -> Result<(), IoError> {
    show(io, Array.from_bytes(Bytes.new()))?
    show(io, Array.from_bytes(Bytes.zeroed(5000)))?
    show(io, Array.from_list([]))?
    show(io, Array.from_list([1, 2]))?
    let empty: Result<Array<U8, 2>, ArrayLengthError> = Array.from_bytes(Bytes.new())
    match empty {
        Ok(_) => io.println("ok")
        Err(e) => io.println("wanted {e.expected} found {e.found}")
    }
}
"#;
    assert_runs(
        src,
        &[],
        "ok 0\nwanted 0 found 5000\nok 0\nwanted 0 found 2\nwanted 2 found 0\n",
    );
}

#[test]
fn a_converted_array_does_not_alias_its_source_list() {
    let src = r#"fn main(io: Stdout) -> Result<(), IoError> {
    var xs = [1, 2, 3]
    let made: Result<Array<Int, 3>, ArrayLengthError> = Array.from_list(xs)
    xs.push(4)
    xs.set(0, 9)
    match made {
        Ok(a) => {
            let first = a.at(0)
            let n = a.len()
            io.println("{first} {n}")
        }
        Err(_) => io.println("error")
    }
}
"#;
    assert_runs(src, &[], "1 3\n");
}
