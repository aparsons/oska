// SPDX-License-Identifier: Apache-2.0
//! The ceiling of a `HostConnect` (#774, spec #770, ADR 0029): a send of
//! text or bytes above it is refused with `E0328`, before the program
//! starts, so nothing reaches the network and the interpreter and the
//! native backend agree. `restrict_classification` lowers the ceiling; no
//! call raises it (`E0329`), and a capability flows only into a slot of
//! the same or a lower ceiling.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{assert_refused, run_fake, run_on};
use oska_run::{FakeHost, Host};

/// A `main` that opens a connection through the default `HostConnect` and
/// runs `body` on it, with classified values in scope.
fn through_default(body: &str) -> String {
    format!(
        "fn main(io: Stdout, net: Net) -> Result<(), IoError> {{\n\
         \x20   let internal: Classified<String, Internal> = \"ada@example.com\"\n\
         \x20   let card: Classified<Bytes, Restricted> = \"4111\".to_bytes()\n\
         \x20   match net.restrict_to(\"host.example\", 443).connect() {{\n\
         \x20       Ok(c) => {{\n{body}\n        }}\n\
         \x20       Err(e) => io.println(e.message)\n\
         \x20   }}\n}}"
    )
}

/// A program with a function that takes `host` with the written type,
/// and whose `main` does nothing.
fn with_host(host_ty: &str, body: &str) -> String {
    format!(
        "fn reach(host: {host_ty}, io: Stdout) -> Result<(), IoError> {{\n\
         \x20   let internal: Classified<String, Internal> = \"ada@example.com\"\n\
         \x20   let confidential: Classified<String, Confidential> = \"ada@example.com\"\n\
         \x20   let card: Classified<String, Restricted> = \"4111\"\n\
         {body}\n    Ok(())\n}}\n\
         fn main(io: Stdout) -> Result<(), IoError> {{\n    io.println(\"done\")\n}}"
    )
}

#[test]
fn public_text_is_sent_through_a_default_host_capability() {
    let src = with_host(
        "HostConnect",
        "    match host.connect() {\n        Ok(c) => {\n            \
         let _ = c.send(\"hello\")\n            let _ = c.send_bytes(\"hi\".to_bytes())\n        }\n        \
         Err(e) => io.println(e.message)?\n    }",
    );
    let outcome = run_fake(&src, &[]);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
}

#[test]
fn confidential_text_is_refused_by_a_default_host_capability() {
    let mut host = FakeHost::new();
    let src = through_default("            let _ = c.send(internal)");
    let outcome = run_on(FakeHost::new(), &src, &[]);
    assert!(
        outcome.diagnostics.iter().any(|d| d.code == "E0328"),
        "{outcome:#?}"
    );
    assert_eq!(outcome.exit_code, 1);
    // Refused before the program started: nothing tried to connect.
    let _ = oska_run::run(&src, &mut host, &["prog.osk".to_string()]);
    assert!(host.net_attempts().is_empty(), "{:?}", host.net_attempts());
}

#[test]
fn bytes_above_the_ceiling_are_refused_too() {
    assert_refused(
        &through_default("            let _ = c.send_bytes(card)"),
        "E0328",
    );
}

#[test]
fn interpolating_classified_text_into_a_send_is_refused() {
    assert_refused(
        &through_default("            let _ = c.send(\"user {internal}\")"),
        "E0328",
    );
}

#[test]
fn the_error_names_the_value_its_classification_and_the_ceiling() {
    let outcome = run_fake(
        &through_default("            let _ = c.send(internal)"),
        &[],
    );
    let message = &outcome
        .diagnostics
        .iter()
        .find(|d| d.code == "E0328")
        .expect("E0328")
        .message;
    for fragment in ["`internal`", "`Internal`", "`Public`"] {
        assert!(message.contains(fragment), "{fragment} in {message}");
    }
}

#[test]
fn a_ceiling_written_in_the_type_accepts_up_to_it() {
    let ok = with_host(
        "HostConnect<Confidential>",
        "    match host.connect() {\n        Ok(c) => {\n            \
         let _ = c.send(internal)\n            let _ = c.send(confidential)\n        }\n        \
         Err(e) => io.println(e.message)?\n    }",
    );
    let outcome = run_fake(&ok, &[]);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    let above = with_host(
        "HostConnect<Confidential>",
        "    match host.connect() {\n        Ok(c) => { let _ = c.send(card) }\n        \
         Err(e) => io.println(e.message)?\n    }",
    );
    assert_refused(&above, "E0328");
}

