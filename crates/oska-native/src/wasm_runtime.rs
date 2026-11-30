// SPDX-License-Identifier: Apache-2.0
//! The runtime pieces of the `wasm32` backend (ADR 0047, ticket #978): the
//! module around a program's functions, with linear memory, and the few
//! functions that `std.rt`'s system calls reach.
//!
//! # Memory
//!
//! ```text
//! 0   .. 16   scratch: the `iovec` and the byte count of `fd_write`
//! 16  .. 32   never used, so that the address 0 and its neighbours are
//!             no object
//! 32  ..      rodata (text literals, static objects), then the writable
//!             data (the runtime's globals), each from a multiple of 8
//! page edge   the heap: pages that `memory.grow` gives, which is what
//!             `std.rt`'s `mmap` is here (`mmap_helper`)
//! ```
//!
//! The allocator, the reference counts, copy-on-write and the call stack's
//! records are `std.rt`'s Oska code, the same as on every other target
//! (`rt.osk`): only its system calls differ. `mmap` is `memory.grow`,
//! `munmap` gives nothing back (a WebAssembly memory never shrinks, and
//! `std.rt` keeps the last freed large mapping for reuse), `write` and
//! `read` are `fd_write` and `fd_read`, `clock_gettime` is
//! `clock_time_get`, `getrandom` is `random_get`, `exit_group` is
//! `proc_exit`, and the four calls of `process_init_wasi` are WASI's
//! arguments and environment (ticket #979). `ioctl` is answered `ENOTTY`
//! without a call: no standard stream is a terminal. A call's failure is
//! the negative WASI `errno`, which `std.rt`'s `wasm32` table words, as
//! the other platforms' tables word theirs (ADR 0014).
//!
//! # What is in globals
//!
//! Global 0 counts how many more calls may nest, [`Inst::Enter`]'s count
//! (the interpreter's limit, [`crate::MAX_CALL_DEPTH`]); global 1 holds the
//! second result of a function that returns a pair.

use crate::ir::{self, Inst, Symbol};
use crate::wasm::{self, Wasi};
use crate::wasm_flow::{self, Files, FlowError, Helpers, Memory, DEPTH_GLOBAL, SECOND_GLOBAL};

/// Where `fd_write`'s `iovec` and byte count are.
const SCRATCH: i32 = 0;
/// Where the program's read-only data starts.
const RODATA: u32 = 32;
/// The bytes of a WebAssembly page.
const PAGE: u64 = 65536;
/// The pages the call stack's records need (`std.rt`'s `frames_init`:
/// eight bytes for each of [`crate::MAX_CALL_DEPTH`] and a few more).
const FRAMES_PAGES: u64 = 8;

/// A program's memory image.
pub struct Image<'a> {
    /// [`ir::Module::rodata`].
    pub rodata: &'a [u8],
    /// The bytes of zero-initialised writable data.
    pub data: u32,
    /// How many calls may nest.
    pub depth: u32,
    /// Under `--max-memory`, what the run may hold: the module's memory
    /// may then grow to no more than a small multiple of it, past which
    /// the runtime's own count (`P0040`) has long panicked.
    pub memory_limit: Option<u64>,
}

