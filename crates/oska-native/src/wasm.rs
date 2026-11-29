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
}

impl Wasi {
    /// The function's name in `wasi_snapshot_preview1`.
    pub fn name(self) -> &'static str {
        match self {
            Wasi::FdWrite => "fd_write",
            Wasi::ProcExit => "proc_exit",
        }
    }

    /// Its parameters and results.
    fn signature(self) -> (&'static [ValType], &'static [ValType]) {
        match self {
            Wasi::FdWrite => (&[ValType::I32; 4], &[ValType::I32]),
            Wasi::ProcExit => (&[ValType::I32], &[]),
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
    pub fn index_of(&self, import: Wasi) -> u32 {
        self.sorted_imports()
            .iter()
            .position(|i| *i == import)
            .expect("the code reaches only imports the module lists") as u32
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
        (imports.len() + 1 + module.functions.len()) as u64,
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

    // Memory: one, with a minimum and no maximum.
    let mut memory = Vec::new();
    uleb(&mut memory, 1);
    memory.push(0x00);
    uleb(&mut memory, u64::from(module.pages));
    section(&mut out, 5, &memory);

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
            i32_const(&mut data, *at as i32);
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
