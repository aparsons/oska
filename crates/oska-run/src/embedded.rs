// SPDX-License-Identifier: Apache-2.0
//! The `std.embedded` runtime (ADR 0060, ticket #1178): `asset` makes a
//! handle holding the name the checker already validated against the
//! build's `--embed` flags and `[[embed]]` table; `read` turns a handle
//! into the asset's bytes, read from the [`Host`] rather than decoded
//! from a manifest, since the interpreter never compiles a binary for a
//! manifest to live in (`crates/oska-native`'s `elf.rs`, `macho.rs` and
//! `pe.rs` decode the manifest their own writers emit instead).

use oska_syntax::Span;

use crate::host::Host;
use crate::intrinsics::Intrinsic::Plain;
use crate::intrinsics::{Args, Table};
use crate::memory;
use crate::panics::Panic;
use crate::value::Value;

/// The module these intrinsics implement.
pub const MODULE: &str = "std.embedded";

/// Every `std.embedded` intrinsic, by the name the checked program calls
/// it by when the program declares none of the module's names itself.
pub const INTRINSICS: Table = &[
    ("asset", Plain(embedded_asset)),
    ("read", Plain(embedded_read)),
];

const EMBEDDED_ASSET_HANDLE: &str = "EmbeddedAssetHandle";
const EMBEDDED_ERROR: &str = "EmbeddedError";

/// A decode error's code, for `read`'s failure at this stage: the host
/// has no bytes for a name the checker proved was embedded, which only
/// happens when the build's actual assets and the names given to the
/// checker disagree, or (on a built binary) the manifest or payload was
/// corrupted after the build.
const CORRUPT: &str = "embedded.corrupt";

/// `embedded.asset(name)`: a handle naming `name`, the literal the
/// checker already checked against the build's embedded assets.
fn embedded_asset(_: &mut dyn Host, args: &mut Args, span: Span) -> Result<Value, Panic> {
    memory::structure(EMBEDDED_ASSET_HANDLE, vec![args.swap_remove(0)], span)
}

/// `embedded.read(handle)`: the host's bytes for `handle`'s name, or
/// `Err(EmbeddedError)` when the host has none (never a panic).
fn embedded_read(host: &mut dyn Host, args: &mut Args, span: Span) -> Result<Value, Panic> {
    let handle = args.swap_remove(0);
    let name = handle.fields()[0].as_str().to_string();
    match host.embedded_asset(&name) {
        Some(bytes) => {
            let len = bytes.len();
            Ok(Value::ok(memory::bytes_of_len(len, span, || bytes)?))
        }
        None => Ok(Value::err(corrupt(span)?)),
    }
}

/// The `EmbeddedError` `read` returns when the host has no bytes for a
/// name the checker proved was embedded.
fn corrupt(span: Span) -> Result<Value, Panic> {
    memory::structure(
        EMBEDDED_ERROR,
        vec![
            memory::text(CORRUPT, span)?,
            memory::text(
                "the embedded asset's manifest or payload could not be decoded",
                span,
            )?,
        ],
        span,
    )
}