/// The module of `functions`, the program's, whose entry point is
/// `functions[entry]`: it takes no argument and never returns, ending the
/// program by `proc_exit`.
pub fn program_module(
    functions: &[ir::Function],
    entry: ir::FnId,
    image: &Image<'_>,
) -> Result<wasm::Module, FlowError> {
    let mut module = wasm::Module::default();
    let mut mmap = false;
    let mut function_values = false;
    let mut arities: Vec<u32> = Vec::new();
    // The WASI imports the calls reach, and the helper functions that
    // some of them need (a helper is a function of the module that wraps
    // one or two imports).
    let mut wanted: Vec<Wasi> = Vec::new();
    let mut helper_calls: Vec<u16> = Vec::new();
    for inst in functions.iter().flat_map(|f| &f.insts) {
        match inst {
            Inst::Syscall { number: 9, .. } => mmap = true,
            Inst::Syscall { number, .. } => {
                if let Some(import) = import_of(*number) {
                    wanted.push(import);
                    if matches!(*number, 0 | 1 | 228) {
                        helper_calls.push(*number);
                    }
                }
            }
            Inst::Addr {
                symbol: Symbol::Function(_),
                ..
            } => function_values = true,
            Inst::CallIndirect { args, .. } => {
                function_values = true;
                let arity = args.len() as u32;
                if !arities.contains(&arity) {
                    arities.push(arity);
                }
            }
            _ => {}
        }
    }
    helper_calls.sort_unstable();
    helper_calls.dedup();
    module.imports = wanted;
    let has = |import: Wasi| module.imports.contains(&import);
    let direct = |import: Wasi| has(import).then(|| module.index_of(import));
    let base = module.function_index(0);
    let mut next = base + functions.len() as u32;
    let mut helpers = Helpers {
        exit: direct(Wasi::ProcExit),
        random: direct(Wasi::RandomGet),
        args_sizes: direct(Wasi::ArgsSizesGet),
        args: direct(Wasi::ArgsGet),
        environ_sizes: direct(Wasi::EnvironSizesGet),
        environ: direct(Wasi::EnvironGet),
        files: Files {
            path_open: direct(Wasi::PathOpen),
            fd_close: direct(Wasi::FdClose),
            fd_readdir: direct(Wasi::FdReaddir),
            path_create_directory: direct(Wasi::PathCreateDirectory),
            path_remove_directory: direct(Wasi::PathRemoveDirectory),
            path_unlink_file: direct(Wasi::PathUnlinkFile),
            fd_filestat_get: direct(Wasi::FdFilestatGet),
            fd_filestat_set_size: direct(Wasi::FdFilestatSetSize),
            path_rename: direct(Wasi::PathRename),
            fd_prestat_get: direct(Wasi::FdPrestatGet),
            fd_prestat_dir_name: direct(Wasi::FdPrestatDirName),
            fd_sync: direct(Wasi::FdSync),
            path_filestat_get: direct(Wasi::PathFilestatGet),
        },
        ..Helpers::default()
    };
    // The helpers follow the program's functions, in the order of their
    // numbers (`helper_calls`), then `mmap`.
    for number in &helper_calls {
        match number {
            0 => helpers.read = Some(next),
            1 => helpers.write = Some(next),
            _ => helpers.clock = Some(next),
        }
        next += 1;
    }
    if mmap {
        helpers.mmap = Some(next);
    }
    let total = functions.len() as u32 + helper_calls.len() as u32 + u32::from(mmap);
    let imports = module.sorted_imports().len() as u32;
    arities.sort_unstable();
    let indirect_type = |arity: u32| {
        let at = arities.iter().position(|a| *a == arity).unwrap_or(0) as u32;
        imports + 1 + total + at
    };

    // The image.
    let data = (RODATA as usize + image.rodata.len()).next_multiple_of(8) as u32;
    let end = u64::from(data) + u64::from(image.data);
    let pages = end.div_ceil(PAGE).max(1);
    let memory = Memory {
        rodata: RODATA,
        data,
        helpers,
        indirect_type: &indirect_type,
    };
    let index_of = move |id: ir::FnId| base + id as u32;
    for function in functions {
        let lowered = wasm_flow::lower_in(function, &index_of, Some(&memory))?;
        module.functions.push(wasm::Function {
            export: None,
            params: lowered.params,
            locals: lowered.locals,
            result: true,
            body: lowered.body(),
        });
    }
    for number in &helper_calls {
        let function = match number {
            0 => io_helper(module.index_of(Wasi::FdRead)),
            1 => io_helper(module.index_of(Wasi::FdWrite)),
            _ => clock_helper(module.index_of(Wasi::ClockTimeGet)),
        };
        module.functions.push(function);
    }
    if mmap {
        module.functions.push(mmap_helper());
    }
    module.indirect = arities.clone();
    module.pages = pages as u32;
    module.max_pages = image.memory_limit.map(|limit| {
        let room = limit
            .saturating_mul(2)
            .saturating_add(4 << 20)
            .div_ceil(PAGE);
        (pages + FRAMES_PAGES + room).min(65536) as u32
    });
    module.globals = vec![i64::from(image.depth), 0];
    debug_assert_eq!((DEPTH_GLOBAL, SECOND_GLOBAL), (0, 1));
    if function_values {
        module.table = (0..functions.len()).map(index_of).collect();
    }
    if !image.rodata.is_empty() {
        module.data.push((RODATA, image.rodata.to_vec()));
    }
    wasm::call(&mut module.start, index_of(entry));
    wasm::drop_value(&mut module.start);
    Ok(module)
}

