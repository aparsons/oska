// SPDX-License-Identifier: Apache-2.0
//! Oska's own WebAssembly encoder (ADR 0047): a core module, written
//! byte by byte, with no crate and no outside tool, as `elf.rs` and
//! `pe.rs` write their files (ADR 0011).
//!
//! A [`Module`] holds what the code reaches: the WASI 0.1 functions it
//! imports from `wasi_snapshot_preview1`, the body of `_start`, and the
//! bytes of linear memory it starts with. [`encode`] writes it. The
//! imports are sorted by name, so the module's authority reads from the
//! file, and the module exports `memory` and `_start`. The output
//! depends on the module alone, never on the host.

/// A WebAssembly value type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValType {
    I32,
    I64,
}

impl ValType {
    fn byte(self) -> u8 {
        match self {
            ValType::I32 => 0x7f,
            ValType::I64 => 0x7e,
        }
    }
}

/// The module every WASI 0.1 function is imported from.
pub const WASI_MODULE: &str = "wasi_snapshot_preview1";

/// A WASI 0.1 function the encoder can import. Add one per intrinsic
/// that needs it (ADR 0047); the list of imports is never wider than the
/// functions the code reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Wasi {
    /// `fd_write(fd, iovs, iovs_len, nwritten) -> errno`.
    FdWrite,
    /// `proc_exit(code)`: ends the program and does not return.
    ProcExit,
    /// `fd_read(fd, iovs, iovs_len, nread) -> errno`.
    FdRead,
    /// `clock_time_get(id, precision, time) -> errno`.
    ClockTimeGet,
    /// `random_get(buf, len) -> errno`.
    RandomGet,
    /// `args_get(argv, buf) -> errno`.
    ArgsGet,
    /// `args_sizes_get(count, size) -> errno`.
    ArgsSizesGet,
    /// `environ_get(environ, buf) -> errno`.
    EnvironGet,
    /// `environ_sizes_get(count, size) -> errno`.
    EnvironSizesGet,
    /// `path_open`.
    PathOpen,
    /// `fd_close`.
    FdClose,
    /// `fd_readdir`.
    FdReaddir,
    /// `path_create_directory`.
    PathCreateDirectory,
    /// `path_remove_directory`.
    PathRemoveDirectory,
    /// `path_unlink_file`.
    PathUnlinkFile,
    /// `fd_filestat_get`.
    FdFilestatGet,
    /// `fd_filestat_set_size`.
    FdFilestatSetSize,
    /// `path_rename`.
    PathRename,
    /// `fd_prestat_get`.
    FdPrestatGet,
    /// `fd_prestat_dir_name`.
    FdPrestatDirName,
    /// `fd_sync`.
    FdSync,
    /// `path_filestat_get`.
    PathFilestatGet,
}

