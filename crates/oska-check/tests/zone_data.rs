// SPDX-License-Identifier: Apache-2.0
//! The zone data of `std.time` (spec #937, ticket #942): the generated
//! module is well formed, and the version it names is the one the
//! toolchain reports. That the module equals the generator's output on the
//! pinned input is `scripts/zone-data/test.sh`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::collections::HashSet;

fn module() -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/std/tzdata.osk");
    std::fs::read_to_string(path).expect("the zone data module")
}

/// The zone lines, found as the module writes them: each starts with a
/// `\n` escape inside a string literal.
fn lines(text: &str) -> Vec<String> {
    text.split("\\n")
        .skip(1)
        .map(|l| l.split('"').next().unwrap_or("").to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

#[test]
fn the_version_is_the_release_the_header_names() {
    let text = module();
    let version = oska_check::zone_data_version();
    assert!(!version.is_empty());
    assert!(
        text.lines()
            .nth(2)
            .expect("a well-formed zone line")
            .contains(&format!("release {version} (tzdata.zi)")),
        "{}",
        text.lines().nth(2).expect("a well-formed zone line")
    );
}

#[test]
fn every_zone_line_is_well_formed() {
    let text = module();
    let all = lines(&text);
    assert!(all.len() > 400, "{} lines", all.len());
    let mut names = HashSet::new();
    let mut targets = Vec::new();
    for line in &all {
        if let Some((alias, target)) = line.split_once('=') {
            assert!(!line.contains('|'), "{line}");
            names.insert(alias.to_string());
            targets.push(target.to_string());
            continue;
        }
        let fields: Vec<&str> = line.split('|').collect();
        assert_eq!(fields.len(), 5, "{}", &line[..40.min(line.len())]);
        assert!(names.insert(fields[0].to_string()), "{} twice", fields[0]);
        let abbrs: Vec<&str> = fields[1].split(' ').collect();
        let state = |s: &str| {
            let n: Vec<i64> = s
                .split(',')
                .map(|x| x.parse().expect("a well-formed zone line"))
                .collect();
            assert_eq!(n.len(), 3, "{line}");
            assert!(
                (n[1] as usize) < abbrs.len(),
                "{}: abbreviation index",
                fields[0]
            );
            assert!(n[2] == 0 || n[2] == 1);
            assert!(n[0].abs() <= 18 * 3600, "{}: offset {}", fields[0], n[0]);
        };
        state(fields[2]);
        let mut last = 0i64;
        if !fields[3].is_empty() {
            for entry in fields[3].split(';') {
                let (time, rest) = entry.split_once(',').expect("a well-formed zone line");
                let time: i64 = time.parse().expect("a well-formed zone line");
                assert!(time > last, "{}: transitions are ascending", fields[0]);
                last = time;
                state(rest);
            }
        }
        if !fields[4].is_empty() {
            let parts: Vec<&str> = fields[4].split(';').collect();
            assert_eq!(parts.len(), 3, "{}", fields[0]);
            let _: i64 = parts[0].parse().expect("a well-formed zone line");
            for event in &parts[1..] {
                let n: Vec<&str> = event.splitn(7, ',').collect();
                assert_eq!(n.len(), 7, "{event}");
                state(n[6]);
            }
        }
    }
    for target in targets {
        assert!(
            names.contains(&target),
            "a link to {target}, which is no zone"
        );
    }
    for known in ["America/Chicago", "Europe/Paris", "Asia/Kolkata", "UTC"] {
        assert!(names.contains(known), "{known}");
    }
}