/// The WASI function that the system call `number` (Linux x86-64's, or
/// `wasm32`'s own, [`crate::intrinsics::WASM32`]) is, when it is one.
fn import_of(number: u16) -> Option<Wasi> {
    use crate::intrinsics::{
        ARGS_GET, ARGS_SIZES_GET, ENVIRON_GET, ENVIRON_SIZES_GET, FD_CLOSE, FD_FILESTAT_GET,
        FD_FILESTAT_SET_SIZE, FD_PRESTAT_DIR_NAME, FD_PRESTAT_GET, FD_READDIR, FD_SYNC,
        PATH_CREATE_DIRECTORY, PATH_FILESTAT_GET, PATH_OPEN, PATH_REMOVE_DIRECTORY, PATH_RENAME,
        PATH_UNLINK_FILE,
    };
    Some(match number {
        0 => Wasi::FdRead,
        1 => Wasi::FdWrite,
        228 => Wasi::ClockTimeGet,
        231 => Wasi::ProcExit,
        318 => Wasi::RandomGet,
        ARGS_SIZES_GET => Wasi::ArgsSizesGet,
        ARGS_GET => Wasi::ArgsGet,
        ENVIRON_SIZES_GET => Wasi::EnvironSizesGet,
        ENVIRON_GET => Wasi::EnvironGet,
        PATH_OPEN => Wasi::PathOpen,
        FD_CLOSE => Wasi::FdClose,
        FD_READDIR => Wasi::FdReaddir,
        PATH_CREATE_DIRECTORY => Wasi::PathCreateDirectory,
        PATH_REMOVE_DIRECTORY => Wasi::PathRemoveDirectory,
        PATH_UNLINK_FILE => Wasi::PathUnlinkFile,
        FD_FILESTAT_GET => Wasi::FdFilestatGet,
        FD_FILESTAT_SET_SIZE => Wasi::FdFilestatSetSize,
        PATH_RENAME => Wasi::PathRename,
        FD_PRESTAT_GET => Wasi::FdPrestatGet,
        FD_PRESTAT_DIR_NAME => Wasi::FdPrestatDirName,
        FD_SYNC => Wasi::FdSync,
        PATH_FILESTAT_GET => Wasi::PathFilestatGet,
        _ => return None,
    })
}

/// `write(fd, buf, count) -> i64` by `fd_write`, or `read` by `fd_read`
/// (the two have one shape): one call with one `iovec`. The bytes
/// moved, or the negative WASI `errno`, which `std.rt`'s `wasm32` table
/// words (ADR 0014).
fn io_helper(call: u32) -> wasm::Function {
    let mut b = Vec::new();
    let (fd, buf, count, errno) = (0, 1, 2, 3);
    // iovec = { buf, count } at SCRATCH.
    for (local, at) in [(buf, 0), (count, 4)] {
        wasm::i32_const(&mut b, SCRATCH);
        wasm::local_get(&mut b, local);
        b.push(0xa7); // i32.wrap_i64
        wasm::memory_access(&mut b, 0x36, at); // i32.store
    }
    wasm::local_get(&mut b, fd);
    b.push(0xa7);
    wasm::i32_const(&mut b, SCRATCH);
    wasm::i32_const(&mut b, 1);
    wasm::i32_const(&mut b, SCRATCH + 8);
    wasm::call(&mut b, call);
    b.push(0xad); // i64.extend_i32_u
    wasm::local_set(&mut b, errno);
    wasm::local_get(&mut b, errno);
    b.push(0x50); // i64.eqz
    b.extend([0x04, 0x7e]); // if (result i64)
    wasm::i32_const(&mut b, SCRATCH + 8);
    wasm::memory_access(&mut b, 0x28, 0); // i32.load
    b.push(0xad);
    b.push(0x05); // else
    wasm::i64_const(&mut b, 0);
    wasm::local_get(&mut b, errno);
    b.push(0x7d); // i64.sub
    b.push(0x0b); // end
    wasm::Function {
        export: None,
        params: 3,
        locals: 1,
        result: true,
        body: b,
    }
}