impl Wasi {
    /// The function's name in `wasi_snapshot_preview1`.
    pub fn name(self) -> &'static str {
        match self {
            Wasi::FdWrite => "fd_write",
            Wasi::ProcExit => "proc_exit",
            Wasi::FdRead => "fd_read",
            Wasi::ClockTimeGet => "clock_time_get",
            Wasi::RandomGet => "random_get",
            Wasi::ArgsGet => "args_get",
            Wasi::ArgsSizesGet => "args_sizes_get",
            Wasi::EnvironGet => "environ_get",
            Wasi::EnvironSizesGet => "environ_sizes_get",
            Wasi::PathOpen => "path_open",
            Wasi::FdClose => "fd_close",
            Wasi::FdReaddir => "fd_readdir",
            Wasi::PathCreateDirectory => "path_create_directory",
            Wasi::PathRemoveDirectory => "path_remove_directory",
            Wasi::PathUnlinkFile => "path_unlink_file",
            Wasi::FdFilestatGet => "fd_filestat_get",
            Wasi::FdFilestatSetSize => "fd_filestat_set_size",
            Wasi::PathRename => "path_rename",
            Wasi::FdPrestatGet => "fd_prestat_get",
            Wasi::FdPrestatDirName => "fd_prestat_dir_name",
            Wasi::FdSync => "fd_sync",
            Wasi::PathFilestatGet => "path_filestat_get",
        }
    }

    /// Its parameters and results.
    pub(crate) fn signature(self) -> (&'static [ValType], &'static [ValType]) {
        match self {
            Wasi::FdWrite | Wasi::FdRead => (&[ValType::I32; 4], &[ValType::I32]),
            Wasi::ClockTimeGet => (&[ValType::I32, ValType::I64, ValType::I32], &[ValType::I32]),
            Wasi::RandomGet
            | Wasi::ArgsGet
            | Wasi::ArgsSizesGet
            | Wasi::EnvironGet
            | Wasi::EnvironSizesGet => (&[ValType::I32; 2], &[ValType::I32]),
            Wasi::ProcExit => (&[ValType::I32], &[]),
            Wasi::PathOpen => (
                &[
                    ValType::I32,
                    ValType::I32,
                    ValType::I32,
                    ValType::I32,
                    ValType::I32,
                    ValType::I64,
                    ValType::I64,
                    ValType::I32,
                    ValType::I32,
                ],
                &[ValType::I32],
            ),
            Wasi::PathFilestatGet => (&[ValType::I32; 5], &[ValType::I32]),
            Wasi::FdClose | Wasi::FdSync => (&[ValType::I32], &[ValType::I32]),
            Wasi::FdReaddir => (
                &[
                    ValType::I32,
                    ValType::I32,
                    ValType::I32,
                    ValType::I64,
                    ValType::I32,
                ],
                &[ValType::I32],
            ),
            Wasi::PathCreateDirectory
            | Wasi::PathRemoveDirectory
            | Wasi::PathUnlinkFile
            | Wasi::FdPrestatDirName => (&[ValType::I32; 3], &[ValType::I32]),
            Wasi::FdFilestatGet | Wasi::FdPrestatGet => (&[ValType::I32; 2], &[ValType::I32]),
            Wasi::FdFilestatSetSize => (&[ValType::I32, ValType::I64], &[ValType::I32]),
            Wasi::PathRename => (&[ValType::I32; 6], &[ValType::I32]),
        }
    }
}

/// A module before it is written.
#[derive(Debug, Default, Clone)]
pub struct Module {
    /// The WASI functions the code calls. [`encode`] sorts and
    /// deduplicates them; a call refers to one by its index in
    /// [`Module::imports`] after that ([`Module::index_of`]).
    pub imports: Vec<Wasi>,
    /// The body of `_start`, with no locals and no result: instructions
    /// without the closing `end`.
    pub start: Vec<u8>,
    /// Bytes placed in linear memory at an offset, before `_start` runs.
    pub data: Vec<(u32, Vec<u8>)>,
    /// The pages of 64 KiB the memory starts with.
    pub pages: u32,
    /// The functions the code defines, after `_start` in the function
    /// index space: a call reaches function `k` by
    /// [`Module::function_index`].
    pub functions: Vec<Function>,
    /// The mutable `i64` globals the code uses, by index, with the value
    /// each starts at: none unless the code counts call depth or returns
    /// a second result.
    pub globals: Vec<i64>,
    /// The functions a call through a function value can reach, as
    /// indices in the function index space: slot `k + 1` of the one
    /// table holds `table[k]`, and slot 0 stays empty, so that the word 0
    /// is never a function. Empty: no table.
    pub table: Vec<u32>,
    /// The parameter counts of the calls through a function value
    /// ([`call_indirect`]): each is a type of that many `i64` parameters
    /// and one `i64` result, after the functions' own types
    /// ([`Module::indirect_type`]).
    pub indirect: Vec<u32>,
    /// The most pages the memory may grow to, if the module limits it.
    pub max_pages: Option<u32>,
}

