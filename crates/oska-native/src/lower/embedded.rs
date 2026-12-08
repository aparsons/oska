// SPDX-License-Identifier: Apache-2.0
//! `std.embedded`: `asset` and `read` (ticket #1178).
//!
//! `asset` wraps its literal, already-checked name in a new
//! `EmbeddedAssetHandle`, a struct of one `String` (same layout as
//! `std.html`'s `TrustedHtml`, so the same pattern lowers it). `read`
//! loads that field back out and hands it to `std.rt`'s `embedded_read`,
//! which scans the manifest the build's file format carries (`elf.rs`,
//! `macho.rs` and `pe.rs`) and gives back a `Result<Bytes,
//! EmbeddedError>`, built by the ordinary pipeline like any other
//! `std.rt` function's: no bespoke code here constructs it.

use oska_check::program::Expr;
use oska_syntax::Diagnostic;

use super::Body;
use crate::intrinsics;
use crate::ir::Temp;
use crate::layout;
use crate::NOWHERE;

impl Body<'_, '_> {
    /// The `std.embedded` intrinsic `name` applied to `values`, for
    /// `expr`. `None` for any other intrinsic.
    pub(super) fn embedded_intrinsic(
        &mut self,
        name: &str,
        values: &[Temp],
        expr: &Expr,
    ) -> Result<Option<Temp>, Diagnostic> {
        match (intrinsics::unqualified(name), values) {
            ("asset", &[name]) => {
                // The new handle takes over the reference.
                self.owned.remove(&name);
                let object = self.alloc(layout::struct_size(1))?;
                self.store(object, layout::struct_field(0), name);
                self.own(object, &expr.ty);
                Ok(Some(object))
            }
            ("read", &[handle]) => {
                let name = self.load(handle, layout::struct_field(0));
                let result = self.call_runtime("embedded_read", vec![name], NOWHERE)?;
                self.consume(handle)?;
                self.own(result, &expr.ty);
                Ok(Some(result))
            }
            _ => Ok(None),
        }
    }
}
