// SPDX-License-Identifier: Apache-2.0
//! Runtime values.
//!
//! Values have value semantics with reference counting (ADR 0001):
//!
//! - Scalars (`Unit`, `Bool`, `Int`, ranges, capabilities) are copied.
//! - Text and compound values sit behind an [`Arc`], so copying one, into
//!   a binding, an argument, or a field, is a reference-count increment.
//! - Writing goes through a slot that owns its value. Assigning a slot
//!   replaces its value; the old one stays alive wherever else it was
//!   copied. Writing inside a compound value goes through
//!   [`Arc::make_mut`], which writes in place when the slot holds the only
//!   reference and copies the value first when it is shared, so changing
//!   a copy never changes the original.
//!
//! Every value carries its runtime type: the variant, and for structs and
//! enums the type's name. Trust exists only at compile time: an
//! `Untrusted<String>` is a plain [`Value::Str`] here.

use crate::host::RootHandle;
use crate::memory;
use std::sync::Arc;

use oska_check::builtins;
use oska_check::program::{Callee, Closure, Construct, IntType};

/// A runtime value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Unit,
    Bool(bool),
    /// An integer, with its type: every integer type fits `i128`.
    /// Arithmetic checks each result against its type (`ops.rs`), and the
    /// type is the value's runtime type tag, so generic code dispatches a
    /// `U8` to `U8`'s impl.
    Int(i128, IntType),
    /// A `Float`, as its bits: so a value stays `Eq`, and a NaN is always
    /// the canonical one (`float.rs`). Comparing floats goes through
    /// `float::binary`, which follows IEEE 754 (`-0.0 == 0.0`, a NaN
    /// equals nothing), not through this type's `==`.
    Float(u64),
    Str(Arc<str>),
    /// A closure, with what it captured.
    Closure(Arc<ClosureValue>),
    /// A named function used as a value: calling it calls `callee`.
    Function(Arc<Callee>),
    /// A `List`'s items.
    List(Arc<Vec<Value>>),
    /// A `Bytes`' bytes, changed through [`Arc::make_mut`] as a list is.
    Bytes(Arc<Vec<u8>>),
    /// A `Key`'s bytes (ADR 0082): the buffer is wiped when the last
    /// holder is dropped. A move takes the value out of its slot, so the
    /// owner is the only holder.
    Key(Arc<KeyBytes>),
    /// An instance of a struct, by type name, with its fields in
    /// declaration order.
    Struct {
        ty: Arc<str>,
        fields: Arc<Vec<Value>>,
    },
    /// A variant of an enum, with its fields in declaration order.
    Variant {
        ty: Arc<str>,
        variant: Arc<str>,
        fields: Arc<Vec<Value>>,
    },
    /// A built-in capability, carrying its attenuation state.
    Capability(Capability),
    /// The program's command-line arguments, the program path first: a
    /// program input `main` receives, not a capability.
    Args(Arc<[Arc<str>]>),
    /// The handle a `scope` block binds: the index of its scope in the
    /// interpreter (`tasks.rs`). It is only a name for the scope, so it
    /// stays a valid value after the block ends, but no longer a valid
    /// thing to spawn on.
    Scope(usize),
    /// A task `Scope.spawn` returned: the index of its task in the
    /// interpreter (`tasks.rs`).
    Task(usize),
}

/// The bytes of a key. They are zeroed when the value is dropped, and a
/// debug print shows none of them.
#[derive(Clone, PartialEq, Eq)]
pub struct KeyBytes(Vec<u8>);

impl KeyBytes {
    pub fn new(bytes: Vec<u8>) -> KeyBytes {
        KeyBytes(bytes)
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.0
    }
}

impl std::fmt::Debug for KeyBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

impl Drop for KeyBytes {
    fn drop(&mut self) {
        oska_sys::wipe(&mut self.0);
    }
}

/// A closure value: its code, and what it captured where it was made, by
/// value: the slots its code lists in [`Closure::captures`], in that
/// order, and the receiver when it reads `self`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClosureValue {
    pub code: Arc<Closure>,
    pub captured: Vec<Value>,
    pub receiver: Option<Value>,
    /// The name of its frame in a panic's call stack: `<closure in f>`
    /// for one written in `f` (`oska_syntax::Frame::closure_in`).
    pub frame: Arc<str>,
}