#[test]
fn a_datagram_is_a_send_checked_against_the_ceiling() {
    let datagram = |ceiling: &str, level: &str| {
        with_host(
            ceiling,
            &format!(
                "    let message: Classified<Bytes, {level}> = \"q\".to_bytes()\n    \
                 let _ = host.exchange_datagram(message)"
            ),
        )
    };
    let outcome = run_fake(&datagram("HostConnect<Internal>", "Internal"), &[]);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert_refused(&datagram("HostConnect", "Internal"), "E0328");
    assert_refused(&datagram("HostConnect<Internal>", "Confidential"), "E0328");
}

#[test]
fn attenuation_lowers_a_ceiling() {
    let lowered = |send: &str| {
        with_host(
            "HostConnect<Confidential>",
            &format!(
                "    let lower = host.restrict_classification(Internal)\n    \
                 match lower.connect() {{\n        Ok(c) => {{ let _ = c.send({send}) }}\n        \
                 Err(e) => io.println(e.message)?\n    }}"
            ),
        )
    };
    let outcome = run_fake(&lowered("internal"), &[]);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert_refused(&lowered("confidential"), "E0328");
}

#[test]
fn no_call_raises_a_ceiling() {
    // Naming a higher level than the capability has is refused.
    assert_refused(
        &with_host(
            "HostConnect",
            "    let up = host.restrict_classification(Restricted)",
        ),
        "E0329",
    );
    assert_refused(
        &with_host(
            "HostConnect<Internal>",
            "    let up = host.restrict_classification(Confidential)",
        ),
        "E0329",
    );
    // The level must be written out.
    assert_refused(
        &with_host(
            "HostConnect<Internal>",
            "    let level = Internal\n    let same = host.restrict_classification(level)",
        ),
        "E0329",
    );
}

#[test]
fn a_capability_does_not_flow_into_a_slot_of_a_higher_ceiling() {
    let src = format!(
        "{}\nfn higher(host: HostConnect<Confidential>) {{\n}}\n\
         fn lower(host: HostConnect<Internal>) {{\n    higher(host)\n}}",
        with_host("HostConnect", "")
    );
    let outcome = run_fake(&src, &[]);
    assert_ne!(outcome.exit_code, 0, "{outcome:#?}");
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|d| d.message.contains("HostConnect<Confidential>")),
        "{outcome:#?}"
    );
    // The other way is attenuation: the same or a lower ceiling.
    let src = "fn lower(host: HostConnect) {\n}\n\
               fn higher(host: HostConnect<Confidential>) {\n    lower(host)\n}\n\
               fn main() {\n}";
    let outcome = run_fake(src, &[]);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
}

#[test]
fn text_read_from_a_connection_is_still_untrusted() {
    let src = "fn reach(host: HostConnect<Confidential>) -> Result<String, IoError> {\n    \
               let c = host.connect()?\n    let reply = c.receive()?\n    Ok(reply)\n}\n\
               fn main() {\n}";
    let outcome = run_fake(src, &[]);
    assert!(
        outcome.diagnostics.iter().any(|d| d.code != "E0328"),
        "untrusted text in a trusted slot is refused: {outcome:#?}"
    );
}

#[test]
fn a_ceiling_with_a_name_that_is_not_a_level_is_refused() {
    assert_refused(&with_host("HostConnect<Secret>", ""), "E0322");
}

#[test]
fn nothing_is_attempted_when_a_send_is_refused_in_a_test() {
    let src = "fn leak(net: NetConnect) {\n    \
               let secret: Classified<String, Internal> = \"x\"\n    \
               match net.restrict_to(\"evil.example\", 1).connect() {\n        \
               Ok(c) => { let _ = c.send(secret) }\n        Err(_) => {}\n    }\n}\n\
               test \"leaks\" {\n    leak(t.net.connect_only())\n    \
               t.assert_eq(t.net_attempts().len(), 0)\n}";
    let mut host = FakeHost::new();
    let report = oska_run::test(src, &mut host, oska_run::TestOptions::default());
    assert!(
        report.diagnostics.iter().any(|d| d.code == "E0328"),
        "{report:#?}"
    );
    assert!(host.net_attempts().is_empty());
}