/// A function the code defines. Every parameter, local and result is an
/// `i64`: the backend's word (`ir.rs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    /// The name it is exported under, if any.
    pub export: Option<String>,
    /// How many `i64` parameters it takes.
    pub params: u32,
    /// How many `i64` locals it has besides its parameters.
    pub locals: u32,
    /// Whether it returns one `i64`.
    pub result: bool,
    /// The instructions of its body, without the closing `end`.
    pub body: Vec<u8>,
}

impl Module {
    /// The imports as the module has them: sorted by name, once each.
    pub fn sorted_imports(&self) -> Vec<Wasi> {
        let mut imports = self.imports.clone();
        imports.sort_by_key(|i| i.name());
        imports.dedup();
        imports
    }

    /// The function index of `import` in the written module.
    #[expect(
        clippy::expect_used,
        reason = "the lowering only calls imports that it recorded in `Module::imports`"
    )]
    pub fn index_of(&self, import: Wasi) -> u32 {
        self.sorted_imports()
            .iter()
            .position(|i| *i == import)
            .expect("the code reaches only imports the module lists") as u32
    }

    /// The type index of a call through a function value that passes
    /// `arity` arguments: the imports' types, `_start`'s, the functions'
    /// own, then these in [`Module::indirect`]'s order.
    pub fn indirect_type(&self, arity: u32) -> u32 {
        #[expect(
            clippy::expect_used,
            reason = "the lowering only makes the indirect calls that it recorded in `Module::indirect`"
        )]
        let at = self
            .indirect
            .iter()
            .position(|a| *a == arity)
            .expect("the code makes only the calls the module lists");
        (self.sorted_imports().len() + 1 + self.functions.len() + at) as u32
    }

    /// The function index of [`Module::functions`]`[k]` in the written
    /// module: the imports, then `_start`, then the functions in order.
    pub fn function_index(&self, k: usize) -> u32 {
        self.sorted_imports().len() as u32 + 1 + k as u32
    }
}

// ---- Instructions --------------------------------------------------------------

/// `i32.const value`.
pub fn i32_const(out: &mut Vec<u8>, value: i32) {
    out.push(0x41);
    sleb(out, i64::from(value));
}

/// `call function`.
pub fn call(out: &mut Vec<u8>, function: u32) {
    out.push(0x10);
    uleb(out, u64::from(function));
}

/// `i64.const value`.
pub fn i64_const(out: &mut Vec<u8>, value: i64) {
    out.push(0x42);
    sleb(out, value);
}

/// `local.get index`.
pub fn local_get(out: &mut Vec<u8>, index: u32) {
    out.push(0x20);
    uleb(out, u64::from(index));
}

/// `local.set index`.
pub fn local_set(out: &mut Vec<u8>, index: u32) {
    out.push(0x21);
    uleb(out, u64::from(index));
}

/// `global.get index`.
pub fn global_get(out: &mut Vec<u8>, index: u32) {
    out.push(0x23);
    uleb(out, u64::from(index));
}

/// `global.set index`.
pub fn global_set(out: &mut Vec<u8>, index: u32) {
    out.push(0x24);
    uleb(out, u64::from(index));
}

/// `call_indirect` through the one table, of type `type_index`.
pub fn call_indirect(out: &mut Vec<u8>, type_index: u32) {
    out.push(0x11);
    uleb(out, u64::from(type_index));
    out.push(0x00);
}

/// A memory access instruction `opcode` with the alignment hint 0 (any
/// address is valid) and `offset`.
pub fn memory_access(out: &mut Vec<u8>, opcode: u8, offset: u32) {
    out.push(opcode);
    uleb(out, 0);
    uleb(out, u64::from(offset));
}

/// `drop`.
pub fn drop_value(out: &mut Vec<u8>) {
    out.push(0x1a);
}