/// A built-in capability. Its type in the program (`Fs`, `FsRead`, ...)
/// is the checker's business; at runtime it carries only what decides
/// what it may do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Capability {
    Stdin,
    Stdout,
    Stderr,
    Env,
    Clock,
    Random,
    /// A `Declassify`: it holds nothing.
    Declassify,
    /// A `Sched`, which only a test has (`t.sched`): the seed that chooses
    /// the order of the tasks of a scope that holds it (ADR 0046).
    Sched(u64),
    /// A `Budget`: the number of its counters in the interpreter
    /// (`budget.rs`), so every copy draws from the same counters.
    Budget(usize),
    /// `Fs`, `FsRead`, or `FsWrite`, with its attenuation state: its
    /// root is always [`Root::Anywhere`], since `restrict_to` gives a
    /// directory capability.
    Fs(FsCap),
    /// A directory capability, `Dir`, `DirRead`, or `DirWrite`: its root
    /// is never [`Root::Anywhere`]. Only attenuation makes one.
    Dir(FsCap),
    /// A file capability, `FileRead` or `FileWrite`: its root is a single
    /// file, or nowhere, and never [`Root::Anywhere`]. It reads or writes
    /// but not both. Only attenuation makes one.
    File(FsCap),
    /// `Net`, `NetConnect` or `NetListen`: they only attenuate, so a
    /// connection is made only from a host capability.
    Net(NetCap),
    /// A host capability, `HostConnect`: one host and one port. Only
    /// attenuation makes one.
    Host(HostCap),
    /// A loopback listener, `LoopbackListen`. Only attenuation makes one.
    Loopback(LoopbackCap),
    /// `Acme`: it only attenuates, so a certificate is ordered only for a
    /// name an [`Capability::AcmeDomain`] permits (`std.acme`).
    Acme,
    /// An `AcmeDomain`: the one domain, as the program gave it, whose
    /// names `std.acme` may order. Only attenuation makes one.
    AcmeDomain(Arc<str>),
}

/// Which of the network capabilities that only attenuate a value is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetCap {
    /// `Net`: connecting and listening.
    Any,
    /// `NetConnect`.
    Connect,
    /// `NetListen`.
    Listen,
}

/// A host capability: the one host and port it is confined to, both as
/// the program gave them. Checking them is `connect`'s business, so a bad
/// address is an `IoError` there and never a panic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostCap {
    pub host: Arc<str>,
    pub port: i128,
    /// The open connection, when this is the host a `Connection` holds.
    pub stream: Option<StreamHandle>,
}

/// An open connection, shared by the copies of its `Connection`; the
/// last one dropped closes it.
#[derive(Debug, Clone)]
pub struct StreamHandle(pub Arc<oska_sys::NetStream>);

impl PartialEq for StreamHandle {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for StreamHandle {}

/// A loopback listener, or why it could not be made.
#[derive(Debug, Clone)]
pub struct LoopbackCap(pub Result<Arc<oska_sys::NetListener>, Arc<str>>);

impl PartialEq for LoopbackCap {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Ok(a), Ok(b)) => Arc::ptr_eq(a, b),
            (Err(a), Err(b)) => a == b,
            _ => false,
        }
    }
}

impl Eq for LoopbackCap {}

/// A filesystem capability's attenuation state: where it may reach, and
/// which operations it may perform. Attenuating produces a new one that
/// is never wider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsCap {
    pub root: Root,
    pub access: Access,
}

/// Where a filesystem capability may reach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Root {
    /// Anywhere the process may: the `Fs` `main` declares. It only attenuates:
    /// a directory or file capability never has this root.
    Anywhere,
    /// Only beneath this directory, or only this file, as the host opened
    /// it: the root of a directory capability is a directory, and the
    /// root of a file capability is a file, its parent's handle with its
    /// name. On Unix it holds an OS handle, released with the last copy.
    Dir(RootHandle),
    /// Nowhere: the result of restricting to a root that could not be
    /// opened, because it is missing, a symlink, or outside the current
    /// root. Every operation fails with this reason, which names the root.
    Nowhere(Arc<str>),
}

/// Which operations a filesystem capability may perform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    ReadWrite,
    Read,
    Write,
}

impl Access {
    pub fn reads(self) -> bool {
        matches!(self, Access::ReadWrite | Access::Read)
    }

    pub fn writes(self) -> bool {
        matches!(self, Access::ReadWrite | Access::Write)
    }
}

/// What a capability is, apart from a filesystem's root: what decides
/// the name of its type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Stdin,
    Stdout,
    Stderr,
    Env,
    Clock,
    Random,
    Declassify,
    Budget,
    Fs(Access),
    Dir(Access),
    File(Access),
    Net(NetCap),
    Host,
    Loopback,
    Sched,
    Acme,
    AcmeDomain,
}

