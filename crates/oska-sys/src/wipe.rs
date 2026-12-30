// SPDX-License-Identifier: Apache-2.0
//! Zeroing memory that the optimizer must not skip (ADR 0082).
//!
//! A cryptographic key is wiped when it is dropped. An ordinary store of
//! zero just before the buffer is freed is dead to the compiler and may be
//! removed, so each byte is written with a volatile store, and a fence
//! follows so that the stores are not moved past what comes after.

use std::sync::atomic::{compiler_fence, Ordering};

/// Write zero to every byte of `bytes`, in a way the optimizer cannot
/// remove.
pub fn wipe(bytes: &mut [u8]) {
    for byte in bytes.iter_mut() {
        // SAFETY: `byte` is a valid, aligned, exclusive reference to one
        // initialized `u8`, so a volatile write of one byte through it is
        // sound.
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    compiler_fence(Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::wipe;

    #[test]
    fn every_byte_becomes_zero() {
        let mut bytes = vec![0xA5_u8; 100];
        wipe(&mut bytes);
        assert!(bytes.iter().all(|b| *b == 0));
    }

    #[test]
    fn an_empty_slice_is_fine() {
        wipe(&mut []);
    }
}
