// SPDX-License-Identifier: Apache-2.0
//! The `wasm32` platform (ADR 0047): WASI 0.1 functions behind the
//! `std.rt` intrinsics.
//!
//! `wasm32` is an output target, not a [`crate::Target`]: the IR is
//! lowered with this platform's table and calls, and the `Syscall`
//! instruction's number then names the WASI call it stands for
//! (`wasm_flow.rs`). A number is Linux x86-64's where that system call
//! does the same thing (`write` is `fd_write`), so the IR keeps one
//! meaning for it; the four calls that Linux has no counterpart for
//! have numbers of their own, from [`ARGS_SIZES_GET`] up. A call that
//! `wasm32` cannot make yet is Linux's, which the backend refuses with
//! `E0390` until its ticket lands (files and directories, #980).

use super::linux::linux_x86_64_call;
use super::*;

/// `args_sizes_get(count, size)`.
pub const ARGS_SIZES_GET: u16 = 1000;
/// `args_get(argv, buf)`.
pub const ARGS_GET: u16 = 1001;
/// `environ_sizes_get(count, size)`.
pub const ENVIRON_SIZES_GET: u16 = 1002;
/// `environ_get(environ, buf)`.
pub const ENVIRON_GET: u16 = 1003;

/// `wasm32`: its table is `wasm32` in `std.rt`, with WASI's `errno`
/// numbers; a call WASI has no counterpart for is `ENOSYS` (52).
pub const WASM32: Platform = Platform {
    table: "wasm32",
    call: wasm32_call,
    imports: &[],
    errno: 0,
    error: ErrorRead::Address,
    absent: -52,
    start: Start::Stack,
};

/// Whether `call` is one of WASI's own, which no Unix has.
pub(super) fn wasi_only(call: Sys) -> bool {
    matches!(
        call,
        Sys::ArgsSizesGet | Sys::ArgsGet | Sys::EnvironSizesGet | Sys::EnvironGet
    )
}

/// Whether `call` belongs to Windows or to WASI alone: a Unix has none
/// of them.
pub(super) fn not_unix(call: Sys) -> bool {
    super::windows::windows_only(call) || wasi_only(call)
}

fn wasm32_call(call: Sys) -> OsCall {
    let number = match call {
        Sys::ArgsSizesGet => ARGS_SIZES_GET,
        Sys::ArgsGet => ARGS_GET,
        Sys::EnvironSizesGet => ENVIRON_SIZES_GET,
        Sys::EnvironGet => ENVIRON_GET,
        _ => return linux_x86_64_call(call),
    };
    OsCall::Trap {
        number,
        extra_args: &[],
    }
}