/// Each capability the runtime implements, by the name of its type: the
/// one place the runtime names them. A built-in capability the checker
/// knows ([`builtins::capabilities`]) that is missing here has no runtime
/// yet, and a program given one is refused (`E0370`).
const IMPLEMENTED: &[(&str, Kind)] = &[
    ("Stdin", Kind::Stdin),
    ("Stdout", Kind::Stdout),
    ("Stderr", Kind::Stderr),
    ("Env", Kind::Env),
    ("Clock", Kind::Clock),
    ("Random", Kind::Random),
    ("Declassify", Kind::Declassify),
    ("Sched", Kind::Sched),
    ("Budget", Kind::Budget),
    ("Fs", Kind::Fs(Access::ReadWrite)),
    ("FsRead", Kind::Fs(Access::Read)),
    ("FsWrite", Kind::Fs(Access::Write)),
    ("Dir", Kind::Dir(Access::ReadWrite)),
    ("DirRead", Kind::Dir(Access::Read)),
    ("DirWrite", Kind::Dir(Access::Write)),
    ("FileRead", Kind::File(Access::Read)),
    ("FileWrite", Kind::File(Access::Write)),
    ("Net", Kind::Net(NetCap::Any)),
    ("NetConnect", Kind::Net(NetCap::Connect)),
    ("NetListen", Kind::Net(NetCap::Listen)),
    ("HostConnect", Kind::Host),
    ("LoopbackListen", Kind::Loopback),
    ("Acme", Kind::Acme),
    ("AcmeDomain", Kind::AcmeDomain),
];

impl Capability {
    /// Whether the capability named `ty` has a runtime: its methods have
    /// intrinsics, whether or not `main` can be granted one.
    pub fn implemented(ty: &str) -> bool {
        IMPLEMENTED.iter().any(|(name, _)| *name == ty)
    }

    /// The capability `main` declares with the type named `ty`, if the
    /// runtime can grant it: `Fs`, `FsRead`, `FsWrite`, `Net`, `NetConnect`
    /// or `NetListen`. A directory, file or host capability has a runtime but
    /// is never granted, since only attenuation gives it a root.
    pub fn granted(ty: &str) -> Option<Capability> {
        let (_, kind) = IMPLEMENTED.iter().find(|(name, _)| *name == ty)?;
        Some(match *kind {
            Kind::Stdin => Capability::Stdin,
            Kind::Stdout => Capability::Stdout,
            Kind::Stderr => Capability::Stderr,
            Kind::Env => Capability::Env,
            Kind::Clock => Capability::Clock,
            Kind::Random => Capability::Random,
            Kind::Declassify => Capability::Declassify,
            Kind::Budget => Capability::Budget(crate::budget::ROOT),
            Kind::Fs(access) => Capability::Fs(FsCap {
                root: Root::Anywhere,
                access,
            }),
            Kind::Net(net) => Capability::Net(net),
            Kind::Acme => Capability::Acme,
            Kind::Dir(_)
            | Kind::File(_)
            | Kind::Host
            | Kind::Loopback
            | Kind::Sched
            | Kind::AcmeDomain => return None,
        })
    }

    fn kind(&self) -> Kind {
        match self {
            Capability::Stdin => Kind::Stdin,
            Capability::Stdout => Kind::Stdout,
            Capability::Stderr => Kind::Stderr,
            Capability::Env => Kind::Env,
            Capability::Clock => Kind::Clock,
            Capability::Random => Kind::Random,
            Capability::Declassify => Kind::Declassify,
            Capability::Sched(_) => Kind::Sched,
            Capability::Budget(_) => Kind::Budget,
            Capability::Fs(fs) => Kind::Fs(fs.access),
            Capability::Dir(dir) => Kind::Dir(dir.access),
            Capability::File(file) => Kind::File(file.access),
            Capability::Net(net) => Kind::Net(*net),
            Capability::Host(_) => Kind::Host,
            Capability::Loopback(_) => Kind::Loopback,
            Capability::Acme => Kind::Acme,
            Capability::AcmeDomain(_) => Kind::AcmeDomain,
        }
    }

    /// The name of its type, such as `FsRead` for a read-only filesystem.
    #[expect(
        clippy::expect_used,
        reason = "`IMPLEMENTED` lists every kind of value"
    )]
    pub fn type_name(&self) -> &'static str {
        let kind = self.kind();
        IMPLEMENTED
            .iter()
            .find(|(_, k)| *k == kind)
            .map(|(name, _)| *name)
            .expect("every capability the runtime makes is in IMPLEMENTED")
    }
}