// ---- The file ------------------------------------------------------------------

/// The module's bytes.
pub fn encode(module: &Module) -> Vec<u8> {
    let imports = module.sorted_imports();
    let mut out = b"\0asm\x01\0\0\0".to_vec();

    // Types: one per import, then `_start`'s `() -> ()`.
    let mut types = Vec::new();
    uleb(
        &mut types,
        (imports.len() + 1 + module.functions.len() + module.indirect.len()) as u64,
    );
    for import in &imports {
        let (params, results) = import.signature();
        types.push(0x60);
        vector(&mut types, params.iter().map(|t| t.byte()));
        vector(&mut types, results.iter().map(|t| t.byte()));
    }
    types.extend([0x60, 0, 0]);
    for function in &module.functions {
        types.push(0x60);
        vector(
            &mut types,
            (0..function.params).map(|_| ValType::I64.byte()),
        );
        vector(
            &mut types,
            (0..u32::from(function.result)).map(|_| ValType::I64.byte()),
        );
    }
    for arity in &module.indirect {
        types.push(0x60);
        vector(&mut types, (0..*arity).map(|_| ValType::I64.byte()));
        vector(&mut types, [ValType::I64.byte()].into_iter());
    }
    section(&mut out, 1, &types);

    if !imports.is_empty() {
        let mut section_bytes = Vec::new();
        uleb(&mut section_bytes, imports.len() as u64);
        for (type_index, import) in imports.iter().enumerate() {
            name(&mut section_bytes, WASI_MODULE);
            name(&mut section_bytes, import.name());
            section_bytes.push(0x00);
            uleb(&mut section_bytes, type_index as u64);
        }
        section(&mut out, 2, &section_bytes);
    }

    // Functions: `_start`, of the last type.
    let mut functions = Vec::new();
    uleb(&mut functions, 1 + module.functions.len() as u64);
    for type_index in imports.len()..=imports.len() + module.functions.len() {
        uleb(&mut functions, type_index as u64);
    }
    section(&mut out, 3, &functions);

    // Table: one of function references, when a call may go through a
    // function value.
    if !module.table.is_empty() {
        let mut table = Vec::new();
        uleb(&mut table, 1);
        table.push(0x70);
        table.push(0x00);
        uleb(&mut table, module.table.len() as u64 + 1);
        section(&mut out, 4, &table);
    }

    // Memory: one, with a minimum and, if the module limits it, a maximum.
    let mut memory = Vec::new();
    uleb(&mut memory, 1);
    match module.max_pages {
        None => memory.push(0x00),
        Some(max) => {
            memory.push(0x01);
            uleb(&mut memory, u64::from(module.pages));
            uleb(&mut memory, u64::from(max.max(module.pages)));
        }
    }
    if module.max_pages.is_none() {
        uleb(&mut memory, u64::from(module.pages));
    }
    section(&mut out, 5, &memory);

    if !module.globals.is_empty() {
        let mut globals = Vec::new();
        uleb(&mut globals, module.globals.len() as u64);
        for value in &module.globals {
            // `i64`, mutable, initialised by a constant.
            globals.extend([ValType::I64.byte(), 0x01]);
            i64_const(&mut globals, *value);
            globals.push(0x0b);
        }
        section(&mut out, 6, &globals);
    }

    // Exports, sorted by name so the bytes never depend on the order the
    // code was written in: `_start` (0x5f) comes before `memory` (0x6d).
    let mut named: Vec<(&str, u8, u32)> =
        vec![("_start", 0x00, imports.len() as u32), ("memory", 0x02, 0)];
    for (k, function) in module.functions.iter().enumerate() {
        if let Some(export) = &function.export {
            named.push((export, 0x00, module.function_index(k)));
        }
    }
    named.sort_by_key(|(name, _, _)| *name);
    let mut exports = Vec::new();
    uleb(&mut exports, named.len() as u64);
    for (export, kind, index) in named {
        name(&mut exports, export);
        exports.push(kind);
        uleb(&mut exports, u64::from(index));
    }
    section(&mut out, 7, &exports);

    if !module.table.is_empty() {
        let mut elements = Vec::new();
        uleb(&mut elements, 1);
        elements.push(0x00);
        i32_const(&mut elements, 1);
        elements.push(0x0b);
        uleb(&mut elements, module.table.len() as u64);
        for index in &module.table {
            uleb(&mut elements, u64::from(*index));
        }
        section(&mut out, 9, &elements);
    }

    let mut body = vec![0x00];
    body.extend(&module.start);
    body.push(0x0b);
    let mut code = Vec::new();
    uleb(&mut code, 1 + module.functions.len() as u64);
    uleb(&mut code, body.len() as u64);
    code.extend(body);
    for function in &module.functions {
        let mut body = Vec::new();
        if function.locals == 0 {
            body.push(0x00);
        } else {
            body.push(0x01);
            uleb(&mut body, u64::from(function.locals));
            body.push(ValType::I64.byte());
        }
        body.extend(&function.body);
        body.push(0x0b);
        uleb(&mut code, body.len() as u64);
        code.extend(body);
    }
    section(&mut out, 10, &code);

    if !module.data.is_empty() {
        let mut data = Vec::new();
        uleb(&mut data, module.data.len() as u64);
        for (at, bytes) in &module.data {
            data.push(0x00);
            #[expect(
                clippy::expect_used,
                reason = "the only data segment is the read-only data, which is placed at the small constant `RODATA`"
            )]
            let at = i32::try_from(*at).expect("a data offset fits in i32");
            i32_const(&mut data, at);
            data.push(0x0b);
            uleb(&mut data, bytes.len() as u64);
            data.extend(bytes);
        }
        section(&mut out, 11, &data);
    }
    out
}

