// SPDX-License-Identifier: Apache-2.0
//! The tables of names that other languages use for an Oska method or
//! type (ticket #1456). They only choose what an error about a name that
//! is already unknown suggests, so they never change what is accepted.
//!
//! `crates/oskac/tests/foreign_names.rs` compiles every entry, so each
//! target exists and takes the call shape the entry implies. No target is
//! `assume_trusted` or `expose`: an error never suggests either.

/// A method of the type `receiver`, under the names other languages give
/// it.
pub struct ForeignMethod {
    pub receiver: &'static str,
    pub method: &'static str,
    pub foreign: &'static [&'static str],
}

/// A type, under the names other languages give it, with how many type
/// arguments it takes.
pub struct ForeignType {
    pub ty: &'static str,
    pub arity: usize,
    pub foreign: &'static [&'static str],
}

pub const METHODS: &[ForeignMethod] = &[
    method("String", "len", &["length", "size"]),
    method("String", "trim", &["strip"]),
    method("String", "trim_start", &["trimStart", "trimLeft", "lstrip"]),
    method("String", "trim_end", &["trimEnd", "trimRight", "rstrip"]),
    method(
        "String",
        "to_lowercase",
        &["lower", "toLowerCase", "to_lower", "downcase"],
    ),
    method(
        "String",
        "to_uppercase",
        &["upper", "toUpperCase", "to_upper", "upcase"],
    ),
    method("String", "contains", &["includes"]),
    method("String", "starts_with", &["startswith"]),
    method("String", "ends_with", &["endswith"]),
    method("String", "find", &["indexOf", "index_of"]),
    method("String", "slice", &["substring"]),
    method("String", "replace", &["replaceAll", "replace_all"]),
    method("String", "lines", &["splitlines"]),
    method("String", "to_bytes", &["encode", "as_bytes", "getBytes"]),
    method("String", "parse_int", &["parseInt", "to_int", "to_i"]),
    method("String", "parse_float", &["parseFloat", "to_f", "to_float"]),
    method("List", "len", &["length", "size"]),
    method("List", "push", &["append", "push_back", "add"]),
    method("List", "contains", &["includes"]),
    method("List", "fold", &["reduce"]),
    method("List", "any", &["some"]),
    method("List", "all", &["every"]),
    method("List", "reverse", &["reversed"]),
    method("Map", "len", &["length", "size"]),
    method("Map", "contains_key", &["has", "has_key", "containsKey"]),
    method("Map", "put", &["insert", "set"]),
    method("Map", "remove", &["delete"]),
    method("Map", "entries", &["items"]),
    method("Set", "len", &["length", "size"]),
    method("Set", "contains", &["has", "includes"]),
    method("Set", "add", &["insert"]),
    method("Set", "remove", &["delete", "discard"]),
    method("Deque", "len", &["length", "size"]),
    method("Deque", "push_back", &["append", "push"]),
    method("Deque", "push_front", &["appendleft"]),
    method("Deque", "pop_front", &["popleft"]),
    method("Deque", "pop_back", &["pop"]),
    method("Bytes", "len", &["length", "size"]),
    method("Bytes", "to_text", &["decode", "toString"]),
    method("Bytes", "to_hex", &["hex"]),
    method(
        "Option",
        "unwrap_or",
        &["getOrElse", "orElse", "get_or_default"],
    ),
    method("Option", "and_then", &["flatMap", "flat_map"]),
    method("Option", "is_some", &["isPresent"]),
    method("Result", "unwrap_or", &["getOrElse", "get_or_default"]),
    method("Result", "and_then", &["flatMap", "flat_map"]),
    method("Result", "map_err", &["mapErr", "mapError", "map_error"]),
    method(
        "DirRead",
        "read_to_string",
        &["read_text", "readText", "read_file", "readFile", "read"],
    ),
    method("DirRead", "list_dir", &["listdir", "read_dir", "readdir"]),
    method(
        "FileRead",
        "read_to_string",
        &["read_text", "readText", "read_file", "readFile", "read"],
    ),
    method(
        "DirWrite",
        "write",
        &["write_text", "writeText", "write_file", "writeFile"],
    ),
    method("DirWrite", "create_dir", &["mkdir"]),
    method("DirWrite", "remove_file", &["unlink"]),
    method("DirWrite", "remove_dir", &["rmdir"]),
    method(
        "FileWrite",
        "write",
        &["write_text", "writeText", "write_file", "writeFile"],
    ),
    method(
        "Stdout",
        "println",
        &["print", "write", "writeln", "print_line"],
    ),
    method(
        "Stderr",
        "println",
        &["print", "write", "writeln", "print_line"],
    ),
    method("Env", "get", &["getenv"]),
    method("Float", "fmt", &["toFixed", "format"]),
    method("Connection", "send", &["write", "sendall"]),
    method("Connection", "receive", &["recv", "read"]),
];

pub const TYPES: &[ForeignType] = &[
    ty("()", 0, &["Unit", "Void", "void"]),
    ty("String", 0, &["str", "char"]),
    ty("Int", 0, &["Integer", "integer", "usize", "isize", "long"]),
    ty("Float", 0, &["double", "Double", "f64", "f32"]),
    ty("Bool", 0, &["boolean", "Boolean"]),
    ty("List", 1, &["Vec", "ArrayList"]),
    ty(
        "Map",
        2,
        &["HashMap", "BTreeMap", "Dict", "dict", "Dictionary"],
    ),
    ty("Set", 1, &["HashSet", "BTreeSet"]),
    ty("Deque", 1, &["VecDeque"]),
    ty("Option", 1, &["Optional", "Maybe"]),
];

const fn method(
    receiver: &'static str,
    method: &'static str,
    foreign: &'static [&'static str],
) -> ForeignMethod {
    ForeignMethod {
        receiver,
        method,
        foreign,
    }
}

const fn ty(ty: &'static str, arity: usize, foreign: &'static [&'static str]) -> ForeignType {
    ForeignType { ty, arity, foreign }
}

/// The method of `receiver` that `name` means in another language.
pub(crate) fn method_for(receiver: &str, name: &str) -> Option<&'static str> {
    METHODS
        .iter()
        .find(|m| m.receiver == receiver && m.foreign.contains(&name))
        .map(|m| m.method)
}

/// The type that `name` means in another language, when it takes `args`
/// type arguments.
pub(crate) fn type_for(name: &str, args: usize) -> Option<&'static str> {
    TYPES
        .iter()
        .find(|t| t.arity == args && t.foreign.contains(&name))
        .map(|t| t.ty)
}