impl Value {
    /// The runtime type tag a trait call in generic code dispatches on:
    /// the name of the value's type without its arguments, such as
    /// `Point`, `List`, or `String`.
    ///
    /// An integer's tag is its own type's name, `Int` or a sized one
    /// such as `U8`.
    pub fn type_tag(&self) -> &str {
        match self {
            Value::Unit => "()",
            Value::Bool(_) => builtins::BOOL,
            Value::Int(_, int) => int.name(),
            Value::Float(_) => builtins::FLOAT,
            Value::Str(_) => builtins::STRING,
            // No impl can name either, but generic code can tell them
            // apart.
            Value::Closure(_) => "closure",
            Value::Function(_) => "fn",
            Value::List(_) => builtins::LIST,
            Value::Bytes(_) => builtins::BYTES,
            Value::Key(_) => "CryptoKey",
            Value::Struct { ty, .. } | Value::Variant { ty, .. } => ty,
            Value::Capability(capability) => capability.type_name(),
            Value::Args(_) => builtins::ARGS,
            Value::Scope(_) => builtins::SCOPE,
            Value::Task(_) => builtins::TASK,
        }
    }

    /// `n`, an `Int`.
    pub fn int(n: i128) -> Value {
        Value::Int(n, IntType::Int)
    }

    pub fn str(text: &str) -> Value {
        Value::Str(Arc::from(text))
    }

    pub fn variant(ty: &str, variant: &str, fields: Vec<Value>) -> Value {
        Value::Variant {
            ty: memory::shared_name(ty),
            variant: memory::shared_name(variant),
            fields: Arc::new(fields),
        }
    }

    /// `start..end`: a `Range`, a struct like any other, so its fields
    /// read and write as fields do.
    pub fn range(start: Value, end: Value) -> Value {
        Value::Struct {
            ty: memory::shared_name(builtins::RANGE),
            fields: Arc::new(vec![start, end]),
        }
    }

    /// What `ctor` builds from `fields`.
    pub fn construct(ctor: &Construct, fields: Vec<Value>) -> Value {
        match &ctor.variant {
            Some(variant) => Value::variant(&ctor.ty, variant, fields),
            None => Value::Struct {
                ty: memory::shared_name(&ctor.ty),
                fields: Arc::new(fields),
            },
        }
    }

    /// Field `index` of the struct the checker guarantees this is.
    pub fn field(&self, index: usize) -> Value {
        match self {
            Value::Struct { fields, .. } => fields[index].clone(),
            #[expect(
                clippy::unreachable,
                reason = "the checker's types guarantee a struct here"
            )]
            other => unreachable!("the checker guarantees a struct, found {other:?}"),
        }
    }

    pub fn some(value: Value) -> Value {
        Value::variant(builtins::OPTION, builtins::SOME, vec![value])
    }

    pub fn none() -> Value {
        Value::variant(builtins::OPTION, builtins::NONE, Vec::new())
    }

    /// `Option` from a Rust option.
    pub fn option(value: Option<Value>) -> Value {
        value.map_or_else(Value::none, Value::some)
    }

    /// The fields of the struct or variant the checker guarantees this is.
    pub fn fields(&self) -> &[Value] {
        match self {
            Value::Struct { fields, .. } | Value::Variant { fields, .. } => fields,
            #[expect(
                clippy::unreachable,
                reason = "the checker's types guarantee a struct or enum here"
            )]
            other => unreachable!("the checker guarantees a struct or enum, found {other:?}"),
        }
    }

    /// Whether this is the variant named `name`.
    pub fn is_variant(&self, name: &str) -> bool {
        matches!(self, Value::Variant { variant, .. } if &**variant == name)
    }

    pub fn ok(value: Value) -> Value {
        Value::variant(builtins::RESULT, builtins::OK, vec![value])
    }

    pub fn err(value: Value) -> Value {
        Value::variant(builtins::RESULT, builtins::ERR, vec![value])
    }

    /// The `Bool` the checker guarantees this is.
    pub fn as_bool(&self) -> bool {
        match self {
            Value::Bool(b) => *b,
            #[expect(
                clippy::unreachable,
                reason = "the checker's types guarantee a `Bool` here"
            )]
            other => unreachable!("the checker guarantees a `Bool`, found {other:?}"),
        }
    }

    /// The integer the checker guarantees this is.
    pub fn as_int(&self) -> i128 {
        match self {
            Value::Int(n, _) => *n,
            #[expect(
                clippy::unreachable,
                reason = "the checker's types guarantee an integer here"
            )]
            other => unreachable!("the checker guarantees an integer, found {other:?}"),
        }
    }

    /// The `Float` the checker guarantees this is, as a number.
    pub fn as_float(&self) -> f64 {
        match self {
            Value::Float(bits) => f64::from_bits(*bits),
            #[expect(
                clippy::unreachable,
                reason = "the checker's types guarantee a `Float` here"
            )]
            other => unreachable!("the checker guarantees a `Float`, found {other:?}"),
        }
    }

    /// The items of the `List` the checker guarantees this is.
    pub fn as_list(&self) -> &Arc<Vec<Value>> {
        match self {
            Value::List(items) => items,
            #[expect(
                clippy::unreachable,
                reason = "the checker's types guarantee a list here"
            )]
            other => unreachable!("the checker guarantees a list, found {other:?}"),
        }
    }

    /// The bytes of the `Bytes` the checker guarantees this is.
    pub fn as_bytes(&self) -> &Arc<Vec<u8>> {
        match self {
            Value::Bytes(bytes) => bytes,
            #[expect(
                clippy::unreachable,
                reason = "the checker's types guarantee bytes here"
            )]
            other => unreachable!("the checker guarantees bytes, found {other:?}"),
        }
    }

    /// The text the checker guarantees this is.
    pub fn as_str(&self) -> &str {
        match self {
            Value::Str(s) => s,
            #[expect(
                clippy::unreachable,
                reason = "the checker's types guarantee a string here"
            )]
            other => unreachable!("the checker guarantees a string, found {other:?}"),
        }
    }
}

