// SPDX-License-Identifier: Apache-2.0
//! `Key<N>` on the interpreter (spec #1358, ticket #1360, ADR 0082): a key
//! is made from a secret of exactly `N` bytes, compared in constant time,
//! duplicated and exposed through audit sites. The native backends refuse
//! it until ticket #1361.

mod common;

use common::test_fake;
use oska_run::TestStatus;

const SOURCE: &str = r#"fn same(ref a: CryptoKey<4>, ref b: CryptoKey<4>) -> Bool {
    a.constant_time_eq(b)
}

test "a key is made, compared and duplicated" {
    let r: Result<CryptoKey<4>, KeyLengthError> = CryptoKey.take(Secret.new(Bytes.zeroed(4)))
    match r {
        Ok(k) => {
            let j = k.duplicate()
            t.assert_eq(same(k, j), true)
            let bytes = j.expose().expose()
            t.assert_eq(bytes.len(), 4)
        }
        Err(e) => t.assert_eq(e.found, 4)
    }
}

test "a key of the wrong length is refused" {
    let r: Result<CryptoKey<8>, KeyLengthError> = CryptoKey.take(Secret.new(Bytes.zeroed(4)))
    match r {
        Ok(k) => t.assert_eq(1, 2)
        Err(e) => t.assert_eq(e.expected + e.found, 12)
    }
}
"#;

#[test]
fn keys_work_on_the_interpreter() {
    let report = test_fake(SOURCE);
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    assert_eq!(report.tests.len(), 2);
    for test in &report.tests {
        assert_eq!(test.status, TestStatus::Passed, "{report:#?}");
    }
}
