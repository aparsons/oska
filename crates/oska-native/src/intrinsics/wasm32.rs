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
//! `E0390`.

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

/// `path_open`.
pub const PATH_OPEN: u16 = 1004;
/// `fd_close`.
pub const FD_CLOSE: u16 = 1005;
/// `fd_readdir`.
pub const FD_READDIR: u16 = 1006;
/// `path_create_directory`.
pub const PATH_CREATE_DIRECTORY: u16 = 1007;
/// `path_remove_directory`.
pub const PATH_REMOVE_DIRECTORY: u16 = 1008;
/// `path_unlink_file`.
pub const PATH_UNLINK_FILE: u16 = 1009;
/// `fd_filestat_get`.
pub const FD_FILESTAT_GET: u16 = 1010;
/// `fd_filestat_set_size`.
pub const FD_FILESTAT_SET_SIZE: u16 = 1011;
/// `path_rename`.
pub const PATH_RENAME: u16 = 1012;
/// `fd_prestat_get`.
pub const FD_PRESTAT_GET: u16 = 1013;
/// `fd_prestat_dir_name`.
pub const FD_PRESTAT_DIR_NAME: u16 = 1014;
/// `fd_sync`.
pub const FD_SYNC: u16 = 1015;
/// `path_filestat_get`.
pub const PATH_FILESTAT_GET: u16 = 1016;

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
        Sys::ArgsSizesGet
            | Sys::ArgsGet
            | Sys::EnvironSizesGet
            | Sys::EnvironGet
            | Sys::PathOpen
            | Sys::FdClose
            | Sys::FdReaddir
            | Sys::PathCreateDirectory
            | Sys::PathRemoveDirectory
            | Sys::PathUnlinkFile
            | Sys::FdFilestatGet
            | Sys::FdFilestatSetSize
            | Sys::PathRename
            | Sys::FdPrestatGet
            | Sys::FdPrestatDirName
            | Sys::FdSync
            | Sys::PathFilestatGet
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
        Sys::PathOpen => PATH_OPEN,
        Sys::FdClose => FD_CLOSE,
        Sys::FdReaddir => FD_READDIR,
        Sys::PathCreateDirectory => PATH_CREATE_DIRECTORY,
        Sys::PathRemoveDirectory => PATH_REMOVE_DIRECTORY,
        Sys::PathUnlinkFile => PATH_UNLINK_FILE,
        Sys::FdFilestatGet => FD_FILESTAT_GET,
        Sys::FdFilestatSetSize => FD_FILESTAT_SET_SIZE,
        Sys::PathRename => PATH_RENAME,
        Sys::FdPrestatGet => FD_PRESTAT_GET,
        Sys::FdPrestatDirName => FD_PRESTAT_DIR_NAME,
        Sys::FdSync => FD_SYNC,
        Sys::PathFilestatGet => PATH_FILESTAT_GET,
        // The Unix file calls, which `std.rt` makes only where
        // `Platform.wasi` is false (its WASI paths use the calls above):
        // the platform has none of them, and a call made anyway fails
        // with `ENOSYS`, [`WASM32`]'s `absent`.
        Sys::Openat
        | Sys::Close
        | Sys::Mkdirat
        | Sys::ReadDir
        | Sys::CloseDir
        | Sys::Fstat
        | Sys::Ftruncate
        | Sys::Readlinkat
        | Sys::Unlinkat
        | Sys::Renameat
        | Sys::Getcwd
        | Sys::Fcntl
        | Sys::Flock
        | Sys::Fsync
        | Sys::Futex => return OsCall::Absent,
        _ => return linux_x86_64_call(call),
    };
    OsCall::Trap {
        number,
        extra_args: &[],
    }
}