/// Values move between worker threads (ADR 0046), so a value that is not
/// `Send` and `Sync` fails to build here.
const _: () = {
    const fn send_sync<T: Send + Sync>() {}
    send_sync::<Value>();
};

const _: () = {
    const fn sync<T: Sync>() {}
    sync::<oska_check::program::Program>();
};

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]
mod tests {
    use std::sync::Arc;

    use oska_check::builtins;
    use oska_check::program::{Callee, Closure, Expr, ExprKind};
    use oska_syntax::Span;

    use super::{Capability, ClosureValue, FsCap, Kind, Root, Value, IMPLEMENTED};

    #[test]
    fn a_closure_and_a_named_function_have_different_tags() {
        let code = Arc::new(Closure {
            params: Vec::new(),
            captures: Vec::new(),
            captures_self: false,
            height: 0,
            bearing: false,
            body: Expr {
                kind: ExprKind::Unit,
                ty: oska_check::program::Type::Unit,
                span: Span { start: 0, end: 0 },
            },
        });
        let closure = Value::Closure(Arc::new(ClosureValue {
            code,
            captured: Vec::new(),
            receiver: None,
            frame: Arc::from("<closure in main>"),
        }));
        let function = Value::Function(Arc::new(Callee::Function("f".to_string())));
        assert_eq!(closure.type_tag(), "closure");
        assert_eq!(function.type_tag(), "fn");
    }

    #[test]
    fn every_capability_the_runtime_implements_is_one_the_checker_knows() {
        for (name, kind) in IMPLEMENTED {
            assert!(
                builtins::is_capability(name),
                "`{name}` is not a capability"
            );
            let capability = match *kind {
                Kind::Dir(access) => Capability::Dir(FsCap {
                    root: Root::Nowhere(Arc::from("no root")),
                    access,
                }),
                Kind::File(access) => Capability::File(FsCap {
                    root: Root::Nowhere(Arc::from("no root")),
                    access,
                }),
                Kind::Host => Capability::Host(super::HostCap {
                    host: Arc::from("example.com"),
                    port: 443,
                    stream: None,
                }),
                Kind::Loopback => {
                    Capability::Loopback(super::LoopbackCap(Err(Arc::from("no listener"))))
                }
                Kind::Sched => Capability::Sched(0),
                Kind::AcmeDomain => Capability::AcmeDomain(Arc::from("example.com")),
                _ => Capability::granted(name).expect("granted"),
            };
            assert_eq!(capability.type_name(), *name);
        }
    }

    #[test]
    fn a_host_or_loopback_capability_is_never_granted_but_net_is() {
        for name in ["HostConnect", "LoopbackListen", "AcmeDomain"] {
            assert!(Capability::implemented(name));
            assert_eq!(Capability::granted(name), None);
        }
        for name in ["Net", "NetConnect", "NetListen", "Acme"] {
            assert!(Capability::granted(name).is_some(), "{name}");
        }
    }

    #[test]
    fn a_directory_or_file_capability_is_never_granted() {
        for name in ["Dir", "DirRead", "DirWrite", "FileRead", "FileWrite"] {
            assert!(Capability::implemented(name));
            assert_eq!(Capability::granted(name), None);
        }
    }
}