/// `clock_gettime(clock, tp) -> i64`: `clock_time_get`'s nanoseconds as a
/// `struct timespec` of seconds and nanoseconds at `tp`. `0`, or the
/// negative WASI `errno`. WASI's realtime clock is 0 and its monotonic
/// clock 1, which are Linux's `CLOCK_REALTIME` and `CLOCK_MONOTONIC`.
fn clock_helper(clock_time_get: u32) -> wasm::Function {
    let mut b = Vec::new();
    let (clock, tp, errno, nanos) = (0, 1, 2, 3);
    wasm::local_get(&mut b, clock);
    b.push(0xa7); // i32.wrap_i64
    wasm::i64_const(&mut b, 1); // precision: a nanosecond
    wasm::i32_const(&mut b, SCRATCH + 8);
    wasm::call(&mut b, clock_time_get);
    b.push(0xad); // i64.extend_i32_u
    wasm::local_set(&mut b, errno);
    wasm::local_get(&mut b, errno);
    b.push(0x50); // i64.eqz
    b.extend([0x04, 0x7e]); // if (result i64)
    wasm::i32_const(&mut b, SCRATCH + 8);
    wasm::memory_access(&mut b, 0x29, 0); // i64.load
    wasm::local_set(&mut b, nanos);
    for (at, op) in [(0, 0x80), (8, 0x82)] {
        // tp[at] = nanos / 1e9 (i64.div_u), nanos % 1e9 (i64.rem_u)
        wasm::local_get(&mut b, tp);
        b.push(0xa7);
        wasm::local_get(&mut b, nanos);
        wasm::i64_const(&mut b, 1_000_000_000);
        b.push(op);
        wasm::memory_access(&mut b, 0x37, at); // i64.store
    }
    wasm::i64_const(&mut b, 0);
    b.push(0x05); // else
    wasm::i64_const(&mut b, 0);
    wasm::local_get(&mut b, errno);
    b.push(0x7d); // i64.sub
    b.push(0x0b); // end
    wasm::Function {
        export: None,
        params: 2,
        locals: 2,
        result: true,
        body: b,
    }
}

/// `mmap(length) -> i64`: `length` bytes, rounded up to pages, of fresh
/// zeroed memory, as the address of the first, or `-ENOMEM` when the
/// memory cannot grow (the engine's limit, or the module's own, set by
/// `--max-memory`).
fn mmap_helper() -> wasm::Function {
    // WASI's `NOMEM`.
    const ENOMEM: i64 = 48;
    let mut b = Vec::new();
    let (length, grown) = (0, 1);
    // More than 4 GiB less a page cannot be an address.
    wasm::local_get(&mut b, length);
    wasm::i64_const(&mut b, 0xffff_0000);
    b.push(0x56); // i64.gt_u
    b.extend([0x04, 0x40]); // if
    wasm::i64_const(&mut b, -ENOMEM);
    b.push(0x0f); // return
    b.push(0x0b);
    wasm::local_get(&mut b, length);
    wasm::i64_const(&mut b, (PAGE - 1) as i64);
    b.push(0x7c); // i64.add
    wasm::i64_const(&mut b, 16);
    b.push(0x88); // i64.shr_u
    b.push(0xa7); // i32.wrap_i64
    b.extend([0x40, 0x00]); // memory.grow
    b.push(0xac); // i64.extend_i32_s: -1 stays -1
    wasm::local_set(&mut b, grown);
    wasm::local_get(&mut b, grown);
    wasm::i64_const(&mut b, -1);
    b.push(0x51); // i64.eq
    b.extend([0x04, 0x40]);
    wasm::i64_const(&mut b, -ENOMEM);
    b.push(0x0f);
    b.push(0x0b);
    wasm::local_get(&mut b, grown);
    wasm::i64_const(&mut b, 16);
    b.push(0x86); // i64.shl
    wasm::Function {
        export: None,
        params: 1,
        locals: 1,
        result: true,
        body: b,
    }
}
