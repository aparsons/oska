// SPDX-License-Identifier: Apache-2.0
//! Intrinsics for `Key<N>` (ADR 0082, ticket #1360).
//!
//! A key is a [`Value::Key`]: its bytes are wiped when the last holder is
//! dropped. A move takes the key out of its slot (`Program::moves`), so the
//! owner is the only holder, and the wipe happens when the owner's scope
//! ends. The interpreter makes no timing promise (ADR 0012).

use std::sync::Arc;

use oska_check::builtins;
use oska_syntax::Span;

use crate::host::Host;
use crate::intrinsics::Intrinsic::Plain;
use crate::intrinsics::{Args, Table};
use crate::memory;
use crate::panics::Panic;
use crate::value::{KeyBytes, Value};

/// Every `Key` intrinsic, by qualified name.
pub const INTRINSICS: Table = &[
    ("CryptoKey.take", Plain(take)),
    ("CryptoKey.take_unchecked_length", Plain(take)),
    ("CryptoKey.expose", Plain(expose)),
    ("CryptoKey.duplicate", Plain(duplicate)),
    ("CryptoKey.constant_time_eq", Plain(constant_time_eq)),
];

/// The bytes of a key.
fn bytes(value: &Value) -> &[u8] {
    match value {
        Value::Key(key) => key.as_slice(),
        _ => &[],
    }
}

/// `Key.take(secret, length)`: the key made of the bytes inside `secret`,
/// or a `KeyLengthError` when there are not `length` of them. The lowering
/// adds `length`, which the result's type holds.
fn take(_: &mut dyn Host, args: &mut Args, _: Span) -> Result<Value, Panic> {
    let expected = args[1].as_int();
    let Value::Bytes(found) = &args[0].fields()[0] else {
        return Ok(Value::variant("Err", "Err", Vec::new()));
    };
    let found_len = i128::try_from(found.len()).unwrap_or(i128::MAX);
    if found_len != expected {
        let error = Value::Struct {
            ty: memory::shared_name("KeyLengthError"),
            fields: Arc::new(vec![Value::int(expected), Value::int(found_len)]),
        };
        return Ok(Value::variant(builtins::RESULT, "Err", vec![error]));
    }
    let key = Value::Key(Arc::new(KeyBytes::new(found.to_vec())));
    Ok(Value::variant(builtins::RESULT, "Ok", vec![key]))
}

/// `Key.expose(self)`: the key's bytes, as a secret.
fn expose(_: &mut dyn Host, args: &mut Args, span: Span) -> Result<Value, Panic> {
    let copy = bytes(&args[0]).to_vec();
    memory::wrap(builtins::SECRET, Value::Bytes(Arc::new(copy)), span)
}

/// `Key.duplicate(self)`: a second key with the same bytes.
fn duplicate(_: &mut dyn Host, args: &mut Args, _: Span) -> Result<Value, Panic> {
    Ok(Value::Key(Arc::new(KeyBytes::new(
        bytes(&args[0]).to_vec(),
    ))))
}

/// `Key.constant_time_eq(self, other)`: the keys' bytes are equal. Every
/// byte is read, whatever the first difference is.
fn constant_time_eq(_: &mut dyn Host, args: &mut Args, _: Span) -> Result<Value, Panic> {
    let (a, b) = (bytes(&args[0]), bytes(&args[1]));
    let mut diff = u8::from(a.len() != b.len());
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    Ok(Value::Bool(diff == 0))
}