fn section(out: &mut Vec<u8>, id: u8, bytes: &[u8]) {
    out.push(id);
    uleb(out, bytes.len() as u64);
    out.extend(bytes);
}

fn name(out: &mut Vec<u8>, text: &str) {
    uleb(out, text.len() as u64);
    out.extend(text.as_bytes());
}

fn vector(out: &mut Vec<u8>, items: impl ExactSizeIterator<Item = u8>) {
    uleb(out, items.len() as u64);
    out.extend(items);
}

/// Unsigned LEB128.
pub fn uleb(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

/// Signed LEB128.
pub fn sleb(out: &mut Vec<u8>, mut value: i64) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        let done = (value == 0 && byte & 0x40 == 0) || (value == -1 && byte & 0x40 != 0);
        if done {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leb128_matches_the_specification_examples() {
        let mut out = Vec::new();
        uleb(&mut out, 624_485);
        assert_eq!(out, [0xe5, 0x8e, 0x26]);
        out.clear();
        sleb(&mut out, -123_456);
        assert_eq!(out, [0xc0, 0xbb, 0x78]);
        out.clear();
        sleb(&mut out, 63);
        sleb(&mut out, 64);
        sleb(&mut out, -64);
        sleb(&mut out, -65);
        assert_eq!(out, [0x3f, 0xc0, 0x00, 0x40, 0xbf, 0x7f]);
    }

    #[test]
    fn a_module_with_no_imports_has_no_import_section() {
        let bytes = encode(&Module {
            pages: 1,
            ..Module::default()
        });
        assert_eq!(&bytes[..8], b"\0asm\x01\0\0\0");
        assert!(!bytes.windows(22).any(|w| w == WASI_MODULE.as_bytes()));
    }

    #[test]
    fn imports_are_sorted_and_listed_once() {
        let module = Module {
            imports: vec![Wasi::FdWrite, Wasi::FdWrite],
            ..Module::default()
        };
        assert_eq!(module.sorted_imports(), [Wasi::FdWrite]);
    }
}
