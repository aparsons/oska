// SPDX-License-Identifier: Apache-2.0
//! A check parses the `std` modules it needs and no others (#1067): the
//! prelude names moved into `std` modules, and a check that parsed all of
//! them for every program made `oskac build` of a small program twice as
//! slow. This file has one test because the count is of the whole process.

use oska_check::builtins::{is_capability, parsed_std_modules};

#[test]
fn a_small_program_parses_no_std_module_it_does_not_use() {
    assert!(is_capability("Fs"));
    assert!(is_capability("Budget"));
    let report = oska_check::check_module(
        "fn main(io: Stdout) -> Result<(), IoError> {\n    io.println(\"hi\")\n}\n",
    );
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    let parsed = parsed_std_modules();
    // `std.budget`, `std.proc` and `std.sched` declare capabilities: asking
    // for the capabilities parses the modules that write `#[capability]`.
    assert!(
        parsed <= 3,
        "{parsed} std modules were parsed for a program that imports none"
    );
}
